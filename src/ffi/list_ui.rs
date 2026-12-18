#![allow(unsafe_code)]
//! Draws the shared list (`companion::list`) with the Direct2D canvas. For
//! keyboard and UI Automation, each list is one native virtual list view
//! (`SysListView32`, `LVS_OWNERDATA`) in tile view with one full-width tile
//! per row, laid over the drawn rows: Windows supplies the `List` and
//! `ListItem` roles (report view would be a data grid), full item names,
//! position and total, selection, the Scroll pattern and
//! arrow/Home/End/Page keys. The
//! list view paints nothing; the canvas draws every pixel. A label just
//! before it in Z order names the list (docs/files-design.md,
//! docs/people-design.md, docs/accessibility.md).

use alloc::string::String;
use alloc::vec::Vec;
use core::ptr;

use companion::files::Kind;
use companion::geometry;
use companion::list::{Focus, Key, Leading, List, Row, Text};
use companion::presence::Presence;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows_sys::Win32::UI::Controls::{
    HIMAGELIST, ILC_COLOR32, ImageList_Create, ImageList_Destroy, LV_VIEW_TILE, LVCF_WIDTH,
    LVCOLUMNW, LVIF_STATE, LVIF_TEXT, LVIS_FOCUSED, LVIS_SELECTED, LVITEMW, LVM_ENSUREVISIBLE,
    LVM_GETITEMRECT, LVM_GETNEXTITEM, LVM_GETORIGIN, LVM_INSERTCOLUMNW, LVM_SCROLL,
    LVM_SETIMAGELIST, LVM_SETITEMCOUNT, LVM_SETITEMSTATE, LVM_SETTILEVIEWINFO, LVM_SETVIEW,
    LVN_GETDISPINFOW, LVN_ITEMCHANGED, LVN_KEYDOWN, LVNI_FOCUSED, LVS_NOCOLUMNHEADER,
    LVS_OWNERDATA, LVS_REPORT, LVS_SHOWSELALWAYS, LVS_SINGLESEL, LVSICF_NOINVALIDATEALL,
    LVSICF_NOSCROLL, LVSIL_SMALL, LVTILEVIEWINFO, LVTVIF_FIXEDSIZE, LVTVIM_COLUMNS,
    LVTVIM_TILESIZE, NM_CLICK, NM_RETURN, NMHDR, NMITEMACTIVATE, NMLISTVIEW, NMLVDISPINFOW,
    NMLVKEYDOWN,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, VK_DOWN, VK_END, VK_HOME, VK_NEXT, VK_PRIOR, VK_SPACE, VK_UP,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetCursorPos, GetParent, PostMessageW, SET_WINDOW_POS_FLAGS,
    SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SendMessageW, SetWindowPos, WM_ERASEBKGND,
    WM_NCDESTROY, WM_NCHITTEST, WM_NCPAINT, WM_PAINT, WM_SYSKEYDOWN, WS_CHILD, WS_EX_LAYERED,
    WS_EX_TRANSPARENT, WS_TABSTOP, WS_VISIBLE,
};

use super::motion;
use crate::com::{Image, Rect};
use companion::motion::{Fade, Scroll};

#[path = r"list_ui\paint.rs"]
mod paint;

pub(super) use super::palette::avatar_colors;
#[cfg(test)]
#[allow(unused_imports, reason = "Only some test harnesses use this helper")]
pub(super) use paint::kind_color;
#[cfg(feature = "people")]
#[cfg_attr(
    test,
    allow(unused_imports, reason = "Only some test harnesses use these helpers")
)]
pub(super) use paint::{paint_avatar, paint_badge};
#[cfg(feature = "files")]
pub(super) use paint::{paint_sensitivity_shield, shield_rect};

/// Posted to the parent with a navigation virtual key in `wparam`, for
/// example Down from the search field.
/// Distinct from every other private message of the window (see the
/// uniqueness test in `tests/shell_boundary.rs`).
pub(super) const LIST_KEY_MESSAGE: u32 = 0x8011;
/// Alt+Up or Alt+Down in a list (reorder): `wparam` is the key, `lparam`
/// the list view. Posted to the list's parent.
#[cfg_attr(not(feature = "people"), allow(dead_code, reason = "Used by People"))]
pub(super) const LIST_MOVE_MESSAGE: u32 = 0x8012;
/// Segoe Fluent Icons for the row quick actions.
const LINK_GLYPH: &str = "\u{e71b}";
const MORE_GLYPH: &str = "\u{e712}";
const CHAT_GLYPH: &str = "\u{e8bd}";
const DOCUMENT_GLYPH: &str = "\u{e8a5}";
const PERSON_GLYPH: &str = "\u{e77b}";
/// The longest accessible name handed to the list view, in UTF-16 units.
const MAX_NAME: usize = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Error;

/// The row style of an app.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Style {
    /// Rows with a 48-DIP file tile (the shell's file-type icon) and an
    /// open affordance (docs/visual-spec.md section 4).
    #[cfg_attr(not(feature = "files"), allow(dead_code, reason = "Used by Files"))]
    Files,
    /// Rows with a 48-DIP avatar: the photo, else initials (section 3).
    #[cfg_attr(not(feature = "people"), allow(dead_code, reason = "Used by People"))]
    People,
    /// Files' person search: People's avatar rows without quick actions
    /// (choosing a row is the only action).
    #[cfg_attr(not(feature = "files"), allow(dead_code, reason = "Used by Files"))]
    Picker,
}

/// One quick action: its glyph and its span from the row's right edge
/// (`right - from` to `right - to`).
struct Quick {
    glyph: &'static str,
    from: i32,
    to: i32,
}

const FILES_QUICK: [Quick; 1] = [Quick {
    glyph: LINK_GLYPH,
    from: 44,
    to: 12,
}];

/// Chat and the remaining person actions; the row itself opens the card.
const PEOPLE_QUICK: [Quick; 2] = [
    Quick {
        glyph: CHAT_GLYPH,
        from: 80,
        to: 48,
    },
    Quick {
        glyph: MORE_GLYPH,
        from: 44,
        to: 12,
    },
];

