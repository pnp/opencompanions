use alloc::string::String;
use alloc::vec::Vec;

use super::{Chip, KINDS};

/// The Files activity filters (`docs/parity.md`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Activity {
    /// Files the person created.
    Created,
    /// Files the person last edited.
    Edited,
    /// Files the person shared with the user.
    Shared,
}

/// Whether an address is safe to place inside a quoted KQL value: ASCII
/// `local@domain` from a fixed character set, no quotes, spaces or
/// operators, at most 254 bytes.
#[must_use]
pub fn kql_address(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    address.len() <= 254
        && !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && address.bytes().filter(|&byte| byte == b'@').count() == 1
        && address.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'@' | b'.' | b'_' | b'%' | b'+' | b'-')
        })
}

/// The KQL clause for an activity filter on `person` (Created, Edited) or
/// on files `person` shared with `me` (Shared). `None` if either address
/// is not a plain address. Query building only; no request is made here.
#[must_use]
pub fn activity_query(activity: Activity, person: &str, me: &str) -> Option<String> {
    if !kql_address(person) || (activity == Activity::Shared && !kql_address(me)) {
        return None;
    }
    let mut query = String::new();
    let property = match activity {
        Activity::Created | Activity::Shared => "AuthorOWSUSER:\"",
        Activity::Edited => "EditorOWSUSER:\"",
    };
    query.push_str(property);
    query.push_str(person);
    query.push('"');
    if activity == Activity::Shared {
        query.push_str(" AND SharedWithUsersOWSUSER:\"");
        query.push_str(me);
        query.push('"');
    }
    Some(query)
}

/// The KQL clause for a person chip without an activity: files `person`
/// created or last edited. `None` if the address is not plain.
#[must_use]
pub fn person_query(person: &str) -> Option<String> {
    let mut query = activity_query(Activity::Created, person, person)?;
    query.push_str(" OR ");
    query.push_str(&activity_query(Activity::Edited, person, person)?);
    Some(query)
}

/// The KQL clause for a "My activity" chip: files `me` created, edited, or
/// that were shared with `me`. `None` if the address is not plain.
#[must_use]
pub fn my_activity_query(activity: Activity, me: &str) -> Option<String> {
    match activity {
        Activity::Created | Activity::Edited => activity_query(activity, me, me),
        Activity::Shared => kql_address(me).then(|| {
            let mut query = String::from("SharedWithUsersOWSUSER:\"");
            query.push_str(me);
            query.push('"');
            query
        }),
    }
}

/// Search properties that associate a file with the signed-in user. Unsafe or
/// unavailable addresses are omitted; the validated object ID remains usable.
#[must_use]
pub fn user_query(id: &str, address: &str) -> Option<String> {
    if id.len() != 36
        || !id.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
    {
        return None;
    }
    let mut query = String::from("(ModifierAADIDs:");
    query.push_str(id);
    if kql_address(address) {
        for property in ["EditorOWSUSER", "AuthorOWSUSER", "SharedWithUsersOWSUSER"] {
            query.push_str(" OR ");
            query.push_str(property);
            query.push_str(":\"");
            query.push_str(address);
            query.push('"');
        }
    }
    query.push(')');
    Some(query)
}

/// The type restriction for a selected chip. With no chip, allow all file
/// types returned by Graph Search rather than imposing a default whitelist.
#[must_use]
pub fn type_clause(chip: Option<Chip>) -> String {
    let Some(chip) = chip else {
        return String::new();
    };
    let mut clause = String::from(" (");
    for (extension, kind) in KINDS {
        if chip.kind() != kind {
            continue;
        }
        if clause.len() > 2 {
            clause.push_str(" OR ");
        }
        clause.push_str("filetype:");
        clause.push_str(extension);
    }
    clause.push(')');
    clause
}

/// A server search: the typed text and the activity clause, combined with
/// AND, then [`type_clause`] for the selected chip.
#[must_use]
pub fn server_query(text: &str, activity: Option<&str>, chip: Option<Chip>) -> String {
    let mut query = String::new();
    for part in [text.trim(), activity.unwrap_or_default()] {
        if part.is_empty() {
            continue;
        }
        if !query.is_empty() {
            query.push_str(" AND ");
        }
        query.push('(');
        query.push_str(part);
        query.push(')');
    }
    if query.is_empty() {
        query.push('*');
    }
    query.push_str(&type_clause(chip));
    query
}

