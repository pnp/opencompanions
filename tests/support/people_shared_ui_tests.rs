/// An accessibility proxy never paints: a layered, click-through child with
/// alpha 0, so not even the list view's own scroll bar is composed.
fn assert_unpainted(hwnd: HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetLayeredWindowAttributes, LWA_ALPHA, WS_EX_LAYERED, WS_EX_TRANSPARENT,
    };
    let extended = extended_style(hwnd);
    assert_ne!(extended & WS_EX_LAYERED, 0, "layered");
    assert_ne!(extended & WS_EX_TRANSPARENT, 0, "click-through");
    let (mut key, mut alpha, mut flags) = (0, 255_u8, 0);
    // SAFETY: Out-pointers to locals; the window is live.
    let read =
        unsafe { GetLayeredWindowAttributes(hwnd, &raw mut key, &raw mut alpha, &raw mut flags) };
    assert_ne!(read, 0);
    assert_eq!((alpha, flags & LWA_ALPHA), (0, LWA_ALPHA), "alpha 0");
}

/// The list view's own vertical scroll range (what UI Automation's Scroll
/// pattern reports) covers more than one page.
fn scrollable(hwnd: HWND) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetScrollInfo, SB_VERT, SCROLLINFO, SIF_PAGE, SIF_RANGE,
    };
    let mut info = SCROLLINFO {
        cbSize: u32::try_from(std::mem::size_of::<SCROLLINFO>()).unwrap(),
        fMask: SIF_RANGE | SIF_PAGE,
        ..Default::default()
    };
    // SAFETY: The structure is a writable local with its size set.
    let read = unsafe { GetScrollInfo(hwnd, SB_VERT, &raw mut info) };
    read != 0 && i64::from(info.nMax) - i64::from(info.nMin) + 1 > i64::from(info.nPage)
}

