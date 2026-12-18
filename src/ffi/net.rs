#![allow(unsafe_code)]
//! One Graph session for a worker job, shared by every app: a token, a
//! `WinHTTP` connection, the shared throttle (checked before and recorded
//! after every request, for every app) and debug-only request logging. The
//! token is never logged or put in a path.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicI64, Ordering};

use companion::calendar::DateTime;
use companion::graph::{self, BatchReply, Cause, Endpoint, Part};
use companion::sync;
use companion::token::AccessToken;

use super::http::{Client, Response};
use super::{cache, time, token};

/// Protect this process even when persisting a newly observed wait fails.
static LOCAL_NOT_BEFORE: [AtomicI64; Endpoint::COUNT] =
    [const { AtomicI64::new(0) }; Endpoint::COUNT];

/// Writes a short store diagnostic in debug builds.
pub(super) fn store_diagnostic(message: &core::ffi::CStr) {
    #[cfg(debug_assertions)]
    // SAFETY: The message is a static NUL-terminated string.
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringA(message.as_ptr().cast());
    }
    #[cfg(not(debug_assertions))]
    let _ = message;
}

pub(super) fn acquire(scopes: &[&str]) -> Result<AccessToken, Cause> {
    token::acquire(graph::resource(), scopes).map_err(|_| Cause::Token)
}

/// Prefer the fresh Graph display name bound to the verified broker account.
pub(super) fn display_claims(
    fallback: Option<companion::token::Claims>,
) -> Option<companion::token::Claims> {
    #[cfg(feature = "broker-auth")]
    {
        let cached = (|| -> Result<Option<companion::token::Claims>, ()> {
            let Some((object, tenant)) = token::broker_identity() else {
                return Ok(None);
            };
            let directory = cache::default_directory().map_err(|_| ())?;
            let Some(bytes) =
                cache::read_owned(&directory, &object, companion::cache::File::Profile)
                    .map_err(|_| ())?
            else {
                return Ok(None);
            };
            let profile = graph::CachedAccount::decode(&bytes).ok_or(())?;
            let now = time::utc_now().map_err(|_| ())?.seconds();
            let ttl = super::app::people_cache_ttl()?;
            if !profile.fresh(&object, &tenant, now, ttl) {
                return Ok(None);
            }
            Ok(profile.display_name.map(|name| companion::token::Claims {
                object,
                tenant,
                given: alloc::string::String::new(),
                family: alloc::string::String::new(),
                name,
            }))
        })();
        match cached {
            Ok(Some(claims)) => return Some(claims),
            Ok(None) => {}
            Err(()) => store_diagnostic(c"OpenCompanion: account profile cache unavailable."),
        }
    }
    fallback
}

fn read_self_photo(
    directory: &[u16],
    object: &str,
) -> Result<Option<companion::photos::SelfPhoto>, Cause> {
    cache::read_owned(directory, object, companion::cache::File::SelfPhoto)
        .map_err(|_| Cause::Local)?
        .map(|bytes| companion::photos::decode_self_photo(&bytes).ok_or(Cause::Local))
        .transpose()
}

#[cfg(feature = "calendar")]
/// Read-only path after broker-account confirmation, even while offline.
pub(super) fn cached_self_photo(
    directory: &[u16],
    object: &str,
    tenant: &str,
    now: i64,
    ttl: i64,
) -> Result<Option<Vec<u8>>, Cause> {
    Ok(read_self_photo(directory, object)?.and_then(|entry| {
        companion::photos::fresh_self_photo(&entry, tenant, object, now, ttl)
            .and_then(|photo| photo.bytes.clone())
    }))
}

