#[test]
fn an_account_change_clears_calendar_results_and_drops_older_jobs() {
    let _lock = ui_lock();
    let root = std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-account",
        std::process::id()
    ));
    let _environment = LocalAppData::new(root);
    // SAFETY: A hidden STATIC window belongs only to this test process.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),
            windows_sys::w!(""),
            0,
            0,
            0,
            450,
            724,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let window = Window(hwnd);
    let parent = window.0;
    let mut ui = calendar_ui::CalendarUi::new(parent, 450, 724, 96).unwrap();
    center_today(&mut ui);
    ui.set_test_time(8, 0).unwrap();
    ui.use_live().unwrap();
    let grid = child(parent, calendar_ui::GRID_ID);
    let results = companion::calendar::parse_search(
        include_bytes!(r"..\..\fixtures\calendar\search.json"),
        |utc: companion::calendar::DateTime| Some(utc),
    )
    .unwrap();
    let garden = |grid| {
        events(grid)
            .iter()
            .any(|value| value.contains("Garden committee"))
    };
    // SAFETY: The live search control copies the static UTF-16 value.
    assert_ne!(
        unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("garden")) },
        0
    );
    ui.search_changed().unwrap();
    let old = ui.account_tag();
    ui.receive(
        old,
        live::Outcome::Search(ui.search_generation(), Ok(results.clone())),
    )
    .unwrap();
    assert!(garden(grid), "the server tier is shown");
    // The refresh found another account: its results go at once.
    let calendar = companion::calendar::Calendar {
        events: Vec::new(),
        first_page_only: false,
        response_schema: true,
        cached_at: None,
        categories_complete: true,
    };
    ui.receive(
        old,
        live::Outcome::Refresh(Ok(live::Agenda {
            cached: false,
            calendar,
            note: live::Note::AccountChanged,
            object: "test-account-b".to_string(),
        })),
    )
    .unwrap();
    assert_ne!(ui.account_tag(), old, "a new account generation");
    assert!(!garden(grid), "the previous account's results");
    // A search started for the previous account answers late.
    ui.receive(
        old,
        live::Outcome::Search(ui.search_generation(), Ok(results)),
    )
    .unwrap();
    assert!(!garden(grid), "a late result for the old account");
}

/// A hidden parent and a live-mode Calendar at 08:00, for worker outcomes
/// delivered by the test.
fn live_calendar(height: u32) -> (Window, calendar_ui::CalendarUi) {
    // SAFETY: A hidden STATIC window belongs only to this test process.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),
            windows_sys::w!(""),
            0,
            0,
            0,
            450,
            i32::try_from(height).unwrap(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let window = Window(hwnd);
    let mut ui = calendar_ui::CalendarUi::new(window.0, 450, height, 96).unwrap();
    center_today(&mut ui);
    ui.set_test_time(8, 0).unwrap();
    ui.use_live().unwrap();
    (window, ui)
}

/// One synthetic Graph event on `date` in the test zone's wall time, with
/// allowed Teams and Outlook links and the identity `ical-<id>`.
fn wall_event(id: &str, subject: &str, date: companion::calendar::Date, hours: (u8, u8)) -> String {
    let zone = time::clock().unwrap().zone;
    let at = |hour: u8| format!("{}T{hour:02}:00:00.0000000", date.iso());
    format!(
        r#"{{"id":"{id}","iCalUId":"ical-{id}","subject":"{subject}","start":{{"dateTime":"{}","timeZone":"{zone}"}},"end":{{"dateTime":"{}","timeZone":"{zone}"}},"isAllDay":false,"isCancelled":false,"showAs":"busy","webLink":"https://outlook.office.com/calendar/item/{id}","onlineMeetingProvider":"teamsForBusiness","onlineMeeting":{{"joinUrl":"https://teams.microsoft.com/l/meetup-join/{id}"}}}}"#,
        at(hours.0),
        at(hours.1)
    )
}

fn wall_calendar(items: &[String]) -> companion::calendar::Calendar {
    let clock = time::clock().unwrap();
    let zone = time::current_zone().unwrap();
    let times =
        companion::calendar::from_wall(&clock.zone, |local| time::to_utc_in(&zone, local).ok());
    let input = format!(r#"{{"value":[{}]}}"#, items.join(","));
    companion::calendar::parse(input.as_bytes(), &times, companion::calendar::Source::Graph)
        .unwrap()
}

/// Event Search hits in Graph's order: subject, UTC start and end, and an
/// optional `iCalUId`.
fn search_hits(
    hits: &[(
        &str,
        companion::calendar::DateTime,
        companion::calendar::DateTime,
        Option<&str>,
    )],
) -> companion::calendar::SearchResults {
    let utc = |at: companion::calendar::DateTime| {
        format!(r#"{{"dateTime":"{}Z","timeZone":"UTC"}}"#, at.iso())
    };
    let items: Vec<String> = hits
        .iter()
        .map(|(subject, start, end, uid)| {
            let uid = uid.map_or_else(String::new, |value| format!(r#","iCalUId":"{value}""#));
            format!(
                r#"{{"hitId":"h","resource":{{"subject":"{subject}","start":{},"end":{},"isAllDay":false{uid}}}}}"#,
                utc(*start),
                utc(*end)
            )
        })
        .collect();
    let input = format!(
        r#"{{"value":[{{"hitsContainers":[{{"hits":[{}],"moreResultsAvailable":false}}]}}]}}"#,
        items.join(",")
    );
    companion::calendar::parse_search(input.as_bytes(), time::to_local).unwrap()
}

fn refreshed(calendar: companion::calendar::Calendar, note: live::Note) -> live::Outcome {
    live::Outcome::Refresh(Ok(live::Agenda {
        cached: false,
        calendar,
        note,
        object: calendar_ui::CalendarUi::TEST_ACCOUNT.to_string(),
    }))
}

fn type_query(ui: &mut calendar_ui::CalendarUi, query: &str) {
    let wide: Vec<u16> = query.encode_utf16().chain([0]).collect();
    // SAFETY: The search edit is live; the text is NUL-terminated.
    assert_ne!(
        unsafe { SetWindowTextW(ui.search_window(), wide.as_ptr()) },
        0
    );
    ui.search_changed().unwrap();
}

#[test]
fn the_launch_reads_the_stored_calendar_only_while_it_is_the_tokens_account() {
    const A: &str = "00000000-0000-4000-8000-00000000000a";
    const B: &str = "00000000-0000-4000-8000-00000000000b";
    let _lock = ui_lock();
    let _environment = LocalAppData::new(std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-launch-read",
        std::process::id()
    )));
    let directory = cache::default_directory().unwrap();
    let today = time::clock().unwrap().now.date;
    let now = time::utc_now().unwrap();
    let one = |id: &str, subject: &str| wall_calendar(&[wall_event(id, subject, today, (13, 14))]);
    let times = companion::calendar::from_utc(Some);
    cache::confirm(&directory, A, || true).unwrap().unwrap();
    cache::write_calendar(
        &directory,
        companion::cache::File::Calendar,
        &one("a1", "Account A planning"),
        now,
    )
    .unwrap();
    // The launch sweep finds the token's account's store...
    let state = cache::retain(
        &directory,
        now,
        Some(A),
        Some(companion::cache::File::Calendar),
    )
    .unwrap();
    assert!(state.owned_by(A));
    // ...then another process switches it to another account and stores
    // that account's events before the first frame reads them.
    cache::confirm(&directory, B, || true).unwrap().unwrap();
    cache::write_calendar(
        &directory,
        companion::cache::File::Calendar,
        &one("b1", "Account B planning"),
        now,
    )
    .unwrap();
    let shown = calendar_ui::stored_calendar(&directory, Some(A), &times).unwrap();
    assert!(shown.is_none(), "another account's events at launch");
    let own = calendar_ui::stored_calendar(&directory, Some(B), &times)
        .unwrap()
        .unwrap();
    assert_eq!(own.events.len(), 1, "the owning account's own launch");
    cache::remove(&directory, companion::cache::File::Calendar).unwrap();
}

#[test]
fn a_refresh_for_another_account_clears_what_was_shown_even_if_the_store_did_not_change() {
    let _lock = ui_lock();
    let _environment = LocalAppData::new(std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-other-account",
        std::process::id()
    )));
    let (window, mut ui) = live_calendar(724);
    let parent = window.0;
    let grid = child(parent, calendar_ui::GRID_ID);
    let status = child(parent, calendar_ui::STATUS_ID);
    let today = time::clock().unwrap().now.date;
    let outside = today
        .monday()
        .unwrap()
        .add_days(companion::sync::WINDOW_DAYS + 1)
        .unwrap();
    let stored = || wall_calendar(&[wall_event("s1", "Stored planning", today, (13, 14))]);
    let fetched = || wall_calendar(&[wall_event("o1", "Seed exchange", outside, (13, 14))]);
    let exchange = |grid| {
        events(grid)
            .iter()
            .any(|value| value.contains("Seed exchange"))
    };
    ui.deliver(refreshed(stored(), live::Note::Stored)).unwrap();
    ui.open_date(outside).unwrap();
    ui.deliver(live::Outcome::Range(outside, Ok(fetched())))
        .unwrap();
    assert!(exchange(grid), "the launch account's fetched days");
    let old = ui.account_tag();
    // Another process already switched the store, so this worker's check
    // (or the fresh-store path) reports no change, but for another account.
    let other = |note| {
        live::Outcome::Refresh(Ok(live::Agenda {
            cached: false,
            calendar: stored(),
            note,
            object: "test-account-b".to_string(),
        }))
    };
    ui.deliver(other(live::Note::Stored)).unwrap();
    assert_ne!(ui.account_tag(), old, "a new account generation");
    assert!(!exchange(grid), "the previous account's fetched days");
    assert!(text(status).contains("account changed"), "{}", text(status));
    // The same account again keeps its state.
    let tag = ui.account_tag();
    ui.deliver(other(live::Note::Stored)).unwrap();
    assert_eq!(ui.account_tag(), tag);
    drop(ui);
}

#[test]
fn search_appends_the_server_tier_after_the_visible_local_matches() {
    let _lock = ui_lock();
    let _environment = LocalAppData::new(std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-tiers",
        std::process::id()
    )));
    let (window, mut ui) = live_calendar(724);
    let parent = window.0;
    let grid = child(parent, calendar_ui::GRID_ID);
    let today = time::clock().unwrap().now.date;
    let store = wall_calendar(&[
        wall_event("g1", "Garden walk", today, (9, 10)),
        wall_event("g2", "Garden tools", today, (11, 12)),
        wall_event("b1", "Board meeting", today, (15, 16)),
    ]);
    let times = |index: usize| (store.events[index].utc_start, store.events[index].utc_end);
    let ((tools_start, tools_end), (board_start, board_end)) = (times(1), times(2));
    let at = |days: i32, hour: u8| companion::calendar::DateTime {
        date: today.add_days(days).unwrap(),
        hour,
        minute: 0,
        second: 0,
    };
    ui.deliver(refreshed(store.clone(), live::Note::Stored))
        .unwrap();
    type_query(&mut ui, "garden");
    // Graph's ranking: a later meeting before an earlier one.
    let results = search_hits(&[
        ("Seed garden swap", at(30, 10), at(30, 11), Some("ical-s1")),
        ("Garden tools", tools_start, tools_end, Some("ical-g2")),
        (
            "Community garden",
            at(-30, 10),
            at(-30, 11),
            Some("ical-s2"),
        ),
        // Matched on a field the local filter doesn't read: kept.
        ("Board meeting", board_start, board_end, Some("ical-b1")),
    ]);
    ui.deliver(live::Outcome::Search(ui.search_generation(), Ok(results)))
        .unwrap();
    let rows = events(grid);
    let order = [
        "Garden walk",
        "Garden tools",
        "Seed garden swap",
        "Community garden",
        "Board meeting",
    ];
    assert_eq!(rows.len(), order.len(), "{rows:?}");
    for (row, subject) in rows.iter().zip(order) {
        assert!(row.contains(subject), "{row:?} should be {subject:?}");
    }
    drop(ui);
}

