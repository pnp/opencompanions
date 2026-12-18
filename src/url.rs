#![forbid(unsafe_code)]

use alloc::string::String;

// Separators prevent independent host literals from forming false hostnames in
// the release binary's privacy scan.
const POLICY: &str = concat!(
    "\0https://\0teams.microsoft.com\0outlook.office.com\0outlook.office365.com\0.sharepoint.com",
    "\0microsoft.sharepoint-df.com\0microsoft-my.sharepoint-df.com\0"
);
const SCHEME: core::ops::Range<usize> = 1..9;
const TEAMS: core::ops::Range<usize> = 10..29;
const OUTLOOK: core::ops::Range<usize> = 30..48;
const OUTLOOK_365: core::ops::Range<usize> = 49..70;
const SHAREPOINT_SUFFIX: core::ops::Range<usize> = 71..86;
// Microsoft's pre-production SharePoint pair, by exact host only (decisions
// log, 2026-11-09).
const SHAREPOINT_DF: core::ops::Range<usize> = 87..114;
const SHAREPOINT_DF_MY: core::ops::Range<usize> = 115..145;
const MEETING_HOSTS: &str = "\0zoom.us\0.zoom.us\0meet.google.com\0.webex.com\0";

pub(crate) fn has_https_scheme(input: &str) -> bool {
    core::hint::black_box(POLICY)
        .get(SCHEME)
        .is_some_and(|scheme| {
            input
                .get(..scheme.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
        })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidUrl;

/// An exact HTTPS target for an explicit source action, not the Graph host policy.
#[derive(Clone, Copy, Debug)]
pub struct HttpsUrl<'a> {
    value: &'a str,
    host: &'a str,
}

impl<'a> HttpsUrl<'a> {
    /// Validates without changing the target, query or fragment.
    ///
    /// # Errors
    ///
    /// Rejects credentials, unsupported authorities, invalid ports or escapes,
    /// whitespace, controls and characters unsafe at the shell boundary.
    pub fn new(input: &'a str) -> Result<Self, InvalidUrl> {
        let scheme = core::hint::black_box(POLICY)
            .get(SCHEME)
            .ok_or(InvalidUrl)?;
        if !input
            .get(..scheme.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(scheme))
            || input.chars().any(|c| {
                crate::text::is_display_control(c)
                    || c.is_whitespace()
                    || matches!(c, '\\' | '"' | '<' | '>' | '`' | '{' | '}' | '|' | '^')
            })
        {
            return Err(InvalidUrl);
        }
        let rest = &input[scheme.len()..];
        let authority = rest.split(['/', '?', '#']).next().ok_or(InvalidUrl)?;
        let (host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        if host.len() > 253
            || !host.contains('.')
            || host.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || !label.as_bytes()[0].is_ascii_alphanumeric()
                    || !label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                    || !label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return Err(InvalidUrl);
        }
        if host.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            && (host.split('.').count() != 4
                || host.split('.').any(|part| part.parse::<u8>().is_err()))
        {
            return Err(InvalidUrl);
        }
        if let Some(port) = port {
            if port.is_empty()
                || !port.bytes().all(|b| b.is_ascii_digit())
                || port.parse::<u16>().ok().is_none_or(|p| p == 0)
            {
                return Err(InvalidUrl);
            }
        }
        let mut bytes = input.bytes();
        while let Some(byte) = bytes.next() {
            if byte == b'%' {
                let high = bytes
                    .next()
                    .and_then(|b| char::from(b).to_digit(16))
                    .ok_or(InvalidUrl)?;
                let low = bytes
                    .next()
                    .and_then(|b| char::from(b).to_digit(16))
                    .ok_or(InvalidUrl)?;
                let decoded = high * 16 + low;
                if decoded < 32 || decoded == 127 {
                    return Err(InvalidUrl);
                }
            }
        }
        Ok(Self { value: input, host })
    }

    #[must_use]
    pub const fn as_str(self) -> &'a str {
        self.value
    }

    #[must_use]
    pub const fn host(self) -> &'a str {
        self.host
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Host {
    Teams,
    Outlook,
    SharePoint,
    Zoom,
    GoogleMeet,
    Webex,
}

/// A URL accepted by the application's HTTPS host policy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AllowedUrl {
    value: String,
    host: Host,
}

