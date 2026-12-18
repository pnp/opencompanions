#![allow(unsafe_code)]
// Fixture-mode UI coverage runs in debug and test builds.

extern crate alloc;

#[path = r"support\calendar_details_scroll_ui.rs"]
mod calendar_details_scroll_ui;

macro_rules! window_test_support {
    () => {
        pub(super) mod popup_test {
            include!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                r"\tests\support\popup_test.rs"
            ));
        }
    };
}

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    r"\tests\support\native_ui_modules.rs"
));

#[test]
fn empty_filtered_search_uses_the_selected_type_without_the_feed_whitelist() {
    use companion::files::Chip;
    assert_eq!(
        files_net::search_query(" ", None),
        companion::graph::ZERO_QUERY
    );
    for chip in [Chip::Word, Chip::PowerPoint, Chip::Excel, Chip::Pdf] {
        assert_eq!(files_net::search_query(" ", Some(chip)), "*");
        assert_eq!(files_net::search_query(" report ", Some(chip)), "report");
    }
}

use window::App;

const APP: App = App::People;
type AppModule = people_app::PeopleUi;

#[path = "support/golden.rs"]
mod golden;
#[path = "support/surface.rs"]
mod surface;
use surface::Surface;

#[path = r"support\calendar_data.rs"]
mod calendar_data;

use companion::graph::{Cause, Stage};
use core::mem::size_of;
use core::ptr;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{COLOR_WINDOW, GetBkColor, GetSysColor, GetTextColor};
use windows_sys::Win32::UI::Controls::EM_GETCUEBANNER;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, SetFocus, VK_END, VK_HOME, VK_NEXT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DLGC_WANTARROWS, DestroyWindow, DispatchMessageW, GWL_EXSTYLE, GWL_STYLE,
    GetDlgItem, GetLayeredWindowAttributes, GetNextDlgTabItem, GetSystemMetrics, GetWindowLongPtrW,
    GetWindowRect, GetWindowTextLengthW, GetWindowTextW, LWA_ALPHA, MSG, PM_REMOVE, PeekMessageW,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SendMessageW, SetWindowPos, SetWindowTextW, ShowWindow, TranslateMessage, WM_GETDLGCODE,
    WM_IME_CHAR, WM_KEYDOWN, WS_CHILD, WS_DISABLED, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_TABSTOP, WS_VISIBLE,
};

static UI_TEST_LOCK: Mutex<()> = Mutex::new(());

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    r"\tests\support\native_ui_fixture.rs"
));

#[path = r"support\calendar_actions_ui.rs"]
mod calendar_actions_ui;

#[path = r"support\settings_adapters_ui.rs"]
mod settings_adapters_ui;

#[path = r"support\calendar_presence_ui.rs"]
mod calendar_presence_ui;
#[path = r"support\calendar_sync_tests.rs"]
mod calendar_sync_tests;

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    r"\tests\support\calendar_ui_fixture_tests.rs"
));

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    r"\tests\support\list_files_ui_tests.rs"
));

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    r"\tests\support\files_smart_ui_tests.rs"
));

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    r"\tests\support\people_shared_ui_tests.rs"
));

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    r"\tests\support\network_files_ui_tests.rs"
));

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    r"\tests\support\calendar_lifecycle_ui_tests.rs"
));

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    r"\tests\support\cache_isolation_ui_tests.rs"
));