#[test]
fn a_query_change_clears_the_selection_and_a_refresh_keeps_focus() {
    let _lock = ui_lock();
    let _environment = LocalAppData::new(std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-focus",
        std::process::id()
    )));
    let (window, mut ui) = live_calendar(724);
    let parent = window.0;
    let grid = child(parent, calendar_ui::GRID_ID);
    let today = time::clock().unwrap().now.date;
    let agenda = |early: bool| {
        let mut items = Vec::new();
        if early {
            items.push(wall_event("e0", "Early bird", today, (9, 10)));
        }
        items.push(wall_event("e1", "Stand-up", today, (10, 11)));
        items.push(wall_event("e2", "Design review", today, (13, 14)));
        items.push(wall_event("e3", "Retro", today, (15, 16)));
        wall_calendar(&items)
    };
    ui.deliver(refreshed(agenda(false), live::Note::Stored))
        .unwrap();
    let last = child(grid, calendar_ui::EVENT_ID + 2);
    // SAFETY: The event proxy is a live control of this thread.
    unsafe { SetFocus(last) };
    ui.select_event(calendar_ui::EVENT_ID + 2, last, true)
        .unwrap();
    assert_eq!(ui.selected_subject(), Some("Retro"));
    // A refresh adds an earlier meeting: focus and selection stay on Retro.
    ui.deliver(refreshed(agenda(true), live::Note::Stored))
        .unwrap();
    // SAFETY: GetFocus reads this thread's focus window.
    let focused = unsafe { GetFocus() };
    assert!(!focused.is_null() && text(focused).contains("Retro"));
    assert_eq!(ui.selected_subject(), Some("Retro"));
    // A query change resets the selection to none.
    type_query(&mut ui, "r");
    assert_eq!(ui.selected_subject(), None);
    drop(ui);
}

#[test]
fn a_day_outside_the_store_shows_loading_only_after_50_ms() {
    let _lock = ui_lock();
    let _environment = LocalAppData::new(std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-other-loading",
        std::process::id()
    )));
    let (window, mut ui) = live_calendar(724);
    let parent = window.0;
    let today = time::clock().unwrap().now.date;
    ui.deliver(refreshed(
        wall_calendar(&[wall_event("s1", "Stored planning", today, (13, 14))]),
        live::Note::Stored,
    ))
    .unwrap();
    let outside = today
        .monday()
        .unwrap()
        .add_days(companion::sync::WINDOW_DAYS + 1)
        .unwrap();
    ui.open_date(outside).unwrap();
    assert!(
        !grid_name(parent).contains("Loading"),
        "{}",
        grid_name(parent)
    );
    ui.release_progress().unwrap();
    assert!(
        grid_name(parent).contains("Loading..."),
        "{}",
        grid_name(parent)
    );
    drop(ui);
}

/// The vertical scroll range a list view reports to UI Automation, and its
/// position, in pixels.
fn scroll_range(view: HWND) -> (i32, i32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetScrollInfo, SB_VERT, SCROLLINFO, SIF_PAGE, SIF_POS, SIF_RANGE,
    };
    let mut info = SCROLLINFO {
        cbSize: u32::try_from(std::mem::size_of::<SCROLLINFO>()).unwrap(),
        fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
        ..Default::default()
    };
    // SAFETY: The structure is a writable local with its size set.
    assert_ne!(unsafe { GetScrollInfo(view, SB_VERT, &raw mut info) }, 0);
    let page = i32::try_from(info.nPage).unwrap();
    (info.nMax - info.nMin + 1 - page, info.nPos)
}

