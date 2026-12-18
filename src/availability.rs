#![forbid(unsafe_code)]
//! Availability lines from `POST /me/calendar/getSchedule`: "Free until
//! 14:30", "In a meeting", "Out of office until …", and the person's work
//! hours. Only each slot's status, start and end, and the working hours'
//! days, times and time-zone name are read; subjects, locations and every
//! other field of someone else's calendar are skipped and never kept. Nothing here is
//! stored: availability lives in memory for the open window.
//!
//! Missing data is not proof that someone is free, so a line is composed
//! only from a schedule Graph returned without an error, and "Free until"
//! needs a known next busy time inside the asked window.

use alloc::string::String;
use alloc::vec::Vec;

use crate::calendar::DateTime;
use crate::json::{self, Kind, Reader};

/// At most this many schedules per request (Graph's own limit is higher).
pub const MAX_SCHEDULES: usize = 20;
/// Slots read per schedule; later ones are ignored.
pub const MAX_SLOTS: usize = 50;
/// The window asked for, from now.
pub const WINDOW_SECONDS: i64 = 8 * 60 * 60;
const MAX_ADDRESS: usize = 254;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Free,
    Tentative,
    Busy,
    OutOfOffice,
    WorkingElsewhere,
    Unknown,
}

/// One busy-or-not slot, in UTC seconds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Slot {
    pub status: Status,
    pub start: i64,
    pub end: i64,
}

/// One person's schedule: the address it was asked for (lower case), its
/// slots and the working hours from their mailbox settings.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Schedule {
    pub address: String,
    pub slots: Vec<Slot>,
    pub hours: Option<WorkingHours>,
}

/// Longest time-zone name kept (Windows key names are under 128 units).
pub const MAX_ZONE_NAME: usize = 127;

/// `workingHours`: the working days (bit 0 Sunday … bit 6 Saturday), the
/// start and end in minutes after midnight, and the time-zone name in that
/// person's settings (a Windows zone name, matched only against the zones
/// this PC knows; anything else gives no time-zone line).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkingHours {
    pub days: u8,
    pub start: u16,
    pub end: u16,
    pub zone: String,
}

/// What a row's secondary line says.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Availability {
    /// Free now; busy from this UTC time.
    FreeUntil(i64),
    /// A busy slot covers now.
    InMeeting,
    /// An out-of-office slot covers now, until this UTC time.
    OutOfOfficeUntil(i64),
}

/// Whether `value` is a plain address that may go into a request body:
/// printable ASCII without quotes, backslashes or spaces, one `@` with text
/// on both sides.
#[must_use]
pub fn plain_address(value: &str) -> bool {
    let mut parts = value.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty()
        && domain.contains('.')
        && value.len() <= MAX_ADDRESS
        && value
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b'"' && byte != b'\\')
}

/// The request body for `addresses` (plain ones only, at most
/// [`MAX_SCHEDULES`]) over `[start, start + WINDOW_SECONDS)`, in UTC.
/// `None` when no address qualifies.
#[must_use]
pub fn schedule_body(addresses: &[&str], start: DateTime) -> Option<String> {
    let end = DateTime::from_seconds(start.seconds() + WINDOW_SECONDS)?;
    let mut body = String::from("{\"schedules\":[");
    let mut count = 0;
    for address in addresses.iter().filter(|address| plain_address(address)) {
        if count == MAX_SCHEDULES {
            break;
        }
        if count > 0 {
            body.push(',');
        }
        body.push('"');
        body.push_str(address);
        body.push('"');
        count += 1;
    }
    if count == 0 {
        return None;
    }
    body.push(']');
    for (name, time) in [("startTime", start), ("endTime", end)] {
        body.push_str(",\"");
        body.push_str(name);
        body.push_str("\":{\"dateTime\":\"");
        body.push_str(&time.iso());
        body.push_str("\",\"timeZone\":\"UTC\"}");
    }
    body.push_str(",\"availabilityViewInterval\":30}");
    Some(body)
}

fn status(value: &str) -> Status {
    match value {
        "free" => Status::Free,
        "tentative" => Status::Tentative,
        "busy" => Status::Busy,
        "oof" => Status::OutOfOffice,
        "workingElsewhere" => Status::WorkingElsewhere,
        _ => Status::Unknown,
    }
}