impl Style {
    const fn quick(self) -> &'static [Quick] {
        match self {
            Self::Files => &FILES_QUICK,
            Self::People => &PEOPLE_QUICK,
            Self::Picker => &[],
        }
    }

    /// Where a row's text ends when it shows quick actions.
    const fn quick_width(self) -> i32 {
        match self {
            Self::Files => 48,
            Self::People => 84,
            Self::Picker => 12,
        }
    }

    /// Files: padding 10, tile 48, padding 10. People: border 1, padding
    /// 9, avatar 48, padding 9, border 1. Both are 68 DIPs.
    const fn row_height(self) -> i32 {
        let _ = self;
        68
    }
}

/// What a list view notification asks of the app.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Notice {
    /// Nothing to do.
    None,
    /// Focus, selection or scroll changed: repaint.
    Changed,
    /// Activate the row (Enter, Space or a click).
    Activate(usize),
    /// Up from the first row: return focus to the search field.
    ToSearch,
    /// A row's quick action was clicked, by [`Style::quick`] index. Files:
    /// 0 Copy link. People: 0 chat, 1 "…".
    Quick(usize, u8),
}

/// An owned child window, destroyed on drop.
struct Owned(HWND);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: The window is a live child created by this component.
        unsafe { DestroyWindow(self.0) };
    }
}

/// The image list that sets the list view's row height.
struct Images(HIMAGELIST);

impl Drop for Images {
    fn drop(&mut self) {
        // SAFETY: The list view no longer uses it (destroyed first, or the
        // replacement was installed); the handle is owned here.
        unsafe { ImageList_Destroy(self.0) };
    }
}

/// The list view paints nothing and lets mouse input reach it; the canvas
/// below draws the rows.
unsafe extern "system" fn view_proc(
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
        WM_SYSKEYDOWN if wparam == usize::from(VK_UP) || wparam == usize::from(VK_DOWN) => {
            // SAFETY: Posts scalars and this live window's handle to its
            // live parent on the same thread.
            unsafe { PostMessageW(GetParent(hwnd), LIST_MOVE_MESSAGE, wparam, hwnd as LPARAM) };
            0
        }
        WM_NCDESTROY => {
            // SAFETY: Removes this subclass from the window being destroyed.
            unsafe {
                RemoveWindowSubclass(hwnd, Some(view_proc), 1);
                DefSubclassProc(hwnd, message, wparam, lparam)
            }
        }
        // SAFETY: Every other message goes to the list view.
        _ => unsafe { DefSubclassProc(hwnd, message, wparam, lparam) },
    }
}

/// The label names the list for UI Automation and is never hit-tested.
unsafe extern "system" fn label_proc(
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
        // HTTRANSPARENT is -1.
        WM_NCHITTEST => -1,
        WM_NCDESTROY => {
            // SAFETY: Removes this subclass from the window being destroyed.
            unsafe {
                RemoveWindowSubclass(hwnd, Some(label_proc), 1);
                DefSubclassProc(hwnd, message, wparam, lparam)
            }
        }
        // SAFETY: Every other message goes to the static control.
        _ => unsafe { DefSubclassProc(hwnd, message, wparam, lparam) },
    }
}

/// The client point of a mouse message's `lparam` (signed words).
pub(super) fn point(lparam: LPARAM) -> (i32, i32) {
    // The masked word always fits; the bytes reinterpret it as signed.
    let low = |value: isize| {
        let word = u16::try_from(value & 0xffff).unwrap_or(0);
        i32::from(i16::from_ne_bytes(word.to_ne_bytes()))
    };
    (low(lparam), low(lparam >> 16))
}

/// The list key for a virtual key code.
#[allow(dead_code, reason = "Used by People and the tests")]
pub(super) fn key(virtual_key: usize) -> Option<Key> {
    let code = u16::try_from(virtual_key).ok()?;
    Some(match code {
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        _ => return None,
    })
}

fn wide(text: &str) -> Vec<u16> {
    let mut units = Vec::new();
    if !crate::com::wide_into(text, &mut units) {
        units.clear();
    }
    units.truncate(MAX_NAME);
    units.push(0);
    units
}

/// Creates a proxy child: layered with alpha 0 (`chrome::unpainted`), so it
/// is never composed, scroll bar included, and click-through
/// (`WS_EX_TRANSPARENT`), so pointer input reaches the canvas, which hit-tests
/// the rows itself (`hover_cursor`, `click_at`).
fn child(
    parent: HWND,
    class: *const u16,
    name: &[u16],
    style: u32,
    id: usize,
) -> Result<Owned, Error> {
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
    if super::chrome::unpainted(hwnd) {
        Ok(owned)
    } else {
        Err(Error)
    }
}

/// The list area and its rows, in DIPs of the parent's client area.
pub(super) struct ListUi {
    parent: HWND,
    style: Style,
    list: List,
    /// Declared before `images`, so the list view is destroyed first.
    view: Owned,
    label: Owned,
    images: Images,
    /// NUL-terminated accessible names of the visible rows.
    names: Vec<Vec<u16>>,
    area: Rect,
    dpi: u32,
    /// File-type icons by `Kind` (Files), from the shell.
    icons: Vec<Option<Image>>,
    /// Fluent CDN artwork by asset name, populated asynchronously.
    #[cfg(any(feature = "files", feature = "people"))]
    file_icons: Vec<(String, Image)>,
    /// Assets already attempted during this window's lifetime.
    #[cfg(any(feature = "files", feature = "people"))]
    attempted_icons: Vec<String>,
    /// Windows associations for extensions in the current file list.
    #[cfg(any(feature = "files", feature = "people"))]
    shell_icons: Vec<(String, ShellIcon)>,
    /// The current query, whose words are drawn bold in Files' names.
    query: String,
    /// The pointer in parent DIPs (Files' quick actions and label tooltips).
    pointer: Option<(i32, i32)>,
    /// Each painted sensitivity shield (row position, parent DIPs), for the
    /// label tooltip's hit test; the name before it is measured in paint.
    #[cfg(feature = "files")]
    shields: core::cell::RefCell<Vec<(usize, Rect)>>,
    /// Hidden lists are out of the UIA tree and neither paint nor hit-test
    /// (Files' details view).
    hidden: bool,
    /// The hover card's fade in and out (docs/ux-spec.md, "Motion").
    fade: Fade<usize>,
    /// A wheel scroll gliding to its target.
    glide: Scroll,
    /// The primary button is down on the hovered quick action.
    pressed: bool,
}

