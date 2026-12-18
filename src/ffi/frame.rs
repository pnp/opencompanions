#![allow(unsafe_code)]
//! The flyout frame: a popup without a visible border that still receives
//! DWM's frame treatment, and that the system can never snap, maximize,
//! maximize, move or resize. Minimizing keeps the taskbar entry available.
//!
//! A bare `WS_POPUP` has DWM non-client rendering disabled, so Windows draws
//! no shadow and does not round its corners. `WS_THICKFRAME` enables that
//! rendering; answering `WM_NCCALCSIZE` with 0 makes the whole window client
//! area, and hit testing reports only client, so there is no resize border
//! and no maximize button for snap layouts to appear on. Because
//! `WS_THICKFRAME` also marks the window as sizable, every system path that
//! could change its geometry is refused: there are no maximize or
//! system-menu styles, and only `place` may move or size the window.

use core::ptr;
use core::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DWMNCRP_ENABLED, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, GetWindowRect, HTCLIENT, IsIconic, IsZoomed, MINMAXINFO, PostMessageW,
    SC_MAXIMIZE, SC_MOVE, SC_SIZE, SW_RESTORE, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPlacement, SetWindowPos, ShowWindow,
    WINDOW_EX_STYLE, WINDOW_STYLE, WINDOWPLACEMENT, WINDOWPOS, WM_GETMINMAXINFO, WM_NCCALCSIZE,
    WM_NCHITTEST, WM_SYSCOMMAND, WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING, WS_CLIPCHILDREN,
    WS_EX_APPWINDOW, WS_POPUP, WS_THICKFRAME,
};

/// `WS_CLIPCHILDREN` keeps the canvas off the native search field. Invisible
/// proxy controls use `WS_EX_TRANSPARENT`, so the canvas still paints there.
/// There is deliberately no caption, system menu, minimize or maximize box.
pub(super) const STYLE: WINDOW_STYLE = WS_POPUP | WS_THICKFRAME | WS_CLIPCHILDREN;
/// Give the unowned flyout a taskbar button that Windows can pin.
pub(super) const EX_STYLE: WINDOW_EX_STYLE = WS_EX_APPWINDOW;
/// Posted when the system left the window maximized.
pub(super) const RESTORE_MESSAGE: u32 = 0x8010;
#[expect(clippy::cast_possible_wrap, reason = "HTCLIENT is 1")]
const HIT_CLIENT: isize = HTCLIENT as isize;
const REFUSED_COMMANDS: [u32; 3] = [SC_MAXIMIZE, SC_SIZE, SC_MOVE];
#[expect(clippy::cast_possible_truncation, reason = "the size of an i32 is 4")]
const ATTRIBUTE_SIZE: u32 = size_of::<i32>() as u32;

/// Set only while `place` moves the window. The flyout has one UI thread;
/// the atomic merely avoids a mutable static.
static PLACING: AtomicBool = AtomicBool::new(false);

