//! Native, explicitly activated sources. No source retrieval or automatic navigation.
#![allow(unsafe_code)]

use super::super::{
    app::Input,
    ask_text::RichText,
    chrome::{self, Child, Error},
    link,
    palette::palette,
    window::Theme,
};
use crate::com::{Align, Canvas, TextStyle};
use alloc::{string::String, vec::Vec};
use companion::ask::sources::Source;
use core::{fmt::Write, mem::size_of};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    UI::{
        Controls::{
            ICC_LISTVIEW_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, LVCF_TEXT,
            LVCF_WIDTH, LVCOLUMNW, LVIF_TEXT, LVIS_FOCUSED, LVIS_SELECTED, LVITEMW,
            LVM_DELETEALLITEMS, LVM_GETNEXTITEM, LVM_INSERTCOLUMNW, LVM_INSERTITEMW,
            LVM_SETBKCOLOR, LVM_SETCOLUMNWIDTH, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMSTATE,
            LVM_SETITEMTEXTW, LVM_SETTEXTBKCOLOR, LVM_SETTEXTCOLOR, LVN_ITEMACTIVATE,
            LVNI_SELECTED, LVS_EX_FULLROWSELECT, LVS_NOCOLUMNHEADER, LVS_REPORT, LVS_SHOWSELALWAYS,
            LVS_SINGLESEL, LVSCW_AUTOSIZE_USEHEADER, NMITEMACTIVATE,
        },
        Input::KeyboardAndMouse::{GetFocus, SetFocus},
        WindowsAndMessaging::{
            GetClientRect, LWA_ALPHA, SendMessageW, SetLayeredWindowAttributes, WM_SETFONT,
            WS_EX_LAYERED, WS_TABSTOP, WS_VSCROLL,
        },
    },
};

const TOGGLE: usize = 0x8120;
const LIST: usize = 0x8121;
const OPEN: usize = 0x8122;
const DETAILS: usize = 0x8123;
const COPY: usize = 0x8124;
const TARGET: usize = 0x8125;

pub(super) struct Sources {
    parent: HWND,
    toggle: Child,
    list: Child,
    actions: [Child; 3],
    details: RichText,
    entries: Vec<Source>,
    expanded: bool,
    showing_details: bool,
    width: i32,
    height: i32,
    warning: Option<&'static str>,
}

impl Sources {
    pub fn new(parent: HWND) -> Result<Self, Error> {
        let init = INITCOMMONCONTROLSEX {
            dwSize: u32::try_from(size_of::<INITCOMMONCONTROLSEX>()).map_err(|_| Error::Window)?,
            dwICC: ICC_LISTVIEW_CLASSES,
        };
        // SAFETY: The initialized structure remains live through registration.
        if unsafe { InitCommonControlsEx(&raw const init) } == 0 {
            return Err(Error::Window);
        }
        let toggle = Child::button(parent, "Sources", 0, TOGGLE)?;
        let list = Child::create(
            parent,
            windows_sys::w!("SysListView32"),
            "Sources",
            WS_TABSTOP
                | WS_VSCROLL
                | LVS_REPORT
                | LVS_NOCOLUMNHEADER
                | LVS_SINGLESEL
                | LVS_SHOWSELALWAYS,
            LIST,
            WS_EX_LAYERED,
        )?;
        // SAFETY: This thread owns the live control; the column is copied synchronously.
        unsafe {
            if SetLayeredWindowAttributes(list.0, 0, 255, LWA_ALPHA) == 0 {
                return Err(Error::Window);
            }
            for (index, name) in ["Source", "Host"].into_iter().enumerate() {
                let mut text: Vec<_> = name.encode_utf16().chain(core::iter::once(0)).collect();
                let column = LVCOLUMNW {
                    mask: LVCF_WIDTH | LVCF_TEXT,
                    cx: 200,
                    pszText: text.as_mut_ptr(),
                    ..core::mem::zeroed()
                };
                if SendMessageW(list.0, LVM_INSERTCOLUMNW, index, &raw const column as isize) == -1
                {
                    return Err(Error::Window);
                }
            }
            SendMessageW(
                list.0,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                0,
                isize::try_from(LVS_EX_FULLROWSELECT).map_err(|_| Error::Window)?,
            );
        }
        Ok(Self {
            parent,
            toggle,
            list,
            actions: [
                Child::button(parent, "Open source", 0, OPEN)?,
                Child::button(parent, "Details", 0, DETAILS)?,
                Child::button(parent, "Copy link", 0, COPY)?,
            ],
            details: RichText::new(parent, TARGET)?,
            entries: Vec::new(),
            expanded: false,
            showing_details: false,
            width: 0,
            height: 0,
            warning: None,
        })
    }

