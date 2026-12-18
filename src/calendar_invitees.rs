use super::{Attendee, Calendar, DateTime, Event, Response};
use alloc::vec::Vec;

impl Calendar {
    /// The record People reads for "Invited to this meeting".
    /// Keep timed, unfinished meetings with attendees, except cancelled
    /// meetings and meetings the signed-in user explicitly declined.
    /// Unknown responses keep their existing eligibility.
    #[must_use]
    pub fn invitee_record(&self, now: DateTime) -> Vec<u8> {
        // Events are kept in start order (`sort`); the standard library's
        // sort would cost kilobytes, and People picks the earliest anyway.
        let meetings: Vec<&Event> = self
            .events
            .iter()
            .filter(|event| {
                !event.all_day
                    && !event.cancelled
                    && event.self_response != Some(Response::Declined)
                    && !event.attendees.is_empty()
                    && event.utc_end > now
            })
            .take(crate::people::MAX_MEETINGS)
            .collect();
        let mut writer = crate::codec::Writer::default();
        writer.u8(crate::people::MEETINGS_VERSION);
        writer.u16(u16::try_from(meetings.len()).unwrap_or(0));
        for event in meetings {
            writer.i64(event.utc_start.seconds());
            writer.i64(event.utc_end.seconds());
            writer.i64(i64::from(event.start.date.days()));
            let attendees: Vec<&Attendee> = event
                .attendees
                .iter()
                .filter(|attendee| crate::people::stable_id(&attendee.id))
                .take(crate::people::MAX_PEOPLE)
                .collect();
            writer.text(&event.subject);
            writer.text(
                attendees
                    .iter()
                    .find(|attendee| attendee.response == Response::Organizer)
                    .map_or("", |attendee| attendee.id.as_str()),
            );
            let dropped = event.attendees.len() - attendees.len();
            writer.i64(i64::from(event.more_attendees) + i64::try_from(dropped).unwrap_or(0));
            writer.u16(u16::try_from(attendees.len()).unwrap_or(0));
            for attendee in attendees {
                writer.text(&attendee.id);
                writer.text(&attendee.name);
                writer.text(&attendee.address);
            }
        }
        writer.0
    }
}
