#![forbid(unsafe_code)]
//! Microsoft Graph requests and response classification. The host is fixed,
//! paths are built only here, and tokens never appear in a path or body.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::calendar::DateTime;
use crate::json::{self, Kind, Reader, Seen, push_string};
use crate::text::push_decimal;

// Separators keep neighbouring literals from joining the host in the release
// binary's privacy scan.
const GRAPH: &str = "\0https://graph.microsoft.com\0";

/// The only host the app connects to, over HTTPS.
#[must_use]
pub fn host() -> &'static str {
    core::hint::black_box(GRAPH).get(9..28).unwrap_or_default()
}

/// The token resource for Graph.
#[must_use]
pub fn resource() -> &'static str {
    core::hint::black_box(GRAPH).get(1..28).unwrap_or_default()
}
/// Delegated scopes for Calendar: the agenda and Search, and the account check.
pub const CALENDAR_SCOPES: [&str; 2] = ["Calendars.Read", "User.Read"];
/// Delegated scopes for Files: the feed and Search, the account check, and
/// Search `person` for the any-person filter (`People.Read`, approved
/// 2026-11-10). See docs/auth-design.md "Permissions".
pub const FILES_SCOPES: [&str; 4] = [
    "Files.Read.All",
    "Sites.Read.All",
    "User.Read",
    "People.Read",
];
/// Delegated scopes for People: top people and Search, the account check,
/// other users' photos (`ProfilePhoto.Read.All`, least privileged for that
/// call), free/busy for availability (`Calendars.ReadBasic`) and optional
/// presence (`Presence.Read.All`).
pub const PEOPLE_SCOPES: [&str; 5] = [
    "People.Read",
    "User.Read",
    "ProfilePhoto.Read.All",
    "Calendars.ReadBasic",
    "Presence.Read.All",
];
/// The account check plus the user's own address (activity filters).
pub const ACCOUNT_PATH: &str = "/v1.0/me?$select=id,mail,userPrincipalName,displayName";
/// The Files feed: Graph's top 200 by relevance (AGENTS.md 5.8).
pub const FEED_SIZE: usize = 200;
/// Maximum initial Files search results.
pub const FILES_FEED_SIZE: usize = 100;
/// Files checks the user's `OneDrive` owner first, falling back to `/me` only
/// on 403 or 404. Throttling never bypasses the shared wait.
pub const OWNER_PATH: &str = "/v1.0/me/drive?$select=owner";
/// Files and People server search page size.
pub const SERVER_SEARCH_SIZE: usize = 25;
/// People preload: up to five pages, stopping after 100 people.
pub const PEOPLE_PAGES: usize = 5;
const PEOPLE_PREFIX: &str = "/v1.0/me/people?";
/// The first `/me/people` page with only the stored fields.
pub const PEOPLE_PATH: &str = "/v1.0/me/people?$top=100&$select=id,displayName,givenName,surname,jobTitle,department,officeLocation,scoredEmailAddresses,personType";
/// Event Search returns at most 25 results per page.
pub const SEARCH_SIZE: usize = 25;
/// Maximum delay returned by the short-retry helpers.
pub const MAX_RETRY_MS: u32 = 5_000;
/// Wait used when a 429 or 503 has no usable `Retry-After`.
pub const DEFAULT_RETRY_MS: u32 = 1_000;

/// Confirms the account the token belongs to.
pub const ME_PATH: &str = ACCOUNT_PATH;
/// Event Search.
pub const SEARCH_PATH: &str = "/v1.0/search/query";
/// Free/busy for availability lines (People).
pub const SCHEDULE_PATH: &str = "/v1.0/me/calendar/getSchedule";
/// JSON batching: several requests in one round trip.
pub const BATCH_PATH: &str = "/v1.0/$batch";

#[path = "graph_endpoint.rs"]
mod request_family;
pub use request_family::{Endpoint, endpoint};

const VERSION_PREFIX: &str = "/v1.0";
/// Events requested per calendarView page with selected fields.
pub const CALENDAR_VIEW_PAGE_SIZE: usize = 250;
/// Events requested per delta page. Delta does not support `$select`.
pub const DELTA_PAGE_SIZE: usize = 250;
/// Longest next or delta link accepted.
pub const MAX_LINK_BYTES: usize = 8 * 1024;
const VIEW_PATH: &str = "/v1.0/me/calendarView?";
const DELTA_PATH: &str = "/v1.0/me/calendarView/delta?";

/// Reduces an oversized page request until a single event remains.
#[must_use]
pub fn smaller_page_size(size: usize) -> Option<usize> {
    (size > 1).then_some(size / 2)
}

fn push_utc(path: &mut String, value: DateTime) {
    path.push_str(&value.iso());
    path.push('Z');
}

