#![allow(unsafe_code)]
//! The flyout frame keeps DWM's frame treatment (shadow, rounded corners)
//! while showing no border, clipping only real children, and refusing every
//! system snap, maximize, minimize, move or resize.

#[allow(dead_code)]
#[path = r"..\src\ffi\frame.rs"]
mod frame;

use core::ptr;
use windows_sys::Win32::Foundation::{E_INVALIDARG, HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_NCRENDERING_ENABLED, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DwmGetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{GetDC, PtVisible, ReleaseDC};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_OWNERDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetWindowRect, HTCLIENT, IsIconic, IsZoomed, MINMAXINFO, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassW, SC_MAXIMIZE, SC_MOVE, SC_SIZE, SW_MAXIMIZE, SW_SHOWMINNOACTIVE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetWindowPos, ShowWindow,
    WM_GETMINMAXINFO, WM_NCHITTEST, WM_SYSCOMMAND, WM_WINDOWPOSCHANGED, WNDCLASSW, WS_CAPTION,
    WS_CHILD, WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
    WS_SYSMENU, WS_VISIBLE,
};

type Bounds = (i32, i32, i32, i32);

std::thread_local! {
    static VISIBLE_POSITIONS: std::cell::RefCell<Option<Vec<Bounds>>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_WINDOWPOSCHANGED {
        VISIBLE_POSITIONS.with(|positions| {
            if let Some(positions) = positions.borrow_mut().as_mut() {
                if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd) }
                    != 0
                {
                    positions.push(bounds(hwnd));
                }
            }
        });
    }
    if let Some(result) = frame::message(hwnd, message, wparam, lparam) {
        return result;
    }
    // SAFETY: Unhandled messages pass unchanged to the default procedure.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

