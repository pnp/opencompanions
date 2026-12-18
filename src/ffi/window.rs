#![allow(unsafe_code)]

use alloc::boxed::Box;
use alloc::vec::Vec;
use companion::geometry::{self, Point};
use companion::motion::{FRAME_MS, Wheel};
use core::mem::size_of;
use core::ptr::{self, NonNull};
use windows_sys::Win32::Foundation::{GetLastError, HINSTANCE, HWND, POINT, RECT, SetLastError};
use windows_sys::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
#[cfg(debug_assertions)]
use windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODA_SELECT, ODT_BUTTON, WM_MOUSELEAVE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GWL_EXSTYLE, GWLP_USERDATA, GetClientRect, GetMessageW, GetWindowLongPtrW, IDC_ARROW,
    IsDialogMessageW, IsIconic, IsWindowVisible, KillTimer, LoadCursorW, LoadIconW, MB_ICONERROR,
    MB_OK, MSG, MessageBoxA, PostMessageW, PostQuitMessage, RegisterClassExW, SC_MINIMIZE,
    SC_RESTORE, SW_MINIMIZE, SW_SHOWNORMAL, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
    ShowWindow, TranslateMessage, UnregisterClassW, WA_INACTIVE, WM_ACTIVATE, WM_CLOSE, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_DRAWITEM, WM_DWMCOMPOSITIONCHANGED, WM_ERASEBKGND,
    WM_KEYDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT, WM_SETTINGCHANGE, WM_SIZE,
    WM_SYSCOLORCHANGE, WM_SYSCOMMAND, WM_THEMECHANGED, WM_TIMER, WNDCLASSEXW,
};
use windows_sys::Win32::{
    Graphics::{Dwm::DwmFlush, Gdi::HDC},
    UI::Input::KeyboardAndMouse::{GetFocus, SetFocus},
    UI::WindowsAndMessaging::{
        GetDlgCtrlID, IDOK, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC,
        WM_NOTIFY,
    },
};

use crate::com::{self, Renderer};

use super::app::{Active, Input, Module};
use super::render_slot::{PaintResources, RenderSlot, Restore, take_for_paint};
use super::{chrome, frame, motion, platform};

#[path = "window_appearance.rs"]
mod appearance;
#[path = "window_placement.rs"]
mod placement;
#[path = "window_role.rs"]
mod role;

pub use role::App;
pub(super) use role::class_name_for;

use appearance::configure_material;
pub(super) use appearance::{Theme, color_from_colorref, read_theme};
use placement::{
    Arrival, begin_entrance, current_cursor, first_frame, placement, position, rect_from_windows,
    step_entrance,
};

#[cfg(test)]
window_test_support!();

pub(super) const ACTIVATE_MESSAGE: u32 = 0x8051;
const REOPEN_MESSAGE: u32 = 0x8052;
const ESCAPE_KEY: usize = 0x1b;
#[expect(
    clippy::cast_possible_truncation,
    reason = "DWM attribute values here are always four-byte integers"
)]
const DWM_ATTRIBUTE_SIZE: u32 = size_of::<i32>() as u32;

#[derive(Clone, Copy, Debug)]
pub enum Error {
    Dpi,
    Monitor,
    WindowClass,
    Window,
    WindowState,
    Placement,
    Theme,
    Paint,
    MessageLoop,
    Graphics(com::Error),
    App(<Active as Module>::Error),
}

/// This binary's app, declared by its root module.
const APP: App = crate::APP;
/// Whether this binary's app has a module; the others draw only their title.
const MODULE: bool = <Active as Module>::PRESENT;

/// Matches the builds that can select fixtures when no token is available.
pub(super) const fn fixture_capable() -> bool {
    cfg!(all(
        not(any(feature = "tester-token", feature = "broker-auth")),
        any(test, debug_assertions)
    ))
}

pub(super) const fn development_identity() -> bool {
    fixture_capable() || cfg!(feature = "native-preview")
}

pub(super) const fn class_name() -> *const u16 {
    class_name_for(APP, development_identity())
}

fn debug_message(message: *const u16) {
    // Diagnostics serve debugger sessions; release builds omit their text.
    #[cfg(debug_assertions)]
    // SAFETY: Callers supply only static, NUL-terminated UTF-16 literals.
    unsafe {
        OutputDebugStringW(message);
    }
    #[cfg(not(debug_assertions))]
    let _ = message;
}

struct WindowClass(HINSTANCE);

impl WindowClass {
    fn register() -> Result<Self, Error> {
        // SAFETY: A null module name requests the current executable module.
        let instance = unsafe { GetModuleHandleA(ptr::null()) };
        if instance.is_null() {
            return Err(Error::WindowClass);
        }
        // SAFETY: IDC_ARROW is a predefined shared cursor resource.
        let cursor = unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) };
        if cursor.is_null() {
            return Err(Error::WindowClass);
        }
        // SAFETY: Resource 1 is the executable's app icon; LoadIconW returns
        // a shared handle that remains valid for the registered class.
        let icon = unsafe { LoadIconW(instance, ptr::without_provenance(1)) };
        if icon.is_null() {
            return Err(Error::WindowClass);
        }
        let class = WNDCLASSEXW {
            cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).map_err(|_| Error::WindowClass)?,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: icon,
            hCursor: cursor,
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name(),
            hIconSm: icon,
        };
        // SAFETY: `class` and its static strings are valid during registration;
        // the callback uses the exact Windows window-procedure ABI.
        if unsafe { RegisterClassExW(&raw const class) } == 0 {
            return Err(Error::WindowClass);
        }
        Ok(Self(instance))
    }
}

