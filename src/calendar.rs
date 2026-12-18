#![forbid(unsafe_code)]

#[path = "calendar_dates.rs"]
mod dates;
#[path = "calendar_invitees.rs"]
mod invitees;
#[path = "calendar_summary.rs"]
mod summary;

pub use dates::{Date, DateTime};
pub use summary::{
    MeetingSummary, SummaryAction, meeting_summary, next_summary_change, summary_action,
};

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::json::{self, Reader, Seen};
use crate::text::{neutralize as display_text, push_decimal};
use crate::url::AllowedUrl;

/// Events in a fixture page, one Search page and one displayed day.
pub const MAX_EVENTS: usize = 25;
/// Events kept in the Calendar store: every event of the delta window.
pub const MAX_STORED_EVENTS: usize = 1000;
/// Items accepted in one calendarView or delta page.
pub const MAX_PAGE_ITEMS: usize = 250;
/// Longest event ID accepted; Graph IDs are about 150 characters.
pub const MAX_ID_BYTES: usize = 512;
/// Attendees kept per event; the rest are counted ("and N more").
pub const MAX_ATTENDEES: usize = 50;

// Keep Graph field names separate in the release binary's privacy scan.
const GRAPH_FIELDS: &str = "\0dateTime\0timeZone\0@odata.nextLink\0@odata.deltaLink\0";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Availability {
    Free,
    Tentative,
    Busy,
    OutOfOffice,
    WorkingElsewhere,
    Unknown,
}

impl Availability {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Free => "Free",
            Self::Tentative => "Tentative",
            Self::Busy => "Busy",
            Self::OutOfOffice => "Out of office",
            Self::WorkingElsewhere => "Working elsewhere",
            Self::Unknown => "Availability unknown",
        }
    }

    /// The Graph `showAs` value, used by the cache.
    #[must_use]
    pub const fn graph(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Tentative => "tentative",
            Self::Busy => "busy",
            Self::OutOfOffice => "oof",
            Self::WorkingElsewhere => "workingElsewhere",
            Self::Unknown => "unknown",
        }
    }

    fn from_graph(value: Option<&str>) -> Self {
        match value {
            Some("free") => Self::Free,
            Some("tentative") => Self::Tentative,
            Some("busy") => Self::Busy,
            Some("oof") => Self::OutOfOffice,
            Some("workingElsewhere") => Self::WorkingElsewhere,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Link {
    Allowed(AllowedUrl),
    Unavailable(String),
}

/// One invitee of an event: only what People shows ("Invited to this
/// meeting"). The stable ID is derived from the lowercased address.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Attendee {
    pub id: String,
    pub name: String,
    pub address: String,
    /// The invitee's answer (`status.response`), for the card's badges.
    pub response: Response,
}

/// An attendee's answer to an invitation.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Response {
    #[default]
    None,
    Organizer,
    Accepted,
    Tentative,
    Declined,
}

impl Response {
    #[must_use]
    pub fn from_graph(value: &str) -> Self {
        match value {
            "organizer" => Self::Organizer,
            "accepted" => Self::Accepted,
            "tentativelyAccepted" => Self::Tentative,
            "declined" => Self::Declined,
            _ => Self::None,
        }
    }

    #[must_use]
    pub const fn graph(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Organizer => "organizer",
            Self::Accepted => "accepted",
            Self::Tentative => "tentativelyAccepted",
            Self::Declined => "declined",
        }
    }

    /// The words read with an invitee (badges are never colour alone).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "no response",
            Self::Organizer => "organizer",
            Self::Accepted => "accepted",
            Self::Tentative => "tentative",
            Self::Declined => "declined",
        }
    }
}

/// An event time: the local wall time it is shown at and its UTC instant.
/// All-day dates are floating: both are the date itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Time {
    pub local: DateTime,
    pub utc: DateTime,
}

/// Turns a Graph time, its `timeZone` and the all-day flag into a [`Time`].
pub type TimeReader<'a> = dyn Fn(&str, &str, bool) -> Result<Time, Error> + 'a;

/// Reads Graph's and the store's times, which are UTC (`timeZone` "UTC", or
/// `tzone://Microsoft/Utc` on incremental delta pages), and shows them in
/// local wall time through `to_local` (the current Windows time zone in the
/// apps).
pub fn from_utc(
    to_local: impl Fn(DateTime) -> Option<DateTime>,
) -> impl Fn(&str, &str, bool) -> Result<Time, Error> {
    move |text, zone, all_day| {
        if zone != "UTC" && zone != "tzone://Microsoft/Utc" {
            return Err(Error::TimeZone);
        }
        let value = DateTime::parse(text.strip_suffix('Z').unwrap_or(text))?;
        if all_day {
            return Ok(Time {
                local: value,
                utc: value,
            });
        }
        Ok(Time {
            local: to_local(value).ok_or(Error::DateTime)?,
            utc: value,
        })
    }
}