impl AllowedUrl {
    /// Validates and normalizes the URL that may be passed to the shell.
    /// On a `SharePoint` host, an ASCII space after the authority (`webUrl`s
    /// from Search carry raw spaces in folder and file names) is
    /// percent-encoded, so the normalized URL never holds whitespace. Any
    /// other whitespace, a space in the authority, and a space in a Teams
    /// or Outlook URL are refused.
    ///
    /// # Errors
    ///
    /// Rejects schemes, authorities, hosts and characters outside the policy.
    pub fn new(input: &str) -> Result<Self, InvalidUrl> {
        if input.chars().any(|c| {
            c.is_control() || (c.is_whitespace() && c != ' ') || matches!(c, '\\' | '"' | '<' | '>')
        }) {
            return Err(InvalidUrl);
        }
        // Read the scheme from the separated policy text: folded into an
        // instruction immediate it would read as a URL in the privacy scan.
        let expected_scheme = core::hint::black_box(POLICY)
            .get(SCHEME)
            .ok_or(InvalidUrl)?;
        let Some(scheme) = input.get(..expected_scheme.len()) else {
            return Err(InvalidUrl);
        };
        if !scheme.eq_ignore_ascii_case(expected_scheme) {
            return Err(InvalidUrl);
        }
        let remainder = input.get(expected_scheme.len()..).ok_or(InvalidUrl)?;
        // ASCII delimiter bytes are always UTF-8 character boundaries.
        let boundary = remainder
            .as_bytes()
            .iter()
            .position(|byte| matches!(byte, b'/' | b'?' | b'#'))
            .unwrap_or(remainder.len());
        let (authority, suffix) = remainder.split_at_checked(boundary).ok_or(InvalidUrl)?;
        if authority.is_empty()
            || !authority.is_ascii()
            || authority.contains(['@', '%', '[', ']', ' '])
        {
            return Err(InvalidUrl);
        }
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) if port == "443" => (host, Some(port)),
            Some(_) => return Err(InvalidUrl),
            None => (authority, None),
        };
        let host = host.to_ascii_lowercase();
        let teams = POLICY.get(TEAMS).ok_or(InvalidUrl)?;
        let outlook = POLICY.get(OUTLOOK).ok_or(InvalidUrl)?;
        let outlook_365 = POLICY.get(OUTLOOK_365).ok_or(InvalidUrl)?;
        let sharepoint_suffix = POLICY.get(SHAREPOINT_SUFFIX).ok_or(InvalidUrl)?;
        let kind = if host == teams {
            Host::Teams
        } else if host == outlook || host == outlook_365 {
            Host::Outlook
        } else {
            Host::SharePoint
        };
        let pre_production = Some(host.as_str()) == POLICY.get(SHAREPOINT_DF)
            || Some(host.as_str()) == POLICY.get(SHAREPOINT_DF_MY);
        let sharepoint = pre_production
            || host.strip_suffix(sharepoint_suffix).is_some_and(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && !label.starts_with("xn--")
                    && label
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            });
        if (kind == Host::SharePoint && !sharepoint)
            || (kind != Host::SharePoint && suffix.contains(' '))
        {
            return Err(InvalidUrl);
        }
        let mut normalized = String::from(expected_scheme);
        normalized.push_str(&host);
        if let Some(port) = port {
            normalized.push(':');
            normalized.push_str(port);
        }
        for part in suffix.split_inclusive(' ') {
            match part.strip_suffix(' ') {
                Some(text) => {
                    normalized.push_str(text);
                    normalized.push_str("%20");
                }
                None => normalized.push_str(part),
            }
        }
        Ok(Self {
            value: normalized,
            host: kind,
        })
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.value
    }

    #[must_use]
    pub fn is_teams(&self) -> bool {
        self.host == Host::Teams
    }

    /// Whether the host is a `*.sharepoint.com` site (`*-my` sites hold
    /// personal files).
    #[must_use]
    pub fn is_sharepoint(&self) -> bool {
        self.host == Host::SharePoint
    }

    /// Validates a supported external meeting target without expanding the
    /// general-purpose URL allowlist.
    ///
    /// # Errors
    ///
    /// Rejects unrecognized hosts, routes, ports and malformed URLs.
    pub fn meeting(input: &str) -> Result<Self, InvalidUrl> {
        let url = HttpsUrl::new(input)?;
        if input.len() > 2048 || !input.is_ascii() {
            return Err(InvalidUrl);
        }
        let authority = input.get(8..).ok_or(InvalidUrl)?;
        let authority = authority.split(['/', '?', '#']).next().ok_or(InvalidUrl)?;
        if authority.contains(':') && !authority.ends_with(":443") {
            return Err(InvalidUrl);
        }
        let host = url.host().to_ascii_lowercase();
        let suffix = input.get(8 + authority.len()..).ok_or(InvalidUrl)?;
        if suffix.contains('#') {
            return Err(InvalidUrl);
        }
        let path = suffix.split('?').next().ok_or(InvalidUrl)?;
        let hosts = core::hint::black_box(MEETING_HOSTS);
        let (kind, valid) = if Some(host.as_str()) == hosts.get(1..8)
            || hosts
                .get(9..17)
                .and_then(|suffix| host.strip_suffix(suffix))
                .is_some_and(single_host_label)
        {
            let id = path
                .strip_prefix("/j/")
                .or_else(|| path.strip_prefix("/wc/join/"));
            (
                Host::Zoom,
                id.is_some_and(|id| {
                    (9..=11).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
                }),
            )
        } else if Some(host.as_str()) == hosts.get(18..33) {
            let code = path.strip_prefix('/').unwrap_or_default().as_bytes();
            (
                Host::GoogleMeet,
                code.len() == 12
                    && code[3] == b'-'
                    && code[8] == b'-'
                    && code
                        .iter()
                        .enumerate()
                        .all(|(i, b)| i == 3 || i == 8 || b.is_ascii_lowercase()),
            )
        } else if hosts
            .get(34..44)
            .and_then(|suffix| host.strip_suffix(suffix))
            .is_some_and(single_host_label)
        {
            let name = path.strip_prefix("/meet/").unwrap_or_default();
            (
                Host::Webex,
                !name.is_empty()
                    && name.len() <= 128
                    && name != "."
                    && name != ".."
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
            )
        } else {
            return Err(InvalidUrl);
        };
        if !valid {
            return Err(InvalidUrl);
        }
        Ok(Self {
            value: String::from(input),
            host: kind,
        })
    }

    /// The meeting service named by an approved link.
    #[must_use]
    pub const fn meeting_destination(&self) -> &'static str {
        match self.host {
            Host::Zoom => "Join in Zoom",
            Host::GoogleMeet => "Join in Google Meet",
            Host::Webex => "Join in Webex",
            _ => "Join in Teams",
        }
    }

    /// A Teams call or chat link, or an Outlook on the web compose link,
    /// for a plain e-mail address. The host and path are fixed; the address
    /// must pass the same plain-address rule as KQL values
    /// ([`crate::files::kql_address`]: ASCII letters, digits and `._+-`
    /// around one `@`) without `%`, so it cannot add parameters, a fragment
    /// or a path. Anything else gets no link.
    #[must_use]
    pub fn contact(kind: Contact, address: &str) -> Option<Self> {
        if !crate::files::kql_address(address) || address.contains('%') {
            return None;
        }

        let (host, path, kind) = match kind {
            Contact::Call => (TEAMS, "/l/call/0/0?users=", Host::Teams),
            Contact::Video => (TEAMS, "/l/call/0/0?withVideo=true&users=", Host::Teams),
            Contact::Chat => (TEAMS, "/l/chat/0/0?users=", Host::Teams),
            Contact::Mail => (OUTLOOK, "/mail/deeplink/compose?to=", Host::Outlook),
        };
        let mut value = String::from(POLICY.get(SCHEME)?);
        value.push_str(POLICY.get(host)?);
        value.push_str(path);
        for character in address.chars() {
            if character == '+' {
                value.push_str("%2B");
            } else {
                value.push(character);
            }
        }
        Some(Self { value, host: kind })
    }
}

