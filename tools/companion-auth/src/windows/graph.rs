use super::{AuthResult, Failure, Stage, cancelled, invalid, now, process, process::Child};
use alloc::{string::String, vec::Vec};
use companion::token::AccessToken;
use core::{ffi::c_void, ptr, ptr::NonNull};
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2,
    WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_QUERY_CUSTOM,
    WINHTTP_QUERY_DATE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_RETRY_AFTER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts,
};
use windows::core::{Error, HRESULT, PCWSTR, Result, w};

struct Handle(NonNull<c_void>);

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self> {
        NonNull::new(raw).map(Self).ok_or_else(Error::from_thread)
    }

    fn raw(&self) -> *mut c_void {
        self.0.as_ptr()
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: Each handle is uniquely owned; dependent requests drop first.
        let _ = unsafe { WinHttpCloseHandle(self.raw()) };
    }
}

struct Header(Vec<u16>);

impl Drop for Header {
    fn drop(&mut self) {
        companion::token::wipe(&mut self.0);
    }
}

fn checkpoint(started: u64, expires: u64, child: Option<&Child>) -> Result<()> {
    // SAFETY: Monotonic clock has no preconditions.
    if unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() }
        .saturating_sub(started)
        >= crate::proof::BUDGET_MS
        || expires <= now()?.saturating_add(1)
    {
        return Err(timed_out());
    }
    if let Some(child) = child {
        if !child.wait(0)? {
            return Err(cancelled());
        }
    }
    Ok(())
}

pub(super) fn object(
    token: &AccessToken,
    expires: u64,
    child: Option<&Child>,
) -> AuthResult<String> {
    let body = read(token, w!("/v1.0/me?$select=id"), expires, child)?;
    companion::auth::graph_object(&body).map_err(|_| Failure::at(Stage::Identity, invalid()))
}

struct Response {
    status: u32,
    retry_after: Option<u64>,
    throttle_reason: Option<&'static str>,
    body: Vec<u8>,
}

fn read(
    token: &AccessToken,
    path: PCWSTR,
    expires: u64,
    child: Option<&Child>,
) -> AuthResult<Vec<u8>> {
    // SAFETY: Monotonic clock has no preconditions.
    let started = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
    read_with(
        expires,
        || {
            request(token, path, started, expires, child)
                .map_err(|error| Failure::at(Stage::GraphTransport, error))
        },
        |delay| {
            wait(delay, started, expires, child)
                .map_err(|error| Failure::at(Stage::GraphTransport, error))
        },
        || {
            // SAFETY: Monotonic clock has no preconditions.
            let elapsed =
                unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() }
                    .saturating_sub(started);
            Ok((elapsed, now()?))
        },
    )
}

fn read_with(
    expires: u64,
    mut send: impl FnMut() -> AuthResult<Response>,
    mut pause: impl FnMut(u32) -> AuthResult<()>,
    mut clock: impl FnMut() -> AuthResult<(u64, u64)>,
) -> AuthResult<Vec<u8>> {
    let mut retry = crate::proof::Retry::new();
    loop {
        let (elapsed, current) = clock()?;
        if elapsed >= crate::proof::BUDGET_MS || expires <= current.saturating_add(1) {
            return Err(Failure::at(Stage::GraphTransport, timed_out()));
        }
        let response = send()?;
        let (elapsed, current) = clock()?;
        if response.status == 200 {
            if elapsed >= crate::proof::BUDGET_MS || expires <= current.saturating_add(1) {
                return Err(Failure::at(Stage::GraphTransport, timed_out()));
            }
            return Ok(response.body);
        }
        let mut failure = Failure::http(response.status, response.retry_after);
        failure.service_code = crate::proof::service_code(&response.body);
        failure.throttle_reason = response.throttle_reason;
        let validity = expires
            .saturating_sub(current)
            .saturating_sub(1)
            .saturating_mul(1000);
        let Some(delay) = retry.delay(response.status, response.retry_after, elapsed, validity)
        else {
            return Err(failure);
        };
        let mut diagnostic = String::new();
        let _ = core::fmt::write(
            &mut diagnostic,
            format_args!(
                "Native auth retry: stage=graph-http http_status={} wait_seconds={}\n",
                response.status,
                delay / 1000
            ),
        );
        let _ = process::diagnostic(diagnostic.as_bytes());
        pause(delay)?;
    }
}

