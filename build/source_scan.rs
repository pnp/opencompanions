//! Source-level privacy scan, shared by `build.rs` (the build fails on any
//! finding) and `tests/source_scan.rs`. It complements the binary check in
//! `scripts/verify-strings.ps1`:
//!
//! - string literals and comments must not name a host outside the link
//!   allowlist (code such as `start.local` is not text and is skipped);
//! - no line may hold a GUID-shaped literal (dashed, or a 128-bit hex
//!   number), except a public Windows SDK identifier in a `const IID_...`,
//!   `const CLSID_...` or `const GUID_...` declaration, or the exact public
//!   Teams or local Ask authentication client IDs;
//! - string literals and comments must not hold token-shaped values (JWTs,
//!   `Bearer` values, long opaque secrets).
//!
//! Findings carry the line and the kind, never the matched value.

/// What a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Host,
    Guid,
    Token,
}

impl Kind {
    pub fn describe(self) -> &'static str {
        match self {
            Self::Host => "hostname outside the allowlist",
            Self::Guid => "GUID-shaped literal outside a COM interface ID",
            Self::Token => "token-shaped value",
        }
    }
}

/// One finding: a 1-based line and its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finding {
    pub line: usize,
    pub kind: Kind,
}

/// Top-level domains that make a dotted word a hostname. Reserved
/// documentation names (`.example`, `.test`) are deliberately absent.
const TLDS: [&str; 30] = [
    "com", "net", "org", "io", "ms", "dev", "app", "co", "us", "uk", "eu", "de", "no", "se", "dk",
    "fi", "nl", "fr", "info", "biz", "cloud", "ai", "xyz", "gov", "edu", "int", "local", "corp",
    "internal", "lan",
];

/// The link allowlist (AGENTS.md section 3), with the exact pre-production
/// `SharePoint` pair, Graph host and public organizational token issuers.
const ALLOWED_HOSTS: [&str; 13] = [
    "login.windows.net",
    "sts.windows.net",
    "login.microsoftonline.com",
    "graph.microsoft.com",
    "teams.microsoft.com",
    "outlook.office.com",
    "outlook.office365.com",
    "microsoft.sharepoint-df.com",
    "microsoft-my.sharepoint-df.com",
    "res.cdn.office.net",
    "zoom.us",
    "meet.google.com",
    "webex.com",
];

/// Scans one Rust source file.
pub fn scan(source: &str) -> Vec<Finding> {
    let text = text_only(source);
    let mut findings = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if has_foreign_host(line) {
            findings.push(Finding {
                line: index + 1,
                kind: Kind::Host,
            });
        }
        if has_token(line) {
            findings.push(Finding {
                line: index + 1,
                kind: Kind::Token,
            });
        }
    }
    let lines: Vec<&str> = source.lines().collect();
    let declaration = |text: &str| {
        text.contains("const IID_") || text.contains("const CLSID_") || text.contains("const GUID_")
    };
    for (index, line) in lines.iter().enumerate() {
        let previous = index.checked_sub(1).and_then(|at| lines.get(at));
        let identifiers = line.replace(
            "\"7acd1687-fdfb-43f1-814d-f3e8bb8d604a\"",
            "\"public-native-client\"",
        );
        if has_guid(&identifiers)
            && !declaration(line)
            && !previous.is_some_and(|text| declaration(text))
        {
            findings.push(Finding {
                line: index + 1,
                kind: Kind::Guid,
            });
        }
    }
    findings.sort_by_key(|finding| finding.line);
    findings
}

fn blank(out: &mut String, c: char) {
    out.push(if c == '\n' { '\n' } else { ' ' });
}

/// The source with everything except comment and string-literal text
/// replaced by spaces; line breaks are kept, and escape sequences become
/// spaces, so `"\0host"` reads as ` host`.
fn text_only(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        let next = chars.get(at + 1).copied();
        if c == '/' && next == Some('/') {
            while at < chars.len() && chars[at] != '\n' {
                out.push(chars[at]);
                at += 1;
            }
        } else if c == '/' && next == Some('*') {
            at = block_comment(&chars, at, &mut out);
        } else if let Some((hashes, body)) = raw_string_start(&chars, at) {
            for &skipped in &chars[at..body] {
                blank(&mut out, skipped);
            }
            at = raw_string(&chars, body, hashes, &mut out);
        } else if c == '"' {
            out.push(' ');
            at = string(&chars, at + 1, &mut out);
        } else if c == '\'' {
            // A character literal ('"', '\'', '\u{..}') or a lifetime.
            let end = if next == Some('\\') {
                chars
                    .get(at + 3..)
                    .and_then(|rest| rest.iter().position(|&value| value == '\''))
                    .map(|offset| at + 3 + offset)
            } else if chars.get(at + 2) == Some(&'\'') {
                Some(at + 2)
            } else {
                None
            };
            let stop = end.map_or(at + 1, |value| value + 1).min(chars.len());
            for &skipped in &chars[at..stop] {
                blank(&mut out, skipped);
            }
            at = stop;
        } else {
            blank(&mut out, c);
            at += 1;
        }
    }
    out
}

