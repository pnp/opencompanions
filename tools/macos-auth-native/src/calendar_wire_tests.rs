use super::*;
use crate::snapshot;
use companion::{
    calendar::{self, DateTime},
    json::Reader,
};

fn request() -> Request {
    Request::parse(
        br#"{"start":"2026-03-16T00:00:00Z","end":"2026-04-06T00:00:00Z","timeZone":"Europe/Oslo","query":""}"#,
    ).unwrap()
}

fn owner() -> Owner {
    Owner::new(
        "00000000-0000-4000-8000-000000000001",
        "00000000-0000-4000-8000-000000000002",
    )
    .unwrap()
}

fn calendar() -> Calendar {
    calendar::parse_view_page(
        br#"{"value":[{"id":"graph-id","iCalUId":"ical-id",
        "subject":"A \"quoted\" meeting","start":{"dateTime":"2026-03-29T00:30:00Z","timeZone":"UTC"},
        "end":{"dateTime":"2026-03-29T01:30:00Z","timeZone":"UTC"},"isAllDay":false,
        "isCancelled":false,"type":"exception","showAs":"workingElsewhere",
        "organizer":{"emailAddress":{"name":"Organizer","address":"organizer@example.invalid"}},
        "attendees":[{"emailAddress":{"name":"Attendee","address":"attendee@example.invalid"},"status":{"response":"accepted"}}],
        "attendeesMore":3,"onlineMeetingProvider":"teamsForBusiness",
        "onlineMeeting":{"joinUrl":"https://teams.microsoft.com/l/meetup-join/fixture"},
        "webLink":"https://outlook.office.com/calendar/item/fixture"}]}"#,
        &calendar::from_utc(Some),
    ).unwrap().0
}

fn encoded(calendar: &Calendar) -> String {
    let body = encode(&request(), owner(), 1234, calendar).unwrap();
    String::from_utf8(body.to_vec()).unwrap()
}

#[test]
fn shared_swift_fixture_matches_canonical_encoder() {
    let request = Request::parse(
        br#"{"start":"2026-12-02T00:00:00Z","end":"2026-12-03T00:00:00Z","timeZone":"Europe/Oslo","query":""}"#,
    )
    .unwrap();
    let (calendar, _) = calendar::parse_view_page(
        br#"{"value":[
        {"id":"fixture-all-day","iCalUId":"fixture-all-day-uid","subject":"Synthetic all-day event",
        "start":{"dateTime":"2026-12-02T00:00:00","timeZone":"UTC"},
        "end":{"dateTime":"2026-12-03T00:00:00","timeZone":"UTC"},
        "isAllDay":true,"showAs":"free"},
        {"id":"fixture-meeting","iCalUId":"fixture-meeting-uid","subject":"Synthetic \"planning\" meeting",
        "start":{"dateTime":"2026-12-02T09:00:00","timeZone":"UTC"},
        "end":{"dateTime":"2026-12-02T10:00:00","timeZone":"UTC"},
        "isAllDay":false,"isCancelled":false,"type":"occurrence","showAs":"busy",
        "location":{"displayName":"Synthetic room"},
        "organizer":{"emailAddress":{"name":"Fixture Organizer","address":"organizer@example.invalid"}},
        "attendees":[
        {"emailAddress":{"name":"Fixture Attendee","address":"attendee@example.invalid"},"status":{"response":"accepted"}},
        {"emailAddress":{"name":"Fixture Guest","address":"guest@example.invalid"},"status":{"response":"declined"}}],
        "attendeesMore":2,"onlineMeetingProvider":"teamsForBusiness",
        "onlineMeeting":{"joinUrl":"https://teams.microsoft.com/l/meetup-join/fixture"},
        "webLink":"https://outlook.office.com/calendar/item/fixture"}]}"#,
        &calendar::from_utc(Some),
    )
    .unwrap();
    let refreshed =
        u64::try_from(DateTime::parse("2026-12-02T08:00:00").unwrap().seconds()).unwrap();
    let body = encode(&request, owner(), refreshed, &calendar).unwrap();
    let text = std::str::from_utf8(&body).unwrap();
    assert_eq!(
        text,
        include_str!("../../../fixtures/macos-calendar-wire.json").trim_end_matches('\n')
    );
}

