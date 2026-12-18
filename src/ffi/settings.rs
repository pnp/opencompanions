//! Owned native settings flyout. Application actions stay in the caller.

use alloc::vec::Vec;
use core::{cell::Cell, mem::size_of, ptr};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{
        DT_CALCRECT, DT_NOPREFIX, DT_WORDBREAK, DrawTextW, GetDC, GetMonitorInfoW,
        MONITOR_DEFAULTTONEAREST, MONITORINFO, MapWindowPoints, MonitorFromWindow, ReleaseDC,
        SelectObject,
    },
    System::SystemServices::{SS_LEFT, SS_NOPREFIX},
    UI::{
        Controls::{
            BST_CHECKED, BST_UNCHECKED, ICC_LINK_CLASS, INITCOMMONCONTROLSEX, InitCommonControlsEx,
            NM_CLICK, NM_RETURN, NMHDR, SetScrollInfo, SetScrollPos,
        },
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus},
        WindowsAndMessaging::{
            BM_CLICK, BM_SETCHECK, BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, BS_CHECKBOX, BS_MULTILINE,
            BS_PUSHBUTTON, CreateDialogIndirectParamW, CreateWindowExW, DLGTEMPLATE, DestroyWindow,
            DispatchMessageW, GetClientRect, GetDlgCtrlID, GetMessageW, GetScrollInfo,
            GetWindowLongPtrW, GetWindowRect, IDCANCEL, IDOK, IsChild, IsDialogMessageW, MSG,
            PostMessageW, PostQuitMessage, SB_LINEDOWN, SB_LINEUP, SB_PAGEDOWN, SB_PAGEUP,
            SB_THUMBPOSITION, SB_THUMBTRACK, SB_VERT, SCROLLINFO, SIF_PAGE, SIF_POS, SIF_RANGE,
            SIF_TRACKPOS, SM_CXMENUCHECK, SW_ERASE, SW_INVALIDATE, SW_SCROLLCHILDREN, SW_SHOW,
            SWP_NOACTIVATE, SWP_NOZORDER, ScrollWindowEx, SendMessageW, SetForegroundWindow,
            SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, TranslateMessage,
            WA_INACTIVE, WM_ACTIVATE, WM_CLOSE, WM_COMMAND, WM_INITDIALOG, WM_MOUSEWHEEL,
            WM_NOTIFY, WM_SETFONT, WM_VSCROLL, WS_BORDER, WS_CHILD, WS_CLIPCHILDREN,
            WS_EX_CONTROLPARENT, WS_EX_TOOLWINDOW, WS_GROUP, WS_POPUP, WS_TABSTOP, WS_VISIBLE,
            WS_VSCROLL,
        },
    },
};

use super::{chrome, window::Error};

#[path = "settings_definition.rs"]
mod definition;
#[path = "settings_menu.rs"]
#[cfg(any(feature = "calendar", feature = "files", feature = "people", test))]
mod menu;
#[cfg(any(feature = "calendar", test))]
pub(super) use definition::CALENDAR;
pub(super) use definition::Definition;
#[cfg(any(feature = "files", test))]
pub(super) use definition::FILES;
#[cfg(any(feature = "people", test))]
pub(super) use definition::PEOPLE;
use definition::{Component, Row};
#[cfg(any(feature = "calendar", feature = "files", feature = "people", test))]
#[cfg_attr(
    test,
    allow(
        unused_imports,
        reason = "The Files-only harness has no other app views"
    )
)]
pub(super) use menu::Menu;

const FIRST_CONTROL: u32 = 100;
#[cfg(test)]
std::thread_local! {
    pub(super) static RENDER_OBSERVER: Cell<Option<fn(HWND)>> = const { Cell::new(None) };
}

const DIALOG_USER: i32 = if cfg!(target_pointer_width = "64") {
    16
} else {
    8
};

#[repr(C, align(4))]
struct Template {
    dialog: DLGTEMPLATE,
    menu: u16,
    class: u16,
    title: u16,
}

struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: This guard owns the modeless dialog, on its creating thread.
        unsafe { DestroyWindow(self.0) };
    }
}