/// Handles the frame messages of the flyout window. Returns the message
/// result when handled. This needs no window state, so it also applies to
/// messages sent during creation.
pub(super) fn message(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> Option<isize> {
    let placing = PLACING.load(Ordering::Relaxed);
    match message {
        WM_NCCALCSIZE => Some(0),
        WM_NCHITTEST => Some(HIT_CLIENT),
        WM_SYSCOMMAND
            if REFUSED_COMMANDS
                .iter()
                .any(|command| *command as usize == wparam & 0xfff0) =>
        {
            Some(0)
        }
        // Minimizing must park the window off screen (and restoring bring it
        // back), or a minimized flyout stays drawn where it was.
        WM_WINDOWPOSCHANGING if !placing && lparam != 0 && !parked(hwnd) => {
            // SAFETY: For this message Windows passes a writable WINDOWPOS
            // that remains valid for the duration of the call.
            unsafe { (*(lparam as *mut WINDOWPOS)).flags |= SWP_NOMOVE | SWP_NOSIZE };
            None
        }
        WM_GETMINMAXINFO if !placing && lparam != 0 && !parked(hwnd) => {
            let mut bounds = RECT::default();
            // SAFETY: hwnd is the live window receiving this message.
            let read = unsafe { GetWindowRect(hwnd, &raw mut bounds) } != 0;
            let size = POINT {
                x: bounds.right - bounds.left,
                y: bounds.bottom - bounds.top,
            };
            // During creation the window has no size yet; keep the defaults.
            if read && size.x > 0 && size.y > 0 {
                // SAFETY: For this message Windows passes a writable
                // MINMAXINFO that remains valid for the duration of the call.
                let limits = unsafe { &mut *(lparam as *mut MINMAXINFO) };
                limits.ptMaxSize = size;
                limits.ptMinTrackSize = size;
                limits.ptMaxTrackSize = size;
                return Some(0);
            }
            None
        }
        WM_WINDOWPOSCHANGED => {
            // SAFETY: hwnd is the live window receiving this message.
            if unsafe { IsZoomed(hwnd) != 0 } {
                // Undo the state change after the system finishes it.
                // SAFETY: Posting a scalar message to this thread's window.
                unsafe { PostMessageW(hwnd, RESTORE_MESSAGE, 0, 0) };
            }
            None
        }
        RESTORE_MESSAGE => {
            // SAFETY: hwnd is live; this restores without activating it.
            unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            Some(0)
        }
        _ => None,
    }
}

/// Windows parks minimized windows at this coordinate.
const PARKED: i32 = -32000;

/// Whether the window is minimized or still at the parked position while
/// the system restores it.
fn parked(hwnd: HWND) -> bool {
    let mut bounds = RECT::default();
    // SAFETY: hwnd is the live window receiving the message; bounds is a local.
    unsafe {
        IsIconic(hwnd) != 0 || (GetWindowRect(hwnd, &raw mut bounds) != 0 && bounds.left <= PARKED)
    }
}

/// Recalculates the frame so `message` removes it. Returns `false` on failure.
pub(super) fn apply(hwnd: HWND) -> bool {
    // SAFETY: The caller supplies a live window owned by this thread; the
    // flags change neither position, size, z-order nor activation.
    unsafe {
        SetWindowPos(
            hwnd,
            ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        ) != 0
    }
}

/// Asks DWM for the Windows 11 flyout frame: non-client rendering, rounded
/// corners and a frame extended over the whole client area. With the
/// non-client area removed, DWM draws the shadow only for a window whose
/// frame reaches into the client area. Returns `false` if the frame could
/// not be extended; rounding is best effort on builds without it.
pub(super) fn decorate(hwnd: HWND) -> bool {
    let rendering = DWMNCRP_ENABLED;
    let corner = DWMWCP_ROUND;
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    // SAFETY: The caller supplies a live window owned by this thread; each
    // attribute receives its documented four-byte value, and `margins`
    // remains valid during the call.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_POLICY as u32,
            (&raw const rendering).cast(),
            ATTRIBUTE_SIZE,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&raw const corner).cast(),
            ATTRIBUTE_SIZE,
        );
        DwmExtendFrameIntoClientArea(hwnd, &raw const margins) >= 0
    }
}

/// Moves and sizes the flyout. This is the only way its geometry changes.
/// Returns `false` on failure.
pub(super) fn place(hwnd: HWND, left: i32, top: i32, width: i32, height: i32) -> bool {
    // Placement can nest, for example through a DPI change it causes.
    let previous = PLACING.swap(true, Ordering::Relaxed);
    // SAFETY: The caller supplies a live window owned by this thread; the
    // flags preserve activation and z-order.
    let placed = unsafe {
        SetWindowPos(
            hwnd,
            ptr::null_mut(),
            left,
            top,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        )
    } != 0;
    PLACING.store(previous, Ordering::Relaxed);
    placed
}

/// Sets the normal bounds before restoring a minimized flyout.
pub(super) fn prepare_restore(hwnd: HWND, target: RECT) -> bool {
    let monitor = unsafe {
        MonitorFromPoint(
            POINT {
                x: target.left,
                y: target.top,
            },
            MONITOR_DEFAULTTONEAREST,
        )
    };
    let (Ok(monitor_size), Ok(placement_size)) = (
        u32::try_from(size_of::<MONITORINFO>()),
        u32::try_from(size_of::<WINDOWPLACEMENT>()),
    ) else {
        return false;
    };
    let mut info = MONITORINFO {
        cbSize: monitor_size,
        ..MONITORINFO::default()
    };
    let mut placement = WINDOWPLACEMENT {
        length: placement_size,
        ..WINDOWPLACEMENT::default()
    };
    // SAFETY: The monitor and window are live, and both structures have the
    // required sizes and remain writable through the calls.
    if monitor.is_null()
        || unsafe { GetMonitorInfoW(monitor, &raw mut info) } == 0
        || unsafe { GetWindowPlacement(hwnd, &raw mut placement) } == 0
    {
        return false;
    }
    let x = info.rcWork.left - info.rcMonitor.left;
    let y = info.rcWork.top - info.rcMonitor.top;
    placement.rcNormalPosition = RECT {
        left: target.left - x,
        top: target.top - y,
        right: target.right - x,
        bottom: target.bottom - y,
    };
    let previous = PLACING.swap(true, Ordering::Relaxed);
    // SAFETY: The initialized placement belongs to this thread's live window.
    let placed = unsafe { SetWindowPlacement(hwnd, &raw const placement) } != 0;
    PLACING.store(previous, Ordering::Relaxed);
    placed
}

pub(super) fn restore(hwnd: HWND) -> bool {
    let previous = PLACING.swap(true, Ordering::Relaxed);
    // SAFETY: The caller owns this live window on its UI thread.
    unsafe { ShowWindow(hwnd, SW_RESTORE) };
    PLACING.store(previous, Ordering::Relaxed);
    unsafe { IsIconic(hwnd) == 0 }
}