#[cfg(any(feature = "files", feature = "people"))]
enum ShellIcon {
    Pending,
    Loaded(Option<Image>),
}

/// Decoded photos and presence by stable ID, shared by every list of a
/// window and passed to `ListUi::paint` (one copy per person, whichever list
/// shows it).
#[derive(Default)]
pub(super) struct Photos(Vec<(String, Image)>, Vec<(String, Presence)>);

/// Photos kept decoded in memory (about 9 KB each at 48 pixels).
const MAX_PHOTOS: usize = companion::photos::MAX_PHOTOS;

impl Photos {
    /// Shows `image` as the avatar of `id`; the oldest goes past the cap.
    #[cfg_attr(not(feature = "people"), allow(dead_code, reason = "People's photos"))]
    pub(super) fn set(&mut self, id: &str, image: Image) {
        self.0.retain(|(known, _)| known != id);
        if self.0.len() == MAX_PHOTOS {
            self.0.remove(0);
        }
        self.0.push((String::from(id), image));
    }

    pub(super) fn get(&self, id: &str) -> Option<&Image> {
        self.0
            .iter()
            .find(|(known, _)| known == id)
            .map(|(_, image)| image)
    }

    #[cfg_attr(not(feature = "people"), allow(dead_code, reason = "People's photos"))]
    pub(super) fn clear(&mut self) {
        self.0.clear();
        self.1.clear();
    }

    #[cfg_attr(
        not(feature = "people"),
        allow(dead_code, reason = "People's presence")
    )]
    pub(super) fn clear_presence(&mut self) {
        self.1.clear();
    }

    /// Stops showing a photo for `id` (Graph says it has none).
    #[cfg_attr(not(feature = "people"), allow(dead_code, reason = "People's photos"))]
    pub(super) fn remove(&mut self, id: &str) {
        self.0.retain(|(known, _)| known != id);
    }

    #[cfg_attr(
        not(feature = "people"),
        allow(dead_code, reason = "People's presence")
    )]
    pub(super) fn set_presence(&mut self, ids: &[String], presence: Vec<(String, Presence)>) {
        self.1
            .retain(|(key, _)| !ids.iter().any(|id| id.eq_ignore_ascii_case(key)));
        for (id, state) in presence {
            self.1.retain(|(key, _)| !key.eq_ignore_ascii_case(&id));
            self.1.push((id, state));
        }
    }

    pub(super) fn presence(&self, id: &str) -> Option<Presence> {
        self.1
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(id))
            .map(|(_, presence)| *presence)
    }
}

fn kind_icons() -> Vec<Option<Image>> {
    [
        Kind::Word,
        Kind::Excel,
        Kind::PowerPoint,
        Kind::Pdf,
        Kind::Other,
    ]
    .into_iter()
    .map(shell_icon)
    .collect()
}

/// The shell's icon for a file kind, by a representative extension only:
/// `SHGFI_USEFILEATTRIBUTES` never touches a file. `None` falls back to
/// the coloured glyph, also when no app is registered for an Office or PDF
/// type: Windows then has only its generic page, and the glyph says more.
pub(super) fn shell_icon(kind: Kind) -> Option<Image> {
    let name: *const u16 = match kind {
        Kind::Word => windows_sys::w!(".docx"),
        Kind::Excel => windows_sys::w!(".xlsx"),
        Kind::PowerPoint => windows_sys::w!(".pptx"),
        Kind::Pdf => windows_sys::w!(".pdf"),
        Kind::Other => windows_sys::w!("file"),
    };
    if kind != Kind::Other {
        use windows_sys::Win32::System::Registry::{
            HKEY_CLASSES_ROOT, RRF_RT_REG_SZ, RegGetValueW,
        };
        // SAFETY: The key name is a static NUL-terminated string; null
        // value name, type and data only ask whether a default value exists.
        let registered = unsafe {
            RegGetValueW(
                HKEY_CLASSES_ROOT,
                name,
                ptr::null(),
                RRF_RT_REG_SZ,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        } == 0;
        if !registered {
            return None;
        }
    }
    shell_icon_for_name(name)
}

fn shell_icon_for_name(name: *const u16) -> Option<Image> {
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    use windows_sys::Win32::UI::Shell::{
        SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
    };
    // SAFETY: SHFILEINFOW is plain data; zero is valid for every member.
    let mut info: SHFILEINFOW = unsafe { core::mem::zeroed() };
    let size = u32::try_from(core::mem::size_of::<SHFILEINFOW>()).ok()?;
    // SAFETY: The name is a static NUL-terminated string; the output is a
    // writable local of the size passed; no file is opened.
    let found = unsafe {
        SHGetFileInfoW(
            name,
            FILE_ATTRIBUTE_NORMAL,
            &raw mut info,
            size,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
        )
    };
    if found == 0 || info.hIcon.is_null() {
        return None;
    }
    let image = crate::com::image::from_icon(info.hIcon).ok();
    // SAFETY: The icon was created for this call and is destroyed once.
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(info.hIcon) };
    image
}

/// Resolves an extension on a worker thread without accessing a file.
#[cfg(any(feature = "files", feature = "people"))]
pub(super) fn associated_icon(extension: &str) -> Option<Image> {
    if extension.is_empty()
        || extension.len() > 32
        || !extension
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return None;
    }
    // SAFETY: This worker owns its COM initialization.
    let status = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    };
    if status < 0 {
        super::chrome::diagnostic(
            c"OpenCompanion: shell icon COM initialization failed."
                .as_ptr()
                .cast(),
        );
        return None;
    }
    let name: Vec<u16> = core::iter::once(u16::from(b'.'))
        .chain(extension.encode_utf16())
        .chain(Some(0))
        .collect();
    let image = shell_icon_for_name(name.as_ptr());
    // SAFETY: Balances the successful COM initialization above.
    unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    if image.is_none() {
        super::chrome::diagnostic(c"OpenCompanion: shell icon lookup failed.".as_ptr().cast());
    }
    image
}

