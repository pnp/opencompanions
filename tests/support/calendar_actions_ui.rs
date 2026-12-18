use super::{
    Cause, HWND, LocalAppData, calendar_ui, child, events, live, live_calendar, refreshed,
    search_hits, text, time, type_query, ui_lock, visible, wall_calendar, wall_event,
};
use std::cell::RefCell;

thread_local! {
    static MENU_ITEMS: RefCell<Vec<(u32, String, bool)>> = const { RefCell::new(Vec::new()) };
}

fn record_menu(_: HWND, items: &[(u32, &str, bool)]) -> u32 {
    MENU_ITEMS.with(|recorded| {
        *recorded.borrow_mut() = items
            .iter()
            .map(|(id, label, enabled)| (*id, String::from(*label), *enabled))
            .collect();
    });
    0
}

fn inspect_native_calendar_settings(panel: HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetDlgItem, SendMessageW, WM_CLOSE};
    assert_eq!(text(panel), "Calendar settings");
    let labels = [101, 106, 102, 105, 104, 103].map(|id| text(unsafe { GetDlgItem(panel, id) }));
    assert_eq!(
        labels,
        [
            "Open Outlook calendar",
            "New event",
            "Go to today",
            "Pin to taskbar",
            "People cache settings",
            "Quit Calendar",
        ]
    );
    assert!(unsafe { GetDlgItem(panel, 107) }.is_null());
    assert!(unsafe { GetDlgItem(panel, 108) }.is_null());
    let enabled =
        MENU_ITEMS.with(|items| items.borrow().iter().find(|(id, _, _)| *id == 2).unwrap().2);
    assert_eq!(
        unsafe {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(GetDlgItem(panel, 102))
        } != 0,
        enabled
    );
    // SAFETY: Close only the live synthetic panel, without launching an app action.
    unsafe { SendMessageW(panel, WM_CLOSE, 0, 0) };
}

/// Opens card `index` (a click) and reports whether "Open in Outlook" is
/// offered, then closes it again.
fn outlook_offered(ui: &mut calendar_ui::CalendarUi, parent: HWND, index: usize) -> bool {
    let grid = child(parent, calendar_ui::GRID_ID);
    let id = calendar_ui::EVENT_ID + index;
    ui.select_event(id, child(grid, id), false).unwrap();
    let offered = visible(child(parent, calendar_ui::ACTION_ID + 1));
    ui.close_card().unwrap();
    offered
}

fn email_organizer_enabled(
    ui: &mut calendar_ui::CalendarUi,
    parent: HWND,
    index: usize,
) -> Option<bool> {
    let grid = child(parent, calendar_ui::GRID_ID);
    let id = calendar_ui::EVENT_ID + index;
    ui.select_event(id, child(grid, id), false).unwrap();
    MENU_ITEMS.with(|items| items.borrow_mut().clear());
    super::chrome::popup_test::OBSERVER.with(|observer| observer.set(Some(record_menu)));
    ui.menu(true).unwrap();
    super::chrome::popup_test::OBSERVER.with(|observer| observer.set(None));
    let enabled = MENU_ITEMS.with(|items| {
        items
            .borrow()
            .iter()
            .find(|(_, label, _)| label == "Email organizer")
            .map(|(_, _, enabled)| *enabled)
    });
    ui.close_card().unwrap();
    enabled
}

