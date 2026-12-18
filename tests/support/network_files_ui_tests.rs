#[test]
fn calendar_rejects_an_account_that_disagrees_with_the_verified_broker() {
    assert!(live::matches_broker_for_test("ABC", Some("abc")));
    assert!(!live::matches_broker_for_test(
        "account-a",
        Some("account-b")
    ));
    assert!(live::matches_broker_for_test("graph-account", None));
}

#[test]
fn oversized_delta_pages_reduce_to_one_and_keep_the_successful_size() {
    let size = core::cell::Cell::new(companion::graph::DELTA_PAGE_SIZE);
    let mut sizes = Vec::new();
    assert_eq!(
        live::sized_for_test(&size, |page_size| {
            sizes.push(page_size);
            if page_size > 50 {
                Err(Cause::TooLarge)
            } else {
                Ok(())
            }
        }),
        Ok(())
    );
    assert_eq!(sizes, [250, 125, 62, 31]);
    assert_eq!(size.get(), 31);

    sizes.clear();
    assert_eq!(
        live::sized_for_test(&size, |page_size| {
            sizes.push(page_size);
            Ok(())
        }),
        Ok(())
    );
    assert_eq!(sizes, [31]);

    size.set(250);
    sizes.clear();
    assert_eq!(
        live::sized_for_test(&size, |page_size| {
            sizes.push(page_size);
            Err::<(), _>(Cause::TooLarge)
        }),
        Err(Cause::TooLarge)
    );
    assert_eq!(sizes, [250, 125, 62, 31, 15, 7, 3, 1]);

    for cause in [Cause::Http(429), Cause::Http(503), Cause::Malformed] {
        size.set(250);
        sizes.clear();
        assert_eq!(
            live::sized_for_test(&size, |page_size| {
                sizes.push(page_size);
                Err::<(), _>(cause)
            }),
            Err(cause)
        );
        assert_eq!(sizes, [250]);
        assert_eq!(size.get(), 250);
    }
}

#[test]
fn an_oversized_batch_checks_the_account_before_retrying_delta() {
    let size = core::cell::Cell::new(companion::graph::DELTA_PAGE_SIZE);
    let mut batches = 0;
    let mut accounts = 0;
    let (body, delta) = live::initial_for_test(
        &size,
        |page_size| {
            batches += 1;
            assert_eq!(page_size, 250);
            Err(Cause::TooLarge)
        },
        || {
            accounts += 1;
            Ok(b"account".to_vec())
        },
    )
    .unwrap();
    assert_eq!(body, b"account");
    assert!(delta.is_none());
    assert_eq!((batches, accounts, size.get()), (1, 1, 125));

    size.set(250);
    for cause in [Cause::Http(429), Cause::Http(503)] {
        assert_eq!(
            live::initial_for_test(&size, |_| Err(Cause::TooLarge), || Err(cause)),
            Err(cause)
        );
        size.set(250);
    }
}

fn range_event(subject: &str, hour: u8) -> String {
    format!(
        r#"{{"id":"synthetic-{hour}","subject":"{subject}","start":{{"dateTime":"2028-02-28T{hour:02}:00:00","timeZone":"UTC"}},"end":{{"dateTime":"2028-02-28T{hour:02}:30:00","timeZone":"UTC"}},"isAllDay":false,"isCancelled":false,"showAs":"busy"}}"#
    )
}

