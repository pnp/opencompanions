use super::{Error, diagnostic, scale};
use windows_sys::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CreateFontW, DEFAULT_CHARSET, DeleteObject, HFONT,
};

pub(in super::super) struct Font(pub(in super::super) HFONT);

impl Font {
    pub(in super::super) fn new(dpi: u32) -> Result<Self, Error> {
        Self::with_style(dpi, 14, 400)
    }

    pub(in super::super) fn with_style(dpi: u32, size: i32, weight: i32) -> Result<Self, Error> {
        let height = scale(size, dpi)?;
        // SAFETY: The shared face name is static UTF-16; remaining font parameters are scalars.
        let font = unsafe {
            CreateFontW(
                -height,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                u32::from(DEFAULT_CHARSET),
                0,
                0,
                u32::from(CLEARTYPE_QUALITY),
                0,
                crate::com::font::text_family(),
            )
        };
        if font.is_null() {
            Err(Error::Window)
        } else {
            Ok(Self(font))
        }
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: Controls are destroyed or use a replacement before this owned font is released.
        if unsafe { DeleteObject(self.0) } == 0 {
            diagnostic(c"OpenCompanion: font release failed.".as_ptr().cast());
        }
    }
}
