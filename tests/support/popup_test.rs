use super::*;
use alloc::{string::String, vec::Vec};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, EN_CHANGE, GetDlgItem, PM_REMOVE, PeekMessageW, SWP_NOACTIVATE, SWP_NOZORDER,
    SendMessageW, SetWindowPos, SetWindowTextW, WM_CONTEXTMENU, WM_QUIT,
};

use super::super::people_app::{BEST_ID, SEARCH_ID, Which};

#[derive(Default)]
pub(crate) struct Report {
    pub(crate) labels: Vec<String>,
    pub(crate) before: usize,
    pub(crate) during: usize,
    pub(crate) after: usize,
}

std::thread_local! {
    static REPORT: core::cell::RefCell<Report> = core::cell::RefCell::new(Report::default());
    static COMPLETION: core::cell::Cell<(usize, isize)> = const { core::cell::Cell::new((0, 0)) };
}

fn complete_during_menu(hwnd: HWND, _: &[(u32, &str, bool)]) -> u32 {
    let (tag, result) = COMPLETION.with(|completion| completion.replace((0, 0)));
    assert_ne!(result, 0);
    // SAFETY: Transfer this synthetic worker outcome exactly once through the
    // actual shell while the native menu handler owns its module.
    unsafe {
        SendMessageW(hwnd, super::super::people_net::PEOPLE_MESSAGE, tag, result);
    }
    0
}

fn menu(hwnd: HWND, items: &[(u32, &str, bool)]) -> u32 {
    let before = com::window_paints();
    // SAFETY: Reenter the actual shell paint while its handler owns the module,
    // as a native modal menu does, without displaying a menu on the user's desktop.
    unsafe { SendMessageW(hwnd, WM_PAINT, 0, 0) };
    REPORT.with(|report| {
        *report.borrow_mut() = Report {
            labels: items
                .iter()
                .map(|(_, text, _)| String::from(*text))
                .collect(),
            before,
            during: com::window_paints(),
            after: 0,
        };
    });
    0
}

fn register() -> WindowClass {
    // Test executables have no product icon resource.
    // SAFETY: The current executable module remains loaded for the test.
    let instance = unsafe { GetModuleHandleA(ptr::null()) };
    let registration = WNDCLASSEXW {
        cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap(),
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        lpszClassName: class_name(),
        ..WNDCLASSEXW::default()
    };
    // SAFETY: The callback and class name outlive the window.
    assert_ne!(unsafe { RegisterClassExW(&raw const registration) }, 0);
    WindowClass(instance)
}

