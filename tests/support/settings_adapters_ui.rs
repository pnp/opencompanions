use super::{ui_lock, window};

fn header<M: super::app::Module>(id: usize, mut inspect: impl FnMut(super::HWND)) {
    use windows_sys::Win32::Graphics::Gdi::MapWindowPoints;
    for dpi in [96, 144, 192] {
        let scale = |dips| super::chrome::scale(dips, dpi).unwrap();
        let parent = super::signed_out_parent(scale(450), scale(724));
        let ui = M::create(
            parent.0,
            u32::try_from(scale(450)).unwrap(),
            u32::try_from(scale(724)).unwrap(),
            dpi,
        )
        .unwrap();
        let button = super::child(parent.0, id);
        let mut rect = super::RECT::default();
        // SAFETY: Both windows and the writable two-point rectangle are live.
        unsafe {
            assert_ne!(super::GetWindowRect(button, &raw mut rect), 0);
            MapWindowPoints(core::ptr::null_mut(), parent.0, (&raw mut rect).cast(), 2);
        }
        assert_eq!(
            [rect.left, rect.top, rect.right, rect.bottom],
            [362, 12, 390, 40].map(scale),
        );
        inspect(button);
        drop(ui);
    }
}

#[test]
fn companion_header_menus_have_the_same_accessible_name_and_tab_stop() {
    use super::{calendar_ui, files_app, people_app};
    let _lock = ui_lock();
    let inspect = |button| {
        assert_eq!(super::text(button), "More options");
        assert_ne!(super::style(button) & super::WS_TABSTOP, 0);
    };
    header::<calendar_ui::CalendarUi>(calendar_ui::MENU_ID, inspect);
    header::<files_app::FilesUi>(files_app::APP_MENU_ID, inspect);
    header::<people_app::PeopleUi>(people_app::SETTINGS_ID, inspect);
}

fn tooltip(button: super::HWND) -> super::HWND {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        System::Threading::GetCurrentThreadId,
        UI::{
            Controls::{TTM_GETTOOLINFOW, TTTOOLINFOW},
            WindowsAndMessaging::{EnumThreadWindows, GetClassNameW, SendMessageW},
        },
    };
    unsafe extern "system" fn inspect(hwnd: HWND, data: LPARAM) -> i32 {
        // SAFETY: EnumThreadWindows keeps this stack-owned search live.
        let search = unsafe { &mut *(data as *mut (HWND, HWND)) };
        let mut class = [0; 32];
        let mut tool = TTTOOLINFOW {
            cbSize: u32::try_from(core::mem::size_of::<TTTOOLINFOW>()).unwrap(),
            hwnd: search.0,
            uId: search.0 as usize,
            ..Default::default()
        };
        // SAFETY: The thread-owned window and output buffers are live.
        unsafe {
            let length = GetClassNameW(hwnd, class.as_mut_ptr(), 32);
            if String::from_utf16_lossy(&class[..usize::try_from(length).unwrap()])
                == "tooltips_class32"
                && SendMessageW(hwnd, TTM_GETTOOLINFOW, 0, (&raw mut tool) as isize) != 0
            {
                search.1 = hwnd;
                return 0;
            }
        }
        1
    }
    let mut search = (button, core::ptr::null_mut());
    // SAFETY: The callback only inspects windows on this thread.
    unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(inspect),
            (&raw mut search) as isize,
        );
    }
    search.1
}