/// Reads wall times in the zone named `zone` (the synthetic fixture), and
/// finds their UTC instants through `to_utc`.
pub fn from_wall<'a>(
    zone: &'a str,
    to_utc: impl Fn(DateTime) -> Option<DateTime> + 'a,
) -> impl Fn(&str, &str, bool) -> Result<Time, Error> + 'a {
    move |text, name, all_day| {
        if name != zone {
            return Err(Error::TimeZone);
        }
        let value = DateTime::parse(text)?;
        if all_day {
            return Ok(Time {
                local: value,
                utc: value,
            });
        }
        Ok(Time {
            local: value,
            utc: to_utc(value).ok_or(Error::DateTime)?,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Event {
    /// Graph's event ID; empty where the source has none (fixtures, Search).
    pub id: String,
    /// `iCalUId`: the event's identity across calendarView, the store and
    /// Search (one per occurrence). Search results are matched to events by
    /// it alone; empty when absent or not a plain bounded token.
    pub uid: String,
    /// Local wall times, for labels and the day grid.
    pub start: DateTime,
    pub end: DateTime,
    /// UTC instants, for duration, overlap, emptiness and "now" (for an
    /// all-day event, the floating dates).
    pub utc_start: DateTime,
    pub utc_end: DateTime,
    pub all_day: bool,
    pub cancelled: bool,
    /// The signed-in user's response, or `None` when it is unavailable.
    pub self_response: Option<Response>,
    pub subject: String,
    pub location: Option<String>,
    /// Category names in Graph order, bounded independently of event text.
    pub categories: Vec<String>,
    pub availability: Availability,
    /// The signed-in user's response to the invitation.
    pub response: Response,
    pub join: Option<Link>,
    pub outlook: Option<Link>,
    /// At most [`MAX_ATTENDEES`], in Graph's order.
    pub attendees: Vec<Attendee>,
    /// Attendees beyond those kept.
    pub more_attendees: u32,
    /// The organizer's display name (`organizer.emailAddress.name`).
    pub organizer: Option<String>,
    /// The organizer's address, empty in older name-only caches.
    pub organizer_address: String,
    /// An occurrence or exception of a series (`type`).
    pub recurring: bool,
}

/// Whether a range is displayable: a timed event lasts some time (its UTC
/// end is after its start), so a meeting from 02:00 summer time to 02:00
/// standard time is one hour, not empty; an all-day event covers at least
/// one date.
fn displayable(start: Time, end: Time, all_day: bool) -> bool {
    if all_day {
        start.local < end.local
    } else {
        start.utc < end.utc
    }
}

impl Event {
    /// The end used to lay the event out on the wall-clock grid: the local
    /// end, or, when the wall clock reads backwards or stands still across
    /// the repeated autumn hour, the start plus the elapsed UTC time (at
    /// least a minute). Labels keep the real start and end.
    #[must_use]
    pub fn layout_end(&self) -> DateTime {
        if self.start < self.end {
            return self.end;
        }
        let elapsed = (self.utc_end.seconds() - self.utc_start.seconds()).max(60);
        self.start
            .saturating_add(u64::try_from(elapsed).unwrap_or(60))
    }

    #[must_use]
    pub fn occurs_on(&self, date: Date) -> bool {
        self.start.date <= date
            && (self.end.date > date
                || (self.end.date == date
                    && (self.end.hour != 0 || self.end.minute != 0 || self.end.second != 0)))
    }
}

/// One change from a delta page.
#[derive(Clone, Debug, Eq, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "Changes live for one page; boxing every event costs code for no saving"
)]
pub enum Change {
    /// A new or changed event, replacing any event with the same ID.
    Upsert(Event),
    /// The event with this ID was deleted, or left the window. Graph items
    /// that cannot be displayed are also removed, so they never block a sync.
    Remove(String),
}

/// Where a delta page says to continue: a validated Graph path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PageLink {
    /// More pages follow in this round.
    Next(String),
    /// The round is complete; the link asks for later changes.
    Delta(String),
}

/// One calendarView delta page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeltaPage {
    pub changes: Vec<Change>,
    pub link: PageLink,
    /// A partial update or series master cannot establish the concrete view.
    pub reconcile: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Calendar {
    pub events: Vec<Event>,
    pub first_page_only: bool,
    pub cached_at: Option<DateTime>,
    /// The stored dataset was fetched with the self-response field.
    pub response_schema: bool,
    /// False for stores written before event categories were retained.
    pub categories_complete: bool,
}