fn with_window<T>(run: impl FnOnce(HWND, NonNull<State>) -> T) -> T {
    let _com = Com::new();
    let class = register();
    let mut state = State {
        cursor: Point { x: 0, y: 0 },
        theme: Theme {
            foreground: color_from_colorref(0),
            background: color_from_colorref(0x00ff_ffff),
            dark: false,
            high_contrast: false,
        },
        mica: false,
        renderer: RenderSlot::new(),
        module: RenderSlot::new(),
        deferred: Vec::new(),
        activated: false,
        destroyed: false,
        recovering_target: false,
        error: None,
        wheel: Wheel::new(),
        entrance: None,
        opacity: 1.0,
        timer: false,
        first_frame_logged: false,
        first_content_logged: false,
        ready: false,
        minimized: false,
        restart_on_activation: false,
    };
    let pointer = NonNull::from(&mut state);
    let window = Window::create(&class, pointer, Point { x: 0, y: 0 }).unwrap();
    let hwnd = window.hwnd;
    // SAFETY: Size only this hidden test window; never show or activate it.
    assert_ne!(
        unsafe {
            SetWindowPos(
                hwnd,
                ptr::null_mut(),
                0,
                0,
                450,
                724,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        },
        0
    );
    let result = run(hwnd, pointer);
    drop(window);
    let mut message = MSG::default();
    // SAFETY: Consume only the quit message posted by this test window's destruction.
    unsafe {
        PeekMessageW(
            &raw mut message,
            ptr::null_mut(),
            WM_QUIT,
            WM_QUIT,
            PM_REMOVE,
        )
    };
    result
}

pub(crate) fn run(card: bool) -> Report {
    with_window(|hwnd, pointer| {
        restore_renderer(pointer, Renderer::new(hwnd, 96, 450, 724).unwrap()).unwrap();
        let mut module = Box::new(Active::create(hwnd, 450, 724, 96).unwrap());
        if card {
            // SAFETY: The module's edit and NUL-terminated synthetic query are live.
            unsafe { SetWindowTextW(module.search_window(), windows_sys::w!("avery")) };
            module
                .handle(Input::Command {
                    id: SEARCH_ID,
                    notification: EN_CHANGE,
                    control: module.search_window(),
                })
                .unwrap();
            module
                .handle(Input::Command {
                    id: BEST_ID,
                    notification: BN_CLICKED,
                    // SAFETY: Reads the live test module's Best match control.
                    control: unsafe { GetDlgItem(hwnd, i32::try_from(BEST_ID).unwrap()) },
                })
                .unwrap();
        } else {
            let person = module.list(Which::Top).list().row(0).unwrap().id.clone();
            module.focus_in(Which::Top, &person);
        }
        restore_module(pointer, module).unwrap();
        paint(hwnd, pointer).unwrap();
        REPORT.with(|report| *report.borrow_mut() = Report::default());
        super::super::chrome::popup_test::OBSERVER.with(|observer| observer.set(Some(menu)));
        with_module(
            pointer,
            Input::Message {
                message: WM_CONTEXTMENU,
                wparam: 0,
                lparam: -1,
            },
        )
        .unwrap();
        super::super::chrome::popup_test::OBSERVER.with(|observer| observer.set(None));
        paint(hwnd, pointer).unwrap();
        let mut report = REPORT.with(core::cell::RefCell::take);
        report.after = com::window_paints();
        report
    })
}

pub(crate) fn dismiss(message: u32, wparam: usize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GW_OWNER, GetWindow, SC_RESTORE, WM_SYSCOMMAND, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };
    with_window(|hwnd, pointer| {
        restore_renderer(pointer, Renderer::new(hwnd, 96, 450, 724).unwrap()).unwrap();
        restore_module(
            pointer,
            Box::new(Active::create(hwnd, 450, 724, 96).unwrap()),
        )
        .unwrap();
        // SAFETY: The live state and window belong to this test's UI thread.
        unsafe {
            (*pointer.as_ptr()).activated = true;
            (*pointer.as_ptr()).ready = true;
            arm(hwnd, pointer);
            SendMessageW(hwnd, message, wparam, 0);
        }

        // SAFETY: All reads concern this test's live window and stack state.
        unsafe {
            assert!(!(*pointer.as_ptr()).destroyed);
            assert!((*pointer.as_ptr()).error.is_none());
            assert!((*pointer.as_ptr()).minimized);
            assert!(!(*pointer.as_ptr()).activated);
            assert!(!(*pointer.as_ptr()).timer);
            assert_ne!(IsIconic(hwnd), 0);
            assert_ne!(IsWindowVisible(hwnd), 0, "minimize, do not hide");
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            assert_ne!(style & isize::try_from(WS_EX_APPWINDOW).unwrap(), 0);
            assert_eq!(style & isize::try_from(WS_EX_TOOLWINDOW).unwrap(), 0);
            assert!(GetWindow(hwnd, GW_OWNER).is_null());
        }
        let mut quit = MSG::default();
        // SAFETY: Read only this UI thread's quit message, not unrelated window messages.
        let posted =
            unsafe { PeekMessageW(&raw mut quit, ptr::null_mut(), WM_QUIT, WM_QUIT, PM_REMOVE) };
        assert_eq!(posted, 0, "dismissal must keep the message loop alive");

        // SAFETY: Repeated dismissal is idempotent, and a taskbar restore uses
        // the same system command. Relaunch must queue a reopen of this HWND.
        unsafe {
            SendMessageW(hwnd, message, wparam, 0);
            SendMessageW(hwnd, WM_SYSCOMMAND, SC_RESTORE as usize, 0);
            assert!(!(*pointer.as_ptr()).destroyed);
            assert!(!(*pointer.as_ptr()).minimized);
            assert!((*pointer.as_ptr()).error.is_none());
            assert_eq!(IsIconic(hwnd), 0);
            assert_ne!(IsWindowVisible(hwnd), 0);
            dismiss_window(hwnd, pointer).unwrap();
            assert_eq!(SendMessageW(hwnd, ACTIVATE_MESSAGE, 0, 0), 1);
        }
        let mut reopen = MSG::default();
        // SAFETY: Dispatch only the scalar reopen queued by the activation path.
        unsafe {
            assert_ne!(
                PeekMessageW(
                    &raw mut reopen,
                    hwnd,
                    REOPEN_MESSAGE,
                    REOPEN_MESSAGE,
                    PM_REMOVE
                ),
                0
            );
            DispatchMessageW(&raw const reopen);
            assert!(!(*pointer.as_ptr()).destroyed);
            assert!(!(*pointer.as_ptr()).minimized);
            assert!((*pointer.as_ptr()).error.is_none());
            assert_eq!(IsIconic(hwnd), 0);
        }
    });
}