/// Uses the account-bound photo cache only with a validated broker identity.
/// `None` means the window was minimized before a request could start.
pub(super) fn me_photo(
    directory: Option<&[u16]>,
    scopes: &[&str],
    window: usize,
) -> Option<Result<Option<Vec<u8>>, Cause>> {
    if !super::app::visible(window as _) {
        return None;
    }
    #[cfg(feature = "broker-auth")]
    let identity = token::broker_identity();
    #[cfg(not(feature = "broker-auth"))]
    let identity: Option<(alloc::string::String, alloc::string::String)> = None;
    let prepare = || -> Result<_, Cause> {
        let Some((directory, (object, tenant))) = directory.zip(identity.as_ref()) else {
            return Ok(None);
        };
        let now = time::utc_now().map_err(|_| Cause::Local)?.seconds();
        let ttl = super::app::people_cache_ttl().map_err(|()| Cause::Local)?;
        let photo = read_self_photo(directory, object)?;
        Ok(Some((directory, object, tenant, now, ttl, photo)))
    };
    let context = match prepare() {
        Ok(context) => context,
        Err(cause) => return Some(Err(cause)),
    };
    if let Some((_, object, tenant, now, ttl, Some(entry))) = &context {
        if let Some(photo) = companion::photos::fresh_self_photo(entry, tenant, object, *now, *ttl)
        {
            return Some(Ok(photo.bytes.clone()));
        }
    }
    let session = match Session::open(directory, scopes) {
        Ok(session) => session,
        Err(cause) => return Some(Err(cause)),
    };
    let fetched = super::app::visible_request(window, || {
        session.fetch("/v1.0/me/photos/48x48/$value", None, None)
    })?;
    let photo = match fetched {
        Ok(bytes) => Some(bytes),
        Err(Cause::Http(404)) => None,
        Err(cause) => return Some(Err(cause)),
    };
    if let Some((directory, object, tenant, _, _, _)) = context {
        let now = match time::utc_now() {
            Ok(now) => now.seconds(),
            Err(_) => return Some(Err(Cause::Local)),
        };
        let mut update = Vec::new();
        companion::photos::record(&mut update, object, photo.clone(), now);
        if let Some(photo) = update.pop() {
            let entry = companion::photos::SelfPhoto {
                tenant: tenant.clone(),
                photo,
            };
            if cache::store_owned(
                directory,
                object,
                companion::cache::File::SelfPhoto,
                &companion::photos::encode_self_photo(&entry),
            )
            .is_err()
            {
                return Some(Err(Cause::Local));
            }
        }
    }
    Some(Ok(photo))
}

/// Sends nothing while a global or applicable endpoint wait is in force.
#[cfg(test)]
pub(super) fn check_throttle(directory: Option<&[u16]>) -> Result<(), Cause> {
    check_endpoint(directory, Endpoint::Global)
}

fn check_endpoint(directory: Option<&[u16]>, endpoint: Endpoint) -> Result<(), Cause> {
    let directory = directory.ok_or(Cause::Local)?;
    let now = time::utc_now().map_err(|_| Cause::Local)?;
    let global = LOCAL_NOT_BEFORE[Endpoint::Global.index()].load(Ordering::Acquire);
    let local = LOCAL_NOT_BEFORE[endpoint.index()].load(Ordering::Acquire);
    let shared = cache::peek_sync_checked(directory)
        .map_err(|_| Cause::Local)?
        .throttled_endpoint(endpoint, now)
        .map_err(|_| Cause::Local)?
        .map(|throttle| throttle.not_before.seconds());
    match shared
        .into_iter()
        .chain((local > now.seconds()).then_some(local))
        .chain((global > now.seconds()).then_some(global))
        .max()
    {
        Some(not_before) => Err(Cause::Deferred(
            DateTime::from_seconds(not_before).ok_or(Cause::Local)?,
        )),
        None => Ok(()),
    }
}

fn check_endpoints(
    directory: Option<&[u16]>,
    paths: [&str; 2],
    mut blocked: impl FnMut(Endpoint, Cause),
) -> Result<(), Cause> {
    let mut latest = None;
    for path in paths {
        let endpoint = graph::endpoint(path, false);
        match check_endpoint(directory, endpoint) {
            Ok(()) => {}
            Err(Cause::Deferred(until)) => {
                blocked(endpoint, Cause::Deferred(until));
                log("GET", path, Err(Cause::Deferred(until)), None, None);
                latest = Some(latest.map_or(until, |previous: DateTime| previous.max(until)));
            }
            Err(cause) => {
                blocked(endpoint, cause);
                log("GET", path, Err(cause), None, None);
                return Err(cause);
            }
        }
    }
    latest.map_or(Ok(()), |until| Err(Cause::Deferred(until)))
}

