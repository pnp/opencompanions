use super::*;
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT,
        SendInput,
    },
    WindowsAndMessaging::{
        GetCursorPos, GetForegroundWindow, HWND_TOPMOST, PM_REMOVE, PeekMessageW,
        SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SendMessageW, SetCursorPos, SetWindowPos, WM_APP,
        WM_QUIT, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    },
};

struct Desktop {
    foreground: HWND,
    cursor: POINT,
    cursor_saved: bool,
    other: HWND,
}

impl Drop for Desktop {
    fn drop(&mut self) {
        // SAFETY: Destroy only our temporary window and restore the saved desktop state.
        unsafe {
            if !self.other.is_null() {
                DestroyWindow(self.other);
            }
            if self.cursor_saved {
                SetCursorPos(self.cursor.x, self.cursor.y);
            }
            if IsWindow(self.foreground) != 0 {
                SetForegroundWindow(self.foreground);
            }
            let mut message = MSG::default();
            PeekMessageW(
                &raw mut message,
                ptr::null_mut(),
                WM_QUIT,
                WM_QUIT,
                PM_REMOVE,
            );
        }
    }
}

fn pump_until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        let mut message = MSG::default();
        // SAFETY: Dispatch only this test thread's messages.
        unsafe {
            while PeekMessageW(&raw mut message, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if message.message != WM_QUIT {
                    TranslateMessage(&raw const message);
                    DispatchMessageW(&raw const message);
                }
            }
        }
        if ready() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(ready(), "native interaction did not settle");
}

fn click(x: i32, y: i32) {
    let inputs = [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP].map(|flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    });
    // SAFETY: Move and click only within the temporary test windows.
    unsafe {
        assert_ne!(SetCursorPos(x, y), 0);
        assert_eq!(
            SendInput(
                2,
                inputs.as_ptr(),
                i32::try_from(size_of::<INPUT>()).unwrap()
            ),
            2
        );
    }
}

struct Harness {
    window: Window,
    state: alloc::boxed::Box<State>,
    _class: WindowClass,
}

fn busy_ask() -> Harness {
    let registration = WNDCLASSEXW {
        cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap(),
        lpfnWndProc: Some(window_proc),
        // SAFETY: The test executable remains loaded for the test's lifetime.
        hInstance: unsafe { GetModuleHandleA(ptr::null()) },
        lpszClassName: class_name(),
        ..WNDCLASSEXW::default()
    };
    // SAFETY: The callback and class name outlive the windows.
    assert_ne!(unsafe { RegisterClassExW(&raw const registration) }, 0);
    let class = WindowClass(registration.hInstance);
    let mut state = alloc::boxed::Box::new(State {
        cursor: Point { x: 100, y: 100 },
        theme: Theme {
            foreground: color_from_colorref(0),
            background: color_from_colorref(0x00ff_ffff),
            dark: false,
            high_contrast: false,
        },
        mica: false,
        renderer: RenderSlot::new(),
        module: RenderSlot::new(),
        deferred: alloc::vec::Vec::new(),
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
    });
    let pointer = NonNull::from(&mut *state);
    let window = Window::create(&class, pointer, Point { x: 100, y: 100 }).unwrap();
    let hwnd = window.hwnd;
    // SAFETY: Position only this temporary Ask window.
    assert_ne!(
        unsafe { SetWindowPos(hwnd, HWND_TOPMOST, 100, 100, 720, 480, SWP_NOACTIVATE) },
        0
    );
    let (width, height, dpi) = client_size(hwnd).unwrap();
    restore_renderer(pointer, Renderer::new(hwnd, dpi, width, height).unwrap()).unwrap();
    let mut ui = Active::create(hwnd, width, height, dpi).unwrap();
    ui.fixture_conversation().connect();
    ui.fixture_conversation()
        .submit("Synthetic task: no service request");
    assert!(ui.fixture_conversation().begin());
    restore_module(pointer, alloc::boxed::Box::new(ui)).unwrap();
    super::super::taskbar_pin::set_for_test(super::super::taskbar_pin::Pin::Pinned, true);
    state.ready = true;
    Harness {
        window,
        state,
        _class: class,
    }
}

