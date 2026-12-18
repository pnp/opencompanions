mod diagnostics;
#[cfg(feature = "files-workiq-auth")]
mod files_workiq;
#[cfg(test)]
mod graph;
#[cfg(feature = "workiq-probe")]
mod notifications;
mod process;
mod wam;
#[cfg(feature = "workiq-probe")]
mod workiq;

use alloc::string::String;
use companion::auth::{Header, Lease};
use core::sync::atomic::{AtomicBool, Ordering};
pub use diagnostics::{Failure, Stage};
use windows::core::{Error, HRESULT, Result};

type AuthResult<T> = core::result::Result<T, Failure>;
use windows_sys::Win32::Foundation::{
    ERROR_CANCELLED, ERROR_ENVVAR_NOT_FOUND, FILETIME, GetLastError, SetLastError,
};
use windows_sys::Win32::System::Environment::GetEnvironmentVariableW;
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

static DESKTOP_ERRORS: AtomicBool = AtomicBool::new(false);

fn cancelled() -> Error {
    Error::from_hresult(HRESULT::from_win32(ERROR_CANCELLED))
}

fn retry_delay(error: &Failure, expires: u64, current: u64) -> Option<u32> {
    use windows::Win32::Networking::WinHttp::{
        ERROR_WINHTTP_CANNOT_CONNECT, ERROR_WINHTTP_CONNECTION_ERROR,
        ERROR_WINHTTP_NAME_NOT_RESOLVED, ERROR_WINHTTP_TIMEOUT,
    };
    let transient = [
        ERROR_WINHTTP_CANNOT_CONNECT,
        ERROR_WINHTTP_CONNECTION_ERROR,
        ERROR_WINHTTP_NAME_NOT_RESOLVED,
        ERROR_WINHTTP_TIMEOUT,
    ]
    .into_iter()
    .any(|code| error.code() == HRESULT::from_win32(code));
    let seconds = if error.stage == Stage::GraphHttp && matches!(error.status, Some(429 | 503)) {
        error.retry_after.unwrap_or(30).max(30)
    } else if transient {
        30
    } else {
        return None;
    };
    if expires.saturating_sub(current) <= seconds.saturating_add(15) {
        return None;
    }
    u32::try_from(seconds.checked_mul(1000)?).ok()
}

/// Delay before the next renewal attempt, or None to fail. A lease that
/// expired during an attempt, for example in sleep, gets one recovery window.
fn retry(
    error: &Failure,
    deadline: u64,
    expires: u64,
    recovering: bool,
    current: u64,
) -> Option<u32> {
    retry_delay(error, deadline, current).or((!recovering && current >= expires).then_some(0))
}

#[must_use]
pub fn invalid() -> Error {
    Error::from_hresult(HRESULT::from_win32(13))
}

fn now() -> Result<u64> {
    let mut time = FILETIME::default();
    // SAFETY: The output is a valid, writable FILETIME.
    unsafe { GetSystemTimeAsFileTime(&raw mut time) };
    let ticks = (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    (ticks / 10_000_000)
        .checked_sub(11_644_473_600)
        .ok_or_else(invalid)
}

pub const DEFAULT_CLIENT_ID: &str = "7acd1687-fdfb-43f1-814d-f3e8bb8d604a";
#[cfg(any(feature = "workiq-probe", feature = "files-workiq-auth"))]
const WORKIQ_CLIENT_ID: &str = DEFAULT_CLIENT_ID;

fn client_default(app: crate::App, desktop: bool) -> Option<&'static str> {
    #[cfg(feature = "workiq-probe")]
    if app == crate::App::Ask {
        return Some(WORKIQ_CLIENT_ID);
    }
    let _ = app;
    desktop.then_some(DEFAULT_CLIENT_ID)
}

fn configured_client(value: &str, default: Option<&str>) -> Result<String> {
    let value = if value.is_empty() {
        default.unwrap_or("")
    } else {
        value
    };
    companion::auth::guid(value).map_err(|_| invalid())?;
    let mut value = String::from(value);
    value.make_ascii_lowercase();
    Ok(value)
}