/// A wheel turn glides the agenda (docs/ux-spec.md, "Motion"): nothing
/// moves before the first frame, every frame moves the rows' scroll proxy
/// with the rows, the glide ends exactly on the target and then stops
/// animating. A key scroll during the glide wins. Without the system's
/// animation setting the wheel scrolls at once.
#[test]
fn calendar_wheel_glides_with_its_scroll_proxy() {
    let _lock = ui_lock();
    let _environment = LocalAppData::new(std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-glide",
        std::process::id()
    )));
    let (window, mut ui) = live_calendar(520);
    let grid = child(window.0, calendar_ui::GRID_ID);
    let today = time::clock().unwrap().now.date;
    let items: Vec<_> = (8..18)
        .map(|hour| wall_event(&format!("g{hour}"), "Glide", today, (hour, hour + 1)))
        .collect();
    ui.deliver(refreshed(wall_calendar(&items), live::Note::Stored))
        .unwrap();
    ui.set_view(calendar_ui::View::Agenda).unwrap();
    let rows = child(grid, calendar_ui::ROWS_ID);
    ui.scroll_by(-10_000).unwrap();
    let max = ui.max_scroll();
    assert!(max > 60, "the rows overflow");
    let _animations = Animations;
    motion::set_enabled(true);
    motion::set_now(1_000);
    ui.wheel(48).unwrap();
    assert!(ui.animating());
    assert_eq!(
        ui.scroll_position(),
        0,
        "the glide starts on the next frame"
    );
    let mut now = 1_000;
    let mut previous = 0;
    while ui.animating() {
        now += 16;
        ui.animate(now).unwrap();
        let shown = ui.scroll_position();
        assert!(shown >= previous);
        assert_eq!(scroll_range(rows).1, shown, "the proxy moves with the rows");
        previous = shown;
        assert!(now < 2_000, "the glide ends");
    }
    assert_eq!(ui.scroll_position(), 48);
    // A key scroll during a glide ends it where the key put the rows.
    ui.wheel(-48).unwrap();
    ui.animate(now + 16).unwrap();
    ui.scroll_by(-10_000).unwrap();
    assert!(!ui.animate(now + 32).unwrap());
    assert!(!ui.animating());
    assert_eq!(ui.scroll_position(), 0);
    motion::set_enabled(false);
    ui.wheel(48).unwrap();
    assert!(!ui.animating());
    assert_eq!((ui.scroll_position(), scroll_range(rows).1), (48, 48));
}

#[test]
fn agenda_and_results_lists_expose_a_synchronized_scroll_range() {
    use windows_sys::Win32::UI::Controls::{LVN_ENDSCROLL, NMHDR};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SB_PAGEDOWN, WM_VSCROLL};
    let _lock = ui_lock();
    let _environment = LocalAppData::new(
        std::env::temp_dir().join(format!("opencompanion-ui-test-{}-rows", std::process::id())),
    );
    let (window, mut ui) = live_calendar(520);
    let parent = window.0;
    let grid = child(parent, calendar_ui::GRID_ID);
    let today = time::clock().unwrap().now.date;
    let tomorrow = today.next().unwrap();
    let mut items = Vec::new();
    for (index, hour) in (8..16).enumerate() {
        let id = format!("a{index}");
        items.push(wall_event(&id, "Garden shift", today, (hour, hour + 1)));
        let id = format!("b{index}");
        items.push(wall_event(&id, "Garden shift", tomorrow, (hour, hour + 1)));
    }
    ui.deliver(refreshed(wall_calendar(&items), live::Note::Stored))
        .unwrap();
    ui.set_view(calendar_ui::View::Agenda).unwrap();
    let hours = child(grid, calendar_ui::HOURS_ID);
    let rows = child(grid, calendar_ui::ROWS_ID);
    let label = child(grid, calendar_ui::ROWS_ID + 1);
    assert!(
        !visible(hours) && visible(rows),
        "the list's own scroll proxy"
    );
    assert_unpainted(rows);
    assert_unpainted(label);
    assert_eq!(style(rows) & WS_TABSTOP, 0, "the Tab order is unchanged");
    assert_eq!(text(label), "Agenda");
    let check = |ui: &mut calendar_ui::CalendarUi| {
        let max = ui.max_scroll();
        assert!(max > 0, "the rows overflow");
        assert_eq!(scroll_range(rows), (max, ui.scroll_position()), "range");
        ui.scroll_by(40).unwrap();
        assert_eq!(scroll_range(rows).1, ui.scroll_position(), "list follows");
        // Assistive technology scrolls the list; the rows follow.
        let before = ui.scroll_position();
        // SAFETY: A scroll request with scalar arguments to the live list view.
        unsafe { SendMessageW(rows, WM_VSCROLL, SB_PAGEDOWN as usize, 0) };
        let header = NMHDR {
            hwndFrom: rows,
            idFrom: calendar_ui::ROWS_ID,
            code: LVN_ENDSCROLL,
        };
        // SAFETY: The header is a live local that outlives the synchronous call.
        unsafe { ui.notify(&raw const header) }.unwrap();
        assert!(ui.scroll_position() > before, "rows follow the list");
        assert_eq!(scroll_range(rows).1, ui.scroll_position());
        ui.scroll_by(-10_000).unwrap();
    };
    check(&mut ui);
    // Search results: the same proxy, named for them.
    type_query(&mut ui, "garden");
    let mut hits = Vec::new();
    for days in 0..12 {
        let at = |hour| companion::calendar::DateTime {
            date: today.add_days(40 + days).unwrap(),
            hour,
            minute: 0,
            second: 0,
        };
        hits.push(("Garden fair", at(10), at(11), None));
    }
    let generation = ui.search_generation();
    ui.deliver(live::Outcome::Search(generation, Ok(search_hits(&hits))))
        .unwrap();
    ui.see_all().unwrap();
    assert!(!visible(hours) && visible(rows));
    assert_eq!(text(label), "Search results");
    check(&mut ui);
    ui.set_view(calendar_ui::View::Day).unwrap();
    drop(ui);
}

#[test]
fn unavailable_card_actions_are_disabled_not_just_dimmed() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows_sys::Win32::UI::WindowsAndMessaging::{BN_CLICKED, EN_CHANGE};
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    ui.use_live();
    let wide: Vec<u16> = "avery".encode_utf16().chain([0]).collect();
    // SAFETY: The search edit is live; the text is NUL-terminated.
    unsafe { SetWindowTextW(ui.search_window(), wide.as_ptr()) };
    ui.handle(Input::Command {
        id: people_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    assert!(ui.best().is_some());
    // Before this session's account check: contact actions are disabled
    // for UI Automation and the keyboard, and refused if invoked anyway.
    let mail_id = people_app::CARD_ACTION_ID
        + people_app::CARD_ACTIONS
            .iter()
            .position(|action| *action == people_app::CardAction::Mail)
            .unwrap();
    let mail = child(window.0, mail_id);
    // SAFETY: Reads the state of a live child window.
    assert_eq!(unsafe { IsWindowEnabled(mail) }, 0, "Mail is disabled");
    let profile = child(window.0, people_app::BEST_ID);
    // SAFETY: As above.
    assert_ne!(unsafe { IsWindowEnabled(profile) }, 0, "the profile stays");
    let status = ui.status();
    ui.handle(Input::Command {
        id: mail_id,
        notification: BN_CLICKED,
        control: mail,
    })
    .unwrap();
    assert_eq!(ui.status(), status, "a disabled action does nothing");
}

/// The freeze works: a golden matches itself, and a change the size of
/// one character fails the comparison.
#[test]
fn golden_comparison_rejects_a_changed_character() {
    let (width, height, mut pixels) =
        golden::decode(&golden::directory().join("calendar-light.png")).unwrap();
    assert_eq!(
        golden::compare("calendar-light", width, height, &pixels),
        Ok(())
    );
    let stride = usize::try_from(width).unwrap() * 4;
    for y in 200..210 {
        for x in 100..106 {
            let index = y * stride + x * 4;
            pixels[index] = pixels[index].wrapping_add(128);
        }
    }
    let error = golden::compare("calendar-light", width, height, &pixels).unwrap_err();
    assert!(error.contains("60 pixels differ"), "{error}");
    assert!(
        golden::compare("calendar-unknown", width, height, &pixels)
            .unwrap_err()
            .contains("no golden")
    );
}

/// The harness pins the regional format and time zone on every machine.
/// Strict rendered-pixel comparisons also require the recorded fonts/icons.
#[test]
fn the_harness_pins_the_locale_and_time_zone() {
    let _lock = ui_lock();
    let clock = time::clock().unwrap();
    assert_eq!(clock.zone, golden::ZONE);
    // 09:30 UTC on 10 November is 10:30 in Central European time.
    assert_eq!((clock.now.hour, clock.now.minute), (10, 30));
    let date = companion::calendar::Date::new(2026, 11, 10).unwrap();
    assert_eq!(
        time::date(date).unwrap(),
        time::date_in(golden::LOCALE, date).unwrap()
    );
    assert_eq!(time::first_weekday(), 0, "nb-NO weeks start on Monday");
    if golden::comparing() {
        assert_eq!(golden::machine_matches(), Ok(()));
    }
}

fn signed_out_screen<M>(parent: HWND, (width, _): (i32, i32)) -> signed_out::Gate<M>
where
    M: app::Module + signed_out::Branded,
    M::Error: From<chrome::Error>,
{
    let width = u32::try_from(width).unwrap();
    signed_out::Gate::<M>::signed_out(parent, width, 96).unwrap()
}

/// The children of `parent`, in Z order.
fn children(parent: HWND) -> Vec<HWND> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GW_CHILD, GW_HWNDNEXT, GetWindow};
    let mut found = Vec::new();
    // SAFETY: Reads the live test window's child list on its own thread.
    let mut current = unsafe { GetWindow(parent, GW_CHILD) };
    while !current.is_null() {
        found.push(current);
        // SAFETY: As above, for the next sibling.
        current = unsafe { GetWindow(current, GW_HWNDNEXT) };
    }
    found
}

