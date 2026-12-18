use companion::calendar::{
    self, Availability, Calendar, Change, Date, DateTime, Error, Link, PageLink, Response, Source,
};

#[allow(dead_code)]
#[path = r"support\calendar_data.rs"]
mod calendar_data;

const AGENDA: &str = include_str!(r"..\fixtures\calendar\agenda.json");
const HOSTILE: &str = include_str!(r"..\fixtures\calendar\hostile.json");
const ZONE: &str = "Synthetic Local Time";

/// Wall times in the synthetic zone, at UTC offset 0.
fn wall()
-> impl Fn(&str, &str, bool) -> Result<companion::calendar::Time, companion::calendar::Error> {
    companion::calendar::from_wall(ZONE, Some)
}

/// Stored UTC times, shown at UTC offset 0.
fn utc()
-> impl Fn(&str, &str, bool) -> Result<companion::calendar::Time, companion::calendar::Error> {
    companion::calendar::from_utc(Some)
}

fn fixture(source: &str) -> String {
    calendar::prepare_fixture(source, Date::new(2028, 2, 28).unwrap(), ZONE).unwrap()
}

#[test]
fn groups_synthetic_events_on_both_days_and_preserves_safe_actions() {
    let agenda = calendar::parse(fixture(AGENDA).as_bytes(), &wall(), Source::Graph).unwrap();
    let today = Date::new(2028, 2, 28).unwrap();
    let tomorrow = today.next().unwrap();
    assert_eq!(agenda.events_on(today).count(), 4);
    assert_eq!(agenda.events_on(tomorrow).count(), 2);
    assert!(matches!(agenda.events[0].join, Some(Link::Allowed(_))));
    assert!(matches!(agenda.events[0].outlook, Some(Link::Allowed(_))));
    assert_eq!(agenda.events[0].availability, Availability::Busy);
    assert!(agenda.events_on(tomorrow).any(|event| event.all_day));
    assert_eq!(tomorrow, Date::new(2028, 2, 29).unwrap());
}

#[test]
fn synthetic_agenda_supports_current_and_upcoming_summary_actions() {
    let agenda = calendar::parse(fixture(AGENDA).as_bytes(), &wall(), Source::Graph).unwrap();
    for (time, current, expected) in [
        (
            "2028-02-28T08:30:00",
            false,
            "Planning the community garden",
        ),
        ("2028-02-28T09:20:00", true, "Planning the community garden"),
        ("2028-02-28T10:00:00", false, "Library volunteers"),
    ] {
        let now = DateTime::parse(time).unwrap();
        let summary = calendar::meeting_summary(&agenda, now).unwrap();
        let event = &agenda.events[summary.index];
        assert_eq!(summary.current, current);
        assert_eq!(event.subject, expected);
        assert!(calendar::summary_action(event, now).is_some());
    }
}

#[test]
fn hostile_text_is_plain_and_untrusted_urls_never_become_actions() {
    let agenda = calendar::parse(fixture(HOSTILE).as_bytes(), &wall(), Source::Graph).unwrap();
    let event = &agenda.events[0];
    assert_eq!(event.subject, "<script>Not markup</script> \"quoted\" 🚀");
    assert_eq!(event.location.as_deref(), Some("Room\u{fffd}spoof"));
    assert!(event.cancelled);
    assert!(matches!(event.join, Some(Link::Unavailable(_))));
    assert!(matches!(event.outlook, Some(Link::Unavailable(_))));
}

#[test]
fn meeting_links_use_narrow_provider_routes() {
    use companion::url::AllowedUrl;
    for (url, name) in [
        (
            "https://us02web.zoom.us/j/12345678901?pwd=synthetic",
            "Join in Zoom",
        ),
        ("https://zoom.us/wc/join/123456789", "Join in Zoom"),
        (
            "https://meet.google.com/abc-defg-hij",
            "Join in Google Meet",
        ),
        ("https://example.webex.com/meet/synthetic", "Join in Webex"),
    ] {
        assert_eq!(
            AllowedUrl::meeting(url).unwrap().meeting_destination(),
            name
        );
        assert!(
            AllowedUrl::new(url).is_err(),
            "general policy must not expand"
        );
    }
    for url in [
        "http://zoom.us/j/123456789",
        "https://zoom.us.evil.example/j/123456789",
        "https://zoom.us@evil.example/j/123456789",
        "https://evil.example@zoom.us/j/123456789",
        "https://zoom.us:444/j/123456789",
        "https://a.b.zoom.us/j/123456789",
        "https://zoom.us/j/../123456789",
        "https://zoom.us/j/123456789%2fother",
        "https://zoom.us/j/123456789?bad=%0a",
        "https://zoom.us/j/123456789#fragment",
        "https://meet.google.com/abc-defg-hij/extra",
        "https://meet.google.com/abc-defg-hi",
        "https://webex.com/meet/synthetic",
        "https://example.webex.com/meet/../admin",
        "https://example.webex.com/meet/",
    ] {
        assert!(AllowedUrl::meeting(url).is_err(), "{url}");
    }
}

fn meeting_page(extra: &str) -> String {
    format!(
        r#"{{"value":[{{"subject":"Synthetic","start":{{"dateTime":"2028-02-28T09:00:00","timeZone":"{ZONE}"}},"end":{{"dateTime":"2028-02-28T10:00:00","timeZone":"{ZONE}"}},"isAllDay":false{extra}}}]}}"#
    )
}

