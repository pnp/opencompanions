#![allow(unsafe_code)]
//! Native widgets shared by every app's view and the shell: owned child
//! windows (invisible owner-drawn proxies, labels and the layered search
//! field), the UI font, DIP placement, control text encoding, redraw and the
//! control brushes. Moved out of the Calendar view so Files and People use
//! the same controls.

use alloc::vec::Vec;
use core::ptr;

use companion::geometry;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUNDSMALL, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    COLOR_WINDOW, COLOR_WINDOWTEXT, DC_BRUSH, GetStockObject, GetSysColor, HDC, NULL_BRUSH,
    RDW_ALLCHILDREN, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow, SetBkColor, SetDCBrushColor,
    SetTextColor, WindowFromDC,
};
#[cfg(debug_assertions)]
use windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringA;
use windows_sys::Win32::System::SystemServices::SS_OWNERDRAW;
use windows_sys::Win32::UI::Controls::{
    TTF_ABSOLUTE, TTF_TRACK, TTM_ADDTOOLW, TTM_SETMARGIN, TTM_SETMAXTIPWIDTH, TTM_SETTITLEW,
    TTM_TRACKACTIVATE, TTM_TRACKPOSITION, TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP, TTS_NOPREFIX,
    TTTOOLINFOW,
};
use windows_sys::Win32::UI::Shell::SetWindowSubclass;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_NOTIFY, BS_OWNERDRAW, CreateWindowExW, DestroyWindow, ES_AUTOHSCROLL, GetCursorPos,
    IsWindow, LWA_ALPHA, PostMessageW, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SendMessageW, SetLayeredWindowAttributes, SetWindowPos, SetWindowTextW,
    WS_CHILD, WS_EX_LAYERED, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WS_TABSTOP, WS_VISIBLE,
};

use super::palette::{palette, rgb};
use super::window::Theme;
#[cfg(any(
    feature = "calendar",
    feature = "files",
    feature = "people",
    feature = "ask"
))]
use crate::com::Image;
use crate::com::{Align, Canvas, Color, Rect, TextStyle};
#[cfg(any(
    feature = "calendar",
    feature = "files",
    feature = "people",
    feature = "ask"
))]
use alloc::string::String;

/// A widget operation failed: a window could not be created or placed, or a
/// control could not be drawn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    Window,
    Draw,
}

pub(super) const QUIT_MESSAGE: u32 = 0x8053;

pub(super) fn quit(parent: HWND) -> Result<(), Error> {
    // SAFETY: Posts a scalar message to the owning window's queue.
    if unsafe { PostMessageW(parent, QUIT_MESSAGE, 0, 0) } == 0 {
        Err(Error::Window)
    } else {
        Ok(())
    }
}

pub(super) fn diagnostic(text: *const u8) {
    // Diagnostics serve debugger sessions; release builds omit their text.
    #[cfg(debug_assertions)]
    // SAFETY: Callers supply only static NUL-terminated ASCII diagnostics.
    unsafe {
        OutputDebugStringA(text);
    }
    #[cfg(not(debug_assertions))]
    let _ = text;
}

pub(super) struct Child(pub(super) HWND);