/// The grid's hours are named list items (UI Automation List/ListItem with
/// the Scroll pattern), and the list's scroll follows the grid both ways.
fn assert_hours(ui: &mut calendar_ui::CalendarUi, grid: HWND) {
    use windows_sys::Win32::UI::Controls::{LVM_GETITEMCOUNT, LVN_ENDSCROLL, NMHDR};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SB_PAGEDOWN, WM_VSCROLL};
    let view = child(grid, calendar_ui::HOURS_ID);
    let label = child(grid, calendar_ui::HOURS_ID + 1);
    assert_eq!(view, ui.hour_list().view());
    // The proxy and its label never paint, scroll bar included, and the
    // 24 hours still scroll for assistive technology.
    assert_unpainted(view);
    assert_unpainted(label);
    assert!(scrollable(view), "24 hours overflow the grid");
    assert_eq!(text(label), "Hours");
    // SAFETY: A scalar query to the live list view.
    assert_eq!(unsafe { SendMessageW(view, LVM_GETITEMCOUNT, 0, 0) }, 24);
    assert_eq!(style(view) & WS_TABSTOP, 0, "the Tab order is unchanged");
    let nine = ui.hour_list().name(9).unwrap();
    assert!(nine.contains("Planning the community garden"), "{nine}");
    assert!(ui.hour_list().name(3).unwrap().ends_with(". No events"));
    assert_eq!(
        ui.hour_list().origin(),
        ui.scroll_position(),
        "grid to list"
    );
    // Assistive technology scrolls the list; the grid follows.
    let before = ui.scroll_position();
    // SAFETY: A scroll request with scalar arguments to the live list view.
    unsafe { SendMessageW(view, WM_VSCROLL, SB_PAGEDOWN as usize, 0) };
    let header = NMHDR {
        hwndFrom: view,
        idFrom: calendar_ui::HOURS_ID,
        code: LVN_ENDSCROLL,
    };
    // SAFETY: The header is a live local that outlives the synchronous call.
    unsafe { ui.notify(&raw const header) }.unwrap();
    assert!(ui.scroll_position() > before, "list to grid");
    assert_eq!(ui.hour_list().origin(), ui.scroll_position());
    ui.scroll_by(before - ui.scroll_position()).unwrap();
    assert_eq!(ui.hour_list().origin(), before);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One walk through the People view: banner, search, drill-ins, favorites, copy, renders"
)]
fn the_people_view_shows_sections_favorites_and_copies_contacts() {
    use app::{Input, Module};
    use people_app::{
        BANNER_ID, BEST_ID, LIST_IDS, PeopleUi, SORT_IDS, STATUS_ID, UNDO_ID, UNDO_TIMER, Which,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{BN_CLICKED, EN_CHANGE, WM_TIMER};
    let _lock = ui_lock();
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
    let _window = Window(hwnd);
    let mut ui = PeopleUi::create(hwnd, 450, 724, 96).unwrap();
    let region = user_locale();
    let count = |ui: &PeopleUi, which: Which| ui.list(which).list().len();
    let renders = |ui: &PeopleUi, name: &str| {
        for (theme_name, dark, high) in [
            ("light", false, false),
            ("dark", true, false),
            ("contrast", false, true),
        ] {
            render_module(
                ui,
                hwnd,
                theme(dark, high),
                (450, 724),
                &format!("{name}-{theme_name}-{region}"),
            );
        }
    };
    assert_eq!(
        [Which::Favorites, Which::Top, Which::Invited].map(|which| count(&ui, which)),
        [2, 10, 7],
        "favorites are not repeated under Top people"
    );
    assert_eq!(ui.status(), "Sample data, no account");
    assert_eq!(text(child(hwnd, LIST_IDS[0] + 1)), "Favorites");
    assert_eq!(text(child(hwnd, LIST_IDS[1] + 1)), "Top people");
    assert_eq!(
        text(child(hwnd, LIST_IDS[2] + 1)),
        "Invited to this meeting (7)"
    );
    // The banner names the organizer first; the invitee the directory
    // knows is shown as the directory has them.
    assert_eq!(
        ui.banner().as_deref(),
        Some("Avery Fernsby (Organizer), Ivo Brannick, Juniper Kell, plus 4 others")
    );
    assert!(visible(child(hwnd, BANNER_ID)));
    assert!(!visible(ui.list(Which::Invited).view()), "drill-in only");
    // At rest the second line is the availability (sample schedules), or
    // nothing: the badge shows presence.
    let favorite = |ui: &PeopleUi, position: usize| {
        ui.list(Which::Favorites)
            .list()
            .row(position)
            .unwrap()
            .secondary
            .clone()
    };
    assert_eq!(favorite(&ui, 0), "In a meeting");
    assert_eq!(favorite(&ui, 1), "");
    renders(&ui, "people");

    let click = |ui: &mut PeopleUi, id: usize| {
        ui.handle(Input::Command {
            id,
            notification: BN_CLICKED,
            control: child(hwnd, id),
        })
        .unwrap();
    };
    let type_query = |ui: &mut PeopleUi, query: &str| {
        let wide: Vec<u16> = query.encode_utf16().chain([0]).collect();
        // SAFETY: The search edit is live; the text is NUL-terminated.
        unsafe { SetWindowTextW(ui.search_window(), wide.as_ptr()) };
        ui.handle(Input::Command {
            id: people_app::SEARCH_ID,
            notification: EN_CHANGE,
            control: ui.search_window(),
        })
        .unwrap();
    };
    // Typeahead from the first character: the first result is the Best
    // match, More results follow without it; the banner steps aside.
    type_query(&mut ui, "a");
    assert!(ui.best().is_some() && count(&ui, Which::Top) > 0);
    assert_eq!(text(child(hwnd, LIST_IDS[1] + 1)), "More results");
    assert!(ui.banner().is_none() && !visible(child(hwnd, BANNER_ID)));
    assert!(!visible(ui.list(Which::Favorites).view()));
    type_query(&mut ui, "\u{c5}sh");
    assert_eq!(
        ui.best(),
        Some("p-9a0b1c-garnet"),
        "linguistic match on \u{c5}"
    );
    assert_eq!(count(&ui, Which::Top), 0);
    assert_eq!(ui.status(), "Sample data, no account \u{b7} 1 person");
    // An invitee the directory knows is one result, not two.
    type_query(&mut ui, "avery");
    assert_eq!(
        (ui.best(), count(&ui, Which::Top)),
        (Some("p-1a2b3c-avery"), 0)
    );
    // A job title matches; the card adds availability and work hours.
    type_query(&mut ui, "seed");
    assert_eq!(ui.best(), Some("p-4d5e6f-briar"));
    let card = ui.card();
    assert_eq!(card[0], "Busy \u{b7} In a meeting");
    assert!(card[1].starts_with("Work hours "), "{card:?}");
    assert!(text(child(hwnd, BEST_ID)).starts_with("Best match: Briar Quillon, "));
    renders(&ui, "people-search");
    // The card opens the profile; Esc returns to the search.
    click(&mut ui, BEST_ID);
    assert_eq!(ui.drill(), "p-4d5e6f-briar");
    assert!(!visible(ui.search_window()));
    for (name, dark, high) in [
        ("light", false, false),
        ("dark", true, false),
        ("contrast", false, true),
    ] {
        let surface = paint_module(&ui, hwnd, theme(dark, high), (450, 724));
        surface.write_png(
            &std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("persona-overview-{name}.png")),
        );
    }
    assert!(ui.clear_search().unwrap());
    assert_eq!((ui.drill(), ui.best()), ("home", Some("p-4d5e6f-briar")));
    assert!(ui.clear_search().unwrap());
    assert!(ui.best().is_none() && ui.banner().is_some());

    // Down from the search field focuses the first favorite.
    ui.handle(Input::Message {
        message: list_ui::LIST_KEY_MESSAGE,
        wparam: 0x28,
        lparam: 0,
    })
    .unwrap();
    assert_eq!(focused_item(ui.list(Which::Favorites)), Some(0));

    // Alt+Down moves the favorite and keeps it focused.
    let favorites_view = ui.list(Which::Favorites).view();
    ui.handle(Input::Message {
        message: list_ui::LIST_MOVE_MESSAGE,
        wparam: 0x28,
        lparam: favorites_view as isize,
    })
    .unwrap();
    assert_eq!(ui.favorite_ids(), ["p-0d1e2f-dune", "p-4d5e6f-briar"]);
    assert_eq!(focused_item(ui.list(Which::Favorites)), Some(1));
    assert_eq!(ui.status(), "Moved Briar Quillon to position 2 of 2");

    // Remove offers Undo for 5 seconds; Undo restores the original place.
    ui.toggle_focused();
    assert_eq!(ui.favorite_ids(), ["p-0d1e2f-dune"]);
    assert!(ui.undo_offered() && visible(child(hwnd, UNDO_ID)));
    assert!(
        ui.status()
            .starts_with("Removed Briar Quillon from favorites")
    );
    assert_eq!(count(&ui, Which::Top), 11);
    for (variant, theme) in [
        ("light", theme(false, false)),
        ("dark", theme(true, false)),
        ("contrast", theme(false, true)),
    ] {
        render_module(
            &ui,
            hwnd,
            theme,
            (450, 724),
            &format!("people-undo-{variant}-{region}"),
        );
    }
    click(&mut ui, UNDO_ID);
    assert_eq!(ui.favorite_ids(), ["p-0d1e2f-dune", "p-4d5e6f-briar"]);
    assert!(!ui.undo_offered());
    assert_eq!(ui.status(), "Restored Briar Quillon to favorites");
    // Without Undo, the offer expires.
    ui.focus_in(Which::Favorites, "p-4d5e6f-briar");
    ui.toggle_focused();
    ui.handle(Input::Message {
        message: WM_TIMER,
        wparam: UNDO_TIMER,
        lparam: 0,
    })
    .unwrap();
    assert!(!ui.undo_offered() && !visible(child(hwnd, UNDO_ID)));
    assert_eq!(ui.favorite_ids(), ["p-0d1e2f-dune"]);

    // The limit: ten favorites, then the status says why no more fit.
    while ui.favorite_ids().len() < 10 {
        let id = ui.list(Which::Top).list().row(0).unwrap().id.clone();
        ui.focus_in(Which::Top, &id);
        ui.toggle_focused();
        assert!(
            ui.status().ends_with("Sample data, not saved"),
            "{}",
            ui.status()
        );
    }
    let id = ui.list(Which::Top).list().row(0).unwrap().id.clone();
    ui.focus_in(Which::Top, &id);
    assert_eq!(
        ui.status(),
        "Favorites holds up to 10 people. Remove one to add another",
        "the visible reason"
    );
    assert_eq!(text(child(hwnd, STATUS_ID)), ui.status());
    ui.toggle_focused();
    assert_eq!(ui.favorite_ids().len(), 10, "refused when full");
    for (variant, theme) in [
        ("light", theme(false, false)),
        ("dark", theme(true, false)),
        ("contrast", theme(false, true)),
    ] {
        render_module(
            &ui,
            hwnd,
            theme,
            (450, 724),
            &format!("people-full-{variant}-{region}"),
        );
    }

    // The banner opens the invitees: organizer marked, meeting order or
    // A to Z.
    click(&mut ui, BANNER_ID);
    assert_eq!(ui.drill(), "meeting");
    assert!(visible(ui.list(Which::Invited).view()));
    let invited = |ui: &PeopleUi, position: usize| {
        let row = ui.list(Which::Invited).list().row(position).unwrap();
        (row.primary.clone(), row.secondary.clone())
    };
    assert_eq!(
        invited(&ui, 0),
        (String::from("Avery Fernsby"), String::from("Organizer"))
    );
    assert_eq!(invited(&ui, 1).0, "Ivo Brannick");
    renders(&ui, "people-meeting");
    click(&mut ui, SORT_IDS[1]);
    assert_eq!(text(child(hwnd, SORT_IDS[1])), "A to Z, selected");
    assert_eq!(invited(&ui, 1).0, "Briar Quillon");

    // An invitee only Calendar knows: no favorite action; copy works.
    let ivo = (0..count(&ui, Which::Invited))
        .map(|position| {
            ui.list(Which::Invited)
                .list()
                .row(position)
                .unwrap()
                .id
                .clone()
        })
        .find(|id| id.starts_with("invitee:"))
        .unwrap();
    ui.focus_in(Which::Invited, &ivo);
    let before_favorites = ui.favorite_ids().to_vec();
    ui.toggle_focused();
    assert_eq!(ui.favorite_ids(), before_favorites);

    // Copy contact: plain text, announced only after the clipboard took it.
    let before = clipboard_text();
    if let Some(restore) = SavedClipboard::take() {
        let copied = (0..20).find_map(|_| {
            ui.copy_focused();
            if ui.status() == "Contact copied" {
                return clipboard_text();
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            None
        });
        assert!(
            copied
                .as_deref()
                .is_some_and(|text| text.ends_with("@contoso.example")),
            "{copied:?}"
        );
        drop(restore);
        assert_eq!(clipboard_text(), before, "the user's clipboard is restored");
    } else {
        eprintln!("clipboard round trip skipped: contents cannot be restored exactly");
    }
    assert_eq!(text(child(hwnd, STATUS_ID)), ui.status());
    // Esc leaves the drill-in.
    assert!(ui.clear_search().unwrap());
    assert_eq!(ui.drill(), "home");
}

/// Holds the clipboard open from another thread (without changing its
/// contents) so the app's copy fails, as when another program holds it.
struct HeldClipboard {
    release: std::sync::mpsc::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl HeldClipboard {
    fn new() -> Self {
        use windows_sys::Win32::System::DataExchange::{CloseClipboard, OpenClipboard};
        let (opened, wait) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            // SAFETY: Opens the clipboard for this thread without a window
            // and without emptying it.
            let open = (0..100).any(|_| {
                if unsafe { OpenClipboard(ptr::null_mut()) } != 0 {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
                false
            });
            opened.send(open).unwrap();
            let _ = released.recv();
            if open {
                // SAFETY: This thread opened the clipboard above.
                unsafe { CloseClipboard() };
            }
        });
        assert!(wait.recv().unwrap(), "the clipboard could not be held");
        Self {
            release,
            thread: Some(thread),
        }
    }
}

impl Drop for HeldClipboard {
    fn drop(&mut self) {
        let _ = self.release.send(());
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

/// A worker's result for a destroyed window is freed by the worker; for a
/// live window, ownership passes to the message (R06).
#[test]
fn late_results_are_freed_and_never_reach_a_destroyed_window() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    struct Dropped(Arc<AtomicBool>);
    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let create = || {
        // SAFETY: A hidden STATIC window belongs only to this test thread.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                windows_sys::w!("STATIC"),
                windows_sys::w!(""),
                0,
                0,
                0,
                10,
                10,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        hwnd
    };
    let post_from_worker = |hwnd: HWND, flag: &Arc<AtomicBool>| {
        let (window, flag) = (hwnd as usize, Arc::clone(flag));
        std::thread::spawn(move || {
            worker::post_tagged(
                window as HWND,
                live::LIVE_MESSAGE,
                0,
                Box::new(Dropped(flag)),
            )
        })
        .join()
        .unwrap()
    };
    let gone = create();
    // SAFETY: Destroys this thread's own window.
    assert_ne!(unsafe { DestroyWindow(gone) }, 0);
    let dropped = Arc::new(AtomicBool::new(false));
    assert!(!post_from_worker(gone, &dropped), "the post fails");
    assert!(
        dropped.load(Ordering::SeqCst),
        "and the worker frees the result"
    );

    let window = Window(create());
    let kept = Arc::new(AtomicBool::new(false));
    assert!(post_from_worker(window.0, &kept));
    assert!(!kept.load(Ordering::SeqCst), "the window owns it now");
    let mut message = MSG::default();
    // SAFETY: The test thread owns the window's queue and a writable MSG.
    let found = unsafe {
        PeekMessageW(
            &raw mut message,
            window.0,
            live::LIVE_MESSAGE,
            live::LIVE_MESSAGE,
            PM_REMOVE,
        )
    };
    assert_ne!(found, 0);
    // SAFETY: The message carries the pointer post_tagged leaked, taken once.
    drop(unsafe { Box::from_raw(message.lParam as *mut Dropped) });
    assert!(kept.load(Ordering::SeqCst));
}

/// A private store directory for one test, removed with its contents.
struct TestStore(std::path::PathBuf);

impl TestStore {
    fn new(name: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "opencompanion-ui-test-{}-{sequence}-{name}",
            std::process::id()
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn wide(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.0.as_os_str().encode_wide().collect()
    }
}

impl Drop for TestStore {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn every_request_checks_the_shared_throttle_first() {
    // A session opened while nothing was throttled; then another app
    // records a long Retry-After. The next request (and any retry or batch,
    // which send through the same path) must not go out.
    let store = TestStore::new("throttle");
    let wide = store.wide();
    let token =
        companion::token::AccessToken::new(b"eyJhbGciOiJub25lIn0.e30.c2lnbmF0dXJl".to_vec())
            .unwrap();
    let session = net::Session::with_token(token, Some(&wide)).unwrap();
    // Other tests pin the shared test clock in parallel, so `now` here and
    // in the check may differ by days: the wait outlasts any such gap.
    let now = time::utc_now().unwrap();
    cache::raise_throttle(
        &wide,
        companion::sync::throttle(now, 429, Some("315360000")).unwrap(),
    )
    .unwrap();
    let result = session.attempt("/v1.0/me?$select=id", None, None);
    assert!(
        matches!(result, Err(companion::graph::Cause::Deferred(_))),
        "sent despite the shared wait: {:?}",
        result.map(|response| response.status)
    );
}

#[test]
fn control_and_status_text_is_neutralized() {
    use app::Module;
    // Every control name (accessible names included) passes the
    // neutralizer: bidi and zero-width characters become a visible U+FFFD,
    // and `&` is still doubled so it is never a mnemonic.
    let name = chrome::name("Ann\u{202e}gpj.exe & Bo\u{200b}b");
    assert_eq!(
        String::from_utf16(&name[..name.len() - 1]).unwrap(),
        "Ann\u{fffd}gpj.exe && Bo\u{fffd}b"
    );
    // People's status line (favorites, Undo and copy messages carry names)
    // is drawn from neutralized text.
    let _lock = ui_lock();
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
    let _window = Window(hwnd);
    let mut ui = people_app::PeopleUi::create(hwnd, 450, 724, 96).unwrap();
    ui.tell("Removed Ann\u{202e}gpj.exe from favorites");
    assert_eq!(ui.status(), "Removed Ann\u{fffd}gpj.exe from favorites");
}

/// A hidden parent window for one People view.
fn people_view() -> (Window, people_app::PeopleUi) {
    use app::Module;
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
    let ui = people_app::PeopleUi::create(hwnd, 450, 724, 96).unwrap();
    (window, ui)
}

fn people_persona_command(ui: &mut people_app::PeopleUi, id: usize, notification: u32) {
    use app::{Input, Module};
    ui.handle(Input::Command {
        id,
        notification,
        control: child(ui.parent_window(), id),
    })
    .unwrap();
}

fn open_people_persona(ui: &mut people_app::PeopleUi) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{BN_CLICKED, EN_CHANGE};
    chrome::set_text(ui.search_window(), "briar").unwrap();
    people_persona_command(ui, people_app::SEARCH_ID, EN_CHANGE);
    people_persona_command(ui, people_app::BEST_ID, BN_CLICKED);
}

#[test]
fn companion_dismissal_retains_a_taskbar_window_that_restores_and_reactivates() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SC_MINIMIZE, WA_INACTIVE, WM_ACTIVATE, WM_KEYDOWN, WM_SYSCOMMAND,
    };
    let _lock = ui_lock();
    for (message, wparam) in [
        (WM_ACTIVATE, WA_INACTIVE as usize),
        (WM_KEYDOWN, 0x1b),
        (WM_SYSCOMMAND, SC_MINIMIZE as usize),
    ] {
        window::popup_test::dismiss(message, wparam);
    }
}

#[test]
fn companion_explicit_quit_and_close_still_terminate() {
    let _lock = ui_lock();
    window::popup_test::quit(chrome::QUIT_MESSAGE);
    window::popup_test::quit(windows_sys::Win32::UI::WindowsAndMessaging::WM_CLOSE);
    window::popup_test::people_settings_quit();
}

#[test]
fn companion_dismissal_quits_only_when_definitely_pinned() {
    use taskbar_pin::Pin;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SC_MINIMIZE, WA_INACTIVE, WM_ACTIVATE, WM_KEYDOWN, WM_SYSCOMMAND,
    };
    let _lock = ui_lock();
    let dismissals = [
        (WM_ACTIVATE, WA_INACTIVE as usize),
        (WM_KEYDOWN, 0x1b),
        (WM_SYSCOMMAND, SC_MINIMIZE as usize),
    ];
    for (message, wparam) in dismissals {
        window::popup_test::pinned_dismissal_quits(message, wparam);
    }
    // A failed or unanswered query must not be mistaken for a pin.
    for pin in [Pin::Unpinned, Pin::Error] {
        taskbar_pin::set_for_test(pin, false);
        for (message, wparam) in dismissals {
            window::popup_test::dismiss(message, wparam);
        }
    }
    taskbar_pin::set_for_test(Pin::Unknown, false);
}

