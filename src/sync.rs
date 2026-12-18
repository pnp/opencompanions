#![forbid(unsafe_code)]
//! The shared sync state kept in `sync.bin`: the account the store belongs
//! to, the throttle shared by every app, and each dataset's sync position.
//! The file is read, changed and replaced under one named mutex (see the
//! store module); this module holds the rules, so they can be tested
//! without the file system.

use alloc::string::String;
use alloc::vec::Vec;

use crate::calendar::{self, Date, DateTime, PageLink};
use crate::graph;

/// The start of `sync.bin`: a tag and the format version. Any other start
/// (including the version-1 JSON text) is rejected, so an older file is
/// treated as absent and replaced.
pub const MAGIC: [u8; 4] = *b"OCS\x02";
/// Largest `sync.bin` plaintext accepted.
pub const MAX_SYNC_BYTES: usize = 64 * 1024;
/// Days in Calendar's delta window: the current week from Monday and the
/// next two weeks.
pub const WINDOW_DAYS: i32 = 21;
/// A dataset file not read for this many days is deleted by the next app
/// that starts.
pub const RETENTION_DAYS: i64 = 7;
/// A dataset's use is recorded at most once an hour, so most launches do not
/// rewrite `sync.bin`. Retention adds this interval, so a file is never
/// deleted before it has gone unread for the full seven days.
pub const USE_INTERVAL_SECONDS: i64 = 3600;
const RETENTION_SECONDS: i64 = RETENTION_DAYS * 86_400 + USE_INTERVAL_SECONDS;
/// Seconds between 1601-01-01 (Windows file times) and 1970-01-01.
const FILE_TIME_EPOCH_SECONDS: u64 = 11_644_473_600;
/// A refresh sends nothing when the last confirmed one is younger than this.
pub const MIN_REFRESH_SECONDS: i64 = 60;
/// Most pages followed in one delta round, so a link loop always ends.
pub const MAX_PAGES: usize = 200;
const MAX_SECTIONS: usize = 8;
const GRAPH_WAITS: &str = "graphwaits";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    TooLarge,
}

impl From<calendar::Error> for Error {
    fn from(_: calendar::Error) -> Self {
        Self::Invalid
    }
}

/// The shared "not before" time, in UTC, and the status that set it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Throttle {
    pub not_before: DateTime,
    pub status: u16,
}

/// The throttle a response asks for: a 429 or 503 delays every app by the
/// full `Retry-After` (one second when absent or invalid). HTTP dates are
/// resolved against `now` without capping the shared deadline.
#[must_use]
pub fn throttle(now: DateTime, status: u32, retry_after: Option<&str>) -> Option<Throttle> {
    throttle_with_server_date(now, status, retry_after, None)
}

/// As `throttle`, using the response's Date header to compensate for clock
/// skew when Retry-After is an absolute date.
#[must_use]
pub fn throttle_with_server_date(
    now: DateTime,
    status: u32,
    retry_after: Option<&str>,
    server_date: Option<&str>,
) -> Option<Throttle> {
    if !matches!(status, 429 | 503) {
        return None;
    }
    Some(Throttle {
        not_before: now.saturating_add(graph::retry_after_seconds_with_server_date(
            now,
            retry_after,
            server_date,
        )),
        status: u16::try_from(status).ok()?,
    })
}

/// Calendar's position in its delta rounds.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CalendarSync {
    /// The local Monday that starts the round's three-week window.
    pub window: Option<Date>,
    /// The Windows time zone the round's times are in.
    pub zone: String,
    /// A next link while a round is in progress; a delta link after it.
    pub link: Option<PageLink>,
    /// When a delta link was last stored (UTC).
    pub synced: Option<DateTime>,
}

/// A section owned by another app: its name and its bytes, kept unchanged
/// and never interpreted by apps that do not own it.
pub type Section = (String, Vec<u8>);

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SyncState {
    /// The Graph object ID the store belongs to.
    pub identity: Option<String>,
    pub throttle: Option<Throttle>,
    pub calendar: CalendarSync,
    /// Sections of other apps (or later versions), preserved as read.
    pub other: Vec<Section>,
    /// When each dataset file was last read (UTC), by dataset name.
    pub used: Vec<(String, DateTime)>,
}