fn log_blocked(endpoint: Endpoint, cause: Cause) {
    #[cfg(debug_assertions)]
    {
        let wait = match cause {
            Cause::Deferred(until) => time::utc_now()
                .ok()
                .and_then(|now| u64::try_from(until.seconds().saturating_sub(now.seconds())).ok())
                .unwrap_or(0),
            _ => 0,
        };
        super::timing::network(endpoint, 0, 0, false, wait);
    }
    #[cfg(not(debug_assertions))]
    let _ = (endpoint, cause);
}

pub(super) fn throttle_cause(directory: Option<&[u16]>, endpoint: Endpoint, status: u32) -> Cause {
    match check_endpoint(directory, endpoint) {
        Err(cause) => cause,
        Ok(()) => Cause::Http(status),
    }
}

/// Records a global wait in tests.
#[cfg(test)]
pub(super) fn record_throttle(
    directory: Option<&[u16]>,
    status: u32,
    retry_after: Option<&str>,
    server_date: Option<&str>,
) -> Result<(), Cause> {
    record_endpoint(
        directory,
        Endpoint::Global,
        status,
        retry_after,
        server_date,
    )
}

pub(super) fn record_endpoint(
    directory: Option<&[u16]>,
    endpoint: Endpoint,
    status: u32,
    retry_after: Option<&str>,
    server_date: Option<&str>,
) -> Result<(), Cause> {
    if !matches!(status, 429 | 503) {
        return Ok(());
    }
    let now = time::utc_now_ceil().map_err(|_| Cause::Local)?;
    if let Some(throttle) = sync::throttle_with_server_date(now, status, retry_after, server_date) {
        #[cfg(debug_assertions)]
        super::timing::throttle(
            endpoint,
            status,
            u64::try_from(throttle.not_before.seconds().saturating_sub(now.seconds())).unwrap_or(0),
        );
        let endpoint = if status == 503 {
            Endpoint::Global
        } else {
            endpoint
        };
        LOCAL_NOT_BEFORE[endpoint.index()]
            .fetch_max(throttle.not_before.seconds(), Ordering::AcqRel);
        let directory = directory.ok_or(Cause::Local)?;
        if cache::raise_endpoint_throttle(directory, endpoint, throttle).is_err() {
            store_diagnostic(c"OpenCompanion: throttle not stored.");
            return Err(Cause::Local);
        }
    }
    Ok(())
}

/// A token and a connection for one job.
pub(super) struct Session<'a> {
    pub token: AccessToken,
    client: Client,
    directory: Option<&'a [u16]>,
}

impl<'a> Session<'a> {
    /// Gets a token and a connection. (The token comes first so that builds
    /// without a token source link none of the request path.) Every request
    /// checks the shared throttle first (`attempt`).
    pub(super) fn open(directory: Option<&'a [u16]>, scopes: &[&str]) -> Result<Self, Cause> {
        Self::with_token(acquire(scopes)?, directory)
    }

    pub(super) fn with_token(
        token: AccessToken,
        directory: Option<&'a [u16]>,
    ) -> Result<Self, Cause> {
        let client =
            Client::new().inspect_err(|cause| log("-", "(session)", Err(*cause), None, None))?;
        Ok(Self {
            token,
            client,
            directory,
        })
    }

