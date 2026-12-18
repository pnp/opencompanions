//! The Calendar grid's hours for assistive technology: a named, unpainted,
//! owner-data list view (`SysListView32`, tile view) with one item per hour,
//! laid over the canvas grid. Windows provides the `List`, `ListItem` and `Scroll`
//! patterns; the item names come from the grid's own hour labels and events.
//! The view is mouse-transparent and not a tab stop, so pointer input and
//! the Tab order of the event buttons are unchanged. Both windows are layered
//! with alpha 0 (`chrome::unpainted`): nothing of them is ever composed, not
//! even the list view's own scroll bar. Its scroll origin and
//! the grid's scroll position are kept equal in both directions. The agenda
//! and the search results use a second one whose single item spans their
//! rows (`place_span`), for the same Scroll pattern.

use alloc::vec::Vec;
use core::ptr;

use companion::geometry;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, SIZE, WPARAM};
use windows_sys::Win32::UI::Controls::{
    LV_VIEW_TILE, LVCF_WIDTH, LVCOLUMNW, LVIF_TEXT, LVM_INSERTCOLUMNW, LVM_SCROLL,
    LVM_SETITEMCOUNT, LVM_SETTILEVIEWINFO, LVM_SETVIEW, LVN_ENDSCROLL, LVN_GETDISPINFOW,
    LVN_ITEMCHANGED, LVS_NOCOLUMNHEADER, LVS_OWNERDATA, LVS_REPORT, LVS_SINGLESEL,
    LVSICF_NOINVALIDATEALL, LVSICF_NOSCROLL, LVTILEVIEWINFO, LVTVIF_FIXEDSIZE, LVTVIM_COLUMNS,
    LVTVIM_TILESIZE, NMHDR, NMLVDISPINFOW,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetScrollInfo, HWND_TOP, SB_VERT, SCROLLINFO, SIF_POS,
    SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SendMessageW, SetWindowPos, SetWindowTextW, WM_ERASEBKGND, WM_NCDESTROY, WM_NCHITTEST,
    WM_NCPAINT, WM_PAINT, WS_CHILD, WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_VISIBLE,
};

const MAX_NAME: usize = 1024;

/// The list view or its label could not be created or configured.
#[derive(Debug)]
pub(super) struct Error;

/// An owned child window, destroyed on drop.
struct Owned(HWND);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: The window is a live child created by this component.
        unsafe { DestroyWindow(self.0) };
    }
}

/// Paints nothing and lets every mouse message fall through to the grid.
unsafe extern "system" fn hidden_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    match message {
        WM_PAINT => {
            super::chrome::paint_nothing(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_NCPAINT => 0,
        // HTTRANSPARENT is -1.
        WM_NCHITTEST => -1,
        WM_NCDESTROY => {
            // SAFETY: Removes this subclass from the window being destroyed.
            unsafe {
                RemoveWindowSubclass(hwnd, Some(hidden_proc), 1);
                DefSubclassProc(hwnd, message, wparam, lparam)
            }
        }
        // SAFETY: Every other message goes to the control.
        _ => unsafe { DefSubclassProc(hwnd, message, wparam, lparam) },
    }
}

fn wide(text: &str) -> Vec<u16> {
    let mut units = Vec::new();
    if !crate::com::wide_into(text, &mut units) {
        units.clear();
    }
    units.truncate(MAX_NAME - 1);
    units.push(0);
    units
}

fn child(
    parent: HWND,
    class: *const u16,
    name: &str,
    style: u32,
    id: usize,
) -> Result<Owned, Error> {
    let name = wide(name);
    // SAFETY: The class and name are NUL-terminated and outlive the call;
    // the parent is live; the menu value is a child-control identifier.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT,
            class,
            name.as_ptr(),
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
        return Err(Error);
    }
    let owned = Owned(hwnd);
    if !super::chrome::unpainted(hwnd) {
        return Err(Error);
    }
    // SAFETY: Subclasses a live child of this thread; no reference data.
    if unsafe { SetWindowSubclass(hwnd, Some(hidden_proc), 1, 0) } == 0 {
        return Err(Error);
    }
    Ok(owned)
}

/// The hour items of the grid.
pub(super) struct HourList {
    /// Declared first, so the list view is destroyed before its label.
    view: Owned,
    label: Owned,
    /// NUL-terminated item names.
    names: Vec<Vec<u16>>,
    dpi: u32,
}