/// Release builds without a token source, or whose token cannot be read,
/// show the signed-out screen; debug and test builds keep the sample data
/// and never read a token to decide.
#[test]
fn reopening_respects_dataset_freshness_limits() {
    let _lock = ui_lock();
    let now = fixed_now();
    let date = |seconds| companion::calendar::DateTime::from_seconds(seconds);
    for ttl in [
        companion::sync::FILES_TTL_SECONDS,
        companion::sync::PEOPLE_TTL_SECONDS,
    ] {
        assert!(app::refresh_fresh(date(now - ttl + 1), ttl));
        assert!(!app::refresh_fresh(date(now - ttl), ttl));
        assert!(!app::refresh_fresh(date(now + 1), ttl));
        assert!(!app::refresh_fresh(None, ttl));
    }
}

#[test]
fn only_release_builds_without_a_token_choose_the_signed_out_screen() {
    use signed_out::choose;
    let unread = || -> bool { panic!("the token is read only when it decides") };
    assert!(!choose(true, true, unread));
    assert!(!choose(true, false, unread));
    assert!(choose(false, false, unread));
    assert!(!choose(false, true, || true));
    assert!(choose(false, true, || false));
    // Ordinary test builds keep samples; testers still require a usable file.
    #[cfg(not(any(feature = "tester-token", feature = "broker-auth")))]
    assert!(!signed_out::shown());
    #[cfg(feature = "broker-auth")]
    {
        assert!(std::env::var_os("OPENCOMPANION_DEV_TOKEN").is_none());
        assert!(signed_out::shown());
    }
    #[cfg(feature = "tester-token")]
    {
        let sibling = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join("graph.token");
        assert!(
            !sibling.exists(),
            "Do not place credentials beside test executables"
        );
        assert!(signed_out::shown());
    }
    // No build can sign in interactively before WAM.
    assert!(!token::interactive_available());
    assert!(matches!(
        token::interactive(ptr::null_mut()),
        Err(companion::token::Error::Unavailable)
    ));
}

#[cfg(all(feature = "broker-auth", not(feature = "native-auth")))]
#[test]
fn undecodable_broker_token_opens_calendar_without_cached_data() {
    const MARKER: &str = "OPENCOMPANION_TEST_UNDECODABLE_CHILD";
    if std::env::var_os(MARKER).is_none() {
        let root = cache::new_test_local_app_data_root().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "undecodable_broker_token_opens_calendar_without_cached_data",
            ])
            .env(MARKER, "1")
            .env("OPENCOMPANION_DEV_TOKEN", "e30.e30.sig")
            .env("OPENCOMPANION_BROKER_EXPIRES", "4102444800")
            .env("LOCALAPPDATA", &root)
            .env(cache::TEST_LOCAL_APP_DATA_ENV, &root)
            .output()
            .unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    token::initialize_broker().unwrap();
    let window = signed_out_parent(450, 724);
    let ui = calendar_ui::CalendarUi::new(window.0, 450, 724, 96).unwrap();
    assert!(ui.awaiting_account_confirmation());
    token::clear_broker();
}

#[cfg(not(any(
    feature = "native-auth",
    feature = "broker-auth",
    feature = "tester-token"
)))]
#[test]
fn development_identity_fixture_workflow_keeps_intentional_samples() {
    const MARKER: &str = "OPENCOMPANION_TEST_DEVELOPMENT_FIXTURE";
    if std::env::var_os(MARKER).is_none() {
        let root = cache::new_test_local_app_data_root().unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "development_identity_fixture_workflow_keeps_intentional_samples",
            ])
            .env(MARKER, "1")
            .env_remove("OPENCOMPANION_DEV_TOKEN")
            .env("LOCALAPPDATA", &root)
            .env(cache::TEST_LOCAL_APP_DATA_ENV, &root)
            .output()
            .unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            output.status.success(),
            "stdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let _lock = ui_lock();
    assert!(!signed_out::shown());
    let window = signed_out_parent(450, 724);
    let mut ui = calendar_ui::CalendarUi::new(window.0, 450, 724, 96).unwrap();
    assert!(!ui.shows_content());
    ui.refresh().unwrap();
    assert!(ui.shows_content());
    assert!(
        events(child(window.0, calendar_ui::GRID_ID))
            .iter()
            .any(|text| text.contains("Planning the community garden"))
    );
    assert!(text(child(window.0, calendar_ui::STATUS_ID)).contains("Synthetic fixture"));
    drop(ui);
    drop(window);

    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("OpenCompanion");
    assert!(root.join(companion::cache::File::Fixture.name()).exists());
    assert!(!root.join(companion::cache::File::Calendar.name()).exists());
    let window = signed_out_parent(450, 724);
    let ui = calendar_ui::CalendarUi::new(window.0, 450, 724, 96).unwrap();
    assert!(
        ui.shows_content(),
        "the synthetic fixture cache was not reused"
    );
}