impl Calendar {
    pub fn events_on(&self, date: Date) -> impl Iterator<Item = &Event> {
        self.events
            .iter()
            .filter(move |event| event.occurs_on(date))
    }

    /// Appends a range page and keeps events in start order.
    ///
    /// # Errors
    ///
    /// Returns `TooManyEvents` when the range limit would be exceeded.
    pub fn append_page(&mut self, mut page: Self) -> Result<(), Error> {
        if self.events.len().saturating_add(page.events.len()) > MAX_STORED_EVENTS {
            return Err(Error::TooManyEvents);
        }
        self.events.append(&mut page.events);
        self.first_page_only = page.first_page_only;
        sort(&mut self.events);
        Ok(())
    }

    /// Applies delta changes by event ID and keeps events in start order.
    /// On error the calendar may hold part of the changes; callers discard it.
    ///
    /// # Errors
    ///
    /// Returns `TooManyEvents` when the store limit would be exceeded.
    pub fn apply(&mut self, changes: Vec<Change>) -> Result<(), Error> {
        for change in changes {
            match change {
                Change::Upsert(event) => {
                    if let Some(existing) = self.events.iter_mut().find(|item| item.id == event.id)
                    {
                        *existing = event;
                    } else if self.events.len() < MAX_STORED_EVENTS {
                        self.events.push(event);
                    } else {
                        return Err(Error::TooManyEvents);
                    }
                }
                Change::Remove(id) => self.events.retain(|item| item.id != id),
            }
        }
        sort(&mut self.events);
        Ok(())
    }

    /// Whether event `index` shows an inline Join at `now` (UTC), by
    /// docs/visual-spec.md "Join timing": an allowed join link on a timed,
    /// not cancelled event, during `[start, end)` or the inclusive 15-minute
    /// approach; earlier too when `now` is strictly after the end of the
    /// event immediately before it (with none before it, any time before
    /// its start). There is no grace period after the end.
    #[must_use]
    pub fn joinable(&self, index: usize, now: DateTime) -> bool {
        let Some(event) = self.events.get(index) else {
            return false;
        };
        if event.all_day
            || event.cancelled
            || !matches!(event.join, Some(Link::Allowed(_)))
            || now >= event.utc_end
        {
            return false;
        }
        let (start, now) = (event.utc_start.seconds(), now.seconds());
        if now >= start - 15 * 60 {
            return true;
        }
        // The end of the immediately preceding timed event.
        self.events
            .iter()
            .filter(|other| !other.all_day && !other.cancelled && other.utc_end.seconds() <= start)
            .map(|other| other.utc_end.seconds())
            .max()
            .is_none_or(|previous| now > previous)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Json(json::Error),
    MissingField,
    WrongType,
    DateTime,
    TimeZone,
    TooManyEvents,
    InvalidRange,
    Fixture,
}

impl From<json::Error> for Error {
    fn from(value: json::Error) -> Self {
        Self::Json(value)
    }
}

/// Where a calendar document came from. The store uses the Graph response
/// format with only displayed fields, IDs, links and its refresh time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    /// A Graph response (or synthetic fixture): links are checked and kept.
    Graph,
    /// The store read for the first frame: links are dropped, because
    /// actions wait until a refresh has confirmed the account.
    Cache,
    /// The store read by the refresh after the account is confirmed: links
    /// are checked again and kept, as for Graph.
    Store,
}

fn graph_field(index: usize) -> &'static str {
    let range = match index {
        0 => 1..9,
        1 => 10..18,
        2 => 19..34,
        _ => 35..51,
    };
    GRAPH_FIELDS.get(range).unwrap_or_default()
}

fn link(value: &str, teams_only: bool) -> Link {
    match AllowedUrl::new(value) {
        Ok(url) if !teams_only || url.is_teams() => Link::Allowed(url),
        _ => Link::Unavailable(display_text(value)),
    }
}

/// Reads `{"dateTime": ..., "timeZone": ...}`.
fn timestamp(reader: &mut Reader<'_>) -> Result<(String, String), Error> {
    reader.begin_object()?;
    let mut seen = Seen::default();
    let (mut time, mut zone) = (None, None);
    while let Some(name) = reader.member()? {
        if name == graph_field(0) {
            seen.mark(0)?;
            time = Some(reader.string()?);
        } else if name == graph_field(1) {
            seen.mark(1)?;
            zone = Some(reader.string()?);
        } else {
            reader.skip()?;
        }
    }
    Ok((
        time.ok_or(Error::MissingField)?,
        zone.ok_or(Error::MissingField)?,
    ))
}

