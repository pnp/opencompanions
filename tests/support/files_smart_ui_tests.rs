use app::{Input, Module};

fn smart_test_ui() -> (Window, files_app::FilesUi) {
    // SAFETY: Hidden native parent belongs only to this synthetic test.
    let hwnd = unsafe {
        CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, windows_sys::w!("STATIC"),
            windows_sys::w!(""), 0, 0, 0, 550, 725, ptr::null_mut(),
            ptr::null_mut(), ptr::null_mut(), ptr::null())
    };
    assert!(!hwnd.is_null());
    let mut ui = files_app::FilesUi::new(hwnd, 550, 725, 96).unwrap();
    ui.configure_smart_for_test(companion::auth::Owner::new(
        "11111111-1111-1111-1111-111111111111",
        "22222222-2222-2222-2222-222222222222",
    ).unwrap());
    (Window(hwnd), ui)
}

fn smart_type(ui: &mut files_app::FilesUi, question: *const u16) {
    // SAFETY: Live test edit and terminated synthetic question.
    unsafe { SetWindowTextW(ui.search_window(), question) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: windows_sys::Win32::UI::WindowsAndMessaging::EN_CHANGE,
        control: ui.search_window(),
    }).unwrap();
}

fn smart_click(ui: &mut files_app::FilesUi, parent: HWND, id: usize) {
    ui.handle(Input::Command {
        id,
        notification: windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED,
        control: child(parent, id),
    }).unwrap();
}

fn smart_enable(ui: &mut files_app::FilesUi, parent: HWND) {
    smart_click(ui, parent, files_app::APP_MENU_ID);
    let popup = ui.take_popup().unwrap();
    assert!(popup.items.iter().any(|(_, name, _)| name == "Enable Work IQ Ask"));
    ui.popup_result(popup, 6).unwrap();
}

#[test]
fn files_settings_opt_in_does_not_submit_or_check_work_iq_access() {
    let _lock = ui_lock();
    let (window, mut ui) = smart_test_ui();
    smart_click(&mut ui, window.0, files_app::APP_MENU_ID);
    let popup = ui.take_popup().unwrap();
    assert_eq!(ui.smart_requests_for_test(), 0, "opening settings is local");
    ui.popup_result(popup, 6).unwrap();
    assert_eq!(ui.smart_requests_for_test(), 0, "enabling is local");
    smart_type(&mut ui, windows_sys::w!("Which document was shared last week?"));
    smart_click(&mut ui, window.0, files_app::APP_MENU_ID);
    let popup = ui.take_popup().unwrap();
    ui.popup_result(popup, 6).unwrap();
    assert_eq!(ui.smart_requests_for_test(), 0, "disabling is local");
}

fn smart_candidate() -> companion::files_smart::Candidate {
    companion::files_smart::Candidate {
        title: "Review".into(),
        url: "https://example.sharepoint.com/sites/test/Review.docx".into(),
        reason: "The document matches the accessible source.".into(),
    }
}

fn smart_saved_before_confirmation() -> (Window, files_app::FilesUi) {
    let (window, mut ui) = smart_test_ui();
    smart_enable(&mut ui, window.0);
    smart_type(&mut ui, windows_sys::w!("What document was shared last week?"));
    smart_click(&mut ui, window.0, 409);
    assert!(ui.smart_result_for_test(ui.query_generation(), vec![smart_candidate()]).unwrap());
    ui.defer_smart_restore_for_test().unwrap();
    (window, ui)
}

#[test]
fn files_smart_restores_once_after_delayed_account_confirmation() {
    let _lock = ui_lock();
    let (_window, mut ui) = smart_saved_before_confirmation();
    let owner = companion::auth::Owner::new(
        "11111111-1111-1111-1111-111111111111",
        "22222222-2222-2222-2222-222222222222",
    ).unwrap();
    assert!(ui.confirm_smart_restore_for_test(owner).unwrap());
    assert_eq!(ui.feed_list().list().len(), 1);
    assert!(ui.status().contains("Work IQ cache"));
    assert_eq!(ui.smart_requests_for_test(), 1, "restoration must not submit");
    assert!(!ui.confirm_smart_restore_for_test(owner).unwrap(), "restore only once");
}