#[cfg(all(
    feature = "broker-auth",
    not(any(feature = "native-auth", feature = "tester-token"))
))]
#[test]
fn authenticated_calendar_never_substitutes_a_fixture_for_its_account() {
    use app::Module;
    const MARKER: &str = "OPENCOMPANION_TEST_FIXTURE_ISOLATION";
    const OWNER: &str = "00000000-0000-4000-8000-00000000000a";
    const OTHER: &str = "00000000-0000-4000-8000-00000000000b";
    if std::env::var_os(MARKER).is_none() {
        let root = cache::new_test_local_app_data_root().unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "authenticated_calendar_never_substitutes_a_fixture_for_its_account",
            ])
            .env(MARKER, "1")
            .env("OPENCOMPANION_DEV_TOKEN", "e30.e30.sig")
            .env("OPENCOMPANION_BROKER_EXPIRES", "4102444800")
            .env("OPENCOMPANION_BROKER_OBJECT", OWNER)
            .env("OPENCOMPANION_BROKER_TENANT", OTHER)
            .env("OPENCOMPANION_BROKER_ID_EXPIRES", "4102444800")
            .env("LOCALAPPDATA", &root)
            .env(cache::TEST_LOCAL_APP_DATA_ENV, &root)
            .output()
            .unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            output.status.success(),
            "stdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let _lock = ui_lock();
    token::initialize_broker().unwrap();
    let directory = cache::default_directory().unwrap();
    let today = time::clock().unwrap().now.date;
    let now = time::utc_now().unwrap();
    let sample = wall_calendar(&[wall_event("sample", "Fixture marker", today, (13, 14))]);
    let owned = wall_calendar(&[wall_event("owned", "Own marker", today, (15, 16))]);
    cache::write_calendar(&directory, companion::cache::File::Fixture, &sample, now).unwrap();
    cache::confirm(&directory, OWNER, || true).unwrap().unwrap();
    cache::write_calendar(&directory, companion::cache::File::Calendar, &owned, now).unwrap();

    let window = signed_out_parent(450, 724);
    let ui = calendar_ui::CalendarUi::new(window.0, 450, 724, 96).unwrap();
    assert!(ui.shows_content());
    let shown = events(child(window.0, calendar_ui::GRID_ID));
    assert!(shown.iter().any(|text| text.contains("Own marker")));
    assert!(!shown.iter().any(|text| text.contains("Fixture marker")));
    drop(ui);
    drop(window);

    cache::remove(&directory, companion::cache::File::Calendar).unwrap();
    let window = signed_out_parent(450, 724);
    let ui = calendar_ui::CalendarUi::new(window.0, 450, 724, 96).unwrap();
    assert!(
        !ui.shows_content(),
        "a missing account cache used the fixture"
    );
    drop(ui);
    drop(window);

    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("OpenCompanion");
    assert!(root.join(companion::cache::File::Fixture.name()).exists());
    std::fs::write(
        root.join(companion::cache::File::Calendar.name()),
        b"corrupt",
    )
    .unwrap();
    let window = signed_out_parent(450, 724);
    let ui = calendar_ui::CalendarUi::new(window.0, 450, 724, 96).unwrap();
    assert!(
        !ui.shows_content(),
        "a corrupt account cache used the fixture"
    );
    drop(ui);
    drop(window);

    cache::confirm(&directory, OTHER, || true).unwrap().unwrap();
    cache::write_calendar(&directory, companion::cache::File::Fixture, &sample, now).unwrap();
    cache::write_calendar(&directory, companion::cache::File::Calendar, &owned, now).unwrap();
    let window = signed_out_parent(450, 724);
    let ui = calendar_ui::CalendarUi::new(window.0, 450, 724, 96).unwrap();
    assert!(!ui.shows_content(), "another account's cache was shown");
    drop(ui);
    drop(window);

    token::clear_broker();
    let window = signed_out_parent(450, 724);
    let gate = signed_out::Gate::<calendar_ui::CalendarUi>::create(window.0, 450, 724, 96).unwrap();
    assert!(matches!(gate, signed_out::Gate::SignedOut(_)));
}

#[cfg(any(feature = "tester-token", feature = "broker-auth"))]
#[test]
fn tester_signed_out_creation_never_substitutes_fixtures_when_input_is_lost() {
    use app::Module;
    let sibling = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join("graph.token");
    assert!(
        !sibling.exists(),
        "Do not place credentials beside test executables"
    );
    let _lock = ui_lock();
    let calendar = signed_out_parent(450, 724);
    assert!(calendar_ui::CalendarUi::create(calendar.0, 450, 724, 96).is_err());
    let files = signed_out_parent(550, 725);
    assert!(files_app::FilesUi::create(files.0, 550, 725, 96).is_err());
    let people = signed_out_parent(450, 724);
    assert!(people_app::PeopleUi::create(people.0, 450, 724, 96).is_err());
}

/// The screen is the app's header, a heading, an explanation and a Sign in
/// button and Quit button; no rows, cached or sample data are present,
/// the button is disabled for Tab, UI Automation and dispatch, and focus
/// starts on the heading.
#[test]
fn the_signed_out_screen_names_its_parts_and_refuses_sign_in_until_wam() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled};
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;
    let _lock = ui_lock();
    let window = signed_out_parent(450, 724);
    let parent = window.0;
    let mut screen = signed_out_screen::<calendar_ui::CalendarUi>(parent, (450, 724));
    let heading = child(parent, signed_out::HEADING_ID);
    let explanation = child(parent, signed_out::EXPLANATION_ID);
    let button = child(parent, signed_out::BUTTON_ID);
    let quit = child(parent, signed_out::QUIT_ID);
    assert_eq!(children(parent).len(), 4, "only the screen's proxies");
    assert_eq!(text(quit), "Quit");
    assert_eq!(unsafe { IsWindowEnabled(quit) }, 1);
    assert!(screen.restart_on_activation());
    assert_eq!(text(heading), "Sign in to see your calendar");
    let said = text(explanation);
    if cfg!(feature = "tester-token") {
        assert!(said.contains("graph.token beside this app"), "{said}");
        assert!(said.contains("cannot sign in or refresh tokens"), "{said}");
    } else if cfg!(feature = "broker-auth") {
        assert!(said.contains("Windows broker"), "{said}");
        assert!(said.contains("Sample data is disabled"), "{said}");
    } else {
        assert!(said.contains("work or school account"), "{said}");
        assert!(said.contains("Windows sign-in support"), "{said}");
    }
    assert_eq!(text(button), "Sign in");
    for proxy in [heading, explanation, button, quit] {
        assert!(visible(proxy));
        assert_ne!(extended_style(proxy) & WS_EX_TRANSPARENT, 0);
    }
    assert_ne!(style(button) & WS_DISABLED, 0);
    // SAFETY: Reads the state of this test's live control.
    assert_eq!(unsafe { IsWindowEnabled(button) }, 0);
    // SAFETY: Reads the dialog navigation order of the live test window.
    let first = unsafe { GetNextDlgTabItem(parent, ptr::null_mut(), 0) };
    assert_ne!(first, button, "Tab must skip the disabled button");
    assert_eq!(screen.initial_focus(), heading);
    assert_eq!(screen.parent_window(), parent);
    assert!(screen.has_content());
    assert!(!screen.clear_search().unwrap());
    // A click that reaches dispatch anyway is refused, even when something
    // re-enabled the control: no build has interactive sign-in yet.
    let click = Input::Command {
        id: signed_out::BUTTON_ID,
        notification: BN_CLICKED,
        control: button,
    };
    screen.handle(click).unwrap();
    assert_eq!(screen.sign_in_attempts(), Some(0));
    screen
        .handle(Input::Command {
            id: signed_out::QUIT_ID,
            notification: BN_CLICKED,
            control: quit,
        })
        .unwrap();
    let mut quit_message = MSG::default();
    assert_ne!(
        unsafe {
            PeekMessageW(
                &raw mut quit_message,
                parent,
                chrome::QUIT_MESSAGE,
                chrome::QUIT_MESSAGE,
                PM_REMOVE,
            )
        },
        0,
        "Quit must post the shell's exit message"
    );
    // SAFETY: Enables this test's live control.
    unsafe { EnableWindow(button, 1) };
    screen.handle(click).unwrap();
    assert_eq!(screen.sign_in_attempts(), Some(0));
    // Layout keeps the proxies over what is drawn.
    screen.handle(Input::Layout(450 * 2, 724 * 2, 192)).unwrap();
    let mut corner = windows_sys::Win32::Foundation::POINT {
        x: rectangle(button).left,
        y: rectangle(button).top,
    };
    // SAFETY: Converts one point for this test's live window.
    unsafe { windows_sys::Win32::Graphics::Gdi::ScreenToClient(parent, &raw mut corner) };
    assert_eq!((corner.x, corner.y), (2 * 32, 2 * signed_out::button_top()));
    // The other apps say what they show.
    let files = signed_out_parent(550, 725);
    let _files = signed_out_screen::<files_app::FilesUi>(files.0, (550, 725));
    assert_eq!(
        text(child(files.0, signed_out::HEADING_ID)),
        "Sign in to see your files"
    );
    let people = signed_out_parent(450, 724);
    let _people = signed_out_screen::<people_app::PeopleUi>(people.0, (450, 724));
    assert_eq!(
        text(child(people.0, signed_out::HEADING_ID)),
        "Sign in to see people"
    );
}

/// Golden renders of each app's signed-out screen in light, dark and high
/// contrast.
#[test]
fn signed_out_screens_render_in_light_dark_and_high_contrast() {
    let _lock = ui_lock();
    let region = user_locale();
    for (dark, contrast, variant) in [
        (false, false, "light"),
        (true, false, "dark"),
        (false, true, "contrast"),
    ] {
        let theme = theme(dark, contrast);
        let window = signed_out_parent(450, 724);
        let screen = signed_out_screen::<calendar_ui::CalendarUi>(window.0, (450, 724));
        render_module(
            &screen,
            window.0,
            theme,
            (450, 724),
            &format!("calendar-signedout-{variant}"),
        );
        let window = signed_out_parent(550, 725);
        let screen = signed_out_screen::<files_app::FilesUi>(window.0, (550, 725));
        render_module(
            &screen,
            window.0,
            theme,
            (550, 725),
            &format!("files-signedout-{variant}-{region}"),
        );
        let window = signed_out_parent(450, 724);
        let screen = signed_out_screen::<people_app::PeopleUi>(window.0, (450, 724));
        render_module(
            &screen,
            window.0,
            theme,
            (450, 724),
            &format!("people-signedout-{variant}-{region}"),
        );
    }
}

