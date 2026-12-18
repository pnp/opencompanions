#![allow(unsafe_code)]
//! Token acquisition. Debug builds read a developer token from
//! `OPENCOMPANION_DEV_TOKEN`; opt-in tester builds read a sibling graph.token
//! file. Opt-in broker-auth builds accept the broker helper's child-only token.
//! Plain release builds have no token source until WAM exists.
//! The size phase measures a
//! release build with the live path linked (`--cfg opencompanion_live`,
//! `scripts/size-report.ps1 -Live`); that build is never shipped. The token is never printed,
//! logged, persisted or put in a URL.

use companion::token::{AccessToken, Error, TokenProvider};

#[cfg(all(
    not(feature = "tester-token"),
    any(debug_assertions, opencompanion_live, feature = "broker-auth")
))]
#[cfg(not(feature = "native-auth"))]
mod dev {
    use alloc::vec::Vec;

    #[cfg(not(feature = "broker-auth"))]
    use companion::token::TokenProvider;
    use companion::token::{self, AccessToken, Error, MAX_TOKEN_BYTES};
    use windows_sys::Win32::System::Environment::GetEnvironmentVariableW;

    /// Reads a developer token from the environment.
    pub(super) fn read() -> Result<AccessToken, Error> {
        let name = windows_sys::w!("OPENCOMPANION_DEV_TOKEN");
        let mut buffer: Vec<u16> = alloc::vec![0; MAX_TOKEN_BYTES + 1];
        let capacity = u32::try_from(buffer.len()).map_err(|_| Error::Invalid)?;
        // SAFETY: The name is terminated and the buffer has `capacity` writable units.
        let length = unsafe { GetEnvironmentVariableW(name, buffer.as_mut_ptr(), capacity) };
        let result = (|| {
            let length = usize::try_from(length).map_err(|_| Error::Invalid)?;
            if length == 0 {
                Err(Error::Unavailable)
            } else if length >= buffer.len() {
                Err(Error::Invalid)
            } else {
                let mut bytes = token::Secret(Vec::with_capacity(length));
                for unit in &buffer[..length] {
                    bytes
                        .0
                        .push(u8::try_from(*unit).map_err(|_| Error::Invalid)?);
                }
                AccessToken::new(core::mem::take(&mut bytes.0))
            }
        })();
        token::wipe(&mut buffer);
        result
    }

    #[cfg(not(feature = "broker-auth"))]
    pub(super) struct DevTokenProvider;

    #[cfg(not(feature = "broker-auth"))]
    impl TokenProvider for DevTokenProvider {
        fn token(&self, _resource: &str, _scopes: &[&str]) -> Result<AccessToken, Error> {
            read()
        }
    }
}

#[cfg(feature = "broker-auth")]
mod broker {
    use alloc::string::String;
    use alloc::vec;
    use core::cell::UnsafeCell;
    use core::ffi::c_void;
    use core::ptr;
    use core::sync::atomic::{AtomicBool, Ordering};