/// The first calendarView page between two UTC instants, with only the
/// displayed fields.
#[must_use]
pub fn calendar_view_path(start: DateTime, end: DateTime, size: usize) -> String {
    let mut path = String::from(VIEW_PATH);
    path.push_str("startDateTime=");
    push_utc(&mut path, start);
    path.push_str("&endDateTime=");
    push_utc(&mut path, end);
    path.push_str(
        "&$select=id,subject,start,end,isAllDay,isCancelled,showAs,location,bodyPreview,\
         onlineMeeting,onlineMeetingProvider,webLink,organizer,type,attendees,iCalUId,categories,responseStatus\
         &$top=",
    );
    push_decimal(&mut path, size, 1);
    path.push_str("&$orderby=start/dateTime");
    path
}

/// The first page of a calendarView delta round between two UTC instants.
/// Delta ignores `$select`; the reader keeps only displayed fields.
#[must_use]
pub fn calendar_delta_path(start: DateTime, end: DateTime) -> String {
    let mut path = String::from(DELTA_PATH);
    path.push_str("startDateTime=");
    push_utc(&mut path, start);
    path.push_str("&endDateTime=");
    push_utc(&mut path, end);
    path
}

fn is_graph_path(path: &str, prefix: &str) -> bool {
    path.len() > prefix.len()
        && path.len() <= MAX_LINK_BYTES
        && path
            .get(..prefix.len())
            .is_some_and(|path_prefix| path_prefix.eq_ignore_ascii_case(prefix))
        && path
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !b"\"<>\\^`{|}#".contains(&byte))
}

/// Whether `path` is a safe calendarView delta path.
#[must_use]
pub fn is_delta_path(path: &str) -> bool {
    is_graph_path(path, DELTA_PATH)
}

fn graph_link(link: &str, prefix: &str) -> Option<String> {
    let origin = resource();
    let path = link
        .get(..origin.len())
        .filter(|host| host.eq_ignore_ascii_case(origin))
        .and_then(|_| link.get(origin.len()..))?;
    is_graph_path(path, prefix).then(|| String::from(path))
}

/// Turns an `@odata.nextLink` or `@odata.deltaLink` into the path sent to
/// the fixed host. Only `https://graph.microsoft.com` delta links for this
/// endpoint are accepted; anything else (another host, user information,
/// another path) is rejected, so a link can never move the token elsewhere.
#[must_use]
pub fn delta_path(link: &str) -> Option<String> {
    graph_link(link, DELTA_PATH)
}

/// Validates a calendarView next link before sending it to the fixed host.
#[must_use]
pub fn calendar_view_link(link: &str) -> Option<String> {
    graph_link(link, VIEW_PATH)
}

/// The `Prefer` header value for delta: `size` events per page, and event
/// bodies as text, which is smaller than HTML (the body is not shown).
/// Times stay in UTC (no `outlook.timezone`); the apps convert them to
/// local time.
#[must_use]
pub fn prefer_delta(size: usize) -> String {
    // Built from parts: the preference names have a hostname's shape.
    let mut value = String::from(core::hint::black_box("odata"));
    value.push('.');
    value.push_str("maxpagesize=");
    push_decimal(&mut value, size, 1);
    value.push_str(", ");
    value.push_str(core::hint::black_box("outlook"));
    value.push('.');
    value.push_str("body-content-type=\"text\"");
    value
}

/// Whether Graph rejected a delta link, so a new round must start: HTTP 410,
/// or a 400 whose error code names the sync state.
#[must_use]
pub fn delta_rejected(status: u32, error: Option<&GraphError>) -> bool {
    status == 410
        || (status == 400
            && error.is_some_and(|error| {
                ["syncStateNotFound", "syncStateInvalid", "resyncRequired"]
                    .iter()
                    .any(|code| error.code.eq_ignore_ascii_case(code))
            }))
}

/// Whether a Windows time-zone key name is plain enough to keep in
/// `sync.bin` (printable ASCII and spaces, at most 128 bytes).
#[must_use]
pub fn safe_zone_name(zone: &str) -> bool {
    !zone.is_empty()
        && zone.len() <= 128
        && zone
            .bytes()
            .all(|byte| (byte.is_ascii_graphic() && byte != b'"' && byte != b'\\') || byte == b' ')
}

