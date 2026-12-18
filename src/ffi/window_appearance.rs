use core::mem::size_of;
use core::ptr;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, HWND};
use windows_sys::Win32::Graphics::Dwm::{
    DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW};

use super::{DWM_ATTRIBUTE_SIZE, Error, debug_message, frame, platform};
use crate::com::Color;

#[derive(Clone, Copy)]
pub(in super::super) struct Theme {
    pub(in super::super) foreground: Color,
    pub(in super::super) background: Color,
    pub(in super::super) dark: bool,
    pub(in super::super) high_contrast: bool,
}

#[inline(never)]
pub(in super::super) fn color_from_colorref(value: u32) -> Color {
    let [red, green, blue, _] = value.to_le_bytes();
    Color {
        red: f32::from(red) / 255.0,
        green: f32::from(green) / 255.0,
        blue: f32::from(blue) / 255.0,
        alpha: 1.0,
    }
}

#[cfg(debug_assertions)]
fn debug_theme_override() -> Result<Option<bool>, Error> {
    use windows_sys::Win32::System::Environment::GetEnvironmentVariableW;

    let mut value = [0_u16; 16];
    // SAFETY: The name is a static UTF-16 literal and `value` is writable.
    let length = unsafe {
        GetEnvironmentVariableW(
            windows_sys::w!("OPENCOMPANION_TEST_THEME"),
            value.as_mut_ptr(),
            u32::try_from(value.len()).map_err(|_| Error::Theme)?,
        )
    };
    if length == 0 {
        return Ok(None);
    }
    let length = usize::try_from(length).map_err(|_| Error::Theme)?;
    if length >= value.len() {
        return Err(Error::Theme);
    }
    match &value[..length] {
        [100, 97, 114, 107] => Ok(Some(true)),
        [108, 105, 103, 104, 116] => Ok(Some(false)),
        _ => Err(Error::Theme),
    }
}

pub(in super::super) fn read_theme() -> Result<Theme, Error> {
    let contrast_size = u32::try_from(size_of::<HIGHCONTRASTW>()).map_err(|_| Error::Theme)?;
    let mut contrast = HIGHCONTRASTW {
        cbSize: contrast_size,
        dwFlags: 0,
        lpszDefaultScheme: ptr::null_mut(),
    };
    // SAFETY: The documented SPI_GETHIGHCONTRAST output structure has the
    // correct size and is writable.
    if unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast_size,
            (&raw mut contrast).cast(),
            0,
        )
    } == 0
    {
        return Err(Error::Theme);
    }
    if contrast.dwFlags & HCF_HIGHCONTRASTON != 0 {
        // SAFETY: COLOR_WINDOW and COLOR_WINDOWTEXT are valid system indices.
        let (background, foreground) =
            unsafe { (GetSysColor(COLOR_WINDOW), GetSysColor(COLOR_WINDOWTEXT)) };
        return Ok(Theme {
            foreground: color_from_colorref(foreground),
            background: color_from_colorref(background),
            dark: false,
            high_contrast: true,
        });
    }

    #[cfg(debug_assertions)]
    let override_theme = debug_theme_override()?;
    #[cfg(not(debug_assertions))]
    let override_theme: Option<bool> = None;

    let dark = if let Some(dark) = override_theme {
        dark
    } else {
        let mut light = 1_u32;
        let mut bytes = u32::try_from(size_of::<u32>()).map_err(|_| Error::Theme)?;
        // SAFETY: The registry path/value are static UTF-16 strings; the DWORD
        // and size outputs have the advertised capacity.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                windows_sys::w!(
                    "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"
                ),
                windows_sys::w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                ptr::null_mut(),
                (&raw mut light).cast(),
                &raw mut bytes,
            )
        };
        if status != 0 && status != ERROR_FILE_NOT_FOUND {
            return Err(Error::Theme);
        }
        if status == ERROR_FILE_NOT_FOUND {
            debug_message(windows_sys::w!(
                "OpenCompanion: using the default light app theme.\n"
            ));
        }
        light == 0
    };
    let foreground = if dark { 0x00d6_d6d6 } else { 0x0024_2424 };
    let background = if dark { 0x001f_1f1f } else { 0x00ff_ffff };
    Ok(Theme {
        foreground: color_from_colorref(foreground),
        background: color_from_colorref(background),
        dark,
        high_contrast: false,
    })
}

#[allow(clippy::cast_sign_loss)]
pub(super) fn configure_material(hwnd: HWND, theme: Theme) -> bool {
    let supports_mica = platform::supports_mica();
    let use_mica = supports_mica && !theme.high_contrast;
    let dark = i32::from(theme.dark && !theme.high_contrast);
    let backdrop = if use_mica {
        // Acrylic, the translucent flyout material, for every app (decisions
        // log 2026-11-10, visual polish round); the canvas tints it.
        DWMSBT_TRANSIENTWINDOW
    } else {
        DWMSBT_NONE
    };
    // The frame always reaches into the client area for the shadow; without
    // Acrylic the opaque canvas covers it.
    let framed = frame::decorate(hwnd);
    // SAFETY: The HWND is live and the attribute receives a four-byte BOOL.
    let dark_status = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&raw const dark).cast(),
            DWM_ATTRIBUTE_SIZE,
        )
    };
    let backdrop_status = if supports_mica {
        // SAFETY: This Windows build supports the attribute and its value is
        // the documented four-byte DWM_SYSTEMBACKDROP_TYPE.
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE as u32,
                (&raw const backdrop).cast(),
                DWM_ATTRIBUTE_SIZE,
            )
        }
    } else {
        -1
    };
    let mica = use_mica && framed && dark_status >= 0 && backdrop_status >= 0;
    if !mica && !theme.high_contrast {
        debug_message(windows_sys::w!(
            "OpenCompanion: using an opaque theme surface.\n"
        ));
    }
    mica
}
