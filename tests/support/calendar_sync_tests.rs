use super::{cache, calendar_ui, child, events, live, live_calendar, ui_lock};
use companion::calendar::{self, Calendar, Date, DateTime, PageLink, Source};
use companion::graph::Cause;
use companion::sync::{self, CalendarSync, Stop};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

const OWNER: &str = "00000000-0000-4000-8000-000000000130";
const ZONE: &str = "Synthetic Local Time";
const START: &str = "/v1.0/me/calendarView/delta?startDateTime=2026-11-09T00:00:00Z";
const NEXT: &str = "/v1.0/me/calendarView/delta?$skiptoken=synthetic-next";
const DELTA: &str = "/v1.0/me/calendarView/delta?$deltatoken=synthetic-complete";

struct TestStore(PathBuf);

impl TestStore {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("opencompanion-sync-{}-{name}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn wide(&self) -> Vec<u16> {
        self.0.as_os_str().encode_wide().collect()
    }
}

impl Drop for TestStore {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!("Cannot remove synthetic Calendar store: {error}");
        }
    }
}

fn at(text: &str) -> DateTime {
    DateTime::parse(text).unwrap()
}

fn monday() -> Date {
    Date::new(2026, 11, 9).unwrap()
}

fn empty() -> Calendar {
    Calendar {
        events: Vec::new(),
        cached_at: None,
        first_page_only: false,
        response_schema: true,
        categories_complete: true,
    }
}

fn item(id: &str, start: &str, end: &str, kind: &str) -> String {
    format!(
        r#"{{"id":"{id}","subject":"Synthetic {id}","type":"{kind}","isAllDay":false,"isCancelled":false,"start":{{"dateTime":"{start}","timeZone":"UTC"}},"end":{{"dateTime":"{end}","timeZone":"UTC"}}}}"#
    )
}

fn occurrences() -> Vec<String> {
    vec![
        item(
            "overnight",
            "2026-11-09T23:00:00",
            "2026-11-10T01:00:00",
            "occurrence",
        ),
        item(
            "noon",
            "2026-11-10T12:00:00",
            "2026-11-10T12:30:00",
            "occurrence",
        ),
        item(
            "exception",
            "2026-11-10T14:00:00",
            "2026-11-10T14:30:00",
            "exception",
        ),
    ]
}

fn delta(items: &[String], next: bool) -> String {
    let (name, path) = if next {
        ("nextLink", NEXT)
    } else {
        ("deltaLink", DELTA)
    };
    format!(
        r#"{{"value":[{}],"@odata.{name}":"https://graph.microsoft.com{path}"}}"#,
        items.join(",")
    )
}

