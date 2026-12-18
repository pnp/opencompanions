use companion::calendar::{self, Date, DateTime};
use companion::graph::{self, Cause, Failure, Stage};

#[test]
fn cached_account_requires_the_same_verified_tenant_and_a_fresh_timestamp() {
    let object = "00000000-0000-4000-8000-000000000001";
    let tenant = "00000000-0000-4000-8000-000000000002";
    let entry = graph::CachedAccount {
        object: object.into(),
        tenant: tenant.into(),
        address: Some("example@example.invalid".into()),
        principal: Some("login@example.invalid".into()),
        mail: Some("example@example.invalid".into()),
        display_name: Some("Example User".into()),
        fetched: 100,
    };
    let bytes = entry.encode();
    let saved = graph::CachedAccount::decode(&bytes).unwrap();
    assert_eq!(saved, entry);
    assert!(saved.fresh(object, tenant, 100 + 172_799, 172_800));
    assert!(!saved.fresh(tenant, tenant, 101, 172_800));
    assert!(!saved.fresh(object, object, 101, 172_800));
    assert!(!saved.fresh(object, tenant, 99, 172_800));
    assert!(!saved.fresh(object, tenant, 100 + 172_800, 172_800));
    assert!(graph::CachedAccount::decode(&bytes[..bytes.len() - 1]).is_none());
}

