#![allow(unsafe_code)]
//! A minimal synchronous `WinHTTP` client for Microsoft Graph, used only on
//! the worker thread. The host is fixed to `graph.microsoft.com` over TLS 1.2
//! or 1.3, redirects and cookies are disabled (a redirect is returned as a
//! failed status, never followed), and responses are capped. Every request
//! carries a fresh `client-request-id`, as Graph recommends for support.

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use companion::graph::{self, Cause, Stage};
use companion::graph_headers;
use companion::json::MAX_RESPONSE_BYTES;
use companion::token::{self, AccessToken};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, GetLastError};
use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
use windows_sys::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_COOKIES,
    WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2,
    WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_QUERY_DATE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_RETRY_AFTER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};

/// Resolve, connect, send and receive timeouts in milliseconds.
const TIMEOUTS: [i32; 4] = [10_000, 10_000, 10_000, 15_000];
const CHUNK: u32 = 16 * 1024;

pub(super) struct Response {
    pub status: u32,
    pub retry_after: Option<String>,
    pub server_date: Option<String>,
    /// Graph's `request-id`; read only in debug builds, for the log.
    #[cfg_attr(not(debug_assertions), allow(dead_code, reason = "Debug log only"))]
    pub request_id: Option<String>,
    pub body: Vec<u8>,
}

/// An owned `WinHTTP` handle, closed on drop.
struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void, stage: Stage) -> Result<Self, Cause> {
        if raw.is_null() {
            Err(last_error(stage))
        } else {
            Ok(Self(raw))
        }
    }

    fn set_option(&self, option: u32, value: u32, stage: Stage) -> Result<(), Cause> {
        // SAFETY: The handle is live and the option receives a four-byte value.
        let set = unsafe { WinHttpSetOption(self.0, option, (&raw const value).cast(), 4) };
        if set == 0 {
            Err(last_error(stage))
        } else {
            Ok(())
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: This guard is the sole owner of a live WinHTTP handle.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn last_error(stage: Stage) -> Cause {
    // SAFETY: GetLastError reads the calling thread's last error.
    Cause::Transport(stage, unsafe { GetLastError() })
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

fn search_language() -> Option<&'static str> {
    let mut languages = [0_u16; 1024];
    let mut size = 1024;
    let mut count = 0;
    // SAFETY: The buffer has `size` writable UTF-16 units. Both outputs are
    // writable. On failure (including insufficient space), neither is read.
    if unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &raw mut count,
            languages.as_mut_ptr(),
            &raw mut size,
        )
    } == 0
        || count == 0
    {
        return None;
    }
    graph_headers::preferred_language(languages.get(..usize::try_from(size).ok()?)?)
}

/// A fresh random `client-request-id`; all zeros only if the system random
/// generator fails, which still yields a well-formed GUID.
fn client_request_id() -> String {
    let mut random = [0_u8; 16];
    // SAFETY: The buffer has 16 writable bytes; a null algorithm handle is
    // valid with the system-preferred generator flag.
    unsafe {
        BCryptGenRandom(
            ptr::null_mut(),
            random.as_mut_ptr(),
            16,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        );
    }
    graph::request_id(random)
}

/// Request headers holding the bearer token, wiped on drop.
struct Headers(Vec<u16>);

impl Headers {
    fn push(&mut self, text: &str) {
        self.0.extend(text.encode_utf16());
    }
}

impl Drop for Headers {
    fn drop(&mut self) {
        token::wipe(&mut self.0);
    }
}

/// A session connected to Graph.
pub(super) struct Client {
    // Field order closes the connection before the session.
    connection: Handle,
    _session: Handle,
}

impl Client {
    pub(super) fn new() -> Result<Self, Cause> {
        let agent = wide(concat!("OpenCompanion/", env!("CARGO_PKG_VERSION")));
        // SAFETY: The agent string is NUL-terminated; null proxy arguments
        // select automatic proxy discovery; flags 0 open a synchronous session.
        let session = Handle::new(
            unsafe {
                WinHttpOpen(
                    agent.as_ptr(),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    ptr::null(),
                    ptr::null(),
                    0,
                )
            },
            Stage::Open,
        )?;
        session.set_option(
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
            Stage::Open,
        )?;
        session.set_option(
            WINHTTP_OPTION_REDIRECT_POLICY,
            WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
            Stage::Open,
        )?;
        let [resolve, connect, send, receive] = TIMEOUTS;
        // SAFETY: The session handle is live.
        if unsafe { WinHttpSetTimeouts(session.0, resolve, connect, send, receive) } == 0 {
            return Err(last_error(Stage::Open));
        }
        let host = wide(graph::host());
        // SAFETY: The session is live and the host string is NUL-terminated.
        let connection = Handle::new(
            unsafe { WinHttpConnect(session.0, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0) },
            Stage::Connect,
        )?;
        Ok(Self {
            connection,
            _session: session,
        })
    }

    /// Sends one HTTPS request to Graph and reads the capped response.
    /// `path` must come from `companion::graph`; `prefer` is a validated
    /// `Prefer` value; `body` is JSON. Returns the `client-request-id` sent.
    pub(super) fn send(
        &self,
        path: &str,
        token: &AccessToken,
        prefer: Option<&str>,
        body: Option<&[u8]>,
    ) -> (String, Result<Response, Cause>) {
        let id = client_request_id();
        let result = self.exchange(path, token, prefer, body, &id);
        (id, result)
    }