impl Drop for WindowClass {
    fn drop(&mut self) {
        // SAFETY: The class was registered by this process and its window is
        // dropped before this guard.
        if unsafe { UnregisterClassW(class_name(), self.0) } == 0 {
            debug_message(windows_sys::w!(
                "OpenCompanion: failed to unregister window class.\n"
            ));
        }
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "These independent flags track window, renderer and material state"
)]
struct State {
    cursor: Point,
    theme: Theme,
    mica: bool,
    renderer: RenderSlot<Renderer>,
    module: RenderSlot<Box<Active>>,
    deferred: Vec<(u32, usize, isize)>,
    activated: bool,
    ready: bool,
    minimized: bool,
    restart_on_activation: bool,
    destroyed: bool,
    recovering_target: bool,
    error: Option<Error>,
    /// The part of a wheel turn below one DIP (high-resolution wheels).
    wheel: Wheel,
    /// The entrance while it runs.
    entrance: Option<Arrival>,
    /// The canvas content's opacity (below 1 only while the entrance fades).
    opacity: f32,
    /// Whether the frame timer runs (only while something animates).
    timer: bool,
    #[cfg(debug_assertions)]
    first_frame_logged: bool,
    #[cfg(debug_assertions)]
    first_content_logged: bool,
}

struct Window {
    hwnd: HWND,
    state: NonNull<State>,
}