#[test]
fn confirmed_profile_preserves_fields_and_reads_the_older_address_format() {
    let profile = graph::parse_account_profile(br#"{"id":"00000000-0000-4000-8000-000000000001","userPrincipalName":"login@example.invalid","mail":"mail@example.invalid","displayName":"Example User"}"#).unwrap();
    assert_eq!(profile.principal.as_deref(), Some("login@example.invalid"));
    assert_eq!(profile.mail.as_deref(), Some("mail@example.invalid"));
    assert_eq!(profile.display_name.as_deref(), Some("Example User"));
    assert!(
        graph::parse_account_profile(br#"{"id":"x","displayName":"a","displayName":"b"}"#).is_err()
    );
    let mut old = companion::codec::Writer::default();
    old.u8(1);
    old.text("00000000-0000-4000-8000-000000000001");
    old.text("00000000-0000-4000-8000-000000000002");
    old.text("mail@example.invalid");
    old.i64(100);
    let entry = graph::CachedAccount::decode(&old.0).unwrap();
    assert_eq!(entry.address.as_deref(), Some("mail@example.invalid"));
    assert_eq!(entry.display_name, None);
}

#[test]
fn endpoint_scopes_ignore_queries_and_user_identifiers() {
    use graph::Endpoint;
    assert_eq!(
        graph::endpoint(graph::ACCOUNT_PATH, false),
        Endpoint::Account
    );
    assert_eq!(graph::endpoint(graph::ME_PATH, false), Endpoint::Account);
    assert_eq!(graph::endpoint(graph::PEOPLE_PATH, false), Endpoint::People);
    assert_eq!(
        graph::endpoint("/v1.0/me/people?$skiptoken=private", false),
        Endpoint::People
    );
    assert_eq!(graph::endpoint(graph::SEARCH_PATH, true), Endpoint::Search);
    assert_eq!(graph::endpoint(graph::SEARCH_PATH, false), Endpoint::Global);
    assert_eq!(
        graph::endpoint(companion::presence::GRAPH_PATH, true),
        Endpoint::Presence
    );
    assert_eq!(
        graph::endpoint(companion::presence::GRAPH_PATH, false),
        Endpoint::Global
    );
    let id = "00000000-0000-4000-8000-000000000001";
    assert_eq!(
        graph::endpoint(&format!("/v1.0/users/{id}"), false),
        Endpoint::Account
    );
    assert_eq!(
        graph::endpoint(&format!("/v1.0/users/{id}/photos/48x48/$value"), false),
        Endpoint::UserPhoto
    );
    assert_eq!(
        graph::endpoint(&format!("/v1.0/users/{id}/presence"), false),
        Endpoint::Presence
    );
    assert_eq!(
        graph::endpoint("/v1.0/users/private/presence", false),
        Endpoint::Global
    );
    assert_eq!(
        graph::endpoint("/v1.0/users/private/photos/48x48/$value", false),
        Endpoint::Global
    );
}

#[test]
fn calendar_view_requests_two_local_days_in_utc_with_displayed_fields_only() {
    let at = |day, hour| DateTime {
        date: Date::new(2028, 2, day).unwrap(),
        hour,
        minute: 0,
        second: 0,
    };
    let path = graph::calendar_view_path(at(27, 23), at(29, 23), graph::CALENDAR_VIEW_PAGE_SIZE);
    assert_eq!(
        path,
        "/v1.0/me/calendarView?startDateTime=2028-02-27T23:00:00Z&endDateTime=2028-02-29T23:00:00Z\
         &$select=id,subject,start,end,isAllDay,isCancelled,showAs,location,bodyPreview,onlineMeeting,\
         onlineMeetingProvider,webLink,organizer,type,attendees,iCalUId,categories,responseStatus&$top=250&$orderby=start/dateTime"
    );
    assert!(!path.contains(",body,"));
    assert_eq!(
        graph::ME_PATH,
        "/v1.0/me?$select=id,mail,userPrincipalName,displayName"
    );
    assert_eq!(graph::host(), "graph.microsoft.com");
    assert_eq!(graph::resource(), "https://graph.microsoft.com");
}

#[test]
fn calendar_view_categories_and_responses_survive_store_and_delta_repair() {
    use calendar::{Change, Response, Source};

    let time = calendar::from_utc(Some);
    let page = br#"{"value":[{"id":"event-1","start":{"dateTime":"2028-02-28T09:00:00","timeZone":"UTC"},"end":{"dateTime":"2028-02-28T10:00:00","timeZone":"UTC"},"isAllDay":false,"showAs":"busy","categories":["Blue"],"responseStatus":{"response":"accepted"}}]}"#;
    let (mut agenda, _) = calendar::parse_view_page(page, &time).unwrap();
    assert!(agenda.response_schema && agenda.categories_complete);
    assert_eq!(agenda.events[0].self_response, Some(Response::Accepted));
    assert_eq!(agenda.events[0].response, Response::Accepted);
    assert_eq!(agenda.events[0].categories, ["Blue"]);

    let now = DateTime::parse("2028-02-28T08:00:00").unwrap();
    let saved = calendar::encode(&agenda, now);
    assert_eq!(saved.matches("\"responseStatus\"").count(), 1);
    let restored = calendar::parse(saved.as_bytes(), &time, Source::Store).unwrap();
    assert!(restored.response_schema && restored.categories_complete);
    assert_eq!(restored.events[0].self_response, Some(Response::Accepted));
    assert_eq!(restored.events[0].response, Response::Accepted);
    assert_eq!(restored.events[0].categories, ["Blue"]);

    for (field, response_schema, categories_complete) in [
        ("selfResponseSchema", false, true),
        ("categoriesComplete", true, false),
    ] {
        let legacy = saved.replace(&format!(",\"{field}\":true"), "");
        let legacy = calendar::parse(legacy.as_bytes(), &time, Source::Store).unwrap();
        assert_eq!(legacy.response_schema, response_schema);
        assert_eq!(legacy.categories_complete, categories_complete);
        let duplicate = saved.replace(
            &format!("\"{field}\":true"),
            &format!("\"{field}\":true,\"{field}\":false"),
        );
        assert!(calendar::parse(duplicate.as_bytes(), &time, Source::Store).is_err());
    }

    let partial = br#"{"value":[{"id":"event-1","type":"occurrence","subject":"Update"}],"@odata.deltaLink":"https://graph.microsoft.com/v1.0/me/calendarView/delta?$deltatoken=round"}"#;
    let delta = calendar::parse_delta(partial, &time).unwrap();
    assert!(delta.reconcile);
    assert!(delta.changes.is_empty());
    agenda.apply(delta.changes).unwrap();
    assert_eq!(agenda.events[0].self_response, Some(Response::Accepted));
    assert_eq!(agenda.events[0].categories, ["Blue"]);

    let removed = br#"{"value":[{"id":"event-1","@removed":{"reason":"deleted"}}],"@odata.deltaLink":"https://graph.microsoft.com/v1.0/me/calendarView/delta?$deltatoken=round"}"#;
    let delta = calendar::parse_delta(removed, &time).unwrap();
    assert_eq!(delta.changes, [Change::Remove("event-1".into())]);
    agenda.apply(delta.changes).unwrap();
    assert!(agenda.events.is_empty());
}

#[test]
fn incremental_delta_utc_zone_name_updates_instead_of_removing() {
    use calendar::Change;

    let time = calendar::from_utc(Some);
    let page = br#"{"value":[{"id":"event-1","type":"singleInstance","subject":"Renamed","start":{"dateTime":"2028-02-28T09:00:00.0000000Z","timeZone":"tzone://Microsoft/Utc"},"end":{"dateTime":"2028-02-28T10:00:00.0000000Z","timeZone":"tzone://Microsoft/Utc"},"isAllDay":false}],"@odata.deltaLink":"https://graph.microsoft.com/v1.0/me/calendarView/delta?$deltatoken=round"}"#;
    let delta = calendar::parse_delta(page, &time).unwrap();
    assert!(!delta.reconcile);
    let [Change::Upsert(event)] = delta.changes.as_slice() else {
        panic!("expected one update, got {:?}", delta.changes);
    };
    assert_eq!(event.subject, "Renamed");
    assert_eq!(
        event.utc_start,
        DateTime::parse("2028-02-28T09:00:00").unwrap()
    );
    assert_eq!(
        event.utc_end,
        DateTime::parse("2028-02-28T10:00:00").unwrap()
    );
}

#[test]
fn search_body_escapes_the_query_and_asks_for_one_event_page() {
    let body = graph::search_body("a\"b\\c\n</script>");
    assert_eq!(
        body,
        r#"{"requests":[{"entityTypes":["event"],"query":{"queryString":"a\"b\\c\u000a</script>"},"from":0,"size":25}]}"#
    );
    assert!(companion::json::validate(body.as_bytes()).is_ok());
    assert_eq!(graph::SEARCH_SIZE, 25);
}

#[test]
fn stored_zone_names_are_plain_windows_names_only() {
    assert!(graph::safe_zone_name("W. Europe Standard Time"));
    for zone in ["", "a\"b", "a\r\nX: y", "a\\b", "é", &"z".repeat(129)] {
        assert!(!graph::safe_zone_name(zone), "{zone:?}");
    }
}

#[test]
fn only_429_503_and_504_are_busy() {
    for code in [429, 503, 504] {
        assert_eq!(graph::failure(Cause::Http(code)), Failure::Busy, "{code}");
    }
    for code in [
        100, 201, 204, 301, 302, 304, 307, 308, 400, 404, 405, 409, 410, 412, 500, 501, 502, 505,
        509, 599, 999,
    ] {
        assert_eq!(graph::failure(Cause::Http(code)), Failure::Failed, "{code}");
    }
}

#[test]
fn http_401_is_signed_out_and_403_is_no_access() {
    assert_eq!(graph::failure(Cause::Http(401)), Failure::SignedOut);
    assert_eq!(graph::failure(Cause::Token), Failure::SignedOut);
    assert_eq!(graph::failure(Cause::Http(403)), Failure::NoAccess);
}

#[test]
fn unreachable_graph_is_offline_at_any_stage() {
    // Name not resolved, cannot connect, connection error, timeout.
    for code in [12007, 12029, 12030, 12002] {
        for stage in [
            Stage::Open,
            Stage::Connect,
            Stage::Send,
            Stage::Receive,
            Stage::Read,
        ] {
            assert_eq!(
                graph::failure(Cause::Transport(stage, code)),
                Failure::Offline,
                "{code} at {stage:?}"
            );
        }
    }
}

#[test]
fn every_other_transport_error_is_a_general_failure() {
    // Includes TLS failure (12175), invalid response (12152), redirect
    // failure (12156), cancelled (12017), invalid parameter (87), and 0.
    for code in [0, 5, 87, 12001, 12004, 12017, 12152, 12156, 12175, 12185] {
        assert_eq!(
            graph::failure(Cause::Transport(Stage::Send, code)),
            Failure::Failed,
            "{code}"
        );
    }
    for cause in [Cause::TooLarge, Cause::Malformed, Cause::Local] {
        assert_eq!(graph::failure(cause), Failure::Failed, "{cause:?}");
    }
}

#[test]
fn causes_are_described_for_diagnostics() {
    assert_eq!(graph::describe(Cause::Http(503)), "HTTP 503");
    assert_eq!(
        graph::describe(Cause::Transport(Stage::Connect, 12029)),
        "WinHTTP 12029 at connect"
    );
    assert_eq!(graph::describe(Cause::Token), "no usable token");
}

#[test]
fn graph_error_objects_are_read_and_anything_else_ignored() {
    let error = graph::parse_error(
        br#"{"error":{"code":"ErrorItemNotFound","message":"Not found.","innerError":{"request-id":"r","date":"d"}}}"#,
    )
    .unwrap();
    assert_eq!(error.code, "ErrorItemNotFound");
    assert_eq!(error.message, "Not found.");
    for body in [
        &b""[..],
        b"<html>busy</html>",
        br#"{"value":[]}"#,
        br#"{"error":"x"}"#,
    ] {
        assert_eq!(graph::parse_error(body), None);
    }
}

#[test]
fn client_request_ids_are_version_4_guids() {
    let id = graph::request_id([0xff; 16]);
    assert_eq!(id, "ffffffff-ffff-4fff-bfff-ffffffffffff");
    assert_eq!(
        graph::request_id([0; 16]),
        "00000000-0000-4000-8000-000000000000"
    );
}

#[test]
fn log_lines_hold_diagnostics_only() {
    let error = graph::GraphError {
        code: "TooManyRequests".into(),
        message: "Slow\r\ndown".into(),
    };
    let line = graph::log_line(
        "GET",
        "/v1.0/me?$select=id",
        Ok(429),
        &graph::Trace {
            request_id: Some("r-1"),
            client_request_id: Some("c-1"),
            retry_after: Some("2"),
            error: Some(&error),
        },
    );
    assert_eq!(
        line,
        "OpenCompanion graph: GET /v1.0/me?$select=id -> HTTP 429; error=TooManyRequests; \
         message=Slow??down; request-id=r-1; client-request-id=c-1; retry-after=2\n"
    );
    let line = graph::log_line(
        "GET",
        "/v1.0/me?$select=id",
        Err(Cause::Transport(Stage::Send, 12175)),
        &graph::Trace::default(),
    );
    assert_eq!(
        line,
        "OpenCompanion graph: GET /v1.0/me?$select=id -> WinHTTP 12175 at send\n"
    );
}

#[test]
fn only_429_and_503_retry_once_within_five_seconds() {
    assert_eq!(graph::retry_delay(429, Some("2")), Some(2_000));
    assert_eq!(graph::retry_delay(503, Some(" 0 ")), Some(0));
    assert_eq!(graph::retry_delay(429, Some("5")), Some(5_000));
    // Graph asked for longer than the cap: no early retry, show busy now.
    assert_eq!(graph::retry_delay(429, Some("6")), None);
    assert_eq!(graph::retry_delay(429, Some("21")), None);
    assert_eq!(graph::retry_delay(429, Some("120")), None);
    assert_eq!(
        graph::retry_delay(504, Some("1")),
        None,
        "504 is busy, not retried"
    );
    // A huge wait is honoured in full: no early retry.
    assert_eq!(graph::retry_delay(503, Some("4294967295")), None);
    for header in [
        None,
        Some(""),
        Some("-1"),
        Some("Wed, 21 Oct 2030 07:28:00 GMT"),
    ] {
        assert_eq!(graph::retry_delay(429, header), Some(1_000), "{header:?}");
    }
    for code in [200, 401, 403, 500, 502] {
        assert_eq!(graph::retry_delay(code, Some("1")), None);
    }
}

#[test]
fn retry_after_is_read_in_full_for_the_shared_throttle() {
    assert_eq!(graph::retry_after_seconds(Some("21")), 21);
    assert_eq!(graph::retry_after_seconds(Some(" 900 ")), 900);
    assert_eq!(
        graph::retry_after_seconds(Some("4294967296")),
        4_294_967_296
    );
    assert_eq!(
        graph::retry_after_seconds(Some("9999999999999999999")),
        9_999_999_999_999_999_999
    );
    assert_eq!(
        graph::retry_after_seconds(Some("184467440737095516160000")),
        u64::MAX
    );
    assert_eq!(
        graph::retry_after_seconds(Some("000000000000000000000001")),
        1
    );
    assert_eq!(
        graph::retry_delay(429, Some("184467440737095516160000")),
        None
    );
    for header in [
        None,
        Some(""),
        Some("-1"),
        Some("1.5"),
        Some("Wed, 21 Oct 2030 07:28:00 GMT"),
        Some("184467440737095516160000x"),
    ] {
        assert_eq!(graph::retry_after_seconds(header), 1, "{header:?}");
    }
}

#[test]
fn retry_after_http_dates_use_the_supplied_utc_time() {
    let now = companion::calendar::DateTime::parse("2028-02-28T10:00:00").unwrap();
    assert_eq!(
        graph::retry_after_seconds_at(now, Some("Mon, 28 Feb 2028 10:00:05 GMT")),
        5
    );
    assert_eq!(
        graph::retry_delay_at(now, 429, Some("Mon, 28 Feb 2028 10:00:05 GMT")),
        Some(5_000)
    );
    assert_eq!(
        graph::retry_delay_at(now, 503, Some("Mon, 28 Feb 2028 10:00:06 GMT")),
        None,
        "a future date beyond the retry cap must not be retried early"
    );
    assert_eq!(
        graph::retry_after_seconds_at(now, Some("Monday, 28-Feb-28 10:00:04 GMT")),
        4,
        "RFC 850 HTTP-date"
    );
    let century_end = companion::calendar::DateTime::parse("1999-12-31T23:59:58").unwrap();
    assert_eq!(
        graph::retry_after_seconds_at(century_end, Some("Saturday, 01-Jan-00 00:00:02 GMT")),
        4,
        "RFC 850 two-digit years can cross a century"
    );
    assert_eq!(
        graph::retry_after_seconds_at(now, Some("Mon Feb 28 10:00:03 2028")),
        3,
        "asctime HTTP-date"
    );
    assert_eq!(
        graph::retry_after_seconds_at(now, Some("Mon, 28 Feb 2028 09:59:59 GMT")),
        0,
        "an elapsed HTTP-date does not add another default second"
    );
    assert_eq!(
        graph::retry_after_seconds_at(now, Some("Tue, 28 Feb 2028 10:00:05 GMT")),
        1,
        "invalid date fields retain the default"
    );
    assert_eq!(
        graph::retry_delay_at(now, 429, Some("Mon, 21 Oct 2030 07:28:00 GMT")),
        None,
        "the valid future example is not retried before its date"
    );
}

#[test]
fn retry_after_http_dates_can_use_the_server_clock() {
    let local_now = companion::calendar::DateTime::parse("2028-02-28T11:00:00").unwrap();
    let server = Some("Mon, 28 Feb 2028 10:00:00 GMT");
    let target = Some("Mon, 28 Feb 2028 10:00:06 GMT");
    assert_eq!(
        graph::retry_after_seconds_with_server_date(local_now, target, server),
        6
    );
    assert_eq!(
        graph::retry_delay_with_server_date(local_now, 429, target, server),
        None
    );
    assert_eq!(
        graph::retry_after_seconds_with_server_date(local_now, Some("7"), server),
        7
    );
    assert_eq!(
        graph::retry_after_seconds_with_server_date(local_now, target, Some("invalid")),
        0,
        "invalid server dates fall back to the local clock"
    );
    let slow_clock = companion::calendar::DateTime::parse("2028-02-28T09:00:00").unwrap();
    assert_eq!(
        graph::retry_after_seconds_with_server_date(slow_clock, target, server),
        6
    );
}

#[test]
fn deferred_requests_are_busy_and_say_until_when() {
    let until = companion::calendar::DateTime::parse("2030-05-14T10:15:00").unwrap();
    assert_eq!(graph::failure(Cause::Deferred(until)), graph::Failure::Busy);
    assert_eq!(
        graph::describe(Cause::Deferred(until)),
        "waiting until 2030-05-14T10:15:00Z"
    );
}

#[test]
fn delta_requests_use_the_window_local_times_and_text_bodies() {
    let start = companion::calendar::DateTime::parse("2030-05-12T22:00:00").unwrap();
    let end = companion::calendar::DateTime::parse("2030-06-02T22:00:00").unwrap();
    let path = graph::calendar_delta_path(start, end);
    assert_eq!(
        path,
        "/v1.0/me/calendarView/delta?startDateTime=2030-05-12T22:00:00Z\
         &endDateTime=2030-06-02T22:00:00Z"
    );
    assert!(graph::is_delta_path(&path));
    // Times stay in UTC: no time-zone preference is sent.
    assert_eq!(
        graph::prefer_delta(graph::DELTA_PAGE_SIZE),
        r#"odata.maxpagesize=250, outlook.body-content-type="text""#
    );
    assert_eq!(
        graph::prefer_delta(10),
        r#"odata.maxpagesize=10, outlook.body-content-type="text""#
    );
}

#[test]
fn delta_links_stay_on_graph_and_on_the_delta_endpoint() {
    let good = "https://graph.microsoft.com/v1.0/me/calendarView/delta?$skiptoken=abc-_.~%2B";
    assert_eq!(
        graph::delta_path(good).unwrap(),
        "/v1.0/me/calendarView/delta?$skiptoken=abc-_.~%2B"
    );
    assert_eq!(
        graph::delta_path("HTTPS://GRAPH.MICROSOFT.COM/v1.0/me/calendarview/delta?$deltatoken=x")
            .unwrap(),
        "/v1.0/me/calendarview/delta?$deltatoken=x"
    );
    let long = format!(
        "https://graph.microsoft.com/v1.0/me/calendarView/delta?$skiptoken={}",
        "a".repeat(graph::MAX_LINK_BYTES)
    );
    for hostile in [
        "http://graph.microsoft.com/v1.0/me/calendarView/delta?$skiptoken=a",
        "https://graph.microsoft.com@evil.example/v1.0/me/calendarView/delta?a",
        "https://graph.microsoft.com.evil.example/v1.0/me/calendarView/delta?a",
        "https://graph.microsoft.com:444/v1.0/me/calendarView/delta?a",
        "https://evil.example/v1.0/me/calendarView/delta?a",
        "https://graph.microsoft.com/v1.0/me/messages/delta?a",
        "https://graph.microsoft.com/beta/me/calendarView/delta?a",
        "https://graph.microsoft.com/v1.0/me/calendarView/delta",
        "https://graph.microsoft.com/v1.0/me/calendarView/delta?",
        "https://graph.microsoft.com/v1.0/me/calendarView/delta?a b",
        "https://graph.microsoft.com/v1.0/me/calendarView/delta?a\r\nX-Evil: 1",
        "https://graph.microsoft.com/v1.0/me/calendarView/delta?a#fragment",
        "https://graph.microsoft.com/v1.0/me/calendarView/delta?a\"b",
        "https://graph.microsoft.com/v1.0/me/calendarView/delta?\u{e9}",
        "/v1.0/me/calendarView/delta?a",
        "",
        &long,
    ] {
        assert!(graph::delta_path(hostile).is_none(), "{hostile}");
    }
}

#[test]
fn calendar_view_links_stay_on_the_view_endpoint() {
    let good = "https://graph.microsoft.com/v1.0/me/calendarView?$skiptoken=abc%2B";
    assert_eq!(
        graph::calendar_view_link(good).as_deref(),
        Some("/v1.0/me/calendarView?$skiptoken=abc%2B")
    );
    for unsafe_link in [
        "http://graph.microsoft.com/v1.0/me/calendarView?$skiptoken=a",
        "https://graph.microsoft.com@evil.example/v1.0/me/calendarView?a",
        "https://graph.microsoft.com.evil.example/v1.0/me/calendarView?a",
        "https://graph.microsoft.com/v1.0/me/calendarView/delta?a",
        "https://graph.microsoft.com/v1.0/me/calendarView?",
        "https://graph.microsoft.com/v1.0/me/calendarView?a\r\nX-Evil: 1",
        "https://graph.microsoft.com/v1.0/me/calendarView?a#fragment",
    ] {
        assert!(graph::calendar_view_link(unsafe_link).is_none());
    }
}

#[test]
fn rejected_delta_tokens_start_a_new_round() {
    let error = |code: &str| graph::GraphError {
        code: code.to_string(),
        message: String::new(),
    };
    assert!(graph::delta_rejected(410, None));
    assert!(graph::delta_rejected(
        400,
        Some(&error("syncStateNotFound"))
    ));
    assert!(graph::delta_rejected(400, Some(&error("resyncRequired"))));
    assert!(graph::delta_rejected(400, Some(&error("SyncStateInvalid"))));
    assert!(!graph::delta_rejected(400, Some(&error("BadRequest"))));
    assert!(!graph::delta_rejected(400, None));
    assert!(!graph::delta_rejected(
        404,
        Some(&error("syncStateNotFound"))
    ));
    assert!(!graph::delta_rejected(429, None));
}

const BATCH_DELTA: &str = "/v1.0/me/calendarView/delta?startDateTime=2028-02-27T23:00:00Z&endDateTime=2028-03-19T23:00:00Z";
const BATCH_PREFER: &str = r#"outlook.timezone="Synthetic Time", odata.maxpagesize=10"#;

#[test]
fn a_batch_carries_the_account_check_and_the_first_delta_page() {
    let body = graph::batch_body(BATCH_DELTA, BATCH_PREFER).unwrap();
    assert_eq!(
        body,
        concat!(
            r#"{"requests":[{"id":"me","method":"GET","url":"/me?$select=id,mail,userPrincipalName,displayName"},"#,
            r#"{"id":"delta","method":"GET","url":"/me/calendarView/delta?startDateTime=2028-02-27T23:00:00Z&endDateTime=2028-03-19T23:00:00Z","#,
            r#""headers":{"Prefer":"outlook.timezone=\"Synthetic Time\", odata.maxpagesize=10"}}]}"#
        )
    );
    assert_eq!(graph::BATCH_PATH, "/v1.0/$batch");
    for unsafe_path in [
        "/v1.0/me/messages?x=1",
        "/v1.0/me/calendarView/delta?a=\"b",
        "https://evil.example/v1.0/me/calendarView/delta?a=1",
        "/v1.0/me/calendarView/delta?",
    ] {
        assert_eq!(
            graph::batch_body(unsafe_path, BATCH_PREFER),
            None,
            "{unsafe_path}"
        );
    }
}

fn part(id: &str, status: &str, headers: &str, body: &str) -> String {
    format!(r#"{{"id":"{id}","status":{status},"headers":{{{headers}}}{body}}}"#)
}

#[test]
fn batch_replies_are_matched_by_id_in_any_order() {
    let me = part(
        "me",
        "200",
        r#""Content-Type":"application/json""#,
        r#","body":{"@odata.context":"x","id":"00000000-0000-4000-8000-00000000000a"}"#,
    );
    let delta = part(
        "delta",
        "429",
        r#""retry-after":"21","x":1"#,
        r#","body":{"error":{"code":"TooManyRequests","message":"Synthetic"}}"#,
    );
    for order in [[&me, &delta], [&delta, &me]] {
        let input = format!(
            r#"{{"@odata.context":"x","responses":[{},{}]}}"#,
            order[0], order[1]
        );
        let reply = graph::parse_batch(input.as_bytes()).unwrap();
        assert_eq!(reply.me.status, 200);
        assert_eq!(reply.me.retry_after, None);
        assert_eq!(
            calendar::parse_object_id(&reply.me.body).unwrap(),
            "00000000-0000-4000-8000-00000000000a"
        );
        assert_eq!(reply.delta.status, 429);
        assert_eq!(reply.delta.retry_after.as_deref(), Some("21"));
        assert_eq!(
            graph::parse_error(&reply.delta.body).unwrap().code,
            "TooManyRequests"
        );
        // 21 s is longer than the in-process cap: no retry, the status decides.
        assert_eq!(reply.retry_delay(), None);
    }
    let short = format!(
        r#"{{"responses":[{},{}]}}"#,
        part("me", "503", r#""Retry-After":"2""#, ""),
        part("delta", "200", "", r#","body":{"value":[]}"#)
    );
    let reply = graph::parse_batch(short.as_bytes()).unwrap();
    assert!(reply.me.body.is_empty());
    assert_eq!(reply.retry_delay(), Some(2_000));

    let dated = format!(
        r#"{{"responses":[{},{}]}}"#,
        part(
            "me",
            "503",
            r#""Retry-After":"Mon, 28 Feb 2028 10:00:04 GMT""#,
            ""
        ),
        part("delta", "200", "", r#","body":{"value":[]}"#)
    );
    let reply = graph::parse_batch(dated.as_bytes()).unwrap();
    let now = calendar::DateTime::parse("2028-02-28T10:00:00").unwrap();
    assert_eq!(reply.retry_delay_at(now), Some(4_000));
    assert_eq!(
        reply.retry_delay_at(calendar::DateTime::parse("2028-02-28T10:00:01").unwrap()),
        Some(3_000)
    );
    let mixed = format!(
        r#"{{"responses":[{},{}]}}"#,
        part("me", "429", r#""Retry-After":"2""#, ""),
        part(
            "delta",
            "503",
            r#""Retry-After":"Mon, 28 Feb 2028 10:00:06 GMT""#,
            ""
        )
    );
    let reply = graph::parse_batch(mixed.as_bytes()).unwrap();
    assert_eq!(
        reply.retry_delay_at(now),
        None,
        "one long part must not be retried early because another part is short"
    );
}

#[test]
fn batch_dates_prefer_each_part_then_outer_then_local_clock() {
    let response = format!(
        r#"{{"responses":[{},{}]}}"#,
        part(
            "me",
            "429",
            r#""Retry-After":"Mon, 28 Feb 2028 10:00:02 GMT","dAtE":"Mon, 28 Feb 2028 09:59:58 GMT""#,
            ""
        ),
        part(
            "delta",
            "503",
            r#""Retry-After":"Mon, 28 Feb 2028 10:00:04 GMT","DATE":"Mon, 28 Feb 2028 09:59:59 GMT""#,
            ""
        )
    );
    let reply = graph::parse_batch(response.as_bytes()).unwrap();
    let now = calendar::DateTime::parse("2028-02-28T11:00:00").unwrap();
    let outer = Some("Mon, 28 Feb 2028 10:00:00 GMT");
    assert_eq!(
        reply.me.server_date.as_deref(),
        Some("Mon, 28 Feb 2028 09:59:58 GMT")
    );
    assert_eq!(reply.retry_delay_with_server_date(now, outer), Some(5_000));
    assert_eq!(reply.retry_delay_at(now), Some(5_000));
    assert_eq!(
        reply.me.server_date_or(now, outer),
        reply.me.server_date.as_deref()
    );

    let response = format!(
        r#"{{"responses":[{},{}]}}"#,
        part("me", "200", r#""date":42"#, ""),
        part(
            "delta",
            "503",
            r#""Retry-After":"Mon, 28 Feb 2028 10:00:04 GMT","Date":"invalid""#,
            ""
        )
    );
    let reply = graph::parse_batch(response.as_bytes()).unwrap();
    assert_eq!(reply.me.server_date, None);
    assert_eq!(reply.delta.server_date.as_deref(), Some("invalid"));
    assert_eq!(reply.delta.server_date_or(now, outer), outer);
    assert_eq!(reply.retry_delay_with_server_date(now, outer), Some(4_000));
    assert_eq!(reply.retry_delay_at(now), Some(0));
}

#[test]
fn batch_retry_after_numbers_are_preserved_and_invalid_values_fail_closed() {
    let response = |header: &str| {
        format!(
            r#"{{"responses":[{},{}]}}"#,
            part("me", "429", header, ""),
            part("delta", "200", "", "")
        )
    };
    let now = calendar::DateTime::parse("2028-02-28T11:00:00").unwrap();
    for (number, expected, delay) in [
        ("0", "0", Some(0)),
        ("5", "5", Some(5_000)),
        ("6", "6", None),
        ("184467440737095516160000", "18446744073709551615", None),
    ] {
        let input = response(&format!(r#""Retry-After":{number}"#));
        let reply = graph::parse_batch(input.as_bytes()).unwrap();
        assert_eq!(reply.me.retry_after.as_deref(), Some(expected));
        assert_eq!(reply.retry_delay_at(now), delay);
    }
    for header in [
        r#""Retry-After":-1"#,
        r#""Retry-After":1.5"#,
        r#""Retry-After":1e4"#,
        r#""Retry-After":null"#,
        r#""Retry-After":true"#,
        r#""Retry-After":{}"#,
        r#""Retry-After":1,"retry-after":2"#,
    ] {
        assert!(
            graph::parse_batch(response(header).as_bytes()).is_err(),
            "{header}"
        );
    }
}

#[test]
fn hostile_batch_replies_fail_closed() {
    let me = part("me", "200", "", r#","body":{}"#);
    let delta = part("delta", "200", "", r#","body":{}"#);
    let wrap = |parts: &[&str]| format!(r#"{{"responses":[{}]}}"#, parts.join(","));
    for input in [
        wrap(&[&me]),
        wrap(&[&delta]),
        wrap(&[&me, &delta, &me]),
        wrap(&[&me, &delta, &part("other", "200", "", "")]),
        format!(r#"{{"responses":[{me},{delta}],"responses":[]}}"#),
        wrap(&[&me, &part("delta", "\"200\"", "", "")]),
        wrap(&[&me, &part("delta", "200.0", "", "")]),
        wrap(&[&me, &part("delta", "-200", "", "")]),
        wrap(&[&me, &part("delta", "99", "", "")]),
        wrap(&[&me, &part("delta", "600", "", "")]),
        wrap(&[me.as_str(), r#"{"id":"delta","headers":{}}"#]),
        wrap(&[me.as_str(), r#"{"status":200}"#]),
        wrap(&[me.as_str(), r#"{"id":"delta","id":"delta","status":200}"#]),
        wrap(&[&me, &part("delta", "200", "", r#","body":{"value":["#)]),
        wrap(&[&me, &delta]).replacen('}', "", 1),
        format!("{}trailing", wrap(&[&me, &delta])),
        wrap(&[&me, &delta]).replace("\"me\"", "\"m\\u0000e\""),
        "[]".to_string(),
        String::new(),
    ] {
        assert!(
            graph::parse_batch(input.as_bytes()).is_err(),
            "accepted {input}"
        );
    }
    let mut deep = String::from(r#"{"responses":[{"id":"me","status":200,"body":"#);
    deep.push_str(&"[".repeat(40));
    assert!(graph::parse_batch(deep.as_bytes()).is_err());
    assert!(graph::parse_batch(b"{\"responses\":[\xff]}").is_err());
}

#[test]
fn the_account_gives_the_id_and_a_plain_address_only() {
    use companion::graph::parse_account;
    let account = br#"{"@odata.context":"x","id":"00000000-0000-4000-8000-000000000001","mail":"me@contoso.example","userPrincipalName":"upn@contoso.example"}"#;
    assert_eq!(
        parse_account(account).unwrap(),
        (
            String::from("00000000-0000-4000-8000-000000000001"),
            Some(String::from("upn@contoso.example"))
        )
    );
    let principal = br#"{"id":"o-1","mail":null,"userPrincipalName":"upn@contoso.example"}"#;
    assert_eq!(
        parse_account(principal).unwrap().1.as_deref(),
        Some("upn@contoso.example")
    );
    let hostile = br#"{"id":"o-1","mail":"x\" OR *","userPrincipalName":"no address"}"#;
    assert_eq!(parse_account(hostile).unwrap().1, None);
    for malformed in [
        &br#"{"mail":"me@contoso.example"}"#[..],
        br#"{"id":""}"#,
        br#"{"id":"a","id":"b"}"#,
        br#"{"id":"o-1""#,
    ] {
        assert!(parse_account(malformed).is_err());
    }
}

/// Files' account check falls back to the `OneDrive` owner when `/me` is
/// throttled (decisions log 2026-11-10): the same ID and plain address.
#[test]
fn the_drive_owner_gives_the_id_and_a_plain_address_only() {
    use companion::graph::parse_owner;
    let owner = br#"{"@odata.context":"x","owner":{"user":{"email":"me@contoso.example","id":"o-1","displayName":"Avery Fernsby"}}}"#;
    assert_eq!(
        parse_owner(owner).unwrap(),
        (
            String::from("o-1"),
            Some(String::from("me@contoso.example"))
        )
    );
    let hostile = br#"{"owner":{"user":{"id":"o-1","email":"x\" OR *"}}}"#;
    assert_eq!(parse_owner(hostile).unwrap().1, None);
    for malformed in [
        &br#"{"owner":{"user":{"email":"me@contoso.example"}}}"#[..],
        br#"{"owner":{"user":{"id":""}}}"#,
        br#"{"owner":{"group":{"id":"g-1"}}}"#,
        br#"{"owner":null}"#,
        br#"{"owner":{"user":{"id":"a","id":"b"}}}"#,
        br#"{"owner":{"user":{"id":"a"},"user":{"id":"b"}}}"#,
        br#"{"owner":{},"owner":{"user":{"id":"a"}}}"#,
        br#"{"id":"o-1"}"#,
        br#"{"owner":{"user":{"id":"o-1"}}"#,
    ] {
        assert!(parse_owner(malformed).is_err(), "{malformed:?}");
    }
}

#[test]
fn search_bodies_carry_the_entity_size_and_escaped_query() {
    let drive = companion::graph::drive_search_body("say \"hi\"", 200);
    assert!(drive.starts_with("{\"requests\":[{\"entityTypes\":[\"driveItem\"],\"query\":{\"queryString\":\"say \\\"hi\\\"\"},\"from\":0,\"size\":200,\"fields\":["));
    assert!(drive.contains("\"webUrl\"") && drive.ends_with("]}]}"));
    assert!(drive.contains("\"parentReference\""));
    let person = companion::graph::person_search_body("an");
    assert_eq!(
        person,
        "{\"requests\":[{\"entityTypes\":[\"person\"],\"query\":{\"queryString\":\"an\"},\"from\":0,\"size\":25}]}"
    );
}

#[test]
fn files_search_bodies_distinguish_feed_sort_and_typed_relevance() {
    let feed = companion::graph::files_feed_body("AuthorOWSUSER:\"me@example.com\"");
    assert!(feed.contains("\"enableModification\":true"));
    assert!(feed.contains("\"name\":\"lastModifiedDateTime\",\"isDescending\":true"));
    assert!(feed.contains(
        "\"queryString\":\"FileType:doc* OR FileType:ppt* OR FileType:xls* OR FileType:pdf OR FileType:md OR FileType:html\""
    ));
    assert!(!feed.contains("XRANK"));
    assert!(feed.contains(
        "\"queryTemplate\":\"({searchTerms}) AND (AuthorOWSUSER:\\\"me@example.com\\\")"
    ));
    assert!(!feed.contains("filetype:"));
    let typed = companion::graph::files_search_body(
        "a",
        Some("({searchTerms}) OR ({searchTerms}*)"),
        25,
        false,
    );
    assert!(typed.contains("\"queryString\":\"a\""));
    assert!(typed.contains("\"queryTemplate\":\"({searchTerms}) OR ({searchTerms}*)\""));
    assert!(typed.contains("\"enableModification\":true"));
    assert!(typed.contains("\"parentReference\""));
    assert!(!typed.contains("sortProperties"));
    let second = companion::graph::files_search_page_body(
        "a",
        Some("({searchTerms}) OR ({searchTerms}*)"),
        25,
        25,
        false,
    );
    assert_eq!(second, typed.replace("\"from\":0", "\"from\":25"));
    let query = "(budget OR report) AND FileType:loop";
    let template = companion::files::search_template(query, None, None, "(Author:me)");
    let request = companion::graph::files_search_page_body(query, Some(&template), 25, 25, false);
    assert!(request.contains("\"queryString\":\"(budget OR report) AND FileType:loop\""));
    assert!(request.contains("Title:budget OR Filename:budget"));
    assert!(!request.contains("Title:FileType:"));
    assert!(!request.contains("Filename:FileType:"));
    assert!(!request.contains("{searchTerms}*"));
    let pdf = companion::files::search_template(
        "report",
        None,
        Some(companion::files::Chip::Pdf),
        "AuthorOWSUSER:\"me@example.com\"",
    );
    assert!(pdf.contains("filetype:pdf"));
}