/// UI Automation reads the heading and explanation, and reports the Sign in
/// button as a disabled, unfocusable button with its explanation.
#[test]
#[ignore = "requires a connected Windows desktop"]
fn the_signed_out_screen_reads_as_heading_text_and_a_disabled_button() {
    let _lock = ui_lock();
    // SAFETY: Initializes COM for the annotation service on this test
    // thread, as the shell does; balanced below.
    let com_ready = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    } >= 0;
    let window = signed_out_parent(450, 724);
    let screen = signed_out_screen::<calendar_ui::CalendarUi>(window.0, (450, 724));
    let (heading, explanation, button) = (
        child(window.0, signed_out::HEADING_ID),
        child(window.0, signed_out::EXPLANATION_ID),
        child(window.0, signed_out::BUTTON_ID),
    );
    let script = format!(
        r"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName UIAutomationClientsideProviders
$references = @(
    [System.Windows.Automation.ClientSettings].Assembly.Location,
    [System.Windows.Automation.ClientSideProviderDescription].Assembly.Location,
    [UIAutomationClientsideProviders.UIAutomationClientSideProviders].Assembly.Location
) | Select-Object -Unique
Add-Type -TypeDefinition @'
using System.Runtime.CompilerServices;
public static class SignedOutProbeStartup {{
    [MethodImpl(MethodImplOptions.NoInlining)]
    public static void RegisterDefaults() {{
        System.Windows.Automation.ClientSettings.RegisterClientSideProviders(
            UIAutomationClientsideProviders.UIAutomationClientSideProviders.ClientSideProviderDescriptionTable);
    }}
}}
'@ -ReferencedAssemblies $references
[SignedOutProbeStartup]::RegisterDefaults()
function Element($handle) {{
    [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]::new($handle))
}}
foreach ($handle in @({heading}, {explanation}, {button})) {{
    $element = (Element $handle).Current
    Write-Output ('Element: ' + $element.ControlType.ProgrammaticName + '|' + $element.Name +
        '|' + $element.IsEnabled + '|' + $element.IsKeyboardFocusable + '|' + $element.HelpText)
}}
",
        heading = heading as usize,
        explanation = explanation as usize,
        button = button as usize,
    );
    let mut process = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while process.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "UI Automation probe timed out");
        // UI Automation queries the test's windows on this thread.
        pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = process.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{said}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lines: Vec<&str> = said
        .lines()
        .filter(|line| line.starts_with("Element: "))
        .collect();
    assert_eq!(lines.len(), 3, "{said}");
    assert!(
        lines[0].contains("ControlType.Text|Sign in to see your calendar|True"),
        "{said}"
    );
    assert!(
        lines[1].contains("ControlType.Text|") && lines[1].contains("work or school"),
        "{said}"
    );
    assert!(
        lines[2].starts_with("Element: ControlType.Button|Sign in|False|False|")
            && lines[2].contains("Windows sign-in support"),
        "{said}"
    );
    drop(screen);
    drop(window);
    if com_ready {
        // SAFETY: Balances the successful CoInitializeEx above, after the
        // annotation service is released.
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    }
}

#[test]
fn an_account_check_held_back_by_the_shared_wait_says_graph_is_busy_not_failed() {
    use people_app::Which;
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    let wait =
        Cause::Deferred(companion::calendar::DateTime::parse("2030-05-14T10:15:00").unwrap());
    ui.receive_for_test(ui.account_tag(), people_net::Outcome::Account(Err(wait)));
    let status = ui.status();
    assert!(
        status.starts_with("Microsoft Graph is busy until ")
            && status.ends_with(" \u{b7} actions return after it answers"),
        "{status}"
    );
    assert!(!status.contains("Couldn't confirm"), "{status}");
    // Actions stay off all the same.
    let before = ui.favorite_ids().to_vec();
    let id = ui.list(Which::Top).list().row(0).unwrap().id.clone();
    ui.focus_in(Which::Top, &id);
    ui.toggle_focused();
    assert_eq!(ui.favorite_ids(), before);
}

#[test]
fn a_throttled_people_account_check_shows_the_graph_busy_reason() {
    use people_app::Which;
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Err(Cause::Http(429))),
    );
    let status = ui.status();
    assert!(
        status.starts_with("Microsoft Graph is busy")
            && status.ends_with(" \u{b7} account not confirmed"),
        "{status}"
    );
    let before = ui.favorite_ids().to_vec();
    let id = ui.list(Which::Top).list().row(0).unwrap().id.clone();
    ui.focus_in(Which::Top, &id);
    ui.toggle_focused();
    assert_eq!(ui.favorite_ids(), before);
}

#[test]
fn files_rows_kept_through_the_shared_wait_say_when_actions_return() {
    let _lock = ui_lock();
    let (_window, mut ui) = files_view();
    ui.use_live();
    let wait =
        Cause::Deferred(companion::calendar::DateTime::parse("2030-05-14T10:15:00").unwrap());
    ui.receive_for_test(ui.account_tag(), files_net::Outcome::Feed(Err(wait)));
    let status = ui.status();
    assert!(
        status.starts_with("Microsoft Graph is busy until ")
            && status.ends_with(" \u{b7} actions return after it answers"),
        "{status}"
    );
    ui.focus_first_file();
    assert!(!ui.copy_available(), "a kept row offered Copy link");
}

#[test]
fn retry_deadlines_are_bounded_and_never_earlier_than_the_shared_wait() {
    let _lock = ui_lock();
    let (window, _ui) = files_view();
    let mut retries = app::Retries::default();
    let now = time::utc_now().unwrap().seconds();
    let deadline = companion::calendar::DateTime::from_seconds(now + 90).unwrap();
    assert!(
        retries
            .record(window.0, 0, 7, Cause::Deferred(deadline))
            .unwrap()
    );
    assert!(retries.deadline(0).unwrap() > deadline.seconds());
    assert_eq!(retries.take_due(deadline.seconds() - 1, 0), None);
    let extended = companion::calendar::DateTime::from_seconds(now + 120).unwrap();
    assert!(
        retries
            .record(window.0, 0, 7, Cause::Deferred(extended))
            .unwrap()
    );
    assert!(retries.deadline(0).unwrap() > extended.seconds());
    assert_eq!(retries.take_due(retries.deadline(0).unwrap(), 0), Some(7));
    retries.clear(0);
    let mut previous = 0;
    for _ in 0..4 {
        assert!(retries.record(window.0, 0, 7, Cause::Http(503)).unwrap());
        let next = retries.deadline(0).unwrap();
        assert!(next > previous);
        previous = next;
        assert_eq!(retries.take_due(next, 0), Some(7));
    }
    assert!(!retries.record(window.0, 0, 7, Cause::Http(503)).unwrap());
    assert!(!retries.record(window.0, 0, 7, Cause::Local).unwrap());
}

#[test]
fn calendar_category_retry_respects_wait_and_account_reset() {
    let _lock = ui_lock();
    let (window, files) = files_view();
    drop(files);
    let mut ui = calendar_ui::CalendarUi::new(window.0, 450, 724, 96).unwrap();
    ui.use_live().unwrap();
    let deadline =
        companion::calendar::DateTime::from_seconds(time::utc_now().unwrap().seconds() + 120)
            .unwrap();
    ui.deliver(live::Outcome::Categories(Err(Cause::Deferred(deadline))))
        .unwrap();
    assert!(ui.pending_retry_for_test(5));
    assert!(ui.retry_deadline_for_test(5).unwrap() > deadline.seconds());
    ui.make_category_retry_due_for_test();
    ui.retry_timer().unwrap();
    assert!(!ui.pending_retry_for_test(5), "the category retry is independent of detail retries");
    ui.deliver(live::Outcome::Categories(Err(Cause::Deferred(deadline))))
        .unwrap();
    assert!(ui.pending_retry_for_test(5));
    ui.deliver(live::Outcome::RefreshFailure(
        Cause::Local,
        String::from("new-account"),
        live::Note::AccountChanged,
    ))
    .unwrap();
    assert!(!ui.pending_retry_for_test(5));
}