impl Child {
    pub(super) fn create(
        parent: HWND,
        class: *const u16,
        text: &str,
        style: u32,
        id: usize,
        extended_style: u32,
    ) -> Result<Self, Error> {
        let text = name(text);
        // SAFETY: All strings are NUL-terminated, the parent is live, and the
        // integer menu value is a child-control identifier.
        let hwnd = unsafe {
            CreateWindowExW(
                extended_style,
                class,
                text.as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                1,
                1,
                parent,
                id as _,
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if hwnd.is_null() {
            Err(Error::Window)
        } else {
            Ok(Self(hwnd))
        }
    }

    /// Creates an owner-drawn button that paints nothing itself. The parent
    /// canvas draws its appearance; the native control supplies focus, input
    /// and UI Automation. `WS_EX_TRANSPARENT` keeps it inside the clip region
    /// of the `WS_CLIPCHILDREN` parent, so the canvas paints beneath it.
    pub(super) fn button(parent: HWND, text: &str, style: u32, id: usize) -> Result<Self, Error> {
        Self::create(
            parent,
            windows_sys::w!("BUTTON"),
            text,
            WS_TABSTOP | BS_OWNERDRAW as u32 | BS_NOTIFY as u32 | style,
            id,
            WS_EX_TRANSPARENT,
        )
    }

    /// Creates an owner-drawn static that exposes text without painting.
    pub(super) fn label(
        parent: HWND,
        text: &str,
        id: usize,
        extended_style: u32,
    ) -> Result<Self, Error> {
        Self::create(
            parent,
            windows_sys::w!("STATIC"),
            text,
            SS_OWNERDRAW,
            id,
            extended_style | WS_EX_TRANSPARENT,
        )
    }

    /// Creates the visible native search field. GDI draws with zero alpha,
    /// which the Acrylic client area would show as washed-out, near-invisible
    /// text; an opaque layered child gets its own surface instead.
    pub(super) fn search(parent: HWND, id: usize) -> Result<Self, Error> {
        let search = Self::create(
            parent,
            windows_sys::w!("EDIT"),
            "",
            WS_TABSTOP | ES_AUTOHSCROLL as u32,
            id,
            WS_EX_LAYERED,
        )?;
        // SAFETY: The edit is a live layered child owned by this UI thread.
        if unsafe { SetLayeredWindowAttributes(search.0, 0, 255, LWA_ALPHA) } == 0 {
            return Err(Error::Window);
        }
        Ok(search)
    }
}

/// Answers a proxy's `WM_PAINT` without drawing: `BeginPaint`/`EndPaint`
/// settle the update region and the internal paint flag. `ValidateRect`
/// alone left a layered child under a hidden parent receiving `WM_PAINT`
/// without end.
pub(super) fn paint_nothing(hwnd: HWND) {
    // SAFETY: PAINTSTRUCT is plain data; zero is a valid initial value.
    let mut information: windows_sys::Win32::Graphics::Gdi::PAINTSTRUCT =
        unsafe { core::mem::zeroed() };
    // SAFETY: Called from the window's own WM_PAINT on its thread, with a
    // writable PAINTSTRUCT; EndPaint pairs with a successful BeginPaint.
    unsafe {
        if !windows_sys::Win32::Graphics::Gdi::BeginPaint(hwnd, &raw mut information).is_null() {
            windows_sys::Win32::Graphics::Gdi::EndPaint(hwnd, &raw const information);
        }
    }
}

/// Makes an accessibility proxy (a layered child, `WS_EX_LAYERED`) fully
/// transparent: DWM composes none of it, client or non-client, so the
/// scroll bar a list view draws outside `WM_NCPAINT` (Windows 11 animates
/// it) never shows. UI Automation still sees the window, its bounds and its
/// scroll state; the canvas below draws everything.
pub(super) fn unpainted(hwnd: HWND) -> bool {
    // SAFETY: The caller passes a live layered child of this thread.
    unsafe { SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA) != 0 }
}

impl Drop for Child {
    // One out-of-line release: a constructor's error paths drop every child
    // created so far, and an inlined body there is repeated per path.
    #[inline(never)]
    fn drop(&mut self) {
        // SAFETY: IsWindow checks this child handle before a possible release.
        if unsafe { IsWindow(self.0) } != 0 {
            // SAFETY: The child belongs to this UI thread and this guard is its
            // only explicit owner; parent destruction also destroys children.
            if unsafe { DestroyWindow(self.0) } == 0 {
                diagnostic(
                    c"OpenCompanion: child window release failed."
                        .as_ptr()
                        .cast(),
                );
            }
        }
    }
}

/// A tracking tooltip shown at the pointer with the text the owner asks
/// for (Files: the quick actions' names, or why a row's link can't be
/// opened). The native tooltip is announced by UI Automation and follows
/// the system theme.
#[cfg_attr(not(feature = "files"), allow(dead_code, reason = "Files only"))]
pub(super) struct Tip {
    window: Child,
    tool: TTTOOLINFOW,
    shown: Option<String>,
    text: Vec<u16>,
}

#[cfg_attr(not(feature = "files"), allow(dead_code, reason = "Files only"))]
impl Tip {
    /// Never fails: without a tooltip window (creation refused) the
    /// accessible names and status messages still say the same.
    #[inline(never)]
    #[allow(clippy::cast_possible_truncation, reason = "A fixed struct size")]
    pub(super) fn new(owner: HWND) -> Self {
        // SAFETY: A fixed class name; the owner is live; a popup has no menu.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST,
                windows_sys::w!("tooltips_class32"),
                ptr::null(),
                WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP,
                0,
                0,
                0,
                0,
                owner,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        let tool = TTTOOLINFOW {
            cbSize: core::mem::size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_TRACK | TTF_ABSOLUTE,
            hwnd: owner,
            lpszText: windows_sys::w!(" ").cast_mut(),
            ..TTTOOLINFOW::default()
        };
        // SAFETY: The tool and its static text outlive the call. A null
        // window ignores the message.
        unsafe {
            SendMessageW(hwnd, TTM_ADDTOOLW, 0, (&raw const tool) as isize);
        }
        Self::style(hwnd, super::platform::window_dpi(owner).unwrap_or(96));
        Self {
            window: Child(hwnd),
            tool,
            shown: None,
            text: Vec::new(),
        }
    }