impl HourList {
    /// Creates the list inside `container` with control ID `id`; the naming
    /// label uses `id + 1` and precedes it, so UI Automation names the list.
    pub(super) fn new(container: HWND, id: usize, name: &str) -> Result<Self, Error> {
        let label = child(container, windows_sys::w!("STATIC"), name, 0, id + 1)?;
        let view = child(
            container,
            windows_sys::w!("SysListView32"),
            name,
            LVS_REPORT | LVS_OWNERDATA | LVS_SINGLESEL | LVS_NOCOLUMNHEADER,
            id,
        )?;
        // First among the container's children: UI Automation lists the
        // hours before the event buttons.
        for hwnd in [view.0, label.0] {
            // SAFETY: Both are live children of this thread.
            unsafe {
                SetWindowPos(
                    hwnd,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
        }
        let column = LVCOLUMNW {
            mask: LVCF_WIDTH,
            cx: 1,
            // SAFETY: LVCOLUMNW is plain data; zero is valid for the rest.
            ..unsafe { core::mem::zeroed() }
        };
        // SAFETY: The list view is live and the column outlives the call.
        if unsafe { SendMessageW(view.0, LVM_INSERTCOLUMNW, 0, (&raw const column) as LPARAM) } < 0
        {
            return Err(Error);
        }
        // SAFETY: The list view is live; LVM_SETVIEW takes a scalar view.
        unsafe { SendMessageW(view.0, LVM_SETVIEW, LV_VIEW_TILE as WPARAM, 0) };
        Ok(Self {
            view,
            label,
            names: Vec::new(),
            dpi: 96,
        })
    }

    #[cfg_attr(not(test), allow(dead_code, reason = "Tests find the view"))]
    pub(super) const fn view(&self) -> HWND {
        self.view.0
    }

    /// Renames the list: its naming label and the view.
    pub(super) fn set_label(&self, name: &str) {
        let name = wide(name);
        for hwnd in [self.label.0, self.view.0] {
            // SAFETY: Both are live children of this thread; the name is
            // NUL-terminated and outlives the call.
            unsafe { SetWindowTextW(hwnd, name.as_ptr()) };
        }
    }

    /// Replaces the item names (one per hour; none while results show).
    pub(super) fn set_names<'a>(&mut self, names: impl Iterator<Item = &'a str>) {
        self.names.clear();
        self.names.extend(names.map(wide));
        // SAFETY: The list view is live; the count and flags are scalars.
        unsafe {
            SendMessageW(
                self.view.0,
                LVM_SETITEMCOUNT,
                self.names.len(),
                LPARAM::try_from(LVSICF_NOINVALIDATEALL | LVSICF_NOSCROLL).unwrap_or(0),
            )
        };
    }

    /// Places the list over the hour rows: `left..right` and `top..bottom`
    /// in DIPs of the container, each tile `pitch` DIPs high.
    pub(super) fn place(
        &mut self,
        dpi: u32,
        area: [i32; 4],
        pitch: i32,
        visible: bool,
    ) -> Result<(), Error> {
        let tile = geometry::scale_dips(pitch, dpi).ok_or(Error)?;
        self.place_tiles(dpi, area, tile, visible)
    }

    /// Places a list whose one item spans `span` DIPs (Calendar's agenda or
    /// results), so its scroll range is exactly `span` less the area.
    pub(super) fn place_span(
        &mut self,
        dpi: u32,
        area: [i32; 4],
        span: i32,
        visible: bool,
    ) -> Result<(), Error> {
        // A tile's view extent is 2 pixels less than its height (measured:
        // one pixel above and below), whatever its size.
        let tile = geometry::scale_dips(span, dpi).ok_or(Error)? + 2;
        self.place_tiles(dpi, area, tile, visible)
    }

    fn place_tiles(
        &mut self,
        dpi: u32,
        area: [i32; 4],
        tile: i32,
        visible: bool,
    ) -> Result<(), Error> {
        self.dpi = dpi;
        let scale = |value: i32| geometry::scale_dips(value, dpi).ok_or(Error);
        let [left, top, right, bottom] = area;
        let (x, y) = (scale(left)?, scale(top)?);
        let (width, height) = ((scale(right)? - x).max(1), (scale(bottom)? - y).max(1));
        let show = if visible {
            SWP_SHOWWINDOW
        } else {
            SWP_HIDEWINDOW
        };
        for (hwnd, h) in [(self.label.0, 1), (self.view.0, height)] {
            // SAFETY: Both are live children of this thread.
            if unsafe {
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    x,
                    y,
                    width,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE | show,
                )
            } == 0
            {
                return Err(Error);
            }
        }
        let bar = scale(20)?;
        let info = LVTILEVIEWINFO {
            cbSize: u32::try_from(core::mem::size_of::<LVTILEVIEWINFO>()).map_err(|_| Error)?,
            dwMask: LVTVIM_TILESIZE | LVTVIM_COLUMNS,
            dwFlags: LVTVIF_FIXEDSIZE,
            sizeTile: SIZE {
                cx: (width - bar).max(1),
                cy: tile.max(1),
            },
            cLines: 0,
            // SAFETY: LVTILEVIEWINFO is plain data; zero is valid for the rest.
            ..unsafe { core::mem::zeroed() }
        };
        // SAFETY: The list view is live and the structure outlives the call.
        unsafe {
            SendMessageW(
                self.view.0,
                LVM_SETTILEVIEWINFO,
                0,
                (&raw const info) as LPARAM,
            )
        };
        Ok(())
    }

