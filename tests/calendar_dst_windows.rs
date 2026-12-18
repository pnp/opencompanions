#![allow(unsafe_code)]
//! Calendar correctness (R09) for Europe/Oslo ("W. Europe Standard Time"):
//! daylight-saving transitions on the last Sundays of March and October,
//! local midnights, all-day events, recurring series with moved, cancelled
//! and removed occurrences, and a time zone change between launches. Graph
//! returns UTC; Windows converts each instant to local wall time with the
//! rules of its own date, and every duration, overlap, emptiness and "now"
//! decision uses the UTC instants. Synthetic data only.
//!
//! An interrupted multi-page delta round resuming from its stored next link
//! is covered by `an_interrupted_round_resumes_from_its_stored_next_link`
//! in `tests/cache_windows.rs`.

extern crate alloc;

#[allow(dead_code)]
#[path = r"..\src\ffi\utf.rs"]
mod utf;

#[allow(dead_code)]
#[path = r"..\src\ffi\time.rs"]
mod time;

use companion::calendar::{
    Calendar, Change, Date, DateTime, Error, PageLink, Source, encode, from_utc, parse, parse_delta,
};
use companion::calendar_grid::arrange;

const OSLO: &str = "W. Europe Standard Time";
const LONDON: &str = "GMT Standard Time";
const NEXT: &str = "https://graph.microsoft.com/v1.0/me/calendarView/delta?$skiptoken=page-2";
const DELTA: &str = "https://graph.microsoft.com/v1.0/me/calendarView/delta?$deltatoken=round-1";

fn at(text: &str) -> DateTime {
    DateTime::parse(text).unwrap()
}

fn day(year: u16, month: u8, date: u8) -> Date {
    Date::new(year, month, date).unwrap()
}

fn zone(name: &str) -> time::Zone {
    time::named_zone(name).unwrap_or_else(|| panic!("the Windows time zone database lacks {name}"))
}

/// A Graph delta item; times are UTC as Graph sends them (no Prefer
/// header), all-day dates as dates.
fn item(id: &str, start: &str, end: &str, all_day: bool, cancelled: bool, kind: &str) -> String {
    format!(
        r#"{{"id":"{id}","type":"{kind}","seriesMasterId":"series-1","subject":"Item {id}","start":{{"dateTime":"{start}.0000000","timeZone":"UTC"}},"end":{{"dateTime":"{end}.0000000","timeZone":"UTC"}},"isAllDay":{all_day},"isCancelled":{cancelled},"showAs":"busy"}}"#
    )
}

fn timed(id: &str, start: &str, end: &str) -> String {
    item(id, start, end, false, false, "singleInstance")
}