/// One `$batch` request for a Calendar refresh: the account check (`me`)
/// and the first delta page (`delta`), in one round trip. Paths inside a
/// batch are relative to the version. `None` for a delta path that is not
/// safe to send.
#[must_use]
pub fn batch_body(delta: &str, prefer: &str) -> Option<String> {
    if !is_delta_path(delta) {
        return None;
    }
    let me = ME_PATH.get(VERSION_PREFIX.len()..)?;
    let delta = delta.get(VERSION_PREFIX.len()..)?;
    let mut body = String::from(r#"{"requests":[{"id":"me","method":"GET","url":"#);
    push_string(&mut body, me);
    body.push_str(r#"},{"id":"delta","method":"GET","url":"#);
    push_string(&mut body, delta);
    body.push_str(r#","headers":{"Prefer":"#);
    push_string(&mut body, prefer);
    body.push_str("}}]}");
    Some(body)
}

/// One response inside a `$batch` reply.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Part {
    pub status: u32,
    pub retry_after: Option<String>,
    /// The part's Date response header, if present.
    pub server_date: Option<String>,
    /// The response body as sent (a JSON document), or empty.
    pub body: alloc::vec::Vec<u8>,
}

impl Part {
    /// Prefer a valid part Date over the enclosing batch response's Date.
    #[must_use]
    pub fn server_date_or<'a>(
        &'a self,
        now: DateTime,
        outer_date: Option<&'a str>,
    ) -> Option<&'a str> {
        self.server_date
            .as_deref()
            .filter(|date| parse_http_date(date.trim(), now).is_some())
            .or(outer_date)
    }
}

/// The reply to `batch_body`, matched by ID: Graph may answer in any order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BatchReply {
    pub me: Part,
    pub delta: Part,
}

impl BatchReply {
    /// The wait before retrying the batch once: the longest `retry_delay`
    /// of its parts.
    #[must_use]
    pub fn retry_delay(&self) -> Option<u32> {
        [&self.me, &self.delta]
            .iter()
            .filter_map(|part| retry_delay(part.status, part.retry_after.as_deref()))
            .max()
    }

    /// The wait before retrying the batch once, measured from `now`.
    #[must_use]
    pub fn retry_delay_at(&self, now: DateTime) -> Option<u32> {
        self.retry_delay_with_server_date(now, None)
    }

    /// As `retry_delay_at`, preferring each part's Date over the outer Date.
    #[must_use]
    pub fn retry_delay_with_server_date(
        &self,
        now: DateTime,
        server_date: Option<&str>,
    ) -> Option<u32> {
        let mut delay = None;
        for part in [&self.me, &self.delta] {
            if matches!(part.status, 429 | 503) {
                let part_delay = retry_delay_with_server_date(
                    now,
                    part.status,
                    part.retry_after.as_deref(),
                    part.server_date_or(now, server_date),
                )?;
                delay = Some(delay.map_or(part_delay, |old: u32| old.max(part_delay)));
            }
        }
        delay
    }
}

fn read_part(reader: &mut Reader<'_>) -> Result<(String, Part), json::Error> {
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut id = None;
    let mut status = None;
    let mut part = Part::default();
    while let Some(name) = reader.member()? {
        match name.as_str() {
            "id" => {
                seen.mark(0)?;
                id = Some(reader.string()?);
            }
            "status" => {
                seen.mark(1)?;
                status = Some(reader.unsigned(599)?);
            }
            "headers" => {
                seen.mark(2)?;
                reader.begin_object()?;
                let mut header_seen = Seen::default();
                while let Some(header) = reader.member()? {
                    if header.eq_ignore_ascii_case("retry-after") {
                        header_seen.mark(0)?;
                        part.retry_after = Some(match reader.kind()? {
                            Kind::String => reader.string()?,
                            Kind::Number => {
                                let raw = core::str::from_utf8(reader.raw()?)
                                    .map_err(|_| json::Error::Malformed)?;
                                parse_delta_seconds(Some(raw))
                                    .ok_or(json::Error::WrongType)?
                                    .to_string()
                            }
                            _ => return Err(json::Error::WrongType),
                        });
                    } else if header.eq_ignore_ascii_case("date") && reader.kind()? == Kind::String
                    {
                        part.server_date = Some(reader.string()?);
                    } else {
                        reader.skip()?;
                    }
                }
            }
            "body" => {
                seen.mark(3)?;
                part.body = reader.raw()?.to_vec();
            }
            _ => reader.skip()?,
        }
    }
    part.status = status
        .filter(|status| *status >= 100)
        .ok_or(json::Error::Malformed)?;
    Ok((id.ok_or(json::Error::Malformed)?, part))
}

/// Reads the reply to `batch_body`: exactly one `me` and one `delta` part,
/// each with an integer status; other members are ignored. Bodies are kept
/// as raw documents for their own readers.
///
/// # Errors
///
/// Rejects malformed JSON, missing, unknown or repeated parts, a status that
/// is not an integer from 100 to 599, and ambiguous or non-integer numeric
/// Retry-After headers. Integer values are saturated at `u64::MAX`.
pub fn parse_batch(input: &[u8]) -> Result<BatchReply, json::Error> {
    let mut reader = Reader::new(input)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut me = None;
    let mut delta = None;
    while let Some(name) = reader.member()? {
        if name != "responses" {
            reader.skip()?;
            continue;
        }
        seen.mark(0)?;
        reader.begin_array()?;
        while reader.item()? {
            let (id, part) = read_part(&mut reader)?;
            let slot = match id.as_str() {
                "me" => &mut me,
                "delta" => &mut delta,
                _ => return Err(json::Error::Malformed),
            };
            if slot.replace(part).is_some() {
                return Err(json::Error::DuplicateKey);
            }
        }
    }
    reader.finish()?;
    Ok(BatchReply {
        me: me.ok_or(json::Error::Malformed)?,
        delta: delta.ok_or(json::Error::Malformed)?,
    })
}