    /// Sends one request and logs its outcome. Nothing is sent while the
    /// shared throttle is in force: it is read before every request,
    /// retries and batches included, since another app may have raised it.
    pub(super) fn attempt(
        &self,
        path: &str,
        prefer: Option<&str>,
        body: Option<&[u8]>,
    ) -> Result<Response, Cause> {
        let method = if body.is_some() { "POST" } else { "GET" };
        if let Err(cause) = check_endpoint(self.directory, graph::endpoint(path, body.is_some())) {
            log_blocked(graph::endpoint(path, body.is_some()), cause);
            log(method, path, Err(cause), None, None);
            return Err(cause);
        }
        #[cfg(debug_assertions)]
        // SAFETY: This reads the monotonic OS clock.
        let started = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
        let (id, result) = self.client.send(path, &self.token, prefer, body);
        #[cfg(debug_assertions)]
        {
            // SAFETY: This reads the monotonic OS clock.
            let elapsed =
                unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() }
                    .saturating_sub(started);
            let (status, wait) = result.as_ref().map_or((0, 0), |response| {
                let wait = if matches!(response.status, 429 | 503) {
                    time::utc_now().ok().map_or(0, |now| {
                        graph::retry_after_seconds_with_server_date(
                            now,
                            response.retry_after.as_deref(),
                            response.server_date.as_deref(),
                        )
                    })
                } else {
                    0
                };
                (response.status, wait)
            });
            super::timing::network(
                graph::endpoint(path, body.is_some()),
                elapsed,
                status,
                true,
                wait,
            );
        }
        match &result {
            Ok(response) => log(
                method,
                path,
                Ok(response.status),
                Some((response, &id)),
                body,
            ),
            Err(cause) => log(method, path, Err(*cause), None, body),
        }
        result
    }

    /// Sends one request and records any throttle for every app. Retry
    /// scheduling belongs to the view, which can suspend it when minimized.
    pub(super) fn respond(
        &self,
        path: &str,
        prefer: Option<&str>,
        body: Option<&[u8]>,
    ) -> Result<Response, Cause> {
        let response = self.attempt(path, prefer, body)?;
        let endpoint = graph::endpoint(path, body.is_some());
        record_endpoint(
            self.directory,
            endpoint,
            response.status,
            response.retry_after.as_deref(),
            response.server_date.as_deref(),
        )?;
        if matches!(response.status, 429 | 503) {
            return Err(throttle_cause(self.directory, endpoint, response.status));
        }
        Ok(response)
    }

    /// Sends one `$batch` and reads its parts, recording any throttle (of
    /// the batch or of a part) for every app.
    #[cfg_attr(
        not(feature = "calendar"),
        allow(dead_code, reason = "Calendar's batch")
    )]
    fn batch_once(&self, body: &str, paths: [&str; 2]) -> Result<BatchReply, Cause> {
        check_endpoints(self.directory, paths, log_blocked)?;
        let response = self.attempt(graph::BATCH_PATH, None, Some(body.as_bytes()))?;
        record_endpoint(
            self.directory,
            Endpoint::Global,
            response.status,
            response.retry_after.as_deref(),
            response.server_date.as_deref(),
        )?;
        if response.status != 200 {
            return Err(if matches!(response.status, 429 | 503) {
                throttle_cause(self.directory, Endpoint::Global, response.status)
            } else {
                Cause::Http(response.status)
            });
        }
        let reply = graph::parse_batch(&response.body).map_err(|_| Cause::Malformed)?;
        let now = time::utc_now().map_err(|_| Cause::Local)?;
        for (part, path) in [&reply.me, &reply.delta].into_iter().zip(paths) {
            record_endpoint(
                self.directory,
                graph::endpoint(path, false),
                part.status,
                part.retry_after.as_deref(),
                part.server_date_or(now, response.server_date.as_deref()),
            )?;
            log_part(path, part);
        }
        let throttled = if matches!(reply.me.status, 429 | 503) {
            Some((reply.me.status, graph::endpoint(paths[0], false)))
        } else {
            None
        };
        if let Some((status, endpoint)) = throttled {
            if matches!(reply.me.status, 429 | 503) && matches!(reply.delta.status, 429 | 503) {
                check_endpoints(self.directory, paths, |_, _| {})?;
            }
            return Err(throttle_cause(self.directory, endpoint, status));
        }
        Ok(reply)
    }

    /// The account check and the first delta page in one round trip.
    #[cfg_attr(
        not(feature = "calendar"),
        allow(dead_code, reason = "Calendar's batch")
    )]
    pub(super) fn batch(&self, delta: &str, prefer: &str) -> Result<BatchReply, Cause> {
        let body = graph::batch_body(delta, prefer).ok_or(Cause::Local)?;
        let paths = [graph::ME_PATH, delta];
        self.batch_once(&body, paths)
    }

    /// Returns the recorded endpoint wait for a throttled batch part.
    #[cfg(feature = "calendar")]
    pub(super) fn part_throttle_cause(&self, path: &str, status: u32) -> Cause {
        throttle_cause(self.directory, graph::endpoint(path, false), status)
    }

    /// The body of a 200 response.
    pub(super) fn fetch(
        &self,
        path: &str,
        prefer: Option<&str>,
        body: Option<&[u8]>,
    ) -> Result<Vec<u8>, Cause> {
        let response = self.respond(path, prefer, body)?;
        if response.status == 200 {
            Ok(response.body)
        } else {
            Err(Cause::Http(response.status))
        }
    }
}