    /// A Fluent-like card: at most 260 DIPs wide, 10 by 8 DIP padding and
    /// small rounded corners (Windows 11; ignored elsewhere).
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        reason = "DPI-scaled DIPs and a fixed attribute size"
    )]
    fn style(hwnd: HWND, dpi: u32) {
        let at = |dips: u32| (dips * dpi / 96) as i32;
        let margin = RECT {
            left: at(10),
            top: at(8),
            right: at(10),
            bottom: at(8),
        };
        let corner = DWMWCP_ROUNDSMALL;
        // SAFETY: The margin and corner outlive the calls; a null window
        // ignores the messages and fails the attribute call harmlessly.
        unsafe {
            SendMessageW(hwnd, TTM_SETMAXTIPWIDTH, 0, at(260) as isize);
            SendMessageW(hwnd, TTM_SETMARGIN, 0, (&raw const margin) as isize);
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&raw const corner).cast(),
                core::mem::size_of_val(&corner) as u32,
            );
        }
    }

    /// Shows `(title, text)` below the pointer, or hides the tooltip
    /// (`None`). A non-empty title is drawn bold above the text (Files'
    /// sensitivity label path over its description); with no text, the
    /// title is shown alone as plain text.
    pub(super) fn show(&mut self, tip: Option<(&str, &str)>) {
        let tip = tip.map(|(title, text)| {
            if text.is_empty() {
                ("", title)
            } else {
                (title, text)
            }
        });
        let key = tip.map(|(title, text)| [title, "\n", text].concat());
        if key == self.shown {
            return;
        }
        self.shown = key;
        let Some((title, text)) = tip else {
            // SAFETY: The tooltip and tool are live.
            unsafe {
                SendMessageW(
                    self.window.0,
                    TTM_TRACKACTIVATE,
                    0,
                    (&raw const self.tool) as isize,
                );
            }
            return;
        };
        let wide_title = tip_text(title);
        // TTM_SETTITLEW accepts at most 99 UTF-16 units. Fall back to the
        // wrapping body if it cannot represent or set the complete title.
        let title_set = wide_title.len() <= 100 && {
            // SAFETY: The tooltip copies this NUL-terminated title.
            (unsafe {
                SendMessageW(
                    self.window.0,
                    TTM_SETTITLEW,
                    0,
                    wide_title.as_ptr() as isize,
                )
            }) != 0
        };
        if !title_set && !title.is_empty() {
            if wide_title.len() <= 100 {
                diagnostic(c"OpenCompanion: tooltip title failed.".as_ptr().cast());
            }
            let empty = [0u16];
            // SAFETY: The tooltip copies the empty title during the call.
            if unsafe { SendMessageW(self.window.0, TTM_SETTITLEW, 0, empty.as_ptr() as isize) }
                == 0
            {
                diagnostic(
                    c"OpenCompanion: tooltip title reset failed."
                        .as_ptr()
                        .cast(),
                );
            }
            self.text = tip_text(title);
            self.text.pop();
            self.text.push(u16::from(b'\n'));
            self.text.extend(tip_text(text));
        } else {
            self.text = tip_text(text);
        }
        self.tool.lpszText = self.text.as_mut_ptr();
        let mut at = POINT { x: 0, y: 0 };
        // SAFETY: The tool and its owned UTF-16 text stay live until the next
        // update or destruction; the tooltip copies the NUL-terminated title
        // (TTI_NONE: no icon); GetCursorPos writes a local.
        unsafe {
            SendMessageW(
                self.window.0,
                TTM_UPDATETIPTEXTW,
                0,
                (&raw const self.tool) as isize,
            );
            GetCursorPos(&raw mut at);
            let y = at.y + 20;
            SendMessageW(
                self.window.0,
                TTM_TRACKPOSITION,
                0,
                ((y & 0xFFFF) << 16 | (at.x & 0xFFFF)) as isize,
            );
            SendMessageW(
                self.window.0,
                TTM_TRACKACTIVATE,
                1,
                (&raw const self.tool) as isize,
            );
        }
    }

    #[cfg(test)]
    pub(super) fn text_for_test(&self) -> String {
        String::from_utf16_lossy(self.text.strip_suffix(&[0]).unwrap_or(&self.text))
    }

    #[cfg(test)]
    pub(super) fn shown_for_test(&self) -> bool {
        self.shown.is_some()
    }
}