pub(crate) fn quit(message: u32) {
    with_window(|hwnd, pointer| {
        // SAFETY: This test exclusively owns the window and its UI state.
        unsafe {
            SendMessageW(hwnd, message, 0, 0);
            assert!((*pointer.as_ptr()).destroyed);
        }
        let mut quit = MSG::default();
        // SAFETY: Read only the quit message posted by this window's destruction.
        assert_ne!(
            unsafe { PeekMessageW(&raw mut quit, ptr::null_mut(), WM_QUIT, WM_QUIT, PM_REMOVE) },
            0
        );
    });
}

fn choose_quit(_: HWND, items: &[(u32, &str, bool)]) -> u32 {
    let &(id, _, enabled) = items
        .iter()
        .find(|(_, label, _)| *label == "Quit People")
        .unwrap();
    assert!(enabled);
    id
}

pub(crate) fn pinned_dismissal_quits(message: u32, wparam: usize) {
    use super::super::taskbar_pin::{Pin, set_for_test};
    set_for_test(Pin::Pinned, false);
    with_window(|hwnd, pointer| {
        // SAFETY: This test exclusively owns the window and its UI state.
        unsafe {
            (*pointer.as_ptr()).activated = true;
            (*pointer.as_ptr()).ready = true;
            SendMessageW(hwnd, message, wparam, 0);
            assert!((*pointer.as_ptr()).destroyed, "a pinned app quits");
            assert!(!(*pointer.as_ptr()).minimized);
        }
        let mut quit = MSG::default();
        // SAFETY: Read only the quit message posted by this window's destruction.
        assert_ne!(
            unsafe { PeekMessageW(&raw mut quit, ptr::null_mut(), WM_QUIT, WM_QUIT, PM_REMOVE) },
            0
        );
    });
    set_for_test(Pin::Unknown, false);
}

std::thread_local! {
    static PIN_ITEM: core::cell::Cell<Option<(u32, bool, bool)>> = const { core::cell::Cell::new(None) };
}

fn record_pin(_: HWND, items: &[(u32, &str, bool)]) -> u32 {
    let item = items
        .iter()
        .find(|(_, label, _)| *label == "Pin to taskbar")
        .map(|&(id, _, enabled)| {
            let checked = super::super::chrome::CHECKED;
            (id & !checked, enabled, id & checked != 0)
        });
    PIN_ITEM.with(|pin| pin.set(item));
    0
}

fn open_people_settings(
    hwnd: HWND,
    pointer: NonNull<State>,
    observer: super::super::chrome::popup_test::Observer,
) {
    restore_module(
        pointer,
        Box::new(Active::create(hwnd, 450, 724, 96).unwrap()),
    )
    .unwrap();
    super::super::chrome::popup_test::OBSERVER.with(|o| o.set(Some(observer)));
    with_module(
        pointer,
        Input::Command {
            id: super::super::people_app::SETTINGS_ID,
            notification: BN_CLICKED,
            control: ptr::null_mut(),
        },
    )
    .unwrap();
    super::super::chrome::popup_test::OBSERVER.with(|o| o.set(None));
}