/// Writes failed requests to the debugger when debug logging is enabled.
/// Authorization headers and successful response bodies are never logged.
#[cfg_attr(not(debug_assertions), expect(unused_variables, reason = "Debug only"))]
pub(super) fn log(
    method: &str,
    path: &str,
    outcome: Result<u32, Cause>,
    response: Option<(&Response, &str)>,
    request_body: Option<&[u8]>,
) {
    #[cfg(debug_assertions)]
    {
        if !debug_logging_enabled() {
            return;
        }
        let Some(line) = debug_failure_line(method, path, outcome, response, request_body) else {
            return;
        };
        let line: Vec<u16> = line.encode_utf16().chain(Some(0)).collect();
        // SAFETY: The line is NUL-terminated and outlives the call.
        unsafe {
            windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW(line.as_ptr());
        }
    }
}

#[cfg(debug_assertions)]
fn debug_failure_line(
    method: &str,
    path: &str,
    outcome: Result<u32, Cause>,
    response: Option<(&Response, &str)>,
    request_body: Option<&[u8]>,
) -> Option<alloc::string::String> {
    if matches!(outcome, Ok(200..=299)) {
        return None;
    }
    let safe_path = private_failure_path(method, path);
    let private = safe_path.is_some();
    let error = response
        .filter(|(response, _)| !private && response.status != 200)
        .and_then(|(response, _)| graph::parse_error(&response.body));
    let trace = graph::Trace {
        request_id: response.and_then(|(response, _)| response.request_id.as_deref()),
        client_request_id: response.map(|(_, id)| id),
        retry_after: response.and_then(|(response, _)| response.retry_after.as_deref()),
        error: error.as_ref(),
    };
    let mut line = graph::log_line(method, safe_path.unwrap_or(path), outcome, &trace);
    if let Some(body) = request_body.filter(|_| !private) {
        line.pop();
        line.push_str("; request-body=");
        match core::str::from_utf8(body) {
            Ok(text) => {
                for character in text.chars().take(1024) {
                    line.push(if character.is_control() {
                        ' '
                    } else {
                        character
                    });
                }
                if text.chars().count() > 1024 {
                    line.push_str(" [truncated]");
                }
            }
            Err(_) => line.push_str("[non-UTF-8]"),
        }
        line.push('\n');
    }
    Some(line)
}

#[cfg(debug_assertions)]
fn private_failure_path(method: &str, path: &str) -> Option<&'static str> {
    if method == "GET" && path.starts_with("/v1.0/users?") {
        return Some("/v1.0/users?{redacted}");
    }
    match graph::endpoint(path, method == "POST") {
        Endpoint::Presence if method == "GET" => Some("/v1.0/users/{id}/presence"),
        Endpoint::Presence => Some("/v1.0/me/presence"),
        Endpoint::UserPhoto => Some("/v1.0/users/{id}/photos/48x48/$value"),
        _ => None,
    }
}