/// Reads one member object and keeps only its `name` string.
fn nested_text(reader: &mut Reader<'_>, name: &str) -> Result<Option<String>, Error> {
    if reader.null()? {
        return Ok(None);
    }
    if reader.kind()? == json::Kind::String {
        return reader.string().map(Some).map_err(Error::from);
    }
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut value = None;
    while let Some(member) = reader.member()? {
        if member == name {
            seen.mark(0)?;
            value = reader.optional_string()?;
        } else {
            reader.skip()?;
        }
    }
    Ok(value)
}

/// The event members read from Graph, the cache and Search results.
#[derive(Default)]
struct Fields {
    start: Option<(String, String)>,
    end: Option<(String, String)>,
    all_day: Option<bool>,
    cancelled: Option<bool>,
    subject: Option<String>,
    location: Option<String>,
    preview: Option<String>,
    categories: Vec<String>,
    show_as: Option<String>,
    response: Option<String>,
    join: Option<String>,
    provider: Option<String>,
    web_link: Option<String>,
    id: Option<String>,
    uid: String,
    attendees: Vec<Attendee>,
    more_attendees: u32,
    organizer: Option<String>,
    organizer_address: String,
    kind: Option<String>,
    removed: bool,
}

const MEMBERS: [&str; 20] = [
    "start",
    "end",
    "isAllDay",
    "isCancelled",
    "subject",
    "location",
    "showAs",
    "onlineMeeting",
    "onlineMeetingProvider",
    "webLink",
    "id",
    "attendees",
    "attendeesMore",
    "organizer",
    "type",
    "iCalUId",
    "@removed",
    "bodyPreview",
    "categories",
    "responseStatus",
];

/// Whether an identifier is a plain bounded token (Graph IDs, `iCalUId`).
fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID_BYTES && id.bytes().all(|byte| byte.is_ascii_graphic())
}

impl Fields {
    fn read(reader: &mut Reader<'_>) -> Result<Self, Error> {
        reader.begin_object()?;
        let mut fields = Self::default();
        let mut seen = Seen::default();
        while let Some(name) = reader.member()? {
            let Some(index) = MEMBERS.iter().position(|member| *member == name) else {
                reader.skip()?;
                continue;
            };
            seen.mark(u32::try_from(index).map_err(|_| Error::WrongType)?)?;
            match index {
                0 => fields.start = Some(timestamp(reader)?),
                1 => fields.end = Some(timestamp(reader)?),
                2 => fields.all_day = Some(reader.boolean()?),
                3 => fields.cancelled = Some(reader.boolean()?),
                4 => fields.subject = reader.optional_string()?,
                5 => fields.location = nested_text(reader, "displayName")?,
                6 => fields.show_as = reader.optional_string()?,
                7 => fields.join = nested_text(reader, "joinUrl")?,
                8 => fields.provider = reader.optional_string()?,
                9 => fields.web_link = reader.optional_string()?,
                10 => {
                    let id = reader.string()?;
                    if !plain_id(&id) {
                        return Err(Error::WrongType);
                    }
                    fields.id = Some(id);
                }
                11 => read_attendees(reader, &mut fields)?,
                12 => fields.more_attendees = more_attendees(reader)?,
                13 => (fields.organizer, fields.organizer_address) = organizer(reader)?,
                14 => fields.kind = reader.optional_string()?,
                // An identity that isn't a plain token is no identity: the
                // event stays, but nothing is matched to it.
                15 => {
                    fields.uid = reader
                        .optional_string()?
                        .filter(|uid| plain_id(uid))
                        .unwrap_or_default();
                }
                17 => fields.preview = reader.optional_string()?,
                16 => {
                    reader.skip()?;
                    fields.removed = true;
                }
                18 => fields.categories = crate::calendar_categories::read_names(reader)?,
                _ => {
                    if !matches!(reader.kind()?, json::Kind::Object | json::Kind::Null) {
                        return Err(Error::WrongType);
                    }
                    fields.response = nested_text(reader, "response")?;
                }
            }
        }
        Ok(fields)
    }