#[test]
fn companion_settings_toggle_pinning_only_as_windows_allows() {
    use taskbar_pin::Pin;
    let _lock = ui_lock();
    assert_eq!(
        window::popup_test::people_pin_item(Pin::Unpinned, true),
        Some((4, true, false))
    );
    assert_eq!(
        window::popup_test::people_pin_item(Pin::Unpinned, false),
        Some((4, false, false))
    );
    assert_eq!(
        window::popup_test::people_pin_item(Pin::Error, false),
        Some((4, false, false))
    );
    assert_eq!(
        window::popup_test::people_pin_item(Pin::Pinned, false),
        Some((4, true, true))
    );
    // Outside tests a checked entry runs the shell's unpin verb; under test it
    // falls back to explaining the user's own unpin step. The entry keeps
    // the action its checkbox showed even if a query changes the state while
    // the menu is open.
    taskbar_pin::set_for_test(Pin::Pinned, true);
    assert_eq!(
        taskbar_pin::menu_item(4),
        (4 | chrome::CHECKED, "Pin to taskbar", true)
    );
    taskbar_pin::set_for_test(Pin::Unknown, true);
    assert_eq!(
        taskbar_pin::request(core::ptr::null_mut()),
        Err("To unpin, right-click the taskbar button and choose Unpin")
    );
    taskbar_pin::set_for_test(Pin::Unpinned, false);
    assert_eq!(taskbar_pin::menu_item(4), (4, "Pin to taskbar", false));
    taskbar_pin::set_for_test(Pin::Pinned, false);
    assert_eq!(
        taskbar_pin::request(core::ptr::null_mut()),
        Err("Couldn't pin to the taskbar"),
        "a Pin entry must never unpin"
    );
    taskbar_pin::set_for_test(Pin::Unknown, false);
}

#[test]
fn companion_pin_query_never_reports_an_unpinned_test_runner_as_pinned() {
    // The real shell query: this test executable is never pinned.
    assert_ne!(taskbar_pin::query_for_test(), taskbar_pin::Pin::Pinned);
}

#[test]
fn companion_pin_query_started_before_an_unpin_cannot_restore_the_pin() {
    use taskbar_pin::Pin;
    let _lock = ui_lock();
    taskbar_pin::set_for_test(Pin::Pinned, true);
    assert_eq!(
        taskbar_pin::stale_query_for_test(Pin::Unpinned, Pin::Pinned),
        Pin::Unpinned,
        "an obsolete answer would quit the unpinned app on dismissal"
    );
    taskbar_pin::set_for_test(Pin::Unknown, false);
}

#[test]
fn people_person_menus_do_not_blank_the_flyout_and_profile_actions_are_not_duplicated() {
    let _lock = ui_lock();
    for card in [false, true] {
        let report = window::popup_test::run(card);
        assert!(
            !report.labels.is_empty(),
            "the menu handler must actually be entered"
        );
        assert_eq!(
            report.before, report.during,
            "nested paint must retain the presented content"
        );
        assert!(
            report.after > report.during,
            "normal rendering must resume after dismissal"
        );
        assert_eq!(
            report
                .labels
                .iter()
                .filter(|label| label.as_str() == "Copy contact")
                .count(),
            1
        );
        assert!(
            report
                .labels
                .iter()
                .any(|label| label == "Start an audio call in Teams")
        );
        assert_eq!(
            report
                .labels
                .iter()
                .any(|label| label == "Start a video call in Teams"),
            !card
        );
        assert_eq!(
            report
                .labels
                .iter()
                .any(|label| label == "Compose an email"),
            !card
        );
        assert!(
            !report.labels.iter().any(|label| label == "Chat in Teams"),
            "Chat already has a direct button"
        );
    }
}

#[test]
fn native_persona_completions_survive_a_modal_menu() {
    let _lock = ui_lock();
    window::popup_test::persona_completion();
    window::popup_test::discard_deferred_on_destroy();
}

#[test]
fn people_hides_the_meeting_banner_at_its_end_without_a_graph_refresh() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_TIMER;
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    assert!(visible(child(window.0, people_app::BANNER_ID)));
    let tick = || Input::Message {
        message: WM_TIMER,
        wparam: people_app::MEETING_TIMER,
        lparam: 0,
    };
    time::FIXED_NOW.store(fixed_now() + 1799, std::sync::atomic::Ordering::Relaxed);
    ui.handle(tick()).unwrap();
    assert!(ui.banner().is_some(), "meeting still in progress");
    time::FIXED_NOW.store(fixed_now() + 1800, std::sync::atomic::Ordering::Relaxed);
    assert!(
        ui.banner().is_none(),
        "painting must not expose an ended meeting"
    );
    ui.handle(tick()).unwrap();
    assert!(!visible(child(window.0, people_app::BANNER_ID)));
    assert!(!ui.has_meeting());
    ui.handle(tick()).unwrap();
    assert!(
        ui.banner().is_none(),
        "late timer messages must be harmless"
    );
}

#[test]
fn people_leaves_ended_meeting_invitees_and_preserves_an_open_person_profile() {
    use app::{Input, Module};
    use people_app::Which;
    use windows_sys::Win32::UI::Controls::{NM_RETURN, NMHDR};
    use windows_sys::Win32::UI::WindowsAndMessaging::{BN_CLICKED, WM_TIMER};
    let _lock = ui_lock();
    for profile in [false, true] {
        time::FIXED_NOW.store(fixed_now(), std::sync::atomic::Ordering::Relaxed);
        let (window, mut ui) = people_view();
        people_persona_command(&mut ui, people_app::BANNER_ID, BN_CLICKED);
        assert_eq!(ui.drill(), "meeting");
        let person = ui.list(Which::Invited).list().row(0).unwrap().id.clone();
        if profile {
            ui.focus_in(Which::Invited, &person);
            let header = NMHDR {
                hwndFrom: ui.list(Which::Invited).view(),
                idFrom: people_app::LIST_IDS[Which::Invited as usize],
                code: NM_RETURN,
            };
            ui.handle(Input::Notify(&raw const header)).unwrap();
            assert_eq!(ui.drill(), person);
        }
        time::FIXED_NOW.store(fixed_now() + 1800, std::sync::atomic::Ordering::Relaxed);
        ui.handle(Input::Message {
            message: WM_TIMER,
            wparam: people_app::MEETING_TIMER,
            lparam: 0,
        })
        .unwrap();
        assert!(!ui.has_meeting());
        if profile {
            assert_eq!(ui.drill(), person, "don't dismiss the person's profile");
            assert!(ui.clear_search().unwrap());
        } else {
            // SAFETY: Reads the focus on this thread's live test window.
            assert_eq!(unsafe { GetFocus() }, ui.search_window());
        }
        assert_eq!(ui.drill(), "home", "Back must not restore expired invitees");
        assert!(!visible(child(window.0, people_app::BANNER_ID)));
        assert!(visible(ui.search_window()));
    }
}

#[test]
fn people_reopen_expires_a_meeting_that_ended_while_minimized_and_rearms_a_running_one() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        KillTimer, MSG, PM_REMOVE, PeekMessageW, WM_TIMER,
    };
    let _lock = ui_lock();
    for ended in [false, true] {
        time::FIXED_NOW.store(fixed_now(), std::sync::atomic::Ordering::Relaxed);
        let (window, mut ui) = people_view();
        people_persona_command(
            &mut ui,
            people_app::BANNER_ID,
            windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED,
        );
        assert_eq!(ui.drill(), "meeting");
        // SAFETY: Minimizing drops the timer, as the iconic-window filter does.
        unsafe { KillTimer(window.0, people_app::MEETING_TIMER) };
        let later = if ended { 1800 } else { 60 };
        time::FIXED_NOW.store(fixed_now() + later, std::sync::atomic::Ordering::Relaxed);
        ui.reopen_for_test();
        assert_eq!(ui.has_meeting(), !ended);
        if ended {
            assert_eq!(ui.drill(), "home", "ended invitees must not reappear");
            assert!(!visible(child(window.0, people_app::BANNER_ID)));
            continue;
        }
        assert_eq!(ui.drill(), "meeting");
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let mut timer = MSG::default();
        let mut armed = false;
        // SAFETY: Reads only timer messages for this test's hidden window.
        while unsafe { PeekMessageW(&raw mut timer, window.0, WM_TIMER, WM_TIMER, PM_REMOVE) } != 0
        {
            armed |= timer.wParam == people_app::MEETING_TIMER;
        }
        assert!(armed, "reopening must rearm the meeting expiry timer");
    }
    time::FIXED_NOW.store(fixed_now(), std::sync::atomic::Ordering::Relaxed);
}