#[test]
fn calendar_range_follows_short_and_empty_pages_and_validates_links() {
    use companion::calendar::{DateTime, from_utc};
    let start = DateTime::parse("2028-02-28T00:00:00").unwrap();
    let end = DateTime::parse("2028-03-01T00:00:00").unwrap();
    let times = from_utc(Some);
    let mut paths = Vec::new();
    let calendar = live::range_for_test(start, end, 250, &times, |path| {
        paths.push(path.to_string());
        let body = match paths.len() {
            1 => format!(
                r#"{{"value":[{}],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/calendarView?$skiptoken=second"}}"#,
                range_event("later", 11)
            ),
            2 => r#"{"value":[],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/calendarView?$skiptoken=third"}"#.to_string(),
            3 => format!(r#"{{"value":[{}]}}"#, range_event("earlier", 9)),
            _ => panic!("unexpected range page"),
        };
        Ok(body.into_bytes())
    })
    .unwrap();
    assert!(paths[0].contains("&$top=250&"));
    assert_eq!(paths[1], "/v1.0/me/calendarView?$skiptoken=second");
    assert_eq!(paths[2], "/v1.0/me/calendarView?$skiptoken=third");
    assert_eq!(
        calendar
            .events
            .iter()
            .map(|event| event.subject.as_str())
            .collect::<Vec<_>>(),
        ["earlier", "later"]
    );
    assert!(!calendar.first_page_only);

    let mut calls = 0;
    let error = live::range_for_test(start, end, 250, &times, |_| {
        calls += 1;
        Ok(br#"{"value":[],"@odata.nextLink":"https://evil.example/v1.0/me/calendarView?$skiptoken=x"}"#.to_vec())
    });
    assert_eq!(error, Err(Cause::Malformed));
    assert_eq!(calls, 1);
}

#[test]
fn oversized_range_continuation_restarts_with_smaller_top() {
    use companion::calendar::{DateTime, from_utc};
    let start = DateTime::parse("2028-02-28T00:00:00").unwrap();
    let end = DateTime::parse("2028-03-01T00:00:00").unwrap();
    let times = from_utc(Some);
    let mut paths = Vec::new();
    let result = live::range_for_test(start, end, 250, &times, |path| {
        paths.push(path.to_string());
        match paths.len() {
            1 | 3 => Ok(format!(
                r#"{{"value":[{}],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/calendarView?$skiptoken={}"}}"#,
                range_event("first", 9),
                if paths.len() == 1 { "large" } else { "small" }
            )
            .into_bytes()),
            2 => Err(Cause::TooLarge),
            4 => Ok(format!(r#"{{"value":[{}]}}"#, range_event("second", 11)).into_bytes()),
            _ => panic!("unexpected range page"),
        }
    })
    .unwrap();
    assert!(paths[0].contains("&$top=250&"));
    assert_eq!(paths[1], "/v1.0/me/calendarView?$skiptoken=large");
    assert!(paths[2].contains("&$top=125&"));
    assert_eq!(paths[3], "/v1.0/me/calendarView?$skiptoken=small");
    assert_eq!(result.events.len(), 2);
    assert!(!result.first_page_only);

    let mut sizes = Vec::new();
    assert_eq!(
        live::range_for_test(start, end, 250, &times, |path| {
            let size = path
                .split("&$top=")
                .nth(1)
                .unwrap()
                .split('&')
                .next()
                .unwrap()
                .parse::<usize>()
                .unwrap();
            sizes.push(size);
            Err(Cause::TooLarge)
        }),
        Err(Cause::TooLarge)
    );
    assert_eq!(sizes, [250, 125, 62, 31, 15, 7, 3, 1]);
}

#[test]
fn calendar_range_propagates_throttling_and_bounds_pages_and_events() {
    use companion::calendar::{DateTime, MAX_PAGE_ITEMS, from_utc};
    use companion::sync::MAX_PAGES;
    let start = DateTime::parse("2028-02-28T00:00:00").unwrap();
    let end = DateTime::parse("2028-03-01T00:00:00").unwrap();
    let times = from_utc(Some);
    for cause in [Cause::Http(429), Cause::Http(503)] {
        let mut calls = 0;
        let result = live::range_for_test(start, end, 250, &times, |_| {
            calls += 1;
            if calls == 1 {
                Ok(br#"{"value":[],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/calendarView?$skiptoken=next"}"#.to_vec())
            } else {
                Err(cause)
            }
        });
        assert_eq!(result, Err(cause));
        assert_eq!(calls, 2);
    }

    let mut calls = 0;
    let looped = live::range_for_test(start, end, 250, &times, |_| {
        calls += 1;
        Ok(br#"{"value":[],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/calendarView?$skiptoken=loop"}"#.to_vec())
    });
    assert_eq!(looped, Err(Cause::Malformed));
    assert_eq!(calls, MAX_PAGES);

    let items = vec![range_event("repeated", 9); MAX_PAGE_ITEMS].join(",");
    let response = format!(
        r#"{{"value":[{items}],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/calendarView?$skiptoken=next"}}"#
    );
    calls = 0;
    let too_many = live::range_for_test(start, end, 250, &times, |_| {
        calls += 1;
        Ok(response.as_bytes().to_vec())
    });
    assert_eq!(too_many, Err(Cause::TooLarge));
    assert_eq!(calls, 5);
}

mod calendar_page_measurement {
    use super::{Cause, calendar_data, live};
    use companion::calendar::{self, Calendar, DateTime, DeltaPage, PageLink};
    use companion::graph::{BatchReply, Part};
    use companion::{json, sync};
    use std::cell::{Cell, RefCell};

    const EVENTS: usize = 250;
    const START: &str = "/v1.0/me/calendarView/delta?startDateTime=2028-02-27T23:00:00Z";
    const BATCH_PREFIX: &str = r#"{"responses":[{"id":"me","status":200,"body":{"id":"synthetic"}},{"id":"delta","status":200,"body":"#;
    const BATCH_SUFFIX: &str = "}]}";

    #[derive(Debug, Default)]
    struct Metrics {
        requests: usize,
        oversized: usize,
        peak_generated: usize,
        peak_accepted: usize,
    }

    impl Metrics {
        fn response(&mut self, length: usize) -> Result<(), Cause> {
            self.requests += 1;
            self.peak_generated = self.peak_generated.max(length);
            if length > json::MAX_RESPONSE_BYTES {
                self.oversized += 1;
                return Err(Cause::TooLarge);
            }
            self.peak_accepted = self.peak_accepted.max(length);
            Ok(())
        }
    }

    struct DeltaGraph {
        metrics: Metrics,
        html: bool,
        busy: bool,
    }

    impl DeltaGraph {
        fn page(&mut self, path: &str, size: usize, batch: bool) -> Result<Vec<u8>, Cause> {
            let first = path
                .split("$skiptoken=")
                .nth(1)
                .map_or(0, |offset| offset.parse::<usize>().unwrap());
            let last = (first + size).min(EVENTS);
            let events = (first..last)
                .map(|index| calendar_data::delta_event(index, self.html, self.busy))
                .collect::<Vec<_>>()
                .join(",");
            let (field, link) = if last < EVENTS {
                (
                    "@odata.nextLink",
                    format!(
                        "https://graph.microsoft.com/v1.0/me/calendarView/delta?$skiptoken={last}"
                    ),
                )
            } else {
                (
                    "@odata.deltaLink",
                    "https://graph.microsoft.com/v1.0/me/calendarView/delta?$deltatoken=done"
                        .to_string(),
                )
            };
            let body = format!(r#"{{"value":[{events}],"{field}":"{link}"}}"#);
            let length = body.len()
                + if batch {
                    BATCH_PREFIX.len() + BATCH_SUFFIX.len()
                } else {
                    0
                };
            self.metrics.response(length)?;
            Ok(body.into_bytes())
        }
    }

    struct DeltaRound<'a> {
        graph: &'a RefCell<DeltaGraph>,
        size: &'a Cell<usize>,
        first: Option<Vec<u8>>,
        saved: usize,
        promoted: usize,
    }

    impl sync::Round for DeltaRound<'_> {
        type Error = Cause;

        fn complete(&mut self, _: &mut Calendar) -> Result<(), Cause> {
            Ok(())
        }

        fn fetch(&mut self, path: &str) -> Result<DeltaPage, Cause> {
            let parse = |body: &[u8]| {
                calendar::parse_delta(body, &calendar::from_utc(Some)).map_err(|_| Cause::Malformed)
            };
            if let Some(body) = self.first.take() {
                return parse(&body);
            }
            live::sized_for_test(self.size, |size| {
                let body = self.graph.borrow_mut().page(path, size, false)?;
                parse(&body)
            })
        }

        fn save(&mut self, _: &Calendar) -> Result<(), Cause> {
            self.saved += 1;
            Ok(())
        }

        fn promote(&mut self, _: &PageLink) -> Result<(), Cause> {
            self.promoted += 1;
            Ok(())
        }
    }

    fn delta(size: usize, html: bool, busy: bool) -> (Metrics, usize) {
        let graph = RefCell::new(DeltaGraph {
            metrics: Metrics::default(),
            html,
            busy,
        });
        let size = Cell::new(size);
        let (_, first) = live::initial_for_test(
            &size,
            |page_size| {
                let body = graph.borrow_mut().page(START, page_size, true)?;
                Ok(BatchReply {
                    me: Part {
                        status: 200,
                        body: br#"{"id":"synthetic"}"#.to_vec(),
                        ..Part::default()
                    },
                    delta: Part {
                        status: 200,
                        body,
                        ..Part::default()
                    },
                })
            },
            || {
                let body = br#"{"id":"synthetic"}"#.to_vec();
                graph.borrow_mut().metrics.response(body.len())?;
                Ok(body)
            },
        )
        .unwrap();
        let mut round = DeltaRound {
            graph: &graph,
            size: &size,
            first: first.map(|part| part.body),
            saved: 0,
            promoted: 0,
        };
        let mut dataset = Calendar {
            events: Vec::new(),
            first_page_only: false,
            response_schema: true,
            cached_at: None,
            categories_complete: true,
        };
        sync::run(&mut round, &mut dataset, START.to_string()).unwrap();
        assert_eq!(dataset.events.len(), EVENTS);
        assert_eq!(round.saved, round.promoted);
        drop(round);
        (graph.into_inner().metrics, size.get())
    }

    #[test]
    fn busy_delta_at_50_completes_within_the_limit() {
        let (metrics, size) = delta(50, false, true);
        println!("delta 50, large text bodies: {metrics:?}, final size {size}");
        assert_eq!(metrics.requests, 5);
        assert_eq!(metrics.oversized, 0);
        assert!(metrics.peak_accepted <= json::MAX_RESPONSE_BYTES);
    }

    #[test]
    fn busy_delta_at_250_retries_within_the_limit() {
        let (metrics, size) = delta(250, false, true);
        println!("delta 250, large text bodies: {metrics:?}, final size {size}");
        assert_eq!(metrics.requests, 4);
        assert_eq!(metrics.oversized, 1);
        assert!(metrics.peak_generated > json::MAX_RESPONSE_BYTES);
        assert!(metrics.peak_accepted <= json::MAX_RESPONSE_BYTES);
        assert_eq!(size, 125);
    }

    #[test]
    fn delta_250_handles_smaller_bodies_and_ignored_text_preference() {
        let (small, small_size) = delta(250, false, false);
        let (html_before, _) = delta(50, true, true);
        let (html_after, html_size) = delta(250, true, true);
        println!("delta 250, smaller text bodies: {small:?}, final size {small_size}");
        println!("delta 50, large HTML bodies: {html_before:?}");
        println!("delta 250, large HTML bodies: {html_after:?}, final size {html_size}");
        assert_eq!(small.requests, 1);
        assert_eq!(small.oversized, 0);
        assert_eq!(html_before.requests, 5);
        assert_eq!(html_after.requests, 8);
        assert_eq!(html_after.oversized, 2);
        assert_eq!(html_size, 62);
        assert!(html_after.peak_accepted <= json::MAX_RESPONSE_BYTES);
    }

    struct ViewGraph {
        metrics: Metrics,
        attendees: usize,
    }

    impl ViewGraph {
        fn page(&mut self, path: &str) -> Result<Vec<u8>, Cause> {
            let (first, size) = if let Some(token) = path.split("$skiptoken=").nth(1) {
                let (first, size) = token.split_once('-').unwrap();
                (
                    first.parse::<usize>().unwrap(),
                    size.parse::<usize>().unwrap(),
                )
            } else {
                let size = path
                    .split("&$top=")
                    .nth(1)
                    .unwrap()
                    .split('&')
                    .next()
                    .unwrap()
                    .parse::<usize>()
                    .unwrap();
                (0, size)
            };
            let last = (first + size).min(EVENTS);
            let events = (first..last)
                .map(|index| calendar_data::selected_event(index, self.attendees))
                .collect::<Vec<_>>()
                .join(",");
            let next = if last < EVENTS {
                format!(
                    r#","@odata.nextLink":"https://graph.microsoft.com/v1.0/me/calendarView?$skiptoken={last}-{size}""#
                )
            } else {
                String::new()
            };
            let body = format!(r#"{{"value":[{events}]{next}}}"#);
            self.metrics.response(body.len())?;
            Ok(body.into_bytes())
        }
    }

    fn view(size: usize, attendees: usize) -> Metrics {
        let start = DateTime::parse("2028-02-27T23:00:00").unwrap();
        let end = DateTime::parse("2028-03-19T23:00:00").unwrap();
        let mut graph = ViewGraph {
            metrics: Metrics::default(),
            attendees,
        };
        let calendar = live::range_for_test(start, end, size, &calendar::from_utc(Some), |path| {
            graph.page(path)
        })
        .unwrap();
        assert_eq!(calendar.events.len(), EVENTS);
        assert!(!calendar.first_page_only);
        graph.metrics
    }

    #[test]
    fn selected_view_at_25_retrieves_every_page() {
        let metrics = view(25, 20);
        println!("selected view 25, 20 attendees: {metrics:?}");
        assert_eq!(metrics.requests, 10);
        assert_eq!(metrics.oversized, 0);
    }

    #[test]
    fn selected_view_at_250_retrieves_every_page() {
        let metrics = view(250, 20);
        println!("selected view 250, 20 attendees: {metrics:?}");
        assert_eq!(metrics.requests, 1);
        assert_eq!(metrics.oversized, 0);
        assert!(metrics.peak_accepted <= json::MAX_RESPONSE_BYTES);
    }

    #[test]
    fn selected_view_restarts_when_a_page_is_too_large() {
        let metrics = view(250, 50);
        println!("selected view 250, 50 attendees: {metrics:?}");
        assert!(metrics.oversized > 0);
        assert!(metrics.peak_generated > json::MAX_RESPONSE_BYTES);
        assert!(metrics.peak_accepted <= json::MAX_RESPONSE_BYTES);
    }
}

#[test]
fn profile_presence_expires_without_fetching_the_people_list() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    let id = "0a1b2c3d-0000-4000-8000-00000000000a";
    ui.set_profile_for_test(id);
    let answer = |ui: &mut people_app::PeopleUi| {
        let found = vec![(String::from(id), companion::presence::Presence::Available)];
        let profile = Some(String::from(id));
        ui.receive_for_test(
            ui.account_tag(),
            people_net::Outcome::Presence { found, profile, requested: vec![id.into()] },
        );
    };
    for data_fresh in [true, false] {
        answer(&mut ui);
        assert!(ui.has_presence_for_test(id));
        ui.receive_for_test(
            ui.account_tag(),
            people_net::Outcome::Enrichment {
                photos: Vec::new(),
                profile: Some(String::from(id)),
                refresh_data: true,
                data_fresh,
            },
        );
        assert_eq!(ui.has_presence_for_test(id), data_fresh);
        ui.expire_presence_for_test();
        assert!(!ui.has_presence_for_test(id));
    }
}

#[test]
fn reopening_after_presence_expires_requests_it_again() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.mark_fresh_for_test();
    let id = "0a1b2c3d-0000-4000-8000-00000000000a";
    ui.contact_enrichment_for_test(id, "person@example.invalid");
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-1"), false))),
    );
    ui.intercept_enrichments_for_test();
    let found = vec![(String::from(id), companion::presence::Presence::Busy)];
    let profile = None;
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Presence { found, profile, requested: vec![id.into()] },
    );
    ui.reopen_for_test();
    assert_eq!(ui.enrichments_for_test(), 0, "the list is still fresh");
    ui.expire_presence_for_test();
    ui.reopen_for_test();
    assert_eq!(ui.enrichments_for_test(), 1);
    // An optional presence miss expires like an answer.
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Enrichment {
            photos: Vec::new(),
            profile: None,
            refresh_data: false,
            data_fresh: true,
        },
    );
    assert!(ui.shown_enrichment_for_test(4).presence_ids.is_empty());
    ui.expire_presence_for_test();
    ui.reopen_for_test();
    assert_eq!(ui.enrichments_for_test(), 2);
    // A job that fails before the presence request runs again on reopen.
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Enrichment {
            photos: Vec::new(),
            profile: None,
            refresh_data: false,
            data_fresh: false,
        },
    );
    ui.reopen_for_test();
    assert_eq!(ui.enrichments_for_test(), 3);
}

#[test]
fn people_header_shows_the_users_own_graph_presence() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    assert_eq!(ui.my_presence_for_test(), None);
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Presence {
            found: vec![(
                String::from("test-account-1"),
                companion::presence::Presence::Away,
            )],
            requested: vec![String::from("test-account-1")],
            profile: None,
        },
    );
    assert_eq!(
        ui.my_presence_for_test(),
        Some(companion::presence::Presence::Away)
    );
}
#[test]
fn people_presence_accepts_a_directory_id_without_an_address() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    let id = "0a1b2c3d-0000-4000-8000-00000000000a";
    let asked = ui.contact_enrichment_for_test(id, "");
    assert_eq!(asked.presence_ids, [String::from(id)]);
    assert!(asked.addresses.is_empty());
}

#[test]
fn people_photo_results_do_not_complete_the_presence_job() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.set_enrichment_running_for_test(1);
    let id = String::from("0a1b2c3d-0000-4000-8000-00000000000a");
    // SAFETY: Initializes WIC's COM apartment on this test thread.
    let status = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    };
    assert!(status >= 0);
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Photos(vec![(
            id.clone(),
            Some(include_bytes!(r"..\..\fixtures\images\avatar-48.jpg").to_vec()),
        )]),
    );
    // SAFETY: Balances the successful initialization above.
    unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    assert!(ui.has_photo(&id));
    assert_eq!(ui.enrichment_running_for_test(), 1);
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Enrichment {
            photos: Vec::new(),
            profile: None,
            refresh_data: false,
            data_fresh: true,
        },
    );
    assert_eq!(ui.enrichment_running_for_test(), 0);
}

#[test]
fn people_presence_pause_preserves_badges_and_schedules_a_retry() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.set_enrichment_running_for_test(1);
    let id = String::from("0a1b2c3d-0000-4000-8000-00000000000a");
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Presence {
            found: vec![(id.clone(), companion::presence::Presence::Busy)],
            requested: vec![id.clone()],
            profile: None,
        },
    );
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::PresenceRetry {
            profile: Some(String::from("other-profile")),
        },
    );
    assert!(ui.has_presence_for_test(&id));
    assert!(ui.pending_retry_for_test(3));
    assert_eq!(ui.enrichment_running_for_test(), 0);
}