fn client_id(app: crate::App, desktop: bool) -> Result<String> {
    client_id_for(
        windows_sys::w!("OPENCOMPANION_AUTH_CLIENT_ID"),
        client_default(app, desktop),
    )
}

fn client_id_for(name: *const u16, default: Option<&str>) -> Result<String> {
    let mut value = [0; 37];
    // SAFETY: Static terminated name and a correctly sized writable buffer.
    let length = unsafe {
        SetLastError(0);
        GetEnvironmentVariableW(name, value.as_mut_ptr(), 37)
    };
    if length == 0 {
        // SAFETY: Read immediately after the environment lookup.
        let error = unsafe { GetLastError() };
        if error != 0 && error != ERROR_ENVVAR_NOT_FOUND {
            return Err(Error::from_hresult(HRESULT::from_win32(error)));
        }
        return configured_client("", default);
    }
    if length != 36 {
        return Err(invalid());
    }
    let value = String::from_utf16(&value[..36]).map_err(|_| invalid())?;
    configured_client(&value, default)
}

/// # Errors
/// Reports invalid configuration, broker/identity failures or lost child IPC.
pub fn run() -> AuthResult<()> {
    diagnostics::trace(Stage::Configuration, "options");
    let options: process::Options =
        process::options().map_err(|error| Failure::at(Stage::Configuration, error))?;
    if options.files_workiq {
        #[cfg(feature = "files-workiq-auth")]
        return files_workiq::run();
        #[cfg(not(feature = "files-workiq-auth"))]
        return Err(Failure::at(Stage::Configuration, invalid()).step("feature-disabled"));
    }
    if let Some(command) = options.notification {
        #[cfg(feature = "workiq-probe")]
        {
            return notification_status(notifications::run(command), || {
                process::output(b"{\"ask_notification\":\"accepted\"}\n")
            });
        }
        #[cfg(not(feature = "workiq-probe"))]
        {
            let _ = command;
            let _ =
                process::output(b"Ask notifications require the workiq-probe helper feature.\n");
            return Err(Failure::at(Stage::Notification, invalid()).step("feature-disabled"));
        }
    }
    DESKTOP_ERRORS.store(!options.check, Ordering::Relaxed);
    let desktop = !options.check;
    let client = client_id(options.app, desktop)
        .map_err(|error| Failure::at(Stage::Configuration, error))?;
    diagnostics::trace(Stage::Configuration, "client-selected");
    process::clear_environment().map_err(Failure::lifecycle("clear-environment"))?;
    diagnostics::trace(Stage::WamProvider, "activation");
    let mut broker =
        app_broker(options.app, &client).map_err(|error| Failure::at(Stage::WamProvider, error))?;
    #[cfg(feature = "workiq-probe")]
    if desktop && options.app == crate::App::Ask {
        broker.allow_sso_permission(&client);
    }
    let credential = broker.acquire(options.interactive, None, None)?;
    diagnostics::trace(Stage::Identity, "header-validation");
    let first = Header::new(
        credential.owner,
        1,
        credential.expires,
        credential.expires,
        credential.token.bytes().len(),
        now().map_err(Failure::lifecycle("clock"))?,
    )
    .map_err(|_| Failure::at(Stage::Identity, invalid()).step("header"))?;
    if options.check {
        diagnostics::trace(Stage::Identity, "complete");
        return process::output(b"{\"native_auth\":\"ok\",\"identity_verified\":true}\n")
            .map_err(Failure::lifecycle("output"));
    }
    session(&mut broker, credential, first, options.app)
}

/// Renew in the final five minutes of a lease.
const RENEW_BEFORE: u64 = 300;
/// Bounded time to renew a lease that expired while Windows slept.
const RECOVERY: u64 = 300;

#[derive(Debug, Eq, PartialEq)]
enum Renewal {
    NotDue,
    /// Renew now. The renewal must complete before this time.
    Until(u64),
    /// The recovery window has ended without a valid renewal.
    Lapsed,
}

