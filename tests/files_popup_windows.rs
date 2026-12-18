#![cfg(all(
    windows,
    feature = "files",
    debug_assertions,
    not(any(feature = "tester-token", feature = "broker-auth"))
))]
#![allow(dead_code, unsafe_code)]

extern crate alloc;

macro_rules! window_test_support {
    () => {
        mod files_native_popup {
            include!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                r"\tests\support\files_native_popup.rs"
            ));
        }
        mod files_settings {
            include!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                r"\tests\support\files_settings_native.rs"
            ));
        }
    };
}

#[path = r"..\src\ffi\app.rs"]
mod app;
#[path = r"..\src\ffi\cache.rs"]
mod cache;
#[path = r"..\src\ffi\chrome.rs"]
mod chrome;
#[path = r"..\src\com\mod.rs"]
mod com;
#[path = r"..\src\ffi\file_icons.rs"]
mod file_icons;
#[path = r"..\src\ffi\files_app.rs"]
mod files_app;
#[path = r"..\src\ffi\files_net.rs"]
mod files_net;
#[path = r"..\src\ffi\frame.rs"]
mod frame;
#[path = r"support\golden.rs"]
mod golden;
#[path = r"..\src\ffi\http.rs"]
mod http;
#[path = r"..\src\ffi\link.rs"]
mod link;
#[path = r"..\src\ffi\list_ui.rs"]
mod list_ui;
#[path = r"..\src\ffi\motion.rs"]
mod motion;
#[path = r"..\src\ffi\net.rs"]
mod net;
#[path = r"..\src\ffi\palette.rs"]
mod palette;
#[path = r"..\src\ffi\platform.rs"]
mod platform;
#[path = r"..\src\ffi\render_slot.rs"]
mod render_slot;
#[path = r"..\src\ffi\search.rs"]
mod search;
#[path = r"..\src\ffi\settings.rs"]
mod settings;
#[path = r"..\src\ffi\share.rs"]
mod share;
#[path = r"support\surface.rs"]
mod surface;
#[path = r"..\src\ffi\taskbar_pin.rs"]
mod taskbar_pin;
#[path = r"..\src\ffi\time.rs"]
mod time;
#[path = r"..\src\ffi\timing.rs"]
mod timing;
#[path = r"..\src\ffi\token.rs"]
mod token;
#[path = r"..\src\ffi\utf.rs"]
mod utf;
#[path = r"..\src\ffi\window.rs"]
mod window;
#[path = r"..\src\ffi\worker.rs"]
mod worker;

use window::App;
const APP: App = App::Files;
type AppModule = files_app::FilesUi;

