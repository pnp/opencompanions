use super::{ComPtr, DWriteCreateFactory, DwriteFactory, Error, IID_DWRITE_FACTORY};
use core::ptr;
use core::sync::atomic::{AtomicU8, Ordering};

/// Text formats in creation order; every format is single-line, vertically
/// centered and ellipsized.
#[derive(Clone, Copy)]
pub enum TextStyle {
    Title,
    Body,
    BodyStrong,
    Caption,
    CaptionStrong,
    Icon,
    IconLarge,
    /// Small icon glyphs: badges and block markers (10 DIP).
    Glyph,
    /// The app's name in the header (14 regular, display optical size).
    AppTitle,
    #[cfg(feature = "ask")]
    Hero,
}

#[derive(Clone, Copy)]
pub enum Align {
    Leading = 0,
    Trailing = 1,
    Center = 2,
}

/// A text format's typeface: Segoe UI Variable's display or text optical
/// size (Segoe UI where it is not installed), or Segoe Fluent Icons.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Face {
    Display,
    Text,
    Icons,
}

pub(super) const FORMATS: [(Face, u32, f32); FORMAT_COUNT] = [
    // Title: Base400, section headings and the date heading (16/22 semibold).
    (Face::Display, 600, 16.0),
    (Face::Text, 400, 14.0),
    (Face::Text, 600, 14.0),
    (Face::Text, 400, 12.0),
    (Face::Text, 600, 12.0),
    (Face::Icons, 400, 16.0),
    (Face::Icons, 400, 20.0),
    (Face::Icons, 400, 10.0),
    (Face::Display, 400, 14.0),
    #[cfg(feature = "ask")]
    (Face::Display, 600, 30.0),
];
pub(super) const FORMAT_COUNT: usize = if cfg!(feature = "ask") { 10 } else { 9 };

/// The family name (UTF-16, NUL-terminated) for `face`; `variable` tells
/// whether Segoe UI Variable is installed (Windows 11), else Segoe UI.
#[must_use]
pub fn family(face: Face, variable: bool) -> *const u16 {
    match (face, variable) {
        (Face::Icons, _) => windows_sys::w!("Segoe Fluent Icons"),
        (Face::Display, true) => windows_sys::w!("Segoe UI Variable Display"),
        (Face::Text, true) => windows_sys::w!("Segoe UI Variable Text"),
        (Face::Display | Face::Text, false) => windows_sys::w!("Segoe UI"),
    }
}

/// Whether Segoe UI Variable was found: 0 not checked yet, 1 yes, 2 no.
static VARIABLE: AtomicU8 = AtomicU8::new(0);

/// Whether the system font collection has both Segoe UI Variable families.
/// DirectWrite substitutes glyphs, not a missing family, so the check
/// selects the fallback. Checked once per process; a failure means no.
pub(super) fn variable_installed(factory: &ComPtr<DwriteFactory>) -> bool {
    match VARIABLE.load(Ordering::Relaxed) {
        1 => return true,
        2 => return false,
        _ => {}
    }
    let factory = factory.as_ptr();
    let mut collection = ptr::null_mut();
    // SAFETY: The factory is live; the output receives one owned reference
    // to the system collection; 0 is FALSE (no update check).
    let status = unsafe {
        ((*(*factory).vtable).get_system_font_collection)(factory, &raw mut collection, 0)
    };
    let found = ComPtr::from_created(collection, status, Error::DirectWrite).is_ok_and(|owned| {
        [Face::Display, Face::Text].iter().all(|face| {
            let collection = owned.as_ptr();
            let (mut index, mut exists) = (0_u32, 0_i32);
            // SAFETY: The collection is live; the name is a static
            // NUL-terminated literal and both outputs are writable.
            let status = unsafe {
                ((*(*collection).vtable).find_family_name)(
                    collection,
                    family(*face, true),
                    &raw mut index,
                    &raw mut exists,
                )
            };
            status >= 0 && exists != 0
        })
    });
    VARIABLE.store(if found { 1 } else { 2 }, Ordering::Relaxed);
    found
}

/// The body text family for GDI controls (the search field), matching the
/// canvas: Segoe UI Variable Text where installed, else Segoe UI.
#[must_use]
pub fn text_family() -> *const u16 {
    let checked = VARIABLE.load(Ordering::Relaxed);
    let variable = if checked == 0 {
        let mut dwrite = ptr::null_mut();
        // SAFETY: The IID and output pointer match DWriteCreateFactory's
        // ABI; a successful call returns one owned shared-factory reference.
        let status = unsafe { DWriteCreateFactory(0, &IID_DWRITE_FACTORY, &raw mut dwrite) };
        ComPtr::<DwriteFactory>::from_created(dwrite.cast(), status, Error::DirectWrite)
            .is_ok_and(|factory| variable_installed(&factory))
    } else {
        checked == 1
    };
    family(Face::Text, variable)
}