/// A conservative subset of positive free-text terms suitable for rank
/// expressions. Unrecognized or incomplete syntax never becomes KQL here.
fn kql_rank_terms(text: &str) -> Option<(Vec<String>, bool)> {
    let chars: Vec<char> = text.chars().collect();
    let mut at = 0;
    let mut scopes = Vec::new();
    let mut excluded = false;
    let mut negate = false;
    let mut plain = true;
    let mut terms = Vec::new();
    while at < chars.len() {
        if chars[at].is_whitespace() {
            at += 1;
            continue;
        }
        if chars[at] == '(' {
            scopes.push(excluded);
            excluded |= negate;
            negate = false;
            plain = false;
            at += 1;
            continue;
        }
        if chars[at] == ')' {
            if negate {
                return None;
            }
            excluded = scopes.pop()?;
            plain = false;
            at += 1;
            continue;
        }
        let mut negative = negate;
        negate = false;
        if matches!(chars[at], '+' | '-') {
            negative |= chars[at] == '-';
            plain = false;
            at += 1;
            if at == chars.len() || chars[at].is_whitespace() {
                return None;
            }
            if chars[at] == '(' {
                scopes.push(excluded);
                excluded |= negative;
                at += 1;
                continue;
            }
        }
        let start = at;
        if !kql_skip_atom(&chars, &mut at) || start == at {
            return None;
        }
        let atom: String = chars[start..at].iter().collect();
        if negative && matches!(atom.as_str(), "AND" | "OR" | "NOT") {
            return None;
        }
        if atom == "NOT" && !negative {
            negate = true;
            plain = false;
            continue;
        }
        if matches!(atom.as_str(), "AND" | "OR") && !negative {
            plain = false;
            continue;
        }
        if matches!(
            atom.as_str(),
            "ALL" | "ANY" | "NONE" | "WORDS" | "NEAR" | "ONEAR" | "XRANK"
        ) {
            return None;
        }
        if atom.contains([':', '=', '<', '>']) {
            plain = false;
            if chars.get(at) == Some(&'(') {
                if !kql_skip_group(&chars, &mut at) {
                    return None;
                }
            } else if atom.ends_with([':', '=', '<', '>']) {
                return None;
            }
            continue;
        }
        if excluded || negative {
            plain = false;
            continue;
        }
        let prefix = at == chars.len() && chars.last().is_some_and(|c| c.is_alphanumeric());
        if let Some(term) = kql_rank_term(&atom, prefix) {
            if atom.starts_with('"') || atom.ends_with('*') {
                plain = false;
            }
            // Keep a long query from expanding beyond Graph's KQL length limit.
            if terms.len() < 16 && !terms.contains(&term) {
                terms.push(term);
            }
        } else {
            plain = false;
        }
    }
    (scopes.is_empty() && !negate).then_some((terms, plain))
}

/// Skip one atom, including spaces and doubled quotes inside quoted values.
fn kql_skip_atom(chars: &[char], at: &mut usize) -> bool {
    let mut quoted = false;
    while let Some(&c) = chars.get(*at) {
        if !quoted && (c.is_whitespace() || matches!(c, '(' | ')')) {
            break;
        }
        *at += 1;
        if c == '"' {
            if quoted && chars.get(*at) == Some(&'"') {
                *at += 1;
            } else {
                quoted = !quoted;
            }
        }
    }
    !quoted
}

/// Skip an entire property-scoped expression, without treating its words as
/// free text. Quotes and nested property groups can contain parentheses.
fn kql_skip_group(chars: &[char], at: &mut usize) -> bool {
    let mut depth = 0usize;
    let mut quoted = false;
    while let Some(&c) = chars.get(*at) {
        *at += 1;
        if c == '"' {
            if quoted && chars.get(*at) == Some(&'"') {
                *at += 1;
            } else {
                quoted = !quoted;
            }
        } else if !quoted {
            if c == '(' {
                depth += 1;
            } else if c == ')' {
                depth -= 1;
                if depth == 0 {
                    return true;
                }
            }
        }
    }
    false
}

/// Only words and simple quoted phrases are copied into generated KQL.
fn kql_rank_term(atom: &str, prefix: bool) -> Option<String> {
    let phrase = atom.starts_with('"') && atom.ends_with('"') && atom.len() > 2;
    let value = if phrase {
        &atom[1..atom.len() - 1]
    } else {
        atom
    };
    let explicit_wildcard = value.ends_with('*');
    let value = value.strip_suffix('*').unwrap_or(value);
    if value.trim().is_empty()
        || (phrase && value.trim() != value)
        || !value
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || (phrase && c == ' '))
    {
        return None;
    }
    let mut term = String::new();
    if phrase {
        term.push('"');
    }
    term.push_str(value);
    if prefix || explicit_wildcard {
        term.push('*');
    }
    if phrase {
        term.push('"');
    }
    Some(term)
}

/// Search template with safe free-text prefix matches and ranking boosts.
#[must_use]
pub fn search_template(
    text: &str,
    activity: Option<&str>,
    chip: Option<Chip>,
    user: &str,
) -> String {
    let text = text.trim();
    let ranked = !text.is_empty() && text != "*";
    let (terms, plain) = kql_rank_terms(text).unwrap_or_default();
    let prefix = text.chars().last().is_some_and(char::is_alphanumeric);
    let mut template = if ranked && plain && prefix && !terms.is_empty() {
        String::from("(({searchTerms}) OR ({searchTerms}*))")
    } else {
        String::from("({searchTerms})")
    };
    if let Some(activity) = activity {
        template.push_str(" AND (");
        template.push_str(activity);
        template.push(')');
    }
    template.push_str(&type_clause(chip));
    if ranked {
        if terms.is_empty() {
            template.insert(0, '(');
        } else {
            template.insert_str(0, "(((");
            template.push_str(") XRANK(nb=3) (");
            for (index, term) in terms.iter().enumerate() {
                if index > 0 {
                    template.push_str(" OR ");
                }
                template.push_str("Title:");
                template.push_str(term);
                template.push_str(" OR Filename:");
                template.push_str(term);
            }
            template.push_str("))");
        }
        template.push_str(" XRANK(nb=2) ");
        template.push_str(user);
        template.push_str(") XRANK(nb=1) IsDocument:1");
    }
    template
}