/// Reads `{"dateTime": ..., "timeZone": "UTC"}` as UTC seconds; any other
/// zone fails (the request asks for UTC).
fn read_time(reader: &mut Reader<'_>) -> Result<i64, json::Error> {
    let (mut time, mut utc) = (None, false);
    reader.begin_object()?;
    while let Some(name) = reader.member()? {
        match name.as_str() {
            "dateTime" => {
                let value = reader.string()?;
                time = Some(
                    DateTime::parse(&value)
                        .map_err(|_| json::Error::Malformed)?
                        .seconds(),
                );
            }
            "timeZone" => utc = reader.string()? == "UTC",
            _ => reader.skip()?,
        }
    }
    time.filter(|_| utc).ok_or(json::Error::Malformed)
}

/// Reads one `scheduleItems` entry: status, start and end only.
fn read_slot(reader: &mut Reader<'_>) -> Result<Slot, json::Error> {
    let (mut kind, mut start, mut end) = (Status::Unknown, None, None);
    reader.begin_object()?;
    while let Some(name) = reader.member()? {
        match name.as_str() {
            "status" => kind = status(&reader.string()?),
            "start" => start = Some(read_time(reader)?),
            "end" => end = Some(read_time(reader)?),
            _ => reader.skip()?,
        }
    }
    match (start, end) {
        (Some(start), Some(end)) if start <= end => Ok(Slot {
            status: kind,
            start,
            end,
        }),
        _ => Err(json::Error::Malformed),
    }
}

/// "08:30", "08:30:00" or "08:30:00.0000000" (up to seven fraction digits)
/// as minutes after midnight; `None` for anything else.
fn clock_minutes(value: &str) -> Option<u16> {
    let bytes = value.as_bytes();
    let pair = |at: usize, below: u16| -> Option<u16> {
        let digits = bytes.get(at..at + 2)?;
        let number = digits
            .iter()
            .all(u8::is_ascii_digit)
            .then(|| u16::from(digits[0] - b'0') * 10 + u16::from(digits[1] - b'0'))?;
        (number < below).then_some(number)
    };
    if bytes.get(2) != Some(&b':') {
        return None;
    }
    let minutes = pair(0, 24)? * 60 + pair(3, 60)?;
    match bytes.len() {
        5 => Some(minutes),
        _ if bytes.get(5) == Some(&b':') && pair(6, 60).is_some() => {
            let fraction = bytes.get(8..).unwrap_or_default();
            let valid = fraction.is_empty()
                || (fraction.len() <= 8
                    && fraction.len() > 1
                    && fraction[0] == b'.'
                    && fraction[1..].iter().all(u8::is_ascii_digit));
            valid.then_some(minutes)
        }
        _ => None,
    }
}

const DAYS: [&str; 7] = [
    "sunday",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
];

/// Reads `workingHours`. A missing, repeated, null or malformed member
/// gives `None` (no work hours for that person) without failing the rest
/// of the response; only scanning errors fail.
fn read_hours(reader: &mut Reader<'_>) -> Result<Option<WorkingHours>, json::Error> {
    if reader.kind()? != Kind::Object {
        reader.skip()?;
        return Ok(None);
    }
    let mut hours = WorkingHours::default();
    let (mut start, mut end, mut valid, mut seen) = (None, None, true, 0_u8);
    reader.begin_object()?;
    while let Some(name) = reader.member()? {
        let index = match name.as_str() {
            "daysOfWeek" => 0,
            "startTime" => 1,
            "endTime" => 2,
            "timeZone" => 3,
            _ => {
                reader.skip()?;
                continue;
            }
        };
        valid &= seen & (1 << index) == 0;
        seen |= 1 << index;
        match (index, reader.kind()?) {
            (0, Kind::Array) => {
                reader.begin_array()?;
                while reader.item()? {
                    if reader.kind()? != Kind::String {
                        valid = false;
                        reader.skip()?;
                        continue;
                    }
                    let day = reader.string()?;
                    if let Some(at) = DAYS
                        .iter()
                        .position(|known| day.eq_ignore_ascii_case(known))
                    {
                        hours.days |= 1 << at;
                    }
                }
            }
            (1, Kind::String) => start = clock_minutes(&reader.string()?),
            (2, Kind::String) => end = clock_minutes(&reader.string()?),
            (3, Kind::Object) => hours.zone = read_zone(reader)?,
            // A zone that is not an object is no zone; anything else of
            // the wrong type makes the hours unusable.
            (3, _) => reader.skip()?,
            _ => {
                valid = false;
                reader.skip()?;
            }
        }
    }
    Ok(start
        .zip(end)
        .filter(|_| valid)
        .map(|(start, end)| WorkingHours {
            start,
            end,
            ..hours
        }))
}