/// A lease can expire while the process is suspended. Recovery starts at the
/// first expired check and never moves; it does not extend the expired token.
fn renewal(expires: u64, recovery: &mut Option<u64>, current: u64) -> Renewal {
    if current < expires {
        *recovery = None;
        return if expires - current > RENEW_BEFORE {
            Renewal::NotDue
        } else {
            Renewal::Until(expires)
        };
    }
    let deadline = *recovery.get_or_insert(current.saturating_add(RECOVERY));
    if current >= deadline {
        Renewal::Lapsed
    } else {
        Renewal::Until(deadline)
    }
}

#[cfg(any(feature = "workiq-probe", test))]
fn notification_status(
    result: AuthResult<()>,
    output: impl FnOnce() -> Result<()>,
) -> AuthResult<()> {
    result?;
    // The launcher can have no stdout. Reporting must not change the native operation result.
    let _ = output();
    Ok(())
}

fn app_broker(app: crate::App, client: &str) -> Result<wam::Broker> {
    #[cfg(feature = "workiq-probe")]
    if app == crate::App::Ask {
        return wam::Broker::workiq(client);
    }
    let _ = app;
    wam::Broker::new(client)
}

/// Check existing delegated Work IQ access without a consent prompt or service query.
///
/// # Errors
/// Reports invalid explicit client configuration or verified WAM credential failures.
#[cfg(feature = "workiq-probe")]
pub fn check_workiq() -> AuthResult<()> {
    workiq_credential().map(drop)
}

#[cfg(feature = "workiq-probe")]
fn workiq_credential() -> AuthResult<wam::Credential> {
    let client = client_id(crate::App::Ask, false)
        .map_err(|error| Failure::at(Stage::Configuration, error))?;
    process::clear_environment()?;
    let mut broker =
        wam::Broker::workiq(&client).map_err(|error| Failure::at(Stage::WamProvider, error))?;
    let credential = broker.acquire(false, None, None)?;
    Header::new(
        credential.owner,
        1,
        credential.expires,
        credential.expires,
        credential.token.bytes().len(),
        now()?,
    )
    .map_err(|_| Failure::at(Stage::Identity, invalid()))?;
    Ok(credential)
}

/// Send the maintainer's acceptance question once. Returns completed answer text.
///
/// # Errors
/// Reports native credential, transport or HTTP failures without response bodies.
#[cfg(feature = "workiq-probe")]
pub fn ask_workiq_manager() -> AuthResult<String> {
    workiq::manager()
}

/// Send one explicitly authorized question. Never automatically resubmit it.
///
/// # Errors
/// Reports invalid input, native credential, transport or HTTP failures.
#[cfg(feature = "workiq-probe")]
pub fn query_workiq(question: &str) -> AuthResult<String> {
    workiq::query(question)
}