fn single_host_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && !label.starts_with("xn--")
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

impl AllowedUrl {
    /// Outlook on the web's new-event compose page. The host and route are
    /// fixed; validate the completed URL before returning it.
    #[must_use]
    pub fn outlook_new_event() -> Option<Self> {
        let mut value = String::from(POLICY.get(SCHEME)?);
        value.push_str(POLICY.get(OUTLOOK)?);
        value.push_str("/calendar/deeplink/compose?path=/calendar/action/compose&rru=addevent");
        Self::new(&value).ok()
    }

    /// Outlook on the web's calendar, for Calendar's app menu. The host and
    /// path are fixed.
    #[must_use]
    pub fn outlook_calendar() -> Option<Self> {
        let mut value = String::from(POLICY.get(SCHEME)?);
        value.push_str(POLICY.get(OUTLOOK)?);
        value.push_str("/calendar/view/day");
        Some(Self {
            value,
            host: Host::Outlook,
        })
    }

    /// Outlook on the web's people page, for People's app menu. The host
    /// and path are fixed.
    #[must_use]
    pub fn outlook_people() -> Option<Self> {
        let mut value = String::from(POLICY.get(SCHEME)?);
        value.push_str(POLICY.get(OUTLOOK)?);
        value.push_str("/people/");
        Some(Self {
            value,
            host: Host::Outlook,
        })
    }
}

