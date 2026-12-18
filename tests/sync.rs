use std::collections::HashMap;

use companion::calendar::{
    Availability, Calendar, Change, Date, DateTime, DeltaPage, Event, PageLink,
};
use companion::sync::{
    self, CalendarSync, Identity, MAX_PAGES, MIN_REFRESH_SECONDS, Plan, Round, Stop, SyncState,
    Throttle,
};

const ZONE: &str = "Synthetic Local Time";
const START: &str = "/v1.0/me/calendarView/delta?startDateTime=2028-02-27T23:00:00Z";
const PAGE_2: &str = "/v1.0/me/calendarView/delta?$skiptoken=page-2";
const DELTA: &str = "/v1.0/me/calendarView/delta?$deltatoken=round-1";

fn time(text: &str) -> DateTime {
    DateTime::parse(text).unwrap()
}

fn monday() -> Date {
    Date::new(2028, 2, 28).unwrap()
}

fn event(id: &str, hour: u8) -> Event {
    let at = |hour| DateTime {
        date: monday(),
        hour,
        minute: 0,
        second: 0,
    };
    Event {
        id: id.to_string(),
        uid: String::new(),
        start: at(hour),
        end: at(hour + 1),
        utc_start: at(hour),
        utc_end: at(hour + 1),
        all_day: false,
        cancelled: false,
        self_response: None,
        subject: format!("Synthetic {id}"),
        location: None,
        categories: Vec::new(),
        availability: Availability::Busy,
        response: companion::calendar::Response::None,
        join: None,
        outlook: None,
        attendees: Vec::new(),
        more_attendees: 0,
        organizer: None,
        organizer_address: String::new(),
        recurring: false,
    }
}

fn page(ids: &[(&str, u8)], link: PageLink) -> DeltaPage {
    DeltaPage {
        reconcile: false,
        changes: ids
            .iter()
            .map(|(id, hour)| Change::Upsert(event(id, *hour)))
            .collect(),
        link,
    }
}

fn empty() -> Calendar {
    Calendar {
        events: Vec::new(),
        first_page_only: false,
        response_schema: true,
        cached_at: None,
        categories_complete: true,
    }
}

fn full_state() -> SyncState {
    SyncState {
        identity: Some("00000000-0000-4000-8000-000000000001".to_string()),
        throttle: Some(Throttle {
            not_before: time("2028-02-28T10:15:30"),
            status: 429,
        }),
        calendar: CalendarSync {
            window: Some(monday()),
            zone: ZONE.to_string(),
            link: Some(PageLink::Delta(DELTA.to_string())),
            synced: Some(time("2028-02-28T10:00:00")),
        },
        other: vec![("people".to_string(), b"opaque \x00 bytes".to_vec())],
        used: vec![
            ("calendar".to_string(), time("2028-02-28T09:00:00")),
            ("people".to_string(), time("2028-02-27T09:00:00")),
        ],
    }
}

#[test]
fn state_round_trips_and_keeps_other_apps_sections() {
    let state = full_state();
    let bytes = sync::encode(&state);
    assert!(bytes.starts_with(&sync::MAGIC));
    assert_eq!(sync::decode(&bytes).unwrap(), state);
    assert_eq!(
        sync::decode(&sync::encode(&SyncState::default())).unwrap(),
        SyncState::default()
    );
    let mut next = state.clone();
    next.calendar.link = Some(PageLink::Next(PAGE_2.to_string()));
    assert_eq!(sync::decode(&sync::encode(&next)).unwrap(), next);
}

#[test]
fn endpoint_waits_are_isolated_monotonic_and_survive_account_changes() {
    use companion::graph::Endpoint;
    let now = time("2028-02-28T10:00:00");
    let later = sync::throttle(now, 429, Some("60")).unwrap();
    let sooner = sync::throttle(now, 429, Some("10")).unwrap();
    let mut state = SyncState::default();
    state.raise_endpoint(Endpoint::Account, later).unwrap();
    state.raise_endpoint(Endpoint::Account, sooner).unwrap();
    assert_eq!(
        state.throttled_endpoint(Endpoint::Account, now),
        Ok(Some(later))
    );
    assert_eq!(state.throttled_endpoint(Endpoint::People, now), Ok(None));
    state
        .confirm("00000000-0000-4000-8000-000000000001")
        .unwrap();
    let state = sync::decode(&sync::encode(&state)).unwrap();
    assert_eq!(
        state.throttled_endpoint(Endpoint::Account, now),
        Ok(Some(later))
    );
    assert_eq!(
        state.throttled_endpoint(Endpoint::Account, later.not_before),
        Ok(None)
    );

    let mut state = state;
    let global = sync::throttle(now, 503, Some("120")).unwrap();
    state.raise_endpoint(Endpoint::People, global).unwrap();
    assert_eq!(
        state.throttled_endpoint(Endpoint::Account, now),
        Ok(Some(global))
    );
    assert_eq!(
        state.throttled_endpoint(Endpoint::People, now),
        Ok(Some(global))
    );
}