    #[cfg(not(feature = "native-auth"))]
    use companion::token::MAX_TOKEN_BYTES;
    use companion::token::{AccessToken, Error, Secret, TokenProvider};
    use windows_sys::Win32::Foundation::{
        CloseHandle, FILETIME, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
        SetHandleInformation,
    };
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType, ReadFile};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE, SetStdHandle};
    #[cfg(not(feature = "native-auth"))]
    use windows_sys::Win32::System::Environment::GetEnvironmentVariableW;
    use windows_sys::Win32::System::Environment::SetEnvironmentVariableW;
    use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
    use windows_sys::Win32::System::Threading::CreateThread;
    #[cfg(not(test))]
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

    struct Credential {
        token: AccessToken,
        expires: u64,
        object: Option<String>,
        tenant: Option<String>,
        object_expires: Option<u64>,
        #[cfg(feature = "native-auth")]
        lease: companion::auth::Lease,
    }

    struct Store {
        locked: AtomicBool,
        token: UnsafeCell<Option<Credential>>,
    }

    // SAFETY: Every access to token is protected by locked.
    unsafe impl Sync for Store {}

    static STORE: Store = Store {
        locked: AtomicBool::new(false),
        token: UnsafeCell::new(None),
    };
    static CONNECTED: AtomicBool = AtomicBool::new(false);

    struct Guard<'a>(&'a AtomicBool);

    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }

    impl Store {
        fn with<R>(&self, f: impl FnOnce(&mut Option<Credential>) -> R) -> R {
            while self
                .locked
                .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
            {
                core::hint::spin_loop();
            }
            let _guard = Guard(&self.locked);
            // SAFETY: The guard holds the only lock for the duration of f.
            f(unsafe { &mut *self.token.get() })
        }
    }

    #[cfg(not(feature = "native-auth"))]
    pub(super) fn initialize() -> Result<(), Error> {
        let token = super::dev::read();
        let expires = read_expiry();
        let object = read_guid(windows_sys::w!("OPENCOMPANION_BROKER_OBJECT"));
        let tenant = read_guid(windows_sys::w!("OPENCOMPANION_BROKER_TENANT"));
        let object_expires = read_number(windows_sys::w!("OPENCOMPANION_BROKER_ID_EXPIRES"));
        clear_environment()?;
        let token = token?;
        let expires = expires?;
        let object = object?;
        let tenant = tenant?;
        let object_expires = object_expires?;
        let now = now()?;
        if object.is_some() != object_expires.is_some()
            || (tenant.is_some() && object.is_none())
            || object_expires.is_some_and(|expiry| !valid_at(expiry, now))
        {
            return Err(Error::Invalid);
        }
        if !valid_at(expires, now) {
            return Err(Error::Unavailable);
        }
        STORE.with(|stored| {
            if stored.is_some() {
                Err(Error::Invalid)
            } else {
                *stored = Some(Credential {
                    token,
                    expires,
                    object,
                    tenant,
                    object_expires,
                });
                Ok(())
            }
        })
    }

    #[cfg(not(feature = "native-auth"))]
    fn read_guid(name: *const u16) -> Result<Option<String>, Error> {
        let mut buffer = [0_u16; 37];
        // SAFETY: The name is terminated and the output buffer is writable.
        let length = unsafe { GetEnvironmentVariableW(name, buffer.as_mut_ptr(), 37) };
        if length == 0 {
            return Ok(None);
        }
        if length != 36 {
            return Err(Error::Invalid);
        }
        let object = String::from_utf16(&buffer[..36]).map_err(|_| Error::Invalid)?;
        if !companion::photos::object_id(&object)
            || object.bytes().all(|byte| matches!(byte, b'0' | b'-'))
        {
            return Err(Error::Invalid);
        }
        Ok(Some(object.to_ascii_lowercase()))
    }

    pub(super) fn identity() -> Option<(String, String)> {
        let now = now().ok()?;
        STORE.with(|stored| {
            stored.as_ref().and_then(|credential| {
                (valid_at(credential.expires, now)
                    && credential
                        .object_expires
                        .is_some_and(|expiry| valid_at(expiry, now)))
                .then(|| Some((credential.object.clone()?, credential.tenant.clone()?)))
                .flatten()
            })
        })
    }

    #[cfg(not(feature = "native-auth"))]
    fn read_expiry() -> Result<u64, Error> {
        read_number(windows_sys::w!("OPENCOMPANION_BROKER_EXPIRES"))?.ok_or(Error::Invalid)
    }

    #[cfg(not(feature = "native-auth"))]
    fn read_number(name: *const u16) -> Result<Option<u64>, Error> {
        let mut buffer = [0_u16; 21];
        // SAFETY: The name is terminated and the buffer is writable.
        let length = unsafe {
            GetEnvironmentVariableW(
                name,
                buffer.as_mut_ptr(),
                u32::try_from(buffer.len()).map_err(|_| Error::Invalid)?,
            )
        };
        let length = usize::try_from(length).map_err(|_| Error::Invalid)?;
        if length == 0 {
            return Ok(None);
        }
        if length >= buffer.len() {
            return Err(Error::Invalid);
        }
        buffer[..length]
            .iter()
            .try_fold(0_u64, |value, unit| {
                let digit = unit
                    .checked_sub(u16::from(b'0'))
                    .filter(|digit| *digit < 10)
                    .ok_or(Error::Invalid)?;
                value
                    .checked_mul(10)
                    .and_then(|value| value.checked_add(u64::from(digit)))
                    .ok_or(Error::Invalid)
            })
            .map(Some)
    }

    fn now() -> Result<u64, Error> {
        let mut time = FILETIME::default();
        // SAFETY: time is a valid, writable FILETIME.
        unsafe { GetSystemTimeAsFileTime(&raw mut time) };
        let ticks = (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
        ticks
            .checked_sub(116_444_736_000_000_000)
            .map(|ticks| ticks / 10_000_000)
            .ok_or(Error::Invalid)
    }

    fn valid_at(expires: u64, now: u64) -> bool {
        expires > now
    }

    fn credential_valid(credential: &Credential, now: u64) -> bool {
        #[cfg(feature = "native-auth")]
        if !credential
            .object_expires
            .is_some_and(|expiry| valid_at(expiry, now))
        {
            return false;
        }
        valid_at(credential.expires, now)
    }

    pub(super) fn usable() -> bool {
        let Ok(now) = now() else {
            return false;
        };
        STORE.with(|stored| {
            stored
                .as_ref()
                .is_some_and(|credential| credential_valid(credential, now))
        })
    }

    fn read_exact(handle: HANDLE, bytes: &mut [u8]) -> Result<(), Error> {
        let mut offset = 0;
        while offset < bytes.len() {
            let mut read = 0_u32;
            let remaining = u32::try_from(bytes.len() - offset).map_err(|_| Error::Invalid)?;
            // SAFETY: The slice and output count are writable; the pipe is synchronous.
            if unsafe {
                ReadFile(
                    handle,
                    bytes[offset..].as_mut_ptr(),
                    remaining,
                    &raw mut read,
                    ptr::null_mut(),
                )
            } == 0
                || read == 0
            {
                return Err(Error::Unavailable);
            }
            offset += usize::try_from(read).map_err(|_| Error::Invalid)?;
        }
        Ok(())
    }

    #[cfg(not(feature = "native-auth"))]
    fn receive(handle: HANDLE) -> Result<(), Error> {
        loop {
            let mut header = [0_u8; 12];
            read_exact(handle, &mut header)?;
            let expires = u64::from_le_bytes(header[..8].try_into().map_err(|_| Error::Invalid)?);
            let length = usize::try_from(u32::from_le_bytes(
                header[8..].try_into().map_err(|_| Error::Invalid)?,
            ))
            .map_err(|_| Error::Invalid)?;
            if length == 0 || length > MAX_TOKEN_BYTES || !valid_at(expires, now()?) {
                return Err(Error::Invalid);
            }
            let mut bytes = Secret(vec![0; length]);
            read_exact(handle, &mut bytes)?;
            let token = AccessToken::new(core::mem::take(&mut bytes.0))?;
            STORE.with(|stored| {
                let credential = stored.as_mut().ok_or(Error::Unavailable)?;
                credential.token = token;
                credential.expires = expires;
                Ok::<(), Error>(())
            })?;
        }
    }

    unsafe extern "system" fn receive_thread(parameter: *mut c_void) -> u32 {
        let handle = parameter as HANDLE;
        let result = receive(handle);
        CONNECTED.store(false, Ordering::Release);
        clear();
        // SAFETY: This thread owns the pipe handle.
        unsafe { CloseHandle(handle) };
        #[cfg(not(test))]
        if result.is_err() {
            // SAFETY: The strings are static and no owner window is required.
            unsafe {
                MessageBoxW(
                    ptr::null_mut(),
                    windows_sys::w!(
                        "Windows sign-in could not keep the session active. \
                         Close and reopen the app to sign in again."
                    ),
                    windows_sys::w!("OpenCompanion sign-in"),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
        #[cfg(test)]
        let _ = result;
        0
    }

    pub(super) fn start_refresh() -> Result<(), Error> {
        // SAFETY: The broker supplies the child's redirected standard input.
        let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        if handle.is_null()
            || handle == INVALID_HANDLE_VALUE
            || unsafe { GetFileType(handle) } != FILE_TYPE_PIPE
        {
            return Err(Error::Unavailable);
        }
        // The channel is private to this process, not its later children.
        if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0
            || unsafe { SetStdHandle(STD_INPUT_HANDLE, ptr::null_mut()) } == 0
        {
            return Err(Error::Unavailable);
        }
        #[cfg(not(feature = "native-auth"))]
        let accepted = {
            let mut handshake = [0_u8; 4];
            read_exact(handle, &mut handshake).is_ok() && &handshake == b"OC01"
        };
        #[cfg(not(feature = "native-auth"))]
        if !accepted {
            // SAFETY: The pipe was removed from the process standard handles.
            unsafe { CloseHandle(handle) };
            return Err(Error::Unavailable);
        }
        // SAFETY: The new thread takes ownership of the pipe on success.
        CONNECTED.store(true, Ordering::Release);
        let thread = unsafe {
            CreateThread(
                ptr::null(),
                0,
                Some(receive_thread),
                handle,
                0,
                ptr::null_mut(),
            )
        };
        if thread.is_null() {
            CONNECTED.store(false, Ordering::Release);
            // SAFETY: The pipe was removed from the process standard handles.
            unsafe { CloseHandle(handle) };
            return Err(Error::Unavailable);
        }
        // SAFETY: Only the thread handle is released; the worker owns the pipe.
        unsafe { CloseHandle(thread) };
        Ok(())
    }

    pub(super) fn connected() -> bool {
        CONNECTED.load(Ordering::Acquire)
    }

    #[cfg(feature = "native-auth")]
    fn native_frame(handle: HANDLE) -> Result<(companion::auth::Header, AccessToken), Error> {
        let mut bytes = [0; companion::auth::HEADER_BYTES];
        read_exact(handle, &mut bytes)?;
        let header = companion::auth::Header::decode(&bytes, now()?).map_err(|_| Error::Invalid)?;
        let mut bytes = Secret(vec![0; header.length()]);
        read_exact(handle, &mut bytes)?;
        let token = AccessToken::new(core::mem::take(&mut bytes.0))?;
        Ok((header, token))
    }

    #[cfg(feature = "native-auth")]
    pub(super) fn initialize() -> Result<(), Error> {
        clear_environment()?;
        // SAFETY: Accesses only the helper-supplied inherited standard input.
        let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        if handle.is_null()
            || handle == INVALID_HANDLE_VALUE
            || unsafe { GetFileType(handle) } != FILE_TYPE_PIPE
        {
            return Err(Error::Unavailable);
        }
        let mut magic = [0; 4];
        read_exact(handle, &mut magic)?;
        if &magic != companion::auth::MAGIC {
            return Err(Error::Invalid);
        }
        let (header, token) = native_frame(handle)?;
        let owner = header.owner();
        STORE.with(|stored| {
            if stored.is_some() {
                return Err(Error::Invalid);
            }
            *stored = Some(Credential {
                token,
                expires: header.expires(),
                object: Some(String::from(owner.object())),
                tenant: Some(String::from(owner.tenant())),
                object_expires: Some(header.identity_expires()),
                lease: companion::auth::Lease::new(header),
            });
            Ok(())
        })
    }

    #[cfg(feature = "native-auth")]
    fn receive(handle: HANDLE) -> Result<(), Error> {
        loop {
            let (header, token) = native_frame(handle)?;
            STORE.with(|stored| {
                let credential = stored.as_mut().ok_or(Error::Unavailable)?;
                credential
                    .lease
                    .accept(header, now()?)
                    .map_err(|_| Error::Invalid)?;
                credential.token = token;
                credential.expires = header.expires();
                credential.object_expires = Some(header.identity_expires());
                Ok::<(), Error>(())
            })?;
        }
    }

    pub(super) fn clear_environment() -> Result<(), Error> {
        // SAFETY: Both names are terminated and null removes them from this process.
        let token = unsafe {
            SetEnvironmentVariableW(
                windows_sys::w!("OPENCOMPANION_DEV_TOKEN"),
                core::ptr::null(),
            )
        };
        let expiry = unsafe {
            SetEnvironmentVariableW(
                windows_sys::w!("OPENCOMPANION_BROKER_EXPIRES"),
                core::ptr::null(),
            )
        };
        let object = unsafe {
            SetEnvironmentVariableW(
                windows_sys::w!("OPENCOMPANION_BROKER_OBJECT"),
                core::ptr::null(),
            )
        };
        let object_expiry = unsafe {
            SetEnvironmentVariableW(
                windows_sys::w!("OPENCOMPANION_BROKER_ID_EXPIRES"),
                core::ptr::null(),
            )
        };
        let tenant = unsafe {
            SetEnvironmentVariableW(
                windows_sys::w!("OPENCOMPANION_BROKER_TENANT"),
                core::ptr::null(),
            )
        };
        if token == 0 || expiry == 0 || object == 0 || object_expiry == 0 || tenant == 0 {
            return Err(Error::Unavailable);
        }
        Ok(())
    }

    pub(super) fn clear() {
        STORE.with(|stored| *stored = None);
    }

    pub(super) struct BrokerTokenProvider;

    impl TokenProvider for BrokerTokenProvider {
        fn token(&self, _resource: &str, _scopes: &[&str]) -> Result<AccessToken, Error> {
            STORE.with(|stored| {
                let credential = stored.as_ref().ok_or(Error::Unavailable)?;
                if !credential_valid(credential, now()?) {
                    return Err(Error::Unavailable);
                }
                AccessToken::new(credential.token.bytes().to_vec())
            })
        }
    }
}

#[cfg(all(feature = "broker-auth", feature = "people"))]
pub(super) fn broker_object() -> Option<alloc::string::String> {
    broker::identity().map(|(object, _)| object)
}

#[cfg(feature = "broker-auth")]
pub(super) fn broker_identity() -> Option<(alloc::string::String, alloc::string::String)> {
    broker::identity()
}

#[cfg(feature = "broker-auth")]
pub(super) fn initialize_broker() -> Result<(), Error> {
    broker::initialize()
}

#[cfg(feature = "broker-auth")]
pub(super) fn clear_broker() {
    broker::clear();
}

#[cfg(feature = "broker-auth")]
pub(super) fn clear_broker_environment() -> Result<(), Error> {
    broker::clear_environment()
}

#[cfg(feature = "broker-auth")]
#[allow(dead_code, reason = "Used by the resident activation path")]
pub(super) fn broker_usable() -> bool {
    broker::usable()
}

#[cfg(feature = "broker-auth")]
pub(super) fn start_broker_refresh() -> Result<(), Error> {
    broker::start_refresh()
}

#[cfg(feature = "broker-auth")]
pub(super) fn broker_connected() -> bool {
    broker::connected()
}

/// Proof that this build has a token source. Uninhabited in release builds
/// (no source until sign-in exists): a view's live state holds one, so the
/// compiler knows that state never exists there and drops the request path,
/// as it does for Calendar.
#[cfg_attr(feature = "calendar", allow(dead_code))]
#[cfg(any(
    feature = "tester-token",
    feature = "broker-auth",
    debug_assertions,
    opencompanion_live
))]
pub(super) struct Source;
#[cfg_attr(feature = "calendar", allow(dead_code))]
#[cfg(not(any(
    feature = "tester-token",
    feature = "broker-auth",
    debug_assertions,
    opencompanion_live
)))]
pub(super) enum Source {}