    /// Builds the displayed event. `time` turns a Graph time, its zone and
    /// the all-day flag into a local time and a UTC instant, or rejects it.
    fn event(self, source: Source, time: &TimeReader<'_>) -> Result<Event, Error> {
        if self.removed {
            return Err(Error::WrongType);
        }
        let (start_text, start_zone) = self.start.ok_or(Error::MissingField)?;
        let (end_text, end_zone) = self.end.ok_or(Error::MissingField)?;
        let all_day = self.all_day.ok_or(Error::MissingField)?;
        let start = time(&start_text, &start_zone, all_day)?;
        let end = time(&end_text, &end_zone, all_day)?;
        if !displayable(start, end, all_day) {
            return Err(Error::InvalidRange);
        }
        let subject = self
            .subject
            .filter(|value| !value.trim().is_empty())
            .map_or_else(|| "(No title)".to_string(), |value| display_text(&value));
        // The first frame never offers links: cached entries get actions only
        // after a refresh confirms the account.
        let (join, outlook) = if source == Source::Cache {
            (None, None)
        } else {
            (
                crate::calendar_links::join(
                    self.join.as_deref(),
                    self.provider.as_deref(),
                    self.location.as_deref(),
                    self.preview.as_deref(),
                    source,
                ),
                self.web_link.map(|url| link(&url, false)),
            )
        };
        let self_response = self.response.as_deref().and_then(|value| match value {
            "none"
            | "notResponded"
            | "organizer"
            | "accepted"
            | "tentativelyAccepted"
            | "declined" => Some(Response::from_graph(value)),
            _ => None,
        });
        Ok(Event {
            id: self.id.unwrap_or_default(),
            uid: self.uid,
            start: start.local,
            end: end.local,
            utc_start: start.utc,
            utc_end: end.utc,
            all_day,
            cancelled: self.cancelled.unwrap_or(false),
            self_response,
            subject,
            location: self.location.map(|value| display_text(&value)),
            categories: self.categories,
            availability: Availability::from_graph(self.show_as.as_deref()),
            response: self_response.unwrap_or(Response::None),
            join,
            outlook,
            attendees: self.attendees,
            more_attendees: self.more_attendees,
            organizer: self
                .organizer
                .filter(|name| !name.trim().is_empty())
                .map(|name| display_text(&name)),
            organizer_address: self.organizer_address,
            recurring: matches!(self.kind.as_deref(), Some("occurrence" | "exception")),
        })
    }
}

/// Keeps the first [`MAX_ATTENDEES`] distinct addresses and counts the rest.
fn read_attendees(reader: &mut Reader<'_>, fields: &mut Fields) -> Result<(), Error> {
    if reader.null()? {
        return Ok(());
    }
    reader.begin_array()?;
    while reader.item()? {
        let Some((person, response)) = crate::people::read_attendee(reader)? else {
            continue;
        };
        if fields.attendees.iter().any(|known| known.id == person.id) {
            continue;
        }
        if fields.attendees.len() == MAX_ATTENDEES {
            fields.more_attendees = fields.more_attendees.saturating_add(1);
            continue;
        }
        fields.attendees.push(Attendee {
            id: person.id,
            name: person.name,
            address: person.email,
            response,
        });
    }
    Ok(())
}

/// Older stores have only a name; never use it as photo identity.
fn organizer(reader: &mut Reader<'_>) -> Result<(Option<String>, String), Error> {
    if reader.null()? {
        return Ok((None, String::new()));
    }
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut name = None;
    let mut address = String::new();
    while let Some(member) = reader.member()? {
        if member == "emailAddress" {
            seen.mark(0)?;
            if reader.null()? {
                continue;
            }
            reader.begin_object()?;
            let mut fields = Seen::default();
            while let Some(field) = reader.member()? {
                match field.as_str() {
                    "name" => {
                        fields.mark(0)?;
                        name = reader.optional_string()?;
                    }
                    "address" => {
                        fields.mark(1)?;
                        let value = reader.optional_string()?.unwrap_or_default();
                        if crate::files::kql_address(value.trim()) {
                            address = String::from(value.trim());
                        }
                    }
                    _ => reader.skip()?,
                }
            }
        } else {
            reader.skip()?;
        }
    }
    Ok((name, address))
}

/// The stored count of attendees beyond those kept.
fn more_attendees(reader: &mut Reader<'_>) -> Result<u32, Error> {
    Ok(reader.unsigned(u32::MAX)?)
}

fn sort(events: &mut [Event]) {
    for index in 1..events.len() {
        let mut current = index;
        while current > 0 && events[current].start < events[current - 1].start {
            events.swap(current, current - 1);
            current -= 1;
        }
    }
}

/// Parses the first calendarView page (fixtures), or a store written by
/// `encode`, reading times with `time` ([`from_utc`], [`from_wall`]). Only
/// displayed fields are retained.
///
/// # Errors
///
/// Rejects malformed or ambiguous data, unsupported time zones and invalid events.
pub fn parse(input: &[u8], time: &TimeReader<'_>, source: Source) -> Result<Calendar, Error> {
    let limit = if source == Source::Graph {
        MAX_EVENTS
    } else {
        MAX_STORED_EVENTS
    };
    read_calendar(input, time, source, limit, false).map(|(calendar, _)| calendar)
}