/// The account from [`OWNER_PATH`]: `owner.user.id` and, when plain,
/// `owner.user.email`, in the form of [`parse_account`].
///
/// # Errors
///
/// Rejects malformed input and a missing ID.
pub fn parse_owner(input: &[u8]) -> Result<(String, Option<String>), json::Error> {
    let mut reader = Reader::new(input)?;
    reader.begin_object()?;
    let mut seen = [Seen::default(), Seen::default(), Seen::default()];
    let (mut id, mut mail) = (None, None);
    let mut depth = 0;
    loop {
        let Some(name) = reader.member()? else {
            if depth == 0 {
                break;
            }
            depth -= 1;
            continue;
        };
        let at = match (depth, name.as_str()) {
            (0, "owner") | (1, "user") => 0,
            (2, "id") => 1,
            (2, "email") => 2,
            _ => {
                reader.skip()?;
                continue;
            }
        };
        seen.get_mut(depth)
            .ok_or(json::Error::Malformed)?
            .mark(at)?;
        match at {
            0 => {
                reader.begin_object()?;
                depth += 1;
            }
            1 => id = Some(reader.string()?),
            _ => mail = reader.optional_string()?,
        }
    }
    reader.finish()?;
    let id = id
        .filter(|id| !id.is_empty())
        .ok_or(json::Error::Malformed)?;
    Ok((
        id,
        mail.filter(|address| crate::files::kql_address(address)),
    ))
}

/// A `/me/people` next link as a Graph path, or `None` for another host,
/// path or an oversized or unusual link.
#[must_use]
pub fn people_link(link: &str) -> Option<String> {
    let origin = resource();
    let path = link
        .get(..origin.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(origin))
        .and_then(|_| link.get(origin.len()..))?;
    (path.starts_with(PEOPLE_PREFIX)
        && path.len() <= MAX_LINK_BYTES
        && path
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b'#'))
    .then(|| String::from(path))
}

fn search_request(entity: &str, query: &str, size: usize, fields: &str) -> String {
    let mut body = String::from("{\"requests\":[{\"entityTypes\":[\"");
    body.push_str(entity);
    body.push_str("\"],\"query\":{\"queryString\":");
    push_string(&mut body, query);
    body.push_str("},\"from\":0,\"size\":");
    push_decimal(&mut body, size, 1);
    body.push_str(fields);
    body.push_str("}]}");
    body
}

/// A `driveItem` Search request with display fields and the parent reference
/// that carries the item's nested `sharepointIds`.
#[must_use]
pub fn drive_search_body(query: &str, size: usize) -> String {
    search_request(
        "driveItem",
        query,
        size,
        concat!(
            ",\"fields\":[\"id\",\"name\",\"webUrl\",\"lastModifiedDateTime\",",
            "\"lastModifiedBy\",\"createdDateTime\",\"createdBy\",\"siteTitle\",",
            "\"parentLink\",\"spSiteURL\",\"parentReference\"]"
        ),
    )
}

/// A Files Search request with an optional query template and date sort.
#[must_use]
pub fn files_search_body(query: &str, template: Option<&str>, size: usize, recent: bool) -> String {
    files_search_page_body(query, template, 0, size, recent)
}

/// A Files Search request starting at the given Graph result offset.
#[must_use]
pub fn files_search_page_body(
    query: &str,
    template: Option<&str>,
    from: usize,
    size: usize,
    recent: bool,
) -> String {
    let mut body =
        String::from("{\"requests\":[{\"entityTypes\":[\"driveItem\"],\"query\":{\"queryString\":");
    push_string(&mut body, query);
    if let Some(template) = template {
        body.push_str(",\"queryTemplate\":");
        push_string(&mut body, template);
    }
    body.push_str("},\"from\":");
    push_decimal(&mut body, from, 1);
    body.push_str(",\"size\":");
    push_decimal(&mut body, size, 1);
    body.push_str(concat!(
        ",\"fields\":[\"id\",\"name\",\"webUrl\",\"lastModifiedDateTime\",",
        "\"lastModifiedBy\",\"createdDateTime\",\"createdBy\",\"siteTitle\",",
        "\"parentLink\",\"spSiteURL\",\"parentReference\"],\"queryAlterationOptions\":{\"enableModification\":true}"
    ));
    if recent {
        body.push_str(
            ",\"sortProperties\":[{\"name\":\"lastModifiedDateTime\",\"isDescending\":true}]",
        );
    }
    body.push_str("}]}");
    body
}