impl ListUi {
    /// Creates the named list view with control ID `id` (the label uses
    /// `id + 1`).
    pub(super) fn new(
        parent: HWND,
        style: Style,
        area: Rect,
        dpi: u32,
        id: usize,
        name: &str,
    ) -> Result<Self, Error> {
        let label = child(parent, windows_sys::w!("STATIC"), &wide(name), 0, id + 1)?;
        let view = child(
            parent,
            windows_sys::w!("SysListView32"),
            &wide(name),
            WS_TABSTOP
                | LVS_REPORT
                | LVS_OWNERDATA
                | LVS_SINGLESEL
                | LVS_SHOWSELALWAYS
                | LVS_NOCOLUMNHEADER,
            id,
        )?;
        // SAFETY: Subclasses live children of this thread; no reference data.
        let subclassed = unsafe {
            SetWindowSubclass(view.0, Some(view_proc), 1, 0) != 0
                && SetWindowSubclass(label.0, Some(label_proc), 1, 0) != 0
        };
        if !subclassed {
            return Err(Error);
        }
        let column = LVCOLUMNW {
            mask: LVCF_WIDTH,
            cx: 1,
            // SAFETY: LVCOLUMNW is plain data; zero is valid for every
            // remaining member.
            ..unsafe { core::mem::zeroed() }
        };
        // SAFETY: The list view is live and the column outlives the call.
        if unsafe { SendMessageW(view.0, LVM_INSERTCOLUMNW, 0, (&raw const column) as LPARAM) } < 0
        {
            return Err(Error);
        }
        // SAFETY: The list view is live; LVM_SETVIEW takes a scalar view.
        unsafe { SendMessageW(view.0, LVM_SETVIEW, LV_VIEW_TILE as WPARAM, 0) };
        let images = Self::images(style, dpi)?;
        let ui = Self {
            parent,
            style,
            list: List::new(style.row_height(), area[3] - area[1]),
            view,
            label,
            images,
            names: Vec::new(),
            area,
            dpi,
            icons: if style == Style::Files {
                kind_icons()
            } else {
                Vec::new()
            },
            #[cfg(any(feature = "files", feature = "people"))]
            file_icons: Vec::new(),
            #[cfg(any(feature = "files", feature = "people"))]
            attempted_icons: Vec::new(),
            #[cfg(any(feature = "files", feature = "people"))]
            shell_icons: Vec::new(),
            query: String::new(),
            pointer: None,
            #[cfg(feature = "files")]
            shields: core::cell::RefCell::default(),
            hidden: false,
            fade: Fade::new(),
            glide: Scroll::new(),
            pressed: false,
        };
        ui.install_images();
        ui.position()?;
        Ok(ui)
    }

    /// A one-pixel-wide image list whose height sets the row height.
    fn images(style: Style, dpi: u32) -> Result<Images, Error> {
        let height = geometry::scale_dips(style.row_height(), dpi).ok_or(Error)?;
        // SAFETY: Creates an empty image list with scalar parameters.
        let images = unsafe { ImageList_Create(1, height, ILC_COLOR32, 0, 1) };
        if images == 0 {
            Err(Error)
        } else {
            Ok(Images(images))
        }
    }

    fn install_images(&self) {
        // SAFETY: Both handles are live; the image list outlives the view.
        unsafe {
            SendMessageW(
                self.view.0,
                LVM_SETIMAGELIST,
                LVSIL_SMALL as WPARAM,
                self.images.0 as LPARAM,
            )
        };
    }

    /// The list view window (a single tab stop).
    #[allow(dead_code, reason = "Used by People and the tests")]
    pub(super) const fn view(&self) -> HWND {
        self.view.0
    }

    pub(super) const fn list(&self) -> &List {
        &self.list
    }

    #[cfg(any(feature = "files", feature = "people"))]
    pub(super) fn file_icon(
        &self,
        extension: &str,
        kind: companion::files::Kind,
    ) -> Option<&Image> {
        self.file_icons
            .iter()
            .find(|(asset, _)| asset.as_str() == companion::files::icon_asset(extension))
            .map(|(_, image)| image)
            .or_else(|| {
                self.shell_icons
                    .iter()
                    .find(|(known, _)| known == extension)
                    .and_then(|(_, icon)| match icon {
                        ShellIcon::Loaded(image) => image.as_ref(),
                        ShellIcon::Pending => None,
                    })
            })
            .or_else(|| self.icons.get(kind as usize)?.as_ref())
    }

    /// Schedules at most 16 Windows association lookups at a time.
    #[cfg(any(feature = "files", feature = "people"))]
    pub(super) fn shell_icon_requests(&mut self) -> Vec<String> {
        let pending = self
            .shell_icons
            .iter()
            .filter(|(_, icon)| matches!(icon, ShellIcon::Pending))
            .count();
        let mut requests = Vec::new();
        for row in self.list.visible() {
            if let Leading::File { extension, .. } = &row.leading {
                if extension.is_empty()
                    || self.shell_icons.iter().any(|(known, _)| known == extension)
                {
                    continue;
                }
                if pending + requests.len() == 16 {
                    break;
                }
                self.shell_icons
                    .push((extension.clone(), ShellIcon::Pending));
                requests.push(extension.clone());
            }
        }
        requests
    }

    #[cfg(any(feature = "files", feature = "people"))]
    pub(super) fn apply_shell_icon(&mut self, extension: &str, image: Option<Image>) -> bool {
        let Some(index) = self
            .shell_icons
            .iter()
            .position(|(known, _)| known == extension)
        else {
            return false;
        };
        if !self.list.visible().any(|row| {
            matches!(&row.leading, Leading::File { extension: known, .. } if known == extension)
        }) {
            self.shell_icons.remove(index);
            return false;
        }
        let changed = image.is_some();
        self.shell_icons[index].1 = ShellIcon::Loaded(image);
        changed
    }