/// Parses a calendarView page and validates its optional continuation link.
///
/// # Errors
///
/// Rejects malformed events, missing IDs, oversized pages and unsafe links.
/// Events with undisplayable time ranges are omitted.
pub fn parse_view_page(
    input: &[u8],
    time: &TimeReader<'_>,
) -> Result<(Calendar, Option<String>), Error> {
    let (calendar, next) = read_calendar(input, time, Source::Graph, MAX_PAGE_ITEMS, true)?;
    let next = next
        .map(|link| crate::graph::calendar_view_link(&link).ok_or(Error::WrongType))
        .transpose()?;
    Ok((calendar, next))
}

fn read_calendar(
    input: &[u8],
    time: &TimeReader<'_>,
    source: Source,
    limit: usize,
    view_page: bool,
) -> Result<(Calendar, Option<String>), Error> {
    let mut reader = Reader::bounded(
        input,
        if source == Source::Graph {
            json::MAX_RESPONSE_BYTES
        } else {
            crate::cache::MAX_CALENDAR_BYTES
        },
    )?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut events = None;
    let mut next = None;
    let mut cached_at = None;
    let mut response_schema = source == Source::Graph;
    let mut categories_complete = false;
    let stored = source != Source::Graph;
    while let Some(name) = reader.member()? {
        if name == "value" {
            seen.mark(0)?;
            let mut list = Vec::new();
            let mut count = 0;
            reader.begin_array()?;
            while reader.item()? {
                if count == limit {
                    return Err(Error::TooManyEvents);
                }
                count += 1;
                let fields = Fields::read(&mut reader)?;
                if view_page && fields.id.is_none() {
                    return Err(Error::MissingField);
                }
                match fields.event(source, time) {
                    Ok(event) => list.push(event),
                    Err(Error::InvalidRange) if view_page => {}
                    Err(error) => return Err(error),
                }
            }
            events = Some(list);
        } else if name == graph_field(2) {
            seen.mark(1)?;
            next = Some(reader.string()?);
        } else if stored && name == CACHED_AT {
            seen.mark(2)?;
            cached_at = Some(DateTime::parse(&reader.string()?)?);
        } else if stored && name == "selfResponseSchema" {
            seen.mark(3)?;
            response_schema = reader.boolean()?;
        } else if stored && name == "categoriesComplete" {
            seen.mark(4)?;
            categories_complete = reader.boolean()?;
        } else {
            reader.skip()?;
        }
    }
    reader.finish()?;
    let mut events = events.ok_or(Error::MissingField)?;
    if stored && cached_at.is_none() {
        return Err(Error::MissingField);
    }
    sort(&mut events);
    Ok((
        Calendar {
            events,
            first_page_only: next.is_some(),
            cached_at,
            response_schema,
            categories_complete: !stored || categories_complete,
        },
        next,
    ))
}

#[path = "calendar_delta.rs"]
mod delta;
pub use delta::parse_delta;

const CACHED_AT: &str = "cachedAt";

fn push_member(output: &mut String, name: &str) {
    json::push_string(output, name);
    output.push(':');
}

fn push_time(output: &mut String, name: &str, value: DateTime) {
    push_member(output, name);
    output.push('{');
    push_member(output, graph_field(0));
    json::push_string(output, &value.iso());
    output.push(',');
    push_member(output, graph_field(1));
    json::push_string(output, "UTC");
    output.push('}');
}

/// Writes the kept attendees (name and address; the ID is derived from the
/// address again when read) and the count of the others.
fn push_organizer(output: &mut String, event: &Event) {
    if let Some(name) = &event.organizer {
        output.push(',');
        push_member(output, "organizer");
        output.push('{');
        push_member(output, "emailAddress");
        output.push('{');
        push_member(output, "name");
        json::push_string(output, name);
        if !event.organizer_address.is_empty() {
            output.push(',');
            push_member(output, "address");
            json::push_string(output, &event.organizer_address);
        }
        output.push_str("}}");
    }
}

fn push_attendees(output: &mut String, event: &Event) {
    if event.attendees.is_empty() && event.more_attendees == 0 {
        return;
    }
    output.push(',');
    push_member(output, "attendees");
    output.push('[');
    for (index, attendee) in event.attendees.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push('{');
        push_member(output, "emailAddress");
        output.push('{');
        push_member(output, "name");
        json::push_string(output, &attendee.name);
        output.push(',');
        push_member(output, "address");
        json::push_string(output, &attendee.address);
        output.push_str("},");
        push_member(output, "status");
        output.push('{');
        push_member(output, "response");
        json::push_string(output, attendee.response.graph());
        output.push_str("}}");
    }
    output.push(']');
    if event.more_attendees > 0 {
        output.push(',');
        push_member(output, "attendeesMore");
        push_decimal(
            output,
            usize::try_from(event.more_attendees).unwrap_or(0),
            1,
        );
    }
}