#[test]
fn people_enrichment_answers_update_the_view_and_the_session() {
    use people_app::Which;
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    // SAFETY: Initializes COM for WIC on this test thread; balanced below.
    let com_ready = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    } >= 0;
    let jpeg = include_bytes!(r"..\..\fixtures\images\avatar-48.jpg").to_vec();
    let object = "0a1b2c3d-0000-4000-8000-00000000000a";
    // A 404 for a photo already shown removes it from the view.
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Enrichment {
            photos: vec![(String::from(object), Some(jpeg.clone()))],
            profile: None,
            refresh_data: false,
            data_fresh: true,
        },
    );
    assert!(ui.has_photo(object));
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Enrichment {
            photos: vec![(String::from(object), None)],
            profile: None,
            refresh_data: false,
            data_fresh: true,
        },
    );
    assert!(!ui.has_photo(object), "a 404 removes the shown avatar");
    // The presence request is bound to the confirmed account. Its answer
    // shows a badge without changing the status text.
    let status = ui.status();
    let asked = ui.contact_enrichment_for_test(object, "person@example.invalid");
    assert_eq!(asked.presence_ids, [String::from(object)]);
    assert_eq!(asked.object, "test-account-1");
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Presence {
            found: vec![(String::from(object), companion::presence::Presence::Busy)],
            requested: vec![String::from(object)],
            profile: None,
        },
    );
    assert!(ui.has_presence_for_test(object));
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Presence {
            found: Vec::new(),
            requested: vec![String::from(object)],
            profile: None,
        },
    );
    assert!(!ui.has_presence_for_test(object));
    assert_eq!(ui.status(), status);
    // The account check succeeds; favorites cannot be saved (no store).
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-1"), false))),
    );
    let session_only = "only for this session";
    ui.focus_in(Which::Favorites, "p-4d5e6f-briar");
    let view = ui.list(Which::Favorites).view();
    {
        use app::{Input, Module};
        ui.handle(Input::Message {
            message: list_ui::LIST_MOVE_MESSAGE,
            wparam: 0x28,
            lparam: view as isize,
        })
        .unwrap();
    }
    assert!(ui.status().contains(session_only), "{}", ui.status());
    ui.focus_in(Which::Favorites, "p-4d5e6f-briar");
    ui.toggle_focused();
    assert!(ui.status().starts_with("Removed Briar Quillon"));
    assert!(ui.status().contains(session_only), "{}", ui.status());
    {
        use app::{Input, Module};
        use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;
        ui.handle(Input::Command {
            id: people_app::UNDO_ID,
            notification: BN_CLICKED,
            control: ptr::null_mut(),
        })
        .unwrap();
    }
    assert!(ui.status().starts_with("Restored Briar Quillon"));
    assert!(ui.status().contains(session_only), "{}", ui.status());
    // An account change clears the header photo of the earlier account.
    ui.receive_for_test(ui.account_tag(), people_net::Outcome::Me(Ok(Some(jpeg))));
    assert!(ui.has_me_photo());
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-2"), true))),
    );
    assert!(!ui.has_me_photo(), "the other account's header photo");
    drop(ui);
    if com_ready {
        // SAFETY: Balances the successful CoInitializeEx above.
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    }
}

/// A hidden parent window for one Files view.
fn files_view() -> (Window, files_app::FilesUi) {
    // SAFETY: A hidden STATIC window belongs only to this test process.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),
            windows_sys::w!(""),
            0,
            0,
            0,
            550,
            725,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let window = Window(hwnd);
    let ui = files_app::FilesUi::new(hwnd, 550, 725, 96).unwrap();
    (window, ui)
}

fn confirm_files(ui: &mut files_app::FilesUi) {
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Feed(Ok(files_net::Loaded {
            fetched: Some(time::utc_now().unwrap()),
            files: None,
            address: None,
            object: String::from(files_app::TEST_ACCOUNT),
            confirmed: true,
            stored: false,
            changed: false,
        })),
    );
}

#[cfg(not(feature = "broker-auth"))]
fn shareable_files_view() -> (Window, files_app::FilesUi, HWND) {
    use companion::files::{File, SharePointIds};

    let (parent, mut ui) = files_view();
    let file = File {
        id: "synthetic".into(),
        name: "Synthetic.docx".into(),
        sharepoint_ids: Some(SharePointIds {
            list_id: Some("01234567-89ab-cdef-0123-456789abcdef".into()),
            list_item_id: Some("1".into()),
            site_url: Some(
                companion::url::AllowedUrl::new("https://example.sharepoint.com/sites/test")
                    .unwrap(),
            ),
            ..Default::default()
        }),
        ..File::default()
    };
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Feed(Ok(files_net::Loaded {
            fetched: Some(time::utc_now().unwrap()),
            files: Some(companion::files::Feed {
                files: vec![file],
                ..Default::default()
            }),
            address: None,
            object: files_app::TEST_ACCOUNT.into(),
            confirmed: true,
            stored: false,
            changed: false,
        })),
    );
    ui.focus_first_file();
    ui.set_onedrive_for_test("1234").unwrap();
    ui.open_details().unwrap();
    let share = child(parent.0, files_app::ACTION_ID + 4);
    assert!(visible(share));
    (parent, ui, share)
}

#[test]
#[cfg(not(feature = "broker-auth"))]
fn files_share_button_tracks_failed_account_recheck() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;

    let _lock = ui_lock();
    let (_parent, mut ui, share) = shareable_files_view();
    ui.handle(Input::Command {
        id: files_app::ACTION_ID + 4,
        notification: BN_CLICKED,
        control: share,
    })
    .unwrap();
    assert!(!visible(share), "failed account recheck must hide Share");
}

#[test]
#[cfg(not(feature = "broker-auth"))]
fn files_share_button_tracks_account_on_reopen() {
    use app::Module;

    let _lock = ui_lock();
    let (_parent, mut ui, share) = shareable_files_view();
    ui.reopen().unwrap();
    assert!(
        !visible(share),
        "reopen must hide Share after account removal"
    );
}

#[test]
fn restored_account_gate_advances_while_worker_uses_old_generation() {
    let gate = worker::AccountGate::new(0);
    let worker_gate = gate.clone();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (continue_tx, continue_rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        assert!(worker_gate.is_current(0));
        started_tx.send(()).unwrap();
        continue_rx.recv().unwrap();
        worker_gate.is_current(0)
    });

    started_rx.recv().unwrap();
    gate.advance(1);
    assert!(gate.is_current(1));
    continue_tx.send(()).unwrap();
    assert!(!worker.join().unwrap());
}

#[test]
fn stale_confirmation_does_not_change_store_ownership() {
    const A: &str = "00000000-0000-4000-8000-00000000000a";
    const B: &str = "00000000-0000-4000-8000-00000000000b";
    let _lock = ui_lock();
    let _environment = LocalAppData::new(std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-stale-confirm",
        std::process::id()
    )));
    let directory = cache::default_directory().unwrap();
    cache::confirm(&directory, A, || true).unwrap().unwrap();
    let position = companion::sync::DatasetSync::default();
    let people = b"account A dataset";
    assert!(
        cache::store_dataset(
            &directory,
            A,
            companion::cache::File::People,
            people,
            &position
        )
        .unwrap()
    );

    let calls = std::cell::Cell::new(0);
    let stale = cache::confirm(&directory, B, || {
        let current = calls.get() < 2;
        calls.set(calls.get() + 1);
        current
    })
    .unwrap();
    assert!(stale.is_none());
    assert_eq!(
        calls.get(),
        3,
        "rechecked before account datasets are cleared"
    );
    assert!(cache::peek_sync(&directory).owned_by(A));
    assert_eq!(
        cache::read_owned(&directory, A, companion::cache::File::People).unwrap(),
        Some(people.to_vec())
    );

    let confirmed = cache::confirm(&directory, B, || true).unwrap().unwrap();
    assert_eq!(confirmed.0, companion::sync::Identity::Changed);
}

#[test]
fn restored_files_view_waits_for_confirmation_before_searching() {
    use companion::files::Chip;

    let _lock = ui_lock();
    let (_window, mut ui) = files_view();
    ui.use_live();
    confirm_files(&mut ui);
    ui.intercept_searches_for_test();
    ui.set_kind(Some(Chip::Word)).unwrap();
    let old_tag = ui.account_tag();

    ui.require_confirmation_for_test();
    assert_ne!(ui.account_tag(), old_tag);
    ui.start_search_for_test().unwrap();
    assert!(ui.intercepted_searches_for_test().is_empty());
    ui.receive_for_test(
        old_tag,
        files_net::Outcome::Feed(Ok(files_net::Loaded {
            fetched: Some(time::utc_now().unwrap()),
            files: None,
            address: None,
            object: String::from(files_app::TEST_ACCOUNT),
            confirmed: true,
            stored: false,
            changed: false,
        })),
    );
    confirm_files(&mut ui);
    ui.start_search_for_test().unwrap();
    assert_eq!(ui.intercepted_searches_for_test(), &[0]);
}

#[test]
fn restored_calendar_view_drops_earlier_account_results() {
    let _lock = ui_lock();
    let (window, mut ui) = live_calendar(724);
    ui.deliver(refreshed(wall_calendar(&[]), live::Note::Stored))
        .unwrap();
    let old_tag = ui.account_tag();
    ui.require_confirmation_for_test();
    assert_ne!(ui.account_tag(), old_tag);
    assert!(ui.awaiting_account_confirmation());
    ui.receive_for_test(
        old_tag,
        refreshed(
            wall_calendar(&[wall_event(
                "stale",
                "Earlier account event",
                time::clock().unwrap().now.date,
                (13, 14),
            )]),
            live::Note::AccountChanged,
        ),
    );
    assert!(ui.awaiting_account_confirmation());
    assert!(!ui.searching_for_test());
    drop(ui);
    drop(window);
}

fn sample_files() -> Vec<companion::files::File> {
    companion::files::parse_search(include_bytes!(r"..\..\fixtures\files\feed.json"))
        .unwrap()
        .files
}

/// The bounding box of `color` in the first Files row: its label shield.
fn label_shield(surface: &Surface, color: u32) -> Option<[i32; 4]> {
    let mut found: Option<[i32; 4]> = None;
    for y in 20..120 {
        for x in 0..450 {
            if surface.pixel(x, y) == color {
                let [left, top, right, bottom] = found.unwrap_or([x, y, x, y]);
                found = Some([left.min(x), top.min(y), right.max(x), bottom.max(y)]);
            }
        }
    }
    found
}

/// Checks the first row's label shield, or that high contrast paints none.
fn assert_label_shield(surface: &Surface, color: u32, coloured: bool) {
    let Some([left, top, right, bottom]) = label_shield(surface, color) else {
        assert!(!coloured, "the shield is filled with the label colour");
        return;
    };
    assert!(coloured, "high contrast uses system ink");
    assert!(left > 92 + 40, "the shield follows the name");
    assert!(
        right < 430 - 80,
        "the shield stays clear of the quick actions"
    );
    assert!(right - left <= 12 && bottom - top <= 14, "one small shield");
    let width_at = |y: i32| {
        (left..=right)
            .filter(|&x| surface.pixel(x, y) == color)
            .count()
    };
    assert!(
        width_at(bottom - 1) < width_at(top + 4),
        "the shield narrows to a point"
    );
}

#[test]
fn file_tooltip_preserves_ampersands_and_long_label_paths() {
    let _lock = ui_lock();
    let (parent, _files_ui) = files_view();
    let mut tip = chrome::Tip::new(parent.0);
    tip.show(Some(("Legal & Finance", "Team & partners")));
    assert_eq!(tip.text_for_test(), "Team & partners");

    let long_title = format!("{} & Finance", "Legal".repeat(25));
    tip.show(Some((&long_title, "Team & partners")));
    assert_eq!(
        tip.text_for_test(),
        format!("{long_title}\nTeam & partners")
    );
    tip.show(Some(("Short", "Description")));
    assert_eq!(tip.text_for_test(), "Description");
    tip.show(Some(("Legal & Finance", "")));
    assert_eq!(tip.text_for_test(), "Legal & Finance");
}