/// The build's token source, if it has one (always None in release, so the
/// Option is needed although debug builds always have one).
#[cfg_attr(feature = "calendar", allow(dead_code))]
#[allow(clippy::unnecessary_wraps)]
pub(super) const fn source() -> Option<Source> {
    #[cfg(any(
        feature = "tester-token",
        feature = "broker-auth",
        debug_assertions,
        opencompanion_live
    ))]
    return Some(Source);
    #[cfg(not(any(
        feature = "tester-token",
        feature = "broker-auth",
        debug_assertions,
        opencompanion_live
    )))]
    None
}

/// Gets an access token for `resource` and `scopes` from the build's provider.
pub(super) fn acquire(resource: &str, scopes: &[&str]) -> Result<AccessToken, Error> {
    #[cfg(feature = "workiq")]
    if !resource_allowed(crate::APP, resource) {
        return Err(Error::Invalid);
    }
    provider().token(resource, scopes)
}

#[cfg(feature = "workiq")]
fn resource_allowed(app: super::App, resource: &str) -> bool {
    let expected = if app == super::App::Ask {
        companion::workiq::RESOURCE
    } else {
        companion::graph::resource()
    };
    resource == expected
}

pub(super) fn verified_object() -> Option<alloc::string::String> {
    #[cfg(feature = "broker-auth")]
    {
        broker_identity().map(|(object, _)| object)
    }
    #[cfg(not(feature = "broker-auth"))]
    {
        None
    }
}

