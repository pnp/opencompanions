#![allow(unsafe_code)]

use core::ffi::c_void;
use core::mem::{size_of, transmute};
use windows_sys::Win32::Foundation::{HMODULE, HWND};
use windows_sys::Win32::Graphics::Gdi::{GetDC, GetDeviceCaps, HDC, LOGPIXELSX, ReleaseDC};
#[cfg(debug_assertions)]
use windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
use windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2;

use super::window::Error;

#[repr(C)]
struct Version {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    service_pack: [u16; 128],
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn RtlGetVersion(version: *mut Version) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SetProcessDPIAware() -> i32;
}

fn message(text: *const u16) {
    // Diagnostics serve debugger sessions; release builds omit their text.
    #[cfg(debug_assertions)]
    // SAFETY: Callers pass static NUL-terminated UTF-16 literals.
    unsafe {
        OutputDebugStringW(text);
    }
    #[cfg(not(debug_assertions))]
    let _ = text;
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "The documented version structure is much smaller than u32::MAX"
)]
pub fn supports_mica() -> bool {
    let mut version = Version {
        size: size_of::<Version>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        service_pack: [0; 128],
    };
    // SAFETY: The writable structure has the documented ABI and size.
    if unsafe { RtlGetVersion(&raw mut version) } < 0 {
        message(windows_sys::w!(
            "OpenCompanion: unable to determine Windows version; using a solid background.\n"
        ));
        return false;
    }
    companion::platform::supports_mica(version.major, version.build)
}

fn user32() -> HMODULE {
    // SAFETY: user32 is already loaded by the process; the literal is static.
    unsafe { GetModuleHandleA(c"user32.dll".as_ptr().cast()) }
}

pub fn set_dpi_awareness() {
    let module = user32();
    if !module.is_null() {
        // SAFETY: The module is loaded and the symbol name is NUL-terminated.
        let address =
            unsafe { GetProcAddress(module, c"SetProcessDpiAwarenessContext".as_ptr().cast()) };
        if let Some(address) = address {
            // SAFETY: The named Windows export has this documented system ABI.
            let set: unsafe extern "system" fn(*mut c_void) -> i32 = unsafe { transmute(address) };
            // SAFETY: The predefined per-monitor-v2 context is valid.
            if unsafe { set(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } != 0 {
                return;
            }
        }
    }
    message(windows_sys::w!(
        "OpenCompanion: per-monitor DPI v2 unavailable; using legacy DPI awareness.\n"
    ));
    // SAFETY: This legacy API takes no arguments and runs before window creation.
    if unsafe { SetProcessDPIAware() } == 0 {
        message(windows_sys::w!(
            "OpenCompanion: retaining the existing DPI awareness.\n"
        ));
    }
}

struct WindowDc {
    hwnd: HWND,
    dc: HDC,
}

impl Drop for WindowDc {
    fn drop(&mut self) {
        // SAFETY: This is the one matching release for the acquired window DC.
        if unsafe { ReleaseDC(self.hwnd, self.dc) } == 0 {
            message(windows_sys::w!(
                "OpenCompanion: failed to release a window DC.\n"
            ));
        }
    }
}

pub fn window_dpi(hwnd: HWND) -> Result<u32, Error> {
    let module = user32();
    if !module.is_null() {
        // SAFETY: The module is loaded and the symbol name is NUL-terminated.
        let address = unsafe { GetProcAddress(module, c"GetDpiForWindow".as_ptr().cast()) };
        if let Some(address) = address {
            // SAFETY: The named Windows export has this documented system ABI.
            let get: unsafe extern "system" fn(HWND) -> u32 = unsafe { transmute(address) };
            // SAFETY: The caller supplies a live HWND.
            let dpi = unsafe { get(hwnd) };
            if dpi != 0 {
                return Ok(dpi);
            }
            return Err(Error::Dpi);
        }
    }
    // SAFETY: The caller supplies a live HWND, and the returned DC is guarded.
    let dc = unsafe { GetDC(hwnd) };
    if dc.is_null() {
        return Err(Error::Dpi);
    }
    let dc = WindowDc { hwnd, dc };
    // SAFETY: The guarded DC is live and LOGPIXELSX is a documented index.
    let index = i32::try_from(LOGPIXELSX).map_err(|_| Error::Dpi)?;
    let dpi = unsafe { GetDeviceCaps(dc.dc, index) };
    u32::try_from(dpi)
        .ok()
        .filter(|value| *value != 0)
        .ok_or(Error::Dpi)
}