#[test]
fn file_tooltip_is_dismissed_on_scroll_and_glide() {
    use app::{Input, Module};
    let _lock = ui_lock();
    let (_parent, mut ui) = files_view();
    ui.use_live();
    let template = sample_files().remove(0);
    let files = (0..30)
        .map(|index| {
            let mut file = template.clone();
            file.id = format!("file-{index}");
            file
        })
        .collect();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Feed(Ok(files_net::Loaded {
            fetched: Some(time::utc_now().unwrap()),
            files: Some(companion::files::Feed {
                files,
                ..Default::default()
            }),
            address: None,
            object: files_app::TEST_ACCOUNT.to_owned(),
            confirmed: true,
            stored: false,
            changed: false,
        })),
    );
    assert!(ui.feed_list().list().max_scroll() > 0);
    motion::set_enabled(true);
    motion::set_now(20_000);
    ui.show_tip_for_test();
    assert!(ui.tip_shown_for_test());
    ui.handle(Input::Scroll(48)).unwrap();
    assert!(!ui.tip_shown_for_test());

    ui.show_tip_for_test();
    let before = ui.feed_list().list().scroll();
    ui.animate(20_050).unwrap();
    assert_ne!(ui.feed_list().list().scroll(), before);
    assert!(!ui.tip_shown_for_test());
    motion::set_enabled(false);
}

#[test]
fn file_sensitivity_shield_follows_bold_search_matches() {
    use companion::files::{File, SensitivityLabel, Verb, feed_row};
    let _lock = ui_lock();
    let (parent, _files_ui) = files_view();
    let locale = search::Locale::named("en-US");
    let mut ui = list_ui::ListUi::new(
        parent.0,
        list_ui::Style::Files,
        [20, 20, 430, 380],
        96,
        2000,
        "Files",
    )
    .unwrap();
    let file = File {
        id: "labelled-file".to_owned(),
        name: "MMMMMMMMMMMM.docx".to_owned(),
        sensitivity: Some(SensitivityLabel {
            display_name: "Internal".to_owned(),
            color: Some([0x12, 0x7a, 0xc3]),
            ..SensitivityLabel::default()
        }),
        ..File::default()
    };
    let color = 0x00c3_7a12;
    let photos = list_ui::Photos::default();
    ui.set_rows(
        vec![feed_row(&file, Verb::Modified, None, None)],
        Vec::new(),
        "",
        &locale,
    )
    .unwrap();
    let normal = label_shield(
        &draw_list(&ui, parent.0, theme(false, false), &photos),
        color,
    )
    .unwrap();
    ui.set_rows(
        vec![feed_row(&file, Verb::Modified, None, None)],
        Vec::new(),
        "MMMMMMMMMMMM",
        &locale,
    )
    .unwrap();
    let bold = label_shield(
        &draw_list(&ui, parent.0, theme(false, false), &photos),
        color,
    )
    .unwrap();
    assert!(bold[0] > normal[0] + 2, "bold text needs additional room");
}

#[test]
fn file_sensitivity_shields_are_passive_accessible_and_theme_safe() {
    use companion::files::{File, SensitivityLabel, Verb, feed_row};
    let _lock = ui_lock();
    let (parent, mut files_ui) = files_view();
    let locale = search::Locale::named("en-US");
    let mut ui = list_ui::ListUi::new(
        parent.0,
        list_ui::Style::Files,
        [20, 20, 430, 380],
        96,
        2000,
        "Files",
    )
    .unwrap();
    let mut file = File {
        id: "labelled-file".to_owned(),
        name: "Synthetic plan.docx".to_owned(),
        site: Some("Garden".to_owned()),
        sensitivity: Some(SensitivityLabel {
            display_name: "Internal".to_owned(),
            tooltip: Some("Garden team only".to_owned()),
            color: Some([0x12, 0x7a, 0xc3]),
            is_encrypted: Some(true),
        }),
        ..File::default()
    };
    ui.set_rows(
        vec![feed_row(&file, Verb::Modified, None, None)],
        Vec::new(),
        "",
        &locale,
    )
    .unwrap();
    assert!(item_name(&mut ui, 0).contains("Sensitivity: Internal. Encrypted. Garden team only"));
    assert_eq!(
        item_count(&ui),
        1,
        "the shield is not another control or list item"
    );
    let photos = list_ui::Photos::default();
    let color = 0x00c3_7a12;
    for (name, dark, high) in [
        ("light", false, false),
        ("dark", true, false),
        ("contrast", false, true),
    ] {
        let surface = draw_list(&ui, parent.0, theme(dark, high), &photos);
        surface.write_png(
            &std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("files-sensitivity-{name}.png")),
        );
        assert_label_shield(&surface, color, !high);
    }
    let encrypted = draw_list(&ui, parent.0, theme(false, false), &photos);
    file.sensitivity.as_mut().unwrap().is_encrypted = Some(false);
    ui.set_rows(
        vec![feed_row(&file, Verb::Modified, None, None)],
        Vec::new(),
        "",
        &locale,
    )
    .unwrap();
    let unencrypted = draw_list(&ui, parent.0, theme(false, false), &photos);
    assert_ne!(
        encrypted.bytes(),
        unencrypted.bytes(),
        "encryption has a visible indicator"
    );
    assert!(!item_name(&mut ui, 0).contains("Encrypted"));
    assert_eq!(ui.click_at(400, 50), list_ui::Notice::Activate(0));
    files_ui.use_live();
    files_ui.receive_for_test(
        files_ui.account_tag(),
        files_net::Outcome::Feed(Ok(files_net::Loaded {
            fetched: Some(time::utc_now().unwrap()),
            files: Some(companion::files::Feed {
                files: vec![file],
                ..Default::default()
            }),
            address: None,
            object: files_app::TEST_ACCOUNT.to_owned(),
            confirmed: true,
            stored: false,
            changed: false,
        })),
    );
    files_ui.focus_first_file();
    files_ui.open_details().unwrap();
    assert!(
        text(child(parent.0, files_app::DETAILS_TEXT_ID))
            .contains("Sensitivity: Internal. Garden team only")
    );
}

#[test]
fn files_result_placeholders_track_loading_and_preserve_results() {
    use app::{Input, Module};
    use companion::status::State;
    use windows_sys::Win32::UI::WindowsAndMessaging::{EN_CHANGE, WM_TIMER};

    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    let render = |ui: &files_app::FilesUi| {
        let surface = Surface::new(550, 725);
        let mut renderer = com::Renderer::new(window.0, 96, 550, 725).unwrap();
        let bounds = RECT {
            left: 0,
            top: 0,
            right: 550,
            bottom: 725,
        };
        let theme = theme(false, false);
        renderer
            .paint_dc(surface.dc, bounds, palette::palette(theme).base, |canvas| {
                ui.paint(canvas, theme, false);
            })
            .unwrap();
        surface
    };
    let release = |ui: &mut files_app::FilesUi| {
        ui.handle(Input::Message {
            message: WM_TIMER,
            wparam: files_app::PROGRESS_TIMER,
            lparam: 0,
        })
        .unwrap();
    };

    motion::set_enabled(false);
    ui.set_state(State::Loading).unwrap();
    let shown = ui.feed_list().list().len();
    assert!(shown > 0);
    let before = render(&ui);
    release(&mut ui);
    let loading = render(&ui);
    assert_ne!(before.pixel(200, 171), loading.pixel(200, 171));
    assert_eq!(ui.feed_list().list().len(), shown);
    assert!(
        !ui.animating(),
        "reduced motion must not start a frame timer"
    );

    // Filter out the local rows while loading: skeletons replace an empty list.
    // SAFETY: The search control is live and the text is NUL-terminated.
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("no-such-file-999")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    assert_eq!(ui.feed_list().list().len(), 0);
    let skeleton = render(&ui);
    assert_ne!(skeleton.pixel(50, 205), skeleton.pixel(300, 205));

    motion::set_enabled(true);
    motion::set_now(0);
    let first = render(&ui);
    motion::set_now(250);
    let second = render(&ui);
    assert_eq!(first.pixel(50, 205), second.pixel(50, 205));
    assert!(ui.animating(), "the search spinner still animates");
    ui.set_state(State::Empty).unwrap();
    assert!(!ui.animating());
    let settled = render(&ui);
    assert_ne!(second.pixel(50, 205), settled.pixel(50, 205));
    motion::set_enabled(false);
}

#[test]
fn files_offers_no_actions_before_the_account_is_confirmed() {
    let _lock = ui_lock();
    let (_window, mut ui) = files_view();
    // Live mode with fresh stored rows ("Ready"): not yet confirmed.
    ui.use_live();
    ui.focus_first_file();
    assert!(!ui.copy_available(), "a cached row offered Copy link");
    let shown = ui.feed_list().list().len();
    // The fresh store's account check (no feed request) confirms it.
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Feed(Ok(files_net::Loaded {
            fetched: Some(time::utc_now().unwrap()),
            files: None,
            address: None,
            object: String::from(files_app::TEST_ACCOUNT),
            confirmed: true,
            stored: false,
            changed: false,
        })),
    );
    assert_eq!(ui.feed_list().list().len(), shown, "the stored rows stay");
    ui.focus_first_file();
    assert!(ui.copy_available(), "{}", ui.status());
}

#[test]
fn files_popup_releases_the_view_for_accessibility_and_checks_the_target() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::Controls::{LVIF_TEXT, LVN_GETDISPINFOW, NMLVDISPINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_CONTEXTMENU;

    let _lock = ui_lock();
    let (_window, mut ui) = files_view();
    ui.focus_first_file();
    ui.handle(Input::Message {
        message: WM_CONTEXTMENU,
        wparam: 0,
        lparam: -1,
    })
    .unwrap();
    let popup = ui.take_popup().expect("the row requested a native menu");
    assert!(matches!(popup.kind, app::PopupKind::Row));

    let mut buffer = [0_u16; 1024];
    let mut info: NMLVDISPINFOW = unsafe { core::mem::zeroed() };
    info.hdr.hwndFrom = ui.feed_list().view();
    info.hdr.code = LVN_GETDISPINFOW;
    info.item.mask = LVIF_TEXT;
    info.item.iItem = 0;
    info.item.pszText = buffer.as_mut_ptr();
    info.item.cchTextMax = 1024;
    ui.handle(Input::Notify(&raw const info.hdr)).unwrap();
    assert_ne!(buffer[0], 0, "row names remain available during the menu");

    ui.focus_file_for_test(1);
    ui.popup_result(popup, 5).unwrap();
    assert!(
        !ui.initial_focus_is_back_for_test(),
        "stale row was not opened"
    );

    ui.focus_first_file();
    ui.handle(Input::Message {
        message: WM_CONTEXTMENU,
        wparam: 0,
        lparam: -1,
    })
    .unwrap();
    let popup = ui.take_popup().unwrap();
    ui.popup_result(popup, 5).unwrap();
    assert!(ui.initial_focus_is_back_for_test(), "file details opened");
}

#[test]
fn files_popup_choices_still_apply_and_cancel() {
    use app::{Input, Module, PopupKind};
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;

    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    let command = |id| Input::Command {
        id,
        notification: BN_CLICKED,
        control: child(window.0, id),
    };
    ui.handle(command(files_app::APP_MENU_ID)).unwrap();
    let popup = ui.take_popup().unwrap();
    assert!(matches!(popup.kind, PopupKind::App(_)));
    ui.popup_result(popup, 0).unwrap();
    assert_eq!(ui.feed_list().list().len(), 7);

    ui.handle(command(files_app::CHIP_ID + 1)).unwrap();
    let popup = ui.take_popup().unwrap();
    assert!(matches!(popup.kind, PopupKind::Filters(_)));
    ui.popup_result(popup, 20).unwrap();
    assert_eq!(ui.feed_list().list().len(), 2);
    ui.handle(command(files_app::CHIP_ID + 1)).unwrap();
    let popup = ui.take_popup().unwrap();
    ui.popup_result(popup, 20).unwrap();
    assert_eq!(ui.feed_list().list().len(), 7);
}

