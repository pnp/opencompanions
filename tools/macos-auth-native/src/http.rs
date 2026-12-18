#![allow(unsafe_code)]

use crate::Failure;
use companion::token::{AccessToken, Secret, wipe};
use std::{
    ffi::{CStr, c_char, c_int, c_long, c_void},
    ptr,
};

#[repr(C)]
struct List {
    data: *mut c_char,
    next: *mut Self,
}

#[link(name = "curl")]
unsafe extern "C" {
    fn curl_global_init(flags: c_long) -> c_int;
    fn curl_global_cleanup();
    fn curl_easy_init() -> *mut c_void;
    fn curl_easy_cleanup(handle: *mut c_void);
    fn curl_easy_setopt(handle: *mut c_void, option: c_int, ...) -> c_int;
    fn curl_easy_perform(handle: *mut c_void) -> c_int;
    fn curl_easy_getinfo(handle: *mut c_void, info: c_int, ...) -> c_int;
    fn curl_slist_append(list: *mut List, value: *const c_char) -> *mut List;
    fn curl_slist_free_all(list: *mut List);
}

struct Global;
impl Drop for Global {
    fn drop(&mut self) {
        // SAFETY: This process's synchronous request and easy handle are already finished.
        unsafe { curl_global_cleanup() };
    }
}

struct Headers(*mut List);
impl Drop for Headers {
    fn drop(&mut self) {
        // SAFETY: These list nodes/strings are owned by this wrapper until free_all.
        unsafe {
            let mut item = self.0;
            while !item.is_null() {
                let length = CStr::from_ptr((*item).data).to_bytes().len();
                wipe(std::slice::from_raw_parts_mut(
                    (*item).data.cast::<u8>(),
                    length,
                ));
                item = (*item).next;
            }
            curl_slist_free_all(self.0);
        }
    }
}

struct Easy(*mut c_void);
impl Drop for Easy {
    fn drop(&mut self) {
        // SAFETY: The request finished synchronously and this owns the live easy handle.
        unsafe { curl_easy_cleanup(self.0) };
    }
}

struct Body {
    bytes: Secret,
    limit: usize,
    refused: bool,
}

impl Body {
    fn append(&mut self, data: &[u8]) -> usize {
        if data.len() > self.limit.saturating_sub(self.bytes.len()) {
            self.refused = true;
            return 0;
        }
        self.bytes.0.extend_from_slice(data);
        data.len()
    }
}

extern "C" fn receive(data: *mut c_char, size: usize, count: usize, context: *mut c_void) -> usize {
    let Some(length) = size.checked_mul(count) else {
        return 0;
    };
    if data.is_null() || context.is_null() {
        return 0;
    }
    // SAFETY: libcurl supplies this readable byte range; context exclusively borrows the live Body
    // for the duration of synchronous perform. No pointer is retained after this callback.
    unsafe {
        let body = &mut *context.cast::<Body>();
        if length > body.limit.saturating_sub(body.bytes.len()) {
            body.refused = true;
            return 0;
        }
        body.append(std::slice::from_raw_parts(data.cast::<u8>(), length))
    }
}

fn check(code: c_int) -> Result<(), Failure> {
    if code == 0 {
        Ok(())
    } else {
        Err(Failure::new("http_transport", i64::from(code)))
    }
}

pub fn get(url: &CStr, token: &AccessToken, limit: usize) -> Result<Secret, Failure> {
    request(url, token, limit, None, Service::Graph)
}

#[cfg(feature = "calendar-app")]
pub fn calendar_view(url: &CStr, token: &AccessToken, limit: usize) -> Result<Secret, Failure> {
    request(url, token, limit, None, Service::CalendarView)
}

pub fn search(token: &AccessToken, body: &str) -> Result<Secret, Failure> {
    search_for(token, body, Service::Graph)
}

#[cfg(feature = "files-app")]
pub fn files_search(token: &AccessToken, body: &str) -> Result<Secret, Failure> {
    search_for(token, body, Service::FilesSearch)
}

fn search_for(token: &AccessToken, body: &str, service: Service) -> Result<Secret, Failure> {
    if body.len() > 8192 {
        return Err(Failure::new("http_request", 0));
    }
    request(
        c"https://graph.microsoft.com/v1.0/search/query",
        token,
        65_536,
        Some(body),
        service,
    )
}

#[derive(Clone, Copy)]
enum Service {
    Graph,
    #[cfg(feature = "calendar-app")]
    CalendarView,
    #[cfg(feature = "files-app")]
    FilesSearch,
    #[cfg(feature = "workiq-probe")]
    WorkIq {
        timeout_ms: c_long,
    },
}