/// Writes the displayed fields, event IDs, links and attendees in the Graph
/// response format, with UTC times (all-day dates as they are), read back by
/// `parse` with [`from_utc`] and `Source::Cache` (links dropped) or
/// `Source::Store` (links checked again).
#[must_use]
pub fn encode(calendar: &Calendar, refreshed: DateTime) -> String {
    let mut output = String::from("{");
    push_member(&mut output, CACHED_AT);
    json::push_string(&mut output, &refreshed.iso());
    summary::push_schema(&mut output, calendar.response_schema);
    if calendar.categories_complete {
        output.push_str(",\"categoriesComplete\":true");
    }
    if calendar.first_page_only {
        output.push(',');
        push_member(&mut output, graph_field(2));
        output.push_str("\"\"");
    }
    output.push(',');
    push_member(&mut output, "value");
    output.push('[');
    for (index, event) in calendar.events.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push('{');
        if !event.id.is_empty() {
            push_member(&mut output, "id");
            json::push_string(&mut output, &event.id);
            output.push(',');
        }
        if !event.uid.is_empty() {
            push_member(&mut output, "iCalUId");
            json::push_string(&mut output, &event.uid);
            output.push(',');
        }
        let (start, end) = if event.all_day {
            (event.start, event.end)
        } else {
            (event.utc_start, event.utc_end)
        };
        push_time(&mut output, "start", start);
        output.push(',');
        push_time(&mut output, "end", end);
        push_attendees(&mut output, event);
        push_organizer(&mut output, event);
        crate::calendar_categories::write_names(&mut output, &event.categories);
        if event.recurring {
            output.push(',');
            push_member(&mut output, "type");
            json::push_string(&mut output, "occurrence");
        }
        for (name, value) in [
            ("isAllDay", event.all_day),
            ("isCancelled", event.cancelled),
        ] {
            output.push(',');
            push_member(&mut output, name);
            output.push_str(if value { "true" } else { "false" });
        }
        summary::push_response(&mut output, event.self_response);
        output.push(',');
        push_member(&mut output, "subject");
        json::push_string(&mut output, &event.subject);
        output.push(',');
        push_member(&mut output, "showAs");
        json::push_string(&mut output, event.availability.graph());
        if let Some(location) = &event.location {
            output.push(',');
            push_member(&mut output, "location");
            output.push('{');
            push_member(&mut output, "displayName");
            json::push_string(&mut output, location);
            output.push('}');
        }
        if let Some(join) = &event.join {
            let (provider, url) = match join {
                Link::Allowed(url) if url.is_teams() => ("teamsForBusiness", url.as_str()),
                Link::Allowed(url) => ("other", url.as_str()),
                Link::Unavailable(text) => ("unavailable", text.as_str()),
            };
            output.push(',');
            push_member(&mut output, "onlineMeetingProvider");
            json::push_string(&mut output, provider);
            output.push(',');
            push_member(&mut output, "onlineMeeting");
            output.push('{');
            push_member(&mut output, "joinUrl");
            json::push_string(&mut output, url);
            output.push('}');
        }
        if let Some(outlook) = &event.outlook {
            let url = match outlook {
                Link::Allowed(url) => url.as_str(),
                Link::Unavailable(text) => text.as_str(),
            };
            output.push(',');
            push_member(&mut output, "webLink");
            json::push_string(&mut output, url);
        }
        output.push('}');
    }
    output.push_str("]}");
    output
}

/// Event Search results: the first page of hits in Graph's ranking, and
/// whether Graph has more.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchResults {
    pub events: Vec<Event>,
    pub partial: bool,
}