    /// Asset names missing from the current file rows and not already attempted.
    #[cfg(any(feature = "files", feature = "people"))]
    pub(super) fn file_icon_requests(&mut self) -> Vec<String> {
        let assets: Vec<String> = self
            .list
            .visible()
            .filter_map(|row| match &row.leading {
                Leading::File { extension, .. } => {
                    Some(String::from(companion::files::icon_asset(extension)))
                }
                Leading::Avatar { .. } => None,
            })
            .collect();
        let mut requests = Vec::new();
        for asset in assets {
            if self.file_icons.iter().any(|(known, _)| known == &asset)
                || self.attempted_icons.contains(&asset)
            {
                continue;
            }
            if !requests.contains(&asset) {
                if requests.len() == 16 {
                    break;
                }
                self.attempted_icons.push(asset.clone());
                requests.push(asset);
            }
        }
        requests
    }

    /// Installs a decoded CDN icon, keeping the shell icon as its fallback.
    #[cfg(any(feature = "files", feature = "people"))]
    pub(super) fn apply_file_icon(&mut self, asset: &str, bytes: &[u8]) -> bool {
        let Ok(image) = crate::com::decode(bytes) else {
            return false;
        };
        self.file_icons.retain(|(known, _)| known != asset);
        self.file_icons.push((String::from(asset), image));
        true
    }

    fn picture<'a>(&'a self, row: &Row, photos: &'a Photos) -> Option<&'a Image> {
        match &row.leading {
            Leading::File { kind, extension } => {
                #[cfg(any(feature = "files", feature = "people"))]
                {
                    self.file_icon(extension, *kind)
                }
                #[cfg(not(any(feature = "files", feature = "people")))]
                {
                    let _ = extension;
                    self.icons.get(*kind as usize)?.as_ref()
                }
            }
            Leading::Avatar { .. } => photos.get(&row.id),
        }
    }

    /// Replaces the rows (local tier, then server tier). A refresh keeps
    /// focus on a surviving row.
    #[cfg_attr(not(feature = "files"), allow(dead_code, reason = "Used by Files"))]
    pub(super) fn set_rows(
        &mut self,
        local: Vec<Row>,
        server: Vec<Row>,
        query: &str,
        text: &impl Text,
    ) -> Result<(), Error> {
        {
            self.query.clear();
            self.query.push_str(query);
        }
        self.list.set_rows(local, server, query, text);
        if self.icons.is_empty()
            && self
                .list
                .visible()
                .any(|row| matches!(row.leading, Leading::File { .. }))
        {
            self.icons = kind_icons();
        }
        #[cfg(any(feature = "files", feature = "people"))]
        self.shell_icons.retain(|(extension, icon)| {
            matches!(icon, ShellIcon::Pending) || self.list.visible().any(|row| {
                matches!(&row.leading, Leading::File { extension: known, .. } if known == extension)
            })
        });
        self.sync()
    }

    /// People: replaces the rows with a local tier the caller already
    /// matched (word starts across several fields, `search::Locale::
    /// matches_words`) and the server tier, so the list does not filter
    /// them again; `query` only marks the names. `reset` (a query change)
    /// clears the selection; otherwise focus stays on a surviving row.
    #[cfg_attr(not(feature = "people"), allow(dead_code, reason = "Used by People"))]
    pub(super) fn set_matched(
        &mut self,
        local: Vec<Row>,
        server: Vec<Row>,
        query: &str,
        text: &impl Text,
        reset: bool,
    ) -> Result<(), Error> {
        {
            self.query.clear();
            self.query.push_str(query);
        }
        self.list.set_rows(local, server, "", text);
        if reset {
            self.list.set_filter("", text);
        }
        self.sync()
    }

    /// Filters for a changed query; the selection resets to none.
    #[cfg_attr(not(feature = "files"), allow(dead_code, reason = "Used by Files"))]
    pub(super) fn set_filter(&mut self, query: &str, text: &impl Text) -> Result<(), Error> {
        {
            self.query.clear();
            self.query.push_str(query);
        }
        self.list.set_filter(query, text);
        self.sync()
    }

    /// Hands the model's rows, focus and scroll to the list view. The rows
    /// changed: a hover card shows at once and a wheel glide stops.
    fn sync(&mut self) -> Result<(), Error> {
        self.fade.reset(self.list.hover());
        self.glide.stop();
        self.names = self
            .list
            .visible()
            .map(|row| wide(&row.accessible_name()))
            .collect();
        // SAFETY: The list view is live; the flags keep its scroll position.
        unsafe {
            SendMessageW(
                self.view.0,
                LVM_SETITEMCOUNT,
                self.names.len(),
                LPARAM::try_from(LVSICF_NOSCROLL | LVSICF_NOINVALIDATEALL).unwrap_or(0),
            )
        };
        let focused = match self.list.focus() {
            Focus::Row(position) => Some(position),
            Focus::Search => None,
        };
        self.set_state(focused);
        self.position()
    }

    /// Moves the list view's focus and selection to `position` (or clears
    /// them) and scrolls it into view.
    fn set_state(&mut self, position: Option<usize>) {
        let mask = LVIS_FOCUSED | LVIS_SELECTED;
        let clear = LVITEMW {
            mask: LVIF_STATE,
            stateMask: mask,
            // SAFETY: LVITEMW is plain data; zero is valid for the rest.
            ..unsafe { core::mem::zeroed() }
        };
        // SAFETY: The list view is live; WPARAM -1 applies to every item.
        unsafe {
            SendMessageW(
                self.view.0,
                LVM_SETITEMSTATE,
                usize::MAX,
                (&raw const clear) as LPARAM,
            )
        };
        if let Some(position) = position {
            let set = LVITEMW {
                mask: LVIF_STATE,
                state: mask,
                stateMask: mask,
                // SAFETY: As above.
                ..unsafe { core::mem::zeroed() }
            };
            // SAFETY: The list view is live; the item index is in range.
            unsafe {
                SendMessageW(
                    self.view.0,
                    LVM_SETITEMSTATE,
                    position,
                    (&raw const set) as LPARAM,
                );
                SendMessageW(self.view.0, LVM_ENSUREVISIBLE, position, 0);
            }
        }
        self.follow_view();
    }