#[test]
fn wire_preserves_utc_instants_metadata_and_exact_request_echoes() {
    let result = encoded(&calendar());
    assert!(result.contains(r#""start":"2026-03-16T00:00:00Z","end":"2026-04-06T00:00:00Z","timeZone":"Europe/Oslo","query":"""#));
    for field in [
        r#""id":"graph-id","uid":"ical-id""#,
        r#""subject":"A \"quoted\" meeting""#,
        r#""start":"2026-03-29T00:30:00Z","end":"2026-03-29T01:30:00Z""#,
        r#""recurring":true"#,
        r#""availability":"workingElsewhere""#,
        r#""location":"""#,
        r#""organizer":"Organizer","organizerAddress":"organizer@example.invalid""#,
        r#""address":"attendee@example.invalid","response":"accepted""#,
        r#""moreAttendees":3"#,
        r#""joinURL":"https://teams.microsoft.com/l/meetup-join/fixture""#,
        r#""webURL":"https://outlook.office.com/calendar/item/fixture""#,
        r#""partial":false"#,
    ] {
        assert!(result.contains(field), "{field}");
    }
    let mut reader = Reader::new(result.as_bytes()).unwrap();
    reader.skip().unwrap();
    reader.finish().unwrap();
}

#[test]
fn all_day_floating_dates_do_not_shift_across_dst() {
    let mut calendar = calendar();
    let event = &mut calendar.events[0];
    event.all_day = true;
    event.utc_start = DateTime::parse("2026-03-29T00:00:00").unwrap();
    event.utc_end = DateTime::parse("2026-03-30T00:00:00").unwrap();
    let body = encoded(&calendar);
    assert!(
        body.contains(
            r#""start":"2026-03-29T00:00:00Z","end":"2026-03-30T00:00:00Z","allDay":true"#
        )
    );
    let read = calendar::from_utc(|value| DateTime::from_seconds(value.seconds() + 7200));
    assert_eq!(
        read("2026-03-29T00:00:00", "UTC", true).unwrap().utc,
        calendar.events[0].utc_start
    );
}

#[test]
fn missing_ids_are_dropped_with_partial_and_duplicates_do_not_make_ambiguous_routes() {
    let mut calendar = calendar();
    let mut fallback = calendar.events[0].clone();
    fallback.id.clear();
    fallback.uid = "uid-only".into();
    calendar.events.push(fallback.clone());
    calendar.events.push(fallback);
    let mut missing = calendar.events[0].clone();
    missing.id.clear();
    missing.uid.clear();
    missing.subject = "must not appear".into();
    calendar.events.push(missing);
    let body = encoded(&calendar);
    assert_eq!(body.matches(r#""id":"uid-only""#).count(), 1);
    assert!(body.contains(r#""id":"graph-id""#));
    assert!(!body.contains("must not appear"));
    assert!(body.contains(r#""partial":true"#));
}

#[test]
fn allowed_urls_must_match_their_action_kind_and_unavailable_links_are_null() {
    let mut calendar = calendar();
    let unavailable = Link::Unavailable("https://evil.invalid/secret".into());
    for join in [
        unavailable.clone(),
        Link::Allowed(
            companion::url::AllowedUrl::new("https://outlook.office.com/calendar").unwrap(),
        ),
    ] {
        calendar.events[0].join = Some(join);
        let body = encoded(&calendar);
        assert!(body.contains(r#""joinURL":null"#));
        assert!(!body.contains("evil.invalid"));
    }
    for outlook in [
        unavailable,
        Link::Allowed(
            companion::url::AllowedUrl::new("https://teams.microsoft.com/l/fixture").unwrap(),
        ),
        Link::Allowed(
            companion::url::AllowedUrl::new("https://example.sharepoint.com/fixture").unwrap(),
        ),
    ] {
        calendar.events[0].outlook = Some(outlook);
        assert!(encoded(&calendar).contains(r#""webURL":null"#));
    }
}

#[test]
fn malformed_graph_links_stay_unavailable_after_parsing_and_encoding() {
    let response = br#"{"value":[{"id":"unsafe-links",
        "start":{"dateTime":"2026-03-29T00:30:00","timeZone":"UTC"},
        "end":{"dateTime":"2026-03-29T01:30:00","timeZone":"UTC"},"isAllDay":false,
        "onlineMeetingProvider":"teamsForBusiness",
        "onlineMeeting":{"joinUrl":"https://teams.microsoft.com@evil.invalid/join"},
        "webLink":"https://outlook.office.com.evil.invalid/calendar"}]}"#;
    let (calendar, _) = calendar::parse_view_page(response, &calendar::from_utc(Some)).unwrap();
    let body = encoded(&calendar);
    assert!(body.contains(r#""joinURL":null,"webURL":null,"joinAvailableFrom":null"#));
    assert!(!body.contains("evil.invalid"));
    assert!(!calendar.joinable(0, calendar.events[0].utc_start));
}

#[test]
fn join_threshold_matches_core_before_during_and_at_end_with_all_predecessor_kinds() {
    let initial = calendar();
    let start = initial.events[0].utc_start.seconds();
    for previous_end in [
        None,
        Some(start - 7200),
        Some(start - 600),
        Some(start),
        Some(start + 300),
    ] {
        for (all_day, cancelled) in [(false, false), (true, false), (false, true)] {
            let mut calendar = initial.clone();
            if let Some(previous_end) = previous_end {
                let mut previous = calendar.events[0].clone();
                previous.id = "previous".into();
                previous.utc_start = DateTime::from_seconds(previous_end - 3600).unwrap();
                previous.utc_end = DateTime::from_seconds(previous_end).unwrap();
                previous.all_day = all_day;
                previous.cancelled = cancelled;
                calendar.events.push(previous);
            }
            let event = &calendar.events[0];
            let threshold = join_available_from(&calendar, event);
            for offset in [
                -86400, -7201, -7200, -7199, -901, -900, -899, -1, 0, 1, 3599, 3600, 3601,
            ] {
                let now = DateTime::from_seconds(start + offset).unwrap();
                let client = !event.all_day
                    && !event.cancelled
                    && matches!(event.join, Some(Link::Allowed(_)))
                    && now < event.utc_end
                    && threshold.is_none_or(|value| now.seconds() >= value);
                assert_eq!(
                    client,
                    calendar.joinable(0, now),
                    "{previous_end:?} {all_day} {cancelled} {offset}"
                );
            }
        }
    }
    for (all_day, cancelled) in [(true, false), (false, true)] {
        let mut calendar = initial.clone();
        calendar.events[0].all_day = all_day;
        calendar.events[0].cancelled = cancelled;
        assert_eq!(join_available_from(&calendar, &calendar.events[0]), None);
        assert!(!calendar.joinable(0, calendar.events[0].utc_start));
    }
}

#[test]
fn calendar_reply_budget_can_exceed_people_files_but_cannot_exceed_two_mib() {
    let mut calendar = calendar();
    let template = calendar.events[0].clone();
    calendar.events.clear();
    for index in 0..1000 {
        let mut event = template.clone();
        event.id = format!("event-{index}");
        calendar.events.push(event);
    }

    let body = encode(&request(), owner(), 1, &calendar).unwrap();
    assert!(body.len() > 262_144);
    assert!(body.len() < MAX_BYTES);
    assert_eq!(
        snapshot::send_body(&body).unwrap_err().stage,
        "snapshot_limit"
    );
    // The core JSON reader's 1 MiB input cap is independent of the private
    // Calendar wire limit. A native host, not that reader, decodes this reply.
    for event in &mut calendar.events {
        event.subject = "x".repeat(3000);
    }
    assert_eq!(
        encode(&request(), owner(), 1, &calendar)
            .err()
            .unwrap()
            .stage,
        "calendar_reply_limit"
    );
}

#[test]
fn missing_identity_still_constrains_other_events_join_timing() {
    let mut calendar = calendar();
    let mut previous = calendar.events[0].clone();
    previous.id.clear();
    previous.uid.clear();
    previous.utc_end = DateTime::from_seconds(previous.utc_start.seconds() - 3600).unwrap();
    previous.utc_start = DateTime::from_seconds(previous.utc_end.seconds() - 3600).unwrap();
    calendar.events.push(previous);
    let threshold = join_available_from(&calendar, &calendar.events[0]).unwrap();
    assert_eq!(threshold, calendar.events[1].utc_end.seconds() + 1);
    assert!(!calendar.joinable(0, DateTime::from_seconds(threshold - 1).unwrap()));
    assert!(calendar.joinable(0, DateTime::from_seconds(threshold).unwrap()));
    let body = encoded(&calendar);
    assert!(body.contains(&format!(r#""joinAvailableFrom":{threshold}"#)));
    assert!(body.contains(r#""partial":true"#));
}