#[cfg(debug_assertions)]
fn debug_logging_enabled() -> bool {
    let mut value = [0_u16; 2];
    // SAFETY: The buffer is writable and the name is NUL-terminated.
    unsafe {
        windows_sys::Win32::System::Environment::GetEnvironmentVariableW(
            windows_sys::w!("OPENCOMPANION_GRAPH_DEBUG"),
            value.as_mut_ptr(),
            2,
        ) == 1
            && value[0] == u16::from(b'1')
    }
}

/// Writes the outcome of one `$batch` part to the debugger in debug builds.
#[cfg_attr(not(debug_assertions), expect(unused_variables, reason = "Debug only"))]
fn log_part(path: &str, part: &Part) {
    #[cfg(debug_assertions)]
    {
        if !debug_logging_enabled() || (200..=299).contains(&part.status) {
            return;
        }
        let error = (part.status != 200)
            .then(|| graph::parse_error(&part.body))
            .flatten();
        let trace = graph::Trace {
            request_id: None,
            client_request_id: None,
            retry_after: part.retry_after.as_deref(),
            error: error.as_ref(),
        };
        let line: Vec<u16> = graph::log_line("GET", path, Ok(part.status), &trace)
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // SAFETY: The line is NUL-terminated and outlives the call.
        unsafe {
            windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW(line.as_ptr());
        }
    }
}

#[cfg(all(test, feature = "files"))]
mod tests {
    use super::*;

    #[test]
    fn a_missing_shared_store_does_not_allow_a_request() {
        assert_eq!(check_throttle(None), Err(Cause::Local));
    }

    #[cfg(debug_assertions)]
    #[test]
    fn debug_output_excludes_successes_and_records_failed_queries() {
        let response = Response {
            status: 429,
            retry_after: Some("60".into()),
            server_date: None,
            request_id: None,
            body: Vec::new(),
        };
        let query = br#"{"requests":[{"query":{"queryString":"alex"}}]}"#;
        assert!(
            debug_failure_line("POST", "/v1.0/search/query", Ok(200), None, Some(query)).is_none()
        );
        let line = debug_failure_line(
            "POST",
            "/v1.0/search/query",
            Ok(429),
            Some((&response, "client-id")),
            Some(query),
        )
        .unwrap();
        assert!(line.contains("HTTP 429"));
        assert!(line.contains("retry-after=60"));
        assert!(line.contains("request-body={\"requests\""));
        let deferred = debug_failure_line(
            "GET",
            "/v1.0/me/people",
            Err(Cause::Deferred(DateTime::from_seconds(1).unwrap())),
            None,
            None,
        )
        .unwrap();
        assert!(deferred.contains("GET /v1.0/me/people"));
        assert!(!deferred.contains("request-body="));
    }