#[cfg_attr(not(feature = "files"), allow(dead_code, reason = "Files only"))]
fn tip_text(value: &str) -> Vec<u16> {
    companion::text::neutralize(value)
        .encode_utf16()
        .chain(core::iter::once(0))
        .collect()
}

#[path = "chrome_font.rs"]
mod font;
pub(super) use font::Font;

pub(super) fn scale(value: i32, dpi: u32) -> Result<i32, Error> {
    geometry::scale_dips(value, dpi).ok_or(Error::Window)
}

#[cfg_attr(
    not(feature = "calendar"),
    allow(dead_code, reason = "Used by Calendar")
)]
pub(super) fn dips(value: u32, dpi: u32) -> Result<i32, Error> {
    if dpi == 0 {
        return Err(Error::Window);
    }
    i32::try_from(u64::from(value) * 96 / u64::from(dpi)).map_err(|_| Error::Window)
}

/// Places a child using DIP coordinates relative to its parent's origin.
pub(super) fn place(
    hwnd: HWND,
    dpi: u32,
    x: i32,
    y: i32,
    right: i32,
    bottom: i32,
    show: bool,
) -> Result<(), Error> {
    let flags = SWP_NOACTIVATE | SWP_NOZORDER | if show { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
    let (left, top) = (scale(x, dpi)?, scale(y, dpi)?);
    let width = (scale(right, dpi)? - left).max(1);
    let height = (scale(bottom, dpi)? - top).max(1);
    // SAFETY: This UI thread owns each child; the geometry is scalar.
    if unsafe { SetWindowPos(hwnd, ptr::null_mut(), left, top, width, height, flags) } == 0 {
        Err(Error::Window)
    } else {
        Ok(())
    }
}

pub(super) fn subclass(
    hwnd: HWND,
    procedure: unsafe extern "system" fn(HWND, u32, usize, isize, usize, usize) -> isize,
    id: usize,
    parent: HWND,
) -> Result<(), Error> {
    // SAFETY: The control and parent belong to this UI thread, and the parent
    // HWND outlives the subclass, which is removed on WM_NCDESTROY.
    if unsafe { SetWindowSubclass(hwnd, Some(procedure), id, parent as usize) } == 0 {
        Err(Error::Window)
    } else {
        Ok(())
    }
}

/// Encodes control text, which is also the accessible name: neutralized
/// (AGENTS.md 3a: bidi, zero-width and control characters become a visible
/// U+FFFD), and `&` doubled so untrusted text never becomes a dialog
/// mnemonic that could click a control from a single keypress.
#[inline(never)]
pub(super) fn name(value: &str) -> Vec<u16> {
    let mut units = Vec::new();
    if !crate::com::wide_into(&companion::text::neutralize(value), &mut units) {
        units.clear();
    }
    let mut result = Vec::with_capacity(units.len() + 1);
    for unit in units {
        if unit == u16::from(b'&') {
            result.push(unit);
        }
        result.push(unit);
    }
    result.push(0);
    result
}

/// Sets BUTTON or STATIC text through `name`, so `&` is never a mnemonic.
/// Edit controls must not use this for non-empty text.
pub(super) fn set_text(hwnd: HWND, value: &str) -> Result<(), Error> {
    let value = name(value);
    // SAFETY: The child is live and the string is NUL-terminated for the call.
    if unsafe { SetWindowTextW(hwnd, value.as_ptr()) } == 0 {
        Err(Error::Window)
    } else {
        Ok(())
    }
}

/// Draws a status line in `bounds` on one line (Caption, leading). A line
/// too long for its room drops whole trailing parts, then whole words
/// (`status::fit`): it is never cut inside a word. The status control keeps
/// the complete text for screen readers.
#[cfg(any(
    feature = "calendar",
    feature = "files",
    feature = "people",
    feature = "ask"
))]
pub(super) fn paint_status(canvas: &mut Canvas<'_>, text: &str, bounds: Rect, color: &Color) {
    if text.is_empty() {
        return;
    }
    let room = bounds[2] - bounds[0];
    let shown = companion::status::fit(text, |line| {
        canvas.text_width(line, TextStyle::Caption) <= room
    });
    canvas.text(&shown, bounds, TextStyle::Caption, Align::Leading, color);
}