#[test]
fn companion_header_menus_register_native_tooltips_and_release_them() {
    use super::{calendar_ui, files_app, people_app};
    use windows_sys::Win32::UI::{
        Controls::{TTF_IDISHWND, TTF_SUBCLASS, TTM_GETTEXTW, TTM_GETTOOLINFOW, TTTOOLINFOW},
        WindowsAndMessaging::{IsWindow, SendMessageW},
    };
    let _lock = ui_lock();
    let inspect = |button, released: &mut Vec<_>| {
        let tooltip = tooltip(button);
        assert!(!tooltip.is_null(), "More options needs a native tooltip");
        let mut tool = TTTOOLINFOW {
            cbSize: u32::try_from(core::mem::size_of::<TTTOOLINFOW>()).unwrap(),
            hwnd: button,
            uId: button as usize,
            ..Default::default()
        };
        // SAFETY: The tooltip and its registered button are live.
        unsafe {
            assert_ne!(
                SendMessageW(tooltip, TTM_GETTOOLINFOW, 0, (&raw mut tool) as isize),
                0
            );
            assert_eq!(
                tool.uFlags & (TTF_IDISHWND | TTF_SUBCLASS),
                TTF_IDISHWND | TTF_SUBCLASS
            );
            let mut text = [0; 80];
            tool.lpszText = text.as_mut_ptr();
            SendMessageW(tooltip, TTM_GETTEXTW, text.len(), (&raw mut tool) as isize);
            let length = text.iter().position(|&unit| unit == 0).unwrap();
            assert_eq!(String::from_utf16(&text[..length]).unwrap(), "More options");
        }
        released.push(tooltip);
    };
    let mut released = Vec::new();
    header::<calendar_ui::CalendarUi>(calendar_ui::MENU_ID, |button| {
        inspect(button, &mut released);
    });
    header::<files_app::FilesUi>(files_app::APP_MENU_ID, |button| {
        inspect(button, &mut released);
    });
    header::<people_app::PeopleUi>(people_app::SETTINGS_ID, |button| {
        inspect(button, &mut released);
    });
    for tooltip in released {
        // SAFETY: IsWindow accepts a handle after its owner has been released.
        assert_eq!(unsafe { IsWindow(tooltip) }, 0);
    }
}

#[test]
fn companion_header_menus_render_the_same_ellipsis() {
    use super::{app::Module, calendar_ui, files_app, people_app};
    fn render(ui: &impl Module, parent: super::HWND) -> Vec<u32> {
        [(false, false), (true, false), (false, true)]
            .into_iter()
            .flat_map(|(dark, high)| {
                let surface = super::paint_module(ui, parent, super::theme(dark, high), (450, 724));
                (12..40)
                    .flat_map(|y| (362..390).map(move |x| (x, y)))
                    .map(|(x, y)| surface.pixel(x, y))
                    .collect::<Vec<_>>()
            })
            .collect()
    }
    let _lock = ui_lock();
    let parent = super::signed_out_parent(450, 724);
    let calendar = calendar_ui::CalendarUi::create(parent.0, 450, 724, 96).unwrap();
    let expected = render(&calendar, parent.0);
    drop(calendar);
    let files = files_app::FilesUi::create(parent.0, 450, 724, 96).unwrap();
    assert!(
        render(&files, parent.0) == expected,
        "Files header glyph differs from Calendar"
    );
    drop(files);
    let people = people_app::PeopleUi::create(parent.0, 450, 724, 96).unwrap();
    assert!(
        render(&people, parent.0) == expected,
        "People header glyph differs from Calendar"
    );
}

#[test]
fn people_settings_restore_app_state_during_native_dispatch() {
    let _lock = ui_lock();
    let report = window::popup_test::people_settings_content();
    eprintln!(
        "Synthetic settings paint counts: before={}, during={}, after={}",
        report.before, report.during, report.after
    );
    assert_eq!(
        report.labels,
        [
            "Open People in Outlook on the web",
            "Quit People",
            "People cache settings",
            "Pin to taskbar",
        ]
    );
    assert!(
        report.during > report.before,
        "the app must be available to paint while the owned settings loop dispatches"
    );
    assert!(report.after > report.during);
}

#[test]
fn people_gear_uses_its_native_components_and_dispatches_quit() {
    let _lock = ui_lock();
    let report = window::popup_test::people_native_settings_quit();
    assert_eq!(
        report.labels,
        [
            "Open People in Outlook on the web",
            "Pin to taskbar",
            "People cache settings",
            "Quit People",
        ]
    );
    assert!(report.during > report.before);
}