fn view() -> Vec<String> {
    let items = occurrences();
    vec![
        format!(
            r#"{{"value":[{}],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/calendarView?$skiptoken=synthetic-view"}}"#,
            items[0]
        ),
        format!(r#"{{"value":[{},{}]}}"#, items[1], items[2]),
    ]
}

fn run(
    wide: &[u16],
    first: &str,
    pages: &[(&str, String)],
    snapshot: Result<&[String], Cause>,
    requests: &mut usize,
) -> Result<Calendar, Stop<cache::Interrupt<Cause>>> {
    run_with_times(
        wide,
        first,
        pages,
        snapshot,
        requests,
        &calendar::from_utc(Some),
    )
}

fn run_with_times(
    wide: &[u16],
    first: &str,
    pages: &[(&str, String)],
    snapshot: Result<&[String], Cause>,
    requests: &mut usize,
    times: &calendar::TimeReader<'_>,
) -> Result<Calendar, Stop<cache::Interrupt<Cause>>> {
    let owned = cache::Owned {
        directory: wide,
        object: OWNER,
    };
    let (position, saved, staged) = cache::round_snapshot(owned, times).unwrap();
    let mut dataset = if first == START {
        empty()
    } else {
        saved.unwrap().unwrap()
    };
    let mut round = cache::StoreRound::new(
        Some(owned),
        position,
        monday(),
        ZONE,
        (at("2026-11-10T08:00:00"), at("2026-11-10T08:00:00")),
        || Some(at("2026-11-10T08:01:00")),
        (
            |path: &str| {
                let body = &pages
                    .iter()
                    .find(|(candidate, _)| *candidate == path)
                    .ok_or(Cause::Http(503))?
                    .1;
                calendar::parse_delta(body.as_bytes(), times).map_err(|_| Cause::Malformed)
            },
            |_: &Calendar| {
                let pages = snapshot?;
                let mut index = 0;
                live::range_for_test(
                    at("2026-11-09T00:00:00"),
                    at("2026-11-30T00:00:00"),
                    250,
                    times,
                    |path| {
                        *requests += 1;
                        if index == 0 {
                            assert!(path.contains("startDateTime=2026-11-09T00:00:00Z"));
                            assert!(path.contains("endDateTime=2026-11-30T00:00:00Z"));
                        } else {
                            assert_eq!(path, "/v1.0/me/calendarView?$skiptoken=synthetic-view");
                        }
                        let page = pages.get(index).ok_or(Cause::Http(503))?;
                        index += 1;
                        Ok(page.as_bytes().to_vec())
                    },
                )
            },
        ),
    );
    if first == START || staged {
        round.begin_new_round();
    }
    sync::run(&mut round, &mut dataset, first.to_string())?;
    Ok(dataset)
}

#[test]
fn repair_skips_undisplayable_events_and_commits_the_valid_snapshot() {
    let _lock = ui_lock();
    let directory = TestStore::new("repair-invalid-range");
    let wide = directory.wide();
    cache::confirm(&wide, OWNER, || true).unwrap().unwrap();
    let valid = item(
        "valid",
        "2026-11-10T12:00:00",
        "2026-11-10T12:30:00",
        "occurrence",
    );
    let invalid = item(
        "zero-duration",
        "2026-11-10T13:00:00",
        "2026-11-10T13:00:00",
        "singleInstance",
    );
    let snapshot = [format!(r#"{{"value":[{invalid},{valid}]}}"#)];
    let partial = delta(
        &[r#"{"id":"valid","type":"occurrence"}"#.to_string()],
        false,
    );
    let mut requests = 0;
    let repaired = run(
        &wide,
        START,
        &[(START, partial)],
        Ok(&snapshot),
        &mut requests,
    )
    .unwrap();
    assert_eq!(requests, 1);
    assert_eq!(repaired.events.len(), 1);
    assert_eq!(repaired.events[0].id, "valid");
    assert_eq!(read(&wide).events, repaired.events);
    assert_eq!(
        cache::peek_sync(&wide).calendar.link,
        Some(PageLink::Delta(DELTA.to_string()))
    );
}

#[test]
fn pending_repair_survives_a_full_dataset_and_resumes_before_commit() {
    let _lock = ui_lock();
    let directory = TestStore::new("repair-full-dataset");
    let wide = directory.wide();
    cache::confirm(&wide, OWNER, || true).unwrap().unwrap();
    let mut full = empty();
    for batch in 0..4 {
        let records: Vec<_> = (0..250)
            .map(|index| {
                item(
                    &format!("old-{}", batch * 250 + index),
                    "2026-11-10T09:00:00",
                    "2026-11-10T09:30:00",
                    "occurrence",
                )
            })
            .collect();
        let page = format!(r#"{{"value":[{}]}}"#, records.join(","));
        let page = calendar::parse_view_page(page.as_bytes(), &calendar::from_utc(Some))
            .unwrap()
            .0;
        full.append_page(page).unwrap();
    }
    cache::write_calendar(
        &wide,
        companion::cache::File::Calendar,
        &full,
        at("2026-11-10T08:00:00"),
    )
    .unwrap();
    cache::update_sync(&wide, |state| {
        state.calendar = CalendarSync {
            window: Some(monday()),
            zone: ZONE.to_string(),
            synced: Some(at("2026-11-10T08:00:00")),
            link: Some(PageLink::Delta(DELTA.to_string())),
        };
        let mut generation = vec![2, 0, 255, 0];
        generation.extend_from_slice(&0_u64.to_le_bytes());
        assert!(state.set_section("calgen", generation));
    })
    .unwrap();
    let first = delta(
        &[
            r#"{"id":"old-0","type":"occurrence"}"#.to_string(),
            occurrences()[1].clone(),
        ],
        true,
    );
    let mut requests = 0;
    assert!(matches!(
        run(&wide, DELTA, &[(DELTA, first)], Ok(&view()), &mut requests),
        Err(Stop::Io(cache::Interrupt::Fetch(Cause::Http(503))))
    ));
    assert_eq!(read(&wide).events.len(), 1_000);
    assert_eq!(
        cache::peek_sync(&wide).calendar.link,
        Some(PageLink::Next(NEXT.to_string()))
    );
    let last = delta(&[r#"{"id":"old-0","@removed":{}}"#.to_string()], false);
    let repaired = run(&wide, NEXT, &[(NEXT, last)], Ok(&view()), &mut requests).unwrap();
    assert_occurrences(&repaired);
    assert_occurrences(&read(&wide));
    assert_eq!(requests, 2);
}

#[test]
fn full_view_repair_preserves_a_utc_noon_occurrence_in_a_busy_window() {
    let _lock = ui_lock();
    let directory = TestStore::new("utc-window");
    let wide = directory.wide();
    cache::confirm(&wide, OWNER, || true).unwrap().unwrap();
    let times = calendar::from_utc(|utc| DateTime::from_seconds(utc.seconds() + 3600));
    let mut records = vec![
        item(
            "overnight",
            "2026-11-09T22:00:00",
            "2026-11-10T00:00:00",
            "occurrence",
        ),
        item(
            "noon",
            "2026-11-10T11:00:00",
            "2026-11-10T11:30:00",
            "occurrence",
        )
        .replace(
            r#""type":"occurrence""#,
            r#""type":"occurrence","showAs":"busy""#,
        ),
    ];
    for hour in 13..18 {
        records.push(item(
            &format!("later-{hour}"),
            &format!("2026-11-10T{hour:02}:00:00"),
            &format!("2026-11-10T{hour:02}:30:00"),
            "singleInstance",
        ));
    }
    for index in 0..180 {
        records.push(item(
            &format!("other-day-{index}"),
            "2026-11-11T09:00:00",
            "2026-11-11T09:30:00",
            "singleInstance",
        ));
    }
    let snapshot = [format!(r#"{{"value":[{}]}}"#, records.join(","))];
    let mut requests = 0;
    let uncertain = delta(&[r#"{"id":"noon","type":"occurrence"}"#.to_string()], false);
    let repaired = run_with_times(
        &wide,
        START,
        &[(START, uncertain)],
        Ok(&snapshot),
        &mut requests,
        &times,
    )
    .unwrap();
    assert_eq!(requests, 1, "the full snapshot fits one bounded view page");
    assert_eq!(repaired.events.len(), 187);
    let stored = cache::read_calendar_owned(&wide, OWNER, &times, Source::Store)
        .unwrap()
        .unwrap();
    assert_eq!(stored.events, repaired.events);
    let today = monday().next().unwrap();
    let day: Vec<_> = stored.events_on(today).collect();
    assert_eq!(day.len(), 7);
    assert_eq!(day[1].id, "noon");
    assert!(day[1].recurring);
    assert!(!day[1].all_day);
    assert!(!day[1].cancelled);
    assert_eq!(day[1].availability, calendar::Availability::Busy);
    assert_eq!((day[1].utc_start.hour, day[1].start.hour), (11, 12));
    let indices: Vec<_> = stored
        .events
        .iter()
        .enumerate()
        .filter_map(|(index, event)| event.occurs_on(today).then_some(index))
        .take(calendar::MAX_EVENTS)
        .collect();
    let placements = companion::calendar_grid::arrange(today, &stored.events, &indices).unwrap();
    let noon = placements
        .iter()
        .find(|place| stored.events[place.event].id == "noon")
        .unwrap();
    assert_eq!((noon.start, noon.end), (720, 750));
}

fn read(wide: &[u16]) -> Calendar {
    cache::read_calendar_owned(wide, OWNER, &calendar::from_utc(Some), Source::Store)
        .unwrap()
        .unwrap()
}

fn assert_occurrences(calendar: &Calendar) {
    let today = monday().next().unwrap();
    let events: Vec<_> = calendar.events_on(today).collect();
    assert_eq!(
        events
            .iter()
            .map(|event| event.id.as_str())
            .collect::<Vec<_>>(),
        ["overnight", "noon", "exception"]
    );
    assert!(events.iter().all(|event| event.recurring));
    assert_eq!(events[2].start.hour, 14, "the exception moved");
    let indices: Vec<_> = (0..calendar.events.len()).collect();
    let placements = companion::calendar_grid::arrange(today, &calendar.events, &indices).unwrap();
    let noon = placements
        .iter()
        .find(|place| calendar.events[place.event].id == "noon")
        .unwrap();
    assert_eq!((noon.start, noon.end), (720, 750));
    let overnight = placements
        .iter()
        .find(|place| calendar.events[place.event].id == "overnight")
        .unwrap();
    assert_eq!((overnight.start, overnight.end), (0, 60));
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One persisted repair from interruption through the day UI"
)]
fn uncertain_calendar_round_repairs_occurrences_across_resume_store_and_day_view() {
    let _lock = ui_lock();
    let directory = TestStore::new("repair");
    let wide = directory.wide();
    cache::confirm(&wide, OWNER, || true).unwrap().unwrap();
    let snapshot = view();
    let mut initial = occurrences();
    initial[2] = item(
        "exception",
        "2026-11-10T15:00:00",
        "2026-11-10T15:30:00",
        "exception",
    );
    initial.push(item(
        "removed",
        "2026-11-10T16:00:00",
        "2026-11-10T16:30:00",
        "occurrence",
    ));
    let mut requests = 0;
    run(
        &wide,
        START,
        &[(START, delta(&initial, false))],
        Err(Cause::Local),
        &mut requests,
    )
    .unwrap();
    assert_eq!(requests, 0, "a complete new delta needs no full view");
    let original = read(&wide);
    let before = cache::peek_sync(&wide).calendar;
    let partial = delta(
        &[
            r#"{"id":"noon","type":"occurrence","subject":"Synthetic changed"}"#.to_string(),
            item(
                "master",
                "2020-01-01T12:00:00",
                "2020-01-01T12:30:00",
                "seriesMaster",
            ),
        ],
        true,
    );
    assert!(matches!(
        run(
            &wide,
            DELTA,
            &[(DELTA, partial)],
            Ok(&snapshot),
            &mut requests
        ),
        Err(Stop::Io(cache::Interrupt::Fetch(Cause::Http(503))))
    ));
    assert_eq!(read(&wide), original);
    assert_eq!(
        cache::peek_sync(&wide).calendar.link,
        Some(PageLink::Next(NEXT.to_string()))
    );
    assert_eq!(cache::peek_sync(&wide).calendar.synced, before.synced);

    let last = delta(
        &[
            item(
                "exception",
                "2026-11-10T14:00:00",
                "2026-11-10T14:30:00",
                "exception",
            ),
            r#"{"id":"removed","@removed":{"reason":"deleted"}}"#.to_string(),
        ],
        false,
    );
    assert!(matches!(
        run(
            &wide,
            NEXT,
            &[(NEXT, last.clone())],
            Err(Cause::Http(429)),
            &mut requests
        ),
        Err(Stop::Io(cache::Interrupt::Fetch(Cause::Http(429))))
    ));
    assert_eq!(
        cache::peek_sync(&wide).calendar.link,
        Some(PageLink::Next(NEXT.to_string()))
    );
    assert_eq!(read(&wide), original);

    assert!(matches!(
        run(
            &wide,
            NEXT,
            &[(NEXT, last.clone())],
            Ok(&snapshot[..1]),
            &mut requests
        ),
        Err(Stop::Io(cache::Interrupt::Fetch(Cause::Http(503))))
    ));
    assert_eq!(
        requests, 2,
        "a failed full-view continuation is not committed"
    );
    assert_eq!(read(&wide), original);
    assert_eq!(
        cache::peek_sync(&wide).calendar.link,
        Some(PageLink::Next(NEXT.to_string()))
    );

    // The full view, not an earlier page's incomplete shape, decides the result.
    let repaired = run(&wide, NEXT, &[(NEXT, last)], Ok(&snapshot), &mut requests).unwrap();
    assert_eq!(
        requests, 4,
        "only the successful repair added its two view pages"
    );
    assert_occurrences(&repaired);
    assert_occurrences(&read(&wide));
    run(
        &wide,
        DELTA,
        &[(DELTA, delta(&[], false))],
        Err(Cause::Local),
        &mut requests,
    )
    .unwrap();
    assert_eq!(requests, 4, "normal complete deltas add no view request");
    assert_occurrences(&read(&wide));

    // A forced full delta rebuild starts empty and follows all pages.
    let items = occurrences();
    run(
        &wide,
        START,
        &[
            (START, delta(&items[..1], true)),
            (NEXT, delta(&items[1..], false)),
        ],
        Err(Cause::Local),
        &mut requests,
    )
    .unwrap();
    let stored = read(&wide);
    assert_occurrences(&stored);
    assert_eq!(requests, 4);
    eprintln!(
        "Synthetic successful repair: 2 view requests, {} response bytes; normal rounds: 0 extra requests",
        snapshot.iter().map(String::len).sum::<usize>()
    );

    let (window, mut ui) = live_calendar(724);
    ui.receive(
        ui.account_tag(),
        live::Outcome::Refresh(Ok(live::Agenda {
            calendar: stored,
            cached: false,
            note: live::Note::Stored,
            object: OWNER.to_string(),
        })),
    )
    .unwrap();
    let labels = events(child(window.0, calendar_ui::GRID_ID));
    assert!(labels.iter().any(|label| label.contains("Synthetic noon")));
    assert!(
        labels
            .iter()
            .any(|label| label.contains("Synthetic overnight"))
    );
}

#[test]
fn a_legacy_completed_delta_repairs_a_previously_committed_gap_once() {
    let _lock = ui_lock();
    for version_one in [false, true] {
        let directory = TestStore::new(if version_one { "version-one" } else { "legacy" });
        let wide = directory.wide();
        cache::confirm(&wide, OWNER, || true).unwrap().unwrap();
        let missing = calendar::parse_view_page(
            format!(r#"{{"value":[{}]}}"#, occurrences()[0]).as_bytes(),
            &calendar::from_utc(Some),
        )
        .unwrap()
        .0;
        cache::write_calendar(
            &wide,
            companion::cache::File::Calendar,
            &missing,
            at("2026-11-10T08:00:00"),
        )
        .unwrap();
        cache::update_sync(&wide, |state| {
            state.calendar = CalendarSync {
                window: Some(monday()),
                zone: ZONE.to_string(),
                synced: Some(at("2026-11-10T08:00:00")),
                link: Some(PageLink::Delta(DELTA.to_string())),
            };
            if version_one {
                let mut generation = vec![1, 0, 255];
                generation.extend_from_slice(&0_u64.to_le_bytes());
                assert!(state.set_section("calgen", generation));
            }
        })
        .unwrap();
        let mut requests = 0;
        run(
            &wide,
            DELTA,
            &[(DELTA, delta(&[], false))],
            Ok(&view()),
            &mut requests,
        )
        .unwrap();
        assert_eq!(requests, 2);
        assert_occurrences(&read(&wide));
        run(
            &wide,
            DELTA,
            &[(DELTA, delta(&[], false))],
            Err(Cause::Local),
            &mut requests,
        )
        .unwrap();
        assert_eq!(requests, 2);
    }
}