struct Session {
    owner: HWND,
    definition: &'static Definition,
    result: Cell<Option<u32>>,
    outside: Cell<Option<HWND>>,
    wheel: Cell<companion::motion::Wheel>,
    scroll: Cell<i32>,
    content: Cell<i32>,
    viewport: Cell<i32>,
}

impl Session {
    fn row(&self, native_id: u32) -> Option<&Row> {
        let command = native_id.checked_sub(FIRST_CONTROL)?;
        self.definition
            .rows
            .iter()
            .find(|row| row.command == command)
    }
}

fn scroll(hwnd: HWND, state: &Session, position: i32) {
    let position = position.clamp(0, (state.content.get() - state.viewport.get()).max(0));
    let previous = state.scroll.replace(position);
    // SAFETY: The live dialog owns its child controls and vertical scrollbar.
    unsafe {
        ScrollWindowEx(
            hwnd,
            0,
            previous - position,
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            SW_SCROLLCHILDREN | SW_INVALIDATE | SW_ERASE,
        );
        SetScrollPos(hwnd, SB_VERT, position, 1);
    }
}

unsafe extern "system" fn dialog_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_INITDIALOG {
        // SAFETY: Creation passes a Session that outlives the dialog.
        unsafe { SetWindowLongPtrW(hwnd, DIALOG_USER, lparam) };
        return 1;
    }
    // SAFETY: Only WM_INITDIALOG installs this pointer; it stays live through destruction.
    let state = unsafe { GetWindowLongPtrW(hwnd, DIALOG_USER) } as *const Session;
    if state.is_null() {
        return 0;
    }
    // SAFETY: The UI-thread session is shared; all callback mutations use Cell.
    let state = unsafe { &*state };
    match message {
        WM_COMMAND => {
            let id = u32::try_from(wparam & 0xffff).unwrap_or(0);
            if let Some(row) = state.row(id) {
                state.result.set(Some(row.command));
            } else if id == IDCANCEL as u32 {
                state.result.set(Some(0));
            } else if id == IDOK as u32 {
                // SAFETY: The focused native button belongs to this dialog.
                let focus = unsafe { GetFocus() };
                if unsafe { IsChild(hwnd, focus) } != 0 {
                    if let Some(row) = u32::try_from(unsafe { GetDlgCtrlID(focus) })
                        .ok()
                        .and_then(|id| state.row(id))
                        .filter(|row| row.component == Component::Link)
                    {
                        state.result.set(Some(row.command));
                    } else {
                        unsafe { SendMessageW(focus, BM_CLICK, 0, 0) };
                    }
                }
            }
            1
        }
        WM_NOTIFY if lparam != 0 => {
            // SAFETY: Native WM_NOTIFY supplies a header that lives through this callback.
            let header = unsafe { &*(lparam as *const NMHDR) };
            if matches!(header.code, NM_CLICK | NM_RETURN) {
                if let Some(row) = u32::try_from(header.idFrom)
                    .ok()
                    .and_then(|id| state.row(id))
                    .filter(|row| row.component == Component::Link)
                {
                    state.result.set(Some(row.command));
                    return 1;
                }
            }
            0
        }
        WM_ACTIVATE if wparam & 0xffff == WA_INACTIVE as usize => {
            let target = lparam as HWND;
            if !super::chrome::owned_popup(hwnd, target) {
                if !super::chrome::owned_popup(state.owner, target) {
                    state.outside.set(Some(target));
                }
                state.result.set(Some(0));
            }
            1
        }
        WM_CLOSE => {
            state.result.set(Some(0));
            1
        }
        WM_VSCROLL => {
            let position = state.scroll.get();
            let next = match i32::try_from(wparam & 0xffff).unwrap_or(0) {
                SB_LINEUP => position - 24,
                SB_LINEDOWN => position + 24,
                SB_PAGEUP => position - state.viewport.get(),
                SB_PAGEDOWN => position + state.viewport.get(),
                SB_THUMBTRACK | SB_THUMBPOSITION => {
                    let mut info = SCROLLINFO {
                        cbSize: u32::try_from(size_of::<SCROLLINFO>()).unwrap_or(0),
                        fMask: SIF_TRACKPOS,
                        ..Default::default()
                    };
                    // SAFETY: The dialog owns the scrollbar; info is initialized.
                    unsafe { GetScrollInfo(hwnd, SB_VERT, &raw mut info) };
                    info.nTrackPos
                }
                _ => position,
            };
            scroll(hwnd, state, next);
            1
        }
        WM_MOUSEWHEEL => {
            let delta = i32::from(i16::from_ne_bytes(
                u16::try_from((wparam >> 16) & 0xffff)
                    .unwrap_or(0)
                    .to_ne_bytes(),
            ));
            let mut wheel = state.wheel.get();
            let movement = wheel.scroll(delta);
            state.wheel.set(wheel);
            // Retain the panel's native-pixel step while preserving fractional wheel input.
            scroll(hwnd, state, state.scroll.get().saturating_add(movement));
            1
        }
        _ => 0,
    }
}