    /// Takes the list view's scroll origin as the canvas scroll position.
    fn follow_view(&mut self) {
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: The list view is live; the point is a local out-parameter.
        unsafe { SendMessageW(self.view.0, LVM_GETORIGIN, 0, (&raw mut origin) as LPARAM) };
        let target =
            i32::try_from(i64::from(origin.y) * 96 / i64::from(self.dpi.max(1))).unwrap_or(0);
        self.list.scroll_by(target - self.list.scroll());
    }

    /// One tile per row: the tile is as wide as the list and one row high.
    fn set_tiles(&self, width: i32) -> Result<(), Error> {
        let height = geometry::scale_dips(self.style.row_height(), self.dpi).ok_or(Error)?;
        let info = LVTILEVIEWINFO {
            cbSize: u32::try_from(core::mem::size_of::<LVTILEVIEWINFO>()).map_err(|_| Error)?,
            dwMask: LVTVIM_TILESIZE | LVTVIM_COLUMNS,
            dwFlags: LVTVIF_FIXEDSIZE,
            sizeTile: SIZE {
                cx: width.max(1),
                cy: height,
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

    /// Places the label and list view over the list area.
    pub(super) fn position(&self) -> Result<(), Error> {
        let scale = |value: i32| geometry::scale_dips(value, self.dpi).ok_or(Error);
        let (left, top) = (scale(self.area[0])?, scale(self.area[1])?);
        let (width, height) = (scale(self.area[2])? - left, scale(self.area[3])? - top);
        for (hwnd, h) in [(self.label.0, 1), (self.view.0, height.max(1))] {
            // SAFETY: Both are live children of this thread.
            let placed = unsafe {
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    left,
                    top,
                    width.max(1),
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE | self.show_flag(),
                )
            };
            if placed == 0 {
                return Err(Error);
            }
        }
        // The vertical scroll bar is invisible but still takes its width.
        let bar = geometry::scale_dips(20, self.dpi).ok_or(Error)?;
        self.set_tiles(width - bar)
    }

    const fn show_flag(&self) -> SET_WINDOW_POS_FLAGS {
        if self.hidden {
            windows_sys::Win32::UI::WindowsAndMessaging::SWP_HIDEWINDOW
        } else {
            SWP_SHOWWINDOW
        }
    }

    /// Renames the list (its naming label and the proxy's window text).
    #[cfg_attr(not(feature = "people"), allow(dead_code, reason = "Used by People"))]
    pub(super) fn set_name(&self, name: &str) {
        let text = wide(name);
        // SAFETY: Both are live children of this thread; the text is
        // NUL-terminated and outlives the calls.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SetWindowTextW(
                self.label.0,
                text.as_ptr(),
            );
            windows_sys::Win32::UI::WindowsAndMessaging::SetWindowTextW(self.view.0, text.as_ptr());
        }
    }

    /// Shows or hides the list (its proxy leaves the UIA tree when hidden).
    pub(super) fn set_shown(&mut self, shown: bool) -> Result<(), Error> {
        if self.hidden != shown {
            return Ok(());
        }
        self.hidden = !shown;
        if self.hidden {
            self.list.hover_at(None);
            self.fade.reset(None);
            self.pointer = None;
            self.pressed = false;
        }
        self.position()
    }

    /// Moves the list area (DIPs) and DPI, for a layout change.
    pub(super) fn layout(&mut self, area: Rect, dpi: u32) -> Result<(), Error> {
        self.area = area;
        if dpi != self.dpi {
            self.dpi = dpi;
            let images = Self::images(self.style, dpi)?;
            self.images = images;
            self.install_images();
        }
        self.list.set_viewport(area[3] - area[1]);
        self.position()
    }

    /// Focuses the first row (Down from the search field). Returns whether
    /// there was a row.
    pub(super) fn focus_first(&mut self) -> bool {
        if self.list.key(Key::Down) != Focus::Row(0) {
            return false;
        }
        self.set_state(Some(0));
        // SAFETY: The list view is a live child of this thread.
        unsafe { SetFocus(self.view.0) };
        true
    }

    /// Focuses and selects row `position` and gives the list keyboard
    /// focus (after a reorder moved the focused row).
    #[cfg_attr(not(feature = "people"), allow(dead_code, reason = "Used by People"))]
    pub(super) fn focus_row(&mut self, position: usize) {
        if self.list.select(position) {
            self.set_state(Some(position));
            // SAFETY: The list view is a live child of this thread.
            unsafe { SetFocus(self.view.0) };
        }
    }

    /// The focused row, if any.
    #[cfg_attr(not(feature = "people"), allow(dead_code, reason = "Used by People"))]
    pub(super) fn focused(&self) -> Option<&Row> {
        match self.list.focus() {
            Focus::Row(position) => self.list.row(position),
            Focus::Search => None,
        }
    }