fn timed_out() -> Error {
    Error::from_hresult(HRESULT::from_win32(1460))
}

fn wait(delay: u32, started: u64, expires: u64, child: Option<&Child>) -> Result<()> {
    let mut remaining = delay;
    while remaining > 0 {
        checkpoint(started, expires, child)?;
        let slice = remaining.min(250);
        if let Some(child) = child {
            if !child.wait(slice)? {
                return Err(cancelled());
            }
        } else {
            // SAFETY: Sleeps only this helper's main thread for a bounded slice.
            unsafe { windows_sys::Win32::System::Threading::Sleep(slice) };
        }
        remaining -= slice;
    }
    checkpoint(started, expires, child)
}

fn query_text(request: &Handle, query: u32, name: PCWSTR) -> Option<String> {
    let mut buffer = [0_u16; 64];
    let mut length = 128;
    // SAFETY: Live request, static query, and a writable buffer of length bytes.
    let result = unsafe {
        WinHttpQueryHeaders(
            request.raw(),
            query,
            name,
            Some(buffer.as_mut_ptr().cast()),
            &raw mut length,
            ptr::null_mut(),
        )
    };
    if let Err(error) = result {
        return (error.code() == HRESULT::from_win32(122))
            .then(|| String::from("18446744073709551615"));
    }
    let units = usize::try_from(length).ok()?.checked_div(2)?;
    String::from_utf16(buffer.get(..units)?).ok()
}