/// People's contact links (docs/visual-spec.md, the person "…" menu).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Contact {
    Call,
    /// A Teams call with video on.
    Video,
    Chat,
    Mail,
}

// Separated for the privacy scan, like `POLICY`.
const OFFICE: &str = "\0ms-word\0ms-excel\0ms-powerpoint\0:ofe|u|\0";
const WORD: core::ops::Range<usize> = 1..8;
const EXCEL: core::ops::Range<usize> = 9..17;
const POWERPOINT: core::ops::Range<usize> = 18..31;
const OPEN_FOR_EDIT: core::ops::Range<usize> = 32..39;

/// The Office desktop app for a file, from its extension. Macro-enabled and
/// other formats are not included: they open in the browser.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OfficeApp {
    Word,
    Excel,
    PowerPoint,
}

impl OfficeApp {
    /// Reads the app from a file name's extension (case-insensitive). Names
    /// without a stem or extension, or with an unlisted one, have no app.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let (stem, extension) = name.rsplit_once('.')?;
        if stem.is_empty() || extension.len() > 4 {
            return None;
        }
        let mut lower = [0_u8; 4];
        for (slot, byte) in lower.iter_mut().zip(extension.bytes()) {
            *slot = byte.to_ascii_lowercase();
        }
        match lower.get(..extension.len())? {
            b"doc" | b"docx" => Some(Self::Word),
            b"xls" | b"xlsx" => Some(Self::Excel),
            b"ppt" | b"pptx" => Some(Self::PowerPoint),
            _ => None,
        }
    }

    fn scheme(self) -> Option<&'static str> {
        let range = match self {
            Self::Word => WORD,
            Self::Excel => EXCEL,
            Self::PowerPoint => POWERPOINT,
        };
        core::hint::black_box(OFFICE).get(range)
    }
}

/// An Office URI (`ms-word:ofe|u|<url>` and siblings) that opens a
/// file on a `*.sharepoint.com` host in the desktop app. It can only be built
/// from such an [`AllowedUrl`] plus a file name; the scheme comes
/// from [`OfficeApp`], never from response text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OfficeUri {
    value: String,
    app: OfficeApp,
}

impl OfficeUri {
    /// Builds the Office URI for a file. The name selects the app; the URL's
    /// path must end in the same extension, so a page or folder link never
    /// becomes an Office URI.
    ///
    /// # Errors
    ///
    /// Rejects non-SharePoint hosts, unlisted or mismatched extensions, and
    /// URLs whose characters could change the URI's command or arguments
    /// (`|`, an encoded `|`, double quotes, carets, backticks, braces and any
    /// non-ASCII character).
    pub fn new(url: &AllowedUrl, name: &str) -> Result<Self, InvalidUrl> {
        if !url.is_sharepoint() {
            return Err(InvalidUrl);
        }
        let address = url.as_str();
        if !address.is_ascii()
            || address.contains(['|', '"', '^', '`', '{', '}'])
            || address.to_ascii_lowercase().contains("%7c")
        {
            return Err(InvalidUrl);
        }
        let app = OfficeApp::from_name(name).ok_or(InvalidUrl)?;
        let end = address.find(['?', '#']).unwrap_or(address.len());
        let path = address.get(..end).ok_or(InvalidUrl)?;
        let file = path.rsplit_once('/').map_or(path, |(_, file)| file);
        let (_, name_extension) = name.rsplit_once('.').ok_or(InvalidUrl)?;
        let (_, path_extension) = file.rsplit_once('.').ok_or(InvalidUrl)?;
        if OfficeApp::from_name(file) != Some(app)
            || !path_extension.eq_ignore_ascii_case(name_extension)
        {
            return Err(InvalidUrl);
        }
        let command = core::hint::black_box(OFFICE)
            .get(OPEN_FOR_EDIT)
            .ok_or(InvalidUrl)?;
        let mut value = String::from(app.scheme().ok_or(InvalidUrl)?);
        value.push_str(command);
        value.push_str(address);
        Ok(Self { value, app })
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.value
    }

    #[must_use]
    pub const fn app(&self) -> OfficeApp {
        self.app
    }
}