/// The sync position of a Files or People dataset, kept in its
/// `sync.bin` section: when the last complete refresh finished and, for a
/// People preload that stopped part-way, the next link to resume from.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DatasetSync {
    pub refreshed: Option<DateTime>,
    pub next: Option<String>,
}

impl DatasetSync {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut writer = crate::codec::Writer::default();
        writer.i64(self.refreshed.map_or(i64::MIN, DateTime::seconds));
        writer.text(self.next.as_deref().unwrap_or_default());
        writer.0
    }

    /// Reads a section; anything unreadable is "never refreshed".
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Self {
        let mut reader = crate::codec::Reader(bytes);
        let (Some(refreshed), Some(next)) = (reader.i64(), reader.text()) else {
            return Self::default();
        };
        if !reader.is_empty() {
            return Self::default();
        }
        Self {
            refreshed: (refreshed != i64::MIN)
                .then(|| DateTime::from_seconds(refreshed))
                .flatten(),
            next: (!next.is_empty()).then_some(next),
        }
    }

    /// Whether a complete refresh is younger than `ttl` seconds. A clock
    /// that moved back, or a preload still to resume, is never fresh.
    #[must_use]
    pub fn fresh(&self, now: DateTime, ttl: i64) -> bool {
        self.next.is_none()
            && self.refreshed.is_some_and(|refreshed| {
                let age = now.seconds() - refreshed.seconds();
                (0..ttl).contains(&age)
            })
    }
}

impl SyncState {
    /// Clears account-owned sections while retaining client-wide waits.
    pub fn clear_account_sections(&mut self) {
        self.other.retain(|(name, _)| name == GRAPH_WAITS);
    }

    /// The sync position of dataset `name` (`files`, `people`).
    #[must_use]
    pub fn dataset(&self, name: &str) -> DatasetSync {
        self.other
            .iter()
            .find(|(section, _)| section == name)
            .map_or_else(DatasetSync::default, |(_, bytes)| {
                DatasetSync::decode(bytes)
            })
    }

    /// Replaces dataset `name`'s sync position. Returns `false` for an
    /// invalid name or a full section table.
    pub fn set_dataset(&mut self, name: &str, position: &DatasetSync) -> bool {
        self.set_section(name, position.encode())
    }

    /// Replaces an opaque section, preserving sections owned by other apps.
    /// Returns `false` for an invalid name or a full section table.
    pub fn set_section(&mut self, name: &str, bytes: Vec<u8>) -> bool {
        if !valid_name(name) {
            return false;
        }
        if let Some(entry) = self.other.iter_mut().find(|(section, _)| section == name) {
            entry.1 = bytes;
            return true;
        }
        if self.other.len() >= MAX_SECTIONS {
            return false;
        }
        self.other.push((String::from(name), bytes));
        true
    }
}

/// Files refreshes after five minutes; People defaults to two days.
pub const FILES_TTL_SECONDS: i64 = 5 * 60;
pub const PEOPLE_TTL_SECONDS: i64 = 48 * 3600;

/// What confirming the account found.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Identity {
    /// The store belongs to this account.
    Same,
    /// No account was recorded: a new store. Old per-account cache files and
    /// any dataset of unknown ownership must be deleted.
    First,
    /// The store belonged to another account: every dataset must be deleted.
    Changed,
}