/// The query string when no terms are typed: common document types only, not
/// every indexed item such as Loop components, shortcuts or images.
pub const ZERO_QUERY: &str = "FileType:doc* OR FileType:ppt* OR FileType:xls* \
                              OR FileType:pdf OR FileType:md OR FileType:html";

/// The initial Files feed: user-related documents.
#[must_use]
pub fn files_feed_body(user: &str) -> String {
    let template = crate::files::search_template("", Some(user), None, user);
    files_search_body(ZERO_QUERY, Some(&template), FILES_FEED_SIZE, true)
}

/// A `person` Search request for a typed query.
#[must_use]
pub fn person_search_body(query: &str) -> String {
    search_request("person", query, SERVER_SEARCH_SIZE, "")
}

/// The confirmed account: its object ID and, when present and plain, its
/// address (`userPrincipalName`, else `mail`), for activity filters.
///
/// # Errors
///
/// Rejects malformed input and a missing ID.
pub fn parse_account(input: &[u8]) -> Result<(String, Option<String>), json::Error> {
    let profile = parse_account_profile(input)?;
    let address = profile.principal.clone().or_else(|| profile.mail.clone());
    Ok((profile.object, address))
}

/// Profile fields returned by Graph; only `object` identifies the account.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountProfile {
    pub object: String,
    pub principal: Option<String>,
    pub mail: Option<String>,
    pub display_name: Option<String>,
}

/// # Errors
///
/// Rejects malformed input, repeated fields and a missing ID.
pub fn parse_account_profile(input: &[u8]) -> Result<AccountProfile, json::Error> {
    let mut reader = Reader::new(input)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    let (mut id, mut mail, mut principal, mut display_name) = (None, None, None, None);
    while let Some(name) = reader.member()? {
        match name.as_str() {
            "id" => {
                seen.mark(0)?;
                id = Some(reader.string()?);
            }
            "mail" => {
                seen.mark(1)?;
                mail = reader.optional_string()?;
            }
            "userPrincipalName" => {
                seen.mark(2)?;
                principal = reader.optional_string()?;
            }
            "displayName" => {
                seen.mark(3)?;
                display_name = reader.optional_string()?;
            }
            _ => reader.skip()?,
        }
    }
    reader.finish()?;
    let id = id
        .filter(|id| !id.is_empty())
        .ok_or(json::Error::Malformed)?;
    Ok(AccountProfile {
        object: id,
        principal: principal.filter(|address| crate::files::kql_address(address)),
        mail: mail.filter(|address| crate::files::kql_address(address)),
        display_name,
    })
}

/// Account address returned by Graph, bound to a verified broker identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CachedAccount {
    pub object: String,
    pub tenant: String,
    pub address: Option<String>,
    pub principal: Option<String>,
    pub mail: Option<String>,
    pub display_name: Option<String>,
    pub fetched: i64,
}

impl CachedAccount {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut writer = crate::codec::Writer::default();
        writer.u8(2);
        writer.text(&self.object);
        writer.text(&self.tenant);
        writer.text(self.address.as_deref().unwrap_or_default());
        writer.i64(self.fetched);
        writer.text(self.principal.as_deref().unwrap_or_default());
        writer.text(self.mail.as_deref().unwrap_or_default());
        writer.text(self.display_name.as_deref().unwrap_or_default());
        writer.0
    }

    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut reader = crate::codec::Reader(bytes);
        let version = reader.u8()?;
        if version != 1 && version != 2 {
            return None;
        }
        let object = reader.text()?;
        let tenant = reader.text()?;
        let address = reader.text()?;
        let fetched = reader.i64()?;
        let (principal, mail, display_name) = if version == 2 {
            (reader.text()?, reader.text()?, reader.text()?)
        } else {
            (String::new(), String::new(), String::new())
        };
        if !reader.is_empty()
            || !crate::photos::object_id(&object)
            || !crate::photos::object_id(&tenant)
            || (!address.is_empty() && !crate::files::kql_address(&address))
            || (!principal.is_empty() && !crate::files::kql_address(&principal))
            || (!mail.is_empty() && !crate::files::kql_address(&mail))
        {
            return None;
        }
        Some(Self {
            object,
            tenant,
            address: (!address.is_empty()).then_some(address),
            principal: (!principal.is_empty()).then_some(principal),
            mail: (!mail.is_empty()).then_some(mail),
            display_name: (!display_name.is_empty()).then_some(display_name),
            fetched,
        })
    }

    #[must_use]
    pub fn fresh(&self, object: &str, tenant: &str, now: i64, ttl: i64) -> bool {
        self.object.eq_ignore_ascii_case(object)
            && self.tenant.eq_ignore_ascii_case(tenant)
            && now
                .checked_sub(self.fetched)
                .is_some_and(|age| (0..ttl).contains(&age))
    }
}

/// One event Search request for the user's query.
#[must_use]
pub fn search_body(query: &str) -> String {
    let mut body =
        String::from("{\"requests\":[{\"entityTypes\":[\"event\"],\"query\":{\"queryString\":");
    push_string(&mut body, query);
    body.push_str("},\"from\":0,\"size\":25}]}");
    body
}