#[test]
fn paused_calendar_range_rekeys_pending_retry_without_restarting_its_wait() {
    let _lock = ui_lock();
    let (window, files) = files_view();
    drop(files);
    let mut ui = calendar_ui::CalendarUi::new(window.0, 450, 724, 96).unwrap();
    ui.use_live().unwrap();
    let first = companion::calendar::Date::new(2026, 1, 1).unwrap();
    let next = companion::calendar::Date::new(2026, 1, 2).unwrap();
    ui.queue_range_retry_for_test(first, Cause::Http(429));
    let (deadline, old_key, attempts) = ui.range_retry_state_for_test();
    assert_eq!(old_key, usize::try_from(first.days() + 719_468).unwrap());
    assert_eq!(attempts, 1);

    ui.pause_range_for_test(next);
    let (new_deadline, new_key, attempts) = ui.range_retry_state_for_test();
    assert_eq!(new_deadline, deadline);
    assert_eq!(new_key, usize::try_from(next.days() + 719_468).unwrap());
    assert_eq!(attempts, 0);
}

#[test]
fn fresh_people_account_retry_waits_while_minimized_and_confirms_before_actions() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SW_MINIMIZE, SW_RESTORE, ShowWindow, WM_TIMER,
    };
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    ui.use_live();
    ui.mark_fresh_for_test();
    ui.intercept_enrichments_for_test();
    // SAFETY: This test owns the window.
    unsafe { ShowWindow(window.0, SW_MINIMIZE) };
    let now = time::utc_now().unwrap();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Err(Cause::Deferred(now))),
    );
    assert!(ui.pending_retry_for_test(0));
    ui.retry_for_test(0);
    ui.handle(Input::Message {
        message: WM_TIMER,
        wparam: app::RETRY_TIMER,
        lparam: 0,
    })
    .unwrap();
    assert_eq!(ui.enrichments_for_test(), 0);
    assert!(ui.pending_retry_for_test(0));
    // SAFETY: This test owns the window.
    unsafe { ShowWindow(window.0, SW_RESTORE) };
    ui.reopen().unwrap();
    assert_eq!(ui.enrichments_for_test(), 0);
    ui.handle(Input::Message {
        message: WM_TIMER,
        wparam: app::RETRY_TIMER,
        lparam: 0,
    })
    .unwrap();
    assert_eq!(ui.enrichments_for_test(), 1);
    assert!(!ui.pending_retry_for_test(0));
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-1"), false))),
    );
    assert!(!ui.status().contains("actions return after"));
    assert!(
        !ui.status().contains("busy"),
        "a successful account retry must settle"
    );
}

#[test]
fn minimized_people_workers_stop_before_opening_a_session() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_MINIMIZE, ShowWindow};
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    unsafe { ShowWindow(window.0, SW_MINIMIZE) };
    assert!(matches!(
        people_net::preload(None, window.0 as usize, &worker::AccountGate::new(0), 0),
        people_net::Outcome::Paused
    ));
    let asked = people_net::Enrich {
        addresses: vec![String::from("person@example.invalid")],
        presence_ids: Vec::new(),
        contacts: Vec::new(),
        object: String::new(),
        photos: Vec::new(),
        confirm: true,
        profile: None,
        refresh_data: true,
    };
    assert!(matches!(
        people_net::enrich(
            None,
            (window.0 as usize, 0),
            &asked,
            &worker::AccountGate::new(0),
            None
        ),
        people_net::Outcome::AccountPaused
    ));
    ui.use_live();
    ui.set_enrichment_running_for_test(1);
    ui.receive_for_test(ui.account_tag(), people_net::Outcome::AccountPaused);
    assert_eq!(ui.enrichment_running_for_test(), 0);
    assert!(ui.pending_retry_for_test(0));
}

#[test]
fn people_photo_throttle_schedules_one_relevant_enrichment_retry() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_TIMER;
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.intercept_enrichments_for_test();
    let account = ui.account_tag();
    ui.receive_for_test(account, people_net::Outcome::PhotoFailure(Cause::Http(503)));
    ui.receive_for_test(
        account,
        people_net::Outcome::Schedules(Err(Cause::Deferred(time::utc_now().unwrap()))),
    );
    assert!(ui.pending_retry_for_test(3));
    ui.retry_for_test(3);
    ui.handle(Input::Message {
        message: WM_TIMER,
        wparam: app::RETRY_TIMER,
        lparam: 0,
    })
    .unwrap();
    assert_eq!(ui.enrichments_for_test(), 1);
    assert!(!ui.pending_retry_for_test(3));
}

#[test]
fn people_discards_old_account_when_preload_stops_after_confirmation() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    let old = ui.account_tag();
    assert!(!ui.list(people_app::Which::Top).list().is_empty());
    ui.receive_for_test(
        old,
        people_net::Outcome::PreloadStopped {
            object: String::from("new-account"),
            changed: true,
            cause: Some(Cause::Http(429)),
        },
    );
    assert_ne!(ui.account_tag(), old);
    assert!(ui.list(people_app::Which::Top).list().is_empty());
    assert!(ui.pending_retry_for_test(0));
}

#[test]
fn files_discards_previous_account_when_feed_is_throttled_after_confirmation() {
    let _lock = ui_lock();
    let (_window, mut ui) = files_view();
    ui.use_live();
    let old = ui.account_tag();
    assert!(!ui.feed_list().list().is_empty());
    ui.receive_for_test(
        old,
        files_net::Outcome::FeedStopped(
            files_net::Loaded {
                fetched: None,
                files: None,
                address: None,
                object: String::from("new-account"),
                confirmed: true,
                stored: false,
                changed: true,
            },
            Cause::Http(429),
        ),
    );
    assert_ne!(ui.account_tag(), old);
    assert!(ui.feed_list().list().is_empty());
    assert!(ui.pending_retry_for_test(0));
}

#[test]
fn files_retries_the_current_failed_page_and_discards_superseded_work() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EN_CHANGE, WM_TIMER};
    let _lock = ui_lock();
    let (_window, mut ui) = files_view();
    ui.use_live();
    ui.intercept_searches_for_test();
    confirm_files(&mut ui);
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("garden")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    let generation = ui.query_generation();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Search(
            generation,
            Ok(files_net::Found {
                files: Vec::new(),
                partial: true,
                hit_count: 25,
                address: None,
                correction: None,
            }),
        ),
    );
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::SearchPage(generation, 25, Err(Cause::Http(429))),
    );
    assert!(ui.pending_retry_for_test(1));
    ui.retry_for_test(1);
    ui.handle(Input::Message {
        message: WM_TIMER,
        wparam: app::RETRY_TIMER,
        lparam: 0,
    })
    .unwrap();
    assert_eq!(ui.intercepted_searches_for_test(), &[25]);
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::SearchPage(generation, 25, Err(Cause::Http(429))),
    );
    assert!(ui.pending_retry_for_test(1));
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("other")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    assert!(!ui.pending_retry_for_test(1));
}

#[test]
fn calendar_queues_throttles_but_not_local_failures() {
    let _lock = ui_lock();
    let (window, files) = files_view();
    drop(files);
    let mut ui = calendar_ui::CalendarUi::new(window.0, 450, 724, 96).unwrap();
    ui.use_live().unwrap();
    ui.deliver(live::Outcome::Refresh(Err(Cause::Http(429))))
        .unwrap();
    assert!(ui.pending_retry_for_test(0));
    ui.deliver(live::Outcome::Refresh(Err(Cause::Local)))
        .unwrap();
    assert!(!ui.pending_retry_for_test(0));
}

