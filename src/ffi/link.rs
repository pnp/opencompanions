#![allow(unsafe_code)]

use alloc::vec::Vec;
use core::ptr;

use companion::url::{AllowedUrl, OfficeUri};
use windows_sys::Win32::Foundation::{GlobalFree, HWND};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

#[derive(Clone, Copy, Debug)]
pub(super) struct Error;

pub(super) fn open(hwnd: HWND, url: &AllowedUrl) -> Result<(), Error> {
    let address: Vec<u16> = url.as_str().encode_utf16().chain(Some(0)).collect();
    execute(hwnd, &address, None)
}

/// Opens only the fixed public documentation target, not a document URL.
#[cfg(feature = "files")]
pub(super) fn open_work_iq_help(hwnd: HWND) -> Result<(), Error> {
    let target =
        "\0https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/\0";
    #[cfg(test)]
    {
        let _ = hwnd;
        source_action("open", target.trim_matches('\0'))
    }
    #[cfg(not(test))]
    {
        let address: Vec<u16> = target.trim_start_matches('\0').encode_utf16().collect();
        execute(hwnd, &address, None)
    }
}

#[cfg(all(feature = "ask", not(test)))]
pub(super) fn open_source(hwnd: HWND, url: companion::url::HttpsUrl<'_>) -> Result<(), Error> {
    let address: Vec<u16> = url.as_str().encode_utf16().chain(Some(0)).collect();
    execute(hwnd, &address, None)
}

#[cfg(all(feature = "ask", not(test)))]
pub(super) fn copy_source(hwnd: HWND, target: &str) -> Result<(), Error> {
    copy_text(hwnd, target)
}

#[cfg(all(any(feature = "ask", feature = "files"), test))]
std::thread_local! {
    static SOURCE_ACTIONS: core::cell::RefCell<Vec<(&'static str, alloc::string::String)>> =
        const { core::cell::RefCell::new(Vec::new()) };
    static SOURCE_FAILURE: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

#[cfg(all(any(feature = "ask", feature = "files"), test))]
pub(super) fn take_source_actions() -> Vec<(&'static str, alloc::string::String)> {
    SOURCE_ACTIONS.with(core::cell::RefCell::take)
}

#[cfg(all(any(feature = "ask", feature = "files"), test))]
pub(super) fn fixture_source_failure(fail: bool) {
    SOURCE_FAILURE.set(fail);
}

#[cfg(all(any(feature = "ask", feature = "files"), test))]
fn source_action(action: &'static str, target: &str) -> Result<(), Error> {
    SOURCE_ACTIONS.with_borrow_mut(|actions| actions.push((action, target.into())));
    if SOURCE_FAILURE.get() {
        Err(Error)
    } else {
        Ok(())
    }
}

#[cfg(all(feature = "ask", test))]
pub(super) fn open_source(_: HWND, url: companion::url::HttpsUrl<'_>) -> Result<(), Error> {
    source_action("open", url.as_str())
}

#[cfg(all(feature = "ask", test))]
pub(super) fn copy_source(_: HWND, target: &str) -> Result<(), Error> {
    source_action("copy", target)
}

/// Opens a file in its Office desktop app through a validated Office URI
/// (AGENTS.md 3.2 exception).
#[allow(dead_code, reason = "Used by Files")]
pub(super) fn open_office(hwnd: HWND, uri: &OfficeUri) -> Result<(), Error> {
    let address: Vec<u16> = uri.as_str().encode_utf16().chain(Some(0)).collect();
    execute(hwnd, &address, None)
}

fn execute(hwnd: HWND, target: &[u16], arguments: Option<&[u16]>) -> Result<(), Error> {
    // SAFETY: The target and arguments are NUL-terminated and remain live
    // through the call; callers pass validated targets or the fixed public help URL.
    let result = unsafe {
        ShellExecuteW(
            hwnd,
            windows_sys::w!("open"),
            target.as_ptr(),
            arguments.map_or(ptr::null(), <[u16]>::as_ptr),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        Err(Error)
    } else {
        Ok(())
    }
}

/// Standard clipboard format for UTF-16 text.
const CF_UNICODETEXT: u32 = 13;

/// Closes the clipboard when dropped.
struct Clipboard;

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: Constructed only after OpenClipboard succeeded.
        unsafe { CloseClipboard() };
    }
}

/// Copies a policy-validated URL to the clipboard as plain UTF-16 text,
/// the only format offered (no HTML or rich formats).
#[cfg_attr(
    not(any(feature = "calendar", feature = "files")),
    allow(dead_code, reason = "People opens no links")
)]
pub(super) fn copy(hwnd: HWND, url: &AllowedUrl) -> Result<(), Error> {
    copy_text(hwnd, url.as_str())
}

/// Copies plain text as `CF_UNICODETEXT` only. `Ok` means the clipboard
/// took the data (the OS confirmed the write).
pub(super) fn copy_text(hwnd: HWND, value: &str) -> Result<(), Error> {
    // Converted once at the boundary (AGENTS.md 3a).
    let mut text = Vec::new();
    if !crate::com::wide_into(value, &mut text) {
        return Err(Error);
    }
    text.push(0);
    let bytes = text.len().checked_mul(2).ok_or(Error)?;
    // SAFETY: Allocates a movable global block owned here until the
    // clipboard takes it.
    let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) };
    if memory.is_null() {
        return Err(Error);
    }
    // SAFETY: `memory` is a live movable block of `bytes` bytes; the copy
    // stays inside it and the block is unlocked before it is handed over.
    let filled = unsafe {
        let target = GlobalLock(memory).cast::<u16>();
        if target.is_null() {
            false
        } else {
            ptr::copy_nonoverlapping(text.as_ptr(), target, text.len());
            GlobalUnlock(memory);
            true
        }
    };
    // SAFETY: Opening and emptying the clipboard for this thread's window.
    let opened = filled && unsafe { OpenClipboard(hwnd) } != 0;
    let handed_over = opened && {
        let _clipboard = Clipboard;
        // SAFETY: The clipboard is open; on success it owns `memory`.
        unsafe { EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT, memory).is_null() }
    };
    if handed_over {
        Ok(())
    } else {
        // SAFETY: The clipboard did not take the block, so it is still ours.
        unsafe { GlobalFree(memory) };
        Err(Error)
    }
}