impl Service {
    fn accepts(self, url: &CStr, limit: usize) -> bool {
        if limit == 0 {
            return false;
        }
        match self {
            Self::Graph => {
                limit <= 65_536
                    && url
                        .to_bytes()
                        .starts_with(b"https://graph.microsoft.com/v1.0/")
            }
            #[cfg(feature = "calendar-app")]
            Self::CalendarView => {
                limit <= companion::json::MAX_RESPONSE_BYTES
                    && url
                        .to_str()
                        .ok()
                        .and_then(companion::graph::calendar_view_link)
                        .is_some()
            }
            #[cfg(feature = "files-app")]
            Self::FilesSearch => {
                limit <= 65_536 && url == c"https://graph.microsoft.com/v1.0/search/query"
            }
            #[cfg(feature = "workiq-probe")]
            Self::WorkIq { timeout_ms } => {
                limit <= companion::workiq::MAX_RESPONSE_BYTES
                    && url == c"https://workiq.svc.cloud.microsoft/a2a/"
                    && (1..=120_000).contains(&timeout_ms)
            }
        }
    }

    fn timeout_ms(self) -> c_long {
        match self {
            Self::Graph => 20_000,
            #[cfg(feature = "calendar-app")]
            Self::CalendarView => 20_000,
            #[cfg(feature = "files-app")]
            Self::FilesSearch => 60_000,
            #[cfg(feature = "workiq-probe")]
            Self::WorkIq { timeout_ms } => timeout_ms,
        }
    }

    fn http_stage(self) -> &'static str {
        match self {
            Self::Graph => "graph_http",
            #[cfg(feature = "calendar-app")]
            Self::CalendarView => "graph_http",
            #[cfg(feature = "files-app")]
            Self::FilesSearch => "graph_http",
            #[cfg(feature = "workiq-probe")]
            Self::WorkIq { .. } => "workiq_http",
        }
    }
}

#[cfg(feature = "workiq-probe")]
pub fn workiq(token: &AccessToken, body: &str, timeout_ms: c_long) -> Result<Secret, Failure> {
    if body.len() > 32_768 {
        return Err(Failure::new("http_request", 0));
    }
    request(
        c"https://workiq.svc.cloud.microsoft/a2a/",
        token,
        companion::workiq::MAX_RESPONSE_BYTES,
        Some(body),
        Service::WorkIq { timeout_ms },
    )
}