    fn exchange(
        &self,
        path: &str,
        token: &AccessToken,
        prefer: Option<&str>,
        body: Option<&[u8]>,
        id: &str,
    ) -> Result<Response, Cause> {
        if !path.starts_with("/v1.0/") || path.bytes().any(|byte| !byte.is_ascii_graphic()) {
            return Err(Cause::Local);
        }
        let verb = wide(if body.is_some() { "POST" } else { "GET" });
        let object = wide(path);
        // SAFETY: The connection is live; strings are NUL-terminated; null
        // version, referrer and accept types select the defaults.
        let request = Handle::new(
            unsafe {
                WinHttpOpenRequest(
                    self.connection.0,
                    verb.as_ptr(),
                    object.as_ptr(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    WINHTTP_FLAG_SECURE,
                )
            },
            Stage::Send,
        )?;
        request.set_option(
            WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS,
            Stage::Send,
        )?;
        let mut headers = Headers(Vec::with_capacity(token.bytes().len() + 200));
        headers.push("Authorization: Bearer ");
        // The token holds only base64url characters and dots.
        headers
            .0
            .extend(token.bytes().iter().map(|byte| u16::from(*byte)));
        headers.push("\r\nAccept: application/json\r\nclient-request-id: ");
        headers.push(id);
        headers.push("\r\n");
        let language = if graph_headers::is_search(path, body.is_some()) {
            search_language()
        } else {
            None
        };
        graph_headers::append(&mut headers.0, path, body.is_some(), language);
        if let Some(prefer) = prefer {
            headers.push("Prefer: ");
            headers.push(prefer);
            headers.push("\r\n");
        }
        if body.is_some() {
            headers.push("Content-Type: application/json\r\n");
        }
        let header_length = u32::try_from(headers.0.len()).map_err(|_| Cause::Local)?;
        let body = body.unwrap_or_default();
        let body_length = u32::try_from(body.len()).map_err(|_| Cause::Local)?;
        // SAFETY: The request is live; the header buffer holds
        // `header_length` UTF-16 units and the body `body_length` bytes, both
        // alive until the synchronous call returns.
        let sent = unsafe {
            WinHttpSendRequest(
                request.0,
                headers.0.as_ptr(),
                header_length,
                body.as_ptr().cast(),
                body_length,
                body_length,
                0,
            )
        };
        let sent = if sent == 0 {
            Err(last_error(Stage::Send))
        } else {
            Ok(())
        };
        drop(headers);
        sent?;
        // SAFETY: The request is live and was sent; the reserved argument is null.
        if unsafe { WinHttpReceiveResponse(request.0, ptr::null_mut()) } == 0 {
            return Err(last_error(Stage::Receive));
        }
        let status = query_status(&request)?;
        let retry_after = query_text(
            &request,
            WINHTTP_QUERY_RETRY_AFTER,
            None,
            Some("18446744073709551615"),
        );
        let server_date = query_text(&request, WINHTTP_QUERY_DATE, None, None);
        #[cfg(debug_assertions)]
        let request_id = query_text(
            &request,
            windows_sys::Win32::Networking::WinHttp::WINHTTP_QUERY_CUSTOM,
            Some(windows_sys::w!("request-id")),
            None,
        );
        #[cfg(not(debug_assertions))]
        let request_id = None;
        // The status and retry header are sufficient for throttling. Reading
        // its body must not prevent the shared wait from being recorded.
        let body = if matches!(status, 429 | 503) {
            Vec::new()
        } else {
            read_body(&request)?
        };
        Ok(Response {
            status,
            retry_after,
            server_date,
            request_id,
            body,
        })
    }
}

fn query_status(request: &Handle) -> Result<u32, Cause> {
    let mut value = 0_u32;
    let mut size = 4_u32;
    // SAFETY: The request is live and the output is a writable four-byte value.
    let read = unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&raw mut value).cast(),
            &raw mut size,
            ptr::null_mut(),
        )
    };
    if read == 0 {
        Err(last_error(Stage::Receive))
    } else {
        Ok(value)
    }
}

fn query_text(
    request: &Handle,
    query: u32,
    name: Option<*const u16>,
    overlong: Option<&str>,
) -> Option<String> {
    let mut buffer = [0_u16; 64];
    let mut size = u32::try_from(core::mem::size_of_val(&buffer)).ok()?;
    // SAFETY: The request is live, the optional name is a static
    // NUL-terminated string, and the buffer has `size` writable bytes.
    let read = unsafe {
        WinHttpQueryHeaders(
            request.0,
            query,
            name.unwrap_or(ptr::null()),
            buffer.as_mut_ptr().cast(),
            &raw mut size,
            ptr::null_mut(),
        )
    };
    if read == 0 {
        // An oversized Retry-After must not be mistaken for an absent one.
        if unsafe { GetLastError() } == ERROR_INSUFFICIENT_BUFFER {
            return overlong.map(String::from);
        }
        return None;
    }
    let units = usize::try_from(size).ok()? / 2;
    super::utf::utf8(buffer.get(..units)?, true)
}

fn read_body(request: &Handle) -> Result<Vec<u8>, Cause> {
    let mut body = Vec::new();
    loop {
        let start = body.len();
        if start > MAX_RESPONSE_BYTES {
            return Err(Cause::TooLarge);
        }
        body.resize(start + CHUNK as usize, 0);
        let mut read = 0_u32;
        // SAFETY: The request is live and the buffer has CHUNK writable bytes
        // after `start`.
        let ok = unsafe {
            WinHttpReadData(
                request.0,
                body.as_mut_ptr().add(start).cast(),
                CHUNK,
                &raw mut read,
            )
        };
        if ok == 0 {
            return Err(last_error(Stage::Read));
        }
        let read = usize::try_from(read).map_err(|_| Cause::Local)?;
        body.truncate(start + read);
        if read == 0 {
            return if body.len() > MAX_RESPONSE_BYTES {
                Err(Cause::TooLarge)
            } else {
                Ok(body)
            };
        }
    }
}