    pub fn font(&self, font: windows_sys::Win32::Graphics::Gdi::HFONT) {
        // SAFETY: Both controls are owned by this UI thread; their owner retains the font.
        unsafe {
            SendMessageW(self.list.0, WM_SETFONT, font as usize, 1);
            SendMessageW(self.details.control.0, WM_SETFONT, font as usize, 1);
        }
    }

    pub fn replace(&mut self, entries: Vec<Source>) -> Result<(), Error> {
        if self.entries == entries {
            return Ok(());
        }
        self.expanded = false;
        self.showing_details = false;
        self.warning = None;
        chrome::set_text(self.actions[1].0, "Details")?;
        // SAFETY: The live native list owns copies of all inserted text.
        unsafe {
            SendMessageW(self.list.0, LVM_DELETEALLITEMS, 0, 0);
            for (index, source) in entries.iter().enumerate() {
                let host = source.url().map_or("Unavailable", |url| url.host());
                let mut label = String::new();
                let _ = write!(label, "[{}] {}", index + 1, source.title());
                for (column, value) in [label.as_str(), host].into_iter().enumerate() {
                    let mut text = Vec::new();
                    if !crate::com::wide_into(&companion::text::neutralize(value), &mut text) {
                        return Err(Error::Window);
                    }
                    text.push(0);
                    let item = LVITEMW {
                        mask: LVIF_TEXT,
                        iItem: i32::try_from(index).map_err(|_| Error::Window)?,
                        iSubItem: i32::try_from(column).map_err(|_| Error::Window)?,
                        pszText: text.as_mut_ptr(),
                        ..core::mem::zeroed()
                    };
                    let result = SendMessageW(
                        self.list.0,
                        if column == 0 {
                            LVM_INSERTITEMW
                        } else {
                            LVM_SETITEMTEXTW
                        },
                        if column == 0 { 0 } else { index },
                        &raw const item as isize,
                    );
                    if (column == 0 && result == -1) || (column != 0 && result == 0) {
                        return Err(Error::Window);
                    }
                }
            }
            if !entries.is_empty() {
                let item = LVITEMW {
                    stateMask: LVIS_SELECTED | LVIS_FOCUSED,
                    state: LVIS_SELECTED | LVIS_FOCUSED,
                    ..core::mem::zeroed()
                };
                SendMessageW(self.list.0, LVM_SETITEMSTATE, 0, &raw const item as isize);
            }
        }
        self.entries = entries;
        self.caption()?;
        chrome::set_text(self.details.control.0, "")?;
        Ok(())
    }

    pub fn answer_bottom(&self, height: i32) -> i32 {
        height
            - if self.entries.is_empty() {
                52
            } else if self.expanded {
                Self::drawer_height(height) + 100
            } else {
                92
            }
    }

    fn drawer_height(height: i32) -> i32 {
        ((height - 216) / 3).clamp(64, 112)
    }

    pub fn owns(&self, control: HWND) -> bool {
        [self.toggle.0, self.list.0, self.details.control.0].contains(&control)
            || self.actions.iter().any(|action| action.0 == control)
    }

    fn caption(&self) -> Result<(), Error> {
        let mut caption = String::new();
        let _ = write!(
            caption,
            "{} sources ({})",
            if self.expanded { "Hide" } else { "Show" },
            self.entries.len()
        );
        chrome::set_text(self.toggle.0, &caption)
    }

