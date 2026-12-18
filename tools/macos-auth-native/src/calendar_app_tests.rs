use super::*;
use companion::{auth::Owner, json::push_string};

fn request() -> Request {
    Request::parse(input("").as_bytes()).unwrap()
}

fn input(extra: &str) -> String {
    format!(
        r#"{{"start":"2026-03-16T00:00:00Z","end":"2026-04-06T00:00:00Z","timeZone":"Europe/Oslo","query":""{extra}}}"#
    )
}

fn event(id: usize) -> String {
    format!(
        r#"{{"id":"event-{id}","start":{{"dateTime":"2026-03-16T09:00:00","timeZone":"UTC"}},"end":{{"dateTime":"2026-03-16T10:00:00","timeZone":"UTC"}},"isAllDay":false}}"#
    )
}

fn page(events: &[String], next: Option<&str>) -> Secret {
    let mut body = format!(r#"{{"value":[{}]"#, events.join(","));
    if let Some(next) = next {
        body.push_str(",\"@odata.nextLink\":");
        push_string(&mut body, next);
    }
    body.push('}');
    Secret(body.into_bytes())
}

fn event_with_attendees(id: usize, count: usize) -> String {
    let attendees = (0..count)
        .map(|index| {
            format!(
                r#"{{"emailAddress":{{"name":"Synthetic participant {index}","address":"participant-{index}@example.invalid"}},"status":{{"response":"accepted"}}}}"#
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let mut large = event(id);
    large.pop();
    large.push_str(",\"attendees\":[");
    large.push_str(&attendees);
    large.push_str("]}");
    large
}

#[test]
fn large_attendee_page_is_read_but_kept_attendees_remain_bounded() {
    let bytes = page(&[event_with_attendees(1, 700)], None);
    assert!(bytes.len() > 65_536 && bytes.len() < PAGE_BYTES);
    let mut calls = 0;
    let calendar = window(&request(), |_| {
        calls += 1;
        Ok(Secret(bytes.to_vec()))
    })
    .unwrap();
    assert_eq!(calls, 1);
    assert_eq!(calendar.events.len(), 1);
    assert_eq!(calendar.events[0].attendees.len(), calendar::MAX_ATTENDEES);
    assert_eq!(calendar.events[0].more_attendees, 650);
}

#[test]
fn parser_sized_pages_restart_instead_of_failing_after_transport() {
    let large = page(
        &(0..25)
            .map(|id| event_with_attendees(id, 350))
            .collect::<Vec<_>>(),
        None,
    );
    let small = page(
        &(100..112)
            .map(|id| event_with_attendees(id, 350))
            .collect::<Vec<_>>(),
        None,
    );
    assert!(large.len() > PAGE_BYTES && large.len() < calendar_wire::MAX_BYTES);
    assert!(small.len() < PAGE_BYTES);
    let mut paths = Vec::new();
    let calendar = window(&request(), |path| {
        paths.push(path.to_owned());
        Ok(Secret(if paths.len() == 1 {
            large.to_vec()
        } else {
            small.to_vec()
        }))
    })
    .unwrap();
    assert_eq!(paths.len(), 2);
    assert!(paths[0].contains("$top=25") && paths[1].contains("$top=12"));
    assert_eq!(calendar.events.len(), 12);
    assert!(
        calendar
            .events
            .iter()
            .all(|event| event.id.starts_with("event-1"))
    );
}

#[test]
fn retired_search_mode_is_rejected_before_private_input_or_authentication() {
    for arguments in [
        vec!["--calendar-search".into()],
        vec!["--calendar-search".into(), "--calendar-window".into()],
        vec!["--verify-owner".into(), "--calendar-search".into()],
        vec!["--help".into(), "--calendar-search".into()],
    ] {
        assert_eq!(Mode::select(&arguments).unwrap_err().stage, "arguments");
    }
}

#[test]
fn calendar_modes_cannot_mix_with_other_worker_commands() {
    assert_eq!(
        Mode::select(&["--calendar-window".into()]).unwrap(),
        Some(Mode::Window)
    );
    for extra in [
        "--people-verify",
        "--verify-owner",
        "--files-search",
        "--help",
        "--calendar-window",
        "--calendar-search",
    ] {
        for arguments in [
            vec!["--calendar-window".into(), extra.into()],
            vec![extra.into(), "--calendar-window".into()],
        ] {
            assert!(Mode::select(&arguments).is_err());
        }
    }
    assert_eq!(Mode::select(&["--snapshot".into()]).unwrap(), None);
}

#[test]
fn request_requires_exact_utc_dates_bounded_range_and_known_unique_fields() {
    let valid = input("");
    assert!(Request::parse(valid.as_bytes()).is_ok());
    for start in [
        "2026-03-16T00:00:00",
        "2026-03-16T00:00:00z",
        "2026-03-16T00:00:00+00:00",
        "2026-03-16T00:00:00.0Z",
        "2026-02-29T00:00:00Z",
        "2026-03-16T24:00:00Z",
        "2026-03-16T00:60:00Z",
        "2026-03-16T00:00:60Z",
        "0000-03-16T00:00:00Z",
        "2026-04-06T00:00:00Z",
        "2026-04-07T00:00:00Z",
        "2026-03-04T23:59:59Z",
    ] {
        let body = valid.replace("2026-03-16T00:00:00Z", start);
        assert!(Request::parse(body.as_bytes()).is_err(), "{start}");
    }
    let maximum = valid.replace("2026-03-16T00:00:00Z", "2026-03-05T00:00:00Z");
    assert!(Request::parse(maximum.as_bytes()).is_ok());
    for extra in [r#","query":"""#, r#","unknown":true"#] {
        assert!(Request::parse(input(extra).as_bytes()).is_err());
    }
    assert!(Request::parse(&vec![b' '; 4097]).is_err());
    assert!(Request::parse(b"{\"query\":\"\xff\"}").is_err());
}

#[test]
fn window_rejects_nonempty_queries_and_preserves_zone_validation() {
    let valid = input("");
    assert!(Request::parse(valid.as_bytes()).unwrap().query.is_empty());
    let query = |value: &str| {
        let mut quoted = String::new();
        push_string(&mut quoted, value);
        valid.replace(r#""query":"""#, &format!(r#""query":{quoted}"#))
    };
    for text in [
        "meeting".into(),
        "é".into(),
        "meeting \"subject\"".into(),
        "é".repeat(1024),
        "é".repeat(1025),
        " ".into(),
        "\n".into(),
        "x\u{202e}".into(),
    ] {
        assert!(Request::parse(query(&text).as_bytes()).is_err());
    }
    for zone in [
        String::new(),
        "z".repeat(129),
        "Europe\\Oslo".into(),
        "x\n".into(),
    ] {
        let mut quoted = String::new();
        push_string(&mut quoted, &zone);
        let body = valid.replace("\"Europe/Oslo\"", &quoted);
        assert!(Request::parse(body.as_bytes()).is_err());
    }
}

#[test]
fn owner_pin_is_both_or_neither_and_matches_before_dataset_access() {
    let tenant = "00000000-0000-4000-8000-000000000001";
    let object = "00000000-0000-4000-8000-000000000002";
    let owner = Owner::new(tenant, object).unwrap();
    assert!(request().check_owner(owner).is_ok());
    let body = input(&format!(r#","tenant":"{tenant}","owner":"{object}""#));
    let pinned = Request::parse(body.as_bytes()).unwrap();
    assert!(pinned.check_owner(owner).is_ok());
    assert_eq!(
        pinned
            .check_owner(Owner::new(object, tenant).unwrap())
            .unwrap_err()
            .stage,
        "calendar_owner_mismatch"
    );
    for extra in [
        format!(r#","tenant":"{tenant}""#),
        format!(r#","owner":"{object}""#),
        r#","tenant":null,"owner":null"#.into(),
        format!(r#","tenant":"invalid","owner":"{object}""#),
        format!(r#","tenant":"{tenant}","owner":"00000000-0000-0000-0000-000000000000""#),
    ] {
        assert!(Request::parse(input(&extra).as_bytes()).is_err());
    }
}

#[test]
fn complete_window_is_atomic_and_uses_validated_next_paths() {
    let mut calls = Vec::new();
    let calendar = window(&request(), |path| {
        calls.push(path.to_owned());
        Ok(if calls.len() == 1 {
            page(
                &[event(1)],
                Some("https://graph.microsoft.com/v1.0/me/calendarView?$skiptoken=next"),
            )
        } else {
            page(&[event(2)], None)
        })
    })
    .unwrap();
    assert_eq!(calendar.events.len(), 2);
    assert!(!calendar.first_page_only);
    assert!(calls[0].contains("startDateTime=2026-03-16T00:00:00Z"));
    assert!(calls[0].contains("$top=25"));
    assert_eq!(calls[1], "/v1.0/me/calendarView?$skiptoken=next");

    for stage in ["graph_http", "http_transport", "calendar_response"] {
        let mut calls = 0;
        let result = window(&request(), |_| {
            calls += 1;
            if calls == 1 {
                Ok(page(
                    &[event(1)],
                    Some("https://graph.microsoft.com/v1.0/me/calendarView?p=2"),
                ))
            } else if stage == "calendar_response" {
                Ok(Secret(b"invalid".to_vec()))
            } else {
                Err(Failure::new(stage, 0))
            }
        });
        assert_eq!(result.unwrap_err().stage, stage);
        assert_eq!(calls, 2);
    }
}

#[test]
fn unsafe_continuations_fail_before_another_request() {
    for link in [
        "https://evil.invalid/v1.0/me/calendarView?p=2",
        "https://graph.microsoft.com.evil.invalid/v1.0/me/calendarView?p=2",
        "https://graph.microsoft.com@evil.invalid/v1.0/me/calendarView?p=2",
        "http://graph.microsoft.com/v1.0/me/calendarView?p=2",
        "https://graph.microsoft.com/v1.0/me/calendarView/delta?p=2",
        "https://graph.microsoft.com/v1.0/me/messages?p=2",
        "https://graph.microsoft.com/v1.0/me/calendarView?p=2#fragment",
        "/v1.0/me/calendarView?p=2",
    ] {
        let mut calls = 0;
        assert!(
            window(&request(), |_| {
                calls += 1;
                Ok(page(&[event(1)], Some(link)))
            })
            .is_err(),
            "{link}"
        );
        assert_eq!(calls, 1);
    }
}

#[test]
fn oversized_continuation_restarts_with_smaller_page_and_discards_old_events() {
    let mut calls = Vec::new();
    let result = window(&request(), |path| {
        calls.push(path.to_owned());
        match calls.len() {
            1 => Ok(page(
                &[event(1)],
                Some("https://graph.microsoft.com/v1.0/me/calendarView?p=2"),
            )),
            2 => Err(Failure::new("http_response_too_large", 0)),
            _ => Ok(page(&[event(2)], None)),
        }
    })
    .unwrap();
    assert_eq!(calls.len(), 3);
    assert!(calls[2].contains("$top=12"));
    assert_eq!(result.events.len(), 1);
    assert_eq!(result.events[0].id, "event-2");

    let mut calls = 0;
    let error = window(&request(), |_| {
        calls += 1;
        Err(Failure::new("http_response_too_large", 0))
    })
    .unwrap_err();
    assert_eq!(error.stage, "http_response_too_large");
    assert_eq!(calls, 5); // 25, 12, 6, 3, 1; never retries a single oversized event.
}

#[test]
fn request_and_event_caps_fail_closed_including_duplicate_pages() {
    let next = "https://graph.microsoft.com/v1.0/me/calendarView?p=again";
    let mut calls = 0;
    let result = window(&request(), |_| {
        calls += 1;
        Ok(page(&[], Some(next)))
    });
    assert_eq!(result.unwrap_err().stage, "calendar_page_limit");
    assert_eq!(calls, MAX_REQUESTS - 1);

    let batch: Vec<_> = (0..250).map(event).collect();
    let mut calls = 0;
    let result = window(&request(), |_| {
        calls += 1;
        Ok(page(&batch, Some(next)))
    });
    assert_eq!(result.unwrap_err().stage, "calendar_event_limit");
    assert_eq!(calls, 5);
    let mut calls = 0;
    let complete = window(&request(), |_| {
        calls += 1;
        Ok(page(&batch, (calls < 4).then_some(next)))
    })
    .unwrap();
    assert_eq!(complete.events.len(), 1000);
    assert!(!complete.first_page_only);
}

#[test]
fn window_preserves_utc_event_parsing_without_search_envelopes() {
    let calendar = window(&request(), |_| Ok(page(&[event(1)], None))).unwrap();
    assert_eq!(calendar.events.len(), 1);
    assert_eq!(calendar.events[0].id, "event-1");
    assert_eq!(calendar.events[0].utc_start.iso(), "2026-03-16T09:00:00");
    assert_eq!(calendar.events[0].utc_end.iso(), "2026-03-16T10:00:00");
    assert!(!calendar.first_page_only);

    let body = format!(
        r#"{{"value":[{{"hitsContainers":[{{"hits":[{{"resource":{}}}]}}]}}]}}"#,
        event(1)
    );
    let error = window(&request(), |_| Ok(Secret(body.as_bytes().to_vec()))).unwrap_err();
    assert_eq!(error.stage, "calendar_response");
}