fn page(items: &[String], next: bool) -> Vec<u8> {
    let (name, link) = if next {
        ("@odata.nextLink", NEXT)
    } else {
        ("@odata.deltaLink", DELTA)
    };
    format!(r#"{{"value":[{}],"{name}":"{link}"}}"#, items.join(",")).into_bytes()
}

/// Reads a delta page as the app does: UTC shown in `name`'s local time.
fn upserts_in(name: &str, bytes: &[u8]) -> Calendar {
    let local = zone(name);
    let times = from_utc(|utc| time::to_local_in(&local, utc));
    let delta = parse_delta(bytes, &times).unwrap();
    let mut calendar = Calendar {
        events: Vec::new(),
        first_page_only: false,
        response_schema: true,
        cached_at: None,
        categories_complete: true,
    };
    calendar.apply(delta.changes).unwrap();
    calendar
}

fn upserts(bytes: &[u8]) -> Calendar {
    upserts_in(OSLO, bytes)
}

fn elapsed(event: &companion::calendar::Event) -> i64 {
    event.utc_end.seconds() - event.utc_start.seconds()
}

#[test]
fn windows_converts_oslo_midnights_and_the_agenda_window_across_dst() {
    let Some(zone) = time::named_zone(OSLO) else {
        panic!("the Windows time zone database lacks {OSLO}");
    };
    let utc = |local: &str| time::to_utc_in(&zone, at(local)).unwrap();
    let local = |utc: &str| time::to_local_in(&zone, at(utc)).unwrap();
    // Spring forward, Sunday 2026-03-29: a 23-hour day.
    assert_eq!(utc("2026-03-29T00:00:00"), at("2026-03-28T23:00:00"));
    assert_eq!(utc("2026-03-30T00:00:00"), at("2026-03-29T22:00:00"));
    assert_eq!(local("2026-03-29T00:59:59"), at("2026-03-29T01:59:59"));
    assert_eq!(
        local("2026-03-29T01:00:00"),
        at("2026-03-29T03:00:00"),
        "02:00 is skipped"
    );
    // Fall back, Sunday 2026-10-25: a 25-hour day with 02:00-03:00 twice.
    assert_eq!(utc("2026-10-25T00:00:00"), at("2026-10-24T22:00:00"));
    assert_eq!(utc("2026-10-26T00:00:00"), at("2026-10-25T23:00:00"));
    assert_eq!(local("2026-10-25T00:30:00"), at("2026-10-25T02:30:00"));
    assert_eq!(
        local("2026-10-25T01:30:00"),
        at("2026-10-25T02:30:00"),
        "the repeated hour"
    );
    // Local midnight boundaries on an ordinary day.
    assert_eq!(local("2026-11-06T22:59:59"), at("2026-11-06T23:59:59"));
    assert_eq!(local("2026-11-06T23:00:00"), at("2026-11-07T00:00:00"));
    // The three-week agenda window: each bound uses its own date's offset.
    let (start, end) = time::local_days_utc(&zone, day(2026, 3, 23), 21).unwrap();
    assert_eq!(
        (start, end),
        (at("2026-03-22T23:00:00"), at("2026-04-12T22:00:00"))
    );
    assert_eq!(end.seconds() - start.seconds(), 21 * 86_400 - 3600);
    let (start, end) = time::local_days_utc(&zone, day(2026, 10, 19), 21).unwrap();
    assert_eq!(
        (start, end),
        (at("2026-10-18T22:00:00"), at("2026-11-08T23:00:00"))
    );
    assert_eq!(end.seconds() - start.seconds(), 21 * 86_400 + 3600);
}

#[test]
fn a_meeting_across_the_repeated_hour_is_kept_and_laid_out_by_elapsed_time() {
    let fall_back = day(2026, 10, 25);
    let calendar = upserts(&page(
        &[
            // 02:00 summer time (00:00Z) to 02:00 standard time (01:00Z):
            // one hour, although both wall times read 02:00.
            timed("hour", "2026-10-25T00:00:00", "2026-10-25T01:00:00"),
            // 02:30 summer time (00:30Z) to 02:15 standard time (01:15Z).
            timed("across", "2026-10-25T00:30:00", "2026-10-25T01:15:00"),
            // Equal instants are an empty range: removed.
            timed("zero", "2026-10-25T08:00:00", "2026-10-25T08:00:00"),
            // An end before the start: removed.
            timed("reversed", "2026-10-25T09:00:00", "2026-10-25T07:30:00"),
            // 01:00 summer time (23:00Z) to 03:00 standard time (02:00Z):
            // three hours across the repeated hour.
            timed("night", "2026-10-24T23:00:00", "2026-10-25T02:00:00"),
        ],
        false,
    ));
    let ids: Vec<&str> = calendar
        .events
        .iter()
        .map(|event| event.id.as_str())
        .collect();
    assert_eq!(ids, ["night", "hour", "across"]);
    let (night, hour, across) = (
        &calendar.events[0],
        &calendar.events[1],
        &calendar.events[2],
    );
    assert_eq!(
        (hour.start, hour.end),
        (at("2026-10-25T02:00:00"), at("2026-10-25T02:00:00")),
        "labels keep the real wall times"
    );
    assert_eq!(elapsed(hour), 3600, "02:00 to 02:00 is one hour");
    assert_eq!(hour.layout_end(), at("2026-10-25T03:00:00"));
    assert_eq!(
        (across.start, across.end),
        (at("2026-10-25T02:30:00"), at("2026-10-25T02:15:00"))
    );
    assert_eq!(elapsed(across), 45 * 60);
    assert_eq!(across.layout_end(), at("2026-10-25T03:15:00"));
    assert_eq!(elapsed(night), 3 * 3600);
    let placements = arrange(fall_back, &calendar.events, &[0, 1, 2]).unwrap();
    let span = |id: usize| {
        let placement = placements.iter().find(|entry| entry.event == id).unwrap();
        (placement.start, placement.end)
    };
    assert_eq!(span(0), (60, 180), "drawn wall to wall");
    assert_eq!(span(1), (120, 180), "one hour from 02:00");
    assert_eq!(span(2), (150, 195), "45 minutes from 02:30");
    // In progress at 02:40 standard time (01:40Z): only the night meeting;
    // at 02:40 summer time (00:40Z) all three.
    let all = [0, 1, 2];
    assert_eq!(
        calendar.default_event(&all, at("2026-10-25T01:40:00")),
        Some(0)
    );
    assert_eq!(
        calendar.default_event(&all, at("2026-10-25T01:20:00")),
        Some(0)
    );
    assert_eq!(
        calendar.default_event(&all, at("2026-10-25T02:00:00")),
        None
    );
    // An all-day item reading backwards is still invalid.
    let bad = item(
        "bad",
        "2026-10-26T00:00:00",
        "2026-10-25T00:00:00",
        true,
        false,
        "singleInstance",
    );
    let local = zone(OSLO);
    let times = from_utc(|utc| time::to_local_in(&local, utc));
    let delta = parse_delta(&page(&[bad], false), &times).unwrap();
    assert_eq!(delta.changes, [Change::Remove("bad".into())]);
}

#[test]
fn overlap_columns_follow_utc_instants_while_rows_follow_the_wall_clock() {
    let fall_back = day(2026, 10, 25);
    let calendar = upserts(&page(
        &[
            // 02:30 summer time (00:30Z) to 02:10 standard time (01:10Z):
            // rows 02:30-03:10 by elapsed time.
            timed("across", "2026-10-25T00:30:00", "2026-10-25T01:10:00"),
            // 02:05-02:20 standard time (01:05Z-01:20Z): rows above
            // "across", but at the same real time as its last five minutes.
            timed("concurrent", "2026-10-25T01:05:00", "2026-10-25T01:20:00"),
            // 02:10-02:25 summer time (00:10Z-00:25Z): real time before both.
            timed("first-pass", "2026-10-25T00:10:00", "2026-10-25T00:25:00"),
            // 02:12-02:28 standard time (01:12Z-01:28Z): the same rows as
            // "first-pass", an hour later in real time.
            timed("second-pass", "2026-10-25T01:12:00", "2026-10-25T01:28:00"),
        ],
        false,
    ));
    let index = |id: &str| {
        calendar
            .events
            .iter()
            .position(|event| event.id == id)
            .unwrap()
    };
    let placed = |ids: &[&str]| {
        let indices: Vec<usize> = ids.iter().map(|id| index(id)).collect();
        let placements = arrange(fall_back, &calendar.events, &indices).unwrap();
        ids.iter()
            .map(|id| {
                let entry = placements
                    .iter()
                    .find(|entry| entry.event == index(id))
                    .unwrap();
                (entry.start, entry.end, entry.column, entry.columns)
            })
            .collect::<Vec<_>>()
    };
    // Concurrent in real time, apart on the wall clock: side by side, so
    // the conflict shows; the rows stay where the wall clock puts them.
    assert_eq!(
        placed(&["across", "concurrent"]),
        [(150, 190, 1, 2), (125, 140, 0, 2)]
    );
    // An hour apart in real time but on the same rows: still separate
    // columns, so neither block covers the other.
    assert_eq!(
        placed(&["first-pass", "second-pass"]),
        [(130, 145, 0, 2), (132, 148, 1, 2)]
    );
    // Apart in both: one column.
    assert_eq!(
        placed(&["first-pass", "across"]),
        [(130, 145, 0, 1), (150, 190, 0, 1)]
    );
}

#[test]
fn the_spring_forward_day_keeps_wall_clock_times_and_splits_at_local_midnight() {
    let calendar = upserts(&page(
        &[
            // 01:30 standard time (00:30Z) to 03:30 summer time (01:30Z):
            // one hour across the skipped 02:00-03:00.
            timed("early", "2026-03-29T00:30:00", "2026-03-29T01:30:00"),
            // 23:00 Saturday (22:00Z) to 01:00 Sunday (00:00Z).
            timed("overnight", "2026-03-28T22:00:00", "2026-03-29T00:00:00"),
            // 22:00 Sunday summer time (20:00Z) to local midnight (22:00Z).
            timed("to-midnight", "2026-03-29T20:00:00", "2026-03-29T22:00:00"),
        ],
        false,
    ));
    let (saturday, sunday, monday) = (day(2026, 3, 28), day(2026, 3, 29), day(2026, 3, 30));
    let on = |date: Date| -> Vec<&str> {
        calendar
            .events_on(date)
            .map(|event| event.id.as_str())
            .collect()
    };
    assert_eq!(on(saturday), ["overnight"]);
    assert_eq!(on(sunday), ["overnight", "early", "to-midnight"]);
    assert!(
        on(monday).is_empty(),
        "an end at local midnight stays on its day"
    );
    let early = &calendar.events[1];
    assert_eq!(
        (early.start, early.end),
        (at("2026-03-29T01:30:00"), at("2026-03-29T03:30:00"))
    );
    assert_eq!(elapsed(early), 3600, "the skipped hour does not count");
    let placements = arrange(sunday, &calendar.events, &[0, 1, 2]).unwrap();
    let spans: Vec<(u16, u16)> = placements
        .iter()
        .map(|entry| (entry.start, entry.end))
        .collect();
    assert_eq!(spans, [(0, 60), (90, 210), (1320, 1440)]);
    let saturday_span = arrange(saturday, &calendar.events, &[0]).unwrap();
    assert_eq!((saturday_span[0].start, saturday_span[0].end), (1380, 1440));
}

#[test]
fn all_day_events_end_on_the_exclusive_date() {
    let calendar = upserts(&page(
        &[item(
            "weekend",
            "2026-03-28T00:00:00",
            "2026-03-30T00:00:00",
            true,
            false,
            "singleInstance",
        )],
        false,
    ));
    let event = &calendar.events[0];
    assert_eq!(
        event.start,
        at("2026-03-28T00:00:00"),
        "dates are not shifted"
    );
    assert!(event.occurs_on(day(2026, 3, 28)));
    assert!(event.occurs_on(day(2026, 3, 29)), "the DST day is covered");
    assert!(
        !event.occurs_on(day(2026, 3, 30)),
        "the end date is exclusive"
    );
    let placement = arrange(day(2026, 3, 29), &calendar.events, &[0]).unwrap();
    assert!(placement[0].all_day);
    assert_eq!((placement[0].start, placement[0].end), (0, 1440));
}

#[test]
fn a_recurring_series_applies_moved_cancelled_and_removed_occurrences() {
    // 09:00-09:30 summer time is 07:00Z-07:30Z.
    let occurrence = |id: &str, date: &str| {
        item(
            id,
            &format!("{date}T07:00:00"),
            &format!("{date}T07:30:00"),
            false,
            false,
            "occurrence",
        )
    };
    let local = zone(OSLO);
    let times = from_utc(|utc| time::to_local_in(&local, utc));
    // The first page of an interrupted-then-resumed round carries the series.
    let first = parse_delta(
        &page(
            &[
                occurrence("o1", "2026-10-19"),
                occurrence("o2", "2026-10-20"),
                occurrence("o3", "2026-10-21"),
                occurrence("o4", "2026-10-22"),
            ],
            true,
        ),
        &times,
    )
    .unwrap();
    assert!(matches!(first.link, PageLink::Next(_)));
    // The next page: o2 moved to the afternoon (an exception keeps its ID),
    // o3 deleted, o4 cancelled by the organizer.
    let second = parse_delta(
        &page(
            &[
                item(
                    "o2",
                    "2026-10-20T12:00:00",
                    "2026-10-20T12:30:00",
                    false,
                    false,
                    "exception",
                ),
                r#"{"id":"o3","@removed":{"reason":"deleted"}}"#.to_string(),
                item(
                    "o4",
                    "2026-10-22T07:00:00",
                    "2026-10-22T07:30:00",
                    false,
                    true,
                    "occurrence",
                ),
            ],
            false,
        ),
        &times,
    )
    .unwrap();
    assert!(matches!(second.link, PageLink::Delta(_)));
    let mut calendar = Calendar {
        events: Vec::new(),
        first_page_only: false,
        response_schema: true,
        cached_at: None,
        categories_complete: true,
    };
    calendar.apply(first.changes).unwrap();
    calendar.apply(second.changes).unwrap();
    let summary: Vec<(&str, DateTime, bool)> = calendar
        .events
        .iter()
        .map(|event| (event.id.as_str(), event.start, event.cancelled))
        .collect();
    assert_eq!(
        summary,
        [
            ("o1", at("2026-10-19T09:00:00"), false),
            ("o2", at("2026-10-20T14:00:00"), false),
            ("o4", at("2026-10-22T09:00:00"), true),
        ]
    );
    assert_eq!(
        calendar.events_on(day(2026, 10, 21)).count(),
        0,
        "o3 is gone"
    );
    // A cancelled occurrence is shown but never selected by default
    // (08:00 local is 06:00Z).
    let thursday: Vec<usize> = (0..calendar.events.len())
        .filter(|index| calendar.events[*index].occurs_on(day(2026, 10, 22)))
        .collect();
    assert_eq!(
        calendar.default_event(&thursday, at("2026-10-22T06:00:00")),
        None
    );
}

#[test]
fn a_time_zone_change_between_launches_shows_the_same_instants_in_the_new_zone() {
    // 09:00-10:00 in Oslo (standard time) is 08:00Z-09:00Z.
    let calendar = upserts(&page(
        &[timed(
            "stored",
            "2026-11-09T08:00:00",
            "2026-11-09T09:00:00",
        )],
        false,
    ));
    let stored = encode(&calendar, at("2026-11-07T08:00:00"));
    let shown_in = |name: &str| {
        let local = zone(name);
        let times = from_utc(|utc| time::to_local_in(&local, utc));
        let event = parse(stored.as_bytes(), &times, Source::Store)
            .unwrap()
            .events
            .remove(0);
        (event.start, event.utc_start)
    };
    assert_eq!(
        shown_in(OSLO),
        (at("2026-11-09T09:00:00"), at("2026-11-09T08:00:00"))
    );
    assert_eq!(
        shown_in(LONDON),
        (at("2026-11-09T08:00:00"), at("2026-11-09T08:00:00")),
        "the same instant, at London's wall time"
    );
    // A store written with local times before the move to UTC is not read
    // (a new delta round replaces it).
    let local = stored.replace("\"UTC\"", "\"W. Europe Standard Time\"");
    let times = from_utc(Some);
    assert!(matches!(
        parse(local.as_bytes(), &times, Source::Store),
        Err(Error::TimeZone)
    ));
    // Items in another zone are removed rather than shown at a wrong time.
    let other = timed("other", "2026-11-09T09:00:00", "2026-11-09T10:00:00")
        .replace("\"UTC\"", "\"Pacific Standard Time\"");
    let delta = parse_delta(&page(&[other], false), &times).unwrap();
    assert_eq!(delta.changes, [Change::Remove("other".into())]);
}
