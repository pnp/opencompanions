#![allow(unsafe_code)]
//! One bounded Work IQ request. Shared by the native probe and Ask worker.

use alloc::{string::String, vec::Vec};
use companion::{
    token::AccessToken,
    workiq::{self, Reply},
};
use core::fmt::Write;
use core::{ffi::c_void, ptr};
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::{
    ERROR_WINHTTP_TIMEOUT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_COOKIES,
    WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2,
    WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts,
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    Cancelled,
    Transport(u32),
    Http(u32),
    Protocol(workiq::Error),
}

impl Error {
    pub(super) const fn message(self) -> &'static str {
        match self {
            Self::Http(401) => "Work IQ sign-in expired. Close and reopen the companion",
            Self::Http(403) => "Work IQ denied access. Check consent, billing and user assignment",
            Self::Http(429) => "Work IQ throttled this request. Wait before trying again",
            Self::Http(_) => "Work IQ returned a service error. No automatic retry",
            Self::Cancelled => "Request cancelled. It may already have been processed",
            Self::Transport(ERROR_WINHTTP_TIMEOUT) => {
                "Work IQ timed out. It may have been processed. No automatic retry"
            }
            Self::Transport(_) => {
                "The response did not arrive. It may have been processed. No automatic retry"
            }
            Self::Protocol(workiq::Error::Incomplete) => {
                "Work IQ did not complete the task. No automatic retry"
            }
            Self::Protocol(_) => "Work IQ returned an unsupported response. No automatic retry",
        }
    }
}

struct Handle(*mut c_void);

