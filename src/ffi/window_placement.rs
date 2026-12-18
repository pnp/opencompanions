use companion::geometry::{self, Edge, Point, Rect, Size};
use companion::motion::{ENTRANCE_DIPS, Entrance, FRAME_MS, entrance_offset};
use core::mem::size_of;
use core::ptr::{self, NonNull};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetCursorPos, GetLayeredWindowAttributes, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowRect, IsWindow, LWA_ALPHA, SM_CXSCREEN, SM_CYSCREEN,
    SetLayeredWindowAttributes, WS_EX_LAYERED,
};

use super::{
    APP, App, DWM_ATTRIBUTE_SIZE, Error, GWL_EXSTYLE, State, arm, frame, invalidate, motion,
    platform,
};

/// The launch anchor. Without a readable cursor (secure desktop or a
/// disconnected session) the primary screen's centre is used, which lies in
/// the work area and therefore selects the centred-above-taskbar placement.
pub(super) fn current_cursor() -> Point {
    let mut cursor = POINT { x: 0, y: 0 };
    // SAFETY: `cursor` is a valid writable POINT.
    if unsafe { GetCursorPos(&raw mut cursor) } != 0 {
        return Point {
            x: cursor.x,
            y: cursor.y,
        };
    }
    // SAFETY: GetSystemMetrics reads process-wide display metrics only.
    let (width, height) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    Point {
        x: width / 2,
        y: height / 2,
    }
}

pub(super) fn rect_from_windows(rect: RECT) -> Rect {
    Rect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

fn taskbar_edge(monitor: HMONITOR, bounds: Rect) -> Option<Edge> {
    let mut previous = ptr::null_mut();
    // SAFETY: The class names are static NUL-terminated strings. These calls
    // inspect Explorer window geometry only and do not modify those windows.
    let primary = unsafe { FindWindowW(windows_sys::w!("Shell_TrayWnd"), ptr::null()) };
    for primary_pass in [true, false] {
        loop {
            let hwnd = if primary_pass {
                primary
            } else {
                // SAFETY: A null parent searches top-level windows; `previous`
                // is either null or the preceding matching top-level HWND.
                unsafe {
                    FindWindowExW(
                        ptr::null_mut(),
                        previous,
                        windows_sys::w!("Shell_SecondaryTrayWnd"),
                        ptr::null(),
                    )
                }
            };
            if hwnd.is_null() {
                break;
            }
            let mut taskbar = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            // SAFETY: hwnd came from the window manager and `taskbar` is writable.
            let is_target = unsafe {
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) == monitor
                    && GetWindowRect(hwnd, &raw mut taskbar) != 0
            };
            if is_target {
                return geometry::taskbar_edge(bounds, rect_from_windows(taskbar));
            }
            if primary_pass {
                break;
            }
            previous = hwnd;
        }
    }
    None
}

fn scaled_dips(value: i32, dpi: u32) -> Result<i32, Error> {
    geometry::scale_dips(value, dpi).ok_or(Error::Dpi)
}

/// The flyout's place for `cursor` (5.5 anchoring), the edge it is placed
/// against, and the DPI of the window.
pub(super) fn placement(hwnd: HWND, cursor: Point) -> Result<(Rect, Edge, u32), Error> {
    let point = POINT {
        x: cursor.x,
        y: cursor.y,
    };
    // SAFETY: `point` is a value and the nearest-monitor policy returns the
    // monitor associated with this screen position when one is available.
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    if monitor.is_null() {
        return Err(Error::Monitor);
    }
    let mut information = MONITORINFO {
        cbSize: u32::try_from(size_of::<MONITORINFO>()).map_err(|_| Error::Monitor)?,
        rcMonitor: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        rcWork: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        dwFlags: 0,
    };
    // SAFETY: The monitor is live and the correctly sized output is writable.
    if unsafe { GetMonitorInfoW(monitor, &raw mut information) } == 0 {
        return Err(Error::Monitor);
    }
    let dpi = platform::window_dpi(hwnd)?;
    let monitor_bounds = rect_from_windows(information.rcMonitor);
    let work = rect_from_windows(information.rcWork);
    let app_size = APP.size();
    let taskbar = taskbar_edge(monitor, monitor_bounds);
    let requested = Size {
        width: scaled_dips(app_size.width, dpi)?,
        height: scaled_dips(app_size.height, dpi)?,
    };
    let gap = scaled_dips(geometry::TASKBAR_GAP_DIPS, dpi)?;
    let target = if APP == App::Ask {
        geometry::center(work, requested, gap)
    } else {
        geometry::place(cursor, monitor_bounds, work, taskbar, requested, gap)
    }
    .map_err(|_| Error::Placement)?;
    Ok((
        target,
        geometry::flyout_edge(monitor_bounds, work, taskbar),
        dpi,
    ))
}