#[test]
fn fresh_flyout_is_placed_before_it_is_shown() {
    let _ui_thread = ui_thread();
    let class = WNDCLASSW {
        lpfnWndProc: Some(procedure),
        lpszClassName: windows_sys::w!("OpenCompanionFrameTest"),
        ..unsafe { core::mem::zeroed() }
    };
    unsafe {
        RegisterClassW(&raw const class);
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let hwnd = unsafe {
        CreateWindowExW(
            frame::EX_STYLE,
            windows_sys::w!("OpenCompanionFrameTest"),
            windows_sys::w!(""),
            frame::STYLE,
            100,
            100,
            1,
            1,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let flyout = Window(hwnd);
    assert!(frame::apply(hwnd));
    assert!(frame::place(hwnd, 250, 220, 320, 400));
    VISIBLE_POSITIONS.with(|positions| *positions.borrow_mut() = Some(Vec::new()));
    unsafe {
        ShowWindow(
            hwnd,
            windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    };
    let positions = VISIBLE_POSITIONS.with(|positions| positions.borrow_mut().take().unwrap());
    assert!(!positions.is_empty());
    assert!(
        positions
            .iter()
            .all(|position| *position == (250, 220, 570, 620)),
        "{positions:?}"
    );
    drop(flyout);
}

/// The app has one UI thread, so `frame` keeps a process-wide placement
/// flag. Each test holds this lock while its windows are alive, so test
/// threads cannot overlap one window's placement with another.
static UI_THREAD: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn ui_thread() -> std::sync::MutexGuard<'static, ()> {
    UI_THREAD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: The test owns this window on its creating thread.
        unsafe { DestroyWindow(self.0) };
    }
}

fn window(style: u32) -> Window {
    let name = windows_sys::w!("OpenCompanionFrameTest");
    let class = WNDCLASSW {
        lpfnWndProc: Some(procedure),
        lpszClassName: name,
        // SAFETY: Zero is valid for every remaining WNDCLASSW field.
        ..unsafe { core::mem::zeroed() }
    };
    // SAFETY: The class structure is valid; re-registration fails harmlessly.
    // Like the app, the window is per-monitor aware, so window rectangles are
    // physical pixels, as DWM reports them.
    unsafe {
        RegisterClassW(&raw const class);
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    // SAFETY: The registered class and static strings outlive the call.
    let hwnd = unsafe {
        CreateWindowExW(
            frame::EX_STYLE,
            name,
            windows_sys::w!(""),
            style,
            100,
            100,
            300,
            300,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    assert!(frame::apply(hwnd));
    // SAFETY: The window is live; showing it computes its visible region.
    unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    Window(hwnd)
}

fn try_dwm_value(hwnd: HWND, attribute: i32) -> Result<i32, i32> {
    let mut value = 0_i32;
    let attribute = u32::try_from(attribute).unwrap();
    // SAFETY: The output is a writable four-byte value.
    let status = unsafe { DwmGetWindowAttribute(hwnd, attribute, (&raw mut value).cast(), 4) };
    if status == 0 { Ok(value) } else { Err(status) }
}

fn dwm_value(hwnd: HWND, attribute: i32) -> i32 {
    try_dwm_value(hwnd, attribute)
        .unwrap_or_else(|status| panic!("DWM attribute {attribute} failed: {status}"))
}

fn frame_rendering(hwnd: HWND) -> i32 {
    dwm_value(hwnd, DWMWA_NCRENDERING_ENABLED)
}

fn child(parent: HWND, class: *const u16, extended: u32, style: u32, x: i32) -> HWND {
    // SAFETY: The parent is live and the class name is static.
    let hwnd = unsafe {
        CreateWindowExW(
            extended,
            class,
            windows_sys::w!(""),
            WS_CHILD | WS_VISIBLE | style,
            x,
            10,
            50,
            50,
            parent,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    hwnd
}

#[test]
fn frame_has_dwm_treatment_without_a_border_or_resizing() {
    let _ui_thread = ui_thread();
    // A bare popup gets no DWM frame rendering: no shadow, no rounded corners.
    let bare = window(WS_POPUP);
    assert_eq!(frame_rendering(bare.0), 0);
    let flyout = window(frame::STYLE);
    assert_eq!(frame_rendering(flyout.0), 1, "WS_THICKFRAME enables it");
    assert!(
        frame::decorate(flyout.0),
        "the frame reaches into the client area"
    );
    assert_eq!(frame_rendering(flyout.0), 1);
    let corners = try_dwm_value(flyout.0, DWMWA_WINDOW_CORNER_PREFERENCE);
    if corners == Err(E_INVALIDARG)
        && std::env::var("OPENCOMPANION_SKIP_WINDOWS11_DWM").as_deref() == Ok("1")
    {
        eprintln!(
            "SKIPPED Windows 11 rounded-corner assertion: this host lacks the DWM \
             attribute and OPENCOMPANION_SKIP_WINDOWS11_DWM=1; other frame checks still run."
        );
    } else {
        assert_eq!(corners, Ok(DWMWCP_ROUND), "rounded corners requested");
    }

    let (mut outer, mut client) = (RECT::default(), RECT::default());
    // SAFETY: The window is live and both outputs are writable.
    unsafe {
        GetWindowRect(flyout.0, &raw mut outer);
        GetClientRect(flyout.0, &raw mut client);
    }
    assert_eq!(
        (client.right, client.bottom),
        (outer.right - outer.left, outer.bottom - outer.top),
        "no visible frame: the whole window is client"
    );
    let mut bounds = RECT::default();
    // SAFETY: The output is a writable RECT of the size passed.
    let status = unsafe {
        DwmGetWindowAttribute(
            flyout.0,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&raw mut bounds).cast(),
            16,
        )
    };
    assert_eq!(status, 0);
    assert_eq!(
        (bounds.right - bounds.left, bounds.bottom - bounds.top),
        (outer.right - outer.left, outer.bottom - outer.top),
        "DWM frames exactly the window, without invisible resize borders"
    );
    // A point on the former resize border is still client.
    // The test window sits at positive screen coordinates.
    let edge = isize::try_from(outer.left).unwrap() | (isize::try_from(outer.top).unwrap() << 16);
    // SAFETY: Hit testing a live window with a packed screen point.
    let hit = unsafe { SendMessageW(flyout.0, WM_NCHITTEST, 0, edge) };
    assert_eq!(hit, isize::try_from(HTCLIENT).unwrap());
}

fn bounds(hwnd: HWND) -> (i32, i32, i32, i32) {
    let mut rect = RECT::default();
    // SAFETY: The window is live and the output is writable.
    assert_ne!(unsafe { GetWindowRect(hwnd, &raw mut rect) }, 0);
    (rect.left, rect.top, rect.right, rect.bottom)
}

fn pump() {
    let mut message = MSG::default();
    // SAFETY: The test thread drains its own queue into a writable MSG.
    while unsafe { PeekMessageW(&raw mut message, ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
        // SAFETY: The message was initialized by PeekMessageW on this thread.
        unsafe { DispatchMessageW(&raw const message) };
    }
}

#[test]
fn the_system_cannot_snap_maximize_move_or_resize_the_flyout() {
    let _ui_thread = ui_thread();
    assert_eq!(
        frame::STYLE & (WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX),
        0,
        "no caption, system menu, minimize or maximize box"
    );
    let flyout = window(frame::STYLE);
    let hwnd = flyout.0;
    assert!(
        frame::place(hwnd, 120, 140, 320, 400),
        "our placement works"
    );
    let placed = (120, 140, 440, 540);
    assert_eq!(bounds(hwnd), placed);

    // Win+Arrow and the system menu arrive as system commands.
    for command in [SC_MAXIMIZE, SC_SIZE, SC_MOVE] {
        // SAFETY: A scalar system command to the live test window.
        let result = unsafe { SendMessageW(hwnd, WM_SYSCOMMAND, command as usize, 0) };
        assert_eq!(result, 0);
        pump();
        assert_eq!(bounds(hwnd), placed, "system command {command:#x}");
    }

    // Snapping or Win+Shift+Arrow arrive as a plain SetWindowPos.
    // SAFETY: Moves and sizes the live test window like the system would.
    unsafe {
        SetWindowPos(
            hwnd,
            ptr::null_mut(),
            0,
            0,
            800,
            600,
            SWP_NOACTIVATE | SWP_NOZORDER,
        )
    };
    assert_eq!(bounds(hwnd), placed, "snap and move are refused");
    // A direct state change is undone and never changes the geometry.
    // SAFETY: Changes the show state of the live test window.
    unsafe { ShowWindow(hwnd, SW_MAXIMIZE) };
    pump();
    // SAFETY: Queries the live test window.
    let state = unsafe { (IsZoomed(hwnd), IsIconic(hwnd)) };
    assert_eq!(state, (0, 0), "maximize undone");
    assert_eq!(bounds(hwnd), placed, "maximize preserves geometry");
    let mut limits = MINMAXINFO::default();
    // SAFETY: The structure outlives the synchronous message.
    unsafe { SendMessageW(hwnd, WM_GETMINMAXINFO, 0, (&raw mut limits) as isize) };
    for size in [
        limits.ptMinTrackSize,
        limits.ptMaxTrackSize,
        limits.ptMaxSize,
    ] {
        assert_eq!((size.x, size.y), (320, 400), "size is locked");
    }

    assert!(
        frame::place(hwnd, 130, 150, 330, 410),
        "and can still move it"
    );
    assert_eq!(bounds(hwnd), (130, 150, 460, 560));
    unsafe { ShowWindow(hwnd, SW_SHOWMINNOACTIVE) };
    pump();
    assert_ne!(unsafe { IsIconic(hwnd) }, 0);
    assert!(
        bounds(hwnd).0 <= -32000,
        "minimizing parks the flyout off screen: {:?}",
        bounds(hwnd)
    );
    unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    pump();
    assert_eq!(unsafe { IsIconic(hwnd) }, 0);
    assert_eq!(bounds(hwnd), (130, 150, 460, 560), "restored in place");
}

#[test]
fn minimized_flyout_restores_at_the_new_target() {
    let _ui_thread = ui_thread();
    let flyout = window(frame::STYLE);
    assert!(frame::place(flyout.0, 120, 140, 320, 400));
    unsafe { ShowWindow(flyout.0, SW_SHOWMINNOACTIVE) };
    assert_ne!(unsafe { IsIconic(flyout.0) }, 0);
    assert!(bounds(flyout.0).0 <= -32000, "minimized off screen");
    assert!(frame::prepare_restore(
        flyout.0,
        RECT {
            left: 250,
            top: 220,
            right: 570,
            bottom: 620
        }
    ));
    assert_ne!(unsafe { IsIconic(flyout.0) }, 0);
    VISIBLE_POSITIONS.with(|positions| *positions.borrow_mut() = Some(Vec::new()));
    assert!(frame::restore(flyout.0));
    let positions = VISIBLE_POSITIONS.with(|positions| positions.borrow_mut().take().unwrap());
    assert!(!positions.is_empty());
    assert!(
        positions
            .iter()
            .all(|position| *position == (250, 220, 570, 620)),
        "{positions:?}"
    );
    assert_eq!(bounds(flyout.0), (250, 220, 570, 620));
}

#[test]
fn canvas_paints_under_proxies_but_never_over_the_search_field() {
    let _ui_thread = ui_thread();
    let flyout = window(frame::STYLE);
    let edit = windows_sys::w!("EDIT");
    child(flyout.0, edit, 0, 0, 10);
    child(
        flyout.0,
        windows_sys::w!("BUTTON"),
        WS_EX_TRANSPARENT,
        BS_OWNERDRAW as u32,
        100,
    );
    // The application manifest declares Windows 10, which layered child
    // windows require.
    child(flyout.0, edit, WS_EX_LAYERED, 0, 200);
    // SAFETY: The window is live; the DC is released below.
    let dc = unsafe { GetDC(flyout.0) };
    assert!(!dc.is_null());
    // SAFETY: The DC is live for these queries.
    let visible = unsafe {
        [
            PtVisible(dc, 150, 200),
            PtVisible(dc, 20, 20),
            PtVisible(dc, 110, 20),
        ]
    };
    // SAFETY: Releases the DC acquired above.
    unsafe { ReleaseDC(flyout.0, dc) };
    assert_eq!(visible, [1, 0, 1], "background, native child, proxy");
}