#[test]
fn files_filter_popup_rejects_choices_from_another_account() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;

    let _lock = ui_lock();
    for replacement in [false, true] {
        let (window, mut ui) = files_view();
        ui.use_live();
        ui.handle(Input::Layout(300, 725, 96)).unwrap();
        let overflow = || Input::Command {
            id: files_app::CHIP_ID + 7,
            notification: BN_CLICKED,
            control: child(window.0, files_app::CHIP_ID + 7),
        };
        ui.handle(overflow()).unwrap();
        let popup = ui.take_popup().unwrap();
        assert!(popup.items.iter().any(|(id, _, _)| *id == 30));
        let old = ui.account_tag();
        ui.receive_for_test(
            old,
            files_net::Outcome::Feed(Ok(files_net::Loaded {
                fetched: Some(time::utc_now().unwrap()),
                files: Some(companion::files::Feed::default()),
                address: None,
                object: String::from("other-account"),
                confirmed: true,
                stored: false,
                changed: true,
            })),
        );
        assert_ne!(ui.account_tag(), old);
        if replacement {
            ui.set_people_for_test(&[plain_person(
                "replacement",
                "Replacement Person",
                "replacement@contoso.example",
            )]);
        }
        ui.set_activity(Some(companion::files::Activity::Edited))
            .unwrap();
        let generation = ui.query_generation();
        ui.popup_result(popup, 30).unwrap();
        assert_eq!(
            ui.query_generation(),
            generation,
            "an old choice neither selects a replacement person nor clears activity"
        );
        assert!(ui.person_address().is_none());
        if replacement {
            ui.handle(overflow()).unwrap();
            let popup = ui.take_popup().unwrap();
            ui.popup_result(popup, 30).unwrap();
            assert_eq!(
                ui.person_address().as_deref(),
                Some("replacement@contoso.example"),
                "a fresh menu still selects the current account's person"
            );
        }
    }
}

#[test]
fn an_account_change_clears_files_state_and_drops_older_jobs() {
    let _lock = ui_lock();
    let (_window, mut ui) = files_view();
    ui.use_live();
    let old = ui.account_tag();
    assert!(ui.suggestion_count() > 0);
    let files = sample_files();
    ui.receive_for_test(
        old,
        files_net::Outcome::Feed(Ok(files_net::Loaded {
            fetched: Some(time::utc_now().unwrap()),
            files: Some(companion::files::Feed {
                files: files[..2].to_vec(),
                ..Default::default()
            }),
            address: None,
            object: String::from(files_app::TEST_ACCOUNT),
            confirmed: true,
            stored: false,
            changed: true,
        })),
    );
    assert_eq!(ui.suggestion_count(), 0, "the other account's people");
    assert_ne!(ui.account_tag(), old, "a new account generation");
    ui.receive_for_test(
        old,
        files_net::Outcome::Feed(Ok(files_net::Loaded {
            fetched: Some(time::utc_now().unwrap()),
            files: Some(companion::files::Feed {
                files,
                ..Default::default()
            }),
            address: None,
            object: String::from(files_app::TEST_ACCOUNT),
            confirmed: true,
            stored: false,
            changed: false,
        })),
    );
    assert_eq!(
        ui.feed_list().list().len(),
        2,
        "a late result for the old account"
    );
}

/// Review 2026-11-10: a failed refresh restarted at once, for ever. A
/// failure settles; no answer but an account change found by a successful
/// check starts another refresh.
#[test]
fn a_failed_files_refresh_settles_without_restarting() {
    let _lock = ui_lock();
    let (_window, mut ui) = files_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Feed(Err(Cause::Malformed)),
    );
    assert!(!ui.refreshing(), "a failed refresh started another");
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Search(0, Err(Cause::Malformed)),
    );
    assert!(!ui.refreshing(), "a search answer started a refresh");
    ui.focus_first_file();
    assert!(!ui.copy_available(), "never confirmed");
}

#[test]
fn cache_first_startup_distinguishes_empty_missing_corrupt_and_stale_datasets() {
    use companion::{cache::File, status::State, sync::DatasetSync};
    let _lock = ui_lock();
    let _data = LocalAppData::new(
        std::env::temp_dir().join(format!("opencompanion-cache-first-{}", std::process::id())),
    );
    let directory = cache::default_directory().unwrap();
    let owner = "cache-first-owner";
    cache::confirm(&directory, owner, || true).unwrap().unwrap();
    let position = DatasetSync {
        refreshed: Some(time::utc_now().unwrap()),
        next: None,
    };
    let files = companion::files::encode_feed(&[], false);
    let people = companion::people::encode_people(&[]);
    let path = PathBuf::from(std::ffi::OsString::from_wide(&directory));
    for (file, bytes, open) in [
        (
            File::Files,
            files,
            files_app::cached_start_for_test as fn(&str) -> (State, bool, usize),
        ),
        (File::People, people, people_app::cached_start_for_test),
    ] {
        assert!(cache::store_dataset(&directory, owner, file, &bytes, &position).unwrap());
        let (state, due, shown) = open(owner);
        assert!(matches!(state, State::Ready { shown: 0, .. }), "{state:?}");
        assert!(!due, "a successful empty {file:?} dataset must not refetch");
        assert_eq!(shown, 0);
        let rows = if file == File::Files {
            companion::files::encode_feed(&sample_files(), false)
        } else {
            companion::people::encode_people(&demo_people())
        };
        assert!(cache::store_dataset(&directory, owner, file, &rows, &position).unwrap());
        let (state, due, shown) = open(owner);
        assert!(matches!(state, State::Ready { .. }), "{state:?}");
        assert!(!due);
        assert!(
            shown > 0,
            "valid cached rows must be ready before a worker starts"
        );
        let (state, due, shown) = open("");
        assert_eq!(state, State::Loading, "a cache is not identity proof");
        assert!(due);
        assert_eq!(shown, 0);

        assert!(cache::store_owned(&directory, owner, file, b"damaged typed dataset").unwrap());
        let (state, due, _) = open(owner);
        assert_eq!(state, State::CacheUnavailable);
        assert!(due, "a sync stamp cannot make damaged data fresh");
        std::fs::remove_file(path.join(file.name())).unwrap();
        let (state, due, _) = open(owner);
        assert_eq!(state, State::Loading);
        assert!(due);
        let expired = DatasetSync {
            refreshed: companion::calendar::DateTime::from_seconds(fixed_now() - 73 * 3600),
            next: None,
        };
        assert!(cache::store_dataset(&directory, owner, file, &bytes, &expired).unwrap());
        let (state, due, _) = open(owner);
        assert!(matches!(state, State::Refreshing { .. }), "{state:?}");
        assert!(due);
        let (state, due, shown) = open("other-verified-account");
        assert_eq!(state, State::Loading);
        assert!(due);
        assert_eq!(shown, 0);
        cache::confirm(&directory, owner, || true).unwrap().unwrap();
    }
}

#[test]
fn files_and_people_keep_fetch_time_when_a_refresh_pauses_or_fails() {
    use companion::{calendar::DateTime, status::State};
    let _lock = ui_lock();
    let fetched = DateTime::from_seconds(fixed_now() - 3 * 3600).unwrap();
    let label = time::fetched(time::to_local(fetched).unwrap()).unwrap();
    let (window, mut files) = files_view();
    files.use_live();
    let tag = files.account_tag();
    files.receive_for_test(
        tag,
        files_net::Outcome::Feed(Ok(files_net::Loaded {
            fetched: Some(fetched),
            files: Some(companion::files::Feed {
                files: sample_files(),
                ..Default::default()
            }),
            address: None,
            object: files_app::TEST_ACCOUNT.into(),
            confirmed: true,
            stored: false,
            changed: false,
        })),
    );
    assert!(
        files.status().contains(&label),
        "delivery must not replace the fetch time"
    );
    files
        .set_state(State::Refreshing {
            updated: label.clone(),
        })
        .unwrap();
    files.refresh_pending_for_test();
    files.receive_for_test(tag, files_net::Outcome::PausedFeed(None));
    assert!(!files.status().contains("Refreshing"));
    assert!(files.status().contains("paused"));
    assert!(text(child(window.0, files_app::STATUS_ID)).contains(&label));
    files.focus_first_file();
    assert!(!files.copy_available());
    files.receive_for_test(tag, files_net::Outcome::Feed(Err(Cause::Http(500))));
    assert!(files.status().contains(&label));

    let (window, mut people) = people_view();
    people.use_live();
    let tag = people.account_tag();
    people.receive_for_test(
        tag,
        people_net::Outcome::Top(Ok(people_net::Loaded {
            fetched,
            people: demo_people(),
            object: "test-account-1".into(),
            stored: false,
            changed: false,
        })),
    );
    assert!(people.status().contains(&label));
    people.require_confirmation_for_test();
    let tag = people.account_tag();
    people.receive_for_test(tag, people_net::Outcome::Paused);
    assert!(people.status().contains("paused"));
    assert!(people.status().contains(&label));
    people.receive_for_test(tag, people_net::Outcome::Top(Err(Cause::Http(500))));
    assert!(text(child(window.0, people_app::STATUS_ID)).contains(&label));
}

#[test]
fn calendar_cache_only_completion_and_failures_keep_the_original_fetch_time() {
    let _lock = ui_lock();
    let (window, mut ui) = live_calendar(724);
    let fetched = time::to_local(
        companion::calendar::DateTime::from_seconds(fixed_now() - 3 * 3600).unwrap(),
    )
    .unwrap();
    let label = time::fetched(fetched).unwrap();
    let mut calendar = wall_calendar(&[]);
    calendar.cached_at = Some(fetched);
    for cached in [false, true] {
        ui.deliver(live::Outcome::Refresh(Ok(live::Agenda {
            calendar: calendar.clone(),
            cached,
            note: live::Note::Stored,
            object: calendar_ui::CalendarUi::TEST_ACCOUNT.into(),
        })))
        .unwrap();
        assert!(text(child(window.0, calendar_ui::STATUS_ID)).contains(&label));
        assert_eq!(
            text(child(window.0, calendar_ui::STATUS_ID)).contains("Cached"),
            cached
        );
    }
    ui.deliver(live::Outcome::Paused(live::Paused::Refresh(None)))
        .unwrap();
    let status = text(child(window.0, calendar_ui::STATUS_ID));
    assert!(
        status.contains("paused") && status.contains(&label),
        "{status}"
    );
    ui.deliver(live::Outcome::Refresh(Err(Cause::Deferred(
        time::utc_now().unwrap(),
    ))))
    .unwrap();
    let status = text(child(window.0, calendar_ui::STATUS_ID));
    assert!(
        status.contains("busy until") && status.contains(&label),
        "{status}"
    );
}