fn session(
    broker: &mut wam::Broker,
    credential: wam::Credential,
    first: Header,
    app: crate::App,
) -> AuthResult<()> {
    let wait = Failure::lifecycle("child-wait");
    let clock = Failure::lifecycle("clock");
    let child = process::Child::launch(app).map_err(Failure::lifecycle("child-launch"))?;
    let mut channel = process::Channel::new();
    if let Err(error) = channel.send(&child, &first, &credential.token, true) {
        if !child.wait(1_000).map_err(wait)? {
            return Ok(());
        }
        return Err(Failure::lifecycle("first-send")(error));
    }
    let mut lease = Lease::new(first);
    let mut expires = credential.expires;
    let mut recovery = None;
    drop(credential);
    loop {
        if !child.wait(1_000).map_err(wait)? {
            return Ok(());
        }
        let deadline = match renewal(expires, &mut recovery, now().map_err(clock)?) {
            Renewal::NotDue => continue,
            Renewal::Until(deadline) => deadline,
            Renewal::Lapsed => {
                return Err(Failure::lifecycle("lease-lapsed")(Error::from_hresult(
                    HRESULT::from_win32(windows_sys::Win32::Foundation::ERROR_TIMEOUT),
                ))
                .lapsed(true));
            }
        };
        let recovering = recovery.is_some();
        let next = match broker.acquire(false, Some(&child), Some(deadline)) {
            Ok(next) => next,
            Err(error) => {
                if !child.wait(0).map_err(wait)? {
                    return Ok(());
                }
                let current = now().map_err(clock)?;
                if let Some(delay) = retry(&error, deadline, expires, recovering, current) {
                    if delay != 0 {
                        let _ = process::output(b"Native auth: temporary request failure; bounded renewal retry, expiry unchanged.\n");
                    }
                    if !child.wait(delay).map_err(wait)? {
                        return Ok(());
                    }
                    continue;
                }
                return Err(error.lapsed(recovering));
            }
        };
        let identity = |step| {
            move |_| {
                Failure::at(Stage::Identity, invalid())
                    .step(step)
                    .lapsed(recovering)
            }
        };
        let header = Header::new(
            next.owner,
            1,
            next.expires,
            next.expires,
            next.token.bytes().len(),
            now().map_err(clock)?,
        )
        .map_err(identity("renewal-header"))?;
        lease
            .accept(header, now().map_err(clock)?)
            .map_err(identity("lease-accept"))?;
        if let Err(error) = channel.send(&child, &header, &next.token, false) {
            if !child.wait(1_000).map_err(wait)? {
                return Ok(());
            }
            return Err(Failure::lifecycle("renewal-send")(error));
        }
        expires = next.expires;
        drop(next);
        // A broker can return a cached token. Do not spin or extend its expiry.
        if !child.wait(30_000).map_err(wait)? {
            return Ok(());
        }
    }
}

/// Failure reported by the helper panic handler.
#[must_use]
pub fn panicked() -> Failure {
    Failure::lifecycle("panic")(invalid())
}