fn valid_identity(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn valid_name(value: &str) -> bool {
    !value.is_empty() && value.len() <= 32 && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// Converts a Windows file time (100-nanosecond ticks since 1601, UTC).
#[must_use]
pub fn from_file_time(ticks: u64) -> Option<DateTime> {
    let seconds = (ticks / 10_000_000).checked_sub(FILE_TIME_EPOCH_SECONDS)?;
    DateTime::from_seconds(i64::try_from(seconds).ok()?)
}

/// Applies the retention rule to the dataset files that exist, given as
/// names with their last write time (UTC). Returns the datasets to delete;
/// their use stamps and sync positions are cleared. A file without a use
/// stamp (written by an earlier version, or never read) ages from its last
/// write. Stamps and positions of datasets without a file are cleared too.
pub fn retain(state: &mut SyncState, now: DateTime, present: &[(&str, DateTime)]) -> Vec<String> {
    let mut expired = Vec::new();
    for &(name, written) in present {
        let last = state.last_use(name).unwrap_or(written);
        if now.seconds() - last.seconds() > RETENTION_SECONDS {
            state.forget(name);
            expired.push(String::from(name));
        } else if state.last_use(name).is_none() {
            state.set_use(name, written.min(now));
        }
    }
    let missing: Vec<String> = state
        .used
        .iter()
        .filter(|(name, _)| !present.iter().any(|(file, _)| file == name))
        .map(|(name, _)| name.clone())
        .collect();
    for name in missing {
        state.forget(&name);
    }
    expired
}

fn valid_zone(value: &str) -> bool {
    graph::safe_zone_name(value)
}

impl SyncState {
    /// Raises the shared throttle. The stored time only moves later, so a
    /// writer holding an older value can never shorten it.
    pub fn raise(&mut self, throttle: Throttle) {
        if self
            .throttle
            .is_none_or(|existing| existing.not_before < throttle.not_before)
        {
            self.throttle = Some(throttle);
        }
    }

    /// Raises a request-family deadline, retaining the legacy global deadline.
    /// If there is no section capacity, a global wait is safer than losing it.
    ///
    /// # Errors
    ///
    /// Rejects a malformed stored endpoint-waits section.
    pub fn raise_endpoint(
        &mut self,
        endpoint: graph::Endpoint,
        throttle: Throttle,
    ) -> Result<(), Error> {
        if endpoint == graph::Endpoint::Global || throttle.status == 503 {
            self.raise(throttle);
            return Ok(());
        }
        let mut waits = self.endpoint_waits()?;
        let slot = &mut waits[endpoint.index()];
        if slot.is_none_or(|old| old.not_before < throttle.not_before) {
            *slot = Some(throttle);
        }
        let mut bytes = Vec::from([1_u8]);
        for (index, wait) in waits.into_iter().enumerate() {
            if let Some(wait) = wait {
                bytes.push(u8::try_from(index).map_err(|_| Error::Invalid)?);
                bytes.extend_from_slice(&wait.not_before.seconds().to_le_bytes());
                bytes.extend_from_slice(&wait.status.to_le_bytes());
            }
        }
        if let Some(section) = self.other.iter_mut().find(|(name, _)| name == GRAPH_WAITS) {
            section.1 = bytes;
        } else if self.other.len() < MAX_SECTIONS {
            self.other.push((String::from(GRAPH_WAITS), bytes));
        } else {
            self.raise(throttle);
        }
        Ok(())
    }

    fn endpoint_waits(&self) -> Result<[Option<Throttle>; graph::Endpoint::COUNT], Error> {
        let mut waits = [None; graph::Endpoint::COUNT];
        let Some((_, bytes)) = self.other.iter().find(|(name, _)| name == GRAPH_WAITS) else {
            return Ok(waits);
        };
        let mut reader = Bytes(bytes);
        if reader.array::<1>()? != [1] {
            return Err(Error::Invalid);
        }
        while !reader.0.is_empty() {
            let [code] = reader.array()?;
            let endpoint = graph::Endpoint::from_code(code).ok_or(Error::Invalid)?;
            if endpoint == graph::Endpoint::Global || waits[endpoint.index()].is_some() {
                return Err(Error::Invalid);
            }
            let not_before = reader.time()?;
            let status = u16::from_le_bytes(reader.array()?);
            if !matches!(status, 429 | 503) {
                return Err(Error::Invalid);
            }
            waits[endpoint.index()] = Some(Throttle { not_before, status });
        }
        Ok(waits)
    }

    /// Returns the later of a global and request-family deadline.
    ///
    /// # Errors
    ///
    /// Rejects a malformed stored endpoint-waits section.
    pub fn throttled_endpoint(
        &self,
        endpoint: graph::Endpoint,
        now: DateTime,
    ) -> Result<Option<Throttle>, Error> {
        let scoped = self.endpoint_waits()?[endpoint.index()].filter(|wait| now < wait.not_before);
        Ok([self.throttled(now), scoped]
            .into_iter()
            .flatten()
            .max_by_key(|wait| wait.not_before))
    }

    /// When `dataset` was last read, if recorded.
    #[must_use]
    pub fn last_use(&self, dataset: &str) -> Option<DateTime> {
        self.used
            .iter()
            .find(|(name, _)| name == dataset)
            .map(|(_, time)| *time)
    }

    fn set_use(&mut self, dataset: &str, time: DateTime) {
        if !valid_name(dataset) {
            return;
        }
        if let Some(entry) = self.used.iter_mut().find(|(name, _)| name == dataset) {
            entry.1 = time;
        } else if self.used.len() < MAX_SECTIONS {
            self.used.push((String::from(dataset), time));
        }
    }

    /// Records that `dataset` was read at `now` (UTC). Returns whether the
    /// state changed: at most once per `USE_INTERVAL_SECONDS`, or when the
    /// clock moved back.
    pub fn mark_used(&mut self, dataset: &str, now: DateTime) -> bool {
        let stale = self.last_use(dataset).is_none_or(|last| {
            last > now || now.seconds() - last.seconds() >= USE_INTERVAL_SECONDS
        });
        if stale {
            self.set_use(dataset, now);
        }
        stale && self.last_use(dataset) == Some(now)
    }

    /// Forgets a dataset: its use stamp and its sync position.
    pub fn forget(&mut self, dataset: &str) {
        self.used.retain(|(name, _)| name != dataset);
        if dataset == "calendar" {
            self.calendar = CalendarSync::default();
        } else {
            self.other.retain(|(name, _)| name != dataset);
        }
    }

    /// The throttle in force at `now` (UTC), if any.
    #[must_use]
    pub fn throttled(&self, now: DateTime) -> Option<Throttle> {
        self.throttle.filter(|value| now < value.not_before)
    }

    /// Whether the store belongs to the account a token names. This selects
    /// the cache for the first frame; it is not a security boundary.
    #[must_use]
    pub fn owned_by(&self, object: &str) -> bool {
        self.identity
            .as_deref()
            .is_some_and(|identity| identity.eq_ignore_ascii_case(object))
    }

    /// Records the account Graph confirmed. On `First` or `Changed` every
    /// dataset position is reset; the throttle is kept, since it protects
    /// the same client. Every account's reset position is the same default,
    /// so a writer must compare the owner as well as the position.
    ///
    /// # Errors
    ///
    /// Rejects an object ID that is not a GUID-like identifier.
    pub fn confirm(&mut self, object: &str) -> Result<Identity, Error> {
        if !valid_identity(object) {
            return Err(Error::Invalid);
        }
        let result = match &self.identity {
            Some(identity) if identity.eq_ignore_ascii_case(object) => return Ok(Identity::Same),
            Some(_) => Identity::Changed,
            None => Identity::First,
        };
        self.identity = Some(object.to_ascii_lowercase());
        self.calendar = CalendarSync::default();
        self.clear_account_sections();
        Ok(result)
    }
}

/// How the next Calendar refresh starts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Plan {
    /// A new round: the stored events are discarded and the window fetched.
    Start,
    /// Continue from the stored link: resume a round, or ask for changes.
    Continue(String),
}

/// A new round starts when the week or time zone changed or no link is
/// stored; otherwise the stored next link (an interrupted round) or delta
/// link is followed.
#[must_use]
pub fn plan(state: &CalendarSync, window: Date, zone: &str) -> Plan {
    match &state.link {
        Some(PageLink::Next(path) | PageLink::Delta(path))
            if state.window == Some(window) && state.zone == zone =>
        {
            Plan::Continue(path.clone())
        }
        _ => Plan::Start,
    }
}

/// Whether a Calendar refresh may skip the network entirely: the store
/// belongs to `object` (the token's object ID), and the last completed round
/// for this week and time zone stored its delta link, after Graph confirmed
/// the account, less than `MIN_REFRESH_SECONDS` before `now` (UTC). An
/// interrupted round (a stored next link), a new week or zone, or a clock
/// that moved back always refreshes.
#[must_use]
pub fn fresh(state: &SyncState, object: &str, now: DateTime, window: Date, zone: &str) -> bool {
    let calendar = &state.calendar;
    state.owned_by(object)
        && matches!(calendar.link, Some(PageLink::Delta(_)))
        && calendar.window == Some(window)
        && calendar.zone == zone
        && calendar.synced.is_some_and(|synced| {
            synced <= now && now.seconds() - synced.seconds() < MIN_REFRESH_SECONDS
        })
}

#[path = "sync_round.rs"]
mod round;
pub use round::{Round, Stop, run};

// Records: a tag byte, a little-endian u16 length, then the payload. The
// file ends with an empty `END` record, so a truncated file is rejected.
const END: u8 = 0;
const IDENTITY: u8 = 1;
const THROTTLE: u8 = 2;
const USED: u8 = 3;
const CALENDAR: u8 = 4;
const OTHER: u8 = 5;
const HAS_WINDOW: u8 = 1;
const HAS_SYNCED: u8 = 2;
const NEXT_LINK: u8 = 4;
const DELTA_LINK: u8 = 8;

fn push_record(output: &mut Vec<u8>, tag: u8, payload: &[u8]) {
    // Every payload is bounded far below 64 KiB by the decoder's limits;
    // an oversized one is dropped rather than written truncated.
    if let Ok(length) = u16::try_from(payload.len()) {
        output.push(tag);
        output.extend_from_slice(&length.to_le_bytes());
        output.extend_from_slice(payload);
    }
}

fn push_name(output: &mut Vec<u8>, name: &str) {
    output.push(u8::try_from(name.len()).unwrap_or(0));
    output.extend_from_slice(name.as_bytes());
}

fn push_time(output: &mut Vec<u8>, time: DateTime) {
    output.extend_from_slice(&time.seconds().to_le_bytes());
}

/// Writes the state as a small binary record list. Times are UTC seconds.
#[must_use]
pub fn encode(state: &SyncState) -> Vec<u8> {
    let mut output = Vec::from(MAGIC);
    let mut payload = Vec::new();
    if let Some(identity) = &state.identity {
        push_record(&mut output, IDENTITY, identity.as_bytes());
    }
    if let Some(throttle) = state.throttle {
        push_time(&mut payload, throttle.not_before);
        payload.extend_from_slice(&throttle.status.to_le_bytes());
        push_record(&mut output, THROTTLE, &payload);
    }
    for (name, time) in &state.used {
        payload.clear();
        push_name(&mut payload, name);
        push_time(&mut payload, *time);
        push_record(&mut output, USED, &payload);
    }
    let calendar = &state.calendar;
    payload.clear();
    let (link, path) = match &calendar.link {
        Some(PageLink::Next(path)) => (NEXT_LINK, path.as_str()),
        Some(PageLink::Delta(path)) => (DELTA_LINK, path.as_str()),
        None => (0, ""),
    };
    let flags =
        link | if calendar.window.is_some() {
            HAS_WINDOW
        } else {
            0
        } | if calendar.synced.is_some() {
            HAS_SYNCED
        } else {
            0
        };
    payload.push(flags);
    if let Some(window) = calendar.window {
        payload.extend_from_slice(&window.days().to_le_bytes());
    }
    if let Some(synced) = calendar.synced {
        push_time(&mut payload, synced);
    }
    push_name(&mut payload, &calendar.zone);
    payload.extend_from_slice(path.as_bytes());
    push_record(&mut output, CALENDAR, &payload);
    for (name, bytes) in &state.other {
        payload.clear();
        push_name(&mut payload, name);
        payload.extend_from_slice(bytes);
        push_record(&mut output, OTHER, &payload);
    }
    push_record(&mut output, END, &[]);
    output
}

/// A bounded reader over one record's payload.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], Error> {
        let (head, tail) = self.0.split_at_checked(count).ok_or(Error::Invalid)?;
        self.0 = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.take(N)?.try_into().map_err(|_| Error::Invalid)
    }

    fn time(&mut self) -> Result<DateTime, Error> {
        DateTime::from_seconds(i64::from_le_bytes(self.array()?)).ok_or(Error::Invalid)
    }

    fn text(&mut self, length: usize) -> Result<String, Error> {
        let bytes = self.take(length)?;
        core::str::from_utf8(bytes)
            .map(String::from)
            .map_err(|_| Error::Invalid)
    }

    fn name(&mut self) -> Result<String, Error> {
        let [length] = self.array()?;
        self.text(usize::from(length))
    }

    fn rest(&mut self) -> Result<String, Error> {
        self.text(self.0.len())
    }

    fn end(&self) -> Result<(), Error> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::Invalid)
        }
    }
}