#[cfg(test)]
std::thread_local! {
    pub(super) static REDRAW_REQUESTS: core::cell::Cell<usize> =
        const { core::cell::Cell::new(0) };
}

pub(super) fn redraw_all(hwnd: HWND, update_now: bool) -> Result<(), Error> {
    #[cfg(test)]
    REDRAW_REQUESTS.with(|count| count.set(count.get().saturating_add(1)));
    let flags = RDW_INVALIDATE | RDW_ALLCHILDREN | if update_now { RDW_UPDATENOW } else { 0 };
    // SAFETY: The live parent and all of its children belong to this UI thread;
    // null region pointers request their complete client areas.
    if unsafe { RedrawWindow(hwnd, ptr::null(), ptr::null_mut(), flags) } == 0 {
        Err(Error::Window)
    } else {
        Ok(())
    }
}

/// A hollow brush keeps the invisible proxy controls from erasing the canvas.
pub(super) fn hollow_brush() -> isize {
    // SAFETY: NULL_BRUSH is a shared stock object that must not be deleted.
    unsafe { GetStockObject(NULL_BRUSH) as isize }
}

#[inline(never)]
pub(super) fn edit_brush(dc: HDC, theme: Theme) -> Result<isize, Error> {
    if dc.is_null() {
        return Err(Error::Draw);
    }
    let (background, foreground) = if theme.high_contrast {
        // SAFETY: Both constants are documented system color indices.
        unsafe { (GetSysColor(COLOR_WINDOW), GetSysColor(COLOR_WINDOWTEXT)) }
    } else {
        // The opaque edit paints exactly the search box's fill, at rest and
        // focused, so no rectangle shows inside the box.
        // SAFETY: Both read this thread's windows; the DC is live.
        let focused = unsafe {
            let edit = WindowFromDC(dc);
            !edit.is_null() && edit == windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus()
        };
        let text = if theme.dark { 0x00ff_ffff } else { 0x0024_2424 };
        (colorref(search_fill(theme, focused)), text)
    };
    // SAFETY: Windows supplies a live edit-control DC. DC_BRUSH is a shared
    // stock object; its color is set on this DC and it must not be deleted.
    let (text, back, brush_color, brush) = unsafe {
        (
            SetTextColor(dc, foreground),
            SetBkColor(dc, background),
            SetDCBrushColor(dc, background),
            GetStockObject(DC_BRUSH),
        )
    };
    if text == u32::MAX || back == u32::MAX || brush_color == u32::MAX || brush.is_null() {
        Err(Error::Draw)
    } else {
        Ok(brush as isize)
    }
}