    #[test]
    #[cfg(debug_assertions)]
    fn failed_presence_logs_do_not_include_directory_ids() {
        let response = Response {
            status: 403,
            retry_after: None,
            server_date: None,
            request_id: None,
            body: br#"{"error":{"code":"Forbidden","message":"private response"}}"#.to_vec(),
        };
        let line = debug_failure_line(
            "POST",
            companion::presence::GRAPH_PATH,
            Ok(403),
            Some((&response, "client-id")),
            Some(br#"{"ids":["private directory ID"]}"#),
        )
        .unwrap();
        assert!(line.contains("HTTP 403"));
        assert!(!line.contains("private"));
        assert!(!line.contains("Forbidden"));
        assert!(!line.contains("request-body="));

        let id = alloc::format!("00000000-0000-4000-8000-{:012}", 1);
        let path = alloc::format!("/v1.0/users/{id}/presence");
        let line = debug_failure_line("GET", &path, Ok(403), Some((&response, "client-id")), None)
            .unwrap();
        assert!(line.contains("/v1.0/users/{id}/presence"));
        assert!(!line.contains(&id));
        assert!(!line.contains("private"));
        assert!(!line.contains("Forbidden"));
    }

    #[test]
    #[cfg(debug_assertions)]
    fn participant_directory_and_photo_logs_redact_private_values() {
        let response = Response {
            status: 403,
            retry_after: None,
            server_date: None,
            request_id: None,
            body: br#"{"error":{"code":"Forbidden","message":"private response"}}"#.to_vec(),
        };
        let address = "sensitive@example.test";
        let query = alloc::format!("/v1.0/users?$filter=mail%20eq%20%27{address}%27");
        let line = debug_failure_line("GET", &query, Ok(403), Some((&response, "client-id")), None)
            .unwrap();
        assert!(line.contains("/v1.0/users?{redacted}"));
        assert!(!line.contains(address));
        assert!(!line.contains("private"));
        assert!(!line.contains("Forbidden"));

        let id = alloc::format!("00000000-0000-4000-8000-{:012}", 2);
        let photo_path = alloc::format!("/v1.0/users/{id}/photos/48x48/$value");
        let line = debug_failure_line(
            "GET",
            &photo_path,
            Ok(403),
            Some((&response, "client-id")),
            None,
        )
        .unwrap();
        assert!(line.contains("/v1.0/users/{id}/photos/48x48/$value"));
        assert!(!line.contains(&id));
        assert!(!line.contains("private"));
        assert!(!line.contains("Forbidden"));
    }

    #[test]
    fn recorded_waits_block_requests_until_the_longest_deadline() {
        use std::os::windows::ffi::OsStrExt;
        struct Directory(std::path::PathBuf);
        impl Drop for Directory {
            fn drop(&mut self) {
                std::fs::remove_dir_all(&self.0).unwrap();
            }
        }

        const CHILD: &str = "OPENCOMPANION_THROTTLE_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "net::tests::recorded_waits_block_requests_until_the_longest_deadline",
                ])
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }

        let directory = Directory(
            std::env::temp_dir().join(format!("opencompanion-net-test-{}", std::process::id())),
        );
        std::fs::create_dir(&directory.0).unwrap();
        let wide: Vec<u16> = directory.0.as_os_str().encode_wide().collect();
        record_endpoint(Some(&wide), Endpoint::Account, 429, Some("60"), None).unwrap();
        assert!(matches!(
            check_endpoint(Some(&wide), Endpoint::Account),
            Err(Cause::Deferred(_))
        ));
        assert_eq!(check_endpoint(Some(&wide), Endpoint::People), Ok(()));
        record_endpoint(Some(&wide), Endpoint::CalendarDelta, 429, Some("120"), None).unwrap();
        let paths = [graph::ACCOUNT_PATH, "/v1.0/me/calendarView/delta"];
        let mut blocked = Vec::new();
        assert_eq!(
            check_endpoints(Some(&wide), paths, |endpoint, cause| blocked
                .push((endpoint, cause))),
            check_endpoint(Some(&wide), Endpoint::CalendarDelta)
        );
        assert_eq!(blocked.len(), 2);
        assert_eq!(blocked[0].0, Endpoint::Account);
        assert_eq!(blocked[1].0, Endpoint::CalendarDelta);
        assert!(
            blocked
                .iter()
                .all(|(_, cause)| matches!(cause, Cause::Deferred(_)))
        );
        record_throttle(Some(&wide), 429, Some("60"), None).unwrap();
        let Cause::Deferred(first) = check_throttle(Some(&wide)).unwrap_err() else {
            panic!("expected the recorded wait");
        };
        let longer = sync::throttle(time::utc_now().unwrap(), 503, Some("120")).unwrap();
        cache::raise_throttle(&wide, longer).unwrap();
        record_throttle(Some(&wide), 503, Some("0"), None).unwrap();
        assert!(longer.not_before > first);
        assert_eq!(
            check_throttle(Some(&wide)),
            Err(Cause::Deferred(longer.not_before))
        );
        assert_eq!(
            throttle_cause(Some(&wide), Endpoint::Global, 503),
            Cause::Deferred(longer.not_before)
        );
        assert_eq!(
            record_throttle(None, 429, Some("10"), None),
            Err(Cause::Local)
        );
        assert_eq!(check_throttle(None), Err(Cause::Local));
    }
}