/// Copies a (nested) block comment starting at `at`; returns the index after it.
fn block_comment(chars: &[char], mut at: usize, out: &mut String) -> usize {
    let mut depth = 0_usize;
    while at < chars.len() {
        let pair = (chars[at], chars.get(at + 1).copied());
        if pair == ('/', Some('*')) {
            depth += 1;
            out.push_str("  ");
            at += 2;
        } else if pair == ('*', Some('/')) {
            depth = depth.saturating_sub(1);
            out.push_str("  ");
            at += 2;
            if depth == 0 {
                break;
            }
        } else {
            out.push(chars[at]);
            at += 1;
        }
    }
    at
}

/// Copies a raw string body from `at`; returns the index after its closing
/// quote and hashes.
fn raw_string(chars: &[char], mut at: usize, hashes: usize, out: &mut String) -> usize {
    while at < chars.len() {
        if chars[at] == '"' && (1..=hashes).all(|offset| chars.get(at + offset) == Some(&'#')) {
            for _ in 0..=hashes {
                out.push(' ');
            }
            return at + hashes + 1;
        }
        out.push(chars[at]);
        at += 1;
    }
    at
}

/// Copies a string body from `at` (after the opening quote), escapes as
/// spaces; returns the index after the closing quote.
fn string(chars: &[char], mut at: usize, out: &mut String) -> usize {
    while at < chars.len() {
        match chars[at] {
            '\\' => {
                out.push(' ');
                if let Some(&escaped) = chars.get(at + 1) {
                    blank(out, escaped);
                }
                at += 2;
            }
            '"' => {
                out.push(' ');
                return at + 1;
            }
            other => {
                out.push(other);
                at += 1;
            }
        }
    }
    at
}

/// For `r"`, `r#"`, `br"`, ... starting at `at` (not inside an identifier):
/// the number of hashes and the index after the opening quote.
fn raw_string_start(chars: &[char], at: usize) -> Option<(usize, usize)> {
    if at > 0 && (chars[at - 1].is_alphanumeric() || chars[at - 1] == '_') {
        return None;
    }
    let mut index = at;
    if chars.get(index) == Some(&'b') {
        index += 1;
    }
    if chars.get(index) != Some(&'r') {
        return None;
    }
    index += 1;
    let mut hashes = 0;
    while chars.get(index) == Some(&'#') {
        hashes += 1;
        index += 1;
    }
    (chars.get(index) == Some(&'"')).then_some((hashes, index + 1))
}

fn has_foreign_host(line: &str) -> bool {
    // This fixed public help target does not expand the document-host policy.
    let documentation =
        "https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/";
    line.split_whitespace()
        .filter(|word| *word != documentation)
        .flat_map(|word| word.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-')))
        .any(|word| {
            let word = word.trim_matches(|c| c == '.' || c == '-');
            let labels: Vec<&str> = word.split('.').collect();
            if labels.len() < 2 || labels.iter().any(|label| label.is_empty()) {
                return false;
            }
            let tld = labels[labels.len() - 1].to_ascii_lowercase();
            if !TLDS.contains(&tld.as_str()) {
                return false;
            }
            let host = word.to_ascii_lowercase();
            !(ALLOWED_HOSTS.contains(&host.as_str())
                || host == "sharepoint.com"
                || host.ends_with(".sharepoint.com"))
        })
}

fn token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "+/=_-".contains(c)
}

fn has_token(line: &str) -> bool {
    // JWTs start with a base64url-encoded '{"'.
    let jwt = line.match_indices("eyJ").any(|(at, _)| {
        let word = line[at..]
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.'))
            .next()
            .unwrap_or("");
        let parts: Vec<&str> = word.split('.').collect();
        parts.len() >= 3 && parts[1].len() >= 8 && parts[2].len() >= 8
    });
    let lower = line.to_ascii_lowercase();
    let bearer = lower.match_indices("bearer").any(|(at, word)| {
        let rest = &line[at + word.len()..];
        let value = rest.trim_start();
        if value.len() == rest.len() {
            return false;
        }
        let value: String = value
            .chars()
            .take_while(|&c| token_char(c) || c == '.' || c == '~')
            .collect();
        value.len() >= 16 && value.chars().any(|c| c.is_ascii_digit())
    });
    let secret = line.split(|c: char| !token_char(c)).any(|run| {
        run.len() >= 40
            && run.chars().any(|c| c.is_ascii_uppercase())
            && run.chars().any(|c| c.is_ascii_lowercase())
            && run.chars().any(|c| c.is_ascii_digit())
    });
    jwt || bearer || secret
}

fn has_guid(line: &str) -> bool {
    let bytes = line.as_bytes();
    let hex = |at: usize, count: usize| {
        bytes
            .get(at..at + count)
            .is_some_and(|run| run.iter().all(u8::is_ascii_hexdigit))
    };
    let dash = |at: usize| bytes.get(at) == Some(&b'-');
    let dashed = (0..bytes.len()).any(|at| {
        (at == 0 || !bytes[at - 1].is_ascii_hexdigit())
            && hex(at, 8)
            && dash(at + 8)
            && hex(at + 9, 4)
            && dash(at + 13)
            && hex(at + 14, 4)
            && dash(at + 18)
            && hex(at + 19, 4)
            && dash(at + 23)
            && hex(at + 24, 12)
            && !bytes.get(at + 36).is_some_and(u8::is_ascii_hexdigit)
    });
    let wide = line.match_indices("0x").any(|(at, _)| {
        line[at + 2..]
            .chars()
            .take_while(|&c| c.is_ascii_hexdigit() || c == '_')
            .filter(char::is_ascii_hexdigit)
            .count()
            >= 32
    });
    dashed || wide
}
