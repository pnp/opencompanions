#![allow(unsafe_code)]

use crate::{Failure, aadsts, now};
use companion::{
    auth::Owner,
    token::{AccessToken, MAX_TOKEN_BYTES, Secret, wipe},
};
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    ptr,
    sync::atomic::{AtomicBool, AtomicPtr, Ordering},
    time::{Duration, Instant},
};

type Handle = *mut c_void;
type Release = unsafe extern "C" fn(Handle) -> Handle;
type ReadString = unsafe extern "C" fn(Handle, *mut c_char, *mut i32) -> Handle;

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    fn NSApplicationLoad() -> i8;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: *const c_void;
    fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after_source: u8) -> i32;
}

static APPLICATION_CONTEXT: AtomicBool = AtomicBool::new(false);

fn is_application_binary(path: &std::path::Path) -> bool {
    let binaries = path.parent();
    let contents = binaries.and_then(std::path::Path::parent);
    binaries
        .and_then(std::path::Path::file_name)
        .is_some_and(|name| name == "MacOS")
        && contents
            .and_then(std::path::Path::file_name)
            .is_some_and(|name| name == "Contents")
        && contents
            .and_then(std::path::Path::parent)
            .and_then(std::path::Path::extension)
            .is_some_and(|extension| extension == "app")
}

fn startup() -> Result<(), Failure> {
    let bundled = std::env::current_exe()
        .ok()
        .is_some_and(|path| is_application_binary(&path));
    if bundled {
        // SAFETY: Acquisition and discovery begin on the helper's main thread.
        if unsafe { NSApplicationLoad() } == 0 {
            return Err(Failure::new("native_broker", 0));
        }
        APPLICATION_CONTEXT.store(true, Ordering::Release);
    }
    // SAFETY: Startup precedes every SDK operation in this single-request process.
    check(unsafe { MSALRUNTIME_Startup() })
}

// macOS MSALRuntime C ABI: os_char is UTF-8 char and bool_t is int.
unsafe extern "C" {
    fn MSALRUNTIME_Startup() -> Handle;
    fn MSALRUNTIME_Shutdown();
    fn MSALRUNTIME_CreateAuthParameters(
        client: *const c_char,
        authority: *const c_char,
        out: *mut Handle,
    ) -> Handle;
    fn MSALRUNTIME_ReleaseAuthParameters(handle: Handle) -> Handle;
    fn MSALRUNTIME_SetRequestedScopes(handle: Handle, scopes: *const c_char) -> Handle;
    fn MSALRUNTIME_SetRedirectUri(handle: Handle, redirect: *const c_char) -> Handle;
    fn MSALRUNTIME_SignInSilentlyAsync(
        parameters: Handle,
        correlation: *const c_char,
        callback: extern "C" fn(Handle, *mut c_void),
        data: *mut c_void,
        operation: *mut Handle,
    ) -> Handle;
    fn MSALRUNTIME_DiscoverAccountsAsync(
        client: *const c_char,
        correlation: *const c_char,
        callback: extern "C" fn(Handle, *mut c_void),
        data: *mut c_void,
        operation: *mut Handle,
    ) -> Handle;
    fn MSALRUNTIME_GetDiscoverAccountsError(result: Handle, error: *mut Handle) -> Handle;
    fn MSALRUNTIME_GetDiscoverAccountsAt(
        result: Handle,
        index: i32,
        account: *mut Handle,
    ) -> Handle;
    fn MSALRUNTIME_ReleaseDiscoverAccountsResult(result: Handle) -> Handle;
    fn MSALRUNTIME_ReleaseAsyncHandle(handle: Handle) -> Handle;
    fn MSALRUNTIME_GetError(result: Handle, error: *mut Handle) -> Handle;
    fn MSALRUNTIME_GetErrorCode(error: Handle, code: *mut i64) -> Handle;
    fn MSALRUNTIME_GetContext(error: Handle, context: *mut c_char, size: *mut i32) -> Handle;
    fn MSALRUNTIME_ReleaseError(error: Handle) -> c_int;
    fn MSALRUNTIME_ReleaseAuthResult(result: Handle) -> Handle;
    fn MSALRUNTIME_GetAccessToken(result: Handle, buffer: *mut c_char, size: *mut i32) -> Handle;
    fn MSALRUNTIME_GetAccount(result: Handle, account: *mut Handle) -> Handle;
    fn MSALRUNTIME_ReleaseAccount(account: Handle) -> Handle;
    fn MSALRUNTIME_GetRealm(account: Handle, buffer: *mut c_char, size: *mut i32) -> Handle;
    fn MSALRUNTIME_GetUserName(account: Handle, buffer: *mut c_char, size: *mut i32) -> Handle;
    fn MSALRUNTIME_GetDisplayName(account: Handle, buffer: *mut c_char, size: *mut i32) -> Handle;
    fn MSALRUNTIME_GetLocalAccountId(
        account: Handle,
        buffer: *mut c_char,
        size: *mut i32,
    ) -> Handle;
    fn MSALRUNTIME_GetExpiresOn(result: Handle, expires: *mut i64) -> Handle;
    fn MSALRUNTIME_IsPopAuthorization(result: Handle, is_pop: *mut c_int) -> Handle;
    fn MSALRUNTIME_RegisterLogCallback(
        callback: extern "C" fn(*const c_char, c_int, *mut c_void),
        data: *mut c_void,
        out: *mut Handle,
    ) -> Handle;
    fn MSALRUNTIME_ReleaseLogCallbackHandle(handle: Handle) -> Handle;
    fn arc4random_buf(buffer: *mut c_void, length: usize);
    fn _exit(code: c_int) -> !;
}

