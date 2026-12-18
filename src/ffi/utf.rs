#![allow(unsafe_code)]
//! UTF-16 to UTF-8 at the Win32 boundary, with `WideCharToMultiByte`
//! (AGENTS.md "Text and encoding"): one non-generic conversion shared by
//! every caller instead of the standard library's per-crate instances.

use alloc::string::String;
use alloc::vec;
use core::ptr;

use windows_sys::Win32::Globalization::{CP_UTF8, WC_ERR_INVALID_CHARS, WideCharToMultiByte};

/// Converts `units` to UTF-8. `strict`: an unpaired surrogate fails the
/// conversion (`None`); otherwise it becomes U+FFFD.
pub(super) fn utf8(units: &[u16], strict: bool) -> Option<String> {
    if units.is_empty() {
        return Some(String::new());
    }
    let count = i32::try_from(units.len()).ok()?;
    let flags = if strict { WC_ERR_INVALID_CHARS } else { 0 };
    // SAFETY: The input is `count` valid units; a null output with size 0
    // only measures; CP_UTF8 requires both default-character pointers null.
    let needed = unsafe {
        WideCharToMultiByte(
            CP_UTF8,
            flags,
            units.as_ptr(),
            count,
            ptr::null_mut(),
            0,
            ptr::null(),
            ptr::null_mut(),
        )
    };
    let size = usize::try_from(needed).ok().filter(|size| *size > 0)?;
    let mut bytes = vec![0_u8; size];
    // SAFETY: The output holds exactly `needed` bytes, as measured above.
    let written = unsafe {
        WideCharToMultiByte(
            CP_UTF8,
            flags,
            units.as_ptr(),
            count,
            bytes.as_mut_ptr(),
            needed,
            ptr::null(),
            ptr::null_mut(),
        )
    };
    if written != needed {
        return None;
    }
    String::from_utf8(bytes).ok()
}