fn read_calendar(mut payload: Bytes<'_>) -> Result<CalendarSync, Error> {
    let [flags] = payload.array()?;
    if flags & !(HAS_WINDOW | HAS_SYNCED | NEXT_LINK | DELTA_LINK) != 0 {
        return Err(Error::Invalid);
    }
    let window = if flags & HAS_WINDOW == 0 {
        None
    } else {
        let date = Date::from_days(i32::from_le_bytes(payload.array()?)).ok_or(Error::Invalid)?;
        if date.weekday() != 0 {
            return Err(Error::Invalid);
        }
        Some(date)
    };
    let synced = if flags & HAS_SYNCED == 0 {
        None
    } else {
        Some(payload.time()?)
    };
    let zone = payload.name()?;
    if !zone.is_empty() && !valid_zone(&zone) {
        return Err(Error::Invalid);
    }
    let path = payload.rest()?;
    let link = match flags & (NEXT_LINK | DELTA_LINK) {
        0 if path.is_empty() => None,
        NEXT_LINK if graph::is_delta_path(&path) => Some(PageLink::Next(path)),
        DELTA_LINK if graph::is_delta_path(&path) => Some(PageLink::Delta(path)),
        _ => return Err(Error::Invalid),
    };
    Ok(CalendarSync {
        window,
        zone,
        link,
        synced,
    })
}