pub fn terminate(code: c_int) -> ! {
    // SAFETY: Used only for an unacknowledged SDK operation/deadline; no foreign destructors may block exit.
    unsafe { _exit(code) }
}

struct Completion {
    result: AtomicPtr<c_void>,
    ready: AtomicBool,
}

impl Completion {
    const fn new() -> Self {
        Self {
            result: AtomicPtr::new(ptr::null_mut()),
            ready: AtomicBool::new(false),
        }
    }
}

static COMPLETION: Completion = Completion::new();

extern "C" fn completed(result: Handle, context: *mut c_void) {
    if context.is_null() {
        return;
    }
    // SAFETY: acquire passes a process-lifetime Completion as the SDK's opaque callback context.
    let completion = unsafe { &*context.cast::<Completion>() };
    completion.result.store(result, Ordering::Relaxed);
    completion.ready.store(true, Ordering::Release);
}

extern "C" fn discard_log(_: *const c_char, _: c_int, _: *mut c_void) {}

struct Runtime;

impl Drop for Runtime {
    fn drop(&mut self) {
        // SAFETY: All owned SDK handles are dropped before this startup guard.
        unsafe { MSALRUNTIME_Shutdown() };
    }
}

struct Owned {
    raw: Handle,
    release: Release,
}

impl Owned {
    fn new(raw: Handle, release: Release) -> Result<Self, Failure> {
        if raw.is_null() {
            Err(Failure::new("native_missing_handle", 0))
        } else {
            Ok(Self { raw, release })
        }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: This handle is owned, live, and paired with its SDK release API.
        let error = unsafe { (self.release)(self.raw) };
        if !error.is_null() {
            // SAFETY: A failed release returns an independently owned error handle.
            unsafe { MSALRUNTIME_ReleaseError(error) };
        }
    }
}

