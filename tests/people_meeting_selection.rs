use companion::calendar::{self, Calendar, DateTime, Response, Source};
use companion::people::{Meeting, decode_meetings, invited};

const NOW: &str = "2028-02-28T09:30:00";

fn event(id: &str, start: &str, response: &str, extra: &str) -> String {
    format!(
        r#"{{"id":"{id}","subject":"Declined: synthetic {id}",
        "start":{{"dateTime":"2028-02-28T{start}","timeZone":"UTC"}},
        "end":{{"dateTime":"2028-02-28T10:00:00","timeZone":"UTC"}},
        "attendees":[{{"emailAddress":{{"address":"invitee@example.com","name":"Synthetic invitee"}},
        "status":{{"response":"accepted"}}}}],
        "onlineMeetingProvider":"teamsForBusiness",
        "onlineMeeting":{{"joinUrl":"https://teams.microsoft.com/meet/synthetic"}},
        "isAllDay":false,"responseStatus":{{"response":"{response}"}}{extra}}}"#
    )
}

fn parse(events: &[String]) -> Calendar {
    let input = format!(r#"{{"value":[{}]}}"#, events.join(","));
    calendar::parse(
        input.as_bytes(),
        &calendar::from_wall("UTC", Some),
        Source::Graph,
    )
    .unwrap()
}

fn records(calendar: &Calendar, now: DateTime) -> Vec<Meeting> {
    decode_meetings(&calendar.invitee_record(now)).unwrap()
}

fn fresh_and_cached(fresh: Calendar, now: DateTime) -> [Calendar; 3] {
    let stored = calendar::encode(&fresh, now);
    let read =
        |source| calendar::parse(stored.as_bytes(), &calendar::from_utc(Some), source).unwrap();
    [fresh, read(Source::Store), read(Source::Cache)]
}

#[test]
fn declined_meetings_do_not_hide_eligible_people_in_fresh_or_cached_data() {
    let now = DateTime::parse(NOW).unwrap();
    for response in [
        "accepted",
        "tentativelyAccepted",
        "organizer",
        "none",
        "notResponded",
        "futureUnknownResponse",
    ] {
        let fresh = parse(&[
            event("declined", "08:00:00", "declined", ""),
            event("cancelled", "08:10:00", response, r#","isCancelled":true"#),
            event("eligible", "09:00:00", response, ""),
            event("overlap", "09:15:00", "accepted", ""),
        ]);
        assert_eq!(fresh.events.len(), 4, "Calendar retains every event");
        assert_eq!(fresh.events[0].self_response, Some(Response::Declined));
        assert!(fresh.joinable(0, now), "Calendar manual Join is unchanged");

        for calendar in fresh_and_cached(fresh, now) {
            assert_eq!(calendar.events[0].self_response, Some(Response::Declined));
            let meetings = records(&calendar, now);
            assert_eq!(meetings.len(), 2, "{response}");
            let selected = invited(&meetings, now.seconds()).unwrap();
            assert_eq!(selected.subject, "Declined: synthetic eligible");
        }
    }
}

#[test]
fn only_declined_meetings_leave_people_without_an_automatic_meeting() {
    let now = DateTime::parse(NOW).unwrap();
    let calendar = parse(&[
        event("current", "09:00:00", "declined", ""),
        event("future", "09:45:00", "declined", ""),
    ]);
    for calendar in fresh_and_cached(calendar, now) {
        let meetings = records(&calendar, now);
        assert!(meetings.is_empty());
        assert_eq!(invited(&meetings, now.seconds()), None);
        assert_eq!(calendar.events.len(), 2, "Calendar visibility is unchanged");
    }
}

#[test]
fn declined_meetings_do_not_consume_the_bounded_invitee_record() {
    let now = DateTime::parse(NOW).unwrap();
    let mut events: Vec<String> = (0..companion::people::MAX_MEETINGS)
        .map(|index| event(&format!("declined-{index}"), "08:00:00", "declined", ""))
        .collect();
    events.push(event("eligible", "09:00:00", "accepted", ""));
    let meetings = records(&parse(&events), now);
    assert_eq!(meetings.len(), 1);
    assert_eq!(
        invited(&meetings, now.seconds()).unwrap().subject,
        "Declined: synthetic eligible"
    );
}