#[test]
fn native_persona_tabs_show_details_and_organization_navigation_returns_to_the_same_tab() {
    use app::{Input, Module};
    use companion::persona::Section;
    use windows_sys::Win32::UI::Controls::{NM_RETURN, NMHDR};
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    open_people_persona(&mut ui);
    let original = ui.drill().to_owned();
    assert_eq!(ui.persona_for_test().state.section, Section::Overview);
    assert_eq!(
        (0..3)
            .map(|index| text(child(window.0, persona_view::TAB_ID + index)))
            .collect::<Vec<_>>(),
        ["Overview, selected", "Organization", "Files"]
    );
    assert!(find(window.0, persona_view::TAB_ID + 3).is_null());
    assert!(find(window.0, persona_view::TAB_ID + 4).is_null());
    assert!(text(child(window.0, persona_view::TEXT_ID)).contains("+1 202-555-0100"));
    let favorites = ui.favorite_ids().to_vec();
    for (index, expected) in [(1, "Casey Example"), (2, "Project brief")] {
        people_persona_command(&mut ui, persona_view::TAB_ID + index, BN_CLICKED);
        assert!(text(child(window.0, persona_view::TAB_ID + index)).contains("selected"));
        assert_eq!(
            ui.persona_for_test().list.list().len(),
            if index == 1 { 3 } else { 1 }
        );
        let _ = com::take_drawn();
        let surface = paint_module(&ui, window.0, theme(false, false), (450, 724));
        assert!(com::take_drawn().iter().any(|line| line.contains(expected)));
        surface.write_png(
            &std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("persona-section-{index}.png")),
        );
    }
    people_persona_command(&mut ui, persona_view::TAB_ID + 1, BN_CLICKED);
    // Focus the native manager row, then deliver its native Enter notification.
    let view = ui.persona_for_test().list.view();
    let mut item = windows_sys::Win32::UI::Controls::LVITEMW {
        state: windows_sys::Win32::UI::Controls::LVIS_FOCUSED
            | windows_sys::Win32::UI::Controls::LVIS_SELECTED,
        stateMask: windows_sys::Win32::UI::Controls::LVIS_FOCUSED
            | windows_sys::Win32::UI::Controls::LVIS_SELECTED,
        ..windows_sys::Win32::UI::Controls::LVITEMW::default()
    };
    // SAFETY: The native list and this synchronous state structure are live.
    unsafe {
        SendMessageW(
            view,
            windows_sys::Win32::UI::Controls::LVM_SETITEMSTATE,
            0,
            (&raw mut item) as isize,
        )
    };
    let header = NMHDR {
        hwndFrom: view,
        idFrom: persona_view::LIST_ID,
        code: NM_RETURN,
    };
    ui.handle(Input::Notify(&raw const header)).unwrap();
    assert_eq!(ui.drill(), "example-manager");
    assert_eq!(ui.persona_for_test().state.section, Section::Organization);
    assert!(ui.clear_search().unwrap());
    assert_eq!(ui.drill(), original);
    assert_eq!(ui.persona_for_test().state.section, Section::Organization);
    assert_eq!(
        ui.favorite_ids(),
        favorites,
        "organization navigation must not change favorites"
    );
    assert!(ui.clear_search().unwrap());
    assert_eq!(ui.drill(), "home");
}

include!("organization_preview_ui.rs");

#[test]
fn shared_rendering_people_files_accepts_shared_artwork_messages() {
    use app::{Input, Module};
    use companion::files::Kind;
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;
    let _lock = ui_lock();
    // SAFETY: Initializes this test thread's COM apartment, balanced below.
    let initialized = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    } >= 0;
    let (_window, mut ui) = people_view();
    open_people_persona(&mut ui);
    people_persona_command(&mut ui, persona_view::TAB_ID + 2, BN_CLICKED);
    assert_eq!(ui.persona_icon_requests_for_test(), ["docx"]);
    assert!(people_app::PeopleUi::handles(
        file_icons::FILE_ICON_MESSAGE,
        0
    ));
    assert!(people_app::PeopleUi::handles(
        file_icons::SHELL_ICON_MESSAGE,
        0
    ));
    let bytes = include_bytes!(r"..\..\fixtures\images\avatar-96.png");
    let expected = com::decode(bytes).unwrap();
    let result = Box::new(file_icons::FileIconResult {
        asset: String::from("docx"),
        bytes: Some(bytes.to_vec()),
    });
    ui.handle(Input::Message {
        message: file_icons::FILE_ICON_MESSAGE,
        wparam: 0,
        lparam: Box::into_raw(result) as isize,
    })
    .unwrap();
    assert_eq!(
        ui.persona_for_test().list.file_icon("docx", Kind::Word),
        Some(&expected)
    );
    assert!(ui.persona_icon_requests_for_test().is_empty());
    // Artwork is public and keyed by type, so navigating away and back reuses it.
    people_persona_command(&mut ui, persona_view::TAB_ID, BN_CLICKED);
    people_persona_command(&mut ui, persona_view::TAB_ID + 2, BN_CLICKED);
    assert_eq!(
        ui.persona_for_test().list.file_icon("docx", Kind::Word),
        Some(&expected)
    );
    assert!(ui.persona_icon_requests_for_test().is_empty());
    people_app::PeopleUi::discard(Input::Message {
        message: file_icons::SHELL_ICON_MESSAGE,
        wparam: 0,
        lparam: Box::into_raw(Box::new(file_icons::ShellIconResult {
            extension: String::from("docx"),
            image: None,
        })) as isize,
    });
    if initialized {
        // SAFETY: Balances the successful COM initialization above.
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    }
}

include!("calendar_participant_photos_ui_tests.rs");

#[test]
fn native_persona_rejects_old_person_and_account_results_and_announces_permission_failures() {
    use app::Module;
    use companion::persona::{Contact, Data};
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    open_people_persona(&mut ui);
    let generation = ui.persona_for_test().state.generation;
    let account = ui.account_tag();
    let before = text(child(window.0, persona_view::TEXT_ID));
    ui.receive_for_test(
        account + 1,
        people_net::Outcome::Persona(
            generation,
            Box::new(Data::failed(
                companion::persona::Section::Overview,
                Cause::Http(403),
            )),
        ),
    );
    assert_eq!(text(child(window.0, persona_view::TEXT_ID)), before);
    ui.receive_for_test(
        account,
        people_net::Outcome::Persona(
            generation - 1,
            Box::new(Data::Contact(Ok(Contact::default()))),
        ),
    );
    assert_eq!(text(child(window.0, persona_view::TEXT_ID)), before);
    ui.receive_for_test(
        account,
        people_net::Outcome::Persona(
            generation,
            Box::new(Data::failed(
                companion::persona::Section::Overview,
                Cause::Http(403),
            )),
        ),
    );
    assert!(text(child(window.0, persona_view::TEXT_ID)).contains("Permission required"));
    assert!(visible(child(window.0, persona_view::RETRY_ID)));
    assert!(ui.clear_search().unwrap());
    ui.receive_for_test(
        account,
        people_net::Outcome::Persona(generation, Box::new(Data::Contact(Ok(Contact::default())))),
    );
    assert!(matches!(
        ui.persona_for_test().state.contact,
        companion::persona::Load::Idle
    ));
}

#[test]
fn native_persona_has_accessible_tabs_and_scrollable_contact_details_at_narrow_high_dpi() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    open_people_persona(&mut ui);
    ui.handle(Input::Layout(510, 1086, 144)).unwrap();
    people_persona_command(&mut ui, persona_view::TAB_ID, BN_CLICKED);
    assert!(visible(ui.persona_for_test().list.view()));
    assert!(ui.persona_for_test().list.list().len() >= 3);
    for (index, section) in companion::persona::Section::ALL.iter().enumerate() {
        let control = child(window.0, persona_view::TAB_ID + index);
        assert!(text(control).starts_with(section.label()));
        let mut rect = RECT::default();
        // SAFETY: The child control is live and rect is writable.
        assert_ne!(unsafe { GetWindowRect(control, &raw mut rect) }, 0);
        assert!(
            rect.left >= 0 && rect.right <= 510 && rect.bottom <= 1086,
            "{:?}",
            [rect.left, rect.top, rect.right, rect.bottom]
        );
        // SAFETY: Reads only the native tab order of the test's parent.
        let next = unsafe { GetNextDlgTabItem(window.0, control, 0) };
        assert!(!next.is_null());
    }
    ui.handle(Input::Scroll(100)).unwrap();
}

#[test]
fn native_persona_waits_for_confirmation_then_shows_loading_partial_results_and_retry() {
    use companion::persona::{Data, Load, Members, Organization, Section};
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    ui.use_live();
    open_people_persona(&mut ui);
    assert!(matches!(ui.persona_for_test().state.contact, Load::Idle));
    assert!(text(child(window.0, persona_view::TEXT_ID)).contains("account is confirmed"));
    let account = ui.account_tag();
    ui.receive_for_test(
        account,
        people_net::Outcome::Account(Ok(("test-account-1".into(), false))),
    );
    assert!(matches!(ui.persona_for_test().state.contact, Load::Loading));
    assert!(text(child(window.0, persona_view::TEXT_ID)).contains("Loading"));
    people_persona_command(&mut ui, persona_view::TAB_ID + 1, BN_CLICKED);
    let manager =
        companion::persona::parse_contact(include_bytes!(r"..\..\fixtures\persona\manager.json"))
            .unwrap()
            .person;
    let generation = ui.persona_for_test().state.generation;
    ui.receive_for_test(
        account,
        people_net::Outcome::Persona(
            generation,
            Box::new(Data::Organization(Ok(Organization {
                manager: Ok(Some(manager)),
                reports: Err(Cause::Http(403)),
                ..Organization::default()
            }))),
        ),
    );
    assert_eq!(ui.persona_for_test().list.list().len(), 2);
    assert!(
        text(child(window.0, persona_view::TEXT_ID))
            .contains("Direct reports: Permission required")
    );
    assert!(visible(child(window.0, persona_view::RETRY_ID)));
    people_persona_command(&mut ui, persona_view::RETRY_ID, BN_CLICKED);
    assert!(matches!(
        ui.persona_for_test().state.organization,
        Load::Loading
    ));
    ui.receive_for_test(
        account,
        people_net::Outcome::Persona(
            generation,
            Box::new(Data::Organization(Ok(Organization {
                manager: Ok(None),
                reports: Ok(Members::default()),
                ..Organization::default()
            }))),
        ),
    );
    assert!(text(child(window.0, persona_view::TEXT_ID)).contains("No manager listed"));
    assert!(!visible(child(window.0, persona_view::RETRY_ID)));
    assert_eq!(ui.persona_for_test().state.section, Section::Organization);
    // A real account change clears the complete profile and its memory-only history.
    ui.receive_for_test(
        account,
        people_net::Outcome::Top(Ok(people_net::Loaded {
            fetched: time::utc_now().unwrap(),
            people: Vec::new(),
            object: "test-account-2".into(),
            stored: false,
            changed: true,
        })),
    );
    assert_eq!(ui.drill(), "home");
    assert!(matches!(
        ui.persona_for_test().state.organization,
        Load::Idle
    ));
    assert_ne!(ui.account_tag(), account);
    assert!(!visible(child(window.0, persona_view::TAB_ID)));
}