#[test]
fn invalid_endpoint_waits_fail_closed_and_full_state_uses_global_wait() {
    use companion::graph::Endpoint;
    let now = time("2028-02-28T10:00:00");
    let wait = sync::throttle(now, 429, Some("30")).unwrap();
    let mut state = SyncState {
        other: vec![("graphwaits".into(), vec![1, 1])],
        ..SyncState::default()
    };
    assert!(state.throttled_endpoint(Endpoint::People, now).is_err());
    assert!(state.raise_endpoint(Endpoint::People, wait).is_err());

    state.other = (0..8).map(|i| (format!("section{i}"), vec![])).collect();
    state.raise_endpoint(Endpoint::People, wait).unwrap();
    assert_eq!(
        state.throttled_endpoint(Endpoint::Search, now),
        Ok(Some(wait))
    );
}

/// Replaces the first occurrence of `from` in `bytes`.
fn replaced(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let at = bytes
        .windows(from.len())
        .position(|window| window == from)
        .expect("pattern present");
    [&bytes[..at], to, &bytes[at + from.len()..]].concat()
}

fn record(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![tag];
    bytes.extend_from_slice(&u16::try_from(payload.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

#[test]
fn invalid_state_fails_closed() {
    let bytes = sync::encode(&full_state());
    for end in 0..bytes.len() {
        assert!(sync::decode(&bytes[..end]).is_err(), "prefix {end}");
    }
    let end_record = record(0, &[]);
    let body = &bytes[sync::MAGIC.len()..bytes.len() - end_record.len()];
    let with = |extra: &[u8]| [&sync::MAGIC[..], body, extra, &end_record].concat();
    let throttle = full_state().throttle.unwrap();
    let mut wrong_status = throttle.not_before.seconds().to_le_bytes().to_vec();
    wrong_status.extend_from_slice(&500_u16.to_le_bytes());
    let tuesday = monday().next().unwrap();
    let mut altered = vec![
        // The old JSON format and other versions.
        br#"{"version":"1"}"#.to_vec(),
        replaced(&bytes, b"OCS\x02", b"OCS\x03"),
        // Hostile identities, zones and links.
        replaced(
            &bytes,
            b"00000000-0000-4000-8000-000000000001",
            b"00000000-0000-4000-8000-00000000/../",
        ),
        replaced(&bytes, b"$deltatoken", b"$delta\"oken"),
        replaced(
            &bytes,
            b"/v1.0/me/calendarView/delta",
            b"/v1.0/me/messagesXXXX/delta",
        ),
        replaced(&bytes, ZONE.as_bytes(), b"Synthetic\"Local Time"),
        replaced(
            &bytes,
            &monday().days().to_le_bytes(),
            &tuesday.days().to_le_bytes(),
        ),
        // Repeated, unknown and conflicting records.
        with(&record(1, b"00000000-0000-4000-8000-000000000002")),
        with(&record(2, &wrong_status)),
        with(&record(4, &[0, 0])),
        with(&record(9, b"")),
        with(&record(3, b"\x08calendar\x00\x00\x00\x00\x00\x00\x00\x00")),
        with(&record(3, b"\x03a-b\x00\x00\x00\x00\x00\x00\x00\x00")),
        with(&record(5, b"\x06people")),
        with(&record(5, b"\x08calendar")),
        with(&record(5, b"\x03a-b")),
        with(&record(1, b"")),
        // Lengths that point past their record.
        with(&[3, 200, 0, 1]),
        with(&record(3, b"\x09calendar\x00\x00\x00\x00\x00\x00\x00\x00")),
        // A stray record after the end.
        [&bytes[..], &record(1, b"x")[..]].concat(),
    ];
    // Unknown calendar flags and a link without its flag.
    let calendar = 4_u8;
    let mut flagged = bytes.clone();
    let flags_at = sync::MAGIC.len()
        + body
            .windows(1 + 2)
            .enumerate()
            .find(|(index, window)| {
                window[0] == calendar && body.get(index + 3) == Some(&(1 | 2 | 8))
            })
            .map(|(index, _)| index + 3)
            .unwrap();
    flagged[flags_at] |= 0x40;
    altered.push(flagged);
    let mut unflagged = bytes.clone();
    unflagged[flags_at] &= !8;
    altered.push(unflagged);
    for (index, input) in altered.iter().enumerate() {
        assert!(sync::decode(input).is_err(), "case {index}");
    }
    assert!(sync::decode(&vec![0; sync::MAX_SYNC_BYTES + 1]).is_err());
}

#[test]
fn the_throttle_only_moves_later_and_keeps_the_full_retry_after() {
    let now = time("2028-02-28T10:00:00");
    // Graph asked for 15 minutes: that is stored, though the in-process
    // retry is capped at five seconds.
    let long = sync::throttle(now, 429, Some("900")).unwrap();
    assert_eq!(long.not_before, time("2028-02-28T10:15:00"));
    assert_eq!(long.status, 429);
    let huge = sync::throttle(now, 503, Some("86400000")).unwrap();
    assert_eq!(huge.not_before, now.saturating_add(86_400_000));
    let oversized = sync::throttle(now, 429, Some("184467440737095516160000")).unwrap();
    assert_eq!(oversized.not_before, time("9999-12-31T23:59:59"));
    assert_eq!(
        sync::throttle(now, 503, None).unwrap().not_before,
        time("2028-02-28T10:00:01")
    );
    for status in [200, 401, 500, 504] {
        assert!(sync::throttle(now, status, Some("60")).is_none());
    }

    // A stale writer that saw an older, shorter throttle cannot shorten it.
    let short = sync::throttle(now, 429, Some("2")).unwrap();
    let mut state = SyncState::default();
    state.raise(long);
    state.raise(short);
    assert_eq!(state.throttle, Some(long));
    assert_eq!(state.throttled(now), Some(long));
    assert_eq!(state.throttled(long.not_before), None);
}

#[test]
fn an_http_date_sets_the_shared_throttle_from_now() {
    let now = time("2028-02-28T10:00:00");
    let throttle = sync::throttle(now, 503, Some("Mon, 28 Feb 2028 10:15:00 GMT")).unwrap();
    assert_eq!(throttle.not_before, time("2028-02-28T10:15:00"));
    assert_eq!(throttle.status, 503);
    assert_eq!(
        sync::throttle(now, 429, Some("Mon, 28 Feb 2028 09:59:59 GMT"))
            .unwrap()
            .not_before,
        now,
        "an elapsed HTTP date is already satisfied"
    );
}

#[test]
fn a_server_date_offsets_an_http_date_for_local_clock_skew() {
    let local_now = time("2028-02-28T11:00:00");
    let throttle = sync::throttle_with_server_date(
        local_now,
        429,
        Some("Mon, 28 Feb 2028 10:15:00 GMT"),
        Some("Mon, 28 Feb 2028 10:00:00 GMT"),
    )
    .unwrap();
    assert_eq!(throttle.not_before, time("2028-02-28T11:15:00"));
    let local_slow = time("2028-02-28T09:00:00");
    assert_eq!(
        sync::throttle_with_server_date(
            local_slow,
            429,
            Some("Mon, 28 Feb 2028 10:15:00 GMT"),
            Some("Mon, 28 Feb 2028 10:00:00 GMT"),
        )
        .unwrap()
        .not_before,
        time("2028-02-28T09:15:00")
    );
}

#[test]
fn confirming_the_account_reports_new_and_changed_stores() {
    let mut state = full_state();
    let owner = state.identity.clone().unwrap();
    assert!(state.owned_by(&owner.to_ascii_uppercase()));
    assert_eq!(
        state.confirm(&owner.to_ascii_uppercase()),
        Ok(Identity::Same)
    );
    assert_eq!(state.calendar, full_state().calendar);
    let other = "00000000-0000-4000-8000-000000000002";
    assert_eq!(state.confirm(other), Ok(Identity::Changed));
    assert!(state.owned_by(other) && !state.owned_by(&owner));
    assert_eq!(state.calendar, CalendarSync::default());
    assert!(state.other.is_empty());
    assert_eq!(
        state.throttle,
        full_state().throttle,
        "the throttle is kept"
    );
    let mut fresh = SyncState::default();
    assert!(!fresh.owned_by(other));
    assert_eq!(fresh.confirm(other), Ok(Identity::First));
    assert!(fresh.confirm("../x").is_err());
}

#[test]
fn a_new_round_starts_for_a_new_week_or_zone_or_without_a_link() {
    let state = full_state().calendar;
    assert_eq!(
        sync::plan(&state, monday(), ZONE),
        Plan::Continue(DELTA.to_string())
    );
    let mut resuming = state.clone();
    resuming.link = Some(PageLink::Next(PAGE_2.to_string()));
    assert_eq!(
        sync::plan(&resuming, monday(), ZONE),
        Plan::Continue(PAGE_2.to_string())
    );
    let next_week = monday().add_days(7).unwrap();
    assert_eq!(sync::plan(&state, next_week, ZONE), Plan::Start);
    assert_eq!(sync::plan(&state, monday(), "Other zone"), Plan::Start);
    assert_eq!(
        sync::plan(&CalendarSync::default(), monday(), ZONE),
        Plan::Start
    );
}

/// A store that records the order of operations.
#[derive(Default)]
struct Fake {
    pages: HashMap<String, DeltaPage>,
    log: Vec<String>,
    fail_save: bool,
    stored_link: Option<PageLink>,
    stored_ids: Vec<String>,
}

impl Round for Fake {
    type Error = &'static str;

    fn complete(&mut self, _: &mut Calendar) -> Result<(), Self::Error> {
        Ok(())
    }

    fn fetch(&mut self, path: &str) -> Result<DeltaPage, Self::Error> {
        self.log.push(format!("fetch {path}"));
        self.pages.get(path).cloned().ok_or("offline")
    }

    fn save(&mut self, dataset: &Calendar) -> Result<(), Self::Error> {
        self.log.push("save".to_string());
        if self.fail_save {
            return Err("disk full");
        }
        self.stored_ids = dataset.events.iter().map(|e| e.id.clone()).collect();
        Ok(())
    }

    fn promote(&mut self, link: &PageLink) -> Result<(), Self::Error> {
        self.log.push("promote".to_string());
        self.stored_link = Some(link.clone());
        Ok(())
    }
}

#[test]
fn every_next_link_is_followed_and_links_are_stored_after_their_events() {
    let mut store = Fake::default();
    store.pages.insert(
        START.to_string(),
        page(&[("a", 9)], PageLink::Next(PAGE_2.to_string())),
    );
    // The round is interrupted: page 2 cannot be fetched.
    let mut dataset = empty();
    assert_eq!(
        sync::run(&mut store, &mut dataset, START.to_string()),
        Err(Stop::Io("offline"))
    );
    assert_eq!(
        store.log,
        [
            format!("fetch {START}"),
            "save".to_string(),
            "promote".to_string(),
            format!("fetch {PAGE_2}"),
        ]
    );
    assert_eq!(store.stored_link, Some(PageLink::Next(PAGE_2.to_string())));
    assert_eq!(store.stored_ids, ["a"]);

    // The next launch resumes from the stored next link with the stored
    // events, and only the completed round stores a delta link.
    let state = CalendarSync {
        window: Some(monday()),
        zone: ZONE.to_string(),
        link: store.stored_link.clone(),
        synced: None,
    };
    let Plan::Continue(path) = sync::plan(&state, monday(), ZONE) else {
        panic!("resume")
    };
    store.pages.insert(
        PAGE_2.to_string(),
        page(&[("b", 8)], PageLink::Delta(DELTA.to_string())),
    );
    store.log.clear();
    let mut resumed = empty();
    resumed.events.push(event("a", 9));
    sync::run(&mut store, &mut resumed, path).unwrap();
    assert_eq!(
        store.log,
        [
            format!("fetch {PAGE_2}"),
            "save".to_string(),
            "promote".to_string()
        ]
    );
    assert_eq!(store.stored_link, Some(PageLink::Delta(DELTA.to_string())));
    assert_eq!(store.stored_ids, ["b", "a"], "events stay in start order");
}

#[test]
fn a_failed_save_never_promotes_the_link() {
    let mut store = Fake {
        fail_save: true,
        stored_link: Some(PageLink::Delta(DELTA.to_string())),
        ..Fake::default()
    };
    store.pages.insert(
        DELTA.to_string(),
        page(
            &[("a", 9)],
            PageLink::Delta("/v1.0/me/calendarView/delta?$deltatoken=round-2".to_string()),
        ),
    );
    let mut dataset = empty();
    assert_eq!(
        sync::run(&mut store, &mut dataset, DELTA.to_string()),
        Err(Stop::Io("disk full"))
    );
    assert_eq!(store.log, [format!("fetch {DELTA}"), "save".to_string()]);
    assert_eq!(store.stored_link, Some(PageLink::Delta(DELTA.to_string())));
}

#[test]
fn a_next_link_loop_ends_after_the_page_limit() {
    let mut store = Fake::default();
    store.pages.insert(
        PAGE_2.to_string(),
        page(&[("a", 9)], PageLink::Next(PAGE_2.to_string())),
    );
    let mut dataset = empty();
    assert_eq!(
        sync::run(&mut store, &mut dataset, PAGE_2.to_string()),
        Err(Stop::TooManyPages)
    );
    assert_eq!(
        store
            .log
            .iter()
            .filter(|entry| entry.starts_with("fetch"))
            .count(),
        MAX_PAGES
    );
    assert_eq!(dataset.events.len(), 1, "a repeated page is idempotent");
}

const DAY: i64 = 86_400;

fn at(seconds: i64) -> DateTime {
    DateTime::from_seconds(seconds).unwrap()
}

#[test]
fn file_times_convert_from_windows_ticks() {
    // 1970-01-01 is 11,644,473,600 seconds after 1601-01-01.
    assert_eq!(
        sync::from_file_time(116_444_736_000_000_000),
        Some(time("1970-01-01T00:00:00"))
    );
    assert_eq!(
        sync::from_file_time(116_444_736_000_000_000 + 10_000_000 * 61),
        Some(time("1970-01-01T00:01:01"))
    );
    assert_eq!(sync::from_file_time(0), None, "before 1970");
    assert_eq!(sync::from_file_time(u64::MAX), None, "after year 9999");
}

#[test]
fn datasets_unread_for_seven_days_are_deleted_and_forgotten() {
    let now = time("2028-03-10T12:00:00");
    let limit = sync::RETENTION_DAYS * DAY + sync::USE_INTERVAL_SECONDS;
    let mut state = full_state();
    state.used = vec![
        ("calendar".to_string(), at(now.seconds() - limit - 1)),
        ("people".to_string(), at(now.seconds() - limit)),
        ("files".to_string(), at(now.seconds() - DAY)),
    ];
    let written = at(now.seconds() - 30 * DAY);
    let expired = sync::retain(
        &mut state,
        now,
        &[
            ("calendar", written),
            ("people", written),
            ("fixture", written),
        ],
    );
    // Calendar went unread for longer than the limit; People is exactly at
    // it and stays; the fixture has no stamp and ages from its write.
    assert_eq!(expired, ["calendar", "fixture"]);
    assert_eq!(state.calendar, CalendarSync::default(), "position cleared");
    assert_eq!(state.last_use("calendar"), None);
    assert_eq!(state.last_use("fixture"), None);
    assert!(state.last_use("people").is_some());
    assert_eq!(state.other.len(), 1, "People's section is kept");
    // Files has a stamp but no file: the stamp is cleared.
    assert_eq!(state.last_use("files"), None);
    assert_eq!(state.identity, full_state().identity);
    assert_eq!(state.throttle, full_state().throttle);

    // A file without a stamp that was written recently starts its clock at
    // the write; one written in the future (clock change) at now.
    let mut fresh = SyncState::default();
    let recent = at(now.seconds() - DAY);
    let future = at(now.seconds() + DAY);
    assert!(sync::retain(&mut fresh, now, &[("files", recent), ("people", future)]).is_empty());
    assert_eq!(fresh.last_use("files"), Some(recent));
    assert_eq!(fresh.last_use("people"), Some(now));
}

#[test]
fn forgetting_a_dataset_clears_only_its_own_entries() {
    let mut state = full_state();
    state.forget("people");
    assert!(state.other.is_empty());
    assert_eq!(state.calendar, full_state().calendar);
    assert!(state.last_use("calendar").is_some() && state.last_use("people").is_none());
    state.forget("calendar");
    assert_eq!(state.calendar, CalendarSync::default());
    assert!(state.used.is_empty());
}

#[test]
fn use_is_recorded_at_most_hourly_so_launches_rarely_write() {
    let now = time("2028-03-10T12:00:00");
    let mut state = SyncState::default();
    assert!(state.mark_used("calendar", now));
    assert!(!state.mark_used("calendar", at(now.seconds() + 59 * 60)));
    assert_eq!(state.last_use("calendar"), Some(now));
    let later = at(now.seconds() + sync::USE_INTERVAL_SECONDS);
    assert!(state.mark_used("calendar", later));
    assert_eq!(state.last_use("calendar"), Some(later));
    // The clock moved back: the stamp follows, so retention never counts
    // time that has not passed.
    assert!(state.mark_used("calendar", now));
    assert_eq!(state.last_use("calendar"), Some(now));
    assert!(!state.mark_used("not a name", now));
    assert!(!state.mark_used("", now));
}

#[test]
fn a_refresh_under_a_minute_after_a_confirmed_one_sends_nothing() {
    const OWNER: &str = "00000000-0000-4000-8000-00000000000a";
    let synced = time("2028-02-28T09:00:00");
    let fresh_state = || SyncState {
        identity: Some(OWNER.to_string()),
        calendar: CalendarSync {
            window: Some(monday()),
            zone: ZONE.to_string(),
            link: Some(PageLink::Delta(DELTA.to_string())),
            synced: Some(synced),
        },
        ..SyncState::default()
    };
    let at = |seconds| DateTime::from_seconds(synced.seconds() + seconds).unwrap();
    let fresh =
        |state: &SyncState, owner: &str, now| sync::fresh(state, owner, now, monday(), ZONE);

    let state = fresh_state();
    assert!(fresh(&state, OWNER, at(0)));
    assert!(fresh(
        &state,
        &OWNER.to_ascii_uppercase(),
        at(MIN_REFRESH_SECONDS - 1)
    ));
    // A minute or more, or a clock that moved back: refresh.
    assert!(!fresh(&state, OWNER, at(MIN_REFRESH_SECONDS)));
    assert!(!fresh(&state, OWNER, at(-1)));
    // Another account, or no account recorded.
    assert!(!fresh(
        &state,
        "00000000-0000-4000-8000-00000000000b",
        at(1)
    ));
    let mut state = fresh_state();
    state.identity = None;
    assert!(!fresh(&state, OWNER, at(1)));
    // An interrupted round, no link, or never synced.
    let mut state = fresh_state();
    state.calendar.link = Some(PageLink::Next(PAGE_2.to_string()));
    assert!(!fresh(&state, OWNER, at(1)));
    state.calendar.link = None;
    assert!(!fresh(&state, OWNER, at(1)));
    let mut state = fresh_state();
    state.calendar.synced = None;
    assert!(!fresh(&state, OWNER, at(1)));
    // Another week or time zone.
    let state = fresh_state();
    let next_week = Date::new(2028, 3, 6).unwrap();
    assert!(!sync::fresh(&state, OWNER, at(1), next_week, ZONE));
    assert!(!sync::fresh(
        &state,
        OWNER,
        at(1),
        monday(),
        "Other Synthetic Time"
    ));
}

#[test]
fn a_dataset_position_round_trips_and_freshness_respects_ttl_resume_and_clock() {
    use companion::sync::{DatasetSync, FILES_TTL_SECONDS, PEOPLE_TTL_SECONDS, SyncState};
    let at = |seconds| companion::calendar::DateTime::from_seconds(seconds).unwrap();
    let base = 1_900_000_000;
    let done = DatasetSync {
        refreshed: Some(at(base)),
        next: None,
    };
    assert_eq!(DatasetSync::decode(&done.encode()), done);
    assert!(done.fresh(at(base + FILES_TTL_SECONDS - 1), FILES_TTL_SECONDS));
    assert!(!done.fresh(at(base + FILES_TTL_SECONDS), FILES_TTL_SECONDS));
    assert!(done.fresh(at(base + 3600), PEOPLE_TTL_SECONDS));
    assert!(
        !done.fresh(at(base - 1), PEOPLE_TTL_SECONDS),
        "the clock moved back"
    );
    let resuming = DatasetSync {
        refreshed: Some(at(base)),
        next: Some(String::from("/v1.0/me/people?$skip=100")),
    };
    assert_eq!(DatasetSync::decode(&resuming.encode()), resuming);
    assert!(!resuming.fresh(at(base + 1), PEOPLE_TTL_SECONDS));
    assert_eq!(DatasetSync::decode(&[1, 2, 3]), DatasetSync::default());
    let mut trailing = done.encode();
    trailing.push(0);
    assert_eq!(DatasetSync::decode(&trailing), DatasetSync::default());

    let mut state = SyncState::default();
    assert_eq!(state.dataset("people"), DatasetSync::default());
    assert!(state.set_dataset("people", &resuming));
    assert!(state.set_dataset("files", &done));
    assert!(state.set_dataset("people", &done));
    assert_eq!(state.dataset("people"), done);
    assert_eq!(state.dataset("files"), done);
}