/// Separates the parts of a secondary line in every app.
#[cfg_attr(
    not(feature = "calendar"),
    allow(dead_code, reason = "Used by Calendar")
)]
pub(super) const SEPARATOR: &str = " \u{b7} ";

#[path = "chrome_accessibility.rs"]
mod accessibility;
pub(super) use accessibility::{Annotations, announce};

/// The header (docs/visual-spec.md section 2): the app image 20 x 20 at
/// padding 20 / 16 and the app name 14/20 regular 8 DIPs after it.
#[cfg(any(
    feature = "calendar",
    feature = "files",
    feature = "people",
    feature = "ask"
))]
pub(super) fn paint_header(
    canvas: &mut Canvas<'_>,
    theme: Theme,
    mark: (Option<&Image>, &str),
    name: &str,
    right: i32,
) {
    paint_brand(canvas, theme, mark, name, [20, right]);
}

/// The app's mark 20 x 20 at `left` (the product icon, else `glyph` in the
/// accent colour) and its name 8 DIPs after it, up to `right`; the name in
/// the display optical size.
#[cfg(any(
    feature = "calendar",
    feature = "files",
    feature = "people",
    feature = "ask"
))]
pub(super) fn paint_brand(
    canvas: &mut Canvas<'_>,
    theme: Theme,
    (icon, glyph): (Option<&Image>, &str),
    name: &str,
    [left, right]: [i32; 2],
) {
    let colors = palette(theme);
    let mark = [left, 16, left + 20, 36];
    match icon {
        Some(icon) => canvas.image(icon, mark, false),
        None => canvas.text(
            glyph,
            mark,
            TextStyle::IconLarge,
            Align::Center,
            &colors.accent,
        ),
    }
    canvas.text(
        name,
        [left + 28, 16, right, 36],
        TextStyle::AppTitle,
        Align::Leading,
        &colors.text,
    );
}

/// The executable's icon (resource 1: the local product icon when present,
/// else the placeholder) at 20 DIPs for the header; `None` (tests, a
/// missing resource) draws the app's glyph.
#[cfg(any(
    feature = "calendar",
    feature = "files",
    feature = "people",
    feature = "ask"
))]
pub(super) fn app_icon(dpi: u32) -> Option<Image> {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW,
    };
    let size = scale(20, dpi).ok()?;
    // SAFETY: A null name is this executable; resource 1 is an integer
    // resource ID; the size is in pixels.
    let icon = unsafe {
        LoadImageW(
            GetModuleHandleW(ptr::null()),
            ptr::without_provenance(1),
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        )
    };
    if icon.is_null() {
        return None;
    }
    let image = crate::com::image::from_icon(icon).ok();
    // SAFETY: The icon was loaded (not shared) for this call and is
    // destroyed once.
    unsafe { DestroyIcon(icon) };
    image
}

/// The signed-in user's initials and avatar colour, for the account button
/// while no photo is shown.
#[cfg(any(
    feature = "calendar",
    feature = "files",
    feature = "people",
    feature = "ask"
))]
pub(super) struct Monogram {
    initials: String,
    color: u8,
}

#[cfg(any(
    feature = "calendar",
    feature = "files",
    feature = "people",
    feature = "ask"
))]
impl Monogram {
    /// From the token's name claims (local; no request), coloured by the
    /// account's object ID like any other person; `None` without a usable
    /// letter.
    pub(super) fn new(
        text: &impl companion::list::Text,
        claims: &companion::token::Claims,
    ) -> Option<Self> {
        let given = companion::text::neutralize(&claims.given);
        let family = companion::text::neutralize(&claims.family);
        let name = companion::text::neutralize(&claims.name);
        Some(Self {
            initials: companion::list::initials(text, &given, &family, &name)?,
            color: companion::list::avatar_color(&claims.object),
        })
    }
}