#[test]
fn people_offers_no_actions_before_the_account_is_confirmed() {
    use people_app::Which;
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    // Live mode with the stored (cached) people: nothing confirmed yet.
    ui.use_live();
    let before = ui.favorite_ids().to_vec();
    let id = ui.list(Which::Top).list().row(0).unwrap().id.clone();
    ui.focus_in(Which::Top, &id);
    ui.toggle_focused();
    assert_eq!(ui.favorite_ids(), before, "a cached row changed favorites");
    assert!(ui.status().contains("confirmed"), "{}", ui.status());
    ui.copy_focused();
    assert_ne!(ui.status(), "Contact copied");
    // This session's account check confirms the store's account.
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
    ui.focus_in(Which::Top, &id);
    ui.toggle_focused();
    assert!(ui.favorite_ids().contains(&id), "{}", ui.status());
}

#[test]
fn people_confirms_the_account_when_there_are_no_enrichment_targets() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.prepare_empty_people_for_confirmation();
    ui.start_photos_for_test();
    assert!(ui.enrichment_pending_for_test());
}

#[test]
fn self_photo_checks_are_reenabled_on_reopen_without_overlapping_jobs() {
    let _lock = ui_lock();
    let (window, files) = files_view();
    let mut calendar = calendar_ui::CalendarUi::new(window.0, 450, 724, 96).unwrap();
    calendar.use_live().unwrap();
    calendar.set_photo_state_for_test(true, true);
    calendar.reset_photo_check_for_test();
    assert_eq!(calendar.photo_state_for_test(), (false, true));
    calendar.receive_for_test(calendar.account_tag(), live::Outcome::Photo(Ok(None)));
    assert_eq!(calendar.photo_state_for_test(), (false, false));

    let mut files = files;
    files.use_live();
    files.set_photo_state_for_test(true, true);
    files.reset_photo_check_for_test();
    assert_eq!(files.photo_state_for_test(), (false, true));
    files.receive_for_test(files.account_tag(), files_net::Outcome::Photo(Ok(None)));
    assert_eq!(files.photo_state_for_test(), (false, false));

    let (_window, mut people) = people_view();
    people.use_live();
    people.set_me_photo_state_for_test(true, true);
    people.reset_me_photo_check_for_test();
    assert_eq!(people.me_photo_state_for_test(), (false, true));
    people.receive_for_test(people.account_tag(), people_net::Outcome::Me(Ok(None)));
    assert_eq!(people.me_photo_state_for_test(), (false, false));
}

#[test]
fn people_restores_owned_cached_photos_after_delayed_account_confirmation() {
    let _lock = ui_lock();
    // SAFETY: Initializes WIC's COM apartment on this test thread; balanced below.
    let initialized = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    } >= 0;
    let object = "test-account-1";
    let id = "11111111-2222-3333-4444-555555555555";
    for owned in [false, true] {
        let store = TestStore::new(if owned {
            "people-owned-photos"
        } else {
            "people-other-photos"
        });
        let directory = store.wide();
        let owner = if owned { object } else { "test-account-2" };
        cache::confirm(&directory, owner, || true).unwrap().unwrap();
        let now = time::utc_now().unwrap().seconds();
        let photos = vec![companion::photos::Photo {
            id: String::from(id),
            fetched: now,
            used: now,
            bytes: Some(include_bytes!(r"..\..\fixtures\images\avatar-48.jpg").to_vec()),
        }];
        assert!(
            cache::store_owned(
                &directory,
                owner,
                companion::cache::File::Photos,
                &companion::photos::encode(&photos),
            )
            .unwrap()
        );
        let (_window, mut ui) = people_view();
        ui.use_live();
        ui.use_store_for_test(directory);
        assert!(!ui.has_photo(id));
        ui.receive_for_test(
            ui.account_tag(),
            people_net::Outcome::Account(Ok((String::from(object), false))),
        );
        assert_eq!(
            ui.has_photo(id),
            owned,
            "restore only the confirmed account's images"
        );
        ui.set_profile_for_test(id);
        assert_eq!(
            ui.shown_enrichment_for_test(4)
                .photos
                .iter()
                .any(|asked| asked == id),
            !owned,
            "a fresh cached photo must not be fetched again",
        );
    }
    if initialized {
        // SAFETY: Balances the successful COM initialization above.
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    }
}

#[test]
fn people_restores_owned_favorites_before_the_first_edit() {
    let _lock = ui_lock();
    let store = TestStore::new("people-confirmed-favorites");
    let wide = store.wide();
    let object = "test-account-1";
    let people = demo_people();
    let mut favorites = companion::people::Favorites::default();
    favorites.add(&people[0].id).unwrap();
    cache::confirm(&wide, object, || true).unwrap().unwrap();
    assert!(
        cache::store_owned(
            &wide,
            object,
            companion::cache::File::Favorites,
            &companion::people::encode_saved(&favorites, &people),
        )
        .unwrap()
    );
    let now = time::utc_now().unwrap();
    let today = time::clock().unwrap().now.date.days();
    let invitee = people[1].clone();
    let meeting = companion::people::Meeting {
        start: now.seconds() - 3_600,
        end: now.seconds() + 3_600,
        day: today,
        subject: String::from("Saved meeting"),
        organizer: invitee.id.clone(),
        invitees: vec![invitee],
        ..companion::people::Meeting::default()
    };
    assert!(
        cache::store_owned(
            &wide,
            object,
            companion::cache::File::Invitees,
            &companion::people::encode_meetings(&[meeting]),
        )
        .unwrap()
    );

    let (window, mut ui) = people_view();
    ui.use_live();
    ui.use_store_for_test(wide.clone());
    // SAFETY: Remove the sample meeting timer from this hidden test window.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(window.0, people_app::MEETING_TIMER);
    }
    assert!(ui.favorite_ids().is_empty());
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from(object), false))),
    );

    assert_eq!(ui.favorite_ids(), favorites.ids());
    assert_eq!(ui.saved_ids_for_test(), [people[0].id.clone()]);
    assert!(ui.has_meeting());
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let mut timer = windows_sys::Win32::UI::WindowsAndMessaging::MSG::default();
    let mut meeting_timer = false;
    // SAFETY: Read only timer messages for this test's hidden parent window.
    while unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::PeekMessageW(
            &raw mut timer,
            window.0,
            windows_sys::Win32::UI::WindowsAndMessaging::WM_TIMER,
            windows_sys::Win32::UI::WindowsAndMessaging::WM_TIMER,
            windows_sys::Win32::UI::WindowsAndMessaging::PM_REMOVE,
        )
    } != 0
    {
        meeting_timer |= timer.wParam == people_app::MEETING_TIMER;
    }
    assert!(
        meeting_timer,
        "restoring an active meeting must arm its expiry timer"
    );
    ui.focus_in(people_app::Which::Top, &people[1].id);
    ui.toggle_focused();
    let persisted = people_app::read_account(Some(&wide), object);
    assert_eq!(
        persisted.favorites.ids(),
        [people[0].id.as_str(), people[1].id.as_str()]
    );
}

#[test]
fn failed_people_search_is_not_cached_for_reopen() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    let generation = ui.search_generation();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Search(generation, Err(Cause::Http(503))),
    );
    assert!(!ui.server_search_cached_for_test());
}

#[test]
fn the_account_button_shows_initials_from_the_token_until_a_photo_loads() {
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    let region = user_locale();
    let claims = |given: &str, family: &str, name: &str| companion::token::Claims {
        tenant: String::from("synthetic-tenant"),
        object: String::from("synthetic-object"),
        given: given.to_owned(),
        family: family.to_owned(),
        name: name.to_owned(),
    };
    for (dark, high, theme_name) in [
        (false, false, "light"),
        (true, false, "dark"),
        (false, true, "contrast"),
    ] {
        let theme = theme(dark, high);
        ui.set_account(&claims("åse", "østby", "Åse Østby"));
        let _ = com::take_drawn();
        let surface = render_module(
            &ui,
            window.0,
            theme,
            (450, 724),
            &format!("people-initials-{theme_name}-{region}"),
        );
        assert!(com::take_drawn().iter().any(|text| text == "ÅØ"));
        // Inside the 28-DIP circle at [402, 12, 430, 40], left of the letters.
        let (fill, _) =
            palette::avatar_colors(companion::list::avatar_color("synthetic-object"), theme);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "Colour channels are in 0..=1"
        )]
        let channel = |value: f32| (value * 255.0).round() as u32;
        let expected = channel(fill.blue) << 16 | channel(fill.green) << 8 | channel(fill.red);
        assert_eq!(surface.pixel(405, 26), expected, "avatar fill {theme_name}");
    }
    // Without a usable letter the button keeps the person glyph.
    let locale = search::Locale::default();
    assert!(chrome::Monogram::new(&locale, &claims("", "", "42")).is_none());
    assert!(chrome::Monogram::new(&locale, &claims("", "", "")).is_none());
}

