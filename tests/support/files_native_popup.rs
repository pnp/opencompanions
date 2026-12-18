use super::*;
use crate::{files_app, files_net, worker};
use std::cell::Cell;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Graphics::Gdi::{InvalidateRect, UpdateWindow};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Controls::{LVIF_TEXT, LVN_GETDISPINFOW, NMLVDISPINFOW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EndMenu, RegisterClassW, SW_SHOWNOACTIVATE, SendMessageW, UnregisterClassW, WM_CONTEXTMENU,
    WNDCLASSW,
};

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateDesktopW(
        name: *const u16,
        device: *const u16,
        devmode: *const core::ffi::c_void,
        flags: u32,
        access: u32,
        security: *const core::ffi::c_void,
    ) -> HANDLE;
    fn GetThreadDesktop(thread: u32) -> HANDLE;
    fn SetThreadDesktop(desktop: HANDLE) -> i32;
    fn CloseDesktop(desktop: HANDLE) -> i32;
}

thread_local! {
    static OBSERVATION: Cell<*mut Observation> = const { Cell::new(ptr::null_mut()) };
}

const INSPECT_TIMER: usize = 0x778;

#[expect(
    clippy::struct_excessive_bools,
    reason = "The test records independent observations from the native menu loop"
)]
struct Observation {
    state: NonNull<State>,
    expected: String,
    timer_fired: bool,
    ticks: u32,
    tag: usize,
    feed: Option<companion::files::Feed>,
    worker_started: bool,
    updated: bool,
    row_text: bool,
    actual: String,
    painted: bool,
    ended: bool,
    timer_failed: bool,
    restore_failed: bool,
}

fn repeat_inspection(hwnd: HWND, observation: &mut Observation) {
    if unsafe { SetTimer(hwnd, INSPECT_TIMER, 50, Some(inspect_menu)) } == 0 {
        observation.timer_failed = true;
        observation.ended = unsafe { EndMenu() } != 0;
    }
}

unsafe extern "system" fn inspect_menu(hwnd: HWND, _: u32, _: usize, _: u32) {
    unsafe { KillTimer(hwnd, INSPECT_TIMER) };
    OBSERVATION.with(|slot| {
        let observation = slot.get();
        if observation.is_null() {
            return;
        }
        // The observation belongs to this UI thread and outlives the timer.
        let observation = unsafe { &mut *observation };
        observation.timer_fired = true;
        observation.ticks += 1;
        if let Some(feed) = observation.feed.take() {
            observation.worker_started =
                worker::start(hwnd, files_net::FILES_MESSAGE, observation.tag, move || {
                    files_net::Outcome::Feed(Ok(files_net::Loaded {
                        fetched: Some(crate::time::utc_now().unwrap()),
                        files: Some(feed),
                        address: None,
                        object: String::from(files_app::TEST_ACCOUNT),
                        confirmed: true,
                        stored: false,
                        changed: false,
                    }))
                });
            repeat_inspection(hwnd, observation);
            return;
        }
        let Some(module) = take_module(observation.state, false) else {
            if observation.ticks >= 60 {
                observation.ended = unsafe { EndMenu() } != 0;
            } else {
                repeat_inspection(hwnd, observation);
            }
            return;
        };
        observation.updated = module.feed_list().list().len() == 1;
        let list = module.feed_list().view();
        if !matches!(restore_module(observation.state, module), Ok(Some(_))) {
            observation.restore_failed = true;
            observation.ended = unsafe { EndMenu() } != 0;
            return;
        }
        if !observation.updated && observation.ticks < 60 {
            repeat_inspection(hwnd, observation);
            return;
        }

        let mut buffer = [0_u16; 1024];
        let mut info: NMLVDISPINFOW = unsafe { core::mem::zeroed() };
        info.hdr.hwndFrom = list;
        info.hdr.code = LVN_GETDISPINFOW;
        info.item.mask = LVIF_TEXT;
        info.item.iItem = 0;
        info.item.pszText = buffer.as_mut_ptr();
        info.item.cchTextMax = 1024;
        unsafe {
            SendMessageW(hwnd, WM_NOTIFY, 0, (&raw const info.hdr) as isize);
        }
        let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
        observation.actual = String::from_utf16_lossy(&buffer[..end]);
        observation.row_text = observation.actual.contains(&observation.expected);

        #[cfg(debug_assertions)]
        unsafe {
            (*observation.state.as_ptr()).first_content_logged = false;
        }
        unsafe {
            InvalidateRect(hwnd, ptr::null(), 0);
            UpdateWindow(hwnd);
        }
        #[cfg(debug_assertions)]
        {
            observation.painted = unsafe { (*observation.state.as_ptr()).first_content_logged };
        }
        observation.ended = unsafe { EndMenu() } != 0;
    });
}