fn event_with_organizer(
    id: &str,
    subject: &str,
    date: companion::calendar::Date,
    address: &str,
) -> String {
    let mut event = wall_event(id, subject, date, (13, 14));
    let at = event.find(r#","onlineMeeting":{"joinUrl":"#).unwrap();
    event.insert_str(
        at,
        &format!(
            r#","organizer":{{"emailAddress":{{"name":"Synthetic Organizer","address":"{address}"}}}}"#
        ),
    );
    event
}

#[test]
fn calendar_actions_need_this_sessions_account_check_and_no_failure() {
    let _lock = ui_lock();
    let _environment = LocalAppData::new(std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-actions",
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
    // Cached rows stay visible but actions remain off until this session's
    // account check succeeds.
    ui.deliver(refreshed(stored(), live::Note::StoreUnavailable))
        .unwrap();
    assert!(!outlook_offered(&mut ui, parent, 0), "unconfirmed account");
    ui.deliver(refreshed(stored(), live::Note::Stored)).unwrap();
    ui.open_date(outside).unwrap();
    ui.deliver(live::Outcome::Range(outside, Ok(fetched())))
        .unwrap();
    assert!(exchange(grid));
    assert!(outlook_offered(&mut ui, parent, 0), "confirmed account");
    // A failure turns every action off, on fetched days too.
    ui.deliver(live::Outcome::Refresh(Err(Cause::Http(500))))
        .unwrap();
    assert!(!outlook_offered(&mut ui, parent, 0), "failure state");
    ui.deliver(refreshed(stored(), live::Note::Stored)).unwrap();
    assert!(outlook_offered(&mut ui, parent, 0));
    // The store couldn't confirm the account: visible, and no actions.
    ui.deliver(refreshed(stored(), live::Note::StoreUnavailable))
        .unwrap();
    assert!(
        text(status).contains("account couldn't be confirmed; actions unavailable"),
        "{}",
        text(status)
    );
    assert!(!outlook_offered(&mut ui, parent, 0), "store unavailable");
    // Another account: the previous account's fetched days go at once.
    ui.deliver(refreshed(stored(), live::Note::AccountChanged))
        .unwrap();
    assert!(!exchange(grid), "the previous account's fetched days");
    ui.open_date(today).unwrap();
    assert!(outlook_offered(&mut ui, parent, 0), "the new account's own");
    drop(ui);
}

#[test]
fn external_meeting_actions_name_the_provider_and_follow_account_state() {
    let _lock = ui_lock();
    let _environment = LocalAppData::new(std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-external-meeting",
        std::process::id()
    )));
    let (window, mut ui) = live_calendar(724);
    let parent = window.0;
    let grid = child(parent, calendar_ui::GRID_ID);
    let today = time::clock().unwrap().now.date;
    let meeting = || {
        let event = wall_event("external", "Synthetic meeting", today, (13, 14))
            .replace("teamsForBusiness", "unknown")
            .replace(
                "https://teams.microsoft.com/l/meetup-join/external",
                "https://meet.google.com/abc-defg-hij",
            );
        wall_calendar(&[event])
    };
    for (note, available) in [
        (live::Note::StoreUnavailable, false),
        (live::Note::Stored, true),
        (live::Note::StoreUnavailable, false),
    ] {
        ui.deliver(refreshed(meeting(), note)).unwrap();
        let event_id = calendar_ui::EVENT_ID;
        ui.select_event(event_id, child(grid, event_id), true)
            .unwrap();
        let join = child(parent, calendar_ui::ACTION_ID);
        assert_eq!(visible(join), available);
        if available {
            assert_eq!(text(join), "Join in Google Meet: Synthetic meeting");
        }
        MENU_ITEMS.with(|items| items.borrow_mut().clear());
        super::chrome::popup_test::OBSERVER.with(|observer| observer.set(Some(record_menu)));
        ui.menu(true).unwrap();
        super::chrome::popup_test::OBSERVER.with(|observer| observer.set(None));
        MENU_ITEMS.with(|items| {
            let items = items.borrow();
            let item = items.iter().find(|(id, _, _)| *id == 1).unwrap();
            assert_eq!(item.2, available);
            if available {
                assert_eq!(item.1, "Join in Google Meet");
            }
            assert_eq!(
                items.iter().find(|(id, _, _)| *id == 2).unwrap().2,
                available
            );
        });
    }
}

#[test]
fn email_organizer_needs_a_confirmed_account_and_valid_address() {
    let _lock = ui_lock();
    let _environment = LocalAppData::new(std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-organizer-action",
        std::process::id()
    )));
    let (window, mut ui) = live_calendar(724);
    let parent = window.0;
    let today = time::clock().unwrap().now.date;
    let meeting = |address: Option<&str>| {
        wall_calendar(&[match address {
            Some(address) => event_with_organizer("organizer", "Synthetic meeting", today, address),
            None => wall_event("organizer", "Synthetic meeting", today, (13, 14)),
        }])
    };

    ui.deliver(refreshed(
        meeting(Some("organizer+tag@contoso.example")),
        live::Note::StoreUnavailable,
    ))
    .unwrap();
    assert_eq!(
        email_organizer_enabled(&mut ui, parent, 0),
        Some(false),
        "account is not yet confirmed"
    );

    ui.deliver(refreshed(
        meeting(Some("organizer+tag@contoso.example")),
        live::Note::Stored,
    ))
    .unwrap();
    assert_eq!(
        email_organizer_enabled(&mut ui, parent, 0),
        Some(true),
        "valid confirmed organizer"
    );
    let grid = child(parent, calendar_ui::GRID_ID);
    let event_id = calendar_ui::EVENT_ID;
    ui.select_event(event_id, child(grid, event_id), false)
        .unwrap();
    assert_eq!(
        ui.selected_email()
            .as_ref()
            .map(companion::url::AllowedUrl::as_str),
        Some("https://outlook.office.com/mail/deeplink/compose?to=organizer%2Btag@contoso.example")
    );
    ui.close_card().unwrap();

    ui.deliver(refreshed(
        meeting(Some("bad&to=attacker@example.com")),
        live::Note::Stored,
    ))
    .unwrap();
    assert_eq!(
        email_organizer_enabled(&mut ui, parent, 0),
        Some(false),
        "invalid address"
    );

    ui.deliver(refreshed(meeting(None), live::Note::Stored))
        .unwrap();
    assert_eq!(
        email_organizer_enabled(&mut ui, parent, 0),
        Some(false),
        "missing address"
    );

    ui.deliver(refreshed(
        meeting(Some("organizer+tag@contoso.example")),
        live::Note::StoreUnavailable,
    ))
    .unwrap();
    assert_eq!(
        email_organizer_enabled(&mut ui, parent, 0),
        Some(false),
        "unconfirmed account"
    );
    drop(ui);
}