#[test]
fn an_account_change_clears_people_state_and_drops_older_jobs() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    let old = ui.account_tag();
    assert!(!ui.favorite_ids().is_empty() && ui.has_meeting());
    // The account check finds the store was another account's.
    let people =
        companion::people::parse_people(include_bytes!(r"..\..\fixtures\people\demo.json")).unwrap();
    ui.receive_for_test(
        old,
        people_net::Outcome::Top(Ok(people_net::Loaded {
            fetched: time::utc_now().unwrap(),
            people: people[..2].to_vec(),
            object: String::from("test-account-2"),
            stored: false,
            changed: true,
        })),
    );
    assert!(
        ui.favorite_ids().is_empty(),
        "the other account's favorites"
    );
    assert!(!ui.has_meeting(), "the other account's meeting");
    assert_ne!(ui.account_tag(), old, "a new account generation");
    // A job started for the earlier account answers late: dropped.
    ui.receive_for_test(
        old,
        people_net::Outcome::Top(Ok(people_net::Loaded {
            fetched: time::utc_now().unwrap(),
            people,
            object: String::from("test-account-1"),
            stored: false,
            changed: false,
        })),
    );
    assert_eq!(ui.list(people_app::Which::Top).list().len(), 2);
}

/// Types `query` into People's search box as the user would.
fn people_type(ui: &mut people_app::PeopleUi, query: &str) {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::EN_CHANGE;
    let wide: Vec<u16> = query.encode_utf16().chain([0]).collect();
    // SAFETY: The search edit is live; the text is NUL-terminated.
    unsafe { SetWindowTextW(ui.search_window(), wide.as_ptr()) };
    ui.handle(Input::Command {
        id: people_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
}

/// Enter in People's search box (the dialog manager's IDOK, routed to it).
fn people_enter(ui: &mut people_app::PeopleUi) {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;
    ui.handle(Input::Command {
        id: people_app::SEARCH_ID,
        notification: BN_CLICKED,
        control: ui.search_window(),
    })
    .unwrap();
}

fn demo_people() -> Vec<companion::people::Person> {
    companion::people::parse_people(include_bytes!(r"..\..\fixtures\people\demo.json")).unwrap()
}

#[test]
fn people_search_matches_word_starts_resets_selection_and_enter_opens_the_first_card() {
    use people_app::Which;
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    // Word starts only: "sheim" is inside "Åsheim", not at its start.
    people_type(&mut ui, "sheim");
    assert_eq!((ui.best(), ui.list(Which::Top).list().len()), (None, 0));
    people_type(&mut ui, "\u{e5}sh");
    assert_eq!(ui.best(), Some("p-9a0b1c-garnet"));
    // A query change resets the selection, even when the row survives.
    people_type(&mut ui, "a");
    ui.focus_in(Which::Top, "p-1a2b3c-avery");
    assert!(focused_item(ui.list(Which::Top)).is_some());
    people_type(&mut ui, "a c");
    assert!(
        ui.list(Which::Top)
            .list()
            .visible()
            .any(|row| row.id == "p-1a2b3c-avery")
    );
    assert_eq!(focused_item(ui.list(Which::Top)), None, "selection reset");
    // Enter opens the first result's card when the list is current.
    people_type(&mut ui, "seed");
    people_enter(&mut ui);
    assert_eq!(ui.drill(), "p-4d5e6f-briar");
}

#[test]
fn people_enter_waits_for_the_server_tier_and_partial_results_are_labelled() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Top(Ok(people_net::Loaded {
            fetched: time::utc_now().unwrap(),
            people: demo_people(),
            object: String::from("test-account-1"),
            stored: false,
            changed: false,
        })),
    );
    people_type(&mut ui, "avery");
    // The server tier for this query has not answered: not current.
    people_enter(&mut ui);
    assert_eq!(ui.drill(), "home");
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Search(
            ui.search_generation(),
            Ok(companion::people::Found {
                people: Vec::new(),
                partial: true,
            }),
        ),
    );
    assert!(ui.status().ends_with("\u{b7} Partial"), "{}", ui.status());
    people_enter(&mut ui);
    assert_eq!(ui.drill(), "p-1a2b3c-avery");
}

#[test]
fn a_failed_account_check_keeps_people_actions_off_and_says_so() {
    use people_app::Which;
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Err(companion::graph::Cause::Local)),
    );
    assert!(
        ui.status().contains("Couldn't confirm your account"),
        "{}",
        ui.status()
    );
    let before = ui.favorite_ids().to_vec();
    let id = ui.list(Which::Top).list().row(0).unwrap().id.clone();
    ui.focus_in(Which::Top, &id);
    ui.toggle_focused();
    assert_eq!(ui.favorite_ids(), before);
    assert!(
        ui.status().contains("couldn't be confirmed"),
        "{}",
        ui.status()
    );
}

/// A successful server answer for `ui`'s current query.
fn people_found(ui: &mut people_app::PeopleUi, partial: bool) {
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Search(
            ui.search_generation(),
            Ok(companion::people::Found {
                people: Vec::new(),
                partial,
            }),
        ),
    );
}

#[test]
fn people_search_schedules_photos_for_current_results() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.intercept_enrichments_for_test();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-1"), false))),
    );
    people_type(&mut ui, "synthetic");
    let id = "11111111-2222-4333-8444-555555555555";
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Search(
            ui.search_generation(),
            Ok(companion::people::Found {
                people: vec![companion::people::Person {
                    id: String::from(id),
                    name: String::from("Synthetic Person"),
                    ..Default::default()
                }],
                partial: false,
            }),
        ),
    );
    assert_eq!(ui.best(), Some(id));
    assert!(ui.shown_enrichment_for_test(4).photos.iter().any(|asked| asked == id));
    assert!(ui.enrichments_for_test() > 0);
}

#[test]
fn people_search_photo_work_waits_for_running_enrichment_and_uses_current_query() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-1"), false))),
    );
    ui.intercept_enrichments_for_test();
    ui.set_enrichment_running_for_test(1);
    people_type(&mut ui, "old");
    let old_generation = ui.search_generation();
    let gate = ui.search_gate_for_test();
    let old_search_tag = gate.search_tag();
    people_type(&mut ui, "new");
    assert!(!gate.search_is_current(old_search_tag));
    assert!(gate.search_is_current(gate.search_tag()));
    let person = |id: &str, name: &str| companion::people::Person {
        id: String::from(id),
        name: String::from(name),
        ..Default::default()
    };
    let old = "11111111-2222-4333-8444-555555555551";
    let current = "11111111-2222-4333-8444-555555555552";
    for (generation, id, name) in [
        (old_generation, old, "Old Person"),
        (ui.search_generation(), current, "New Person"),
    ] {
        ui.receive_for_test(
            ui.account_tag(),
            people_net::Outcome::Search(
                generation,
                Ok(companion::people::Found {
                    people: vec![person(id, name)],
                    partial: false,
                }),
            ),
        );
    }
    assert_eq!(ui.enrichments_for_test(), 0);
    assert_eq!(ui.best(), Some(current));
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Enrichment {
            photos: Vec::new(),
            profile: None,
            refresh_data: false,
            data_fresh: false,
        },
    );
    assert_eq!(ui.enrichments_for_test(), 1);
    let photos = ui.shown_enrichment_for_test(4).photos;
    assert!(photos.iter().any(|id| id == current));
    assert!(!photos.iter().any(|id| id == old));
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Photos(vec![(String::from(current), None)]),
    );
    assert!(!ui.shown_enrichment_for_test(4).photos.iter().any(|id| id == current));
}

#[test]
fn people_search_photo_candidates_are_bounded() {
    use app::{Input, Module};
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-1"), false))),
    );
    ui.intercept_enrichments_for_test();
    people_type(&mut ui, "synthetic");
    let people = (0..60)
        .map(|index| companion::people::Person {
            id: format!("11111111-2222-4333-8444-{index:012}"),
            name: format!("Synthetic {index:02}"),
            ..Default::default()
        })
        .collect();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Search(
            ui.search_generation(),
            Ok(companion::people::Found {
                people,
                partial: false,
            }),
        ),
    );
    let photos = ui.shown_enrichment_for_test(4).photos;
    let rows = ui.list(people_app::Which::Top).list().viewport_rows();
    assert_eq!(photos.len(), rows.len() + 1);
    assert!(photos.len() < 20, "only viewport photos should be requested");
    assert!(photos.iter().any(|id| Some(id.as_str()) == ui.best()));
    let last = "11111111-2222-4333-8444-000000000059";
    assert!(!photos.iter().any(|id| id == last));
    let gate = ui.search_gate_for_test();
    let before_resize = gate.search_tag();
    ui.handle(Input::Layout(450, 950, 96)).unwrap();
    assert!(!gate.search_is_current(before_resize));
    assert!(ui.shown_enrichment_for_test(4).photos.len() > photos.len());
    let before_scroll = gate.search_tag();
    ui.focus_in(people_app::Which::Top, last);
    assert!(!gate.search_is_current(before_scroll));
    assert!(ui.shown_enrichment_for_test(4).photos.iter().any(|id| id == last));
}

#[test]
fn people_search_loads_photos_when_preload_replaces_a_visible_person() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.intercept_enrichments_for_test();
    let person = |id: &str| companion::people::Person {
        id: String::from(id),
        name: String::from("Synthetic Person"),
        ..Default::default()
    };
    let old = "11111111-2222-4333-8444-555555555551";
    let new = "11111111-2222-4333-8444-555555555552";
    let loaded = |id| {
        people_net::Outcome::Top(Ok(people_net::Loaded {
            fetched: time::utc_now().unwrap(),
            people: vec![person(id)],
            object: String::from("test-account-1"),
            stored: false,
            changed: false,
        }))
    };
    ui.receive_for_test(ui.account_tag(), loaded(old));
    people_type(&mut ui, "synthetic");
    assert_eq!(ui.best(), Some(old));
    let before = ui.enrichments_for_test();
    ui.receive_for_test(ui.account_tag(), loaded(new));
    assert_eq!(ui.best(), Some(new));
    assert!(ui.enrichments_for_test() > before);
}

#[test]
fn people_search_keeps_home_presence_and_cancels_photos_on_open() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.intercept_enrichments_for_test();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-1"), false))),
    );
    let home = "11111111-2222-4333-8444-555555555551";
    ui.contact_enrichment_for_test(home, "person@example.invalid");
    people_type(&mut ui, "synthetic");
    let found = "11111111-2222-4333-8444-555555555552";
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Search(
            ui.search_generation(),
            Ok(companion::people::Found {
                people: vec![companion::people::Person {
                    id: String::from(found),
                    name: String::from("Synthetic Person"),
                    ..Default::default()
                }],
                partial: false,
            }),
        ),
    );
    let asked = ui.shown_enrichment_for_test(13);
    assert!(asked.presence_ids.iter().any(|id| id == home));
    assert!(!asked.photos.iter().any(|id| id == home));
    let gate = ui.search_gate_for_test();
    let tag = gate.search_tag();
    people_enter(&mut ui);
    assert_eq!(ui.drill(), found);
    assert!(!gate.search_is_current(tag));
}