/// Parses an event Search response. Hit times are UTC; `to_local` converts
/// them to the local time zone. Summaries are never read: they can hold
/// markup. All-day events keep their date.
///
/// # Errors
///
/// Rejects malformed or ambiguous data and invalid events.
pub fn parse_search(
    input: &[u8],
    to_local: impl Fn(DateTime) -> Option<DateTime>,
) -> Result<SearchResults, Error> {
    let mut events = Vec::new();
    let mut partial = false;
    let mut reader = Reader::new(input)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    while let Some(name) = reader.member()? {
        if name != "value" {
            reader.skip()?;
            continue;
        }
        seen.mark(0)?;
        reader.begin_array()?;
        while reader.item()? {
            reader.begin_object()?;
            let mut response = Seen::default();
            while let Some(name) = reader.member()? {
                if name != "hitsContainers" {
                    reader.skip()?;
                    continue;
                }
                response.mark(0)?;
                reader.begin_array()?;
                while reader.item()? {
                    read_container(&mut reader, &to_local, &mut events, &mut partial)?;
                }
            }
        }
    }
    reader.finish()?;
    // Graph's ranking is kept: Search results are never re-sorted.
    Ok(SearchResults { events, partial })
}

fn read_container(
    reader: &mut Reader<'_>,
    to_local: &impl Fn(DateTime) -> Option<DateTime>,
    events: &mut Vec<Event>,
    partial: &mut bool,
) -> Result<(), Error> {
    reader.begin_object()?;
    let mut seen = Seen::default();
    while let Some(name) = reader.member()? {
        if name == "moreResultsAvailable" {
            seen.mark(0)?;
            *partial |= reader.boolean()?;
        } else if name == "hits" {
            seen.mark(1)?;
            if reader.null()? {
                continue;
            }
            reader.begin_array()?;
            while reader.item()? {
                if events.len() == MAX_EVENTS {
                    return Err(Error::TooManyEvents);
                }
                reader.begin_object()?;
                let mut hit = Seen::default();
                let mut fields = None;
                while let Some(name) = reader.member()? {
                    if name == "resource" {
                        hit.mark(0)?;
                        fields = Some(Fields::read(reader)?);
                    } else {
                        reader.skip()?;
                    }
                }
                let fields = fields.ok_or(Error::MissingField)?;
                events.push(fields.event(Source::Graph, &from_utc(to_local))?);
            }
        } else {
            reader.skip()?;
        }
    }
    Ok(())
}

/// Reads the `id` of a `GET /me?$select=id` response.
///
/// # Errors
///
/// Rejects malformed, ambiguous or incomplete responses.
pub fn parse_object_id(input: &[u8]) -> Result<String, Error> {
    let mut reader = Reader::new(input)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut id = None;
    while let Some(name) = reader.member()? {
        if name == "id" {
            seen.mark(0)?;
            id = Some(reader.string()?);
        } else {
            reader.skip()?;
        }
    }
    reader.finish()?;
    id.ok_or(Error::MissingField)
}

/// Substitutes synthetic local dates into the offline fixture.
///
/// # Errors
///
/// Rejects an unsafe time-zone substitution or dates without two successors.
pub fn prepare_fixture(input: &str, today: Date, time_zone: &str) -> Result<String, Error> {
    if input.len() > json::MAX_RESPONSE_BYTES
        || time_zone.is_empty()
        || time_zone.len() > 128
        || time_zone
            .chars()
            .any(|character| character.is_control() || matches!(character, '"' | '\\'))
    {
        return Err(Error::Fixture);
    }
    let tomorrow = today.next().ok_or(Error::Fixture)?;
    let after_tomorrow = tomorrow.next().ok_or(Error::Fixture)?;
    let substitutions = [
        ("{{TODAY}}", today.iso()),
        ("{{TOMORROW}}", tomorrow.iso()),
        ("{{AFTER_TOMORROW}}", after_tomorrow.iso()),
        ("{{LOCAL_TIME_ZONE}}", time_zone.to_string()),
    ];
    let mut expanded = String::with_capacity(input.len());
    let mut remaining = input;
    // An ASCII byte cannot occur inside a UTF-8 multibyte character.
    while let Some(index) = remaining.as_bytes().iter().position(|byte| *byte == b'{') {
        let (prefix, suffix) = remaining.split_at_checked(index).ok_or(Error::Fixture)?;
        append_fixture(&mut expanded, prefix)?;
        remaining = suffix;
        if let Some((placeholder, value)) = substitutions
            .iter()
            .find(|(placeholder, _)| remaining.starts_with(placeholder))
        {
            append_fixture(&mut expanded, value)?;
            remaining = remaining.get(placeholder.len()..).ok_or(Error::Fixture)?;
        } else {
            append_fixture(&mut expanded, "{")?;
            remaining = remaining.get(1..).ok_or(Error::Fixture)?;
        }
    }
    append_fixture(&mut expanded, remaining)?;
    Ok(expanded)
}

fn append_fixture(output: &mut String, value: &str) -> Result<(), Error> {
    if value.len() > json::MAX_RESPONSE_BYTES.saturating_sub(output.len()) {
        return Err(Error::Fixture);
    }
    output.push_str(value);
    Ok(())
}