/// The `timeZone` object's name; empty when it is missing, repeated, not a
/// string or longer than [`MAX_ZONE_NAME`].
fn read_zone(reader: &mut Reader<'_>) -> Result<String, json::Error> {
    let (mut zone, mut names) = (String::new(), 0);
    reader.begin_object()?;
    while let Some(member) = reader.member()? {
        if member == "name" && reader.kind()? == Kind::String {
            names += 1;
            let name = reader.string()?;
            if name.len() <= MAX_ZONE_NAME {
                zone = name;
            }
        } else {
            names += usize::from(member == "name");
            reader.skip()?;
        }
    }
    Ok(if names == 1 { zone } else { String::new() })
}

/// Reads one `value[]` entry; `None` for a schedule Graph could not give
/// (an `error` member) or without an address.
fn read_schedule(reader: &mut Reader<'_>) -> Result<Option<Schedule>, json::Error> {
    let (mut address, mut slots, mut failed, mut hours) = (None, Vec::new(), false, None);
    reader.begin_object()?;
    while let Some(name) = reader.member()? {
        match name.as_str() {
            "scheduleId" => address = Some(reader.string()?.to_ascii_lowercase()),
            "error" => {
                failed = true;
                reader.skip()?;
            }
            "workingHours" => hours = read_hours(reader)?,
            "scheduleItems" => {
                reader.begin_array()?;
                while reader.item()? {
                    let slot = read_slot(reader)?;
                    if slots.len() < MAX_SLOTS {
                        slots.push(slot);
                    }
                }
            }
            _ => reader.skip()?,
        }
    }
    Ok(address
        .filter(|address| !failed && plain_address(address))
        .map(|address| Schedule {
            address,
            slots,
            hours,
        }))
}

/// Parses a `getSchedule` response.
///
/// # Errors
///
/// Returns the scanner error for malformed or oversized input, and fails
/// on a slot without a UTC start and end.
pub fn parse_schedules(input: &[u8]) -> Result<Vec<Schedule>, json::Error> {
    let mut schedules = Vec::new();
    let mut reader = Reader::new(input)?;
    reader.begin_object()?;
    while let Some(name) = reader.member()? {
        if name != "value" {
            reader.skip()?;
            continue;
        }
        reader.begin_array()?;
        while reader.item()? {
            if let Some(schedule) = read_schedule(&mut reader)? {
                if schedules.len() < MAX_SCHEDULES {
                    schedules.push(schedule);
                }
            }
        }
    }
    reader.finish()?;
    Ok(schedules)
}

/// The line for `schedule` at `now` (UTC seconds), by priority: out of
/// office now, in a meeting now, free until the next busy, tentative or
/// out-of-office slot in the window. `None` when free with nothing known
/// ahead, or for any status this does not understand.
#[must_use]
pub fn availability(schedule: &Schedule, now: i64) -> Option<Availability> {
    let covers = |slot: &&Slot| slot.start <= now && now < slot.end;
    let current: Vec<&Slot> = schedule.slots.iter().filter(covers).collect();
    if let Some(away) = current
        .iter()
        .filter(|slot| slot.status == Status::OutOfOffice)
        .map(|slot| slot.end)
        .max()
    {
        // Extend over out-of-office slots that continue without a gap.
        let mut until = away;
        while let Some(next) = schedule
            .slots
            .iter()
            .filter(|slot| {
                slot.status == Status::OutOfOffice && slot.start <= until && slot.end > until
            })
            .map(|slot| slot.end)
            .max()
        {
            until = next;
        }
        return Some(Availability::OutOfOfficeUntil(until));
    }
    if current.iter().any(|slot| slot.status == Status::Busy) {
        return Some(Availability::InMeeting);
    }
    if current
        .iter()
        .any(|slot| matches!(slot.status, Status::Tentative | Status::Unknown))
    {
        return None;
    }
    schedule
        .slots
        .iter()
        .filter(|slot| {
            slot.start > now
                && slot.start < now + WINDOW_SECONDS
                && matches!(
                    slot.status,
                    Status::Busy | Status::Tentative | Status::OutOfOffice
                )
        })
        .map(|slot| slot.start)
        .min()
        .map(Availability::FreeUntil)
}