#[test]
fn files_settings_help_opens_the_public_page_and_reports_shell_failure() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow};

    struct Parent(windows_sys::Win32::Foundation::HWND);
    impl Drop for Parent {
        fn drop(&mut self) {
            // SAFETY: This test owns the synthetic hidden window.
            unsafe { DestroyWindow(self.0) };
        }
    }
    cache::ensure_test_local_app_data().unwrap();
    let parent = Parent(unsafe {
        CreateWindowExW(
            0,
            windows_sys::w!("STATIC"),
            windows_sys::w!(""),
            0,
            0,
            0,
            550,
            725,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null(),
        )
    });
    assert!(!parent.0.is_null());
    let mut ui = files_app::FilesUi::new(parent.0, 550, 725, 96).unwrap();
    for failure in [false, true] {
        link::fixture_source_failure(failure);
        ui.handle(Input::Command {
            id: files_app::APP_MENU_ID,
            notification: 0,
            control: core::ptr::null_mut(),
        })
        .unwrap();
        let popup = ui.take_popup().unwrap();
        ui.popup_result(popup, 7).unwrap();
        assert_eq!(
            link::take_source_actions(),
            [(
                "open",
                String::from(
                    "https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/"
                )
            )]
        );
        assert_eq!(ui.smart_requests_for_test(), 0);
        if failure {
            assert!(ui.status().contains("Couldn't open Work IQ documentation"));
        }
    }
    link::fixture_source_failure(false);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "Exercises cache failure, search, actions, and recovery"
)]
fn files_cache_failure_keeps_live_rows_and_actions() {
    use app::{Input, Module};
    use companion::files::{Feed, File, SharePointIds};
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, EN_CHANGE, GWL_STYLE, GetDlgItem, GetWindowLongPtrW,
        GetWindowTextW, SetWindowTextW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_VISIBLE,
    };

    struct Parent(HWND);
    impl Drop for Parent {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0) };
        }
    }

    cache::ensure_test_local_app_data()
        .expect("Windows UI tests require an isolated synthetic LOCALAPPDATA");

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
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let parent = Parent(hwnd);
    let mut ui = files_app::FilesUi::new(hwnd, 550, 725, 96).unwrap();
    ui.use_live();
    let directory = std::env::temp_dir().join(format!(
        "opencompanion-cache-ui-test-{}-uncreated",
        std::process::id()
    ));
    ui.set_cache_directory_for_test(directory.as_os_str().encode_wide().chain([0]).collect());
    let feed = || Feed {
        files: vec![File {
            id: "synthetic".into(),
            name: "Synthetic.docx".into(),
            link: Some(
                companion::url::AllowedUrl::new(
                    "https://example.sharepoint.com/sites/test/Synthetic.docx",
                )
                .unwrap(),
            ),
            sharepoint_ids: Some(SharePointIds {
                list_id: Some("01234567-89ab-cdef-0123-456789abcdef".into()),
                list_item_id: Some("1".into()),
                site_url: Some(
                    companion::url::AllowedUrl::new("https://example.sharepoint.com/sites/test")
                        .unwrap(),
                ),
                ..SharePointIds::default()
            }),
            ..File::default()
        }],
        ..Feed::default()
    };
    let deliver = |ui: &mut files_app::FilesUi, stored| {
        ui.receive_for_test(
            ui.account_tag(),
            files_net::Outcome::Feed(Ok(files_net::Loaded {
                fetched: Some(time::utc_now().unwrap()),
                files: Some(feed()),
                address: None,
                object: files_app::TEST_ACCOUNT.into(),
                confirmed: true,
                stored,
                changed: false,
            })),
        );
    };

    deliver(&mut ui, false);
    assert_eq!(ui.feed_list().list().len(), 1);
    ui.focus_first_file();
    assert!(ui.copy_available());
    assert!(ui.status().starts_with("Couldn't save the file cache"));
    let status = unsafe { GetDlgItem(parent.0, i32::try_from(files_app::STATUS_ID).unwrap()) };
    assert!(!status.is_null());
    let mut buffer = [0_u16; 256];
    let length = unsafe { GetWindowTextW(status, buffer.as_mut_ptr(), 256) };
    assert!(
        String::from_utf16_lossy(&buffer[..usize::try_from(length).unwrap()])
            .contains("Couldn't save the file cache")
    );

    for query in ["Synthetic", ""] {
        let wide: Vec<u16> = query.encode_utf16().chain([0]).collect();
        unsafe { SetWindowTextW(ui.search_window(), wide.as_ptr()) };
        ui.handle(Input::Command {
            id: files_app::SEARCH_ID,
            notification: EN_CHANGE,
            control: ui.search_window(),
        })
        .unwrap();
        assert!(ui.status().contains("Couldn't save the file cache"));
    }

    ui.focus_first_file();
    ui.set_onedrive_for_test("1234").unwrap();
    ui.open_details().unwrap();
    let share = unsafe { GetDlgItem(parent.0, i32::try_from(files_app::ACTION_ID + 4).unwrap()) };
    assert!(!share.is_null());
    assert_ne!(
        u32::try_from(unsafe { GetWindowLongPtrW(share, GWL_STYLE) }).unwrap() & WS_VISIBLE,
        0
    );

    deliver(&mut ui, true);
    assert!(!ui.status().contains("Couldn't save the file cache"));
    drop(ui);
    drop(parent);
}