impl Window {
    fn create(class: &WindowClass, state: NonNull<State>, cursor: Point) -> Result<Self, Error> {
        // SAFETY: The class was registered in this process; all optional
        // handles and creation data are null, and creation occurs on the UI thread.
        let hwnd = unsafe {
            CreateWindowExW(
                frame::EX_STYLE,
                class_name(),
                APP.window_title(),
                frame::STYLE,
                cursor.x,
                cursor.y,
                1,
                1,
                ptr::null_mut(),
                ptr::null_mut(),
                class.0,
                ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(Error::Window);
        }
        let window = Self { hwnd, state };
        // SAFETY: The window is live and the stack state outlives it. Resetting
        // last error distinguishes a valid zero previous value from failure.
        let failed = unsafe {
            SetLastError(0);
            let previous = SetWindowLongPtrW(hwnd, GWLP_USERDATA, state.as_ptr() as isize);
            previous == 0 && GetLastError() != 0
        };
        if failed {
            return Err(Error::WindowState);
        }
        if !frame::apply(hwnd) {
            return Err(Error::Window);
        }
        Ok(window)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: The stack state is declared before this guard and outlives it.
        let destroyed = unsafe { self.state.as_ref().destroyed };
        if !destroyed {
            // SAFETY: This guard owns the live window on its creating UI thread.
            if unsafe { DestroyWindow(self.hwnd) } == 0 {
                debug_message(windows_sys::w!(
                    "OpenCompanion: failed to destroy window.\n"
                ));
            }
        }
    }
}

/// The control the module focuses first (its search field), or null.
fn initial_field(state: NonNull<State>) -> Result<HWND, Error> {
    let Some(module) = MODULE.then(|| take_module(state, false)).flatten() else {
        return Ok(ptr::null_mut());
    };
    let focus = Module::initial_focus(&*module);
    restore_module(state, module)?;
    Ok(focus)
}

/// Arms the frame timer unless it runs.
fn arm(hwnd: HWND, state: NonNull<State>) {
    // SAFETY: Copy value read on the sole UI thread.
    if unsafe { (*state.as_ptr()).timer } {
        return;
    }
    // SAFETY: hwnd is this thread's live window; no callback is used, so
    // the timer posts WM_TIMER with FRAME_TIMER.
    let armed = unsafe { SetTimer(hwnd, motion::FRAME_TIMER, FRAME_MS, None) } != 0;
    // SAFETY: Only this UI thread mutates the state.
    unsafe { (*state.as_ptr()).timer = armed };
}

/// One animation frame: the entrance and the view's animations. The timer
/// stops on the first frame with nothing left to move, so an idle window
/// has no timer and no wakeups.
fn tick(hwnd: HWND, state: NonNull<State>) -> Result<(), Error> {
    let now = motion::now();
    let entering = step_entrance(hwnd, state, now, false)?;
    let animating = if MODULE {
        match take_module(state, false) {
            Some(mut module) => {
                let result = Module::animate(&mut *module, now).map_err(Error::App);
                let restored = restore_module(state, module)?;
                let running = result?;
                finish(state, restored)?;
                running
            }
            // Busy (a reentrant call holds it): try again next frame.
            None => true,
        }
    } else {
        false
    };
    if !entering && !animating {
        // SAFETY: hwnd is this thread's window and owns FRAME_TIMER.
        unsafe {
            KillTimer(hwnd, motion::FRAME_TIMER);
            (*state.as_ptr()).timer = false;
        }
    }
    Ok(())
}

fn client_size(hwnd: HWND) -> Result<(u32, u32, u32), Error> {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: hwnd is live and `rect` is writable.
    if unsafe { GetClientRect(hwnd, &raw mut rect) } == 0 {
        return Err(Error::Window);
    }
    let width = rect.right.checked_sub(rect.left).ok_or(Error::Window)?;
    let height = rect.bottom.checked_sub(rect.top).ok_or(Error::Window)?;
    let dpi = platform::window_dpi(hwnd)?;
    Ok((
        u32::try_from(width).map_err(|_| Error::Window)?,
        u32::try_from(height).map_err(|_| Error::Window)?,
        dpi,
    ))
}

fn invalidate(hwnd: HWND) -> Result<(), Error> {
    // SAFETY: hwnd is live; a null rectangle invalidates its whole client area.
    if unsafe { InvalidateRect(hwnd, ptr::null(), 0) } == 0 {
        Err(Error::Paint)
    } else {
        Ok(())
    }
}

struct Paint {
    hwnd: HWND,
    information: PAINTSTRUCT,
}

impl Paint {
    fn begin(hwnd: HWND) -> Result<Self, Error> {
        let mut information = PAINTSTRUCT {
            hdc: ptr::null_mut(),
            fErase: 0,
            rcPaint: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            fRestore: 0,
            fIncUpdate: 0,
            rgbReserved: [0; 32],
        };
        // SAFETY: hwnd is live and the PAINTSTRUCT is writable.
        if unsafe { BeginPaint(hwnd, &raw mut information) }.is_null() {
            return Err(Error::Paint);
        }
        Ok(Self { hwnd, information })
    }
}

impl Drop for Paint {
    fn drop(&mut self) {
        // SAFETY: BeginPaint succeeded for this HWND and the same PAINTSTRUCT
        // remains live until this single matching EndPaint call.
        if unsafe { EndPaint(self.hwnd, &raw const self.information) } == 0 {
            debug_message(windows_sys::w!("OpenCompanion: EndPaint failed.\n"));
        }
    }
}

fn take_renderer(state: NonNull<State>, painting: bool) -> Option<Renderer> {
    // SAFETY: Only this UI thread accesses the state, and the slot operation
    // returns ownership without retaining a reference across external calls.
    unsafe { (*state.as_ptr()).renderer.take(painting) }
}

fn restore_renderer(state: NonNull<State>, renderer: Renderer) -> Result<Option<bool>, Error> {
    // SAFETY: The slot operation cannot call external code; the renderer is
    // returned to its sole owner or returned to us for release.
    let restored = unsafe { (*state.as_ptr()).renderer.restore(renderer) };
    match restored {
        Restore::Ready(pending) => Ok(Some(pending)),
        Restore::Closed(renderer) => {
            drop(renderer);
            Ok(None)
        }
        Restore::Occupied(renderer) => {
            drop(renderer);
            Err(Error::Paint)
        }
    }
}

fn take_module(state: NonNull<State>, painting: bool) -> Option<Box<Active>> {
    // SAFETY: Only this UI thread touches the slot; ownership is transferred
    // before any window-manager or Direct2D call can reenter.
    unsafe { (*state.as_ptr()).module.take(painting) }
}

fn restore_module(
    state: NonNull<State>,
    module: Box<Active>,
) -> Result<Option<(bool, HWND)>, Error> {
    let parent = Module::parent_window(&*module);
    // SAFETY: The slot operation makes no external calls and returns ownership
    // to the UI thread, or to this function when the slot is closed.
    let restored = unsafe { (*state.as_ptr()).module.restore(module) };
    match restored {
        Restore::Ready(pending) => {
            // SAFETY: Ownership leaves the UI-thread state before posting.
            let deferred = unsafe { core::mem::take(&mut (*state.as_ptr()).deferred) };
            let mut failed = false;
            for (message, wparam, lparam) in deferred {
                // SAFETY: Private app messages retain their original owned payload;
                // posting after restoration does not reenter the borrowed module.
                if unsafe { PostMessageW(parent, message, wparam, lparam) } == 0 {
                    Active::discard(Input::Message {
                        message,
                        wparam,
                        lparam,
                    });
                    failed = true;
                }
            }
            if failed {
                Err(Error::MessageLoop)
            } else {
                Ok(Some((pending, parent)))
            }
        }
        Restore::Closed(module) => {
            drop(module);
            Ok(None)
        }
        Restore::Occupied(module) => {
            drop(module);
            Err(Error::WindowState)
        }
    }
}

/// Redraws the module's children after an operation that left a redraw
/// pending, unless the window is gone.
fn finish(state: NonNull<State>, restored: Option<(bool, HWND)>) -> Result<(), Error> {
    if let Some((true, parent)) = restored {
        // SAFETY: The stack state outlives every window callback on this thread.
        if !unsafe { (*state.as_ptr()).destroyed } {
            Active::redraw_all(parent, false).map_err(Error::App)?;
        }
    }
    Ok(())
}

/// Routes one input to the module, if this app has one and it is available.
#[inline(never)]
fn with_module(state: NonNull<State>, input: Input) -> Result<(), Error> {
    if !MODULE {
        return Ok(());
    }
    let Some(mut module) = take_module(state, false) else {
        // Only private app messages can outlive synchronous dispatch. In
        // particular, WM_NOTIFY's borrowed pointer must never be retained.
        match input {
            Input::Message { message, wparam, lparam }
                // SAFETY: This UI thread alone accesses the stack-owned state.
                if message >= 0x8000 && !unsafe { (*state.as_ptr()).destroyed } =>
            {
                // SAFETY: No state borrow crosses an external call.
                unsafe { (*state.as_ptr()).deferred.push((message, wparam, lparam)) };
            }
            _ => Active::discard(input),
        }
        return Ok(());
    };
    let result = Module::handle(&mut *module, input).map_err(Error::App);
    run_module_result(state, module, result)
}

fn run_module_result(
    state: NonNull<State>,
    mut module: Box<Active>,
    result: Result<(), Error>,
) -> Result<(), Error> {
    let popup = Module::take_popup(&mut *module);
    let animating = Module::animating(&*module);
    let parent = Module::parent_window(&*module);
    let restored = restore_module(state, module)?;
    result?;
    finish(state, restored)?;
    // SAFETY: The stack state outlives every window callback on this thread.
    if animating
        && !unsafe { (*state.as_ptr()).destroyed }
        && unsafe { IsWindowVisible(parent) } != 0
        && unsafe { IsIconic(parent) } == 0
    {
        arm(parent, state);
    }
    // SAFETY: The stack state survives the window and every callback.
    if let Some(popup) = popup.filter(|_| !unsafe { (*state.as_ptr()).destroyed }) {
        // Nested native loops must permit painting, accessibility and completions.
        let chosen = popup.show(parent);
        #[cfg(any(feature = "calendar", feature = "files", feature = "people"))]
        let chosen = chosen?;
        // SAFETY: The stack state survives the window and every callback.
        if unsafe { (*state.as_ptr()).destroyed } {
            return Ok(());
        }
        let mut module = take_module(state, false).ok_or(Error::WindowState)?;
        let result = Module::popup_result(&mut *module, popup, chosen).map_err(Error::App);
        return run_module_result(state, module, result);
    }
    Ok(())
}

/// Clears a non-empty search. Returns whether Escape was consumed.
fn clear_search(state: NonNull<State>) -> Result<bool, Error> {
    if !MODULE {
        return Ok(false);
    }
    let Some(mut module) = take_module(state, false) else {
        return Ok(false);
    };
    let result = Module::clear_search(&mut *module).map_err(Error::App);
    let restored = restore_module(state, module)?;
    let cleared = result?;
    finish(state, restored)?;
    Ok(cleared)
}

fn paint(hwnd: HWND, state: NonNull<State>) -> Result<(), Error> {
    let paint = Paint::begin(hwnd)?;
    // SAFETY: Both slots belong to this UI thread; taking them does not call
    // external code or retain references into the state.
    let resources = unsafe {
        let state = &mut *state.as_ptr();
        take_for_paint(&mut state.renderer, MODULE.then_some(&mut state.module))
    };
    let (mut renderer, module) = match resources {
        PaintResources::Ready(renderer, module) => (renderer, module),
        PaintResources::RendererBusy => return Ok(()),
        PaintResources::ModuleBusy(renderer) => {
            // Keep the existing frame while a modal menu owns the module.
            // Its restoration schedules the deferred redraw.
            restore_renderer(state, renderer)?;
            return Ok(());
        }
    };
    first_frame(state);
    // SAFETY: These Copy values are read on the sole UI thread; the renderer
    // is owned locally while Direct2D may dispatch reentrant window messages.
    let (theme, mica, opacity) = unsafe {
        (
            (*state.as_ptr()).theme,
            (*state.as_ptr()).mica,
            (*state.as_ptr()).opacity,
        )
    };
    // Over Acrylic the canvas clears to the tinted surface, so the backdrop
    // reads as frosted glass; the apps then skip their opaque surface fill.
    let background = if mica {
        let mut material = super::palette::material(theme);
        if APP == App::Ask {
            material.alpha = 0.62;
        }
        material
    } else {
        theme.background
    };
    let drawn = (|| {
        let (width, height, dpi) = client_size(hwnd)?;
        renderer
            .resize(width, height, dpi)
            .map_err(Error::Graphics)?;
        // SAFETY: The state outlives the window and is read on its UI thread.
        if unsafe { (*state.as_ptr()).destroyed } {
            return Ok(false);
        }
        renderer
            .paint(background, |canvas| {
                // The entrance fades the content in over the backdrop.
                canvas.set_opacity(opacity);
                if let Some(module) = &module {
                    Module::paint(&**module, canvas, theme, mica);
                }
                if !MODULE {
                    canvas.text(
                        APP.title(),
                        [20, 12, 400, 44],
                        com::TextStyle::Title,
                        com::Align::Leading,
                        &theme.foreground,
                    );
                }
            })
            .map_err(Error::Graphics)
    })();
    #[cfg(debug_assertions)]
    let content = module
        .as_ref()
        .is_some_and(|module| Module::has_content(&**module));
    let pending = restore_renderer(state, renderer)?;
    let module_pending = match module {
        Some(module) => restore_module(state, module)?.is_some_and(|(pending, _)| pending),
        None => false,
    };
    drop(paint);
    let Some(pending) = pending else {
        return Ok(());
    };
    // SAFETY: EndPaint may have dispatched a destroy message; the stack state
    // still outlives this callback even if its window no longer exists.
    if unsafe { (*state.as_ptr()).destroyed } {
        return Ok(());
    }
    if !drawn? {
        // SAFETY: Only this UI thread mutates the live state.
        let recovering = unsafe { &mut (*state.as_ptr()).recovering_target };
        if *recovering {
            return Err(Error::Graphics(com::Error::Draw));
        }
        *recovering = true;
        return invalidate(hwnd);
    }
    // SAFETY: Only this UI thread mutates the live state.
    unsafe { (*state.as_ptr()).recovering_target = false };
    #[cfg(debug_assertions)]
    {
        // SAFETY: Only this UI thread mutates the live state; the two
        // borrows are of distinct fields.
        let (frame, shown) = unsafe {
            (
                &mut (*state.as_ptr()).first_frame_logged,
                &mut (*state.as_ptr()).first_content_logged,
            )
        };
        let (frame_now, content_now) = (!*frame, content && !*shown);
        if frame_now || content_now {
            *frame = true;
            *shown |= content;
            super::timing::mark(frame_now, content_now);
        }
    }
    if pending || module_pending {
        invalidate(hwnd)?;
    }
    Ok(())
}

fn refresh_theme(hwnd: HWND, state: NonNull<State>) -> Result<(), Error> {
    let theme = read_theme()?;
    let mica = configure_material(hwnd, theme);
    // SAFETY: Only this UI thread mutates the stack state, and no state
    // reference is held while DWM or window-manager calls may reenter.
    unsafe {
        (*state.as_ptr()).theme = theme;
        (*state.as_ptr()).mica = mica;
    }
    invalidate(hwnd)?;
    with_module(state, Input::Invalidate)
}

fn resize_renderer(hwnd: HWND, state: NonNull<State>) -> Result<(), Error> {
    let (width, height, dpi) = client_size(hwnd)?;
    let Some(mut renderer) = take_renderer(state, false) else {
        return Ok(());
    };
    let result = renderer.resize(width, height, dpi).map_err(Error::Graphics);
    let Some(pending) = restore_renderer(state, renderer)? else {
        return Ok(());
    };
    result?;
    if pending {
        invalidate(hwnd)?;
    }
    Ok(())
}

fn resize_module(hwnd: HWND, state: NonNull<State>) -> Result<(), Error> {
    let (width, height, dpi) = client_size(hwnd)?;
    with_module(state, Input::Layout(width, height, dpi))
}

/// Applies the rectangle `WM_DPICHANGED` suggests before re-anchoring, so
/// the window takes the new monitor's scale without bouncing between
/// monitors (R06). An unusable suggestion is ignored.
fn apply_suggested(hwnd: HWND, lparam: isize) -> Result<(), Error> {
    let rect = lparam as *const RECT;
    if rect.is_null() {
        return Ok(());
    }
    // SAFETY: For WM_DPICHANGED, lparam points to a RECT that is valid for
    // the duration of the message; it is copied before any other call.
    let rect = rect_from_windows(unsafe { *rect });
    let Some((origin, size)) = geometry::suggested(rect) else {
        return Ok(());
    };
    if frame::place(hwnd, origin.x, origin.y, size.width, size.height) {
        Ok(())
    } else {
        Err(Error::Placement)
    }
}

fn reposition(hwnd: HWND, state: NonNull<State>) -> Result<(), Error> {
    // A display or DPI change ends a running entrance at once.
    step_entrance(hwnd, state, 0, true)?;
    // SAFETY: These Copy values are read on the sole UI thread; no reference
    // into the state is retained across SetWindowPos.
    let cursor = unsafe { (*state.as_ptr()).cursor };
    position(hwnd, cursor)
}

fn dismiss_window(hwnd: HWND, state: NonNull<State>) -> Result<(), Error> {
    // SAFETY: The UI thread owns this state. Guard against activation messages
    // reentering dismissal while the entrance finishes or Windows minimizes.
    if unsafe { (*state.as_ptr()).minimized } {
        return Ok(());
    }
    // SAFETY: As above; only this UI thread mutates the state.
    unsafe { (*state.as_ptr()).activated = false };
    // SAFETY: This pure query cannot dispatch messages or retain the UI borrow.
    // A temporarily borrowed Ask module is conservatively kept alive.
    let retain = unsafe {
        (*state.as_ptr())
            .module
            .get()
            .map_or(APP == App::Ask, |module| module.retain_on_dismiss())
    };
    if !retain && super::taskbar_pin::quits_on_dismiss() {
        // A taskbar pin relaunches the app, so a pinned companion quits.
        // SAFETY: hwnd is this thread's live window.
        if unsafe { DestroyWindow(hwnd) } == 0 {
            return Err(Error::Window);
        }
        return Ok(());
    }
    // SAFETY: As above.
    unsafe { (*state.as_ptr()).minimized = true };
    step_entrance(hwnd, state, 0, true)?;
    // SAFETY: Entrance completion may reenter layout and arm the frame timer.
    unsafe {
        (*state.as_ptr()).timer = false;
        KillTimer(hwnd, motion::FRAME_TIMER);
    }
    Active::suspend(hwnd);
    // SAFETY: Minimize rather than hide so the app retains its taskbar button.
    unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
    if unsafe { IsIconic(hwnd) } == 0 {
        return Err(Error::Window);
    }
    Ok(())
}

fn reopen_window(hwnd: HWND, state: NonNull<State>) -> Result<(), Error> {
    #[cfg(feature = "broker-auth")]
    let recover = unsafe { (*state.as_ptr()).restart_on_activation }
        || !super::token::broker_connected()
        || !super::token::broker_usable();
    #[cfg(feature = "broker-auth")]
    {
        if recover {
            match super::broker_auth::handoff() {
                Ok(true) => {
                    // The replacement helper will wait for this instance's mutex.
                    unsafe { (*state.as_ptr()).activated = false };
                    if unsafe { DestroyWindow(hwnd) } == 0 {
                        return Err(Error::Window);
                    }
                    return Ok(());
                }
                Ok(false) => {}
                Err(()) => super::broker_auth::show_error(),
            }
        }
    }
    // SAFETY: The live window is owned by this UI thread.
    let hidden = unsafe { (*state.as_ptr()).minimized };
    if hidden {
        let cursor = current_cursor();
        let (target, _, _) = placement(hwnd, cursor)?;
        if !frame::prepare_restore(
            hwnd,
            RECT {
                left: target.left,
                top: target.top,
                right: target.right,
                bottom: target.bottom,
            },
        ) {
            return Err(Error::Placement);
        }
        // SAFETY: Only this UI thread mutates the state.
        unsafe {
            (*state.as_ptr()).cursor = cursor;
            (*state.as_ptr()).minimized = false;
        }
        if !frame::restore(hwnd) {
            return Err(Error::Window);
        }
        position(hwnd, cursor)?;
        begin_entrance(hwnd, state, initial_field(state)?)?;
    }
    // Windows may refuse foreground rights if the user switched apps while
    // the reopen message was queued; that must not close the resident app.
    if unsafe { SetForegroundWindow(hwnd) } != 0 {
        let focus = initial_field(state)?;
        if !focus.is_null() {
            // SAFETY: The initial field is a live child of this window.
            unsafe { SetFocus(focus) };
        }
    }
    if hidden && MODULE {
        let Some(mut module) = take_module(state, false) else {
            return Err(Error::WindowState);
        };
        let result = Module::reopen(&mut *module).map_err(Error::App);
        let restored = restore_module(state, module)?;
        result?;
        finish(state, restored)?;
    }
    Ok(())
}

fn fail_and_close(hwnd: HWND, state: NonNull<State>, error: Error) {
    // SAFETY: Reentrant calls may already have destroyed the window while the
    // stack state remains live.
    if unsafe { (*state.as_ptr()).destroyed } {
        return;
    }
    // SAFETY: The state belongs to this UI thread and remains alive until the
    // message loop finishes.
    unsafe {
        (*state.as_ptr()).error = Some(error);
        (*state.as_ptr()).activated = false;
    }
    // SAFETY: hwnd is this thread's live window; destruction can reenter the
    // window procedure, so no reference into state is held across this call.
    if unsafe { DestroyWindow(hwnd) } == 0 {
        // SAFETY: Posting quit to the current thread requires no pointers.
        unsafe { PostQuitMessage(1) };
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "Win32 messages are dispatched together in the window callback"
)]
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if let Some(result) = frame::message(hwnd, message, wparam, lparam) {
        return result;
    }
    // SAFETY: The window procedure receives a live HWND from Windows.
    let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut State;
    let Some(state) = NonNull::new(state) else {
        // SAFETY: Messages received before userdata is installed are delegated
        // to the documented default procedure unchanged.
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };

    // SAFETY: The state remains alive until the window guard is dropped.
    if message != WM_NCDESTROY && unsafe { (*state.as_ptr()).destroyed } {
        // SAFETY: Messages after destruction are passed unchanged to Windows.
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }

    let result = match message {
        ACTIVATE_MESSAGE => {
            // SAFETY: This scalar flag is owned by the UI thread.
            if !unsafe { (*state.as_ptr()).ready } {
                return 0;
            }
            #[cfg(feature = "broker-auth")]
            let disconnected = !super::token::broker_connected() || !super::token::broker_usable();
            #[cfg(not(feature = "broker-auth"))]
            let disconnected = false;
            if unsafe { (*state.as_ptr()).restart_on_activation } || disconnected {
                // A failed helper cannot renew in this process. Let the
                // activating launcher acquire a fresh token through WAM.
                unsafe { (*state.as_ptr()).activated = false };
                if unsafe { DestroyWindow(hwnd) } == 0 {
                    return 0;
                }
                return 2;
            }
            // Queue activation so it cannot reenter an in-progress module call.
            return isize::from(unsafe { PostMessageW(hwnd, REOPEN_MESSAGE, 0, 0) } != 0);
        }
        REOPEN_MESSAGE => reopen_window(hwnd, state),
        chrome::QUIT_MESSAGE | WM_CLOSE => {
            // SAFETY: The UI thread owns this live window.
            unsafe { (*state.as_ptr()).activated = false };
            if unsafe { DestroyWindow(hwnd) } == 0 {
                Err(Error::Window)
            } else {
                Ok(())
            }
        }
        // The canvas paints the whole client area; proxies draw nothing.
        WM_ERASEBKGND => return 1,
        WM_DRAWITEM => {
            let item = lparam as *const DRAWITEMSTRUCT;
            // SAFETY: For WM_DRAWITEM, lparam is null or points to the
            // sender's DRAWITEMSTRUCT, valid while the message is handled.
            let toggled = !item.is_null()
                && unsafe { (*item).CtlType == ODT_BUTTON && (*item).itemAction & ODA_SELECT != 0 };
            if toggled {
                // A button was pressed or released: the canvas draws its
                // pressed state (motion::pressed).
                if let Err(error) = invalidate(hwnd) {
                    fail_and_close(hwnd, state, error);
                }
            }
            return 1;
        }
        WM_PAINT => paint(hwnd, state),
        WM_TIMER if wparam == super::taskbar_pin::TIMER => {
            super::taskbar_pin::poll(hwnd);
            Ok(())
        }
        WM_TIMER if wparam == super::taskbar_pin::setup::TIMER => {
            super::taskbar_pin::setup::poll(hwnd);
            Ok(())
        }
        WM_TIMER if unsafe { IsIconic(hwnd) } != 0 && wparam != 0x50 => {
            // A finishing worker can arm a timer after the window was hidden.
            unsafe { KillTimer(hwnd, wparam) };
            Ok(())
        }
        WM_TIMER if wparam == motion::FRAME_TIMER => tick(hwnd, state),
        WM_SIZE => resize_renderer(hwnd, state).and_then(|()| resize_module(hwnd, state)),
        WM_DPICHANGED => apply_suggested(hwnd, lparam)
            .and_then(|()| reposition(hwnd, state))
            .and_then(|()| resize_renderer(hwnd, state))
            .and_then(|()| resize_module(hwnd, state)),
        WM_DISPLAYCHANGE => reposition(hwnd, state)
            .and_then(|()| resize_renderer(hwnd, state))
            .and_then(|()| resize_module(hwnd, state)),
        WM_SETTINGCHANGE => refresh_theme(hwnd, state)
            .and_then(|()| reposition(hwnd, state))
            .and_then(|()| resize_module(hwnd, state)),
        WM_THEMECHANGED | WM_SYSCOLORCHANGE | WM_DWMCOMPOSITIONCHANGED => {
            refresh_theme(hwnd, state)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORBTN | WM_CTLCOLORSTATIC if MODULE => {
            // SAFETY: Theme is Copy and only the owning UI thread mutates it.
            let theme = unsafe { (*state.as_ptr()).theme };
            return match Active::control_color(message, wparam as HDC, theme) {
                Some(Ok(brush)) => brush,
                Some(Err(error)) => {
                    fail_and_close(hwnd, state, Error::App(error));
                    0
                }
                // SAFETY: Unhandled messages are passed unchanged to Windows.
                None => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
            };
        }
        WM_MOUSEWHEEL => {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_possible_wrap,
                reason = "The wheel delta is the signed high word of wparam"
            )]
            let delta = i32::from((wparam >> 16) as u16 as i16);
            // SAFETY: Only this UI thread mutates the state; no reference
            // is held across the module call.
            let dips = unsafe { (*state.as_ptr()).wheel.scroll(delta) };
            if dips == 0 {
                Ok(())
            } else {
                with_module(state, Input::Scroll(dips))
            }
        }
        WM_COMMAND if MODULE => {
            let mut id = wparam & 0xffff;
            let notification = u32::try_from((wparam >> 16) & 0xffff).unwrap_or(u32::MAX);
            let mut control = lparam as HWND;
            if id == IDOK as usize && control.is_null() {
                // Owner-drawn buttons are never default buttons, so the dialog
                // manager reports Enter as IDOK; route it to the focused control.
                // SAFETY: Both calls read this thread's focus window state.
                control = unsafe { GetFocus() };
                id = usize::try_from(unsafe { GetDlgCtrlID(control) }).unwrap_or(0);
            }
            with_module(
                state,
                Input::Command {
                    id,
                    notification,
                    control,
                },
            )
        }
        WM_NOTIFY if MODULE => with_module(
            state,
            Input::Notify(lparam as *const windows_sys::Win32::UI::Controls::NMHDR),
        ),
        _ if MODULE && Active::handles(message, wparam) => with_module(
            state,
            Input::Message {
                message,
                wparam,
                lparam,
            },
        ),
        WM_ACTIVATE => {
            if wparam & 0xffff == WA_INACTIVE as usize {
                // SAFETY: This UI thread owns state; no borrow crosses dismissal.
                if unsafe { (*state.as_ptr()).activated }
                    && !super::chrome::owned_popup(hwnd, lparam as HWND)
                {
                    dismiss_window(hwnd, state)
                } else {
                    Ok(())
                }
            } else {
                // SAFETY: Only this UI thread mutates the live state.
                unsafe { (*state.as_ptr()).activated = true };
                // The user may have pinned or unpinned since the last query.
                super::taskbar_pin::revalidate();
                super::taskbar_pin::setup::resume(hwnd);
                if unsafe { (*state.as_ptr()).minimized }
                    && unsafe { PostMessageW(hwnd, REOPEN_MESSAGE, 0, 0) } == 0
                {
                    Err(Error::MessageLoop)
                } else {
                    Ok(())
                }
            }
        }
        WM_SYSCOMMAND if (wparam & 0xfff0) == SC_MINIMIZE as usize => dismiss_window(hwnd, state),
        WM_SYSCOMMAND if (wparam & 0xfff0) == SC_RESTORE as usize => reopen_window(hwnd, state),
        WM_KEYDOWN if wparam == ESCAPE_KEY => dismiss_window(hwnd, state),
        WM_DESTROY => {
            // SAFETY: The UI thread owns state. Taking the renderer avoids
            // holding a state borrow while its COM references are released.
            let renderer = unsafe {
                (*state.as_ptr()).destroyed = true;
                (*state.as_ptr()).renderer.close()
            };
            // SAFETY: As above; the module's child windows are destroyed
            // before the renderer they draw with is released.
            drop(unsafe { (*state.as_ptr()).module.close() });
            // SAFETY: Move ownership out before releasing private message payloads.
            let deferred = unsafe { core::mem::take(&mut (*state.as_ptr()).deferred) };
            for (message, wparam, lparam) in deferred {
                Active::discard(Input::Message {
                    message,
                    wparam,
                    lparam,
                });
            }
            drop(renderer);
            // SAFETY: Posting quit to the current thread requires no pointers.
            unsafe { PostQuitMessage(0) };
            Ok(())
        }
        WM_NCDESTROY => {
            // SAFETY: The window is being destroyed; clear its non-owning state
            // pointer before the default final cleanup.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                return DefWindowProcW(hwnd, message, wparam, lparam);
            }
        }
        _ => {
            // SAFETY: Unhandled messages are passed unchanged to Windows.
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        }
    };
    if let Err(error) = result {
        fail_and_close(hwnd, state, error);
    }
    0
}

