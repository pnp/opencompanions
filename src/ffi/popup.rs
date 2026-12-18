#[cfg(feature = "files")]
use alloc::vec::Vec;
use core::ptr;
use windows_sys::Win32::Foundation::{HWND, POINT};
#[cfg(feature = "files")]
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS,
};
use windows_sys::Win32::Graphics::Gdi::{DeleteObject, HBITMAP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, HMENU, MENUITEMINFOW, MF_CHECKED, MF_GRAYED,
    MF_STRING, MIIM_BITMAP, SetMenuItemInfoW, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu,
};

use super::{CHECKED, name};

pub(crate) fn owned_popup(owner: HWND, target: HWND) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GA_ROOTOWNER, GetAncestor};
    // SAFETY: This is a read-only native handle query; null is not an owned window.
    !target.is_null() && unsafe { GetAncestor(target, GA_ROOTOWNER) } == owner
}

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: The menu has already been destroyed and this bitmap is owned.
        unsafe { DeleteObject(self.0) };
    }
}

#[cfg(feature = "files")]
impl Bitmap {
    fn from_image(image: &crate::com::Image, side: i32) -> Option<Self> {
        let width = usize::try_from(image.width).ok()?;
        let height = usize::try_from(image.height).ok()?;
        let extent = usize::try_from(side).ok()?;
        if !(1..=256).contains(&width)
            || !(1..=256).contains(&height)
            || !(1..=96).contains(&extent)
            || image.pixels.len() != width * height * 4
        {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: u32::try_from(core::mem::size_of::<BITMAPINFOHEADER>()).ok()?,
                biWidth: side,
                biHeight: -side,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = ptr::null_mut();
        // SAFETY: The bounded, top-down DIB receives an owned writable pixel buffer.
        let raw = unsafe {
            CreateDIBSection(
                ptr::null_mut(),
                &raw const info,
                DIB_RGB_COLORS,
                &raw mut pixels,
                ptr::null_mut(),
                0,
            )
        };
        if raw.is_null() {
            return None;
        }
        let bitmap = Self(raw);
        if pixels.is_null() {
            return None;
        }
        for y in 0..extent {
            for x in 0..extent {
                let source = ((y * height / extent) * width + x * width / extent) * 4;
                let destination = (y * extent + x) * 4;
                // SAFETY: Both offsets are within the checked BGRA buffers.
                unsafe {
                    ptr::copy_nonoverlapping(
                        image.pixels.as_ptr().add(source),
                        pixels.cast::<u8>().add(destination),
                        4,
                    );
                }
            }
        }
        Some(bitmap)
    }
}

struct Menu(HMENU);

impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: This guard owns the menu, not the attached caller-owned bitmaps.
        unsafe { DestroyMenu(self.0) };
    }
}

impl Menu {
    fn new(items: &[(u32, &str, bool)], icons: &[(u32, Bitmap)]) -> Option<Self> {
        // SAFETY: Creates a menu owned only by this guard.
        let raw = unsafe { CreatePopupMenu() };
        if raw.is_null() {
            return None;
        }
        let menu = Self(raw);
        for (id, text, enabled) in items {
            let text = name(text);
            let mut flags = if *enabled {
                MF_STRING
            } else {
                MF_STRING | MF_GRAYED
            };
            if id & CHECKED != 0 {
                flags |= MF_CHECKED;
            }
            let command = id & !CHECKED;
            // SAFETY: The menu is live and Windows copies the terminated label.
            if unsafe { AppendMenuW(menu.0, flags, command as usize, text.as_ptr()) } == 0 {
                return None;
            }
            if let Some((_, bitmap)) = icons.iter().find(|(id, _)| *id == command) {
                let info = MENUITEMINFOW {
                    cbSize: u32::try_from(core::mem::size_of::<MENUITEMINFOW>()).ok()?,
                    fMask: MIIM_BITMAP,
                    hbmpItem: bitmap.0,
                    ..Default::default()
                };
                // SAFETY: The bitmap outlives the menu. Failure leaves a text item.
                unsafe { SetMenuItemInfoW(menu.0, command, 0, &raw const info) };
            }
        }
        Some(menu)
    }
}

fn show(parent: HWND, items: &[(u32, &str, bool)], point: POINT, icons: &[(u32, Bitmap)]) -> u32 {
    #[cfg(test)]
    if let Some(observer) = super::popup_test::OBSERVER.with(core::cell::Cell::get) {
        return observer(parent, items);
    }
    let Some(menu) = Menu::new(items, icons) else {
        return 0;
    };
    // SAFETY: The owner, menu and optional bitmaps stay live throughout the modal loop.
    let chosen = unsafe {
        TrackPopupMenu(
            menu.0,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            parent,
            ptr::null(),
        )
    };
    u32::try_from(chosen).unwrap_or(0)
}

/// Keeps native labels, check marks, keyboard navigation and accessibility.
pub(crate) fn popup(parent: HWND, items: &[(u32, &str, bool)], point: POINT) -> u32 {
    show(parent, items, point, &[])
}

#[cfg(feature = "files")]
fn filter_icons(
    items: &[(u32, &str, bool)],
    side: i32,
    mut load: impl FnMut(companion::files::Kind) -> Option<crate::com::Image>,
) -> Vec<(u32, Bitmap)> {
    use companion::files::Kind;
    items
        .iter()
        .filter_map(|(id, _, _)| {
            let command = id & !CHECKED;
            let kind = match command {
                20 => Kind::Word,
                21 => Kind::Excel,
                22 => Kind::PowerPoint,
                23 => Kind::Pdf,
                _ => return None,
            };
            Some((command, Bitmap::from_image(&load(kind)?, side)?))
        })
        .collect()
}

#[cfg(feature = "files")]
pub(crate) fn files_filters_popup(parent: HWND, items: &[(u32, &str, bool)], point: POINT) -> u32 {
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::WindowsAndMessaging::SM_CXSMICON;
    // SAFETY: The owner is a live UI window; the metric is a public system constant.
    let side = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(parent).max(96)) };
    let icons = filter_icons(items, side, super::super::file_icons::menu_image);
    show(parent, items, point, &icons)
}

#[cfg(all(test, feature = "files"))]
#[path = r"..\..\tests\support\popup_icons.rs"]
mod tests;