fn check(error: Handle) -> Result<(), Failure> {
    if error.is_null() {
        return Ok(());
    }
    let mut code = 0;
    let aadsts = error_aadsts(error);
    // SAFETY: Consumes an owned SDK error; the numeric output is writable.
    unsafe {
        let secondary = MSALRUNTIME_GetErrorCode(error, &raw mut code);
        if !secondary.is_null() {
            MSALRUNTIME_ReleaseError(secondary);
        }
        MSALRUNTIME_ReleaseError(error);
    }
    Err(Failure {
        aadsts,
        ..Failure::new("native_broker", code)
    })
}

fn error_aadsts(error: Handle) -> Option<u32> {
    let mut context = Secret(vec![0; aadsts::MAX_CONTEXT_BYTES]);
    let mut size = i32::try_from(context.len()).ok()?;
    // SAFETY: MSALRuntimeError.h GetContext borrows the live error and writes UTF-8
    // characters plus NUL within this advertised buffer. It updates the i32 size.
    // The pinned ABI returns null on success or an independently owned error.
    let secondary =
        unsafe { MSALRUNTIME_GetContext(error, context.as_mut_ptr().cast(), &raw mut size) };
    if !secondary.is_null() {
        // SAFETY: Release the owned getter error once, without recursively reading context.
        unsafe { MSALRUNTIME_ReleaseError(secondary) };
        return None;
    }
    aadsts::from_context(&context, size)
}

fn read(handle: &Owned, reader: ReadString, capacity: usize) -> Result<Secret, Failure> {
    let mut bytes = Secret(vec![0; capacity]);
    let mut size = i32::try_from(capacity).map_err(|_| Failure::new("native_buffer", 0))?;
    // SAFETY: The getter receives the correct handle and the advertised writable allocation.
    check(unsafe { reader(handle.raw, bytes.as_mut_ptr().cast(), &raw mut size) })?;
    let size = usize::try_from(size).map_err(|_| Failure::new("native_buffer", 0))?;
    if size == 0 || size > capacity {
        return Err(Failure::new("native_buffer", 0));
    }
    let length = bytes[..size]
        .iter()
        .position(|byte| *byte == 0)
        .ok_or(Failure::new("native_buffer", 0))?;
    wipe(&mut bytes[length..]);
    bytes.0.truncate(length);
    Ok(bytes)
}

pub(crate) fn correlation() -> CString {
    let mut random = [0_u8; 16];
    // SAFETY: Darwin's system RNG fills exactly the supplied writable array.
    unsafe { arc4random_buf(random.as_mut_ptr().cast(), random.len()) };
    random[6] = (random[6] & 15) | 64;
    random[8] = (random[8] & 63) | 128;
    let mut output = Vec::with_capacity(36);
    let hex = b"0123456789abcdef";
    for (index, byte) in random.into_iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            output.push(b'-');
        }
        output.push(hex[usize::from(byte >> 4)]);
        output.push(hex[usize::from(byte & 15)]);
    }
    CString::new(output).expect("UUID generation produces only ASCII hexadecimal and hyphens")
}

fn wait(release: Release) -> Result<Owned, Failure> {
    let deadline = Instant::now() + Duration::from_secs(40);
    while !COMPLETION.ready.load(Ordering::Acquire) && Instant::now() < deadline {
        if APPLICATION_CONTEXT.load(Ordering::Acquire) {
            // SAFETY: Service this main thread; the default-mode string is system-owned.
            unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.01, 1) };
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    if !COMPLETION.ready.load(Ordering::Acquire) {
        // Silent cancellation is not guaranteed by the C header. Exit rather than free live request state.
        eprintln!("{{\"stage\":\"native_callback_deadline\"}}");
        terminate(2);
    }
    COMPLETION.ready.store(false, Ordering::Release);
    Owned::new(
        COMPLETION.result.swap(ptr::null_mut(), Ordering::Relaxed),
        release,
    )
}

pub const MAX_ACCOUNTS: usize = 16;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoveredAccount {
    pub username: String,
    pub display_name: String,
    pub tenant: String,
}

pub struct Credential {
    pub token: AccessToken,
    pub owner: Owner,
    expires: u64,
}