#[test]
fn files_smart_deferred_restore_does_not_replace_user_edits_or_clearing() {
    let _lock = ui_lock();
    let owner = companion::auth::Owner::new(
        "11111111-1111-1111-1111-111111111111",
        "22222222-2222-2222-2222-222222222222",
    ).unwrap();
    for text in [windows_sys::w!("report.docx"), windows_sys::w!("")] {
        let (_window, mut ui) = smart_saved_before_confirmation();
        smart_type(&mut ui, text);
        assert!(!ui.confirm_smart_restore_for_test(owner).unwrap());
        assert!(!ui.status().contains("Work IQ cache"));
        assert_eq!(ui.smart_requests_for_test(), 1);
    }
}

#[test]
fn files_smart_routes_explicitly_and_reuses_cache_without_graph_metadata() {
    let _lock = ui_lock();
    let (window, mut ui) = smart_test_ui();
    smart_enable(&mut ui, window.0);
    ui.set_kind(Some(companion::files::Chip::Word)).unwrap();
    smart_type(&mut ui, windows_sys::w!("What document was shared last week?"));
    assert!(visible(child(window.0, 409)));
    assert!(!visible(child(window.0, files_app::CHIP_ID)));
    assert_eq!(ui.smart_requests_for_test(), 0, "typing must not submit");
    assert_eq!(ui.feed_list().list().len(), 0, "Graph results must not leak");
    smart_click(&mut ui, window.0, files_app::SEARCH_ID);
    assert_eq!(ui.smart_requests_for_test(), 1);
    assert!(ui.smart_result_for_test(ui.query_generation(), vec![smart_candidate()]).unwrap());
    let row = ui.feed_list().list().row(0).unwrap();
    assert_eq!(row.primary, "Review", "do not infer a title extension");
    assert_eq!(row.leading, companion::list::Leading::File {
        kind: companion::files::Kind::Word,
        extension: "docx".into(),
    }, "use the source document type, not its extensionless display title");
    assert!(row.secondary.contains("AI candidate \u{2014}"));
    assert!(row.secondary.contains("example.sharepoint.com"));
    assert!(!ui.smart_has_graph_file_for_test(), "URL candidates are not Graph files");
    ui.focus_first_file();
    assert!(ui.copy_available());
    ui.handle(Input::Message {
        message: windows_sys::Win32::UI::WindowsAndMessaging::WM_CONTEXTMENU,
        wparam: 0,
        lparam: -1,
    }).unwrap();
    let popup = ui.take_popup().expect("Work IQ retains keyboard context access");
    assert!(popup.items.iter().any(|(id, name, enabled)|
        *id == 4 && name == "Copy link" && *enabled));
    ui.set_kind(Some(companion::files::Chip::Excel)).unwrap();
    assert_eq!(ui.feed_list().list().len(), 1, "Graph filters do not constrain Smart results");
    smart_click(&mut ui, window.0, 409);
    assert_eq!(ui.smart_requests_for_test(), 1, "a fresh cache must not resubmit");
    assert!(ui.status().contains("Work IQ cache"));
    assert_eq!(ui.feed_list().list().row(0).unwrap().leading,
        companion::list::Leading::File {
            kind: companion::files::Kind::Word,
            extension: "docx".into(),
        }, "cached results preserve the document icon");
    smart_type(&mut ui, windows_sys::w!("report.docx"));
    assert!(!visible(child(window.0, 409)));
    assert!(visible(child(window.0, files_app::CHIP_ID)));
    assert_eq!(ui.smart_requests_for_test(), 1);
    assert_eq!(ui.kind_for_test(), Some(companion::files::Chip::Excel));
}

