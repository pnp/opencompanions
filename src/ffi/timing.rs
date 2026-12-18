#![allow(unsafe_code)]

use core::ptr;
use windows_sys::Win32::Foundation::{FILETIME, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::Storage::FileSystem::WriteFile;
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE};
use windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringA;
use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

fn filetime_value(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

fn unavailable() {
    // SAFETY: The diagnostic is a static NUL-terminated ASCII string.
    unsafe {
        OutputDebugStringA(
            c"OpenCompanion cold-start timing unavailable"
                .as_ptr()
                .cast(),
        );
    };
}

/// Logs launch timings (debug builds only, R10): `first_frame_ms` when the
/// first frame is presented and `first_content_ms` when useful content is
/// first presented (the same value when the first frame already has it).
/// Milliseconds since process creation, after DWM composed the frame.
pub fn mark(frame: bool, content: bool) {
    // SAFETY: DwmFlush takes no pointers and runs only at a presentation boundary.
    if unsafe { DwmFlush() } < 0 {
        unavailable();
        return;
    }
    let Some(milliseconds) = elapsed() else {
        unavailable();
        return;
    };
    if frame {
        write(b"OpenCompanion first_frame_ms=", milliseconds);
    }
    if content {
        write(b"OpenCompanion first_content_ms=", milliseconds);
    }
}

/// Fixed stage names and elapsed time only; no account or record data.
pub(super) fn stage(prefix: &[u8]) {
    if let Some(milliseconds) = elapsed() {
        write(prefix, milliseconds);
    } else {
        unavailable();
    }
}

/// One bounded line per attempted request, including requests deferred locally.
pub(super) fn network(
    endpoint: companion::graph::Endpoint,
    elapsed: u64,
    status: u32,
    sent: bool,
    wait: u64,
) {
    let message = alloc::format!(
        "OpenCompanion network family={endpoint:?} sent={} elapsed_ms={elapsed} status={status} wait_seconds={wait}\n\0",
        u8::from(sent),
    );
    output(message.as_bytes());
}

pub(super) fn throttle(endpoint: companion::graph::Endpoint, status: u32, wait: u64) {
    let message = alloc::format!(
        "OpenCompanion throttle family={endpoint:?} status={status} wait_seconds={wait}\n\0"
    );
    output(message.as_bytes());
}

fn elapsed() -> Option<u64> {
    let mut created = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut exited = created;
    let mut kernel = created;
    let mut user = created;
    // SAFETY: GetCurrentProcess returns a valid pseudo-handle, and all four
    // output structures are initialized and writable.
    let process_times = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    };
    if process_times == 0 {
        return None;
    }
    let mut now = created;
    // SAFETY: `now` is an initialized, writable FILETIME.
    unsafe { GetSystemTimePreciseAsFileTime(&raw mut now) };
    Some(filetime_value(now).checked_sub(filetime_value(created))? / 10_000)
}

fn write(prefix: &[u8], mut milliseconds: u64) {
    let mut digits = [0_u8; 20];
    let mut count = 0;
    loop {
        let Ok(digit) = u8::try_from(milliseconds % 10) else {
            unavailable();
            return;
        };
        digits[count] = b'0' + digit;
        count += 1;
        milliseconds /= 10;
        if milliseconds == 0 {
            break;
        }
    }
    let mut message = [0_u8; 64];
    message[..prefix.len()].copy_from_slice(prefix);
    let mut length = prefix.len();
    for digit in digits[..count].iter().rev() {
        message[length] = *digit;
        length += 1;
    }
    message[length] = b'\n';
    length += 1;
    output(&message[..=length]);
}

fn output(message: &[u8]) {
    let Ok(byte_length) = u32::try_from(message.len().saturating_sub(1)) else {
        unavailable();
        return;
    };

    // SAFETY: The fixed buffer is NUL-terminated and remains live throughout
    // both calls; stderr is used only when Windows supplied a valid handle.
    unsafe {
        OutputDebugStringA(message.as_ptr());
        let stderr = GetStdHandle(STD_ERROR_HANDLE);
        if !stderr.is_null() && stderr != INVALID_HANDLE_VALUE {
            let mut written = 0;
            if WriteFile(
                stderr,
                message.as_ptr(),
                byte_length,
                &raw mut written,
                ptr::null_mut(),
            ) == 0
                || written != byte_length
            {
                unavailable();
            }
        }
    }
}