fn read_throttle(mut payload: Bytes<'_>) -> Result<Throttle, Error> {
    let not_before = payload.time()?;
    let status = u16::from_le_bytes(payload.array()?);
    payload.end()?;
    if !matches!(status, 429 | 503) {
        return Err(Error::Invalid);
    }
    Ok(Throttle { not_before, status })
}

/// Reads a state written by `encode`. Sections of other apps are kept.
///
/// # Errors
///
/// Rejects another format or version (an older `sync.bin` is then simply
/// replaced), truncated, repeated, unknown or invalid records; callers then
/// start from an empty state, which deletes datasets of unknown ownership.
pub fn decode(input: &[u8]) -> Result<SyncState, Error> {
    if input.len() > MAX_SYNC_BYTES {
        return Err(Error::TooLarge);
    }
    let mut file = Bytes(input);
    if file.take(MAGIC.len())? != MAGIC {
        return Err(Error::Invalid);
    }
    let mut state = SyncState::default();
    let mut seen = 0_u8;
    loop {
        let [tag] = file.array()?;
        let length = u16::from_le_bytes(file.array()?);
        let mut payload = Bytes(file.take(usize::from(length))?);
        let bit = 1_u8.checked_shl(u32::from(tag)).ok_or(Error::Invalid)?;
        if matches!(tag, END | IDENTITY | THROTTLE | CALENDAR) {
            if seen & bit != 0 {
                return Err(Error::Invalid);
            }
            seen |= bit;
        }
        match tag {
            END => {
                payload.end()?;
                file.end()?;
                return Ok(state);
            }
            IDENTITY => {
                let identity = payload.rest()?;
                if !valid_identity(&identity) {
                    return Err(Error::Invalid);
                }
                state.identity = Some(identity.to_ascii_lowercase());
            }
            THROTTLE => state.throttle = Some(read_throttle(payload)?),
            CALENDAR => state.calendar = read_calendar(payload)?,
            USED => {
                let name = payload.name()?;
                let time = payload.time()?;
                payload.end()?;
                if !valid_name(&name)
                    || state.used.len() == MAX_SECTIONS
                    || state.last_use(&name).is_some()
                {
                    return Err(Error::Invalid);
                }
                state.used.push((name, time));
            }
            OTHER => {
                let name = payload.name()?;
                if !valid_name(&name)
                    || name == "calendar"
                    || state.other.len() == MAX_SECTIONS
                    || state.other.iter().any(|(section, _)| *section == name)
                {
                    return Err(Error::Invalid);
                }
                state.other.push((name, Vec::from(payload.0)));
            }
            _ => return Err(Error::Invalid),
        }
    }
}