/// Returns the settings pin entry's ID, whether it is enabled, and whether it
/// the "Pin to taskbar" checkbox is checked.
pub(crate) fn people_pin_item(
    pin: super::super::taskbar_pin::Pin,
    allowed: bool,
) -> Option<(u32, bool, bool)> {
    super::super::taskbar_pin::set_for_test(pin, allowed);
    PIN_ITEM.with(|item| item.set(None));
    with_window(|hwnd, pointer| open_people_settings(hwnd, pointer, record_pin));
    super::super::taskbar_pin::set_for_test(super::super::taskbar_pin::Pin::Unknown, false);
    PIN_ITEM.with(core::cell::Cell::get)
}

pub(crate) fn people_settings_quit() {
    with_window(|hwnd, pointer| {
        open_people_settings(hwnd, pointer, choose_quit);
        let mut quit = MSG::default();
        // SAFETY: The menu posts a scalar exit message to this test's window.
        unsafe {
            assert_ne!(
                PeekMessageW(
                    &raw mut quit,
                    hwnd,
                    chrome::QUIT_MESSAGE,
                    chrome::QUIT_MESSAGE,
                    PM_REMOVE
                ),
                0
            );
            DispatchMessageW(&raw const quit);
            assert!((*pointer.as_ptr()).destroyed);
        }
    });
}

pub(crate) fn people_settings_content() -> Report {
    REPORT.with(|report| *report.borrow_mut() = Report::default());
    with_window(|hwnd, pointer| {
        restore_renderer(pointer, Renderer::new(hwnd, 96, 450, 724).unwrap()).unwrap();
        open_people_settings(hwnd, pointer, menu);
        // SAFETY: Repaint only this hidden synthetic owner after dismissal.
        unsafe { SendMessageW(hwnd, WM_PAINT, 0, 0) };
        REPORT.with(|report| report.borrow_mut().after = com::window_paints());
    });
    REPORT.with(|report| core::mem::take(&mut *report.borrow_mut()))
}

fn inspect_people_settings(panel: HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BM_CLICK, GW_CHILD, GW_HWNDNEXT, GW_OWNER, GetDlgCtrlID, GetWindow, GetWindowTextW,
    };
    let caption = |hwnd| {
        let mut text = [0; 128];
        // SAFETY: Copy bounded text from this synthetic native control.
        let count = unsafe { GetWindowTextW(hwnd, text.as_mut_ptr(), 128) };
        String::from_utf16_lossy(&text[..usize::try_from(count).unwrap()])
    };
    assert_eq!(caption(panel), "People settings");
    let mut entries = Vec::new();
    // SAFETY: All children remain live through this synchronous rendering hook.
    let mut child = unsafe { GetWindow(panel, GW_CHILD) };
    while !child.is_null() {
        let id = unsafe { GetDlgCtrlID(child) };
        if id > 100 {
            entries.push((u32::try_from(id - 100).unwrap(), caption(child), true));
        }
        child = unsafe { GetWindow(child, GW_HWNDNEXT) };
    }
    let borrowed: Vec<_> = entries
        .iter()
        .map(|(id, text, enabled)| (*id, text.as_str(), *enabled))
        .collect();
    menu(unsafe { GetWindow(panel, GW_OWNER) }, &borrowed);
    // SAFETY: Select only this synthetic native Quit button. Its owner is hidden.
    unsafe { SendMessageW(GetDlgItem(panel, 102), BM_CLICK, 0, 0) };
}

pub(crate) fn people_native_settings_quit() -> Report {
    REPORT.with(|report| *report.borrow_mut() = Report::default());
    with_window(|hwnd, pointer| {
        restore_renderer(pointer, Renderer::new(hwnd, 96, 450, 724).unwrap()).unwrap();
        restore_module(
            pointer,
            Box::new(Active::create(hwnd, 450, 724, 96).unwrap()),
        )
        .unwrap();
        super::super::settings::RENDER_OBSERVER
            .with(|observer| observer.set(Some(inspect_people_settings)));
        with_module(
            pointer,
            Input::Command {
                id: super::super::people_app::SETTINGS_ID,
                notification: BN_CLICKED,
                control: ptr::null_mut(),
            },
        )
        .unwrap();
        super::super::settings::RENDER_OBSERVER.with(|observer| observer.set(None));
        let mut quit = MSG::default();
        // SAFETY: Dispatch only the Quit message posted by this synthetic app.
        unsafe {
            assert_ne!(
                PeekMessageW(
                    &raw mut quit,
                    hwnd,
                    chrome::QUIT_MESSAGE,
                    chrome::QUIT_MESSAGE,
                    PM_REMOVE
                ),
                0
            );
            DispatchMessageW(&raw const quit);
            assert!((*pointer.as_ptr()).destroyed);
        }
    });
    REPORT.with(|report| core::mem::take(&mut *report.borrow_mut()))
}