#[test]
fn new_event_menu_is_available_and_link_failures_are_reported() {
    let _lock = ui_lock();
    let _environment = LocalAppData::new(std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-new-event-action",
        std::process::id()
    )));
    let (window, mut ui) = live_calendar(724);
    MENU_ITEMS.with(|items| items.borrow_mut().clear());
    super::chrome::popup_test::OBSERVER.with(|observer| observer.set(Some(record_menu)));
    ui.app_menu().unwrap();
    assert!(
        MENU_ITEMS.with(|items| items.borrow().is_empty()),
        "menu dispatch must be deferred"
    );
    let popup = super::app::Module::take_popup(&mut ui).expect("queued Calendar settings");
    let chosen = popup.show(window.0).unwrap();
    super::app::Module::popup_result(&mut ui, popup, chosen).unwrap();
    super::chrome::popup_test::OBSERVER.with(|observer| observer.set(None));
    assert!(
        MENU_ITEMS.with(|items| {
            items
                .borrow()
                .iter()
                .any(|(_, label, enabled)| label == "New event" && *enabled)
        }),
        "New event is available from the app menu"
    );
    assert!(MENU_ITEMS.with(|items| {
        let items = items.borrow();
        items.len() == 6
            && items.iter().any(|(id, label, _)| {
                id & !super::chrome::CHECKED == 5 && label.contains("taskbar")
            })
            && items.iter().all(|(_, label, _)| !label.contains("Work IQ"))
    }));
    assert!(super::app::Module::take_popup(&mut ui).is_none());
    super::settings::RENDER_OBSERVER
        .with(|observer| observer.set(Some(inspect_native_calendar_settings)));
    ui.app_menu().unwrap();
    let popup = super::app::Module::take_popup(&mut ui).unwrap();
    let chosen = popup.show(window.0).unwrap();
    super::app::Module::popup_result(&mut ui, popup, chosen).unwrap();
    super::settings::RENDER_OBSERVER.with(|observer| observer.set(None));

    ui.open_result(Err(super::link::Error), "Couldn't open the new event")
        .unwrap();
    assert!(text(child(window.0, calendar_ui::STATUS_ID)).contains("Couldn't open the new event"));
    ui.open_result(Err(super::link::Error), "Couldn't open the email draft")
        .unwrap();
    assert!(
        text(child(window.0, calendar_ui::STATUS_ID)).contains("Couldn't open the email draft")
    );
    drop(ui);
}

#[test]
fn search_results_take_details_only_from_the_same_event_identity() {
    let _lock = ui_lock();
    let _environment = LocalAppData::new(std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-identity",
        std::process::id()
    )));
    let (window, mut ui) = live_calendar(724);
    let parent = window.0;
    let grid = child(parent, calendar_ui::GRID_ID);
    let today = time::clock().unwrap().now.date;
    let review = || wall_calendar(&[wall_event("s1", "Quarterly review", today, (13, 14))]);
    let store = review();
    let (start, end) = (store.events[0].utc_start, store.events[0].utc_end);
    ui.deliver(refreshed(store, live::Note::Stored)).unwrap();
    // Search matched the meetings by a field the local filter doesn't read.
    type_query(&mut ui, "budget");
    let generation = ui.search_generation();
    let results = search_hits(&[
        ("Quarterly review", start, end, Some("ical-other")),
        ("Quarterly review", start, end, None),
        ("Quarterly review", start, end, Some("ical-s1")),
    ]);
    ui.deliver(live::Outcome::Search(generation, Ok(results)))
        .unwrap();
    assert_eq!(events(grid).len(), 3);
    // The same subject and times are not the same meeting.
    assert!(!outlook_offered(&mut ui, parent, 0), "another identity");
    assert!(!outlook_offered(&mut ui, parent, 1), "no identity");
    assert!(outlook_offered(&mut ui, parent, 2), "the same identity");
    // The events around a result: only its own identity is attached.
    let around = |id: &str| wall_calendar(&[wall_event(id, "Quarterly review", today, (13, 14))]);
    ui.deliver(live::Outcome::Detail(generation, 0, Ok(around("d1"))))
        .unwrap();
    assert!(!outlook_offered(&mut ui, parent, 0), "a look-alike nearby");
    ui.deliver(live::Outcome::Detail(generation, 0, Ok(around("other"))))
        .unwrap();
    assert!(outlook_offered(&mut ui, parent, 0), "its own event");
    // A failure turns enriched results' actions off as well.
    ui.deliver(live::Outcome::Refresh(Err(Cause::Http(500))))
        .unwrap();
    assert!(!outlook_offered(&mut ui, parent, 2), "failure state");
    drop(ui);
}