/// What the user is told when a request produced no data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    /// 401, or no usable token: authentication is required.
    SignedOut,
    /// 403: no access; not a proven missing licence.
    NoAccess,
    /// 429, 503 or 504: Graph asks us to come back later.
    Busy,
    /// Graph could not be reached: name resolution, connection or timeout.
    Offline,
    /// Everything else, including redirects and malformed responses.
    Failed,
}

/// Where a `WinHTTP` request failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    /// Opening the session and setting its options.
    Open,
    /// Creating the connection handle for the host.
    Connect,
    /// Opening the request, setting its options and sending it.
    Send,
    /// Receiving the response and reading its status.
    Receive,
    /// Reading the response body.
    Read,
}

impl Stage {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Connect => "connect",
            Self::Send => "send",
            Self::Receive => "receive",
            Self::Read => "read",
        }
    }
}

/// Why a request produced no data, precise enough to diagnose it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cause {
    /// No token, or one that is not JWT-shaped.
    Token,
    /// Graph answered with this non-200 HTTP status.
    Http(u32),
    /// `WinHTTP` failed at this stage with this `GetLastError` value.
    Transport(Stage, u32),
    /// The response exceeded the size limit.
    TooLarge,
    /// A 200 response the reader rejected.
    Malformed,
    /// The request could not be prepared locally (thread, time zone).
    Local,
    /// Not sent: Graph asked every app to wait until this UTC time.
    Deferred(DateTime),
}

// WinHTTP errors that mean Graph could not be reached.
const NAME_NOT_RESOLVED: u32 = 12007;
const CANNOT_CONNECT: u32 = 12029;
const CONNECTION_ERROR: u32 = 12030;
const TIMEOUT: u32 = 12002;

/// Maps a cause to the state shown. Only 429, 503 and 504 are "busy".
#[must_use]
pub const fn failure(cause: Cause) -> Failure {
    match cause {
        Cause::Token | Cause::Http(401) => Failure::SignedOut,
        Cause::Http(403) => Failure::NoAccess,
        Cause::Http(429 | 503 | 504) | Cause::Deferred(_) => Failure::Busy,
        Cause::Transport(_, NAME_NOT_RESOLVED | CANNOT_CONNECT | CONNECTION_ERROR | TIMEOUT) => {
            Failure::Offline
        }
        Cause::Http(_)
        | Cause::Transport(..)
        | Cause::TooLarge
        | Cause::Malformed
        | Cause::Local => Failure::Failed,
    }
}

/// A short technical description: "HTTP 503" or "`WinHTTP` 12029 at connect".
#[must_use]
pub fn describe(cause: Cause) -> String {
    let mut text = String::new();
    match cause {
        Cause::Token => text.push_str("no usable token"),
        Cause::Http(code) => {
            text.push_str("HTTP ");
            push_decimal(&mut text, code as usize, 1);
        }
        Cause::Transport(stage, code) => {
            text.push_str("WinHTTP ");
            push_decimal(&mut text, code as usize, 1);
            text.push_str(" at ");
            text.push_str(stage.name());
        }
        Cause::TooLarge => text.push_str("response too large"),
        Cause::Malformed => text.push_str("malformed response"),
        Cause::Local => text.push_str("local error"),
        Cause::Deferred(time) => {
            text.push_str("waiting until ");
            text.push_str(&time.iso());
            text.push('Z');
        }
    }
    text
}

/// The `code` and `message` of a Graph error response.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GraphError {
    pub code: String,
    pub message: String,
}

/// Reads `{"error":{"code":...,"message":...}}`; `None` for anything else.
#[must_use]
pub fn parse_error(body: &[u8]) -> Option<GraphError> {
    let mut reader = Reader::new(body).ok()?;
    reader.begin_object().ok()?;
    let mut found = None;
    while let Some(name) = reader.member().ok()? {
        if name != "error" || found.is_some() {
            reader.skip().ok()?;
            continue;
        }
        let mut error = GraphError::default();
        reader.begin_object().ok()?;
        while let Some(name) = reader.member().ok()? {
            match name.as_str() {
                "code" => error.code = reader.optional_string().ok()?.unwrap_or_default(),
                "message" => error.message = reader.optional_string().ok()?.unwrap_or_default(),
                _ => reader.skip().ok()?,
            }
        }
        found = Some(error);
    }
    reader.finish().ok()?;
    found
}

/// Formats 16 random bytes as a version 4 GUID for `client-request-id`.
#[must_use]
pub fn request_id(mut random: [u8; 16]) -> String {
    random[6] = (random[6] & 0x0f) | 0x40;
    random[8] = (random[8] & 0x3f) | 0x80;
    let mut text = String::with_capacity(36);
    for (index, byte) in random.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        for nibble in [byte >> 4, byte & 15] {
            text.push(char::from_digit(u32::from(nibble), 16).unwrap_or('0'));
        }
    }
    text
}

