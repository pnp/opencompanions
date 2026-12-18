use super::{ALLOWED, Pin, QUERYING, REQUEST, pin, state};
use core::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, GetLastError, HWND},
    Storage::FileSystem::{GetFileAttributesW, INVALID_FILE_ATTRIBUTES},
    System::SystemInformation::GetTickCount64,
    UI::WindowsAndMessaging::{
        GetForegroundWindow, KillTimer, MB_ICONWARNING, MB_OK, MessageBoxW, SetTimer,
    },
};

pub(crate) const TIMER: usize = 0x5050;
const NONE: u8 = 0;
const FRESH: u8 = 1;
const FAILED: u8 = 2;
static PENDING: AtomicU8 = AtomicU8::new(NONE);
static SINCE: AtomicU64 = AtomicU64::new(0);

fn enabled() -> bool {
    cfg!(all(
        feature = "native-auth",
        not(test),
        not(feature = "tester-token")
    )) && !super::super::window::development_identity()
}

pub(super) fn missing(path: &[u16]) -> bool {
    if !enabled() {
        return false;
    }
    if let Ok(missing) = shortcut_missing(path) {
        missing
    } else {
        PENDING.store(FAILED, Ordering::Release);
        false
    }
}

fn shortcut_missing(path: &[u16]) -> Result<bool, &'static str> {
    // SAFETY: The caller supplies the terminated app-owned shortcut path.
    if unsafe { GetFileAttributesW(path.as_ptr()) } != INVALID_FILE_ATTRIBUTES {
        return Ok(false);
    }
    // SAFETY: Reads the error from this thread's preceding file query.
    if matches!(
        unsafe { GetLastError() },
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND
    ) {
        Ok(true)
    } else {
        Err("Couldn't read the taskbar shortcut")
    }
}

pub(super) fn registered(fresh: bool, written: bool) {
    if fresh {
        PENDING.store(if written { FRESH } else { FAILED }, Ordering::Release);
    }
}

pub(crate) fn start(window: HWND) {
    if !enabled() {
        return;
    }
    // SAFETY: GetTickCount64 takes no arguments or borrowed memory.
    SINCE.store(unsafe { GetTickCount64() }, Ordering::Release);
    // SAFETY: The caller owns this live UI-thread window and timer.
    if unsafe { SetTimer(window, TIMER, 500, None) } == 0 {
        notify(window, "Couldn't start taskbar setup");
    }
}

pub(crate) fn resume(window: HWND) {
    if PENDING.load(Ordering::Acquire) != NONE {
        start(window);
    }
}

fn claim(
    pending: &AtomicU8,
    pin: Pin,
    allowed: bool,
    foreground: bool,
    requesting: bool,
) -> Result<bool, &'static str> {
    if pending.load(Ordering::Acquire) == NONE {
        return Ok(false);
    }
    if requesting || pin == Pin::Pinned {
        pending.store(NONE, Ordering::Release);
        return Ok(false);
    }
    if !foreground {
        return Ok(false);
    }
    if pending.swap(NONE, Ordering::AcqRel) == FAILED {
        return Err("Couldn't create or read the taskbar shortcut");
    }
    if pin != Pin::Unpinned {
        return Err("Couldn't confirm the taskbar pin state");
    }
    if !allowed {
        return Err("Windows doesn't allow this app to request a taskbar pin");
    }
    Ok(true)
}

pub(crate) fn poll(window: HWND) {
    // A revalidation can briefly leave Unknown between worker queries.
    let waiting = QUERYING.load(Ordering::Acquire) || state() == Pin::Unknown;
    // SAFETY: GetTickCount64 takes no arguments or borrowed memory.
    let elapsed = unsafe { GetTickCount64() }.wrapping_sub(SINCE.load(Ordering::Acquire));
    if waiting && elapsed < 30_000 {
        return;
    }
    // SAFETY: This UI thread owns the live window's setup timer.
    unsafe { KillTimer(window, TIMER) };
    // SAFETY: GetForegroundWindow returns a borrowed window handle.
    let foreground = unsafe { GetForegroundWindow() } == window;
    let observed = if waiting { Pin::Error } else { state() };
    let result = claim(
        &PENDING,
        observed,
        ALLOWED.load(Ordering::Acquire),
        foreground,
        !REQUEST.load(Ordering::Acquire).is_null(),
    )
    .and_then(|request| if request { pin(window) } else { Ok(()) });
    if let Err(text) = result {
        notify(window, text);
    }
}

fn notify(window: HWND, text: &str) {
    let message: alloc::vec::Vec<u16> = text.encode_utf16().chain([0]).collect();
    // SAFETY: The owned text remains terminated and live for the modal call.
    unsafe {
        MessageBoxW(
            window,
            message.as_ptr(),
            windows_sys::w!("Taskbar setup"),
            MB_OK | MB_ICONWARNING,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_missing_shortcut_is_a_fresh_install() {
        use std::os::windows::ffi::OsStrExt;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("companion-pin-setup-{nonce}.lnk"));
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        assert_eq!(shortcut_missing(&wide), Ok(true));
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        assert_eq!(shortcut_missing(&wide), Ok(false));
        drop(file);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn fresh_setup_waits_for_foreground_and_requests_only_once() {
        let pending = AtomicU8::new(FRESH);
        assert_eq!(
            claim(&pending, Pin::Unpinned, true, false, false),
            Ok(false)
        );
        assert_eq!(pending.load(Ordering::Acquire), FRESH);
        assert_eq!(claim(&pending, Pin::Unpinned, true, true, false), Ok(true));
        assert_eq!(claim(&pending, Pin::Unpinned, true, true, false), Ok(false));
    }

    #[test]
    fn existing_choices_and_manual_requests_do_not_trigger_default_pinning() {
        for (pending, pin, requesting) in [
            (NONE, Pin::Unpinned, false),
            (FRESH, Pin::Pinned, false),
            (FRESH, Pin::Unpinned, true),
        ] {
            let pending = AtomicU8::new(pending);
            assert_eq!(claim(&pending, pin, true, true, requesting), Ok(false));
            assert_eq!(pending.load(Ordering::Acquire), NONE);
        }
    }

    #[test]
    fn setup_failures_are_reported_once_without_claiming_a_pin() {
        for (initial, pin, allowed) in [
            (FAILED, Pin::Unpinned, true),
            (FRESH, Pin::Error, true),
            (FRESH, Pin::Unknown, true),
            (FRESH, Pin::Unpinned, false),
        ] {
            let pending = AtomicU8::new(initial);
            assert!(claim(&pending, pin, allowed, false, false).is_ok());
            assert!(claim(&pending, pin, allowed, true, false).is_err());
            assert_eq!(claim(&pending, pin, allowed, true, false), Ok(false));
        }
    }
}