pub(super) fn position(hwnd: HWND, cursor: Point) -> Result<(), Error> {
    let (target, _, _) = placement(hwnd, cursor)?;
    move_to(hwnd, target)
}

/// Moves the window to `target` (pixels) unless it is there already.
fn move_to(hwnd: HWND, target: Rect) -> Result<(), Error> {
    let mut current = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: hwnd is live and `current` is writable.
    if unsafe { GetWindowRect(hwnd, &raw mut current) } == 0 {
        return Err(Error::Window);
    }
    if rect_from_windows(current) == target {
        return Ok(());
    }
    let width = target
        .right
        .checked_sub(target.left)
        .ok_or(Error::Placement)?;
    let height = target
        .bottom
        .checked_sub(target.top)
        .ok_or(Error::Placement)?;
    // The frame refuses every other move or resize, including snapping.
    if !frame::place(hwnd, target.left, target.top, width, height) {
        return Err(Error::Placement);
    }
    Ok(())
}

/// The running entrance (docs/ux-spec.md, "Motion"). DWM gives a popup no
/// opacity without `WS_EX_LAYERED`, which would drop the system backdrop
/// and the rounded frame, so the window itself only slides (`SetWindowPos`,
/// the backdrop moves with it); the canvas content fades in through the
/// Direct2D brush opacity, and the opaque layered search field through its
/// own layered alpha.
#[derive(Clone, Copy)]
pub(super) struct Arrival {
    /// The timeline. It starts on the first frame tick after the first
    /// painted frame, when the UI thread is free (timer messages wait for
    /// an empty queue), so the entrance plays on screen however long the
    /// first frame and the work after it take.
    motion: Option<Entrance>,
    /// Whether the first frame was painted.
    painted: bool,
    /// When the window was placed at its starting offset (motion clock).
    prepared: u64,
    /// Where the window belongs: exactly the anchored place.
    target: Rect,
    /// The starting displacement in pixels, toward the taskbar edge.
    offset: (i32, i32),
    /// An opaque layered child (the search field) faded with the canvas,
    /// or null.
    field: HWND,
}

/// The child to fade with the canvas: only an opaque layered window (the
/// search field). The alpha-0 accessibility proxies are never touched.
fn fadeable(hwnd: HWND) -> HWND {
    if hwnd.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: hwnd is a live child of this thread; the outputs are locals.
    let opaque = unsafe {
        let layered =
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & isize::try_from(WS_EX_LAYERED).unwrap_or(0) != 0;
        let (mut alpha, mut flags) = (0_u8, 0_u32);
        layered
            && GetLayeredWindowAttributes(hwnd, ptr::null_mut(), &raw mut alpha, &raw mut flags)
                != 0
            && flags & LWA_ALPHA != 0
            && alpha == u8::MAX
    };
    if opaque { hwnd } else { ptr::null_mut() }
}

/// No first frame this long after the window was shown: the entrance is
/// skipped and the window goes to its place, so the timer cannot run on.
const FIRST_FRAME_WAIT_MS: u64 = 1000;