/// Runs this thread's queue until the window is destroyed.
fn message_loop(hwnd: HWND, state: NonNull<State>) -> Result<(), Error> {
    let mut message = MSG {
        hwnd: ptr::null_mut(),
        message: 0,
        wParam: 0,
        lParam: 0,
        time: 0,
        pt: POINT { x: 0, y: 0 },
    };
    loop {
        // SAFETY: `message` is writable; null HWND receives this thread's queue.
        let status = unsafe { GetMessageW(&raw mut message, ptr::null_mut(), 0, 0) };
        if status == -1 {
            return Err(Error::MessageLoop);
        }
        if status == 0 {
            break;
        }
        if MODULE && matches!(message.message, WM_MOUSEMOVE | WM_MOUSELEAVE) {
            let leave = message.message == WM_MOUSELEAVE;
            if let Err(error) = with_module(state, Input::Hover(message.hwnd, leave)) {
                // Close through the window so `run` reports the error after
                // the quit message, keeping the error dialog visible.
                fail_and_close(hwnd, state, error);
                continue;
            }
        }
        if message.message == WM_KEYDOWN && message.wParam == ESCAPE_KEY {
            // The first Escape clears a non-empty search; the next one closes.
            match clear_search(state) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => {
                    fail_and_close(hwnd, state, error);
                    continue;
                }
            }
            dismiss_window(hwnd, state)?;
            continue;
        }
        // SAFETY: IsDialogMessageW only inspects and dispatches this initialized
        // message to children of the live window on its owning thread.
        if MODULE && unsafe { IsDialogMessageW(hwnd, &raw mut message) } != 0 {
            continue;
        }
        // SAFETY: The message was initialized by GetMessageW and both calls
        // are performed on the thread that owns the queue.
        unsafe {
            TranslateMessage(&raw const message);
            DispatchMessageW(&raw const message);
        }
    }
    Ok(())
}