#[test]
fn clearing_search_rechecks_home_photos_after_search_work_finished() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-1"), false))),
    );
    ui.contact_enrichment_for_test(
        "11111111-2222-4333-8444-555555555555",
        "person@example.invalid",
    );
    ui.intercept_enrichments_for_test();
    people_type(&mut ui, "synthetic");
    let before = ui.enrichments_for_test();
    people_type(&mut ui, "");
    assert!(ui.enrichments_for_test() > before);
}

#[test]
fn people_search_photo_results_are_posted_before_the_next_fetch() {
    use std::cell::{Cell, RefCell};
    use companion::graph::Cause;

    let ids = (1..=3)
        .map(|index| format!("11111111-2222-4333-8444-{index:012}"))
        .collect::<Vec<_>>();
    let events = RefCell::new(Vec::new());
    let count = Cell::new(0);
    let current = Cell::new(true);
    let answers = people_net::fetch_photos(
        &ids,
        |_| {
            let index = count.get();
            count.set(index + 1);
            events.borrow_mut().push(format!("fetch {index}"));
            if index == 1 {
                current.set(false);
                Err(Cause::Http(429))
            } else {
                Ok(vec![1])
            }
        },
        || false,
        || current.get(),
        &|outcome| {
            match outcome {
                people_net::Outcome::Photo(id, _) => {
                    assert_eq!(id, ids[0]);
                    events.borrow_mut().push(String::from("photo"));
                }
                people_net::Outcome::PhotoFailure(_) => {
                    events.borrow_mut().push(String::from("failure"));
                }
                _ => panic!("unexpected outcome"),
            }
            true
        },
        true,
    );
    assert_eq!(answers.len(), 1);
    assert_eq!(*events.borrow(), ["fetch 0", "photo", "fetch 1"]);
}

#[test]
fn people_photo_stream_keeps_negative_answers_and_stops_on_failure() {
    use std::cell::{Cell, RefCell};
    use companion::graph::Cause;

    let ids = (1..=3)
        .map(|index| format!("11111111-2222-4333-8444-{index:012}"))
        .collect::<Vec<_>>();
    let count = Cell::new(0);
    let events = RefCell::new(Vec::new());
    let answers = people_net::fetch_photos(
        &ids,
        |_| {
            let index = count.get();
            count.set(index + 1);
            Err(Cause::Http(if index == 0 { 404 } else { 429 }))
        },
        || false,
        || true,
        &|outcome| {
            match outcome {
                people_net::Outcome::Photo(id, bytes) => {
                    assert_eq!((id, bytes), (ids[0].clone(), None));
                    events.borrow_mut().push("negative");
                }
                people_net::Outcome::PhotoFailure(Cause::Http(429)) => {
                    events.borrow_mut().push("throttle");
                }
                _ => panic!("unexpected outcome"),
            }
            true
        },
        true,
    );
    assert_eq!(answers, vec![(ids[0].clone(), None)]);
    assert_eq!(count.get(), 2);
    assert_eq!(*events.borrow(), ["negative", "throttle"]);
}

#[test]
fn people_streamed_photos_draw_before_one_batch_is_persisted() {
    let _lock = ui_lock();
    // SAFETY: Initializes WIC on this test thread; balanced below.
    let initialized = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    } >= 0;
    let store = TestStore::new("people-streamed-photos");
    let directory = store.wide();
    let object = "test-account-1";
    cache::confirm(&directory, object, || true).unwrap().unwrap();
    assert!(cache::store_owned(
        &directory,
        object,
        companion::cache::File::Photos,
        &companion::photos::encode(&[]),
    ).unwrap());
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.use_store_for_test(directory.clone());
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from(object), false))),
    );
    let id = String::from("11111111-2222-4333-8444-555555555555");
    let bytes = include_bytes!(r"..\..\fixtures\images\avatar-48.jpg").to_vec();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Photo(id.clone(), Some(bytes.clone())),
    );
    assert!(ui.has_photo(&id));
    let read = || cache::read_owned(&directory, object, companion::cache::File::Photos)
        .unwrap()
        .map(|data| companion::photos::decode(&data).unwrap())
        .unwrap_or_default();
    assert!(read().is_empty());
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Enrichment {
            photos: vec![(id.clone(), Some(bytes))],
            profile: None,
            refresh_data: false,
            data_fresh: true,
        },
    );
    assert!(read().iter().any(|photo| photo.id == id));
    if initialized {
        // SAFETY: Balances the successful initialization above.
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    }
}

#[test]
fn people_search_photo_work_survives_a_presence_retry() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_TIMER;
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-1"), false))),
    );
    ui.intercept_enrichments_for_test();
    ui.set_enrichment_running_for_test(1);
    people_type(&mut ui, "synthetic");
    let id = "11111111-2222-4333-8444-555555555555";
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Search(
            ui.search_generation(),
            Ok(companion::people::Found {
                people: vec![companion::people::Person {
                    id: String::from(id),
                    name: String::from("Synthetic Person"),
                    ..Default::default()
                }],
                partial: false,
            }),
        ),
    );
    assert_eq!(ui.enrichments_for_test(), 0);
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::PresenceRetry { profile: None },
    );
    assert!(ui.pending_retry_for_test(3));
    assert_eq!(ui.retry_enrichment_for_test() & 0b1101, 0b1101);
    ui.retry_for_test(3);
    ui.handle(Input::Message {
        message: WM_TIMER,
        wparam: app::RETRY_TIMER,
        lparam: 0,
    })
    .unwrap();
    assert_eq!(ui.enrichments_for_test(), 1);
}

#[test]
fn people_search_cancellation_starts_current_photos_and_presence_without_retry_delay() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-1"), false))),
    );
    ui.intercept_enrichments_for_test();
    ui.set_enrichment_running_for_test(1);
    people_type(&mut ui, "synthetic");
    let id = "11111111-2222-4333-8444-555555555555";
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Search(
            ui.search_generation(),
            Ok(companion::people::Found {
                people: vec![companion::people::Person {
                    id: String::from(id),
                    name: String::from("Synthetic Person"),
                    ..Default::default()
                }],
                partial: false,
            }),
        ),
    );
    assert_eq!(ui.enrichments_for_test(), 0);
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::SearchCancelled {
            photos: Vec::new(),
            profile: None,
            presence: true,
        },
    );
    assert!(!ui.pending_retry_for_test(3));
    assert_eq!(ui.enrichments_for_test(), 1);
}

#[test]
fn people_search_cancellation_respects_an_existing_throttle() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-1"), false))),
    );
    ui.intercept_enrichments_for_test();
    ui.set_enrichment_running_for_test(1);
    people_type(&mut ui, "synthetic");
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::PhotoFailure(companion::graph::Cause::Http(429)),
    );
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::SearchCancelled {
            photos: Vec::new(),
            profile: None,
            presence: true,
        },
    );
    assert!(ui.pending_retry_for_test(3));
    assert_eq!(ui.retry_enrichment_for_test() & 0b1101, 0b1101);
    assert_eq!(ui.enrichments_for_test(), 0);
}

#[test]
fn clearing_search_resumes_interrupted_home_photos() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-1"), false))),
    );
    ui.contact_enrichment_for_test(
        "11111111-2222-4333-8444-555555555555",
        "person@example.invalid",
    );
    ui.intercept_enrichments_for_test();
    ui.set_enrichment_running_for_test(1);
    people_type(&mut ui, "synthetic");
    people_type(&mut ui, "");
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Enrichment {
            photos: Vec::new(),
            profile: None,
            refresh_data: false,
            data_fresh: true,
        },
    );
    assert_eq!(ui.enrichments_for_test(), 1);
}

#[test]
fn people_omits_passive_totals_but_keeps_search_counts() {
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Top(Ok(people_net::Loaded {
            fetched: time::utc_now().unwrap(),
            people: demo_people(),
            object: String::from("test-account-1"),
            stored: false,
            changed: false,
        })),
    );
    let fetched = ui.status();
    assert!(fetched.starts_with("Updated "), "{fetched}");
    assert_eq!(
        text(child(window.0, people_app::SETTINGS_ID)),
        "People settings"
    );
    people_type(&mut ui, "avery");
    people_found(&mut ui, false);
    assert!(ui.status().ends_with("1 person"), "{}", ui.status());
    people_enter(&mut ui);
    assert_ne!(ui.drill(), "home");
    assert_eq!(ui.status(), fetched);
}

#[test]
fn people_search_results_say_their_own_count_after_a_failed_preload() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Top(Err(Cause::Http(503))),
    );
    let resting = ui.status();
    assert!(resting.contains("busy"), "{resting}");
    people_type(&mut ui, "avery");
    people_found(&mut ui, true);
    let status = ui.status();
    assert!(
        status.ends_with(" \u{b7} Partial") && !status.contains("busy"),
        "{status}"
    );
    people_type(&mut ui, "aver");
    people_found(&mut ui, false);
    let status = ui.status();
    assert!(
        status.ends_with(" person") || status.ends_with(" people"),
        "{status}"
    );
    // The resting view shows the preload's state again.
    people_type(&mut ui, "");
    assert_eq!(ui.status(), resting);
}

#[test]
fn people_search_results_keep_the_account_warning() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Err(Cause::Http(503))),
    );
    people_type(&mut ui, "avery");
    people_found(&mut ui, true);
    let status = ui.status();
    assert!(
        status.starts_with("Couldn't confirm your account \u{b7} ")
            && status.ends_with(" \u{b7} Partial"),
        "{status}"
    );
}