impl Credential {
    /// Builds a credential from a validated token supplied over a private host pipe.
    pub fn from_token(token: AccessToken, now: u64, expires: u64) -> Result<Self, Failure> {
        let jwt_expiry = jwt_exp(&token)?;
        let claims = companion::token::claims(&token)
            .map_err(|_| Failure::new("supplied_token_claims", 0))?;
        let owner = Owner::new(&claims.tenant, &claims.object)
            .map_err(|_| Failure::new("supplied_token_owner", 0))?;
        let credential = Self {
            token,
            owner,
            expires: expires.min(jwt_expiry),
        };
        credential.validate(now)?;
        Ok(credential)
    }

    pub fn validate(&self, now: u64) -> Result<(), Failure> {
        if self.expires.saturating_sub(now) < 60 {
            Err(Failure::new("credential_expired", 0))
        } else {
            Ok(())
        }
    }
}

fn base64url_decode(input: &[u8]) -> Option<Secret> {
    if input.len() % 4 == 1 {
        return None;
    }
    let mut output = Secret(Vec::with_capacity(input.len() / 4 * 3 + 2));
    for chunk in input.chunks(4) {
        let mut bits = 0_u32;
        for (index, byte) in chunk.iter().enumerate() {
            let sextet = match byte {
                b'A'..=b'Z' => u32::from(byte - b'A'),
                b'a'..=b'z' => u32::from(byte - b'a' + 26),
                b'0'..=b'9' => u32::from(byte - b'0' + 52),
                b'-' => 62,
                b'_' => 63,
                _ => return None,
            };
            bits |= sextet << (18 - 6 * index);
        }
        for index in 0..chunk.len() - 1 {
            output.0.push(bits.to_be_bytes()[1 + index]);
        }
    }
    Some(output)
}

fn jwt_exp(token: &AccessToken) -> Result<u64, Failure> {
    let mut parts = token.bytes().split(|byte| *byte == b'.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Failure::new("supplied_token_claims", 0));
    };
    if header.is_empty() || payload.is_empty() || signature.is_empty() {
        return Err(Failure::new("supplied_token_claims", 0));
    }
    let payload = base64url_decode(payload).ok_or(Failure::new("supplied_token_claims", 0))?;
    let mut reader = companion::json::Reader::new(&payload)
        .map_err(|_| Failure::new("supplied_token_claims", 0))?;
    reader
        .begin_object()
        .map_err(|_| Failure::new("supplied_token_claims", 0))?;
    let mut seen = companion::json::Seen::default();
    let mut expiry = None;
    while let Some(member) = reader
        .member()
        .map_err(|_| Failure::new("supplied_token_claims", 0))?
    {
        if member == "exp" {
            seen.mark(0)
                .map_err(|_| Failure::new("supplied_token_claims", 0))?;
            expiry = Some(
                reader
                    .unsigned(u32::MAX)
                    .map_err(|_| Failure::new("supplied_token_claims", 0))?,
            );
        } else {
            reader
                .skip()
                .map_err(|_| Failure::new("supplied_token_claims", 0))?;
        }
    }
    reader
        .finish()
        .map_err(|_| Failure::new("supplied_token_claims", 0))?;
    expiry
        .map(u64::from)
        .ok_or(Failure::new("supplied_token_claims", 0))
}

fn read_optional_utf8(handle: &Owned, reader: ReadString, capacity: usize) -> String {
    read(handle, reader, capacity)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes.0.clone()).ok())
        .map(|value| value.trim().to_owned())
        .unwrap_or_default()
}