/// Runs the store's retention sweep for an app that reads no dataset yet. A
/// failure (another process holds the store for too long) is retried on the
/// next launch.
fn sweep_store() {
    if let (Ok(directory), Ok(now)) = (super::cache::default_directory(), super::time::utc_now()) {
        let _ = super::cache::retain(&directory, now, None, None);
    }
}

/// Single-threaded COM for the UI thread (accessibility annotations).
/// Uninitialized on drop when initialization succeeded.
struct Com(bool);

impl Com {
    fn new() -> Self {
        // SAFETY: Initializes COM for this thread with no reserved pointer.
        let status = unsafe {
            windows_sys::Win32::System::Com::CoInitializeEx(
                ptr::null(),
                windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
            )
        };
        Self(status >= 0)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: Balances the successful CoInitializeEx on this thread.
            unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
        }
    }
}

pub fn run() -> Result<(), Error> {
    super::taskbar_pin::identify();
    platform::set_dpi_awareness();
    let _com = Com::new();
    let cursor = current_cursor();
    let theme = read_theme()?;
    let class = WindowClass::register()?;
    let mut state = State {
        cursor,
        theme,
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
    let window = Window::create(&class, state_ptr, cursor)?;
    position(window.hwnd, cursor)?;
    let mica = configure_material(window.hwnd, theme);
    // SAFETY: The state pointer remains valid until after the window is gone.
    unsafe { (*state_ptr.as_ptr()).mica = mica };
    let (width, height, dpi) = client_size(window.hwnd)?;
    let renderer = Renderer::new(window.hwnd, dpi, width, height).map_err(Error::Graphics)?;
    let Some(pending) = restore_renderer(state_ptr, renderer)? else {
        // SAFETY: The state outlives the window and remains on the UI thread.
        return unsafe { (*state_ptr.as_ptr()).error }.map_or(Ok(()), Err);
    };
    if pending {
        invalidate(window.hwnd)?;
    }

    if !MODULE {
        // Calendar sweeps the store as it opens it; the other apps sweep here,
        // so data unused for seven days goes on the next launch of any app.
        sweep_store();
    }

    #[cfg(debug_assertions)]
    super::timing::stage(b"OpenCompanion window_created_ms=");
    if MODULE {
        let module = Box::new(Active::create(window.hwnd, width, height, dpi).map_err(Error::App)?);
        state.restart_on_activation = module.restart_on_activation();
        let Some((pending, parent)) = restore_module(state_ptr, module)? else {
            return Err(Error::WindowState);
        };
        if pending {
            Active::redraw_all(parent, false).map_err(Error::App)?;
        }
    }
    #[cfg(debug_assertions)]
    super::timing::stage(b"OpenCompanion view_ready_ms=");

    // The search field fades in with the canvas during the entrance.
    begin_entrance(window.hwnd, state_ptr, initial_field(state_ptr)?)?;
    // SAFETY: The window is fully initialized, owned by this UI thread, and
    // ShowWindow is called only after its renderer and state are installed.
    unsafe { ShowWindow(window.hwnd, SW_SHOWNORMAL) };
    if MODULE {
        let Some(module) = take_module(state_ptr, false) else {
            return Err(Error::WindowState);
        };
        let focus = Module::initial_focus(&*module);
        let Some(_) = restore_module(state_ptr, module)? else {
            return Err(Error::WindowState);
        };
        // SAFETY: The live focus control belongs to this UI thread.
        unsafe { SetFocus(focus) };
        // Paint cached text before refresh, while the module state is restored.
        Active::redraw_all(window.hwnd, true).map_err(Error::App)?;
        // SAFETY: DwmFlush takes no pointers; failure does not prevent startup.
        if unsafe { DwmFlush() } < 0 {
            debug_message(windows_sys::w!(
                "OpenCompanion: initial compositor flush unavailable.\n"
            ));
        }
        if !Active::start(window.hwnd) {
            return Err(Error::MessageLoop);
        }
    }
    // SAFETY: Initialization is complete and activation can now be queued.
    unsafe { (*state_ptr.as_ptr()).ready = true };
    super::taskbar_pin::refresh();
    super::taskbar_pin::setup::start(window.hwnd);
    message_loop(window.hwnd, state_ptr)?;
    // SAFETY: The state pointer remains valid until after the window is gone.
    if let Some(error) = unsafe { (*state_ptr.as_ptr()).error } {
        return Err(error);
    }
    Ok(())
}

pub fn show_error(error: Error) {
    let description = match error {
        Error::Dpi => c"Unable to configure per-monitor DPI.",
        Error::Monitor => c"Unable to read the monitor work area.",
        Error::WindowClass | Error::Window | Error::WindowState => {
            c"Unable to create the companion window."
        }
        Error::Placement => c"Unable to place the companion window.",
        Error::Theme => c"Unable to determine the Windows theme.",
        Error::Paint => c"Unable to paint the companion window.",
        Error::MessageLoop => c"The Windows message loop failed.",
        Error::App(error) => Active::describe(error),
        Error::Graphics(graphics) => match graphics {
            com::Error::Direct2D => c"Unable to initialize Direct2D.",
            com::Error::DirectWrite => c"Unable to initialize DirectWrite.",
            com::Error::TextFormat => c"Unable to initialize the text format.",
            com::Error::RenderTarget => c"Unable to create the Direct2D target.",
            com::Error::Brush => c"Unable to create the Direct2D text brush.",
            com::Error::Draw => c"Unable to draw the companion window.",
            com::Error::Resize => c"Unable to resize the Direct2D target.",
        },
    };
    // SAFETY: Both strings are static, NUL-terminated ASCII; a null owner
    // avoids referencing a window that may already have been destroyed.
    unsafe {
        MessageBoxA(
            ptr::null_mut(),
            description.as_ptr().cast(),
            c"OpenCompanion".as_ptr().cast(),
            MB_OK | MB_ICONERROR,
        )
    };
}