    /// Handles a `WM_NOTIFY` from this list's view. `header` must be the
    /// notification's `lparam`.
    ///
    /// # Safety
    ///
    /// `header` points to the live notification structure Windows passed
    /// with `WM_NOTIFY`, valid for the duration of the call.
    pub(super) unsafe fn notify(&mut self, header: *const NMHDR) -> Notice {
        // SAFETY: Guaranteed by the caller.
        let code = unsafe { (*header).code };
        if unsafe { (*header).hwndFrom } != self.view.0 {
            return Notice::None;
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
                Notice::None
            }
            LVN_ITEMCHANGED => {
                // SAFETY: LVN_ITEMCHANGED carries an NMLISTVIEW.
                let change = unsafe { &*header.cast::<NMLISTVIEW>() };
                let gained =
                    change.uNewState & LVIS_FOCUSED != 0 && change.uOldState & LVIS_FOCUSED == 0;
                if let (true, Ok(position)) = (gained, usize::try_from(change.iItem)) {
                    self.list.select(position);
                }
                self.follow_view();
                Notice::Changed
            }
            LVN_KEYDOWN => {
                // SAFETY: LVN_KEYDOWN carries an NMLVKEYDOWN.
                let key = unsafe { (*header.cast::<NMLVKEYDOWN>()).wVKey };
                let focused = self.focused_index();
                match (key, focused) {
                    (VK_SPACE, Some(position)) => Notice::Activate(position),
                    (VK_UP, Some(0)) => Notice::ToSearch,
                    _ => Notice::None,
                }
            }
            NM_RETURN => self.focused_index().map_or(Notice::None, Notice::Activate),
            NM_CLICK => {
                // SAFETY: NM_CLICK from a list view carries an NMITEMACTIVATE.
                let item = unsafe { (*header.cast::<NMITEMACTIVATE>()).iItem };
                usize::try_from(item).map_or(Notice::None, |position| {
                    self.list.select(position);
                    Notice::Activate(position)
                })
            }
            _ => Notice::None,
        }
    }

    fn focused_index(&self) -> Option<usize> {
        // SAFETY: The list view is live; -1 starts the search at the top.
        let index = unsafe {
            SendMessageW(
                self.view.0,
                LVM_GETNEXTITEM,
                usize::MAX,
                LPARAM::try_from(LVNI_FOCUSED).unwrap_or(0),
            )
        };
        usize::try_from(index).ok()
    }

    /// Hover from the cursor, in DIPs of the parent; `leave` clears it.
    /// Returns whether a repaint is needed.
    pub(super) fn hover_cursor(&mut self, leave: bool) -> bool {
        if leave || self.hidden {
            self.pointer = None;
            self.pressed = false;
            let changed = self.list.hover_at(None);
            self.track_hover();
            return changed;
        }
        let mut point = POINT { x: 0, y: 0 };
        // SAFETY: Out-pointer to a local; the parent is live.
        let ok = unsafe {
            GetCursorPos(&raw mut point) != 0 && ScreenToClient(self.parent, &raw mut point) != 0
        };
        let y = ok.then(|| self.row_offset(point.x, point.y)).flatten();
        let moved = {
            let before = self.quick_zone();
            self.pointer = y.and_then(|_| {
                let dip =
                    |value| i32::try_from(i64::from(value) * 96 / i64::from(self.dpi.max(1))).ok();
                Some((dip(point.x)?, dip(point.y)?))
            });
            before != self.quick_zone()
        };
        let changed = self.list.hover_at(y) || moved;
        if moved {
            self.pressed = false;
        }
        self.track_hover();
        changed
    }

    /// Follows the model's hover with the card's fade: in and out over
    /// about 100 ms, or at once without animations.
    fn track_hover(&mut self) {
        self.fade
            .set(self.list.hover(), motion::now(), motion::enabled());
    }

    /// The primary button went down at `x`, `y` (pixels of the parent): a
    /// working quick action under it shows pressed until the button is
    /// released or the pointer leaves it. Returns whether to repaint.
    pub(super) fn press(&mut self, x: i32, y: i32) -> bool {
        if self.hidden {
            return self.release();
        }
        let row = self.row_offset(x, y).and_then(|offset| {
            self.list.hover_at(Some(offset));
            self.list.hover()
        });
        self.track_hover();
        let x = i32::try_from(i64::from(x) * 96 / i64::from(self.dpi.max(1))).unwrap_or(0);
        let pressed = row
            .and_then(|position| self.list.row(position))
            .zip(self.quick_at(x))
            .is_some_and(|(row, index)| self.enabled(row.actionable, index));
        let changed = pressed != self.pressed;
        self.pressed = pressed;
        changed
    }

    /// The primary button went up: no quick action shows pressed. Returns
    /// whether to repaint.
    pub(super) fn release(&mut self) -> bool {
        core::mem::take(&mut self.pressed)
    }

    /// People keep their menu available without an actionable primary link.
    fn enabled(&self, actionable: bool, index: usize) -> bool {
        actionable || (self.style == Style::People && index + 1 == self.style.quick().len())
    }

    /// The tooltip for the pointer's place in a Files row, as (title, text):
    /// a sensitivity label's path over its description, the quick action's
    /// name, or why the row's link can't be opened (on the row, or on its
    /// disabled Copy link).
    #[cfg(feature = "files")]
    pub(super) fn hover_tip(&self) -> Option<(&str, &str)> {
        const NAMES: [&str; 1] = ["Copy link"];
        let at = self.list.hover()?;
        let row = self.list.row(at)?;
        if let (Some(label), Some((x, y))) = (&row.sensitivity, self.pointer) {
            let shields = self.shields.borrow();
            let hit = shields
                .iter()
                .any(|&(painted, [left, top, right, bottom])| {
                    painted == at
                        && (left - 2..right + 2).contains(&x)
                        && (top..bottom).contains(&y)
                });
            if hit {
                return Some((&label.display_name, label.tooltip.as_deref().unwrap_or("")));
            }
        }
        match self.quick_zone() {
            Some(at) if self.enabled(row.actionable, at) => NAMES.get(at).map(|name| ("", *name)),
            _ if !row.actionable => Some(("", companion::list::unavailable())),
            _ => None,
        }
    }

    /// Which quick action the pointer is over, if any.
    fn quick_zone(&self) -> Option<usize> {
        self.quick_at(self.pointer?.0)
    }

    /// The quick action at `x` (DIPs of the parent), if any.
    fn quick_at(&self, x: i32) -> Option<usize> {
        let right = self.area[2];
        self.style
            .quick()
            .iter()
            .position(|quick| (right - quick.from..right - quick.to).contains(&x))
    }

    /// A point in pixels of the parent as DIPs below the list top, if it is
    /// inside the list area.
    fn row_offset(&self, x: i32, y: i32) -> Option<i32> {
        if self.dpi == 0 {
            return None;
        }
        let dip = |value: i32| i32::try_from(i64::from(value) * 96 / i64::from(self.dpi)).ok();
        let (x, y) = (dip(x)?, dip(y)?);
        (self.area[0]..self.area[2])
            .contains(&x)
            .then_some(y - self.area[1])
    }

    /// A click at `x`, `y` (pixels of the parent; the proxy is
    /// click-through): the same as the list view's own `NM_CLICK` (select
    /// and activate the row), and the list takes keyboard focus as a clicked
    /// list view would.
    pub(super) fn click_at(&mut self, x: i32, y: i32) -> Notice {
        if self.hidden {
            return Notice::None;
        }
        let Some(offset) = self.row_offset(x, y) else {
            return Notice::None;
        };
        self.list.hover_at(Some(offset));
        self.track_hover();
        let Some(position) = self.list.hover() else {
            return Notice::None;
        };
        self.list.select(position);
        self.set_state(Some(position));
        // SAFETY: The list view is a live child of this thread.
        unsafe { SetFocus(self.view.0) };
        let actionable = self
            .list
            .visible()
            .nth(position)
            .is_some_and(|row| row.actionable);
        let x = i32::try_from(i64::from(x) * 96 / i64::from(self.dpi.max(1))).unwrap_or(0);
        match self
            .quick_at(x)
            .filter(|&index| self.enabled(actionable, index))
        {
            Some(index) => Notice::Quick(position, u8::try_from(index).unwrap_or(0)),
            None => Notice::Activate(position),
        }
    }

    /// Where a menu for the focused row opens (screen pixels): the row's
    /// lower left in the proxy list view.
    #[cfg_attr(
        not(any(feature = "files", feature = "people")),
        allow(dead_code, reason = "Files' and People's menus")
    )]
    pub(super) fn menu_point(&self) -> Option<POINT> {
        let Focus::Row(position) = self.list.focus() else {
            return None;
        };
        let mut bounds = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: LVM_GETITEMRECT fills the RECT for a live list view item;
        // ClientToScreen converts a point of the same live window.
        unsafe {
            if SendMessageW(
                self.view.0,
                LVM_GETITEMRECT,
                position,
                (&raw mut bounds) as LPARAM,
            ) == 0
            {
                return None;
            }
            let mut point = POINT {
                x: bounds.left + 24,
                y: bounds.bottom,
            };
            (ClientToScreen(self.view.0, &raw mut point) != 0).then_some(point)
        }
    }

    /// Hover from a position in DIPs of the parent; `None` leaves. Returns
    /// whether a repaint is needed.
    #[allow(dead_code, reason = "Used by the tests")]
    pub(super) fn hover(&mut self, y: Option<i32>) -> bool {
        let changed = self.list.hover_at(y.map(|y| y - self.area[1]));
        self.track_hover();
        changed
    }

    /// Scrolls by `delta` DIPs at once (the list view scrolls by pixels in
    /// tile view; the canvas follows its origin).
    #[allow(dead_code, reason = "Used by the tests")]
    pub(super) fn scroll_by(&mut self, delta: i32) -> Result<(), Error> {
        self.scroll_to(self.list.scroll().saturating_add(delta))
    }

    /// A wheel turn of `delta` DIPs: glides there with animations, at once
    /// without. The list view moves with every frame, so UI Automation's
    /// Scroll pattern always reports what the canvas shows.
    pub(super) fn wheel(&mut self, delta: i32) -> Result<(), Error> {
        let current = self.list.scroll();
        let shown = self.glide.by(
            current,
            delta,
            self.list.max_scroll(),
            motion::now(),
            motion::enabled(),
        );
        if shown != current {
            self.scroll_to(shown)?;
            self.glide.settle(self.list.scroll());
        }
        Ok(())
    }

    /// Scrolls the list view so its origin is `dips` (clamped to the rows)
    /// and takes that origin as the canvas position.
    fn scroll_to(&mut self, dips: i32) -> Result<(), Error> {
        let target =
            geometry::scale_dips(dips.clamp(0, self.list.max_scroll()), self.dpi).ok_or(Error)?;
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: The list view is live; the point is a local out-parameter.
        unsafe { SendMessageW(self.view.0, LVM_GETORIGIN, 0, (&raw mut origin) as LPARAM) };
        if target != origin.y {
            // SAFETY: The list view is live; LVM_SCROLL takes scalar offsets.
            unsafe { SendMessageW(self.view.0, LVM_SCROLL, 0, (target - origin.y) as LPARAM) };
        }
        self.follow_view();
        Ok(())
    }

    /// Whether the hover fade or a wheel glide runs.
    pub(super) const fn animating(&self) -> bool {
        self.fade.active() || self.glide.active()
    }

    /// Repaints the list's area of the parent (an animation frame); the
    /// other controls are left alone.
    pub(super) fn invalidate(&self) -> Result<(), Error> {
        let scale = |value: i32| geometry::scale_dips(value, self.dpi).ok_or(Error);
        let area = RECT {
            left: scale(self.area[0])?,
            top: scale(self.area[1])?,
            right: scale(self.area[2])?,
            bottom: scale(self.area[3])?,
        };
        // SAFETY: The parent is live; the rectangle outlives the call.
        unsafe {
            windows_sys::Win32::Graphics::Gdi::InvalidateRect(self.parent, &raw const area, 0)
        };
        Ok(())
    }

    /// Advances the hover fade and the wheel glide to `now`. Returns
    /// whether the rows must be repainted.
    pub(super) fn animate(&mut self, now: u64) -> Result<bool, Error> {
        let fading = self.fade.active();
        self.fade.step(now);
        let mut changed = fading;
        if let Some(next) = self.glide.step(self.list.scroll(), now) {
            self.scroll_to(next)?;
            self.glide.settle(self.list.scroll());
            changed = true;
        }
        Ok(changed)
    }

    /// Whether the scroll indicator is shown (the rows overflow).
    #[allow(dead_code, reason = "Used by the tests")]
    pub(super) fn overflows(&self) -> bool {
        let viewport = self.area[3] - self.area[1];
        i32::try_from(self.list.len())
            .unwrap_or(i32::MAX)
            .saturating_mul(self.style.row_height())
            > viewport
    }
}