/// Lists work accounts enrolled in Company Portal without acquiring a token.
pub fn discover_accounts(client: &CStr) -> Result<Vec<DiscoveredAccount>, Failure> {
    startup()?;
    let _runtime = Runtime;
    let mut logger = ptr::null_mut();
    // SAFETY: Process-lifetime no-op callback; no context pointer is dereferenced.
    check(unsafe {
        MSALRUNTIME_RegisterLogCallback(discard_log, ptr::null_mut(), &raw mut logger)
    })?;
    let _logger = Owned::new(logger, MSALRUNTIME_ReleaseLogCallbackHandle)?;
    let correlation = correlation();
    let mut operation = ptr::null_mut();
    // SAFETY: Inputs remain alive until completion; callback state has process lifetime.
    check(unsafe {
        MSALRUNTIME_DiscoverAccountsAsync(
            client.as_ptr(),
            correlation.as_ptr(),
            completed,
            ptr::from_ref(&COMPLETION).cast_mut().cast(),
            &raw mut operation,
        )
    })?;
    let _operation = Owned::new(operation, MSALRUNTIME_ReleaseAsyncHandle)?;
    let result = wait(MSALRUNTIME_ReleaseDiscoverAccountsResult)?;
    std::hint::black_box(&correlation);
    std::hint::black_box(&operation);
    std::hint::black_box(&logger);
    let mut error = ptr::null_mut();
    // SAFETY: Completion transferred result ownership; error slot is writable.
    unsafe {
        check(MSALRUNTIME_GetDiscoverAccountsError(
            result.raw,
            &raw mut error,
        ))?;
        check(error)?;
    }
    let mut accounts: Vec<DiscoveredAccount> = Vec::new();
    for index in 0..i32::try_from(MAX_ACCOUNTS).unwrap_or(16) {
        let mut raw_account = ptr::null_mut();
        // SAFETY: Valid result handle and writable output slot.
        let status =
            unsafe { MSALRUNTIME_GetDiscoverAccountsAt(result.raw, index, &raw mut raw_account) };
        if !status.is_null() {
            // SAFETY: Non-null status is an owned error handle (e.g. out-of-range index).
            unsafe { MSALRUNTIME_ReleaseError(status) };
            break;
        }
        if raw_account.is_null() {
            break;
        }
        let account = Owned::new(raw_account, MSALRUNTIME_ReleaseAccount)?;
        let username = read_optional_utf8(&account, MSALRUNTIME_GetUserName, 256);
        if username.is_empty()
            || !username.contains('@')
            || accounts
                .iter()
                .any(|existing| existing.username.eq_ignore_ascii_case(&username))
        {
            continue;
        }
        let display_name = read_optional_utf8(&account, MSALRUNTIME_GetDisplayName, 256);
        let tenant = read_optional_utf8(&account, MSALRUNTIME_GetRealm, 37);
        accounts.push(DiscoveredAccount {
            username,
            display_name,
            tenant,
        });
    }
    Ok(accounts)
}