fn last_error() -> Error {
    // SAFETY: Reads this thread's most recent Windows error.
    Error::Transport(unsafe { GetLastError() })
}

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, Error> {
        if raw.is_null() {
            Err(last_error())
        } else {
            Ok(Self(raw))
        }
    }

    fn option(&self, option: u32, value: u32) -> Result<(), Error> {
        // SAFETY: Live handle and correctly sized DWORD option.
        if unsafe { WinHttpSetOption(self.0, option, (&raw const value).cast(), 4) } == 0 {
            Err(last_error())
        } else {
            Ok(())
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: Unique live handle; request drops before its parents.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

struct Header(Vec<u16>);
impl Drop for Header {
    fn drop(&mut self) {
        companion::token::wipe(&mut self.0);
    }
}

struct Deadline<F> {
    started: u64,
    alive: F,
}
impl<F: Fn() -> bool> Deadline<F> {
    fn remaining(&self, now: u64) -> Result<i32, Error> {
        if !(self.alive)() {
            return Err(Error::Cancelled);
        }
        let remaining = 120_000_u64.saturating_sub(now.saturating_sub(self.started));
        if remaining == 0 {
            return Err(Error::Transport(ERROR_WINHTTP_TIMEOUT));
        }
        i32::try_from(remaining).map_err(|_| Error::Cancelled)
    }

    fn timeouts(&self, handle: &Handle) -> Result<(), Error> {
        // SAFETY: Monotonic system clock has no preconditions.
        let remaining = self.remaining(unsafe { GetTickCount64() })?;
        let timeout = (remaining / 4).clamp(1, 30_000);
        // SAFETY: Live synchronous handle and positive, bounded phase timeouts.
        if unsafe { WinHttpSetTimeouts(handle.0, timeout, timeout, timeout, remaining) } == 0 {
            Err(last_error())
        } else {
            Ok(())
        }
    }
}

fn identifier() -> Result<String, Error> {
    let mut random = [0_u8; 16];
    // SAFETY: Correctly sized writable buffer and the system RNG flag.
    if unsafe {
        BCryptGenRandom(
            ptr::null_mut(),
            random.as_mut_ptr(),
            16,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    } < 0
    {
        return Err(Error::Transport(0));
    }
    random[6] = (random[6] & 15) | 64;
    random[8] = (random[8] & 63) | 128;
    let hex = u128::from_be_bytes(random);
    let mut id = String::with_capacity(36);
    let _ = write!(
        id,
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        hex >> 96,
        (hex >> 80) & 0xffff,
        (hex >> 64) & 0xffff,
        (hex >> 48) & 0xffff,
        hex & 0xffff_ffff_ffff
    );
    Ok(id)
}

pub(super) fn send(
    token: &AccessToken,
    question: &str,
    context: Option<&str>,
    alive: impl Fn() -> bool,
) -> Result<Reply, Error> {
    // SAFETY: Static terminated strings and OS-managed proxy configuration.
    let session = Handle::new(unsafe {
        WinHttpOpen(
            windows_sys::w!("CompanionsAsk"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        )
    })?;
    session.option(
        WINHTTP_OPTION_SECURE_PROTOCOLS,
        WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
    )?;
    let first = {
        let id = identifier()?;
        let (zone, offset) = location()?;
        let body =
            workiq::request_at(question, context, &id, &zone, offset).map_err(Error::Protocol)?;
        let output = exchange(&session, token, &body, &alive)?;
        workiq::progress(&output, &id, None).map_err(Error::Protocol)?
    };
    follow_task(
        first,
        &alive,
        |task| {
            let id = identifier()?;
            let body = workiq::task_request(task, &id).map_err(Error::Protocol)?;
            let output = exchange(&session, token, &body, &alive)?;
            workiq::progress(&output, &id, Some(task)).map_err(Error::Protocol)
        },
        |millis| {
            // SAFETY: Pauses only the background worker, not the UI thread.
            unsafe { windows_sys::Win32::System::Threading::Sleep(millis) };
        },
    )
}

fn follow_task(
    first: workiq::Progress,
    alive: impl Fn() -> bool,
    mut poll: impl FnMut(&str) -> Result<workiq::Progress, Error>,
    mut wait: impl FnMut(u32),
) -> Result<Reply, Error> {
    let task = match first {
        workiq::Progress::Completed(reply) => return Ok(reply),
        workiq::Progress::Working(task) => task,
    };
    let mut delay = 1_000_u32;
    loop {
        for _ in 0..delay / 250 {
            if !alive() {
                return Err(Error::Cancelled);
            }
            wait(250);
        }
        if !alive() {
            return Err(Error::Cancelled);
        }
        match poll(&task)? {
            workiq::Progress::Completed(reply) => return Ok(reply),
            workiq::Progress::Working(next) if next == task => {}
            workiq::Progress::Working(_) => return Err(Error::Protocol(workiq::Error::Invalid)),
        }
        delay = delay.saturating_mul(2).min(15_000);
    }
}

fn exchange(
    session: &Handle,
    token: &AccessToken,
    body: &str,
    alive: impl Fn() -> bool,
) -> Result<Vec<u8>, Error> {
    // SAFETY: Monotonic system clock has no preconditions.
    let deadline = Deadline {
        started: unsafe { GetTickCount64() },
        alive,
    };
    deadline.timeouts(session)?;
    // SAFETY: Fixed TLS destination; parent handles outlive the request.
    let connection = Handle::new(unsafe {
        WinHttpConnect(
            session.0,
            windows_sys::w!("workiq.svc.cloud.microsoft"),
            443,
            0,
        )
    })?;
    // SAFETY: Static terminated parameters; synchronous request.
    let request = Handle::new(unsafe {
        WinHttpOpenRequest(
            connection.0,
            windows_sys::w!("POST"),
            windows_sys::w!("/a2a/"),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    })?;
    request.option(
        WINHTTP_OPTION_DISABLE_FEATURE,
        WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES,
    )?;
    let header = headers(token);
    let length = u32::try_from(body.len()).map_err(|_| Error::Protocol(workiq::Error::Invalid))?;
    deadline.timeouts(&request)?;
    // SAFETY: Buffers remain live during synchronous send. No automatic replay.
    if unsafe {
        WinHttpSendRequest(
            request.0,
            header.0.as_ptr(),
            u32::try_from(header.0.len()).map_err(|_| Error::Protocol(workiq::Error::Invalid))?,
            body.as_ptr().cast(),
            length,
            length,
            0,
        )
    } == 0
    {
        return Err(last_error());
    }
    drop(header);
    receive(&request, &deadline)
}

fn headers(token: &AccessToken) -> Header {
    // Keep a terminator between public literals in the executable. Otherwise
    // adjacent "Bearer " and "Content-Type" strings resemble an embedded token.
    let mut header = Header(
        "Content-Type: application/json\r\nAccept: application/json\r\nA2A-Version: 1.0\r\nAuthorization: Bearer \0"
            .encode_utf16()
            .collect(),
    );
    header.0.pop();
    header.0.extend(token.bytes().iter().map(|b| u16::from(*b)));
    header.0.extend("\r\n".encode_utf16());
    header
}

fn location() -> Result<(String, i32), Error> {
    use windows_sys::Win32::System::Time::{
        DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation,
    };
    let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
    // SAFETY: Correctly sized writable native time-zone structure.
    let status = unsafe { GetDynamicTimeZoneInformation(&raw mut zone) };
    let bias = match status {
        0 => 0,
        1 => zone.StandardBias,
        2 => zone.DaylightBias,
        _ => return Err(last_error()),
    };
    let length = zone
        .TimeZoneKeyName
        .iter()
        .position(|c| *c == 0)
        .ok_or(Error::Protocol(workiq::Error::Invalid))?;
    let name = String::from_utf16(&zone.TimeZoneKeyName[..length])
        .map_err(|_| Error::Protocol(workiq::Error::Invalid))?;
    Ok((name, -zone.Bias - bias))
}

fn receive(request: &Handle, deadline: &Deadline<impl Fn() -> bool>) -> Result<Vec<u8>, Error> {
    deadline.timeouts(request)?;
    let mut status = 0_u32;
    let mut bytes = 4;
    // SAFETY: Live request and writable DWORD buffers.
    if unsafe { WinHttpReceiveResponse(request.0, ptr::null_mut()) } == 0 {
        return Err(last_error());
    }
    // SAFETY: Live request and writable DWORD buffers.
    if unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&raw mut status).cast(),
            &raw mut bytes,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(last_error());
    }
    if status != 200 {
        return Err(Error::Http(status));
    }
    let mut output = Vec::new();
    loop {
        deadline.timeouts(request)?;
        let mut chunk = [0_u8; 4096];
        let mut read = 0;
        // SAFETY: Live synchronous request and correctly sized writable buffer.
        if unsafe { WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), 4096, &raw mut read) }
            == 0
        {
            return Err(last_error());
        }
        if read == 0 {
            break;
        }
        let read = usize::try_from(read).map_err(|_| Error::Protocol(workiq::Error::Invalid))?;
        if output.len().saturating_add(read) > workiq::MAX_RESPONSE_BYTES {
            return Err(Error::Protocol(workiq::Error::Invalid));
        }
        output.extend_from_slice(
            chunk
                .get(..read)
                .ok_or(Error::Protocol(workiq::Error::Invalid))?,
        );
    }
    // SAFETY: Monotonic system clock has no preconditions.
    deadline.remaining(unsafe { GetTickCount64() })?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_budget_expires_without_becoming_cancellation_or_an_infinite_wait() {
        let deadline = Deadline {
            started: 1_000,
            alive: || true,
        };
        assert_eq!(deadline.remaining(1_000), Ok(120_000));
        assert_eq!(deadline.remaining(31_000), Ok(90_000));
        assert_eq!(deadline.remaining(120_999), Ok(1));
        assert_eq!(
            deadline.remaining(121_000),
            Err(Error::Transport(ERROR_WINHTTP_TIMEOUT))
        );
        assert_eq!(
            deadline.remaining(u64::MAX),
            Err(Error::Transport(ERROR_WINHTTP_TIMEOUT))
        );
        let cancelled = Deadline {
            started: 1_000,
            alive: || false,
        };
        assert_eq!(cancelled.remaining(1_000), Err(Error::Cancelled));
    }

    fn reply() -> Reply {
        Reply {
            text: "Synthetic answer".into(),
            context: None,
        }
    }

    #[test]
    fn immediately_completed_task_needs_no_poll_or_pause() {
        assert_eq!(
            follow_task(
                workiq::Progress::Completed(reply()),
                || true,
                |_| panic!("Completed task must not be polled"),
                |_| panic!("Completed task must not wait"),
            ),
            Ok(reply())
        );
    }

    #[test]
    fn background_task_can_outlive_the_http_budget_without_resubmitting() {
        let elapsed = core::cell::Cell::new(0_u32);
        let polls = core::cell::Cell::new(0_u32);
        let result = follow_task(
            workiq::Progress::Working("synthetic-task".into()),
            || true,
            |task| {
                assert_eq!(task, "synthetic-task");
                polls.set(polls.get() + 1);
                if elapsed.get() < 180_000 {
                    Ok(workiq::Progress::Working(task.into()))
                } else {
                    Ok(workiq::Progress::Completed(reply()))
                }
            },
            |millis| {
                assert_eq!(millis, 250);
                elapsed.set(elapsed.get() + millis);
            },
        );
        assert_eq!(result, Ok(reply()));
        assert_eq!(elapsed.get(), 180_000);
        assert_eq!(polls.get(), 15);
    }

    #[test]
    fn cancellation_during_the_background_pause_does_not_poll() {
        let elapsed = core::cell::Cell::new(0);
        assert_eq!(
            follow_task(
                workiq::Progress::Working("synthetic-task".into()),
                || elapsed.get() < 500,
                |_| panic!("Cancelled task must not be polled"),
                |millis| elapsed.set(elapsed.get() + millis),
            ),
            Err(Error::Cancelled)
        );
        assert_eq!(elapsed.get(), 500);
    }

    #[test]
    fn failed_or_mismatched_task_is_not_replayed() {
        for (next, expected) in [
            (
                Err(Error::Transport(ERROR_WINHTTP_TIMEOUT)),
                Error::Transport(ERROR_WINHTTP_TIMEOUT),
            ),
            (
                Err(Error::Protocol(workiq::Error::Incomplete)),
                Error::Protocol(workiq::Error::Incomplete),
            ),
            (
                Ok(workiq::Progress::Working("another-task".into())),
                Error::Protocol(workiq::Error::Invalid),
            ),
        ] {
            let mut polls = 0;
            assert_eq!(
                follow_task(
                    workiq::Progress::Working("synthetic-task".into()),
                    || true,
                    |_| {
                        polls += 1;
                        next.clone()
                    },
                    |_| {},
                ),
                Err(expected)
            );
            assert_eq!(polls, 1);
        }
    }

    #[test]
    fn background_task_wait_uses_the_remaining_response_budget() {
        use windows_sys::Win32::Networking::WinHttp::{
            WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_OPTION_RECEIVE_TIMEOUT, WinHttpQueryOption,
        };
        // SAFETY: Static user agent, no proxy and no network request.
        let session = Handle::new(unsafe {
            WinHttpOpen(
                windows_sys::w!("CompanionsAsk"),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            )
        })
        .unwrap();
        let deadline = Deadline {
            // SAFETY: Monotonic system clock has no preconditions.
            started: unsafe { GetTickCount64() },
            alive: || true,
        };
        deadline.timeouts(&session).unwrap();
        let mut timeout = 0_u32;
        let mut bytes = 4;
        // SAFETY: Live session and correctly sized DWORD output.
        assert_ne!(
            unsafe {
                WinHttpQueryOption(
                    session.0,
                    WINHTTP_OPTION_RECEIVE_TIMEOUT,
                    (&raw mut timeout).cast(),
                    &raw mut bytes,
                )
            },
            0
        );
        assert!(timeout > 30_000 && timeout <= 120_000, "{timeout}");
    }

    #[test]
    fn binary_literal_separator_never_enters_authorization_on_the_wire() {
        let token = AccessToken::new(b"e30.e30.sig".to_vec()).unwrap();
        let header = headers(&token);
        assert!(!header.0.contains(&0));
        let text = String::from_utf16(&header.0).unwrap();
        let lines: Vec<_> = text.split("\r\n").collect();
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[3], "Authorization: Bearer e30.e30.sig");
        assert_eq!(lines[4], "");
    }
}