/// Segoe Fluent Icons "Contact": the account button without a name.
#[cfg(any(
    feature = "calendar",
    feature = "files",
    feature = "people",
    feature = "ask"
))]
const PERSON_GLYPH: &str = "\u{e77b}";

/// The account button's picture, a circle filling `bounds`: the photo once
/// loaded, else the user's initials on their avatar colour, else (no usable
/// name) the person glyph on the soft disc.
#[cfg(any(
    feature = "calendar",
    feature = "files",
    feature = "people",
    feature = "ask"
))]
pub(super) fn paint_account(
    canvas: &mut Canvas<'_>,
    theme: Theme,
    bounds: Rect,
    (photo, monogram): (Option<&Image>, Option<&Monogram>),
) {
    let colors = palette(theme);
    let radius = f32::from(u8::try_from((bounds[2] - bounds[0]) / 2).unwrap_or(14));
    if let Some(photo) = photo {
        canvas.image(photo, bounds, true);
    } else if let Some(monogram) = monogram {
        let (fill, ink) = super::palette::avatar_colors(monogram.color, theme);
        canvas.fill(bounds, radius, &fill);
        if theme.high_contrast {
            canvas.stroke(bounds, radius, 1.0, &colors.text);
        }
        canvas.text(
            &monogram.initials,
            bounds,
            TextStyle::CaptionStrong,
            Align::Center,
            &ink,
        );
    } else {
        canvas.fill(bounds, radius, &colors.soft);
        canvas.text(
            PERSON_GLYPH,
            bounds,
            TextStyle::Icon,
            Align::Center,
            if theme.high_contrast {
                &colors.text
            } else {
                &colors.accent
            },
        );
    }
}

/// The search box (section 2): radius 16; at rest the `Alpha2` fill with a
/// 1 `Stroke3` border; focused `Background1` with a 1 `Stroke2` border and no
/// brand underline; high contrast focus a 1 Highlight border. The 16-DIP
/// search image sits at start padding 10.
#[cfg_attr(
    not(any(feature = "calendar", feature = "people")),
    allow(dead_code, reason = "Files draws the busy form")
)]
pub(super) fn paint_search(canvas: &mut Canvas<'_>, theme: Theme, bounds: Rect, focused: bool) {
    paint_search_busy(canvas, theme, bounds, focused, None);
}

/// [`paint_search`], with a spinner in place of the search image while a
/// request runs: `busy` is the motion clock in milliseconds.
pub(super) fn paint_search_busy(
    canvas: &mut Canvas<'_>,
    theme: Theme,
    bounds: Rect,
    focused: bool,
    busy: Option<u64>,
) {
    let colors = palette(theme);
    let (_, border) = field_colors(theme, focused);
    canvas.fill(bounds, 16.0, &search_fill(theme, focused));
    canvas.stroke(bounds, 16.0, 1.0, &border);
    let [left, top, _, bottom] = bounds;
    let middle = (top + bottom) / 2;
    let color = if focused || busy.is_some() {
        &colors.accent
    } else {
        &colors.text3
    };
    match busy {
        Some(now) => paint_spinner(canvas, [left + 20, middle], now, color),
        None => canvas.text(
            SEARCH_GLYPH,
            [left + 10, middle - 10, left + 30, middle + 10],
            TextStyle::Icon,
            Align::Center,
            color,
        ),
    }
}

/// The bounds [`paint_search_busy`]'s spinner is drawn in.
#[cfg_attr(not(feature = "files"), allow(dead_code, reason = "Files only"))]
pub(super) const fn search_spinner_rect(bounds: Rect) -> Rect {
    let middle = (bounds[1] + bounds[3]) / 2;
    [bounds[0] + 10, middle - 10, bounds[0] + 30, middle + 10]
}