#[test]
fn own_response_round_trips_without_assuming_missing_or_unknown_values() {
    for (input, expected) in [
        ("none", Some(Response::None)),
        ("notResponded", Some(Response::None)),
        ("organizer", Some(Response::Organizer)),
        ("accepted", Some(Response::Accepted)),
        ("tentativelyAccepted", Some(Response::Tentative)),
        ("declined", Some(Response::Declined)),
        ("unknown", None),
    ] {
        let page = meeting_page(&format!(r#","responseStatus":{{"response":"{input}"}}"#));
        let parsed = calendar::parse(page.as_bytes(), &wall(), Source::Graph).unwrap();
        assert_eq!(parsed.events[0].self_response, expected);
        let saved = calendar::encode(&parsed, DateTime::parse("2028-02-28T08:30:00").unwrap());
        let restored = calendar::parse(saved.as_bytes(), &utc(), Source::Store).unwrap();
        assert_eq!(restored.events[0].self_response, expected);
    }
    for extra in ["", r#","responseStatus":null"#, r#","responseStatus":{}"#] {
        let parsed =
            calendar::parse(meeting_page(extra).as_bytes(), &wall(), Source::Graph).unwrap();
        assert_eq!(parsed.events[0].self_response, None);
        assert_eq!(
            calendar::meeting_summary(&parsed, DateTime::parse("2028-02-28T08:30:00").unwrap()),
            None
        );
    }
    assert!(
        calendar::parse(
            meeting_page(r#","responseStatus":"accepted""#).as_bytes(),
            &wall(),
            Source::Graph
        )
        .is_err()
    );
}

#[test]
fn cache_schema_distinguishes_legacy_from_missing_response() {
    let graph = calendar::parse(meeting_page("").as_bytes(), &wall(), Source::Graph).unwrap();
    assert!(graph.response_schema);
    let now = DateTime::parse("2028-02-28T08:30:00").unwrap();
    let encoded = calendar::encode(&graph, now);
    let restored = calendar::parse(encoded.as_bytes(), &utc(), Source::Store).unwrap();
    assert!(restored.response_schema);
    assert_eq!(restored.events[0].self_response, None);

    let legacy = encoded.replace(r#","selfResponseSchema":true"#, "");
    let restored = calendar::parse(legacy.as_bytes(), &utc(), Source::Store).unwrap();
    assert!(!restored.response_schema);
    let saved = calendar::encode(&restored, now);
    assert!(
        !calendar::parse(saved.as_bytes(), &utc(), Source::Store)
            .unwrap()
            .response_schema
    );
    let duplicate = encoded.replace(
        r#""selfResponseSchema":true"#,
        r#""selfResponseSchema":true,"selfResponseSchema":false"#,
    );
    assert!(calendar::parse(duplicate.as_bytes(), &utc(), Source::Store).is_err());
}

#[test]
fn meeting_summary_handles_boundaries_overlaps_and_ineligible_events() {
    let page = meeting_page(r#","responseStatus":{"response":"accepted"}"#);
    let mut agenda = calendar::parse(page.as_bytes(), &wall(), Source::Graph).unwrap();
    let at = |s| DateTime::parse(s).unwrap();
    let accepted = agenda.events[0].clone();
    let mut earlier = accepted.clone();
    earlier.utc_start = at("2028-02-28T08:00:00");
    earlier.utc_end = at("2028-02-28T09:30:00");
    let mut declined = earlier.clone();
    declined.self_response = Some(Response::Declined);
    let mut free = earlier.clone();
    free.availability = Availability::Free;
    let mut cancelled = earlier.clone();
    cancelled.cancelled = true;
    let mut all_day = earlier.clone();
    all_day.all_day = true;
    let mut unknown = earlier.clone();
    unknown.self_response = None;
    agenda.events = vec![
        accepted, declined, free, cancelled, all_day, unknown, earlier,
    ];
    let selected = |agenda: &Calendar, value| calendar::meeting_summary(agenda, at(value));
    assert_eq!(
        selected(&agenda, "2028-02-28T07:59:59"),
        Some(calendar::MeetingSummary {
            index: 6,
            current: false
        })
    );
    assert_eq!(
        selected(&agenda, "2028-02-28T08:00:00"),
        Some(calendar::MeetingSummary {
            index: 6,
            current: true
        })
    );
    assert_eq!(
        selected(&agenda, "2028-02-28T09:00:00"),
        Some(calendar::MeetingSummary {
            index: 6,
            current: true
        })
    );
    assert_eq!(
        selected(&agenda, "2028-02-28T09:30:00"),
        Some(calendar::MeetingSummary {
            index: 0,
            current: true
        })
    );
    assert_eq!(selected(&agenda, "2028-02-28T10:00:00"), None);
    agenda.events[0].self_response = Some(Response::Declined);
    assert_eq!(selected(&agenda, "2028-02-28T09:30:00"), None);
}

#[test]
fn summary_change_uses_future_eligible_boundaries() {
    let page = meeting_page(r#","responseStatus":{"response":"accepted"}"#);
    let mut agenda = calendar::parse(page.as_bytes(), &wall(), Source::Graph).unwrap();
    let at = |s| DateTime::parse(s).unwrap();
    let mut earlier = agenda.events[0].clone();
    earlier.utc_start = at("2028-02-28T08:00:00");
    earlier.utc_end = at("2028-02-28T09:30:00");
    let mut declined = earlier.clone();
    declined.self_response = Some(Response::Declined);
    declined.utc_start = at("2028-02-28T07:00:00");
    agenda.events.extend([earlier, declined]);
    let next = |time| calendar::next_summary_change(&agenda, at(time));
    assert_eq!(next("2028-02-28T07:00:00"), Some(at("2028-02-28T08:00:00")));
    assert_eq!(next("2028-02-28T08:00:00"), Some(at("2028-02-28T09:00:00")));
    assert_eq!(next("2028-02-28T09:00:00"), Some(at("2028-02-28T09:30:00")));
    assert_eq!(next("2028-02-28T09:30:00"), Some(at("2028-02-28T10:00:00")));
    assert_eq!(next("2028-02-28T10:00:00"), None);
}

#[test]
fn summary_action_offers_only_validated_links_and_prefers_join() {
    let outlook = "https://outlook.office365.com/owa/?itemid=synthetic";
    let now = DateTime::parse("2028-02-28T09:30:00").unwrap();
    let parse = |extra: &str, source| {
        calendar::parse(meeting_page(extra).as_bytes(), &wall(), source)
            .unwrap()
            .events
            .remove(0)
    };
    let mut event = parse(
        &format!(
            r#","responseStatus":{{"response":"accepted"}},"onlineMeetingProvider":"other","onlineMeeting":{{"joinUrl":"https://zoom.us/j/123456789"}},"webLink":"{outlook}""#
        ),
        Source::Graph,
    );
    let (action, url) = calendar::summary_action(&event, now).unwrap();
    assert_eq!(action, calendar::SummaryAction::Join);
    assert_eq!(action.label(url), "Join in Zoom");
    event.self_response = Some(Response::Declined);
    assert!(calendar::summary_action(&event, now).is_none());
    event.self_response = None;
    assert!(calendar::summary_action(&event, now).is_none());
    event.self_response = Some(Response::Accepted);
    event.cancelled = true;
    assert!(calendar::summary_action(&event, now).is_none());
    event.cancelled = false;
    event.availability = Availability::Free;
    assert!(calendar::summary_action(&event, now).is_none());
    event.availability = Availability::Busy;
    assert!(
        calendar::summary_action(&event, DateTime::parse("2028-02-28T10:00:00").unwrap()).is_none()
    );

    let event = parse(
        &format!(
            r#","responseStatus":{{"response":"accepted"}},"onlineMeetingProvider":"other","onlineMeeting":{{"joinUrl":"https://evil.example/j/123456789"}},"webLink":"{outlook}""#
        ),
        Source::Graph,
    );
    let (action, url) = calendar::summary_action(&event, now).unwrap();
    assert_eq!(action, calendar::SummaryAction::Outlook);
    assert_eq!(action.label(url), "Open in Outlook on the web");

    let event = parse(
        r#","responseStatus":{"response":"accepted"},"webLink":"https://evil.example/event""#,
        Source::Graph,
    );
    assert!(calendar::summary_action(&event, now).is_none());
    let graph = calendar::parse(
        meeting_page(&format!(
            r#","responseStatus":{{"response":"accepted"}},"webLink":"{outlook}""#
        ))
        .as_bytes(),
        &wall(),
        Source::Graph,
    )
    .unwrap();
    let encoded = calendar::encode(&graph, DateTime::parse("2028-02-28T08:30:00").unwrap());
    let cached = calendar::parse(encoded.as_bytes(), &utc(), Source::Cache).unwrap();
    assert!(calendar::summary_action(&cached.events[0], now).is_none());
}

#[test]
fn non_teams_discovery_is_bounded_and_preserves_teams_precedence() {
    let url = |extra: &str| {
        let page = meeting_page(extra);
        let calendar = calendar::parse(page.as_bytes(), &wall(), Source::Graph).unwrap();
        match calendar.events[0].join.as_ref() {
            Some(Link::Allowed(url)) => Some(url.as_str().to_string()),
            _ => None,
        }
    };
    assert_eq!(
        url(r#","location":{"displayName":"Join (https://meet.google.com/abc-defg-hij)."},"bodyPreview":"https://zoom.us/j/123456789""#).as_deref(),
        Some("https://meet.google.com/abc-defg-hij")
    );
    assert_eq!(
        url(r#","bodyPreview":"Join: https://zoom.us/j/123456789, please""#).as_deref(),
        Some("https://zoom.us/j/123456789")
    );
    assert_eq!(
        url(
            r#","location":{"displayName":"https://zoom.us/j/123456789 https://meet.google.com/abc-defg-hij"}"#
        ),
        None
    );
    assert_eq!(
        url(
            r#","location":{"displayName":"https://zoom.us.evil.example/j/123456789"},"bodyPreview":"https://meet.google.com/abc-defg-hij""#
        ),
        None
    );
    assert_eq!(
        url(r#","bodyPreview":"https://zoom.us/j/123456789?pwd=synthetic.""#),
        None
    );
    assert_eq!(
        url(r#","onlineMeetingProvider":"teamsForBusiness","onlineMeeting":{"joinUrl":"https://teams.microsoft.com/meet/synthetic"},"location":{"displayName":"https://zoom.us/j/123456789"}"#).as_deref(),
        Some("https://teams.microsoft.com/meet/synthetic")
    );
    assert_eq!(
        url(
            r#","onlineMeetingProvider":"unknown","onlineMeeting":{"joinUrl":"https://teams.microsoft.com/meet/synthetic"}"#
        ),
        None
    );
    assert_eq!(
        url(
            r#","onlineMeetingProvider":"teamsForBusiness","onlineMeeting":{"joinUrl":"https://evil.example/"},"location":{"displayName":"https://zoom.us/j/123456789"}"#
        ),
        None
    );
}

#[test]
fn non_teams_store_roundtrip_revalidates_and_cache_hides_actions() {
    let page = meeting_page(r#","bodyPreview":"https://example.webex.com/meet/synthetic""#);
    let agenda = calendar::parse(page.as_bytes(), &wall(), Source::Graph).unwrap();
    let stored = calendar::encode(&agenda, DateTime::parse("2028-02-28T08:30:00").unwrap());
    let restored = calendar::parse(stored.as_bytes(), &utc(), Source::Store).unwrap();
    assert_eq!(restored.events[0].join, agenda.events[0].join);
    let first = calendar::parse(stored.as_bytes(), &utc(), Source::Cache).unwrap();
    assert!(first.events[0].join.is_none());
    let altered = stored.replace("example.webex.com", "example.webex.com.evil.example");
    let rejected = calendar::parse(altered.as_bytes(), &utc(), Source::Store).unwrap();
    assert!(matches!(
        rejected.events[0].join,
        Some(Link::Unavailable(_))
    ));

    let blocked = meeting_page(
        r#","onlineMeetingProvider":"teamsForBusiness","onlineMeeting":{"joinUrl":"https://zoom.us/j/123456789"}"#,
    );
    let blocked = calendar::parse(blocked.as_bytes(), &wall(), Source::Graph).unwrap();
    assert!(matches!(blocked.events[0].join, Some(Link::Unavailable(_))));
    let stored = calendar::encode(&blocked, DateTime::parse("2028-02-28T08:30:00").unwrap());
    for text in [stored.clone(), stored.replace("unavailable", "unknown")] {
        let restored = calendar::parse(text.as_bytes(), &utc(), Source::Store).unwrap();
        assert!(matches!(
            restored.events[0].join,
            Some(Link::Unavailable(_))
        ));
    }
}

#[test]
fn empty_and_invalid_responses_are_distinct() {
    let empty = include_str!(r"..\fixtures\calendar\empty.json");
    assert!(
        calendar::parse(empty.as_bytes(), &wall(), Source::Graph)
            .unwrap()
            .events
            .is_empty()
    );
    for invalid in [
        include_bytes!(r"..\fixtures\calendar\truncated.json").as_slice(),
        include_bytes!(r"..\fixtures\calendar\nul-escape.json").as_slice(),
        br#"{"value": [], "value": []}"#.as_slice(),
    ] {
        assert!(calendar::parse(invalid, &wall(), Source::Graph).is_err());
    }
    assert_eq!(
        calendar::parse(
            fixture(AGENDA).as_bytes(),
            &companion::calendar::from_wall("Other zone", Some),
            Source::Graph
        ),
        Err(Error::TimeZone)
    );
}

#[test]
fn first_page_notice_requires_an_unambiguous_next_link() {
    assert!(
        !calendar::parse(br#"{"value":[]}"#, &wall(), Source::Graph)
            .unwrap()
            .first_page_only
    );
    assert!(
        calendar::parse(
            br#"{"value":[],"@odata.nextLink":"synthetic-next-page"}"#,
            &wall(),
            Source::Graph
        )
        .unwrap()
        .first_page_only
    );
    for invalid in [
        br#"{"value":[],"@odata.nextLink":42}"#.as_slice(),
        br#"{"value":[],"@odata.nextLink":"a","@odata.nextLink":"b"}"#.as_slice(),
    ] {
        assert!(calendar::parse(invalid, &wall(), Source::Graph).is_err());
    }
}

#[test]
fn a_midnight_end_is_not_grouped_in_the_next_day() {
    let agenda = calendar::parse(fixture(AGENDA).as_bytes(), &wall(), Source::Graph).unwrap();
    let after_tomorrow = Date::new(2028, 3, 1).unwrap();
    assert_eq!(agenda.events_on(after_tomorrow).count(), 0);
}

#[test]
fn fixture_substitution_is_bounded_and_preserves_other_text() {
    let today = Date::new(1, 2, 3).unwrap();
    assert_eq!(today.iso(), "0001-02-03");
    let expanded =
        calendar::prepare_fixture("{{TODAY}} {other} {{LOCAL_TIME_ZONE}}", today, ZONE).unwrap();
    assert_eq!(expanded, "0001-02-03 {other} Synthetic Local Time");
    let unicode = calendar::prepare_fixture("🚀{{TODAY}}", today, ZONE).unwrap();
    assert_eq!(unicode, "🚀0001-02-03");

    let large = "{{LOCAL_TIME_ZONE}}".repeat(10_000);
    let zone = "z".repeat(128);
    assert_eq!(
        calendar::prepare_fixture(&large, today, &zone),
        Err(Error::Fixture)
    );
}

#[test]
fn calendar_events_are_ordered_by_start_time() {
    let event = |subject: &str, hour: u8| {
        format!(
            r#"{{"subject":"{subject}","start":{{"dateTime":"2028-02-28T{hour:02}:00:00","timeZone":"{ZONE}"}},"end":{{"dateTime":"2028-02-28T{hour:02}:30:00","timeZone":"{ZONE}"}},"isAllDay":false,"isCancelled":false}}"#
        )
    };
    let input = format!(
        r#"{{"value":[{},{},{}]}}"#,
        event("Third", 15),
        event("First", 9),
        event("Second", 12)
    );
    let result = calendar::parse(input.as_bytes(), &wall(), Source::Graph).unwrap();
    let subjects: Vec<_> = result
        .events
        .iter()
        .map(|event| event.subject.as_str())
        .collect();
    assert_eq!(subjects, ["First", "Second", "Third"]);
}

#[test]
fn default_selection_prefers_the_meeting_in_progress_then_the_next_one() {
    let mut agenda = calendar::parse(fixture(AGENDA).as_bytes(), &wall(), Source::Graph).unwrap();
    let today = Date::new(2028, 2, 28).unwrap();
    let at = |hour, minute| DateTime {
        date: today,
        hour,
        minute,
        second: 0,
    };
    // Ordered by start: 09:00-09:30, 09:15-09:45, 13:15-14:00, 23:30-00:30
    // (into tomorrow) and tomorrow's all-day event.
    let all: Vec<usize> = (0..agenda.events.len()).collect();
    assert_eq!(
        agenda.default_event(&all, at(8, 0)),
        Some(0),
        "next upcoming"
    );
    assert_eq!(
        agenda.default_event(&all, at(9, 20)),
        Some(0),
        "in progress"
    );
    assert_eq!(
        agenda.default_event(&all, at(9, 30)),
        Some(1),
        "an end is exclusive"
    );
    assert_eq!(
        agenda.default_event(&all, at(10, 0)),
        Some(2),
        "next after a gap"
    );
    assert_eq!(
        agenda.default_event(&all, at(23, 45)),
        Some(3),
        "runs past midnight"
    );
    assert_eq!(
        agenda.default_event(&[0, 1, 2], at(15, 0)),
        None,
        "no past meeting"
    );
    assert_eq!(
        agenda.default_event(&[4], at(8, 0)),
        None,
        "all-day is never default"
    );
    assert_eq!(agenda.default_event(&[99], at(8, 0)), None, "unknown index");
    agenda.events[2].cancelled = true;
    assert_eq!(
        agenda.default_event(&all, at(10, 0)),
        Some(3),
        "cancelled is skipped"
    );
}

#[test]
fn search_hits_become_local_events_without_markup_or_unsafe_links() {
    let input = include_bytes!(r"..\fixtures\calendar\search.json");
    // A fixed offset stands in for the Windows time-zone conversion.
    let plus_two = |utc: DateTime| {
        Some(DateTime {
            hour: utc.hour + 2,
            ..utc
        })
    };
    let results = calendar::parse_search(input, plus_two).unwrap();
    assert!(results.partial, "moreResultsAvailable");
    assert_eq!(results.events.len(), 2);
    // Graph's ranking, never re-sorted: the later meeting comes first. The
    // all-day event keeps its date unconverted.
    let open_day = &results.events[1];
    assert!(open_day.all_day);
    assert_eq!(open_day.start.hour, 0);
    assert_eq!(open_day.start.date, Date::new(2030, 5, 12).unwrap());
    assert_eq!(
        open_day.subject,
        "<img src=x onerror=alert(1)> Garden open day\u{fffd}"
    );
    assert!(matches!(open_day.outlook, Some(Link::Unavailable(_))));
    let committee = &results.events[0];
    assert_eq!((committee.start.hour, committee.end.hour), (18, 19));
    assert_eq!(committee.location.as_deref(), Some("Garden room"));
    assert!(matches!(committee.outlook, Some(Link::Allowed(_))));
    assert!(committee.join.is_none());
    for event in &results.events {
        assert!(!event.subject.contains("seeds"), "summaries are never read");
    }
}

#[test]
fn search_rejects_ambiguous_or_foreign_hits() {
    let hit = |resource: &str| {
        format!(r#"{{"value":[{{"hitsContainers":[{{"hits":[{{"resource":{resource}}}]}}]}}]}}"#)
    };
    let utc = |time: &str| format!(r#"{{"dateTime":"{time}","timeZone":"UTC"}}"#);
    let valid = format!(
        r#"{{"subject":"S","start":{},"end":{},"isAllDay":false}}"#,
        utc("2030-01-01T10:00:00Z"),
        utc("2030-01-01T11:00:00Z")
    );
    let same = |value: DateTime| Some(value);
    assert!(calendar::parse_search(hit(&valid).as_bytes(), same).is_ok());
    let local_zone = valid.replace("\"UTC\"", "\"Local\"");
    let duplicate = valid.replace("\"subject\":\"S\"", "\"subject\":\"S\",\"subject\":\"T\"");
    let backwards = valid.replace("T10:00", "T12:00");
    for invalid in [local_zone, duplicate, backwards] {
        assert!(calendar::parse_search(hit(&invalid).as_bytes(), same).is_err());
    }
    assert!(calendar::parse_search(hit(&valid).as_bytes(), |_| None).is_err());
    let empty = br#"{"value":[{"hitsContainers":[{"hits":null,"moreResultsAvailable":false}]}]}"#;
    let results = calendar::parse_search(empty, same).unwrap();
    assert!(results.events.is_empty() && !results.partial);
}

#[test]
fn search_keeps_graphs_order_and_a_validated_identity() {
    let utc = |time: &str| format!(r#"{{"dateTime":"{time}","timeZone":"UTC"}}"#);
    let hit = |subject: &str, start: &str, end: &str, uid: Option<&str>| {
        let uid = uid.map_or_else(String::new, |value| format!(r#","iCalUId":"{value}""#));
        format!(
            r#"{{"hitId":"h","resource":{{"subject":"{subject}","start":{},"end":{},"isAllDay":false{uid}}}}}"#,
            utc(start),
            utc(end)
        )
    };
    let long = "a".repeat(calendar::MAX_ID_BYTES + 1);
    let hits = [
        hit(
            "Late",
            "2030-01-03T10:00:00Z",
            "2030-01-03T11:00:00Z",
            Some("uid-late"),
        ),
        hit(
            "Early",
            "2030-01-01T10:00:00Z",
            "2030-01-01T11:00:00Z",
            Some("uid-early"),
        ),
        hit(
            "Spaced",
            "2030-01-02T10:00:00Z",
            "2030-01-02T11:00:00Z",
            Some("not valid"),
        ),
        hit(
            "Long",
            "2030-01-02T12:00:00Z",
            "2030-01-02T13:00:00Z",
            Some(&long),
        ),
        hit("None", "2030-01-02T14:00:00Z", "2030-01-02T15:00:00Z", None),
    ];
    let input = format!(
        r#"{{"value":[{{"hitsContainers":[{{"hits":[{}],"moreResultsAvailable":false}}]}}]}}"#,
        hits.join(",")
    );
    let results = calendar::parse_search(input.as_bytes(), Some).unwrap();
    let subjects: Vec<&str> = results.events.iter().map(|e| e.subject.as_str()).collect();
    assert_eq!(subjects, ["Late", "Early", "Spaced", "Long", "None"]);
    let uids: Vec<&str> = results.events.iter().map(|e| e.uid.as_str()).collect();
    // An identity that isn't a plain bounded token is no identity.
    assert_eq!(uids, ["uid-late", "uid-early", "", "", ""]);
}

#[test]
fn account_check_reads_one_unambiguous_object_id() {
    assert_eq!(
        calendar::parse_object_id(br#"{"@odata.context":"x","id":"00000000-aaaa"}"#).unwrap(),
        "00000000-aaaa"
    );
    for invalid in [
        &br"{}"[..],
        br#"{"id":1}"#,
        br#"{"id":"a","id":"b"}"#,
        br#"{"id":"a"}x"#,
    ] {
        assert!(calendar::parse_object_id(invalid).is_err());
    }
}

#[test]
fn date_arithmetic_matches_the_gregorian_calendar() {
    let epoch = Date::new(1970, 1, 1).unwrap();
    assert_eq!(epoch.days(), 0);
    assert_eq!(epoch.weekday(), 3, "a Thursday");
    assert_eq!(Date::new(2000, 3, 1).unwrap().days(), 11_017);
    assert_eq!(Date::new(1, 1, 1).unwrap().days(), -719_162);
    assert_eq!(Date::new(9999, 12, 31).unwrap().days(), 2_932_896);
    // Every day of a leap-year span round-trips and advances like `next`.
    let mut date = Date::new(1999, 12, 25).unwrap();
    for _ in 0..800 {
        assert_eq!(Date::from_days(date.days()), Some(date));
        assert_eq!(date.add_days(1), date.next());
        date = date.next().unwrap();
    }
    assert_eq!(Date::from_days(-719_163), None, "before year 1");
    assert_eq!(Date::from_days(2_932_897), None, "after year 9999");
    let wednesday = Date::new(2028, 3, 1).unwrap();
    assert_eq!(wednesday.weekday(), 2);
    assert_eq!(wednesday.monday(), Date::new(2028, 2, 28));
    let sunday = Date::new(2028, 3, 5).unwrap();
    assert_eq!(sunday.monday(), Date::new(2028, 2, 28));
    let monday = Date::new(2028, 2, 28).unwrap();
    assert_eq!(monday.monday(), Some(monday));
    assert_eq!(monday.add_days(21), Date::new(2028, 3, 20));
}

#[test]
fn times_convert_to_seconds_and_saturate_at_the_last_second() {
    let time = DateTime::parse("2028-02-29T23:59:30").unwrap();
    assert_eq!(DateTime::from_seconds(time.seconds()), Some(time));
    assert_eq!(
        time.saturating_add(45),
        DateTime::parse("2028-03-01T00:00:15").unwrap()
    );
    assert_eq!(
        time.saturating_add(u64::MAX),
        DateTime::parse("9999-12-31T23:59:59").unwrap()
    );
    assert_eq!(DateTime::parse("1970-01-01T00:00:00").unwrap().seconds(), 0);
}

fn delta_event(id: &str, subject: &str, start: &str, end: &str) -> String {
    format!(
        r##"{{"@odata.type":"#microsoft.graph.event","id":"{id}","subject":"{subject}","body":{{"contentType":"html","content":"<p>skipped</p>"}},"start":{{"dateTime":"{start}.0000000","timeZone":"{ZONE}"}},"end":{{"dateTime":"{end}.0000000","timeZone":"{ZONE}"}},"isAllDay":false,"isCancelled":false,"showAs":"busy","iCalUId":"ical-{id}","attendees":[{{"emailAddress":{{"name":"Skipped"}}}}],"onlineMeetingProvider":"teamsForBusiness","onlineMeeting":{{"joinUrl":"https://teams.microsoft.com/meet/{id}"}},"webLink":"https://outlook.office.com/calendar/item/{id}"}}"##
    )
}

const NEXT: &str = "https://graph.microsoft.com/v1.0/me/calendarView/delta?$skiptoken=page-2";
const DELTA: &str = "https://graph.microsoft.com/v1.0/me/calendarView/delta?$deltatoken=round-1";

fn delta_page(items: &[String], link: &str) -> String {
    let name = if link.contains("deltatoken") {
        "@odata.deltaLink"
    } else {
        "@odata.nextLink"
    };
    format!(r#"{{"value":[{}],"{name}":"{link}"}}"#, items.join(","))
}

#[test]
fn calendar_view_page_accepts_250_events_and_validates_its_next_link() {
    let events: Vec<String> = (0..calendar::MAX_PAGE_ITEMS)
        .map(|index| {
            delta_event(
                &format!("e{index}"),
                "Synthetic",
                "2028-02-28T09:00:00",
                "2028-02-28T10:00:00",
            )
        })
        .collect();
    let response = format!(
        r#"{{"value":[{}],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/calendarView?$skiptoken=next"}}"#,
        events.join(",")
    );
    let (page, next) = calendar::parse_view_page(response.as_bytes(), &wall()).unwrap();
    assert_eq!(page.events.len(), 250);
    assert!(page.first_page_only);
    assert_eq!(
        next.as_deref(),
        Some("/v1.0/me/calendarView?$skiptoken=next")
    );
    assert_eq!(
        calendar::parse(response.as_bytes(), &wall(), Source::Graph),
        Err(Error::TooManyEvents)
    );
    let too_many = format!(r#"{{"value":[{},{}]}}"#, events.join(","), events[0]);
    assert_eq!(
        calendar::parse_view_page(too_many.as_bytes(), &wall()),
        Err(Error::TooManyEvents)
    );
}

#[test]
fn calendar_view_skips_only_undisplayable_ranges_and_counts_every_record() {
    let invalid = delta_event(
        "invalid",
        "Synthetic",
        "2028-02-28T09:00:00",
        "2028-02-28T09:00:00",
    );
    let valid = delta_event(
        "valid",
        "Synthetic",
        "2028-02-28T10:00:00",
        "2028-02-28T11:00:00",
    );
    let page = format!(r#"{{"value":[{invalid},{valid}]}}"#);
    let result = calendar::parse_view_page(page.as_bytes(), &wall()).unwrap();
    assert_eq!(result.0.events.len(), 1);
    assert_eq!(result.0.events[0].id, "valid");
    let missing_id = invalid.replace(r#""id":"invalid","#, "");
    let missing = format!(r#"{{"value":[{missing_id}]}}"#);
    assert_eq!(
        calendar::parse_view_page(missing.as_bytes(), &wall()),
        Err(Error::MissingField)
    );
    let oversized = format!(
        r#"{{"value":[{}]}}"#,
        vec![invalid.clone(); calendar::MAX_PAGE_ITEMS + 1].join(",")
    );
    assert_eq!(
        calendar::parse_view_page(oversized.as_bytes(), &wall()),
        Err(Error::TooManyEvents)
    );
    let unsafe_link = format!(
        r#"{{"value":[{invalid}],"@odata.nextLink":"https://example.com/v1.0/me/calendarView"}}"#
    );
    assert!(calendar::parse_view_page(unsafe_link.as_bytes(), &wall()).is_err());
    assert!(calendar::parse_view_page(br#"{"value":[{"#, &wall()).is_err());
    let stored = format!(r#"{{"cachedAt":"2028-02-28T08:00:00","value":[{invalid}]}}"#);
    assert_eq!(
        calendar::parse(stored.as_bytes(), &wall(), Source::Store),
        Err(Error::InvalidRange)
    );
}

#[test]
fn delta_pages_yield_changes_and_a_validated_link() {
    let page = delta_page(
        &[
            delta_event(
                "e1",
                "Seed swap",
                "2028-02-28T09:00:00",
                "2028-02-28T10:00:00",
            ),
            r#"{"id":"e2","@removed":{"reason":"deleted"}}"#.to_string(),
        ],
        NEXT,
    );
    let page = calendar::parse_delta(page.as_bytes(), &wall()).unwrap();
    assert_eq!(
        page.link,
        PageLink::Next("/v1.0/me/calendarView/delta?$skiptoken=page-2".to_string())
    );
    assert_eq!(page.changes.len(), 2);
    let Change::Upsert(event) = &page.changes[0] else {
        panic!("an upsert")
    };
    assert_eq!(event.id, "e1");
    assert_eq!(event.subject, "Seed swap");
    assert!(matches!(event.join, Some(Link::Allowed(_))));
    assert_eq!(page.changes[1], Change::Remove("e2".to_string()));

    let last = delta_page(&[], DELTA);
    assert!(matches!(
        calendar::parse_delta(last.as_bytes(), &wall())
            .unwrap()
            .link,
        PageLink::Delta(_)
    ));
}

#[test]
fn incomplete_occurrence_update_is_not_a_deletion() {
    let initial = delta_page(
        &[delta_event(
            "synthetic-noon",
            "Synthetic daily occurrence",
            "2028-02-28T12:00:00",
            "2028-02-28T12:30:00",
        )],
        DELTA,
    );
    let mut calendar = Calendar {
        events: Vec::new(),
        first_page_only: false,
        cached_at: None,
        response_schema: true,
        categories_complete: true,
    };
    calendar
        .apply(
            calendar::parse_delta(initial.as_bytes(), &wall())
                .unwrap()
                .changes,
        )
        .unwrap();
    let update = delta_page(
        &[
            r#"{"id":"synthetic-noon","type":"occurrence","subject":"Synthetic update"}"#
                .to_string(),
        ],
        DELTA,
    );
    assert!(
        calendar::parse_delta(update.as_bytes(), &wall())
            .unwrap()
            .reconcile
    );
    calendar
        .apply(
            calendar::parse_delta(update.as_bytes(), &wall())
                .unwrap()
                .changes,
        )
        .unwrap();
    assert_eq!(
        calendar.events_on(Date::new(2028, 2, 28).unwrap()).count(),
        1,
        "absent display fields must not delete an occurrence"
    );
}

#[test]
fn series_master_and_partial_pages_request_bounded_reconciliation() {
    let master = delta_event(
        "synthetic-master",
        "Synthetic template",
        "2028-01-01T12:00:00",
        "2028-01-01T12:30:00",
    )
    .replace(r#""subject""#, r#""type":"seriesMaster","subject""#);
    let page = calendar::parse_delta(delta_page(&[master], DELTA).as_bytes(), &wall()).unwrap();
    assert!(page.reconcile);
    assert!(page.changes.is_empty(), "a template is not an occurrence");
    let partial = r#"{"id":"synthetic-partial","type":"occurrence"}"#.to_string();
    let oversized = vec![partial; calendar::MAX_PAGE_ITEMS + 1];
    assert_eq!(
        calendar::parse_delta(delta_page(&oversized, DELTA).as_bytes(), &wall()),
        Err(Error::TooManyEvents)
    );
}

#[test]
fn delta_category_changes_replace_and_survive_the_store() {
    let original = delta_event(
        "category-event",
        "Synthetic",
        "2028-02-28T09:00:00",
        "2028-02-28T10:00:00",
    );
    let original = original.replacen(
        '{',
        r#"{"categories":["Blue","Red"],"responseStatus":{"response":"declined"},"#,
        1,
    );
    let page = calendar::parse_delta(delta_page(&[original], DELTA).as_bytes(), &wall()).unwrap();
    let mut agenda = Calendar {
        events: Vec::new(),
        first_page_only: false,
        cached_at: None,
        response_schema: true,
        categories_complete: true,
    };
    agenda.apply(page.changes).unwrap();
    assert_eq!(agenda.events[0].categories, ["Blue", "Red"]);
    assert_eq!(agenda.events[0].response, Response::Declined);
    let encoded = calendar::encode(&agenda, DateTime::parse("2028-02-28T08:00:00").unwrap());
    let stored = calendar::parse(encoded.as_bytes(), &utc(), Source::Store).unwrap();
    assert!(stored.categories_complete);
    assert_eq!(stored.events[0].categories, ["Blue", "Red"]);
    assert_eq!(stored.events[0].response, Response::Declined);
}

#[test]
fn undisplayable_delta_items_become_removals_so_sync_continues() {
    let page = delta_page(
        &[
            delta_event(
                "zero",
                "Reminder",
                "2028-02-28T09:00:00",
                "2028-02-28T09:00:00",
            ),
            delta_event(
                "reversed",
                "Odd",
                "2028-02-28T10:00:00",
                "2028-02-28T09:00:00",
            ),
            delta_event("e3", "Zone", "2028-02-28T09:00:00", "2028-02-28T10:00:00")
                .replace(ZONE, "Other zone"),
            r#"{"id":"no-times","subject":"Missing"}"#.to_string(),
        ],
        DELTA,
    );
    let page = calendar::parse_delta(page.as_bytes(), &wall()).unwrap();
    assert_eq!(
        page.changes,
        ["zero", "reversed", "e3"]
            .map(|id| Change::Remove(id.to_string()))
            .to_vec()
    );
    assert!(page.reconcile);
}

#[test]
fn malformed_delta_pages_fail_closed() {
    let event = delta_event("e1", "A", "2028-02-28T09:00:00", "2028-02-28T10:00:00");
    let no_id = event.replace(r#""id":"e1","#, "");
    let both = format!(r#"{{"value":[],"@odata.nextLink":"{NEXT}","@odata.deltaLink":"{DELTA}"}}"#);
    let too_many: Vec<String> = (0..=calendar::MAX_PAGE_ITEMS)
        .map(|index| format!(r#"{{"id":"r{index}","@removed":{{}}}}"#))
        .collect();
    for input in [
        delta_page(&[no_id], DELTA),
        delta_page(&[event.replace(r#""id":"e1""#, r#""id":"""#)], DELTA),
        delta_page(&[event.replace(r#""id":"e1""#, r#""id":"a b""#)], DELTA),
        delta_page(
            &[event.replace(r#""id":"e1""#, r#""id":"e1","id":"e2""#)],
            DELTA,
        ),
        format!(r#"{{"value":[{event}]}}"#),
        both,
        delta_page(
            std::slice::from_ref(&event),
            "https://evil.example/v1.0/me/calendarView/delta?x",
        ),
        delta_page(
            std::slice::from_ref(&event),
            "https://graph.microsoft.com/v1.0/me/messages/delta?x",
        ),
        delta_page(&too_many, DELTA),
        delta_page(std::slice::from_ref(&event), DELTA)[..40].to_string(),
    ] {
        assert!(
            calendar::parse_delta(input.as_bytes(), &wall()).is_err(),
            "{input}"
        );
    }
}

#[test]
fn changes_apply_by_id_in_start_order_within_the_store_limit() {
    let parse = |items: &[String]| {
        calendar::parse_delta(delta_page(items, DELTA).as_bytes(), &wall())
            .unwrap()
            .changes
    };
    let mut agenda = calendar::Calendar {
        events: Vec::new(),
        first_page_only: false,
        response_schema: true,
        cached_at: None,
        categories_complete: true,
    };
    agenda
        .apply(parse(&[
            delta_event("late", "Late", "2028-02-28T15:00:00", "2028-02-28T16:00:00"),
            delta_event(
                "early",
                "Early",
                "2028-02-28T08:00:00",
                "2028-02-28T09:00:00",
            ),
        ]))
        .unwrap();
    assert_eq!(
        agenda
            .events
            .iter()
            .map(|e| e.id.as_str())
            .collect::<Vec<_>>(),
        ["early", "late"]
    );
    // An update replaces the event with the same ID and keeps the order.
    agenda
        .apply(parse(&[
            delta_event(
                "late",
                "Moved",
                "2028-02-28T07:00:00",
                "2028-02-28T07:30:00",
            ),
            r#"{"id":"early","@removed":{"reason":"deleted"}}"#.to_string(),
            r#"{"id":"unknown","@removed":{"reason":"deleted"}}"#.to_string(),
        ]))
        .unwrap();
    assert_eq!(agenda.events.len(), 1);
    assert_eq!(agenda.events[0].subject, "Moved");

    let mut full = calendar::Calendar {
        events: vec![agenda.events[0].clone(); calendar::MAX_STORED_EVENTS],
        first_page_only: false,
        response_schema: true,
        cached_at: None,
        categories_complete: true,
    };
    for (index, event) in full.events.iter_mut().enumerate() {
        event.id = format!("e{index}");
    }
    assert_eq!(
        full.apply(parse(&[delta_event(
            "one-more",
            "Over",
            "2028-02-28T07:00:00",
            "2028-02-28T08:00:00"
        )])),
        Err(Error::TooManyEvents)
    );
}

#[test]
fn the_store_keeps_ids_and_links_but_checks_them_again_when_read() {
    let page = delta_page(
        &[delta_event(
            "e1",
            "Seed swap",
            "2028-02-28T09:00:00",
            "2028-02-28T10:00:00",
        )],
        DELTA,
    );
    let mut agenda = calendar::Calendar {
        events: Vec::new(),
        first_page_only: false,
        response_schema: true,
        cached_at: None,
        categories_complete: true,
    };
    agenda
        .apply(
            calendar::parse_delta(page.as_bytes(), &wall())
                .unwrap()
                .changes,
        )
        .unwrap();
    let refreshed = DateTime::parse("2028-02-28T08:30:00").unwrap();
    let stored = calendar::encode(&agenda, refreshed);
    let restored = calendar::parse(stored.as_bytes(), &utc(), Source::Store).unwrap();
    assert_eq!(restored.events[0].id, "e1");
    // The delta's iCalUId is the identity Search results are matched by.
    assert_eq!(agenda.events[0].uid, "ical-e1");
    assert_eq!(restored.events[0].uid, "ical-e1");
    assert_eq!(restored.events[0].join, agenda.events[0].join);
    assert_eq!(restored.events[0].outlook, agenda.events[0].outlook);
    // The first frame never offers links.
    let first = calendar::parse(stored.as_bytes(), &utc(), Source::Cache).unwrap();
    assert!(first.events[0].join.is_none() && first.events[0].outlook.is_none());
    // A store altered to hold an unapproved link is not trusted.
    let altered = stored.replace("https://teams.microsoft.com/", "https://evil.example/");
    let restored = calendar::parse(altered.as_bytes(), &utc(), Source::Store).unwrap();
    assert!(matches!(
        restored.events[0].join,
        Some(Link::Unavailable(_))
    ));
    // A store holds the delta window, more than one Graph page.
    let many = calendar::Calendar {
        events: vec![restored.events[0].clone(); calendar::MAX_EVENTS + 1],
        first_page_only: false,
        response_schema: true,
        cached_at: None,
        categories_complete: true,
    };
    let stored = calendar::encode(&many, refreshed);
    assert!(calendar::parse(stored.as_bytes(), &utc(), Source::Store).is_ok());
    assert_eq!(
        calendar::parse(stored.as_bytes(), &utc(), Source::Graph),
        Err(Error::TooManyEvents)
    );
}

#[test]
fn long_skipped_bodies_do_not_reject_a_delta_page() {
    let event = delta_event(
        "e1",
        "Big invite",
        "2028-02-28T09:00:00",
        "2028-02-28T10:00:00",
    )
    .replace(
        "<p>skipped</p>",
        &"<p>long invitation text</p>".repeat(3000),
    );
    assert!(event.len() > 4 * companion::json::MAX_STRING_BYTES);
    let page = calendar::parse_delta(delta_page(&[event], DELTA).as_bytes(), &wall()).unwrap();
    assert!(matches!(&page.changes[0], Change::Upsert(event) if event.subject == "Big invite"));
}

fn meeting(id: &str, start: &str, end: &str, all_day: bool, attendees: &[String]) -> String {
    let list: Vec<String> = attendees
        .iter()
        .map(|address| {
            format!(r#"{{"type":"required","emailAddress":{{"name":"Synthetic {address}","address":"{address}"}}}}"#)
        })
        .collect();
    format!(
        r#"{{"id":"{id}","subject":"Synthetic {id}","start":{{"dateTime":"{start}","timeZone":"{ZONE}"}},"end":{{"dateTime":"{end}","timeZone":"{ZONE}"}},"isAllDay":{all_day},"isCancelled":false,"showAs":"busy","attendees":[{}]}}"#,
        list.join(",")
    )
}

#[test]
fn attendees_are_capped_counted_deduplicated_and_stored() {
    let mut addresses: Vec<String> = (0..52)
        .map(|index| format!("person{index}@contoso.example"))
        .collect();
    // A case variant of the first address is the same person.
    addresses.insert(1, String::from("PERSON0@contoso.example"));
    let item = meeting(
        "big",
        "2028-02-28T09:00:00",
        "2028-02-28T10:00:00",
        false,
        &addresses,
    );
    let page = format!(r#"{{"value":[{item}],"@odata.deltaLink":"{DELTA}"}}"#);
    let mut agenda = Calendar {
        events: Vec::new(),
        first_page_only: false,
        response_schema: true,
        cached_at: None,
        categories_complete: true,
    };
    agenda
        .apply(
            calendar::parse_delta(page.as_bytes(), &wall())
                .unwrap()
                .changes,
        )
        .unwrap();
    let event = &agenda.events[0];
    assert_eq!(event.attendees.len(), calendar::MAX_ATTENDEES);
    assert_eq!(event.more_attendees, 2, "and 2 more");
    assert_eq!(event.attendees[0].address, "person0@contoso.example");
    assert_eq!(event.attendees[1].address, "person1@contoso.example");
    assert!(event.attendees[0].id.starts_with("invitee:"));
    let stored = calendar::encode(&agenda, DateTime::parse("2028-02-28T08:30:00").unwrap());
    let restored = calendar::parse(stored.as_bytes(), &utc(), Source::Store).unwrap();
    assert_eq!(restored.events[0].attendees, event.attendees);
    assert_eq!(restored.events[0].more_attendees, 2);
    // Hostile attendee data fails closed.
    for hostile in [
        r#""attendees":{}"#,
        r#""attendees":[{"emailAddress":{"address":1}}]"#,
        r#""attendeesMore":-1"#,
    ] {
        let item = meeting(
            "x",
            "2028-02-28T09:00:00",
            "2028-02-28T10:00:00",
            false,
            &[],
        )
        .replace(r#""attendees":[]"#, hostile);
        let page = format!(r#"{{"value":[{item}],"@odata.deltaLink":"{DELTA}"}}"#);
        assert!(
            calendar::parse_delta(page.as_bytes(), &wall()).is_err(),
            "{hostile}"
        );
    }
}

#[test]
fn responses_organizer_and_recurrence_are_read_and_stored() {
    let item = meeting(
        "series",
        "2028-02-28T09:00:00",
        "2028-02-28T10:00:00",
        false,
        &[
            String::from("a@contoso.example"),
            String::from("b@contoso.example"),
            String::from("c@contoso.example"),
            String::from("d@contoso.example"),
        ],
    );
    let mut answers = ["accepted", "tentativelyAccepted", "declined", "unexpected"].iter();
    let mut item = item
        .split("\"type\":\"required\",")
        .enumerate()
        .map(|(index, part)| {
            if index == 0 {
                String::from(part)
            } else {
                format!(
                    r#""type":"required","status":{{"response":"{}","time":"0001-01-01T00:00:00Z"}},{part}"#,
                    answers.next().unwrap()
                )
            }
        })
        .collect::<String>();
    item = item.replacen(
        r#""isAllDay""#,
        r#""type":"occurrence","organizer":{"emailAddress":{"name":"Synthetic Host","address":"host@contoso.example"}},"isAllDay""#,
        1,
    );
    let page = format!(r#"{{"value":[{item}],"@odata.deltaLink":"{DELTA}"}}"#);
    let mut agenda = Calendar {
        events: Vec::new(),
        first_page_only: false,
        response_schema: true,
        cached_at: None,
        categories_complete: true,
    };
    agenda
        .apply(
            calendar::parse_delta(page.as_bytes(), &wall())
                .unwrap()
                .changes,
        )
        .unwrap();
    let event = &agenda.events[0];
    let responses: Vec<Response> = event.attendees.iter().map(|a| a.response).collect();
    assert_eq!(
        responses,
        [
            Response::Accepted,
            Response::Tentative,
            Response::Declined,
            Response::None
        ]
    );
    assert_eq!(event.organizer.as_deref(), Some("Synthetic Host"));
    assert_eq!(event.organizer_address, "host@contoso.example");
    assert!(event.recurring);
    let stored = calendar::encode(&agenda, DateTime::parse("2028-02-28T08:30:00").unwrap());
    let restored = calendar::parse(stored.as_bytes(), &utc(), Source::Store).unwrap();
    assert_eq!(restored.events[0].attendees, event.attendees);
    assert_eq!(restored.events[0].organizer, event.organizer);
    assert_eq!(
        restored.events[0].organizer_address,
        event.organizer_address
    );
    for (field, expected) in [
        ("", ""),
        (r#","address":null"#, ""),
        (r#","address":"not an address""#, ""),
        (
            r#","address":"  host@contoso.example  ""#,
            "host@contoso.example",
        ),
    ] {
        let older = stored.replace(r#","address":"host@contoso.example""#, field);
        let restored = calendar::parse(older.as_bytes(), &utc(), Source::Store).unwrap();
        assert_eq!(
            restored.events[0].organizer.as_deref(),
            Some("Synthetic Host")
        );
        assert_eq!(restored.events[0].organizer_address, expected);
    }
    assert!(restored.events[0].recurring);
    // A single instance is not recurring; a hostile organizer fails closed.
    let single = item.replace(r#""type":"occurrence""#, r#""type":"singleInstance""#);
    let page = format!(r#"{{"value":[{single}],"@odata.deltaLink":"{DELTA}"}}"#);
    let changes = calendar::parse_delta(page.as_bytes(), &wall())
        .unwrap()
        .changes;
    assert!(matches!(&changes[0], Change::Upsert(event) if !event.recurring));
    let hostile = item.replace(r#""name":"Synthetic Host""#, r#""name":7"#);
    let page = format!(r#"{{"value":[{hostile}],"@odata.deltaLink":"{DELTA}"}}"#);
    assert!(calendar::parse_delta(page.as_bytes(), &wall()).is_err());
}

#[test]
fn people_see_the_invitees_of_the_meeting_in_progress_else_the_next_one_today() {
    let one = [String::from("a@contoso.example")];
    let items = [
        meeting(
            "now",
            "2028-02-28T09:00:00",
            "2028-02-28T10:00:00",
            false,
            &one,
        ),
        meeting(
            "later",
            "2028-02-28T11:00:00",
            "2028-02-28T12:00:00",
            false,
            &one,
        ),
        meeting(
            "alone",
            "2028-02-28T10:00:00",
            "2028-02-28T10:30:00",
            false,
            &[],
        ),
        meeting(
            "day",
            "2028-02-28T00:00:00",
            "2028-02-29T00:00:00",
            true,
            &one,
        ),
        meeting(
            "tomorrow",
            "2028-02-29T09:00:00",
            "2028-02-29T10:00:00",
            false,
            &one,
        ),
    ];
    let input = format!(r#"{{"value":[{}]}}"#, items.join(","));
    let agenda = calendar::parse(input.as_bytes(), &wall(), Source::Graph).unwrap();
    let seconds = |time: &str| DateTime::parse(time).unwrap().seconds();
    // Calendar writes the record at its refresh; People reads it later.
    let written = |at: &str| {
        companion::people::decode_meetings(&agenda.invitee_record(DateTime::parse(at).unwrap()))
            .unwrap()
    };
    let starts = [
        ("now", "2028-02-28T09:00:00"),
        ("later", "2028-02-28T11:00:00"),
    ];
    let named = |meetings: &[companion::people::Meeting], now: &str| {
        companion::people::invited(meetings, seconds(now)).map(|meeting| {
            assert_eq!(meeting.invitees.len(), 1, "attendee kept");
            starts
                .iter()
                .find(|(_, start)| seconds(start) == meeting.start)
                .map_or("?", |(name, _)| *name)
        })
    };
    let invited = |now: &str| named(&written(now), now);
    // "alone" (no attendees) and the all-day event are never written.
    assert_eq!(written("2028-02-28T08:00:00").len(), 3);
    assert_eq!(
        named(&written("2028-02-28T08:00:00"), "2028-02-28T12:30:00"),
        None
    );
    assert_eq!(
        named(&written("2028-02-28T08:00:00"), "2028-02-28T09:30:00"),
        Some("now")
    );
    assert_eq!(invited("2028-02-28T08:00:00"), None, "not started");
    assert_eq!(invited("2028-02-28T09:30:00"), Some("now"), "in progress");
    assert_eq!(
        invited("2028-02-28T10:15:00"),
        None,
        "no attendees: skipped; later meeting has not started"
    );
    assert_eq!(invited("2028-02-28T11:00:00"), Some("later"));
    assert_eq!(
        invited("2028-02-28T12:30:00"),
        None,
        "never tomorrow's meeting"
    );
}

#[test]
fn inline_join_follows_the_timing_rule() {
    let item = |id: &str, start: &str, end: &str, join: bool| {
        let link = if join {
            r#","onlineMeetingProvider":"teamsForBusiness","onlineMeeting":{"joinUrl":"https://teams.microsoft.com/meet/synthetic"}"#
        } else {
            ""
        };
        format!(
            r#"{{"id":"{id}","subject":"Synthetic {id}","start":{{"dateTime":"{start}","timeZone":"{ZONE}"}},"end":{{"dateTime":"{end}","timeZone":"{ZONE}"}},"isAllDay":false,"isCancelled":false,"showAs":"busy"{link}}}"#
        )
    };
    let input = format!(
        r#"{{"value":[{},{},{}]}}"#,
        item("first", "2028-02-28T09:00:00", "2028-02-28T09:30:00", true),
        item("second", "2028-02-28T11:00:00", "2028-02-28T12:00:00", true),
        item("plain", "2028-02-28T13:00:00", "2028-02-28T14:00:00", false),
    );
    let agenda = calendar::parse(input.as_bytes(), &wall(), Source::Graph).unwrap();
    let index = |id: &str| {
        agenda
            .events
            .iter()
            .position(|event| event.id == id)
            .unwrap()
    };
    let at = |time: &str| DateTime::parse(time).unwrap();
    let (first, second, plain) = (index("first"), index("second"), index("plain"));
    // No event before the first: Join shows any time before its start.
    assert!(agenda.joinable(first, at("2028-02-28T06:00:00")));
    assert!(agenda.joinable(first, at("2028-02-28T09:29:59")), "during");
    assert!(
        !agenda.joinable(first, at("2028-02-28T09:30:00")),
        "no grace after the end"
    );
    // The second waits until strictly after the first ended.
    assert!(!agenda.joinable(second, at("2028-02-28T09:15:00")));
    assert!(
        !agenda.joinable(second, at("2028-02-28T09:30:00")),
        "strictly after"
    );
    assert!(agenda.joinable(second, at("2028-02-28T09:30:01")));
    assert!(
        agenda.joinable(second, at("2028-02-28T10:45:00")),
        "15-minute approach"
    );
    assert!(
        !agenda.joinable(plain, at("2028-02-28T13:10:00")),
        "no join link"
    );
    assert!(!agenda.joinable(99, at("2028-02-28T13:10:00")));
}

struct FakeGraph {
    events: usize,
    html: bool,
    requests: usize,
    peak: usize,
}

impl FakeGraph {
    /// Serves `path` with the `Prefer` header `prefer`: the page size, and
    /// text bodies only when they are asked for.
    fn respond(&mut self, path: &str, prefer: &str) -> String {
        self.requests += 1;
        let size: usize = prefer
            .split("maxpagesize=")
            .nth(1)
            .and_then(|rest| rest.split(',').next())
            .and_then(|number| number.trim().parse().ok())
            .unwrap();
        let text = prefer.contains(r#"outlook.body-content-type="text""#);
        let first: usize = path
            .split("$skiptoken=")
            .nth(1)
            .map_or(0, |offset| offset.parse().unwrap());
        let last = (first + size).min(self.events);
        let items: Vec<String> = (first..last)
            .map(|index| calendar_data::delta_event(index, self.html && !text, true))
            .collect();
        let link = if last < self.events {
            format!("https://graph.microsoft.com/v1.0/me/calendarView/delta?$skiptoken={last}")
        } else {
            DELTA.to_string()
        };
        let body = delta_page(&items, &link);
        self.peak = self.peak.max(body.len());
        body
    }
}

struct Measured<'a> {
    graph: FakeGraph,
    prefer: &'a str,
}

impl companion::sync::Round for Measured<'_> {
    type Error = Error;
    fn complete(&mut self, _: &mut Calendar) -> Result<(), Error> {
        Ok(())
    }
    fn fetch(&mut self, path: &str) -> Result<calendar::DeltaPage, Error> {
        let body = self.graph.respond(path, self.prefer);
        assert!(body.len() <= companion::json::MAX_RESPONSE_BYTES);
        calendar::parse_delta(body.as_bytes(), &utc())
    }
    fn save(&mut self, _: &Calendar) -> Result<(), Error> {
        Ok(())
    }
    fn promote(&mut self, _: &PageLink) -> Result<(), Error> {
        Ok(())
    }
}

/// Runs one round over a busy synthetic window; returns the request count
/// and the largest response.
fn measure(prefer: &str, html: bool) -> (usize, usize) {
    const EVENTS: usize = 150;
    let mut round = Measured {
        graph: FakeGraph {
            events: EVENTS,
            html,
            requests: 0,
            peak: 0,
        },
        prefer,
    };
    let mut dataset = Calendar {
        events: Vec::new(),
        first_page_only: false,
        response_schema: true,
        cached_at: None,
        categories_complete: true,
    };
    companion::sync::run(
        &mut round,
        &mut dataset,
        "/v1.0/me/calendarView/delta?startDateTime=2028-02-27T23:00:00Z".to_string(),
    )
    .unwrap();
    assert_eq!(dataset.events.len(), EVENTS);
    (round.graph.requests, round.graph.peak)
}

#[test]
fn a_busy_window_completes_in_few_requests_within_the_response_limit() {
    use companion::graph::prefer_delta;
    let before = measure("odata.maxpagesize=10", true);
    let html = measure("odata.maxpagesize=50", true);
    let after = measure(&prefer_delta(50), true);
    let fallback = measure(&prefer_delta(10), true);
    println!(
        "150 busy events: before (10, HTML) {before:?}; 50 with HTML {html:?}; after (50, text) {after:?}; fallback (10, text) {fallback:?} (requests, peak bytes)"
    );
    assert_eq!(before.0, 15);
    assert_eq!(after.0, 3);
    // Even if Graph ignores the text preference, a page stays in the limit;
    // larger events use the fallback size.
    assert!(html.1 < companion::json::MAX_RESPONSE_BYTES);
    assert!(after.1 < html.1);
}