/// Chooses the broker-verified account for the cached first frame. Decoded
/// access-token claims are used only for the account button.
#[cfg(any(feature = "files", feature = "people"))]
pub(super) fn identity(
    resource: &str,
    scopes: &[&str],
) -> Result<
    (
        Source,
        alloc::string::String,
        Option<companion::token::Claims>,
    ),
    Error,
> {
    let source = source().ok_or(Error::Unavailable)?;
    let token = acquire(resource, scopes)?;
    let claims = companion::token::claims(&token).ok();
    let object = verified_object().unwrap_or_default();
    Ok((source, object, claims))
}

#[cfg(all(
    not(feature = "tester-token"),
    not(feature = "broker-auth"),
    any(debug_assertions, opencompanion_live)
))]
fn provider() -> impl TokenProvider {
    dev::DevTokenProvider
}

#[cfg(feature = "broker-auth")]
fn provider() -> impl TokenProvider {
    broker::BrokerTokenProvider
}

#[cfg(feature = "tester-token")]
fn provider() -> impl TokenProvider {
    struct Tester;
    impl TokenProvider for Tester {
        fn token(&self, resource: &str, _scopes: &[&str]) -> Result<AccessToken, Error> {
            if resource != companion::graph::resource() {
                return Err(Error::Invalid);
            }
            super::token_file::load()
        }
    }
    Tester
}