fn work_area(parent: HWND) -> Result<RECT, Error> {
    let mut info = MONITORINFO {
        cbSize: u32::try_from(size_of::<MONITORINFO>()).map_err(|_| Error::Monitor)?,
        ..Default::default()
    };
    // SAFETY: The live owner selects a monitor; the initialized structure receives its bounds.
    if unsafe {
        GetMonitorInfoW(
            MonitorFromWindow(parent, MONITOR_DEFAULTTONEAREST),
            &raw mut info,
        )
    } == 0
    {
        return Err(Error::Monitor);
    }
    Ok(info.rcWork)
}

fn label_bounds(hwnd: HWND, font: &chrome::Font, text: &str, width: i32) -> Result<RECT, Error> {
    let text: Vec<u16> = text.encode_utf16().collect();
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: 0,
    };
    // SAFETY: The DC is released below; the owned font and bounded UTF-16 text stay live.
    unsafe {
        let dc = GetDC(hwnd);
        if dc.is_null() {
            return Err(Error::Window);
        }
        let old = SelectObject(dc, font.0);
        let height = DrawTextW(
            dc,
            text.as_ptr(),
            i32::try_from(text.len()).unwrap_or(0),
            &raw mut rect,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        ReleaseDC(hwnd, dc);
        if height == 0 {
            Err(Error::Window)
        } else {
            Ok(rect)
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "Native child geometry and style")]
fn control(
    parent: HWND,
    font: &chrome::Font,
    text: &str,
    id: u32,
    component: Component,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Result<HWND, Error> {
    let link = component == Component::Link;
    let text = if link {
        "<a>"
            .encode_utf16()
            .chain(text.encode_utf16())
            .chain("</a>\0".encode_utf16())
            .collect()
    } else {
        chrome::name(text)
    };
    // SAFETY: Native class and terminated text are valid; the dialog owns the child.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            if component == Component::Text {
                windows_sys::w!("STATIC")
            } else if link {
                windows_sys::w!("SysLink")
            } else {
                windows_sys::w!("BUTTON")
            },
            text.as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            x,
            y,
            width,
            height,
            parent,
            ptr::without_provenance_mut(id as usize),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    if hwnd.is_null() {
        return Err(Error::Window);
    }
    // SAFETY: The font outlives all controls in this dialog.
    unsafe { SendMessageW(hwnd, WM_SETFONT, font.0 as usize, 1) };
    Ok(hwnd)
}

/// Shows native controls without borrowing application state across dispatch.
pub(super) fn show(
    parent: HWND,
    definition: &'static Definition,
    items: &[(u32, &str, bool)],
    at: POINT,
) -> Result<u32, Error> {
    #[cfg(test)]
    if let Some(observer) = chrome::popup_test::OBSERVER.with(Cell::get) {
        return Ok(observer(parent, items));
    }
    // SAFETY: The owner is a live native window on this UI thread.
    let dpi = unsafe { GetDpiForWindow(parent) }.max(96);
    show_at(parent, definition, items, at, dpi, work_area(parent)?)
}

#[expect(
    clippy::too_many_lines,
    reason = "Native dialog creation, layout and scoped message loop"
)]
pub(super) fn show_at(
    parent: HWND,
    definition: &'static Definition,
    items: &[(u32, &str, bool)],
    at: POINT,
    dpi: u32,
    area: RECT,
) -> Result<u32, Error> {
    // SAFETY: Copies this UI thread's focus handle before creating the flyout.
    let previous_focus = unsafe { GetFocus() };
    let scale = |value| chrome::scale(value, dpi).map_err(|_| Error::Dpi);
    if area.right <= area.left || area.bottom <= area.top {
        return Err(Error::Placement);
    }
    let margin = scale(16)?;
    let width = scale(360)?.min(area.right - area.left);
    let height_limit = area.bottom - area.top;
    let font = chrome::Font::new(dpi).map_err(|_| Error::Window)?;
    let title_font = chrome::Font::with_style(dpi, 16, 600).map_err(|_| Error::Window)?;
    let caption_font = chrome::Font::with_style(dpi, 12, 400).map_err(|_| Error::Window)?;
    // SAFETY: This system check-glyph metric is queried at the same DPI as the controls.
    let check_width = unsafe { GetSystemMetricsForDpi(SM_CXMENUCHECK, dpi) };
    if check_width <= 0 {
        return Err(Error::Window);
    }
    let label_inset = check_width + scale(4)?;
    let common = INITCOMMONCONTROLSEX {
        dwSize: u32::try_from(size_of::<INITCOMMONCONTROLSEX>()).map_err(|_| Error::Window)?,
        dwICC: ICC_LINK_CLASS,
    };
    // SAFETY: Initializes the system link class using a complete native structure.
    if unsafe { InitCommonControlsEx(&raw const common) } == 0 {
        return Err(Error::Window);
    }
    let state = Session {
        owner: parent,
        definition,
        result: Cell::new(None),
        outside: Cell::new(None),
        wheel: Cell::new(companion::motion::Wheel::new()),
        scroll: Cell::new(0),
        content: Cell::new(0),
        viewport: Cell::new(0),
    };
    let template = Template {
        dialog: DLGTEMPLATE {
            style: WS_POPUP | WS_BORDER | WS_CLIPCHILDREN | WS_VSCROLL,
            dwExtendedStyle: WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT,
            cdit: 0,
            x: 0,
            y: 0,
            cx: 0,
            cy: 0,
        },
        menu: 0,
        class: 0,
        title: 0,
    };
    // SAFETY: The aligned empty template has terminated menu/class/title fields.
    // The session outlives the dialog and its complete nested message loop.
    let hwnd = unsafe {
        CreateDialogIndirectParamW(
            ptr::null_mut(),
            &raw const template.dialog,
            parent,
            Some(dialog_proc),
            (&raw const state) as isize,
        )
    };
    if hwnd.is_null() {
        return Err(Error::Window);
    }
    let window = Window(hwnd);
    // SAFETY: The live dialog copies the terminated title before the temporary drops.
    if unsafe { SetWindowTextW(hwnd, chrome::name(definition.title).as_ptr()) } == 0 {
        return Err(Error::Window);
    }
    let mut bounds = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height_limit,
    };
    // SAFETY: The dialog has been created; these calls do not retain the rectangle.
    unsafe {
        if SetWindowPos(
            hwnd,
            ptr::null_mut(),
            0,
            0,
            width,
            height_limit,
            SWP_NOACTIVATE | SWP_NOZORDER,
        ) == 0
            || GetClientRect(hwnd, &raw mut bounds) == 0
        {
            return Err(Error::Placement);
        }
    }
    let maximum_width = (bounds.right - margin * 2).max(1);
    let has_notice = definition.rows.iter().any(|row| row.notice.is_some());
    let mut content_width = label_bounds(hwnd, &title_font, definition.title, maximum_width)?.right;
    let action_inset = scale(20)?;
    let mut action_widths = [0; 1];
    for row in definition.rows {
        let (_, text, _) = items
            .iter()
            .find(|(id, _, _)| id & !chrome::CHECKED == row.command)
            .ok_or(Error::WindowState)?;
        let text_font = if row.component.body() {
            &font
        } else {
            &caption_font
        };
        let inset = if row.component.choice() {
            label_inset
        } else {
            action_inset
        };
        let indent = if row.component == Component::Link {
            label_inset
        } else {
            0
        };
        let measured = label_bounds(
            hwnd,
            text_font,
            text,
            (maximum_width - inset - indent).max(1),
        )?;
        content_width = content_width.max(measured.right + inset + indent);
        if let Some(group) = row.component.width_group() {
            action_widths[group] =
                action_widths[group].max((measured.right + action_inset).min(maximum_width));
        }
    }
    let content_width = if has_notice {
        maximum_width
    } else {
        content_width.min(maximum_width)
    };
    let mut y = margin;
    let heading = label_bounds(hwnd, &title_font, definition.title, content_width)?.bottom;
    control(
        hwnd,
        &title_font,
        definition.title,
        0,
        Component::Text,
        SS_LEFT,
        margin,
        y,
        content_width,
        heading,
    )?;
    y += heading + scale(12)?;
    let mut first: HWND = ptr::null_mut();
    for row in definition.rows {
        let command = row.command;
        let component = row.component;
        let Some((id, text, enabled)) = items
            .iter()
            .find(|(id, _, _)| id & !chrome::CHECKED == command)
        else {
            return Err(Error::WindowState);
        };
        if row.section {
            y += scale(12)?;
        }
        let selectable = component.choice();
        let text_font = if component.body() {
            &font
        } else {
            &caption_font
        };
        let inset = if selectable {
            label_inset
        } else {
            action_inset
        };
        let x = margin
            + if component == Component::Link {
                label_inset
            } else {
                0
            };
        let available = (content_width - (x - margin)).max(1);
        let measured = label_bounds(hwnd, text_font, text, (available - inset).max(1))?;
        let height = (measured.bottom + scale(6)?).max(scale(24)?);
        let child_width = if selectable {
            content_width
        } else if let Some(group) = component.width_group() {
            action_widths[group]
        } else {
            (measured.right + inset).min(available)
        };
        let style = if !matches!(component, Component::Radio | Component::RadioNext)
            || id & chrome::CHECKED != 0
        {
            WS_TABSTOP
        } else {
            0
        } | if component == Component::RadioNext {
            0
        } else {
            WS_GROUP
        } | (if component == Component::Link {
            0
        } else {
            BS_MULTILINE
        } | match component {
            Component::Toggle => BS_AUTOCHECKBOX,
            // Shell confirmation owns this state, not the button click.
            Component::Pin => BS_CHECKBOX,
            Component::Radio | Component::RadioNext => BS_AUTORADIOBUTTON,
            Component::Link => 0,
            _ => BS_PUSHBUTTON,
        })
        .unsigned_abs();
        let child = control(
            hwnd,
            text_font,
            text,
            FIRST_CONTROL + command,
            component,
            style,
            x,
            y,
            child_width,
            height,
        )?;
        // SAFETY: The live button supports native check state and enable messages.
        unsafe {
            EnableWindow(child, i32::from(*enabled));
            if selectable {
                SendMessageW(
                    child,
                    BM_SETCHECK,
                    if id & chrome::CHECKED != 0 {
                        BST_CHECKED
                    } else {
                        BST_UNCHECKED
                    } as usize,
                    0,
                );
            }
        }
        if first.is_null() && *enabled {
            first = child;
        }
        y += height + scale(4)?;
        if let Some(notice) = row.notice {
            let notice = notice.strip_suffix('\0').unwrap_or(notice);
            let notice_width = (content_width - label_inset).max(1);
            let height = label_bounds(hwnd, &caption_font, notice, notice_width)?.bottom;
            control(
                hwnd,
                &caption_font,
                notice,
                0,
                Component::Text,
                SS_LEFT | SS_NOPREFIX,
                margin + label_inset,
                y,
                notice_width,
                height,
            )?;
            y += height + scale(4)?;
        }
    }
    y += margin;
    let height = (y + height_limit - bounds.bottom).min(height_limit);
    state.content.set(y);
    state.viewport.set(height - height_limit + bounds.bottom);
    let info = SCROLLINFO {
        cbSize: u32::try_from(size_of::<SCROLLINFO>()).map_err(|_| Error::Window)?,
        fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
        nMin: 0,
        nMax: y - 1,
        nPage: u32::try_from(state.viewport.get()).unwrap_or(0),
        nPos: 0,
        ..Default::default()
    };
    // SAFETY: Resolve scrollbar visibility before measuring the final non-client width.
    unsafe {
        SetScrollInfo(hwnd, SB_VERT, &raw const info, 1);
        if GetClientRect(hwnd, &raw mut bounds) == 0 {
            return Err(Error::Placement);
        }
    }
    let width = (if has_notice {
        width
    } else {
        content_width + margin * 2 + width - bounds.right
    })
    .min(width);
    let x = at.x.clamp(area.left, area.right - width);
    let top = at.y.clamp(area.top, area.bottom - height);
    // SAFETY: The dialog and its children are live, and the placement fits the work area.
    unsafe {
        if SetWindowPos(
            hwnd,
            ptr::null_mut(),
            x,
            top,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        ) == 0
            || GetClientRect(hwnd, &raw mut bounds) == 0
        {
            return Err(Error::Placement);
        }
    }
    state.viewport.set(bounds.bottom);
    #[cfg(test)]
    if let Some(inspect) = RENDER_OBSERVER.with(Cell::get) {
        inspect(hwnd);
        return Ok(state.result.get().unwrap_or(0));
    }
    // SAFETY: Native focus and activation target this live dialog and its first button.
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(first);
    }
    let mut previous = first;
    while state.result.get().is_none() {
        let mut message = MSG::default();
        // SAFETY: The initialized message receives this thread's next native message.
        let received = unsafe { GetMessageW(&raw mut message, ptr::null_mut(), 0, 0) };
        if received == -1 {
            return Err(Error::MessageLoop);
        }
        if received == 0 {
            // SAFETY: Preserve the outer loop's quit notification.
            unsafe { PostQuitMessage(i32::try_from(message.wParam).unwrap_or(0)) };
            break;
        }
        // SAFETY: Native dialog navigation dispatches only live controls on this thread.
        if unsafe { IsDialogMessageW(hwnd, &raw mut message) } == 0 {
            unsafe {
                TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
        }
        // SAFETY: Queries copy native focus and rectangles; no application borrow is held.
        let focus = unsafe { GetFocus() };
        if focus != previous && unsafe { IsChild(hwnd, focus) } != 0 {
            previous = focus;
            let mut rect = RECT::default();
            unsafe {
                GetWindowRect(focus, &raw mut rect);
                MapWindowPoints(ptr::null_mut(), hwnd, (&raw mut rect).cast(), 2);
            }
            if rect.top < 0 {
                scroll(hwnd, &state, state.scroll.get() + rect.top);
            } else if rect.bottom > bounds.bottom {
                scroll(
                    hwnd,
                    &state,
                    state.scroll.get() + rect.bottom - bounds.bottom,
                );
            }
        }
    }
    let result = state.result.get().unwrap_or(0);
    let outside = state.outside.get();
    if outside.is_none() {
        // SAFETY: Closing with Escape or a selection returns focus to the live owner.
        unsafe {
            SetForegroundWindow(parent);
        }
    }
    drop(window);
    if let Some(outside) = outside {
        // The owner already lost activation to this owned flyout. Forward the real
        // outside activation so its normal resident/pinned dismissal policy runs.
        // SAFETY: PostMessage does not retain a borrowed pointer.
        if unsafe { PostMessageW(parent, WM_ACTIVATE, WA_INACTIVE as usize, outside as isize) } == 0
        {
            return Err(Error::MessageLoop);
        }
    } else {
        // SAFETY: Restore only a still-live child of the live owner.
        if unsafe { IsChild(parent, previous_focus) } != 0 {
            unsafe { SetFocus(previous_focus) };
        }
    }
    Ok(result)
}