/// Eight dots on a 14-DIP ring; the brightest steps clockwise every 90 ms
/// and the others fade behind it.
fn paint_spinner(canvas: &mut Canvas<'_>, [x, y]: [i32; 2], now: u64, color: &Color) {
    const DOTS: [[i32; 2]; 8] = [
        [7, 0],
        [5, 5],
        [0, 7],
        [-5, 5],
        [-7, 0],
        [-5, -5],
        [0, -7],
        [5, -5],
    ];
    let head = usize::try_from(now / 90 % 8).unwrap_or(0);
    for (index, [dx, dy]) in DOTS.into_iter().enumerate() {
        let behind = (head + 8 - index) % 8;
        #[expect(clippy::cast_precision_loss, reason = "Fewer than eight steps")]
        let alpha = color.alpha * (1.0 - behind as f32 * 0.11);
        let dot = Color { alpha, ..*color };
        canvas.fill([x + dx - 2, y + dy - 2, x + dx + 2, y + dy + 2], 2.0, &dot);
    }
}

/// The fill and border of a search box or a resting chip (section 2 and
/// section 4 "Chips row"): `Alpha2` with a `Stroke3` border at rest,
/// `Background1` with a `Stroke2` border when focused.
pub(super) fn field_colors(theme: Theme, focused: bool) -> (Color, Color) {
    let colors = palette(theme);
    let rgba = |value: [u8; 3], alpha: f32| {
        let mut color = rgb(value[0], value[1], value[2]);
        color.alpha = alpha;
        color
    };
    match (theme.high_contrast, theme.dark, focused) {
        (true, _, true) => (colors.base, colors.fill),
        (true, _, false) => (colors.base, colors.text),
        (false, false, false) => (rgba([0xff; 3], 0.8), rgb(0xf0, 0xf0, 0xf0)),
        (false, true, false) => (rgba([31; 3], 0.7), rgb(0x3d, 0x3d, 0x3d)),
        (false, false, true) => (rgb(0xff, 0xff, 0xff), rgb(0xe0, 0xe0, 0xe0)),
        (false, true, true) => (rgb(0x29, 0x29, 0x29), rgb(0x52, 0x52, 0x52)),
    }
}

/// Segoe Fluent Icons "Search".
const SEARCH_GLYPH: &str = "\u{e721}";

/// The search box's fill, opaque: the resting `Alpha2` fill composed over
/// the surface once. The native edit inside is an opaque layered child that
/// cannot show the glass behind it, so it paints this same colour
/// ([`edit_brush`]) and the box reads as one surface.
pub(super) fn search_fill(theme: Theme, focused: bool) -> Color {
    let (fill, _) = field_colors(theme, focused);
    let base = palette(theme).base;
    let mix = |over: f32, under: f32| over * fill.alpha + under * (1.0 - fill.alpha);
    Color {
        red: mix(fill.red, base.red),
        green: mix(fill.green, base.green),
        blue: mix(fill.blue, base.blue),
        alpha: 1.0,
    }
}

/// A colour as a GDI `COLORREF` (0x00BBGGRR).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Each channel is clamped to 0..=255 before the cast"
)]
pub(super) fn colorref(color: Color) -> u32 {
    let channel = |value: f32| (value * 255.0 + 0.5).clamp(0.0, 255.0) as u32;
    channel(color.red) | channel(color.green) << 8 | channel(color.blue) << 16
}

/// Marks a [`popup`] item ID as checked (screen readers say "checked").
#[cfg_attr(not(feature = "files"), allow(dead_code, reason = "Files' app menu"))]
pub(super) const CHECKED: u32 = 0x4000;

#[path = "popup.rs"]
mod popup_menu;
#[cfg(feature = "files")]
pub(super) use popup_menu::files_filters_popup;
pub(super) use popup_menu::{owned_popup, popup};

#[cfg(test)]
pub(super) mod popup_test {
    pub(crate) type Observer =
        fn(windows_sys::Win32::Foundation::HWND, &[(u32, &str, bool)]) -> u32;
    std::thread_local! {
        pub(crate) static OBSERVER: core::cell::Cell<Option<Observer>> = const {
            core::cell::Cell::new(None)
        };
    }
}