/// Decisions log 2026-11-10: a failed check of the store's account is not
/// success. Stored rows keep their actions off and the status line says
/// so; a confirmed account other than the view's clears the view and only
/// then fetches the feed.
#[test]
fn a_failed_store_account_check_keeps_files_actions_off() {
    let _lock = ui_lock();
    let (_window, mut ui) = files_view();
    ui.use_live();
    let fetched = companion::calendar::DateTime::from_seconds(fixed_now() - 3 * 3600).unwrap();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Feed(Ok(files_net::Loaded {
            fetched: Some(fetched),
            files: Some(companion::files::Feed {
                files: sample_files(),
                ..Default::default()
            }),
            address: None,
            object: files_app::TEST_ACCOUNT.into(),
            confirmed: true,
            stored: false,
            changed: false,
        })),
    );
    let label = time::fetched(time::to_local(fetched).unwrap()).unwrap();
    let shown = ui.feed_list().list().len();
    let loaded = |object: &str, confirmed: bool| {
        files_net::Outcome::Feed(Ok(files_net::Loaded {
            fetched: Some(time::utc_now().unwrap()),
            files: None,
            address: None,
            object: String::from(object),
            confirmed,
            stored: false,
            changed: false,
        }))
    };
    ui.receive_for_test(ui.account_tag(), loaded(files_app::TEST_ACCOUNT, false));
    ui.focus_first_file();
    assert!(!ui.copy_available(), "a cached row offered Copy link");
    assert_eq!(ui.feed_list().list().len(), shown, "the stored rows stay");
    assert!(
        ui.status().starts_with("Couldn't confirm your account"),
        "{}",
        ui.status()
    );
    assert!(ui.status().contains(&label), "{}", ui.status());
    assert!(!ui.refreshing(), "a failed check is not retried at once");
    // The view's rows were read for another account than Graph confirmed.
    let old = ui.account_tag();
    ui.receive_for_test(old, loaded("another-account", true));
    assert_ne!(ui.account_tag(), old, "a new account generation");
    assert_eq!(ui.feed_list().list().len(), 0, "the other account's rows");
    assert_eq!(ui.suggestion_count(), 0, "the other account's people");
}

/// Suggested names are untrusted text: neutralized before they are drawn,
/// measured or named (AGENTS.md 3a).
#[test]
fn person_chip_names_are_neutralized() {
    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    ui.set_people_for_test(&[companion::people::Person {
        id: String::from("p1"),
        name: String::from("Eve\u{202e}lyn\u{200b}"),
        email: String::from("eve@contoso.example"),
        ..companion::people::Person::default()
    }]);
    let name = text(child(window.0, files_app::CHIP_ID + 2));
    assert!(
        !name.contains('\u{202e}') && !name.contains('\u{200b}'),
        "{name:?}"
    );
    assert!(name.starts_with("Eve\u{fffd}lyn\u{fffd}"), "{name:?}");
    // What the chip draws and measures, not only its accessible name.
    assert_eq!(ui.chip_label_for_test(2), "Eve\u{fffd}lyn\u{fffd}");
}

/// AGENTS.md 5.9 (13): the result count is announced whatever the state.
#[test]
fn files_announce_the_result_count_in_every_state() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::EN_CHANGE;
    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    ui.set_state(companion::status::State::Offline {
        updated: Some("14:05".into()),
    })
    .unwrap();
    // SAFETY: The search edit is a live child; the text is NUL-terminated.
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("garden")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    assert_eq!(
        text(child(window.0, files_app::STATUS_ID)),
        "4 files \u{b7} Offline \u{b7} Updated 14:05"
    );
}

/// AGENTS.md 5.9 (13): one action clears every filter and keeps the text.
#[test]
fn clear_all_filters_keeps_the_search_text() {
    use app::{Input, Module};
    use companion::files::{Activity, Chip};
    use windows_sys::Win32::UI::WindowsAndMessaging::{BN_CLICKED, EN_CHANGE};
    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    let chip = |index: usize| child(window.0, files_app::CHIP_ID + index);
    assert!(!visible(chip(files_app::CLEAR_SLOT)), "nothing to clear");
    // SAFETY: The search edit is a live child; the text is NUL-terminated.
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("garden")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    ui.set_kind(Some(Chip::Word)).unwrap();
    ui.set_activity(Some(Activity::Created)).unwrap();
    assert!(visible(chip(files_app::CLEAR_SLOT)));
    assert_eq!(text(chip(files_app::CLEAR_SLOT)), "Clear all filters");
    ui.handle(Input::Command {
        id: files_app::CHIP_ID + files_app::CLEAR_SLOT,
        notification: BN_CLICKED,
        control: chip(files_app::CLEAR_SLOT),
    })
    .unwrap();
    assert_eq!(text(chip(1)), "Type filter: any type");
    assert_eq!(text(chip(0)), "My activity filter: any");
    assert!(!visible(chip(files_app::CLEAR_SLOT)));
    assert_eq!(text(ui.search_window()), "garden", "the text is kept");
    assert_eq!(ui.feed_list().list().len(), 4);
    assert!(
        ui.status()
            .starts_with("Sample data, no account \u{b7} 4 files")
    );
}

/// The person search in fixture mode: every sample person, not only the
/// two suggestions; renders the picker (a new screen, approved with the
/// ship-review goldens, decisions log 2026-11-10).
#[test]
fn the_fixture_person_search_finds_any_sample_person() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::{BN_CLICKED, EN_CHANGE};
    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    let hwnd = window.0;
    let find = child(hwnd, files_app::CHIP_ID + files_app::FIND_SLOT);
    ui.handle(Input::Command {
        id: files_app::CHIP_ID + files_app::FIND_SLOT,
        notification: BN_CLICKED,
        control: find,
    })
    .unwrap();
    assert_eq!(ui.picker_list().list().len(), 5);
    assert_eq!(ui.status(), "5 people");
    let region = user_locale();
    for (name, dark, high) in [
        ("light", false, false),
        ("dark", true, false),
        ("contrast", false, true),
    ] {
        render_module(
            &ui,
            hwnd,
            theme(dark, high),
            (550, 725),
            &format!("files-picker-{name}-{region}"),
        );
    }
    // SAFETY: The search edit is a live child; the text is NUL-terminated.
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("cedar")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    assert_eq!(ui.picker_list().list().len(), 1);
    assert_eq!(text(child(hwnd, files_app::STATUS_ID)), "1 person");
    // Enter chooses the first row: the list is current (no server tier
    // without an account).
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: BN_CLICKED,
        control: ui.search_window(),
    })
    .unwrap();
    assert_eq!(
        text(child(hwnd, files_app::CHIP_ID + files_app::PICKED_SLOT)),
        "Cedar Ollowell filter, selected, press to remove"
    );
    assert_eq!(ui.feed_list().list().len(), 1, "Cedar's file");
}

/// Decisions log 2026-11-10 "Files person filter": any person, from
/// People's store first, then Search `person` appended; a server row is
/// dropped only when the same person is visible in the local tier.
#[test]
#[expect(clippy::too_many_lines, reason = "One walk through the person search")]
fn the_person_search_filters_files_by_any_person() {
    use app::{Input, Module};
    use companion::people::Person;
    use windows_sys::Win32::UI::WindowsAndMessaging::{BN_CLICKED, EN_CHANGE};
    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    let hwnd = window.0;
    let chip = |index: usize| child(hwnd, files_app::CHIP_ID + index);
    let type_text = |ui: &mut files_app::FilesUi, value: &str| {
        let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
        // SAFETY: The search edit is a live child; the text is NUL-terminated.
        unsafe { SetWindowTextW(ui.search_window(), wide.as_ptr()) };
        ui.handle(Input::Command {
            id: files_app::SEARCH_ID,
            notification: EN_CHANGE,
            control: ui.search_window(),
        })
        .unwrap();
    };
    let person = |id: &str, name: &str, email: &str| Person {
        id: String::from(id),
        name: String::from(name),
        email: String::from(email),
        ..Person::default()
    };
    ui.use_live();
    ui.set_known_for_test(vec![
        person("p-avery", "Avery Fernsby", "avery@contoso.example"),
        person("p-morgan", "Morgan Vale", "morgan@contoso.example"),
        person("p-none", "No Address", ""),
    ]);
    type_text(&mut ui, "plan & co");
    let find = files_app::FIND_SLOT;
    assert!(visible(chip(find)), "the person search in the chip row");
    assert_eq!(text(chip(find)), "Search for a person to filter by");
    ui.handle(Input::Command {
        id: files_app::CHIP_ID + find,
        notification: BN_CLICKED,
        control: chip(find),
    })
    .unwrap();
    // The picker: Back, the search field (empty, named for people) and
    // the people list; the chips and the files leave the view.
    assert!(visible(child(hwnd, files_app::BACK_ID)));
    assert!(!visible(child(hwnd, files_app::FEED_ID)));
    assert!(visible(child(hwnd, files_app::PICKER_ID)));
    assert!(!visible(chip(0)));
    assert_eq!(text(ui.search_window()), "");
    assert_eq!(text(child(hwnd, files_app::PICKER_ID + 1)), "People");
    // People's store, addressable people only, in the stored order.
    assert_eq!(ui.picker_list().list().len(), 2);
    type_text(&mut ui, "zz");
    assert_eq!(ui.picker_list().list().len(), 0);
    // The server tier is appended; Avery is not visible locally, so her
    // server row stays (no hit is lost).
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::People(
            ui.picker_generation(),
            Ok(vec![
                person("p-avery", "Avery Fernsby", "avery@contoso.example"),
                person("p-river", "River\u{202e}Stone", "river@contoso.example"),
                person("p-guest", "Guest Without Address", "not an address"),
            ]),
        ),
    );
    let names: Vec<String> = ui
        .picker_list()
        .list()
        .visible()
        .map(|row| row.primary.clone())
        .collect();
    assert_eq!(names, ["Avery Fernsby", "River\u{fffd}Stone"]);
    // A server row already visible in the local tier is dropped.
    type_text(&mut ui, "morgan");
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::People(
            ui.picker_generation(),
            Ok(vec![
                person("p-morgan", "Morgan Vale", "morgan@contoso.example"),
                person("p-river", "River Stone", "river@contoso.example"),
            ]),
        ),
    );
    assert_eq!(ui.picker_list().list().len(), 2);
    // Picking the server's River selects them like a suggested person;
    // the file search text comes back.
    ui.pick_for_test(1);
    assert!(!visible(child(hwnd, files_app::PICKER_ID)));
    assert!(visible(child(hwnd, files_app::FEED_ID)));
    assert_eq!(
        text(ui.search_window()),
        "plan & co",
        "the file search text"
    );
    let picked = chip(files_app::PICKED_SLOT);
    assert!(visible(picked));
    assert_eq!(
        text(picked),
        "River Stone filter, selected, press to remove"
    );
    assert!(visible(chip(4)), "their activity chips");
    // Esc in an empty picker closes it without a choice.
    ui.handle(Input::Command {
        id: files_app::CHIP_ID + files_app::PICKED_SLOT,
        notification: BN_CLICKED,
        control: picked,
    })
    .unwrap();
    ui.handle(Input::Command {
        id: files_app::CHIP_ID + find,
        notification: BN_CLICKED,
        control: chip(find),
    })
    .unwrap();
    assert!(visible(child(hwnd, files_app::PICKER_ID)));
    assert!(ui.clear_search().unwrap());
    assert!(!visible(child(hwnd, files_app::PICKER_ID)));
    assert_eq!(text(ui.search_window()), "plan & co");
    assert!(!visible(picked), "nothing chosen");
}

/// Clicks "Search for a person" and types `value` into its field.
fn search_people(ui: &mut files_app::FilesUi, hwnd: HWND, value: &str) {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::{BN_CLICKED, EN_CHANGE};
    let find = files_app::CHIP_ID + files_app::FIND_SLOT;
    ui.handle(Input::Command {
        id: find,
        notification: BN_CLICKED,
        control: child(hwnd, find),
    })
    .unwrap();
    let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
    // SAFETY: The search edit is a live child; the text is NUL-terminated.
    unsafe { SetWindowTextW(ui.search_window(), wide.as_ptr()) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
}

fn plain_person(id: &str, name: &str, email: &str) -> companion::people::Person {
    companion::people::Person {
        id: String::from(id),
        name: String::from(name),
        email: String::from(email),
        ..companion::people::Person::default()
    }
}

#[cfg(not(feature = "tester-token"))]
#[test]
fn reopening_refreshes_an_open_directory_search_profile() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-1"), false))),
    );
    let person = plain_person(
        "directory-search-only",
        "Morgan Vale",
        "morgan@contoso.example",
    );
    let id = person.id.clone();
    ui.prepare_stale_profile_for_test(person);
    ui.reopen_for_test();
    assert!(ui.profile_enrichment_pending_for_test(&id));
    assert!(ui.initial_focus_is_back_for_test());
}