#[test]
#[ignore = "Uses temporary visible windows and real mouse input; run explicitly on an interactive desktop"]
fn ask_actual_outside_click_retains_busy_pinned_task_then_quits_after_completion() {
    platform::set_dpi_awareness();
    let _com = Com::new();
    let mut desktop = Desktop {
        foreground: ptr::null_mut(),
        cursor: POINT::default(),
        cursor_saved: false,
        other: ptr::null_mut(),
    };
    // SAFETY: Save desktop state before displaying only our synthetic test windows.
    unsafe {
        desktop.foreground = GetForegroundWindow();
        assert_ne!(
            GetCursorPos(&raw mut desktop.cursor),
            0,
            "Cannot access the interactive desktop: {}",
            std::io::Error::last_os_error()
        );
        desktop.cursor_saved = true;
    }
    let mut ask = busy_ask();
    let hwnd = ask.window.hwnd;
    let pointer = NonNull::from(&mut *ask.state);
    // SAFETY: Show only the synthetic Ask view and a small outside-click target.
    unsafe {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        desktop.other = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),
            windows_sys::w!("Ask outside-click test"),
            WS_POPUP,
            850,
            100,
            180,
            100,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        );
        assert!(!desktop.other.is_null());
        ShowWindow(desktop.other, SW_SHOWNOACTIVATE);
    }
    click(400, 180);
    // SAFETY: Read only this test thread's native state, after message dispatch.
    pump_until(|| unsafe { GetForegroundWindow() == hwnd && (*pointer.as_ptr()).activated });
    click(900, 140);
    // SAFETY: As above. This is a genuine outside mouse click, not injected deactivation.
    pump_until(|| unsafe { (*pointer.as_ptr()).minimized });
    assert!(!ask.state.destroyed);
    assert!(ask.state.module.get().unwrap().retain_on_dismiss());
    let answer: Result<companion::workiq::Reply, &'static str> = Ok(companion::workiq::Reply {
        text: "Synthetic answer".into(),
        context: None,
    });
    // SAFETY: Transfer one owned synthetic result through the real shell.
    unsafe {
        SendMessageW(
            hwnd,
            WM_APP + 0x82,
            0,
            alloc::boxed::Box::into_raw(alloc::boxed::Box::new(answer)) as isize,
        );
    }
    assert!(!ask.state.module.get().unwrap().retain_on_dismiss());
    // SAFETY: Queue the same activation used by a second launch.
    assert_eq!(unsafe { SendMessageW(hwnd, ACTIVATE_MESSAGE, 0, 0) }, 1);
    // SAFETY: Read the state only between message dispatches.
    pump_until(|| unsafe { !(*pointer.as_ptr()).minimized });
    let mut bounds = RECT::default();
    // SAFETY: This temporary window is live.
    assert_ne!(unsafe { GetWindowRect(hwnd, &raw mut bounds) }, 0);
    click(bounds.left + 300, bounds.top + 80);
    // SAFETY: Confirm the test window activated before clicking outside again.
    pump_until(|| unsafe { GetForegroundWindow() == hwnd && (*pointer.as_ptr()).activated });
    // SAFETY: Keep the outside target in the work-area margin after Ask recenters.
    assert_ne!(
        unsafe { SetWindowPos(desktop.other, HWND_TOPMOST, 2, 2, 16, 16, SWP_NOACTIVATE) },
        0
    );
    click(8, 8);
    // SAFETY: As above. No mutable state reference spans message dispatch.
    pump_until(|| unsafe { (*pointer.as_ptr()).destroyed });
    assert!(ask.state.error.is_none());
}