#[test]
fn files_smart_stop_and_query_changes_discard_late_results() {
    let _lock = ui_lock();
    let (window, mut ui) = smart_test_ui();
    smart_enable(&mut ui, window.0);
    smart_type(&mut ui, windows_sys::w!("Which document was discussed yesterday?"));
    smart_click(&mut ui, window.0, 409);
    let first = ui.query_generation();
    smart_click(&mut ui, window.0, 409);
    assert!(ui.status().contains("Stopped locally"));
    assert!(!ui.smart_result_for_test(first, vec![smart_candidate()]).unwrap());
    smart_click(&mut ui, window.0, 409);
    let second = ui.query_generation();
    smart_type(&mut ui, windows_sys::w!("Who shared the document last week?"));
    assert!(!ui.smart_result_for_test(second, vec![smart_candidate()]).unwrap());
    assert_eq!(ui.feed_list().list().len(), 0);
    smart_click(&mut ui, window.0, 409);
    assert!(ui.smart_result_for_test(ui.query_generation(), Vec::new()).unwrap());
    assert!(ui.status().starts_with("0 files"));
    smart_click(&mut ui, window.0, 409);
    assert_eq!(ui.smart_requests_for_test(), 3, "empty successful results are cached too");
    smart_click(&mut ui, window.0, files_app::APP_MENU_ID);
    let popup = ui.take_popup().unwrap();
    ui.popup_result(popup, 8).unwrap();
    smart_click(&mut ui, window.0, 409);
    assert_eq!(ui.smart_requests_for_test(), 4, "clear permits a new explicit request");
}

#[test]
fn files_smart_exposes_source_and_submit_controls_across_dpi_and_contrast() {
    let _lock = ui_lock();
    let (window, mut ui) = smart_test_ui();
    smart_enable(&mut ui, window.0);
    smart_type(&mut ui, windows_sys::w!("Which document was shared last week?"));
    assert!(text(child(window.0, files_app::STATUS_ID)).starts_with("0 files"));
    assert_eq!(text(child(window.0, files_app::FEED_ID + 1)), "Work IQ results");
    assert_eq!(text(child(window.0, 409)), "Ask");
    smart_click(&mut ui, window.0, 409);
    let mut unknown = smart_candidate();
    unknown.title = "Unknown".into();
    unknown.url = "https://example.sharepoint.com/sites/test/opaque".into();
    assert!(ui.smart_result_for_test(ui.query_generation(),
        vec![smart_candidate(), unknown]).unwrap());
    for dpi in [96, 144, 192] {
        let width = 550 * dpi / 96;
        let height = 725 * dpi / 96;
        ui.handle(Input::Layout(width, height, dpi)).unwrap();
        assert_eq!(ui.feed_list().list().row(0).unwrap().primary, "Review");
        assert_eq!(ui.feed_list().list().row(0).unwrap().leading,
            companion::list::Leading::File {
                kind: companion::files::Kind::Word,
                extension: "docx".into(),
            });
        assert_eq!(ui.feed_list().list().row(1).unwrap().leading,
            companion::list::Leading::File {
                kind: companion::files::Kind::Other,
                extension: String::new(),
            });
        for (dark, high) in [(false, false), (true, false), (false, true)] {
            let theme = theme(dark, high);
            let surface = Surface::new(i32::try_from(width).unwrap(), i32::try_from(height).unwrap());
            let mut renderer = com::Renderer::new(window.0, dpi, width, height).unwrap();
            let bounds = RECT {
                left: 0, top: 0,
                right: i32::try_from(width).unwrap(), bottom: i32::try_from(height).unwrap(),
            };
            renderer.paint_dc(surface.dc, bounds, palette::palette(theme).base, |canvas| {
                ui.paint(canvas, theme, false);
            }).unwrap();
        }
        assert!(visible(child(window.0, 409)));
        assert!(!visible(child(window.0, files_app::CHIP_ID)));
    }
    smart_type(&mut ui, windows_sys::w!("Which document was discussed yesterday?"));
    smart_click(&mut ui, window.0, 409);
    assert_eq!(text(child(window.0, 409)), "Stop");
    smart_click(&mut ui, window.0, 409);
    assert_eq!(text(child(window.0, 409)), "Ask");
}