pub(crate) fn persona_completion() {
    use super::super::people_net::{Outcome, PEOPLE_MESSAGE};
    use companion::persona::{Data, Load};
    with_window(|hwnd, pointer| {
        let mut module = Box::new(Active::create(hwnd, 450, 724, 96).unwrap());
        module.use_live();
        super::super::open_people_persona(&mut module);
        let tag = module.account_tag();
        module.receive_for_test(tag, Outcome::Account(Ok(("test-account-1".into(), false))));
        assert!(matches!(
            module.persona_for_test().state.contact,
            Load::Loading
        ));
        let generation = module.persona_for_test().state.generation;
        let contact = companion::persona::parse_contact(include_bytes!(
            r"..\..\fixtures\persona\contact.json"
        ))
        .unwrap();
        let result = Box::new(Outcome::Persona(
            generation,
            Box::new(Data::Contact(Ok(contact))),
        ));
        COMPLETION.with(|completion| completion.set((tag, Box::into_raw(result) as isize)));
        restore_module(pointer, module).unwrap();
        super::super::chrome::popup_test::OBSERVER
            .with(|observer| observer.set(Some(complete_during_menu)));
        with_module(
            pointer,
            Input::Message {
                message: WM_CONTEXTMENU,
                wparam: 0,
                lparam: -1,
            },
        )
        .unwrap();
        super::super::chrome::popup_test::OBSERVER.with(|observer| observer.set(None));
        assert_eq!(COMPLETION.with(core::cell::Cell::get), (0, 0));
        let mut message = MSG::default();
        let mut dispatched = 0;
        // The opened profile's own enrichment job can also post here; every
        // queued completion is dispatched to this window.
        // SAFETY: Retrieve only completions posted to this hidden window.
        while unsafe {
            PeekMessageW(
                &raw mut message,
                hwnd,
                PEOPLE_MESSAGE,
                PEOPLE_MESSAGE,
                PM_REMOVE,
            )
        } != 0
        {
            // SAFETY: Dispatch the unchanged owned message to its live test window.
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::DispatchMessageW(&raw const message)
            };
            dispatched += 1;
        }
        assert_ne!(dispatched, 0);
        let module = take_module(pointer, false).unwrap();
        assert!(matches!(
            module.persona_for_test().state.contact,
            Load::Ready(_)
        ));
        restore_module(pointer, module).unwrap();
    });
}

pub(crate) fn discard_deferred_on_destroy() {
    use super::super::people_net::{Outcome, PEOPLE_MESSAGE};
    use companion::persona::{Data, Section};
    with_window(|hwnd, pointer| {
        let module = Box::new(Active::create(hwnd, 450, 724, 96).unwrap());
        let result = Box::new(Outcome::Persona(
            0,
            Box::new(Data::failed(
                Section::Overview,
                companion::graph::Cause::Local,
            )),
        ));
        restore_module(pointer, module).unwrap();
        let borrowed = take_module(pointer, false).unwrap();
        with_module(
            pointer,
            Input::Message {
                message: PEOPLE_MESSAGE,
                wparam: 0,
                lparam: Box::into_raw(result) as isize,
            },
        )
        .unwrap();
        // SAFETY: This test exclusively owns the hidden window and its UI state.
        unsafe {
            assert_eq!((*pointer.as_ptr()).deferred.len(), 1);
            windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
            assert!((*pointer.as_ptr()).destroyed);
            assert!((*pointer.as_ptr()).deferred.is_empty());
        }
        assert!(restore_module(pointer, borrowed).unwrap().is_none());
    });
}