fn request(
    token: &AccessToken,
    path: PCWSTR,
    started: u64,
    expires: u64,
    child: Option<&Child>,
) -> Result<Response> {
    checkpoint(started, expires, child)?;
    super::diagnostics::trace(Stage::GraphTransport, "request");
    // SAFETY: Static terminated strings and OS-managed proxy configuration.
    let session = Handle::new(unsafe {
        WinHttpOpen(
            w!("CompanionsAuth"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    })?;
    let tls =
        (WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3).to_ne_bytes();
    // SAFETY: Live synchronous session and correctly sized DWORD option buffer.
    unsafe {
        WinHttpSetOption(
            Some(session.raw().cast_const()),
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            Some(&tls),
        )?;
    }
    timeouts(&session, started, expires, child)?;
    // SAFETY: The session outlives the connection; the destination is fixed.
    let connection =
        Handle::new(unsafe { WinHttpConnect(session.raw(), w!("graph.microsoft.com"), 443, 0) })?;
    // SAFETY: Callers supply static terminated paths; parents outlive the request.
    let request = Handle::new(unsafe {
        WinHttpOpenRequest(
            connection.raw(),
            w!("GET"),
            path,
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    })?;
    let redirects = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
    // SAFETY: Live request and a correctly sized DWORD; credentials cannot redirect.
    unsafe {
        WinHttpSetOption(
            Some(request.raw().cast_const()),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&redirects),
        )?;
    }
    let mut header = Header("Authorization: Bearer ".encode_utf16().collect());
    header
        .0
        .extend(token.bytes().iter().map(|byte| u16::from(*byte)));
    header.0.extend("\r\n".encode_utf16());
    let mut status = 0_u32;
    let mut length = 4;
    timeouts(&request, started, expires, child)?;
    // SAFETY: All buffers remain live for these synchronous calls.
    unsafe {
        WinHttpSendRequest(request.raw(), Some(&header.0), None, 0, 0, 0)?;
    }
    drop(header);
    timeouts(&request, started, expires, child)?;
    // SAFETY: Live request and writable status/length buffers.
    unsafe {
        WinHttpReceiveResponse(request.raw(), ptr::null_mut())?;
        WinHttpQueryHeaders(
            request.raw(),
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &raw mut length,
            ptr::null_mut(),
        )?;
    }
    let retry_header = query_text(&request, WINHTTP_QUERY_RETRY_AFTER, PCWSTR::null());
    super::diagnostics::trace(Stage::GraphHttp, "response");
    let date = retry_header
        .as_ref()
        .and_then(|_| query_text(&request, WINHTTP_QUERY_DATE, PCWSTR::null()));
    let retry_after = crate::proof::retry_after(now()?, retry_header.as_deref(), date.as_deref());
    checkpoint(started, expires, child)?;
    let throttle_reason = if matches!(status, 429 | 503) {
        crate::proof::throttle_reason(
            query_text(
                &request,
                WINHTTP_QUERY_CUSTOM,
                w!("x-ms-throttle-information"),
            )
            .as_deref(),
        )
    } else {
        None
    };
    let body = read_body(&request, started, expires, child);
    Ok(Response {
        status,
        retry_after,
        throttle_reason,
        body: if status == 200 {
            body?
        } else {
            body.unwrap_or_default()
        },
    })
}

fn timeouts(request: &Handle, started: u64, expires: u64, child: Option<&Child>) -> Result<()> {
    checkpoint(started, expires, child)?;
    // SAFETY: Monotonic clock has no preconditions.
    let elapsed = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() }
        .saturating_sub(started);
    let validity = expires
        .saturating_sub(now()?)
        .saturating_sub(1)
        .saturating_mul(1000);
    let remaining = crate::proof::BUDGET_MS
        .saturating_sub(elapsed)
        .min(validity);
    let timeout = i32::try_from(remaining.clamp(1, 10_000)).map_err(|_| invalid())?;
    // SAFETY: Live request/session and positive bounded millisecond timeouts.
    unsafe { WinHttpSetTimeouts(request.raw(), timeout, timeout, timeout, timeout) }
}

fn read_body(
    request: &Handle,
    started: u64,
    expires: u64,
    child: Option<&Child>,
) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        timeouts(request, started, expires, child)?;
        let mut chunk = [0; 1024];
        let mut received = 0;
        // SAFETY: The synchronous request writes at most the buffer's capacity.
        unsafe {
            WinHttpReadData(
                request.raw(),
                chunk.as_mut_ptr().cast(),
                1024,
                &raw mut received,
            )
        }?;
        if received == 0 {
            break;
        }
        let received = usize::try_from(received).map_err(|_| invalid())?;
        if received > chunk.len() || body.len() + received > 4096 {
            return Err(invalid());
        }
        body.extend_from_slice(&chunk[..received]);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    fn response(status: u32, seconds: Option<u64>) -> Response {
        Response {
            status,
            retry_after: seconds,
            throttle_reason: None,
            body: b"{}".to_vec(),
        }
    }

    #[test]
    fn proof_retries_a_throttle_then_returns_the_successful_response() {
        let requests = Cell::new(0);
        let elapsed = Cell::new(0_u64);
        let result = read_with(
            100,
            || {
                requests.set(requests.get() + 1);
                Ok(response(
                    if requests.get() == 1 { 429 } else { 200 },
                    Some(21),
                ))
            },
            |delay| {
                elapsed.set(elapsed.get() + u64::from(delay));
                Ok(())
            },
            || Ok((elapsed.get(), elapsed.get() / 1000)),
        )
        .unwrap();
        assert_eq!(result, b"{}");
        assert_eq!(requests.get(), 2);
        assert_eq!(elapsed.get(), 21_000);
    }

    #[test]
    fn repeated_throttles_stop_and_permanent_errors_do_not_retry() {
        for (status, expected) in [(429, 3), (503, 3), (401, 1), (403, 1)] {
            let requests = Cell::new(0);
            let elapsed = Cell::new(0_u64);
            let error = read_with(
                100,
                || {
                    requests.set(requests.get() + 1);
                    Ok(response(status, Some(1)))
                },
                |delay| {
                    elapsed.set(elapsed.get() + u64::from(delay));
                    Ok(())
                },
                || Ok((elapsed.get(), elapsed.get() / 1000)),
            )
            .unwrap_err();
            assert_eq!(error.stage, Stage::GraphHttp);
            assert_eq!(error.status, Some(status));
            assert_eq!(requests.get(), expected);
        }
    }

    #[test]
    fn cancelled_wait_stops_before_another_request() {
        let requests = Cell::new(0);
        let error = read_with(
            100,
            || {
                requests.set(requests.get() + 1);
                Ok(response(429, Some(1)))
            },
            |_| Err(Failure::at(Stage::GraphTransport, cancelled())),
            || Ok((0, 0)),
        )
        .unwrap_err();
        assert_eq!(error.code(), cancelled().code());
        assert_eq!(requests.get(), 1);
    }

    #[test]
    fn expired_budget_or_credential_never_accepts_a_late_success() {
        for (late_elapsed, late_time) in [(30_000, 30), (1000, 100)] {
            let elapsed = Cell::new(0_u64);
            let clock = Cell::new(0_u64);
            let error = read_with(
                100,
                || {
                    elapsed.set(late_elapsed);
                    clock.set(late_time);
                    Ok(response(200, None))
                },
                |_| panic!("success must not retry"),
                || Ok((elapsed.get(), clock.get())),
            )
            .unwrap_err();
            assert_eq!(error.code(), timed_out().code());
        }
    }

    #[test]
    fn oversized_wait_and_expiry_during_wait_cannot_start_another_request() {
        let requests = Cell::new(0);
        let error = read_with(
            100,
            || {
                requests.set(requests.get() + 1);
                Ok(response(429, Some(60)))
            },
            |_| panic!("server delay exceeds the whole proof budget"),
            || Ok((0, 0)),
        )
        .unwrap_err();
        assert_eq!(error.retry_after, Some(60));
        assert_eq!(requests.get(), 1);
        let now = Cell::new(0_u64);
        let error = read_with(
            100,
            || {
                requests.set(requests.get() + 1);
                Ok(response(429, Some(1)))
            },
            |_| {
                now.set(100);
                Ok(())
            },
            || Ok((0, now.get())),
        )
        .unwrap_err();
        assert_eq!(error.code(), timed_out().code());
        assert_eq!(requests.get(), 2);
    }

    #[test]
    #[ignore = "requires an explicitly configured live Windows work account"]
    fn live_wam_grant_supports_companion_reads_and_pinned_reacquisition() {
        let client = std::env::var("OPENCOMPANION_AUTH_CLIENT_ID")
            .expect("set the client ID explicitly for live validation");
        let mut broker = crate::windows::wam::Broker::new(&client).unwrap();
        let credential = broker.acquire(false, None, None).unwrap();
        assert_eq!(
            object(&credential.token, credential.expires, None).unwrap(),
            credential.owner.object()
        );
        for (name, path) in [
            ("calendar", w!("/v1.0/me/events?$top=1&$select=id")),
            ("files", w!("/v1.0/me/insights/used?$top=1&$select=id")),
            ("people", w!("/v1.0/me/people?$top=1&$select=id")),
        ] {
            let body = read(&credential.token, path, credential.expires, None)
                .unwrap_or_else(|error| panic!("{name} read failed: {:?}", error.code()));
            assert!(!body.is_empty());
        }
        let renewed = broker.acquire(false, None, None).unwrap();
        assert!(credential.owner == renewed.owner);
        assert!(renewed.expires >= credential.expires);
    }
}