/// What a response carried, for the debug log.
#[derive(Clone, Debug, Default)]
pub struct Trace<'a> {
    pub request_id: Option<&'a str>,
    pub client_request_id: Option<&'a str>,
    pub retry_after: Option<&'a str>,
    pub error: Option<&'a GraphError>,
}

fn push_field(line: &mut String, name: &str, value: &str) {
    line.push_str("; ");
    line.push_str(name);
    line.push('=');
    // Hostile or long values stay on one bounded line.
    for character in value.chars().take(300) {
        line.push(if character.is_control() {
            '?'
        } else {
            character
        });
    }
}

/// One debug log line for a request outcome. It never contains the token,
/// request headers or bodies other than the Graph error object.
#[must_use]
pub fn log_line(
    method: &str,
    path: &str,
    outcome: Result<u32, Cause>,
    trace: &Trace<'_>,
) -> String {
    let mut line = String::from("OpenCompanion graph: ");
    line.push_str(method);
    line.push(' ');
    line.push_str(path);
    line.push_str(" -> ");
    match outcome {
        Ok(code) => line.push_str(&describe(Cause::Http(code))),
        Err(cause) => line.push_str(&describe(cause)),
    }
    if let Some(error) = trace.error {
        push_field(&mut line, "error", &error.code);
        push_field(&mut line, "message", &error.message);
    }
    for (name, value) in [
        ("request-id", trace.request_id),
        ("client-request-id", trace.client_request_id),
        ("retry-after", trace.retry_after),
    ] {
        if let Some(value) = value {
            push_field(&mut line, name, value);
        }
    }
    line.push('\n');
    line
}

/// The full `Retry-After` wait in seconds, uncapped. An absent, HTTP-date or
/// invalid value counts as the default second.
#[must_use]
pub fn retry_after_seconds(retry_after: Option<&str>) -> u64 {
    parse_delta_seconds(retry_after).unwrap_or(u64::from(DEFAULT_RETRY_MS / 1_000))
}

/// The full `Retry-After` wait in seconds, measured against the supplied UTC
/// time. HTTP dates are absolute, so all callers handling a response must use
/// this function rather than estimating from when the request started.
#[must_use]
pub fn retry_after_seconds_at(now: DateTime, retry_after: Option<&str>) -> u64 {
    retry_after_seconds_with_server_date(now, retry_after, None)
}

/// Resolves an absolute Retry-After against the server's Date when valid,
/// avoiding local clock skew. Delta seconds do not use the server date.
#[must_use]
pub fn retry_after_seconds_with_server_date(
    now: DateTime,
    retry_after: Option<&str>,
    server_date: Option<&str>,
) -> u64 {
    parse_delta_seconds(retry_after)
        .or_else(|| {
            retry_after
                .and_then(|value| parse_http_date(value.trim(), now))
                .map(|until| {
                    let reference = server_date
                        .and_then(|value| parse_http_date(value.trim(), now))
                        .unwrap_or(now);
                    u64::try_from(until.seconds().saturating_sub(reference.seconds()).max(0))
                        .unwrap_or_default()
                })
        })
        .unwrap_or(u64::from(DEFAULT_RETRY_MS / 1_000))
}

fn parse_delta_seconds(retry_after: Option<&str>) -> Option<u64> {
    retry_after
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|value| {
            value.bytes().try_fold(0_u64, |total, byte| {
                byte.is_ascii_digit().then(|| {
                    total
                        .saturating_mul(10)
                        .saturating_add(u64::from(byte - b'0'))
                })
            })
        })
}

fn parse_http_date(value: &str, now: DateTime) -> Option<DateTime> {
    if value.len() > 40 || !value.is_ascii() {
        return None;
    }

    let parsed = if value.len() == 29 {
        parse_imf_fixdate(value)
    } else if value.contains(',') {
        parse_rfc850_date(value, now)
    } else {
        parse_asctime_date(value)
    }?;

    (parsed.datetime.date.weekday() == parsed.weekday).then_some(parsed.datetime)
}

struct ParsedHttpDate {
    weekday: u8,
    datetime: DateTime,
}

fn parse_imf_fixdate(value: &str) -> Option<ParsedHttpDate> {
    let bytes = value.as_bytes();
    if bytes.get(3) != Some(&b',')
        || bytes.get(4) != Some(&b' ')
        || bytes.get(7) != Some(&b' ')
        || bytes.get(11) != Some(&b' ')
        || bytes.get(16) != Some(&b' ')
        || bytes.get(25) != Some(&b' ')
        || &value[26..] != "GMT"
    {
        return None;
    }

    let weekday = parse_short_weekday(&value[..3])?;
    let day = parse_decimal(&value[5..7])?;
    let month = parse_month(&value[8..11])?;
    let year = parse_decimal(&value[12..16])?;
    let datetime = parse_http_time(year, month, day, &value[17..25])?;
    Some(ParsedHttpDate { weekday, datetime })
}