#[test]
fn restored_people_view_requires_reconfirmation_and_ignores_older_jobs() {
    use app::{Input, Module};
    use people_app::Which;
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_TIMER;
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    let people =
        companion::people::parse_people(include_bytes!(r"..\..\fixtures\people\demo.json")).unwrap();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Top(Ok(people_net::Loaded {
            fetched: time::utc_now().unwrap(),
            people,
            object: String::from("test-account-1"),
            stored: false,
            changed: false,
        })),
    );

    let profile = plain_person(
        "directory-search-only",
        "Morgan Vale",
        "morgan@contoso.example",
    );
    let profile_id = profile.id.clone();
    ui.prepare_stale_profile_for_test(profile);
    ui.start_profile_for_test(&profile_id);
    assert!(ui.profile_enrichment_pending_for_test(&profile_id));
    assert!(ui.profile_enrichment_recent_for_test(&profile_id));

    let old_account_tag = ui.account_tag();
    ui.require_confirmation_for_test();
    assert_ne!(ui.account_tag(), old_account_tag);
    assert!(
        !ui.profile_enrichment_recent_for_test(&profile_id),
        "the invalidated profile job must not retain its freshness timestamp"
    );
    assert!(
        !ui.profile_enrichment_pending_for_test(&profile_id),
        "the invalidated profile job must not remain in flight"
    );

    people_type(&mut ui, "Morgan");
    ui.start_search_for_test().unwrap();
    ui.start_profile_for_test(&profile_id);
    assert!(!ui.searching_for_test(), "search waits for confirmation");
    assert!(
        !ui.profile_enrichment_pending_for_test(&profile_id),
        "profile enrichment waits for confirmation"
    );

    let id = ui.list(Which::Top).list().row(0).unwrap().id.clone();
    ui.focus_in(Which::Top, &id);
    ui.toggle_focused();
    assert!(
        !ui.favorite_ids().contains(&id),
        "a restored cached row changed favorites"
    );

    ui.receive_for_test(
        old_account_tag,
        people_net::Outcome::Account(Ok((String::from("test-account-2"), false))),
    );
    ui.toggle_focused();
    assert!(
        !ui.favorite_ids().contains(&id),
        "an earlier account check re-enabled actions"
    );

    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-1"), false))),
    );
    assert!(
        ui.profile_enrichment_pending_for_test(&profile_id),
        "profile enrichment resumes after confirmation"
    );
    ui.handle(Input::Message {
        message: WM_TIMER,
        wparam: people_app::SEARCH_TIMER,
        lparam: 0,
    })
    .unwrap();
    assert!(
        ui.searching_for_test(),
        "scheduled search resumes after confirmation"
    );
}

/// A search started in an earlier opening of the person search answers
/// late: it never fills the current search's server tier, even when both
/// were the first text change of their opening.
#[test]
fn a_reopened_person_search_drops_an_earlier_openings_late_answer() {
    use app::Module;
    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    let hwnd = window.0;
    ui.use_live();
    search_people(&mut ui, hwnd, "alice");
    let earlier = ui.picker_generation();
    // Esc clears the text, then closes the person search.
    assert!(ui.clear_search().unwrap());
    assert!(ui.clear_search().unwrap());
    assert!(!visible(child(hwnd, files_app::PICKER_ID)));
    search_people(&mut ui, hwnd, "bob");
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::People(
            earlier,
            Ok(vec![plain_person(
                "p-alice",
                "Alice Ashgrove",
                "alice@contoso.example",
            )]),
        ),
    );
    assert_eq!(ui.picker_list().list().len(), 0, "Alice's late answer");
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::People(
            ui.picker_generation(),
            Ok(vec![plain_person(
                "p-bob",
                "Bob Birchwood",
                "bob@contoso.example",
            )]),
        ),
    );
    let names: Vec<String> = ui
        .picker_list()
        .list()
        .visible()
        .map(|row| row.primary.clone())
        .collect();
    assert_eq!(names, ["Bob Birchwood"]);
}

/// AGENTS.md 5.8: a server row shows when its stored counterpart (same ID)
/// is hidden by the local filter. Its actions use the server's record, not
/// the hidden stored one (which may hold an old link).
#[test]
fn a_server_row_acts_on_the_server_record_not_a_hidden_stored_one() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::EN_CHANGE;
    let _lock = ui_lock();
    let (_window, mut ui) = files_view();
    ui.use_live();
    ui.focus_first_file();
    let id = ui.feed_list().focused().unwrap().id.clone();
    let stored = ui.target_link().unwrap();
    let moved = "https://contoso.sharepoint.com/sites/garden/Moved/Garden%20plan.docx";
    assert_ne!(stored, moved);
    // SAFETY: The search edit is a live child; the text is NUL-terminated.
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("zzz")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    assert_eq!(ui.feed_list().list().len(), 0, "the stored row is hidden");
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Search(
            ui.query_generation(),
            Ok(files_net::Found {
                files: vec![companion::files::File {
                    id,
                    name: String::from("Garden plan.docx"),
                    link: Some(companion::url::AllowedUrl::new(moved).unwrap()),
                    ..companion::files::File::default()
                }],
                partial: false,
                hit_count: 1,
                address: None,
                correction: None,
            }),
        ),
    );
    assert_eq!(ui.feed_list().list().len(), 1, "the server row");
    ui.focus_first_file();
    assert_eq!(ui.target_link().as_deref(), Some(moved), "the focused row");
    ui.open_details().unwrap();
    assert_eq!(ui.target_link().as_deref(), Some(moved), "the details view");
}

#[test]
fn files_search_reports_pending_completion_and_superseded_queries() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EN_CHANGE, WM_TIMER};

    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    ui.use_live();
    confirm_files(&mut ui);
    ui.intercept_searches_for_test();
    let change = |ui: &mut files_app::FilesUi, query: &str| {
        let wide: Vec<u16> = query.encode_utf16().chain([0]).collect();
        unsafe { SetWindowTextW(ui.search_window(), wide.as_ptr()) };
        ui.handle(Input::Command {
            id: files_app::SEARCH_ID,
            notification: EN_CHANGE,
            control: ui.search_window(),
        })
        .unwrap();
    };
    let empty = || files_net::Found {
        files: Vec::new(),
        partial: false,
        hit_count: 0,
        address: None,
        correction: None,
    };

    change(&mut ui, "unlikely-search-one");
    let old = ui.query_generation();
    assert_eq!(ui.status(), "Searching all files...");
    assert!(text(child(window.0, files_app::STATUS_ID)).contains("Searching all files"));
    assert!(!ui.empty_matches_for_test());
    ui.handle(Input::Message {
        message: WM_TIMER,
        wparam: files_app::SEARCH_TIMER,
        lparam: 0,
    })
    .unwrap();
    assert!(ui.intercepted_searches_for_test().is_empty());
    ui.start_search_for_test().unwrap();
    assert_eq!(ui.status(), "Searching all files...");

    change(&mut ui, "unlikely-search-two");
    let current = ui.query_generation();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Search(old, Ok(empty())),
    );
    assert_eq!(ui.status(), "Searching all files...");
    assert!(!ui.empty_matches_for_test());
    ui.start_search_for_test().unwrap();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Search(current, Ok(empty())),
    );
    assert_eq!(ui.status(), "No files match");
    assert_eq!(
        text(child(window.0, files_app::STATUS_ID)),
        "No files match"
    );
    assert!(ui.empty_matches_for_test());
    ui.handle(Input::Message {
        message: WM_TIMER,
        wparam: files_app::SEARCH_TIMER,
        lparam: 0,
    })
    .unwrap();
    assert_eq!(ui.intercepted_searches_for_test(), &[0, 0]);

    change(&mut ui, "unlikely-search-three");
    let stale = ui.query_generation();
    change(&mut ui, "");
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Search(stale, Ok(empty())),
    );
    assert!(!ui.status().contains("Searching"));
    change(&mut ui, "   ");
    assert!(
        !ui.status().contains("Searching"),
        "below the remote threshold"
    );
    change(&mut ui, "unlikely-search-four");
    let generation = ui.query_generation();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Search(
            generation,
            Ok(files_net::Found {
                partial: true,
                hit_count: 25,
                ..empty()
            }),
        ),
    );
    assert!(ui.status().contains("Partial"));
    assert!(!ui.empty_matches_for_test());
}

#[test]
fn files_search_preserves_action_feedback_during_debounce_and_request() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::{BN_CLICKED, EN_CHANGE};
    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    ui.use_live();
    confirm_files(&mut ui);
    ui.intercept_searches_for_test();
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("garden")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    ui.focus_first_file();
    ui.open_details().unwrap();
    assert!(ui.status().starts_with("Details: Garden plan"));
    assert!(ui.status().contains("Searching all files"));
    assert_eq!(text(child(window.0, files_app::STATUS_ID)), ui.status());

    ui.start_search_for_test().unwrap();
    assert!(ui.status().starts_with("Details: Garden plan"));
    assert!(ui.status().contains("Searching all files"));
    {
        let _held = HeldClipboard::new();
        ui.handle(Input::Command {
            id: files_app::ACTION_ID,
            notification: BN_CLICKED,
            control: child(window.0, files_app::ACTION_ID),
        })
        .unwrap();
        assert!(ui.status().starts_with("Couldn't copy the link"));
        assert!(ui.status().contains("Searching all files"));
        assert_eq!(text(child(window.0, files_app::STATUS_ID)), ui.status());
    }
    ui.close_details().unwrap();
    assert_eq!(ui.status(), "Searching all files...");
    let spoken = text(child(window.0, files_app::STATUS_ID));
    assert!(spoken.starts_with("4 files"), "{spoken}");
    assert!(spoken.contains("Searching all files"));
}

#[test]
fn empty_fixture_search_keeps_sample_disclosure() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::EN_CHANGE;
    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("unlikely-search")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    assert!(ui.empty_matches_for_test());
    assert_eq!(ui.status(), "Sample data, no account \u{b7} 0 files");
    assert_eq!(text(child(window.0, files_app::STATUS_ID)), ui.status());
}

#[test]
fn files_search_empty_result_supersedes_feed_failure_only_for_the_query() {
    use app::{Input, Module};
    use companion::graph::Cause;
    use windows_sys::Win32::UI::WindowsAndMessaging::EN_CHANGE;
    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    ui.use_live();
    confirm_files(&mut ui);
    ui.intercept_searches_for_test();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Feed(Err(Cause::Malformed)),
    );
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("unlikely-search")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    ui.start_search_for_test().unwrap();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Search(
            ui.query_generation(),
            Ok(files_net::Found {
                files: Vec::new(),
                partial: false,
                hit_count: 0,
                address: None,
                correction: None,
            }),
        ),
    );
    assert_eq!(ui.status(), "No files match");
    assert_eq!(
        text(child(window.0, files_app::STATUS_ID)),
        "No files match"
    );
    assert!(ui.empty_matches_for_test());
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    assert!(ui.status().contains("Couldn't refresh"));
}