    pub fn layout(
        &mut self,
        width: i32,
        height: i32,
        dpi: u32,
        fallback: HWND,
    ) -> Result<(), Error> {
        self.width = width;
        self.height = height;
        let visible = !self.entries.is_empty();
        // SAFETY: All candidate focus targets are live controls on this UI thread.
        unsafe {
            let focus = GetFocus();
            if self.owns(focus)
                && (!visible
                    || (!self.expanded && focus != self.toggle.0)
                    || (self.showing_details && focus == self.list.0)
                    || (!self.showing_details && focus == self.details.control.0))
            {
                SetFocus(if visible { self.toggle.0 } else { fallback });
            }
        }
        let top = self.header();
        chrome::place(self.toggle.0, dpi, 36, top, 196, top + 32, visible)?;
        for (index, action) in self.actions.iter().enumerate() {
            let left = width - 306 + i32::try_from(index).map_err(|_| Error::Window)? * 90;
            chrome::place(
                action.0,
                dpi,
                left,
                top,
                left + 86,
                top + 32,
                visible && self.expanded,
            )?;
        }
        chrome::place(
            self.list.0,
            dpi,
            36,
            height - 52 - Self::drawer_height(height),
            width - 36,
            height - 52,
            visible && self.expanded && !self.showing_details,
        )?;
        chrome::place(
            self.details.control.0,
            dpi,
            36,
            height - 52 - Self::drawer_height(height),
            width - 36,
            height - 52,
            visible && self.expanded && self.showing_details,
        )?;
        let mut client = RECT::default();
        // SAFETY: This UI thread owns the list and the writable client rectangle.
        unsafe {
            if GetClientRect(self.list.0, &raw mut client) == 0 {
                return Err(Error::Window);
            }
            if SendMessageW(
                self.list.0,
                LVM_SETCOLUMNWIDTH,
                0,
                isize::try_from(client.right * 2 / 3).map_err(|_| Error::Window)?,
            ) == 0
                || SendMessageW(
                    self.list.0,
                    LVM_SETCOLUMNWIDTH,
                    1,
                    isize::try_from(LVSCW_AUTOSIZE_USEHEADER).map_err(|_| Error::Window)?,
                ) == 0
            {
                return Err(Error::Window);
            }
        };
        Ok(())
    }

    fn header(&self) -> i32 {
        self.height
            - if self.expanded {
                Self::drawer_height(self.height) + 92
            } else {
                84
            }
    }

    pub fn theme(&self, theme: Theme) -> Result<(), Error> {
        let colors = palette(theme);
        let text = isize::try_from(chrome::colorref(colors.text)).map_err(|_| Error::Window)?;
        let fill = isize::try_from(chrome::colorref(colors.card)).map_err(|_| Error::Window)?;
        // SAFETY: These synchronous messages set colors on this thread's native list.
        unsafe {
            SendMessageW(self.list.0, LVM_SETTEXTCOLOR, 0, text);
            SendMessageW(self.list.0, LVM_SETBKCOLOR, 0, fill);
            SendMessageW(self.list.0, LVM_SETTEXTBKCOLOR, 0, fill);
        }
        self.details.theme(theme)
    }