#[cfg(not(any(
    feature = "tester-token",
    feature = "broker-auth",
    debug_assertions,
    opencompanion_live
)))]
fn provider() -> impl TokenProvider {
    struct SignedOut;
    impl TokenProvider for SignedOut {
        fn token(&self, _resource: &str, _scopes: &[&str]) -> Result<AccessToken, Error> {
            Err(Error::Unavailable)
        }
    }
    SignedOut
}

/// Whether this build can sign in interactively. No build can before WAM
/// (`docs/auth-design.md`): the signed-out screen's Sign in button stays
/// disabled and a click that reaches it is refused.
pub(super) const fn interactive_available() -> bool {
    false
}

/// Interactive sign-in with `owner` (the flyout) owning the prompt. Started
/// only from an explicit click on Sign in, on the UI thread; never by a
/// worker or at launch (AGENTS.md 5.9 (7)). WAM plugs in here; until then
/// it is always `Unavailable`.
#[allow(clippy::unnecessary_wraps, reason = "The interface WAM will implement")]
pub(super) fn interactive(owner: windows_sys::Win32::Foundation::HWND) -> Result<(), Error> {
    let _ = owner;
    Err(Error::Unavailable)
}

#[cfg(all(test, feature = "workiq"))]
mod resource_tests {
    #[test]
    fn app_resources_cannot_cross_the_graph_workiq_boundary() {
        use super::{super::App, resource_allowed};
        for app in [App::Calendar, App::Files, App::People] {
            assert!(resource_allowed(app, companion::graph::resource()));
            assert!(!resource_allowed(app, companion::workiq::RESOURCE));
        }
        assert!(resource_allowed(App::Ask, companion::workiq::RESOURCE));
        assert!(!resource_allowed(App::Ask, companion::graph::resource()));
        assert!(!resource_allowed(
            App::Ask,
            "api://workiq.svc.cloud.microsoft.evil.invalid"
        ));
    }
}