#[expect(
    clippy::too_many_lines,
    reason = "Keep the private desktop, window and their cleanup in one scope"
)]
fn exercise_native_menu() {
    let original = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    let name: Vec<u16> = format!("CompanionPopupTest-{}\0", std::process::id())
        .encode_utf16()
        .collect();
    let desktop = unsafe {
        CreateDesktopW(
            name.as_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            0x1ff,
            ptr::null(),
        )
    };
    assert!(
        !desktop.is_null(),
        "CreateDesktopW: {}",
        std::io::Error::last_os_error()
    );
    assert_ne!(unsafe { SetThreadDesktop(desktop) }, 0, "SetThreadDesktop");

    let com = Com::new();
    let instance = unsafe { GetModuleHandleA(ptr::null()) };
    let class_name = windows_sys::w!("CompanionPrivatePopupTest");
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        lpszClassName: class_name,
        ..unsafe { core::mem::zeroed() }
    };
    assert_ne!(unsafe { RegisterClassW(&raw const class) }, 0);
    let mut state = State {
        cursor: Point { x: 0, y: 0 },
        theme: read_theme().unwrap(),
        mica: false,
        renderer: RenderSlot::new(),
        module: RenderSlot::new(),
        deferred: Vec::new(),
        activated: false,
        ready: false,
        minimized: false,
        restart_on_activation: false,
        destroyed: false,
        recovering_target: false,
        error: None,
        wheel: Wheel::new(),
        entrance: None,
        opacity: 1.0,
        timer: false,
        #[cfg(debug_assertions)]
        first_frame_logged: false,
        #[cfg(debug_assertions)]
        first_content_logged: false,
    };
    let state_ptr = NonNull::from(&mut state);
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name,
            windows_sys::w!(""),
            frame::STYLE,
            0,
            0,
            550,
            725,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr.as_ptr() as isize) };
    let renderer = Renderer::new(hwnd, 96, 550, 725).unwrap();
    assert!(restore_renderer(state_ptr, renderer).unwrap().is_some());
    let mut module = Box::new(files_app::FilesUi::new(hwnd, 550, 725, 96).unwrap());
    module.use_live();
    module.focus_first_file();
    let tag = module.account_tag();
    let mut feed =
        companion::files::parse_search(include_bytes!(r"..\..\fixtures\files\feed.json")).unwrap();
    feed.files.truncate(1);
    feed.files[0].name = String::from("Synthetic menu result");
    let expected = feed.files[0].name.clone();
    assert!(restore_module(state_ptr, module).unwrap().is_some());
    unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    let mut observation = Observation {
        state: state_ptr,
        expected,
        timer_fired: false,
        ticks: 0,
        tag,
        feed: Some(feed),
        worker_started: false,
        updated: false,
        row_text: false,
        actual: String::new(),
        painted: false,
        ended: false,
        timer_failed: false,
        restore_failed: false,
    };
    OBSERVATION.with(|slot| slot.set(&raw mut observation));
    assert_ne!(
        unsafe { SetTimer(hwnd, INSPECT_TIMER, 50, Some(inspect_menu)) },
        0
    );
    unsafe { SendMessageW(hwnd, WM_CONTEXTMENU, 0, -1) };
    unsafe { KillTimer(hwnd, INSPECT_TIMER) };
    OBSERVATION.with(|slot| slot.set(ptr::null_mut()));
    assert!(!observation.timer_failed && !observation.restore_failed);
    assert!(
        observation.timer_fired && observation.ended,
        "native menu did not enter its loop"
    );
    assert!(observation.worker_started, "worker did not start");
    assert!(
        observation.updated,
        "worker result was not delivered during the menu"
    );
    assert!(
        observation.row_text,
        "row text {:?} did not contain {:?}",
        observation.actual, observation.expected
    );
    assert!(
        observation.painted,
        "shell did not paint content during the menu"
    );
    assert!(state.error.is_none(), "shell error: {:?}", state.error);

    unsafe {
        DestroyWindow(hwnd);
        UnregisterClassW(class_name, instance);
    }
    drop(com);
    assert_ne!(unsafe { SetThreadDesktop(original) }, 0, "restore desktop");
    assert_ne!(unsafe { CloseDesktop(desktop) }, 0, "close private desktop");
}

#[test]
#[cfg(debug_assertions)]
fn native_popup_dispatches_paint_text_and_worker_result() {
    const CHILD: &str = "COMPANION_PRIVATE_POPUP_CHILD";
    if std::env::var_os(CHILD).is_some() {
        std::thread::spawn(exercise_native_menu).join().unwrap();
        return;
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "window::files_native_popup::native_popup_dispatches_paint_text_and_worker_result",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .env_remove("OPENCOMPANION_DEV_TOKEN")
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "private-desktop test failed: {status}");
            break;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("private-desktop test timed out");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