    pub fn warning(&self) -> Option<&'static str> {
        self.warning
    }

    pub fn clear_warning(&mut self) {
        self.warning = None;
    }

    fn selected(&self) -> Option<usize> {
        // SAFETY: Reads the selected row of a live list without retaining a native pointer.
        let index = unsafe {
            SendMessageW(
                self.list.0,
                LVM_GETNEXTITEM,
                usize::MAX,
                isize::try_from(LVNI_SELECTED).ok()?,
            )
        };
        usize::try_from(index).ok()
    }

    fn action(&mut self, id: usize, index: Option<usize>) -> Result<(), Error> {
        self.warning = None;
        let Some(source) = index.and_then(|index| self.entries.get(index)) else {
            self.warning = Some("Select a source first");
            return Ok(());
        };
        match id {
            OPEN => match source.url() {
                Ok(url) => {
                    if link::open_source(self.parent, url).is_err() {
                        self.warning = Some("Windows could not open this source");
                    }
                }
                Err(_) => {
                    self.warning = Some("Source not opened: a valid HTTPS target is required");
                }
            },
            COPY => {
                if link::copy_source(self.parent, &source.target).is_err() {
                    self.warning = Some("Windows could not copy this link");
                }
            }
            DETAILS => {
                self.details.set_plain(&source.target)?;
                self.showing_details = !self.showing_details;
                chrome::set_text(
                    self.actions[1].0,
                    if self.showing_details {
                        "Back"
                    } else {
                        "Details"
                    },
                )?;
            }
            _ => {}
        }
        Ok(())
    }

    pub fn handle(&mut self, input: &Input) -> Result<bool, Error> {
        match input {
            Input::Command {
                id: LIST,
                notification: 0,
                control,
            } if *control == self.list.0 && self.expanded && !self.showing_details => {
                self.action(OPEN, self.selected())?;
            }
            Input::Command {
                id,
                notification: 0,
                control,
            } if *id == TOGGLE && *control == self.toggle.0 && !self.entries.is_empty() => {
                self.expanded = !self.expanded;
                self.warning = None;
            }
            Input::Command {
                id,
                notification: 0,
                control,
            } if (OPEN..=COPY).contains(id)
                && self.actions[*id - OPEN].0 == *control
                && self.expanded =>
            {
                self.action(*id, self.selected())?;
            }
            Input::Notify(header) if !header.is_null() => {
                // SAFETY: The shell forwards a native NMHDR valid for this synchronous notification.
                let header = unsafe { &**header };
                if header.hwndFrom != self.list.0
                    || header.code != LVN_ITEMACTIVATE
                    || !self.expanded
                {
                    return Ok(false);
                }
                // SAFETY: This code from our native list carries a full NMITEMACTIVATE.
                let activation = unsafe { &*core::ptr::from_ref(header).cast::<NMITEMACTIVATE>() };
                let Ok(index) = usize::try_from(activation.iItem) else {
                    return Ok(false);
                };
                self.action(OPEN, Some(index))?;
            }
            _ => return Ok(false),
        }
        self.caption()?;
        // SAFETY: Closing a pane moves focus away from hidden native controls.
        if !self.expanded && unsafe { GetFocus() } != self.toggle.0 {
            unsafe { SetFocus(self.toggle.0) };
        }
        Ok(true)
    }

    pub fn paint(&self, canvas: &mut Canvas<'_>, theme: Theme, hover: HWND, focus: HWND) {
        if self.entries.is_empty() {
            return;
        }
        let colors = palette(theme);
        let top = self.header();
        let mut caption = String::new();
        let _ = write!(
            caption,
            "{} sources ({})",
            if self.expanded { "Hide" } else { "Show" },
            self.entries.len()
        );
        let labels = [
            "Open source",
            if self.showing_details {
                "Back"
            } else {
                "Details"
            },
            "Copy link",
        ];
        for (control, label, left, right) in
            core::iter::once((self.toggle.0, caption.as_str(), 36, 196)).chain(
                self.actions
                    .iter()
                    .zip(labels)
                    .zip(0_i32..)
                    .filter(|_| self.expanded)
                    .map(|((action, label), index)| {
                        let left = self.width - 306 + index * 90;
                        (action.0, label, left, left + 86)
                    }),
            )
        {
            let bounds = [left, top, right, top + 32];
            if control == self.toggle.0 || hover == control {
                canvas.fill(
                    bounds,
                    6.0,
                    if hover == control {
                        &colors.card_hover
                    } else {
                        &colors.card
                    },
                );
            }
            if control == self.toggle.0 {
                canvas.stroke(bounds, 6.0, 1.0, &colors.divider);
            }
            canvas.text(
                label,
                bounds,
                TextStyle::Caption,
                Align::Center,
                &colors.text,
            );
            if focus == control {
                canvas.stroke(bounds, 6.0, 2.0, &colors.text);
            }
        }
    }
}