/// Prepares the entrance just before the window is shown: places it at its
/// starting offset and arms the frame timer; the first painted frame starts
/// the timeline. Without animations it does nothing and the window opens in
/// place, as before.
pub(super) fn begin_entrance(hwnd: HWND, state: NonNull<State>, field: HWND) -> Result<(), Error> {
    if !motion::enabled() {
        return Ok(());
    }
    // SAFETY: Copy value read on the sole UI thread.
    let cursor = unsafe { (*state.as_ptr()).cursor };
    let (target, edge, dpi) = placement(hwnd, cursor)?;
    let distance = scaled_dips(ENTRANCE_DIPS, dpi)?;
    // Our entrance replaces any window animation DWM would add, and the
    // exit stays instant. Best effort: a refusal leaves DWM's default.
    let disabled = 1_i32;
    // SAFETY: The HWND is live; the attribute takes a four-byte BOOL.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            (&raw const disabled).cast(),
            DWM_ATTRIBUTE_SIZE,
        )
    };
    // SAFETY: Only this UI thread mutates the state; no reference is held.
    unsafe {
        (*state.as_ptr()).entrance = Some(Arrival {
            motion: None,
            painted: false,
            prepared: motion::now(),
            target,
            offset: entrance_offset(edge, distance),
            field: fadeable(field),
        });
    }
    step_entrance(hwnd, state, motion::now(), false)?;
    arm(hwnd, state);
    Ok(())
}

/// Moves the entrance to `now`, or to its end when `finish`: the window's
/// offset, the content opacity and the search field's alpha. At the end
/// the window is exactly at its anchored place and fully opaque. Returns
/// whether it still runs.
pub(super) fn step_entrance(
    hwnd: HWND,
    state: NonNull<State>,
    now: u64,
    finish: bool,
) -> Result<bool, Error> {
    // SAFETY: Copy values read on the sole UI thread.
    let (arrival, shown) = unsafe { ((*state.as_ptr()).entrance, (*state.as_ptr()).opacity) };
    let Some(mut arrival) = arrival else {
        return Ok(false);
    };
    if arrival.motion.is_none() && arrival.painted {
        // One frame in: the first frame already showed that much.
        arrival.motion = Entrance::new(now.saturating_sub(u64::from(FRAME_MS)), true);
    }
    let (done, (dx, dy), opacity) = match arrival.motion {
        _ if finish => (true, (0, 0), 1.0),
        _ if now.saturating_sub(arrival.prepared) > FIRST_FRAME_WAIT_MS
            && arrival.motion.is_none_or(|entrance| entrance.done(now)) =>
        {
            (true, (0, 0), 1.0)
        }
        Some(entrance) if entrance.done(now) => (true, (0, 0), 1.0),
        Some(entrance) => (
            false,
            (
                entrance.offset(now, arrival.offset.0),
                entrance.offset(now, arrival.offset.1),
            ),
            entrance.opacity(now),
        ),
        // Waiting for the first frame: at the start, content transparent.
        None => (false, arrival.offset, 0.0),
    };
    // SAFETY: Only this UI thread mutates the state; no reference is held
    // across the window calls below.
    unsafe {
        (*state.as_ptr()).opacity = opacity;
        (*state.as_ptr()).entrance = (!done).then_some(arrival);
    }
    let target = arrival.target;
    move_to(
        hwnd,
        Rect {
            left: target.left + dx,
            top: target.top + dy,
            right: target.right + dx,
            bottom: target.bottom + dy,
        },
    )?;
    // SAFETY: IsWindow checks the field before it is changed; it is a
    // layered child of this thread that was opaque when the entrance began.
    unsafe {
        if !arrival.field.is_null() && IsWindow(arrival.field) != 0 {
            let alpha = u8::try_from(companion::motion::round(opacity * 255.0).clamp(0, 255))
                .unwrap_or(u8::MAX);
            SetLayeredWindowAttributes(arrival.field, 0, alpha, LWA_ALPHA);
        }
    }
    if opacity.to_bits() != shown.to_bits() {
        invalidate(hwnd)?;
    }
    Ok(!done)
}

/// Marks the first painted frame of the entrance and draws it one frame
/// in, so it already shows the content arriving; the next frame tick
/// starts the timeline from there.
pub(super) fn first_frame(state: NonNull<State>) {
    // SAFETY: Only this UI thread mutates the state; the reference ends
    // before any call that could reenter.
    let state = unsafe { &mut *state.as_ptr() };
    if let Some(arrival) = &mut state.entrance {
        if arrival.motion.is_none() && !arrival.painted {
            arrival.painted = true;
            state.opacity = Entrance::new(0, true)
                .map_or(1.0, |entrance| entrance.opacity(u64::from(FRAME_MS)));
        }
    }
}
