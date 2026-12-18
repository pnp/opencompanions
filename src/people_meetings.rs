use super::{MAX_PEOPLE, Person, stable_id};
use alloc::string::String;
use alloc::vec::Vec;

/// The most meetings in `invitees.bin`.
pub const MAX_MEETINGS: usize = 24;
/// Version 3 excludes the signed-in user's explicitly declined meetings.
/// Older records lack self-response metadata and must be replaced by Calendar.
pub const MEETINGS_VERSION: u8 = 3;

/// One meeting in `invitees.bin`, the small record Calendar writes beside
/// `calendar.bin` at each refresh so People never links Calendar's reader:
/// UTC start and end (seconds), the local start date (days since
/// 1970-01-01), the subject, the invitees (ID, name, address only), the
/// organizer's ID among them and how many invitees were not kept.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Meeting {
    pub start: i64,
    pub end: i64,
    pub day: i32,
    pub subject: String,
    pub invitees: Vec<Person>,
    /// The invitee whose response is "organizer"; empty when none is.
    pub organizer: String,
    /// Invitees beyond those kept (Calendar keeps at most 50 per event).
    pub more: u32,
}

impl Meeting {
    #[must_use]
    pub fn in_progress(&self, now: i64) -> bool {
        self.start <= now && now < self.end
    }
}

/// Writes `invitees.bin` from eligible meetings. Callers must exclude meetings
/// the signed-in user declined, as `Calendar::invitee_record` does.
#[must_use]
pub fn encode_meetings(meetings: &[Meeting]) -> Vec<u8> {
    let mut writer = crate::codec::Writer::default();
    writer.u8(MEETINGS_VERSION);
    let count = meetings.len().min(MAX_MEETINGS);
    writer.u16(u16::try_from(count).unwrap_or(0));
    for meeting in meetings.iter().take(count) {
        writer.i64(meeting.start);
        writer.i64(meeting.end);
        writer.i64(i64::from(meeting.day));
        writer.text(&meeting.subject);
        writer.text(&meeting.organizer);
        writer.i64(i64::from(meeting.more));
        let invitees: Vec<&Person> = meeting
            .invitees
            .iter()
            .filter(|person| stable_id(&person.id))
            .take(MAX_PEOPLE)
            .collect();
        writer.u16(u16::try_from(invitees.len()).unwrap_or(0));
        for person in invitees {
            writer.text(&person.id);
            writer.text(&person.name);
            writer.text(&person.email);
        }
    }
    writer.0
}

/// Reads `invitees.bin`. Fails closed on a version, count, ID or trailing
/// byte error. Versions 1 and 2 can contain declined meetings.
#[must_use]
pub fn decode_meetings(bytes: &[u8]) -> Option<Vec<Meeting>> {
    let mut reader = crate::codec::Reader(bytes);
    if reader.u8()? != MEETINGS_VERSION {
        return None;
    }
    let count = usize::from(reader.u16()?);
    if count > MAX_MEETINGS {
        return None;
    }
    let mut meetings = Vec::with_capacity(count);
    for _ in 0..count {
        let start = reader.i64()?;
        let end = reader.i64()?;
        let day = i32::try_from(reader.i64()?).ok()?;
        let subject = reader.text()?;
        let organizer = reader.text()?;
        let more = u32::try_from(reader.i64()?).ok()?;
        let invited = usize::from(reader.u16()?);
        if invited > MAX_PEOPLE {
            return None;
        }
        let mut invitees: Vec<Person> = Vec::with_capacity(invited);
        for _ in 0..invited {
            let person = Person {
                id: reader.text()?,
                name: reader.text()?,
                email: reader.text()?,
                ..Person::default()
            };
            if !stable_id(&person.id) {
                return None;
            }
            invitees.push(person);
        }
        meetings.push(Meeting {
            start,
            end,
            day,
            subject,
            invitees,
            organizer,
            more,
        });
    }
    reader.is_empty().then_some(meetings)
}

/// The meeting whose invitees People shows: one in progress at `now`
/// (UTC seconds). The earliest start wins when meetings overlap.
#[must_use]
pub fn invited(meetings: &[Meeting], now: i64) -> Option<&Meeting> {
    meetings
        .iter()
        .filter(|meeting| !meeting.invitees.is_empty() && meeting.in_progress(now))
        .min_by_key(|meeting| meeting.start)
}