#[test]
fn calendar_delta_throttle_keeps_the_confirmed_account_for_its_retry() {
    let _lock = ui_lock();
    let (window, files) = files_view();
    drop(files);
    let mut ui = calendar_ui::CalendarUi::new(window.0, 450, 724, 96).unwrap();
    ui.use_live().unwrap();
    let old = ui.account_tag();
    let deadline =
        companion::calendar::DateTime::from_seconds(time::utc_now().unwrap().seconds() + 120)
            .unwrap();

    ui.deliver(live::Outcome::RefreshFailure(
        Cause::Deferred(deadline),
        String::from("confirmed-account"),
        live::Note::AccountChanged,
    ))
    .unwrap();

    assert_ne!(ui.account_tag(), old);
    assert_eq!(ui.account_owner_for_test(), Some("confirmed-account"));
    assert!(!ui.shows_content());
    assert!(ui.pending_retry_for_test(0));
    assert!(
        ui.retry_deadline_for_test(0).unwrap() > deadline.seconds(),
        "Calendar retained the recorded Retry-After deadline"
    );
}

#[test]
fn minimized_jobs_pause_before_any_graph_session_for_all_companions() {
    use core::sync::atomic::AtomicU32;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_MINIMIZE, ShowWindow};
    let _lock = ui_lock();
    let (window, _ui) = files_view();
    unsafe { ShowWindow(window.0, SW_MINIMIZE) };
    let owner = window.0 as usize;
    let now = time::utc_now().unwrap();
    let calendar_window = live::Window {
        monday: now.date.monday().unwrap(),
        start: now,
        end: now,
    };
    assert!(matches!(
        live::run_for_test(
            window.0,
            live::Job::Refresh {
                window: calendar_window,
                zone: String::new(),
                gate: worker::AccountGate::new(0),
                tag: 0,
            }
        ),
        live::Outcome::Paused(live::Paused::Refresh(None))
    ));
    assert!(matches!(
        live::run_for_test(
            window.0,
            live::Job::Search {
                query: String::from("meeting"),
                generation: 7,
            }
        ),
        live::Outcome::Paused(live::Paused::Search(7))
    ));
    assert!(matches!(
        live::run_for_test(
            window.0,
            live::Job::Range {
                first: now.date,
                start: now,
                end: now,
            }
        ),
        live::Outcome::Paused(live::Paused::Range(_))
    ));
    assert!(matches!(
        live::run_for_test(
            window.0,
            live::Job::Detail {
                generation: 7,
                index: 4,
                start: now,
                end: now,
            }
        ),
        live::Outcome::Paused(live::Paused::Detail(7, 4))
    ));
    assert!(matches!(
        live::run_for_test(window.0, live::Job::Photo),
        live::Outcome::Paused(live::Paused::Photo)
    ));
    assert!(matches!(
        files_net::refresh(None, true, owner, &worker::AccountGate::new(0), 0),
        files_net::Outcome::PausedFeed(None)
    ));
    assert!(matches!(
        files_net::search(
            None,
            (7, &AtomicU32::new(7), 25, owner),
            "report",
            (None, None, None),
            None,
            None
        ),
        files_net::Outcome::PausedSearch(7, 25)
    ));
    assert!(matches!(
        files_net::people(None, 7, "name", owner),
        files_net::Outcome::PausedPeople(7)
    ));
    assert!(matches!(
        files_net::photo(None, owner),
        files_net::Outcome::PausedPhoto
    ));
    assert!(matches!(
        people_net::search(None, 7, "name", owner),
        people_net::Outcome::PausedSearch(7)
    ));
    assert!(matches!(
        people_net::me_photo(None, owner),
        people_net::Outcome::PausedMe
    ));
}

#[test]
fn files_owner_fallback_stops_if_minimized_after_first_response() {
    let _lock = ui_lock();
    let (window, _ui) = files_view();
    assert!(files_net::account_fallback_paused_for_test(
        window.0 as usize
    ));
}

#[test]
fn calendar_delta_round_promotes_first_page_before_pausing_and_resuming() {
    use companion::calendar::{Calendar, DeltaPage, PageLink};
    use companion::sync::{self, Round, Stop};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_MINIMIZE, SW_RESTORE, ShowWindow};
    struct FakeRound {
        window: usize,
        sent: Vec<String>,
        promoted: Option<PageLink>,
    }
    impl Round for FakeRound {
        type Error = ();
        fn complete(&mut self, _: &mut Calendar) -> Result<(), ()> {
            Ok(())
        }
        fn fetch(&mut self, path: &str) -> Result<DeltaPage, ()> {
            app::visible_request(self.window, || {
                self.sent.push(String::from(path));
                if path == "first" {
                    unsafe { ShowWindow(self.window as HWND, SW_MINIMIZE) };
                    DeltaPage {
                        reconcile: false,
                        changes: Vec::new(),
                        link: PageLink::Next(String::from("next")),
                    }
                } else {
                    DeltaPage {
                        reconcile: false,
                        changes: Vec::new(),
                        link: PageLink::Delta(String::from("delta")),
                    }
                }
            })
            .ok_or(())
        }
        fn save(&mut self, _: &Calendar) -> Result<(), ()> {
            Ok(())
        }
        fn promote(&mut self, link: &PageLink) -> Result<(), ()> {
            self.promoted = Some(link.clone());
            Ok(())
        }
    }
    let _lock = ui_lock();
    let (window, _ui) = files_view();
    let mut round = FakeRound {
        window: window.0 as usize,
        sent: Vec::new(),
        promoted: None,
    };
    let mut calendar = Calendar {
        events: Vec::new(),
        first_page_only: false,
        response_schema: true,
        cached_at: None,
        categories_complete: true,
    };
    assert!(matches!(
        sync::run(&mut round, &mut calendar, String::from("first")),
        Err(Stop::Io(()))
    ));
    assert_eq!(round.sent, ["first"]);
    assert_eq!(round.promoted, Some(PageLink::Next(String::from("next"))));
    unsafe { ShowWindow(window.0, SW_RESTORE) };
    assert!(sync::run(&mut round, &mut calendar, String::from("next")).is_ok());
    assert_eq!(round.sent, ["first", "next"]);
}

#[test]
fn paused_files_page_is_resumed_once_and_stale_query_is_discarded() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EN_CHANGE, SW_MINIMIZE, SW_RESTORE, ShowWindow, WM_TIMER,
    };
    let _lock = ui_lock();
    let (window, mut ui) = files_view();
    ui.use_live();
    ui.intercept_searches_for_test();
    confirm_files(&mut ui);
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("garden")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    let generation = ui.query_generation();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::Search(
            generation,
            Ok(files_net::Found {
                files: Vec::new(),
                partial: true,
                hit_count: 25,
                address: None,
                correction: None,
            }),
        ),
    );
    unsafe { ShowWindow(window.0, SW_MINIMIZE) };
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::PausedSearch(generation, 25),
    );
    assert!(ui.pending_retry_for_test(1));
    ui.retry_for_test(1);
    ui.handle(Input::Message {
        message: WM_TIMER,
        wparam: app::RETRY_TIMER,
        lparam: 0,
    })
    .unwrap();
    assert!(ui.intercepted_searches_for_test().is_empty());
    unsafe { ShowWindow(window.0, SW_RESTORE) };
    ui.handle(Input::Message {
        message: WM_TIMER,
        wparam: app::RETRY_TIMER,
        lparam: 0,
    })
    .unwrap();
    assert_eq!(ui.intercepted_searches_for_test(), &[25]);
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("other")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    ui.receive_for_test(
        ui.account_tag(),
        files_net::Outcome::PausedSearch(generation, 25),
    );
    assert!(!ui.pending_retry_for_test(1));
}

#[test]
fn paused_calendar_refresh_discards_previous_account_before_retry() {
    let _lock = ui_lock();
    let (window, files) = files_view();
    drop(files);
    let mut ui = calendar_ui::CalendarUi::new(window.0, 450, 724, 96).unwrap();
    ui.use_live().unwrap();
    let old = ui.account_tag();
    ui.deliver(live::Outcome::Paused(live::Paused::Refresh(Some((
        String::from("different-account"),
        live::Note::AccountChanged,
    )))))
    .unwrap();
    assert_ne!(ui.account_tag(), old);
    assert!(!ui.shows_content());
    assert!(ui.pending_retry_for_test(0));
}