#[test]
fn people_reads_stored_data_only_while_the_store_is_the_accounts() {
    let store = TestStore::new("people-owner");
    let wide = store.wide();
    let (mine, theirs) = (
        "00000000-0000-4000-8000-00000000000a",
        "00000000-0000-4000-8000-00000000000b",
    );
    let people = demo_people();
    let mut favorites = companion::people::Favorites::default();
    favorites.add(&people[0].id).unwrap();
    // The launch snapshot named `mine`; another process then switched the
    // store to its account and wrote that account's people.
    cache::confirm(&wide, theirs, || true).unwrap().unwrap();
    let position = companion::sync::DatasetSync::default();
    let file = companion::cache::File::People;
    let bytes = companion::people::encode_people(&people);
    assert!(cache::store_dataset(&wide, theirs, file, &bytes, &position).unwrap());
    let file = companion::cache::File::Favorites;
    let bytes = companion::people::encode_saved(&favorites, &people);
    assert!(cache::store_owned(&wide, theirs, file, &bytes).unwrap());
    let stored = people_app::read_account(Some(&wide), mine);
    assert!(stored.people.is_empty(), "another account's people");
    assert!(
        stored.favorites.ids().is_empty(),
        "another account's favorites"
    );
    // The owner reads its own data.
    let stored = people_app::read_account(Some(&wide), theirs);
    assert_eq!(stored.people.len(), people.len());
    assert_eq!(stored.favorites.ids(), favorites.ids());
}

#[test]
fn people_drops_shown_data_when_the_confirmed_account_differs() {
    use people_app::Which;
    let _lock = ui_lock();
    // The account check: the store already belonged to the confirmed
    // account (another process switched it), so nothing changed there.
    let (_window, mut ui) = people_view();
    ui.use_live();
    assert!(!ui.favorite_ids().is_empty() && ui.has_meeting());
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Account(Ok((String::from("test-account-2"), false))),
    );
    assert!(
        ui.favorite_ids().is_empty(),
        "the shown account's favorites"
    );
    assert!(!ui.has_meeting(), "the shown account's meeting");
    assert_eq!(ui.list(Which::Top).list().len(), 0);
    drop(ui);
    // The preload's own account check.
    let (_window, mut ui) = people_view();
    ui.use_live();
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Top(Ok(people_net::Loaded {
            fetched: time::utc_now().unwrap(),
            people: Vec::new(),
            object: String::from("test-account-2"),
            stored: false,
            changed: false,
        })),
    );
    assert!(
        ui.favorite_ids().is_empty(),
        "the shown account's favorites"
    );
    assert!(!ui.has_meeting(), "the shown account's meeting");
}

#[test]
fn people_hides_view_shared_files_and_names_the_meeting_subject() {
    use app::Module;
    use people_app::{BANNER_ID, CARD_ACTION_ID, CARD_ACTIONS, MEETING_TITLE_ID};
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    for index in 0..CARD_ACTIONS.len() {
        assert_ne!(
            text(child(window.0, CARD_ACTION_ID + index)),
            "View shared files"
        );
    }
    assert!(find(window.0, CARD_ACTION_ID + CARD_ACTIONS.len()).is_null());
    // The meeting drill-in's subject is a text proxy, not canvas-only.
    {
        use app::{Input, Module};
        use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;
        ui.handle(Input::Command {
            id: BANNER_ID,
            notification: BN_CLICKED,
            control: child(window.0, BANNER_ID),
        })
        .unwrap();
    }
    assert_eq!(ui.drill(), "meeting");
    let title = child(window.0, MEETING_TITLE_ID);
    assert_eq!(text(title), "Garden planning");
    assert!(visible(title));
    assert!(ui.clear_search().unwrap());
    assert!(!visible(title));
}

#[test]
fn profile_photo_deduplication_requires_a_matching_in_flight_id() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    let id = String::from("11111111-2222-3333-4444-555555555555");
    let other = String::from("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
    for (running, covered) in [(other, false), (id.clone(), true)] {
        ui.group_photos_for_test(vec![running]);
        let asked = ui.profile_enrichment_for_test(&id);
        assert_eq!(asked.photos.contains(&id), !covered);
    }
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Enrichment {
            photos: Vec::new(),
            profile: None,
            refresh_data: false,
            data_fresh: true,
        },
    );
    assert!(ui.profile_enrichment_for_test(&id).photos.contains(&id));
    ui.group_photos_for_test(vec![id.clone()]);
    ui.require_confirmation_for_test();
    assert_eq!(
        ui.enrichment_running_for_test(),
        0,
        "old-generation jobs cannot block new work"
    );
    assert!(ui.profile_enrichment_for_test(&id).photos.contains(&id));
}

#[test]
fn people_schedules_and_profile_presence_are_requested_only_for_an_open_profile() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    let list = ui.shown_enrichment_for_test(7);
    assert!(list.addresses.is_empty());
    assert!(!list.refresh_data);

    let id = "0a1b2c3d-0000-4000-8000-00000000000a";
    let address = "person@example.invalid";
    let contact = String::from(id);
    ui.contact_enrichment_for_test(id, address);
    ui.set_profile_for_test(id);
    let photos_only = ui.shown_enrichment_for_test(4);
    assert!(photos_only.addresses.is_empty());
    assert!(!photos_only.refresh_data);
    assert!(photos_only.presence_ids.is_empty(), "the list is still fresh");

    // When the list is stale, the photos job also asks for the shown
    // contacts; a profile's answer does not make the list fresh again.
    ui.expire_presence_for_test();
    assert_eq!(
        ui.shown_enrichment_for_test(4).presence_ids,
        core::slice::from_ref(&contact)
    );
    let found = vec![(String::from(id), companion::presence::Presence::Busy)];
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Presence {
            found: found.clone(),
            requested: vec![id.into()],
            profile: Some(String::from(id)),
        },
    );
    assert_eq!(
        ui.shown_enrichment_for_test(4).presence_ids,
        core::slice::from_ref(&contact)
    );
    let retry = ui.shown_enrichment_for_test(7);
    assert_eq!(
        retry
            .presence_ids
            .iter()
            .filter(|contact| contact.as_str() == id)
            .count(),
        1,
        "the profile is asked once, also when the list shows it"
    );
    assert!(retry.refresh_data);
    ui.contact_enrichment_for_test(
        "0a1b2c3d-0000-4000-8000-00000000000f",
        "other@example.invalid",
    );
    let presence_only = ui.shown_enrichment_for_test(1);
    assert!(presence_only.addresses.is_empty());
    assert!(!presence_only.refresh_data);
    assert_eq!(presence_only.profile.as_deref(), Some(id));
    assert_eq!(presence_only.presence_ids, vec![String::from(id)]);
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Presence {
            found,
            requested: vec![id.into()],
            profile: None,
        },
    );
    assert!(ui.shown_enrichment_for_test(4).presence_ids.is_empty());
}

#[test]
fn profile_presence_retry_stays_in_flight_after_navigation() {
    use app::{Input, Module, RETRY_TIMER};
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_TIMER;

    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    let person = plain_person(
        "0a1b2c3d-0000-4000-8000-00000000000e",
        "Morgan Vale",
        "morgan@contoso.example",
    );
    let id = person.id.clone();
    ui.prepare_stale_profile_for_test(person);
    ui.contact_enrichment_for_test(&id, "morgan@contoso.example");
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::PresenceRetry {
            profile: Some(id.clone()),
        },
    );
    ui.intercept_enrichments_for_test();
    ui.retry_for_test(3);
    ui.handle(Input::Message {
        message: WM_TIMER,
        wparam: RETRY_TIMER,
        lparam: 0,
    })
    .unwrap();

    ui.set_profile_for_test("different-profile");
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Presence {
            found: vec![(id.clone(), companion::presence::Presence::Busy)],
            requested: vec![id.clone()],
            profile: Some(id.clone()),
        },
    );
    assert!(ui.has_presence_for_test(&id));

    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Enrichment {
            photos: Vec::new(),
            profile: Some(id.clone()),
            refresh_data: false,
            data_fresh: true,
        },
    );
    assert!(ui.profile_enrichment_recent_for_test(&id));
    assert!(!ui.enrichment_pending_for_test());
    ui.start_photos_for_test();
    assert_eq!(ui.enrichments_for_test(), 2);
}

#[test]
fn paused_people_presence_keeps_badges_and_retries() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    let id = "0a1b2c3d-0000-4000-8000-00000000000c";
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Presence {
            found: vec![(id.into(), companion::presence::Presence::Busy)],
            requested: vec![id.into()],
            profile: None,
        },
    );

    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::PresenceRetry {
            profile: None,
        },
    );

    assert!(ui.has_presence_for_test(id));
    assert!(ui.pending_retry_for_test(3));
}

#[test]
fn people_clears_badges_after_an_empty_graph_presence_result() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    let id = "0a1b2c3d-0000-4000-8000-00000000000d";
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Presence {
            found: vec![(id.into(), companion::presence::Presence::Busy)],
            requested: vec![id.into()],
            profile: None,
        },
    );
    assert!(ui.has_presence_for_test(id));

    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Presence {
            found: Vec::new(),
            requested: Vec::new(),
            profile: None,
        },
    );
    assert!(ui.has_presence_for_test(id));

    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Presence {
            found: Vec::new(),
            requested: vec![id.into()],
            profile: None,
        },
    );

    assert!(!ui.has_presence_for_test(id));
    assert!(!ui.pending_retry_for_test(3));
}

#[test]
fn a_list_presence_badge_does_not_skip_the_profile_schedule() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    let profile = plain_person(
        "0a1b2c3d-0000-4000-8000-00000000000b",
        "Morgan Vale",
        "morgan@contoso.example",
    );
    let id = profile.id.clone();
    ui.prepare_stale_profile_for_test(profile);
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Presence {
            found: vec![(id.clone(), companion::presence::Presence::Available)],
            requested: vec![id.clone()],
            profile: None,
        },
    );
    assert!(ui.has_presence_for_test(&id));
    ui.start_profile_for_test(&id);
    assert!(
        ui.profile_enrichment_pending_for_test(&id),
        "the profile still asks for its schedule"
    );
}

#[test]
fn profile_enrichment_can_start_while_list_presence_is_running() {
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    ui.use_live();
    let profile = plain_person(
        "0a1b2c3d-0000-4000-8000-00000000000b",
        "Morgan Vale",
        "morgan@contoso.example",
    );
    let id = profile.id.clone();
    ui.prepare_stale_profile_for_test(profile);
    ui.set_enrichment_running_for_test(1);
    ui.start_profile_for_test(&id);
    assert!(ui.profile_enrichment_pending_for_test(&id));
    assert_eq!(ui.enrichment_running_for_test(), 2);
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Enrichment {
            photos: Vec::new(),
            profile: Some(id),
            refresh_data: true,
            data_fresh: true,
        },
    );
    assert_eq!(ui.enrichment_running_for_test(), 1);
    assert!(ui.enrichment_pending_for_test());
}