pub fn report(error: &Failure) {
    if error.code() == cancelled().code() {
        let _ = process::output(b"Native sign-in canceled.\n");
        return;
    }
    let mut message = String::new();
    if core::fmt::write(&mut message, format_args!("{error}")).is_ok() {
        let _ = process::output(message.as_bytes());
        if DESKTOP_ERRORS.load(Ordering::Relaxed) {
            let message: alloc::vec::Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
            // SAFETY: Live terminated text, static title, explicit desktop launch only.
            unsafe {
                MessageBoxW(
                    core::ptr::null_mut(),
                    message.as_ptr(),
                    windows_sys::w!("Companions sign-in"),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Networking::WinHttp::ERROR_WINHTTP_TIMEOUT;

    #[test]
    fn notification_success_does_not_require_stdout() {
        assert!(notification_status(Ok(()), || Err(invalid())).is_ok());
    }

    #[test]
    fn notification_failure_is_not_hidden_by_optional_output() {
        let reported = core::cell::Cell::new(false);
        let native = Failure::at(Stage::Notification, invalid()).step("show");
        let failure = notification_status(Err(native), || {
            reported.set(true);
            Ok(())
        })
        .unwrap_err();
        assert_eq!(failure.stage, Stage::Notification);
        assert_eq!(failure.step, Some("show"));
        assert!(!reported.get());
    }

    #[test]
    fn desktop_client_uses_configured_default_without_hiding_explicit_overrides() {
        for app in [crate::App::Calendar, crate::App::Files, crate::App::People] {
            assert_eq!(
                configured_client("", client_default(app, true)).unwrap(),
                DEFAULT_CLIENT_ID
            );
            assert!(configured_client("", client_default(app, false)).is_err());
        }
        let override_client = ["12345678", "9abc", "4def", "8123", "456789abcdef"].join("-");
        for default in [Some(DEFAULT_CLIENT_ID), None] {
            assert_eq!(
                configured_client(&override_client.to_ascii_uppercase(), default).unwrap(),
                override_client
            );
        }
        assert!(configured_client("invalid", Some(DEFAULT_CLIENT_ID)).is_err());
        let zero: String = DEFAULT_CLIENT_ID
            .chars()
            .map(|c| if c == '-' { '-' } else { '0' })
            .collect();
        assert!(configured_client(&zero, Some(DEFAULT_CLIENT_ID)).is_err());
    }

    #[cfg(feature = "workiq-probe")]
    #[test]
    fn ask_launch_and_check_use_shared_default() {
        let override_client = ["12345678", "9abc", "4def", "8123", "456789abcdef"].join("-");
        for desktop in [true, false] {
            let default = client_default(crate::App::Ask, desktop);
            assert_eq!(configured_client("", default).unwrap(), DEFAULT_CLIENT_ID);
            assert!(configured_client("invalid", default).is_err());
            assert_eq!(
                configured_client(&override_client, default).unwrap(),
                override_client
            );
        }
        for app in [crate::App::Calendar, crate::App::Files, crate::App::People] {
            assert_eq!(client_default(app, true), Some(DEFAULT_CLIENT_ID));
            assert_eq!(client_default(app, false), None);
        }
    }

    #[test]
    fn lease_that_expired_in_sleep_gets_one_fixed_recovery_window() {
        let mut recovery = None;
        assert_eq!(renewal(1_000, &mut recovery, 600), Renewal::NotDue);
        assert_eq!(renewal(1_000, &mut recovery, 700), Renewal::Until(1_000));
        assert_eq!(recovery, None);
        // Resume long after expiry: renew silently, do not fail at once.
        assert_eq!(renewal(1_000, &mut recovery, 9_000), Renewal::Until(9_300));
        assert_eq!(renewal(1_000, &mut recovery, 9_200), Renewal::Until(9_300));
        assert_eq!(renewal(1_000, &mut recovery, 9_300), Renewal::Lapsed);
        assert_eq!(renewal(1_000, &mut recovery, 20_000), Renewal::Lapsed);
        // A valid renewal restores normal timing and ends recovery.
        assert_eq!(renewal(12_000, &mut recovery, 9_250), Renewal::NotDue);
        assert_eq!(recovery, None);
    }

    #[test]
    fn renewal_interrupted_by_expiry_recovers_once_and_recovery_retries_are_bounded() {
        let timeout = Error::from_hresult(HRESULT::from_win32(1460)).into();
        let network = Error::from_hresult(HRESULT::from_win32(ERROR_WINHTTP_TIMEOUT)).into();
        assert_eq!(retry(&timeout, 1_000, 1_000, false, 9_000), Some(0));
        assert_eq!(retry(&timeout, 1_000, 1_000, false, 999), None);
        assert_eq!(retry(&timeout, 9_300, 1_000, true, 9_000), None);
        assert_eq!(retry(&network, 9_300, 1_000, true, 9_000), Some(30_000));
        assert_eq!(retry(&network, 9_300, 1_000, true, 9_260), None);
    }

    #[test]
    fn offline_retry_requires_a_live_lease_and_a_transient_network_failure() {
        let network = Error::from_hresult(HRESULT::from_win32(ERROR_WINHTTP_TIMEOUT)).into();
        assert_eq!(retry_delay(&network, 600, 100), Some(30_000));
        assert_eq!(retry_delay(&network, 145, 100), None);
        assert_eq!(retry_delay(&network, 99, 100), None);
        assert_eq!(retry_delay(&invalid().into(), 600, 100), None);
        assert_eq!(retry_delay(&cancelled().into(), 600, 100), None);
    }

    #[test]
    fn throttled_renewal_respects_server_delay_without_extending_a_lease() {
        assert_eq!(
            retry_delay(&Failure::http(429, Some(60)), 600, 100),
            Some(60_000)
        );
        assert_eq!(
            retry_delay(&Failure::http(429, Some(1)), 600, 100),
            Some(30_000)
        );
        assert_eq!(retry_delay(&Failure::http(429, Some(60)), 170, 100), None);
        assert_eq!(
            retry_delay(&Failure::http(429, Some(u64::MAX)), 600, 100),
            None
        );
        assert_eq!(retry_delay(&Failure::http(401, None), 600, 100), None);
        assert_eq!(retry_delay(&Failure::http(403, None), 600, 100), None);
    }
}