fn request(
    url: &CStr,
    token: &AccessToken,
    limit: usize,
    post: Option<&str>,
    service: Service,
) -> Result<Secret, Failure> {
    if !service.accepts(url, limit) {
        return Err(Failure::new("http_request", 0));
    }
    // SAFETY: Requests run sequentially after broker startup/shutdown; CURL_GLOBAL_DEFAULT is 3.
    check(unsafe { curl_global_init(3) })?;
    let _global = Global;
    let mut header = Secret(Vec::with_capacity(token.bytes().len() + 23));
    header.0.extend_from_slice(b"Authorization: Bearer ");
    header.0.extend_from_slice(token.bytes());
    header.0.push(0);
    // SAFETY: The validated token cannot contain a NUL or line break; slist_append copies the string.
    let raw = unsafe { curl_slist_append(ptr::null_mut(), header.as_ptr().cast()) };
    if raw.is_null() {
        return Err(Failure::new("http_allocation", 0));
    }
    let mut headers = Headers(raw);
    if post.is_some() {
        // SAFETY: Append copies this constant; on failure the original list remains owned.
        let updated =
            unsafe { curl_slist_append(headers.0, c"Content-Type: application/json".as_ptr()) };
        if updated.is_null() {
            return Err(Failure::new("http_allocation", 0));
        }
        headers.0 = updated;
    }
    #[cfg(feature = "workiq-probe")]
    if matches!(service, Service::WorkIq { .. }) {
        // SAFETY: Append copies this constant; on failure the original list remains owned.
        let updated = unsafe { curl_slist_append(headers.0, c"A2A-Version: 1.0".as_ptr()) };
        if updated.is_null() {
            return Err(Failure::new("http_allocation", 0));
        }
        headers.0 = updated;
    }
    // SAFETY: libcurl is initialized; null is checked before using the handle.
    let raw = unsafe { curl_easy_init() };
    if raw.is_null() {
        return Err(Failure::new("http_allocation", 0));
    }
    let easy = Easy(raw);
    let mut body = Body {
        bytes: Secret(Vec::with_capacity(limit)),
        limit,
        refused: false,
    };
    // SAFETY: CURLOPT_* ABI values are from public curl headers. Pointer-valued options receive
    // live pointers, integer options receive C long, and callbacks have the documented C ABI.
    unsafe {
        check(curl_easy_setopt(easy.0, 10002, url.as_ptr()))?; // URL
        check(curl_easy_setopt(easy.0, 10023, headers.0))?; // HTTPHEADER
        if let Some(post) = post {
            // POSTFIELDS is borrowed until synchronous perform returns; its explicit size excludes a NUL.
            let length =
                c_long::try_from(post.len()).map_err(|_| Failure::new("http_request", 0))?;
            check(curl_easy_setopt(easy.0, 60, length))?; // POSTFIELDSIZE
            check(curl_easy_setopt(
                easy.0,
                10015,
                post.as_ptr().cast::<c_char>(),
            ))?;
        }
        check(curl_easy_setopt(
            easy.0,
            20011,
            receive as extern "C" fn(*mut c_char, usize, usize, *mut c_void) -> usize,
        ))?;
        check(curl_easy_setopt(
            easy.0,
            10001,
            (&raw mut body).cast::<c_void>(),
        ))?; // WRITEDATA
        for (option, value) in [
            (52, 0),      // FOLLOWLOCATION
            (64, 1),      // SSL_VERIFYPEER
            (81, 2),      // SSL_VERIFYHOST
            (99, 1),      // NOSIGNAL
            (156, 10000), // CONNECTTIMEOUT_MS
            (181, 2),     // PROTOCOLS: HTTPS only
        ] {
            check(curl_easy_setopt(easy.0, option, c_long::from(value)))?;
        }
        check(curl_easy_setopt(easy.0, 155, service.timeout_ms()))?; // TIMEOUT_MS
        let result = curl_easy_perform(easy.0);
        if body.refused {
            return Err(Failure::new("http_response_too_large", 0));
        }
        check(result)?;
        let mut status: c_long = 0;
        check(curl_easy_getinfo(easy.0, 0x0020_0002, &raw mut status))?;
        if status != 200 {
            return Err(Failure::new(service.http_stage(), status));
        }
    }
    Ok(body.bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "calendar-app")]
    #[test]
    fn larger_calendar_pages_cannot_expand_other_graph_endpoints() {
        let calendar = Service::CalendarView;
        let url =
            c"https://graph.microsoft.com/v1.0/me/calendarView?startDateTime=2026-03-16T00:00:00Z";
        assert!(calendar.accepts(url, companion::json::MAX_RESPONSE_BYTES));
        assert!(!calendar.accepts(url, companion::json::MAX_RESPONSE_BYTES + 1));
        assert!(!calendar.accepts(url, 0));
        assert!(!Service::Graph.accepts(url, 65_537));
        for refused in [
            c"https://graph.microsoft.com/v1.0/me",
            c"https://graph.microsoft.com/v1.0/me/messages",
            c"https://graph.microsoft.com/v1.0/search/query",
            c"https://graph.microsoft.com.evil.invalid/v1.0/me/calendarView?x=1",
            c"https://evil.invalid/v1.0/me/calendarView?x=1",
            c"http://graph.microsoft.com/v1.0/me/calendarView?x=1",
        ] {
            assert!(!calendar.accepts(refused, companion::json::MAX_RESPONSE_BYTES));
        }
    }

    #[test]
    fn response_limit_refuses_overflow_without_appending() {
        let mut body = Body {
            bytes: Secret(vec![1, 2]),
            limit: 3,
            refused: false,
        };
        assert_eq!(body.append(&[3, 4]), 0);
        assert!(body.refused);
        assert_eq!(&*body.bytes, &[1, 2]);
    }

    #[test]
    fn callback_rejects_multiplication_overflow_before_dereferencing() {
        assert_eq!(receive(ptr::null_mut(), usize::MAX, 2, ptr::null_mut()), 0);
    }

    #[cfg(feature = "files-app")]
    #[test]
    fn longer_files_budget_is_restricted_to_graph_search() {
        let files = Service::FilesSearch;
        assert!(files.accepts(c"https://graph.microsoft.com/v1.0/search/query", 65_536));
        assert!(!files.accepts(c"https://graph.microsoft.com/v1.0/search/query", 65_537));
        for refused in [
            c"https://graph.microsoft.com/v1.0/me",
            c"https://graph.microsoft.com/v1.0/me/people",
            c"https://workiq.svc.cloud.microsoft/a2a/",
        ] {
            assert!(!files.accepts(refused, 4096));
        }
        assert_eq!(Service::Graph.timeout_ms(), 20_000);
        assert_eq!(files.timeout_ms(), 60_000);
        assert_eq!(files.http_stage(), Service::Graph.http_stage());
    }

    #[cfg(feature = "workiq-probe")]
    #[test]
    fn resource_policies_remain_separate_and_bounded() {
        let workiq = Service::WorkIq {
            timeout_ms: 120_000,
        };
        let graph_url = c"https://graph.microsoft.com/v1.0/me";
        let workiq_url = c"https://workiq.svc.cloud.microsoft/a2a/";
        assert!(Service::Graph.accepts(graph_url, 4096));
        assert!(!Service::Graph.accepts(workiq_url, 4096));
        assert!(!workiq.accepts(graph_url, 4096));
        assert!(workiq.accepts(workiq_url, 131_072));
        assert!(!workiq.accepts(workiq_url, 131_073));
        assert!(!workiq.accepts(c"https://workiq.svc.cloud.microsoft/a2a/other", 4096));
        assert!(!Service::WorkIq { timeout_ms: 0 }.accepts(workiq_url, 4096));
    }
}