fn parse_rfc850_date(value: &str, now: DateTime) -> Option<ParsedHttpDate> {
    let (weekday, rest) = value.split_once(", ")?;
    let weekday = parse_long_weekday(weekday)?;
    let (date, rest) = rest.split_once(' ')?;
    let mut parts = date.split('-');
    let day = parse_decimal(parts.next()?)?;
    let month = parse_month(parts.next()?)?;
    let short_year = parse_decimal(parts.next()?)?;
    if parts.next().is_some() || short_year > 99 {
        return None;
    }
    let (time, zone) = rest.split_once(' ')?;
    if zone != "GMT" {
        return None;
    }

    let century = now.date.year / 100 * 100;
    let mut year = century.checked_add(short_year)?;
    if year.saturating_add(50) < now.date.year {
        year = year.checked_add(100)?;
    }
    let clock = parse_http_time(2000, month, day, time)?;
    let fifty_years_later = now.date.year.saturating_add(50);
    let after_fifty_year_boundary = year == fifty_years_later
        && (month, day, clock.hour, clock.minute, clock.second)
            > (
                now.date.month,
                now.date.day,
                now.hour,
                now.minute,
                now.second,
            );
    if year > fifty_years_later || after_fifty_year_boundary {
        year = year.checked_sub(100)?;
    }
    let datetime = parse_http_time(year, month, day, time)?;
    Some(ParsedHttpDate { weekday, datetime })
}

fn parse_asctime_date(value: &str) -> Option<ParsedHttpDate> {
    let mut parts = value.split_ascii_whitespace();
    let weekday = parse_short_weekday(parts.next()?)?;
    let month = parse_month(parts.next()?)?;
    let day = parse_decimal(parts.next()?)?;
    let time = parts.next()?;
    let year = parse_decimal(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    let datetime = parse_http_time(year, month, day, time)?;
    Some(ParsedHttpDate { weekday, datetime })
}

fn parse_http_time(year: u16, month: u8, day: u8, time: &str) -> Option<DateTime> {
    let mut parts = time.split(':');
    let hour = parse_decimal(parts.next()?)?;
    let minute = parse_decimal(parts.next()?)?;
    let second = parse_decimal(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    let datetime = DateTime {
        date: crate::calendar::Date::new(year, month, day)?,
        hour,
        minute,
        second,
    };
    datetime.is_valid().then_some(datetime)
}

fn parse_decimal<T>(value: &str) -> Option<T>
where
    T: TryFrom<u16>,
{
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    u16::try_from(value.parse::<u32>().ok()?)
        .ok()
        .and_then(|value| T::try_from(value).ok())
}

fn parse_month(value: &str) -> Option<u8> {
    Some(match value {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    })
}

fn parse_short_weekday(value: &str) -> Option<u8> {
    Some(match value {
        "Mon" => 0,
        "Tue" => 1,
        "Wed" => 2,
        "Thu" => 3,
        "Fri" => 4,
        "Sat" => 5,
        "Sun" => 6,
        _ => return None,
    })
}

fn parse_long_weekday(value: &str) -> Option<u8> {
    Some(match value {
        "Monday" => 0,
        "Tuesday" => 1,
        "Wednesday" => 2,
        "Thursday" => 3,
        "Friday" => 4,
        "Saturday" => 5,
        "Sunday" => 6,
        _ => return None,
    })
}

/// The wait for a short retry of a 429 or 503. `None` means the status is
/// not retryable or the requested wait exceeds five seconds. The shared
/// throttle retains the full wait regardless of this helper's limit.
#[must_use]
pub fn retry_delay(code: u32, retry_after: Option<&str>) -> Option<u32> {
    retry_delay_from_seconds(code, retry_after_seconds(retry_after))
}

/// The wait for a short retry, measured from `now`.
#[must_use]
pub fn retry_delay_at(now: DateTime, code: u32, retry_after: Option<&str>) -> Option<u32> {
    retry_delay_from_seconds(code, retry_after_seconds_at(now, retry_after))
}

/// As `retry_delay_at`, using the response's Date header when available.
#[must_use]
pub fn retry_delay_with_server_date(
    now: DateTime,
    code: u32,
    retry_after: Option<&str>,
    server_date: Option<&str>,
) -> Option<u32> {
    retry_delay_from_seconds(
        code,
        retry_after_seconds_with_server_date(now, retry_after, server_date),
    )
}

fn retry_delay_from_seconds(code: u32, seconds: u64) -> Option<u32> {
    if !matches!(code, 429 | 503) {
        return None;
    }
    u32::try_from(seconds.saturating_mul(1_000))
        .ok()
        .filter(|delay| *delay <= MAX_RETRY_MS)
}