pub fn acquire(client: &CStr, scopes: &CStr) -> Result<Credential, Failure> {
    startup()?;
    let _runtime = Runtime;
    let mut logger = ptr::null_mut();
    // SAFETY: Process-lifetime no-op callback; no context pointer is dereferenced.
    check(unsafe {
        MSALRUNTIME_RegisterLogCallback(discard_log, ptr::null_mut(), &raw mut logger)
    })?;
    let _logger = Owned::new(logger, MSALRUNTIME_ReleaseLogCallbackHandle)?;
    let mut raw = ptr::null_mut();
    // SAFETY: Valid C strings and a writable output slot; the SDK returns an owned handle.
    check(unsafe {
        MSALRUNTIME_CreateAuthParameters(
            client.as_ptr(),
            c"https://login.microsoftonline.com/organizations".as_ptr(),
            &raw mut raw,
        )
    })?;
    let parameters = Owned::new(raw, MSALRUNTIME_ReleaseAuthParameters)?;
    // SAFETY: The SDK copies these valid strings into the live parameters.
    unsafe {
        check(MSALRUNTIME_SetRequestedScopes(
            parameters.raw,
            scopes.as_ptr(),
        ))?;
        check(MSALRUNTIME_SetRedirectUri(
            parameters.raw,
            c"msauth.com.msauth.unsignedapp://auth".as_ptr(),
        ))?;
    }
    let correlation = correlation();
    let mut operation = ptr::null_mut();
    // SAFETY: Inputs remain alive until completion; callback state has process lifetime.
    check(unsafe {
        MSALRUNTIME_SignInSilentlyAsync(
            parameters.raw,
            correlation.as_ptr(),
            completed,
            ptr::from_ref(&COMPLETION).cast_mut().cast(),
            &raw mut operation,
        )
    })?;
    let _operation = Owned::new(operation, MSALRUNTIME_ReleaseAsyncHandle)?;
    let result = wait(MSALRUNTIME_ReleaseAuthResult)?;
    std::hint::black_box(&correlation);
    std::hint::black_box(&operation);
    std::hint::black_box(&raw);
    std::hint::black_box(&logger);
    let mut error = ptr::null_mut();
    let mut expires = 0;
    let mut is_pop = 0;
    let mut account = ptr::null_mut();
    // SAFETY: Completion transferred result ownership; all output slots are writable.
    unsafe {
        check(MSALRUNTIME_GetError(result.raw, &raw mut error))?;
        check(error)?;
        check(MSALRUNTIME_GetExpiresOn(result.raw, &raw mut expires))?;
        check(MSALRUNTIME_IsPopAuthorization(result.raw, &raw mut is_pop))?;
        check(MSALRUNTIME_GetAccount(result.raw, &raw mut account))?;
    }
    let account = Owned::new(account, MSALRUNTIME_ReleaseAccount)?;
    if is_pop != 0 {
        return Err(Failure::new("unsupported_token_type", 0));
    }
    let tenant = read(&account, MSALRUNTIME_GetRealm, 37)?;
    let object = read(&account, MSALRUNTIME_GetLocalAccountId, 37)?;
    let owner = Owner::new(
        std::str::from_utf8(&tenant).map_err(|_| Failure::new("native_owner", 0))?,
        std::str::from_utf8(&object).map_err(|_| Failure::new("native_owner", 0))?,
    )
    .map_err(|_| Failure::new("native_owner", 0))?;
    let mut secret = read(&result, MSALRUNTIME_GetAccessToken, MAX_TOKEN_BYTES + 1)?;
    let credential = Credential {
        token: AccessToken::new(std::mem::take(&mut secret.0))
            .map_err(|_| Failure::new("native_token_format", 0))?,
        owner,
        expires: u64::try_from(expires).map_err(|_| Failure::new("native_expiry", 0))?,
    };
    credential.validate(now()?)?;
    Ok(credential)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appkit_context_is_only_for_an_application_executable() {
        assert!(is_application_binary(std::path::Path::new(
            "/release/auth/PeopleAuth.app/Contents/MacOS/companion-auth-macos"
        )));
        for path in [
            "/release/auth/mac-auth-000000000001",
            "/release/auth/PeopleAuth.app/Resources/MacOS/companion-auth-macos",
            "/release/auth/PeopleAuth.app/Contents/Resources/companion-auth-macos",
        ] {
            assert!(!is_application_binary(std::path::Path::new(path)));
        }
    }

    #[test]
    fn correlation_is_a_valid_version_four_uuid() {
        let value = correlation();
        assert_eq!(value.to_bytes()[14], b'4');
        assert!(companion::auth::guid(value.to_str().unwrap()).is_ok());
    }

    #[test]
    fn callback_publishes_to_its_supplied_context() {
        let state = Completion::new();
        let result = ptr::dangling_mut::<c_void>();
        completed(result, ptr::from_ref(&state).cast_mut().cast());
        assert!(state.ready.load(Ordering::Acquire));
        assert_eq!(state.result.load(Ordering::Relaxed), result);
    }

    unsafe extern "C" fn no_release(_: Handle) -> Handle {
        ptr::null_mut()
    }

    unsafe extern "C" fn oversized(_: Handle, _: *mut c_char, size: *mut i32) -> Handle {
        // SAFETY: read supplies a valid writable size slot to this synthetic getter.
        unsafe { *size += 1 };
        ptr::null_mut()
    }

    unsafe extern "C" fn unterminated(_: Handle, bytes: *mut c_char, size: *mut i32) -> Handle {
        // SAFETY: read supplies the advertised writable buffer and size slot.
        unsafe { ptr::write_bytes(bytes, b'x', usize::try_from(*size).unwrap()) };
        ptr::null_mut()
    }

    #[test]
    fn native_getters_cannot_claim_an_oversized_or_unterminated_result() {
        let handle = Owned::new(ptr::dangling_mut(), no_release).unwrap();
        assert!(read(&handle, oversized, 37).is_err());
        assert!(read(&handle, unterminated, 37).is_err());
    }

    #[test]
    fn supplied_token_validates_claims_and_expiry() {
        // Base64url({"alg":"none"}).Base64url({"tid":"00000000-0000-4000-8000-000000000001","oid":"00000000-0000-4000-8000-000000000002","exp":1500}).sig
        let jwt = b"eyJhbGciOiJub25lIn0.eyJ0aWQiOiIwMDAwMDAwMC0wMDAwLTQwMDAtODAwMC0wMDAwMDAwMDAwMDEiLCJvaWQiOiIwMDAwMDAwMC0wMDAwLTQwMDAtODAwMC0wMDAwMDAwMDAwMDIiLCJleHAiOjE1MDB9.sig";
        let token = AccessToken::new(jwt.to_vec()).unwrap();
        let credential = Credential::from_token(token, 1000, 1400).unwrap();
        assert_eq!(
            credential.owner.tenant(),
            "00000000-0000-4000-8000-000000000001"
        );
        assert_eq!(
            credential.owner.object(),
            "00000000-0000-4000-8000-000000000002"
        );
        // Host expiry too close
        let expired_host = AccessToken::new(jwt.to_vec()).unwrap();
        assert!(Credential::from_token(expired_host, 1000, 1059).is_err());
        // JWT exp already expired even when host supplies a future expires value
        let expired_jwt = AccessToken::new(jwt.to_vec()).unwrap();
        assert!(Credential::from_token(expired_jwt, 1450, 9999).is_err());
        // Empty signature segment rejected
        let empty_sig = AccessToken::new(
            b"eyJhbGciOiJub25lIn0.eyJ0aWQiOiIwMDAwMDAwMC0wMDAwLTQwMDAtODAwMC0wMDAwMDAwMDAwMDEiLCJvaWQiOiIwMDAwMDAwMC0wMDAwLTQwMDAtODAwMC0wMDAwMDAwMDAwMDIiLCJleHAiOjE1MDB9.".to_vec(),
        )
        .unwrap();
        assert!(Credential::from_token(empty_sig, 1000, 1400).is_err());
        // Missing exp claim rejected
        let no_exp = AccessToken::new(
            b"eyJhbGciOiJub25lIn0.eyJ0aWQiOiIwMDAwMDAwMC0wMDAwLTQwMDAtODAwMC0wMDAwMDAwMDAwMDEiLCJvaWQiOiIwMDAwMDAwMC0wMDAwLTQwMDAtODAwMC0wMDAwMDAwMDAwMDIifQ.sig".to_vec(),
        )
        .unwrap();
        assert!(Credential::from_token(no_exp, 1000, 1400).is_err());
        // Missing tid/oid claims rejected
        let missing_claims =
            AccessToken::new(b"eyJhbGciOiJub25lIn0.eyJleHAiOjE1MDB9.sig".to_vec()).unwrap();
        assert!(Credential::from_token(missing_claims, 1000, 1400).is_err());
    }
}