    /// The vertical scroll position in pixels, as the list's Scroll pattern
    /// reports it (the view origin is one pixel lower); 0 without a range.
    fn position(&self) -> i32 {
        let mut info = SCROLLINFO {
            cbSize: u32::try_from(core::mem::size_of::<SCROLLINFO>()).unwrap_or(0),
            fMask: SIF_POS,
            // SAFETY: SCROLLINFO is plain data; zero is valid for the rest.
            ..unsafe { core::mem::zeroed() }
        };
        // SAFETY: The list view is live; the structure is a sized local.
        if unsafe { GetScrollInfo(self.view.0, SB_VERT, &raw mut info) } == 0 {
            return 0;
        }
        info.nPos
    }

    /// The scroll position, in DIPs.
    pub(super) fn origin(&self) -> i32 {
        i32::try_from(i64::from(self.position()) * 96 / i64::from(self.dpi.max(1))).unwrap_or(0)
    }

    /// Scrolls the list to `scroll` DIPs (the grid's position).
    pub(super) fn set_origin(&self, scroll: i32) {
        let Some(target) = geometry::scale_dips(scroll, self.dpi) else {
            return;
        };
        let delta = target - self.position();
        if delta != 0 {
            // SAFETY: The list view is live; LVM_SCROLL takes scalar offsets
            // (pixels in tile view).
            unsafe { SendMessageW(self.view.0, LVM_SCROLL, 0, delta as LPARAM) };
        }
    }

    /// Handles a `WM_NOTIFY` from this list. Returns the new origin (DIPs)
    /// when assistive technology or the list itself scrolled it.
    ///
    /// # Safety
    ///
    /// `header` points to the live notification structure Windows passed
    /// with `WM_NOTIFY`, valid for the duration of the call.
    pub(super) unsafe fn notify(&self, header: *const NMHDR) -> Option<i32> {
        // SAFETY: Guaranteed by the caller.
        let (from, code) = unsafe { ((*header).hwndFrom, (*header).code) };
        if from != self.view.0 {
            return None;
        }
        match code {
            LVN_GETDISPINFOW => {
                // SAFETY: LVN_GETDISPINFOW carries an NMLVDISPINFOW.
                let item = unsafe { &mut (*header.cast_mut().cast::<NMLVDISPINFOW>()).item };
                let name = usize::try_from(item.iItem)
                    .ok()
                    .and_then(|index| self.names.get(index));
                if let (Some(name), true) = (name, item.mask & LVIF_TEXT != 0) {
                    let capacity = usize::try_from(item.cchTextMax).unwrap_or(0);
                    if capacity > 0 && !item.pszText.is_null() {
                        let count = name.len().min(capacity) - 1;
                        // SAFETY: The list view supplied a buffer of
                        // `cchTextMax` units; at most capacity-1 units and a
                        // terminator are written.
                        unsafe {
                            ptr::copy_nonoverlapping(name.as_ptr(), item.pszText, count);
                            *item.pszText.add(count) = 0;
                        }
                    }
                }
                None
            }
            // A scroll, or a focus change that scrolled an hour into view.
            LVN_ENDSCROLL | LVN_ITEMCHANGED => Some(self.origin()),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn name(&self, index: usize) -> Option<alloc::string::String> {
        let name = self.names.get(index)?;
        Some(alloc::string::String::from_utf16_lossy(
            &name[..name.len() - 1],
        ))
    }
}