#[test]
fn files_search_debounce_resumes_on_reopen() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EN_CHANGE, SW_MINIMIZE, SW_RESTORE, ShowWindow,
    };
    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    ui.use_live();
    confirm_files(&mut ui);
    ui.intercept_searches_for_test();
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("unlikely-search")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    unsafe { ShowWindow(window.0, SW_MINIMIZE) };
    files_app::FilesUi::suspend(window.0);
    assert!(!ui.status().contains("Searching"));
    unsafe { ShowWindow(window.0, SW_RESTORE) };
    ui.reopen().unwrap();
    assert_eq!(ui.status(), "Searching all files...");
    assert!(text(child(window.0, files_app::STATUS_ID)).contains("Searching all files"));
    ui.start_search_for_test().unwrap();
    assert_eq!(ui.intercepted_searches_for_test(), &[0]);
}

#[test]
fn files_search_failure_and_pause_are_not_empty_results() {
    use app::{Input, Module};
    use companion::graph::Cause;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EN_CHANGE, SW_MINIMIZE, SW_RESTORE, ShowWindow,
    };

    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    ui.use_live();
    confirm_files(&mut ui);
    ui.intercept_searches_for_test();
    for cause in [
        Cause::Malformed,
        Cause::Http(429),
        Cause::Transport(companion::graph::Stage::Connect, 12029),
    ] {
        unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("unlikely-search")) };
        ui.handle(Input::Command {
            id: files_app::SEARCH_ID,
            notification: EN_CHANGE,
            control: ui.search_window(),
        })
        .unwrap();
        ui.start_search_for_test().unwrap();
        ui.receive_for_test(
            ui.account_tag(),
            files_net::Outcome::Search(ui.query_generation(), Err(cause)),
        );
        assert!(ui.status().contains("Couldn't search all files"));
        assert!(text(child(window.0, files_app::STATUS_ID)).contains("Couldn't search all files"));
        assert!(!ui.empty_matches_for_test());
    }

    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    ui.start_search_for_test().unwrap();
    unsafe { ShowWindow(window.0, SW_MINIMIZE) };
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::PausedSearch(ui.query_generation(), 0),
    );
    assert!(ui.status().contains("Search paused"));
    assert!(!ui.empty_matches_for_test());
    unsafe { ShowWindow(window.0, SW_RESTORE) };
    ui.retry_for_test(1);
    ui.handle(Input::Message {
        message: windows_sys::Win32::UI::WindowsAndMessaging::WM_TIMER,
        wparam: app::RETRY_TIMER,
        lparam: 0,
    })
    .unwrap();
    assert_eq!(ui.status(), "Searching all files...");
    assert!(text(child(window.0, files_app::STATUS_ID)).contains("Searching all files"));
}

#[test]
fn files_type_chip_alone_schedules_and_starts_a_server_search() {
    use app::{Input, Module};
    use companion::files::Chip;
    use windows_sys::Win32::UI::WindowsAndMessaging::{BN_CLICKED, WM_TIMER};

    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    ui.use_live();
    confirm_files(&mut ui);
    ui.intercept_searches_for_test();
    ui.set_kind(Some(Chip::Word)).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(750));
    let mut message = MSG::default();
    let mut search_timer = false;
    // SAFETY: The test thread owns this window and the message buffer.
    while unsafe { PeekMessageW(&raw mut message, window.0, WM_TIMER, WM_TIMER, PM_REMOVE) } != 0 {
        search_timer |= message.wParam == files_app::SEARCH_TIMER;
    }
    assert!(search_timer, "a type-only filter schedules a server search");
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: BN_CLICKED,
        control: ui.search_window(),
    })
    .unwrap();
    assert_eq!(ui.intercepted_searches_for_test(), &[0]);
}

#[test]
fn files_discloses_a_search_spelling_correction() {
    let _lock = ui_lock();
    let (_window, mut ui) = files_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Search(
            ui.query_generation(),
            Ok(files_net::Found {
                files: Vec::new(),
                partial: false,
                hit_count: 0,
                address: None,
                correction: Some(String::from("account")),
            }),
        ),
    );
    assert_eq!(ui.status(), "Showing results for account");
}

#[test]
#[expect(clippy::too_many_lines, reason = "The search and its successive pages")]
fn files_pages_typed_searches_and_discards_stale_pages() {
    use app::{Input, Module};
    use companion::files::File;
    use companion::graph::Cause;
    use windows_sys::Win32::UI::Controls::{LVN_KEYDOWN, NMHDR, NMLVKEYDOWN};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_DOWN;
    use windows_sys::Win32::UI::WindowsAndMessaging::EN_CHANGE;

    let _lock = ui_lock();
    let (_window, mut ui) = files_view();
    ui.use_live();
    confirm_files(&mut ui);
    ui.intercept_searches_for_test();
    let type_query = |ui: &mut files_app::FilesUi, query: &str| {
        let wide: Vec<u16> = query.encode_utf16().chain([0]).collect();
        // SAFETY: The control is live and `wide` is NUL-terminated.
        unsafe { SetWindowTextW(ui.search_window(), wide.as_ptr()) };
        ui.handle(Input::Command {
            id: files_app::SEARCH_ID,
            notification: EN_CHANGE,
            control: ui.search_window(),
        })
        .unwrap();
    };
    let files = |from: usize, to: usize| {
        (from..to)
            .map(|index| File {
                id: format!("page-{index}"),
                name: format!("pagetest-{index}.docx"),
                ..File::default()
            })
            .collect::<Vec<_>>()
    };
    let found = |files, partial, hit_count| files_net::Found {
        files,
        partial,
        hit_count,
        address: None,
        correction: None,
    };
    type_query(&mut ui, "pagetest");
    let generation = ui.query_generation();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Search(generation, Ok(found(files(0, 25), true, 25))),
    );
    assert_eq!(ui.feed_list().list().len(), 25);
    assert_eq!(ui.next_page_for_test(), None, "not at the bottom");
    ui.scroll_feed_for_test(i32::MAX);
    assert_eq!(ui.next_page_for_test(), Some(25));
    ui.handle(Input::Scroll(68)).unwrap();
    ui.handle(Input::Scroll(68)).unwrap();
    assert_eq!(
        ui.intercepted_searches_for_test(),
        &[25],
        "only one page in flight"
    );

    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::SearchPage(generation, 25, Err(Cause::Malformed)),
    );
    assert_eq!(ui.feed_list().list().len(), 25, "failure retains rows");
    assert!(ui.status().contains("Couldn't load more files"));
    assert_eq!(
        ui.next_page_for_test(),
        Some(25),
        "same page can be retried"
    );
    ui.focus_file_for_test(24);
    let key = NMLVKEYDOWN {
        hdr: NMHDR {
            hwndFrom: ui.feed_list().view(),
            idFrom: files_app::FEED_ID,
            code: LVN_KEYDOWN,
        },
        wVKey: VK_DOWN,
        flags: 0,
    };
    ui.handle(Input::Notify(&raw const key.hdr)).unwrap();
    assert_eq!(ui.intercepted_searches_for_test(), &[25, 25]);

    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::SearchPage(generation, 25, Ok(found(files(24, 49), true, 25))),
    );
    assert_eq!(
        ui.feed_list().list().len(),
        49,
        "cross-page duplicate removed"
    );
    assert_eq!(ui.next_page_for_test(), None, "not at the new bottom");
    ui.scroll_feed_for_test(i32::MAX);
    assert_eq!(ui.next_page_for_test(), Some(50), "offset uses raw hits");
    ui.handle(Input::Scroll(68)).unwrap();
    assert_eq!(ui.intercepted_searches_for_test(), &[25, 25, 50]);
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::SearchPage(generation, 50, Ok(found(files(49, 52), false, 3))),
    );
    assert_eq!(ui.feed_list().list().len(), 52);
    ui.scroll_feed_for_test(i32::MAX);
    assert_eq!(
        ui.next_page_for_test(),
        None,
        "Graph reports no further page"
    );

    type_query(&mut ui, "another-query");
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::SearchPage(generation, 50, Ok(found(files(52, 53), false, 1))),
    );
    assert_eq!(
        ui.feed_list().list().len(),
        0,
        "old pages cannot replace the new query"
    );
    let generation = ui.query_generation();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Search(generation, Ok(found(files(0, 1), true, 1))),
    );
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::SearchPage(generation, 1, Ok(found(Vec::new(), true, 0))),
    );
    assert!(ui.status().contains("invalid Graph page"));
    assert_eq!(ui.feed_list().list().len(), 1);
    assert_eq!(ui.next_page_for_test(), None, "an empty page cannot loop");
}

/// A person chosen from the server tier is used as Graph returned them:
/// not a hidden stored record with the same ID, and a suggested chip with
/// the same ID takes the chosen name and address.
#[test]
fn a_chosen_server_person_replaces_stale_stored_details() {
    let _lock = ui_lock();
    {
        let (window, mut ui) = files_view();
        let hwnd = window.0;
        ui.use_live();
        ui.set_known_for_test(vec![plain_person(
            "p-avery",
            "Avery Fernsby",
            "avery@old.example",
        )]);
        search_people(&mut ui, hwnd, "zz");
        ui.receive_for_test(
            ui.account_tag(),
            files_net::Outcome::People(
                ui.picker_generation(),
                Ok(vec![plain_person(
                    "p-avery",
                    "Avery Fernsby",
                    "avery@new.example",
                )]),
            ),
        );
        assert_eq!(ui.picker_list().list().len(), 1, "the server row");
        ui.pick_for_test(0);
        assert_eq!(ui.person_address().as_deref(), Some("avery@new.example"));
    }
    let (window, mut ui) = files_view();
    let hwnd = window.0;
    ui.use_live();
    ui.set_people_for_test(&[plain_person(
        "p-briar",
        "Briar Quillon",
        "briar@old.example",
    )]);
    ui.set_known_for_test(Vec::new());
    search_people(&mut ui, hwnd, "zz");
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::People(
            ui.picker_generation(),
            Ok(vec![plain_person(
                "p-briar",
                "Briar\u{202e}Renamed",
                "Briar@New.example",
            )]),
        ),
    );
    ui.pick_for_test(0);
    assert_eq!(ui.person_address().as_deref(), Some("briar@new.example"));
    assert_eq!(
        text(child(hwnd, files_app::CHIP_ID + 2)),
        "Briar\u{fffd}Renamed filter, selected, press to remove"
    );
}

/// AGENTS.md 5.3: Files decides at launch which account it draws for, then
/// reads that account's datasets; another app may confirm another account
/// in between. Each read checks ownership under the store mutex, so the
/// other account's files and people are never read for this view.
#[test]
fn files_read_datasets_only_while_the_store_belongs_to_the_drawn_account() {
    use companion::cache::File as StoreFile;
    let store = TestStore::new("files-owner");
    let wide = store.wide();
    let (drawn, other) = ("test-account-a", "test-account-b");
    let position = companion::sync::DatasetSync::default();
    // Another app confirmed the other account and wrote its datasets.
    cache::confirm(&wide, other, || true).unwrap().unwrap();
    let files = companion::files::encode_files(&sample_files());
    assert!(cache::store_dataset(&wide, other, StoreFile::Files, &files, &position).unwrap());
    let people = companion::people::encode_people(&[plain_person(
        "p-avery",
        "Avery Fernsby",
        "avery@contoso.example",
    )]);
    assert!(cache::store_dataset(&wide, other, StoreFile::People, &people, &position).unwrap());
    let (feed, (suggested, known)) = files_app::stored(&wide, drawn);
    assert!(feed.files.is_empty(), "the other account's files");
    assert!(
        suggested.is_empty() && known.is_empty(),
        "the other account's people"
    );
    // The owning account's view reads them.
    let (feed, (suggested, known)) = files_app::stored(&wide, other);
    assert!(!feed.files.is_empty());
    assert_eq!((suggested.len(), known.len()), (1, 1));
}
