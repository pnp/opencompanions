use super::{AuthResult, Failure, Stage, cancelled, invalid, now, process};
use alloc::string::ToString;
use companion::auth::{Owner, broker_identity, windows_expiry};
use companion::token::{AccessToken, Secret};
use windows::Security::Authentication::Web::Core::{
    WebAuthenticationCoreManager, WebTokenRequest, WebTokenRequestResult, WebTokenRequestStatus,
};
use windows::Security::Credentials::WebAccount;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::{
    IWebAuthenticationCoreManagerInterop, RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
};
use windows::core::{Error, HRESULT, HSTRING, Result, RuntimeType, h};
use windows_future::{AsyncStatus, IAsyncOperation};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::Sleep;

#[cfg(all(test, feature = "workiq-probe"))]
#[path = "wam/context_tests.rs"]
mod context_tests;

#[cfg(any(feature = "workiq-probe", feature = "files-workiq-auth"))]
#[path = "wam/sso.rs"]
mod sso;

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: Balances successful MTA initialization after COM objects drop.
        unsafe { RoUninitialize() };
    }
}

pub(super) struct Credential {
    pub token: AccessToken,
    pub expires: u64,
    pub owner: Owner,
}

pub(super) struct Broker {
    request: WebTokenRequest,
    account: Option<WebAccount>,
    owner: Option<Owner>,
    /// One Windows SSO permission window is allowed for this process.
    sso_prompt: bool,
    _apartment: Apartment,
}

fn wait<T: RuntimeType>(
    operation: IAsyncOperation<T>,
    child: Option<&process::Child>,
    window: Option<&process::Window>,
    valid_until: Option<u64>,
) -> Result<T> {
    // SAFETY: Monotonic clock has no preconditions.
    let started = unsafe { GetTickCount64() };
    let result = (|| {
        loop {
            let status = operation.Status()?;
            if status == AsyncStatus::Canceled {
                return Err(cancelled());
            }
            if status != AsyncStatus::Started {
                return operation.GetResults();
            }
            let child_exited = match child {
                Some(child) => !child.wait(0)?,
                None => false,
            };
            if child_exited || window.is_some_and(|window| !window.pump()) {
                operation.Cancel()?;
                return Err(cancelled());
            }
            if valid_until.is_some_and(|expiry| now().is_ok_and(|current| current >= expiry)) {
                operation.Cancel()?;
                return Err(Error::from_hresult(HRESULT::from_win32(1460)));
            }
            // SAFETY: Monotonic clock has no preconditions.
            if unsafe { GetTickCount64() }.saturating_sub(started) >= 120_000 {
                operation.Cancel()?;
                return Err(Error::from_hresult(HRESULT::from_win32(
                    windows_sys::Win32::Foundation::ERROR_TIMEOUT,
                )));
            }
            // SAFETY: Sleeps only this helper's main thread.
            unsafe { Sleep(25) };
        }
    })();
    // Close only completed operations; cancellation may still be completing.
    if operation.Status()? != AsyncStatus::Started {
        operation.Close()?;
    }
    drop(operation);
    result
}

impl Broker {
    pub fn new(client: &str) -> Result<Self> {
        Self::for_scope(client, h!("https://graph.microsoft.com/.default"))
    }

    #[cfg(any(feature = "workiq-probe", feature = "files-workiq-auth"))]
    pub(super) fn workiq(client: &str) -> Result<Self> {
        Self::for_resource(client, h!("api://workiq.svc.cloud.microsoft"))
    }

    fn for_resource(client: &str, resource: &HSTRING) -> Result<Self> {
        Self::new_request(client, &HSTRING::new(), Some(resource))
    }

    fn for_scope(client: &str, scope: &HSTRING) -> Result<Self> {
        Self::new_request(client, scope, None)
    }

    fn new_request(client: &str, scope: &HSTRING, resource: Option<&HSTRING>) -> Result<Self> {
        // SAFETY: Initializes this main thread before any WinRT object is created.
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }?;
        let apartment = Apartment;
        let provider = wait(
            WebAuthenticationCoreManager::FindAccountProviderWithAuthorityAsync(
                h!("https://login.windows.net"),
                h!("organizations"),
            )?,
            None,
            None,
            None,
        )?;
        // Ask the AAD broker for MSAL-compatible identity metadata, not Graph proof.
        let request = WebTokenRequest::Create(&provider, scope, &HSTRING::from(client))?;
        if let Some(resource) = resource {
            request.Properties()?.Insert(h!("resource"), resource)?;
        }
        request.Properties()?.Insert(h!("wam_compat"), h!("2.0"))?;
        Ok(Self {
            request,
            account: None,
            owner: None,
            sso_prompt: false,
            _apartment: apartment,
        })
    }

    /// Permit one native WAM window if Windows asks to permit SSO. Used only
    /// for the first Work IQ token of a desktop launch, never for `--check`
    /// or renewals.
    #[cfg(any(feature = "workiq-probe", feature = "files-workiq-auth"))]
    pub(super) fn allow_sso_permission(&mut self, client: &str) {
        // A client override never gets the permission window.
        self.sso_prompt = client == super::WORKIQ_CLIENT_ID;
    }

    fn silent(
        &self,
        child: Option<&process::Child>,
        valid_until: Option<u64>,
    ) -> Result<WebTokenRequestResult> {
        let operation = if let Some(account) = &self.account {
            WebAuthenticationCoreManager::GetTokenSilentlyWithWebAccountAsync(
                &self.request,
                account,
            )?
        } else {
            WebAuthenticationCoreManager::GetTokenSilentlyAsync(&self.request)?
        };
        wait(operation, child, None, valid_until)
    }

    fn acquire_result(
        &mut self,
        interactive: bool,
        child: Option<&process::Child>,
        valid_until: Option<u64>,
    ) -> AuthResult<WebTokenRequestResult> {
        let mut step = "silent-request";
        super::diagnostics::trace(Stage::WamAcquire, step);
        (|| {
            let mut result = self.silent(child, valid_until)?;
            #[cfg(any(feature = "workiq-probe", feature = "files-workiq-auth"))]
            if core::mem::take(&mut self.sso_prompt) {
                let status = result.ResponseStatus()?;
                if status != WebTokenRequestStatus::Success {
                    let error = result.ResponseError()?;
                    if sso::permission_required(status, error.ErrorCode()?, &error.ErrorMessage()?)
                    {
                        step = "sso-permission";
                        super::diagnostics::trace(Stage::WamAcquire, step);
                        let prompted = sso::request_permission(self, child, valid_until)?;
                        if prompted.ResponseStatus()? == WebTokenRequestStatus::UserCancel {
                            return Err(cancelled());
                        }
                        result = self.silent(child, valid_until)?;
                    }
                }
            }
            step = "response-status";
            if result.ResponseStatus()? == WebTokenRequestStatus::UserInteractionRequired
                && interactive
            {
                step = "interactive-request";
                let window = process::Window::new()?;
                let interop = windows::core::factory::<
                    WebAuthenticationCoreManager,
                    IWebAuthenticationCoreManagerInterop,
                >()?;
                // SAFETY: The live owner window outlives the async request and stays pumped.
                let operation: IAsyncOperation<WebTokenRequestResult> = unsafe {
                    if let Some(account) = &self.account {
                        interop.RequestTokenWithWebAccountForWindowAsync(
                            HWND(window.raw()),
                            &self.request,
                            account,
                        )?
                    } else {
                        interop.RequestTokenForWindowAsync(HWND(window.raw()), &self.request)?
                    }
                };
                result = wait(operation, child, Some(&window), valid_until)?;
            }
            let status = result.ResponseStatus()?;
            step = if status == WebTokenRequestStatus::UserInteractionRequired {
                "interaction-required"
            } else if status == WebTokenRequestStatus::ProviderError {
                "provider-error"
            } else if status == WebTokenRequestStatus::UserCancel {
                "user-cancelled"
            } else {
                "response-status"
            };
            if status == WebTokenRequestStatus::UserCancel {
                return Err(cancelled());
            }
            if status == WebTokenRequestStatus::ProviderError {
                let code = result.ResponseError()?.ErrorCode()?;
                if code != 0 {
                    return Err(Error::from_hresult(HRESULT(i32::from_ne_bytes(
                        code.to_ne_bytes(),
                    ))));
                }
            }
            if status != WebTokenRequestStatus::Success {
                return Err(invalid());
            }
            Ok(result)
        })()
        .map_err(|error| Failure::at(Stage::WamAcquire, error).step(step))
    }

    pub fn acquire(
        &mut self,
        interactive: bool,
        child: Option<&process::Child>,
        valid_until: Option<u64>,
    ) -> AuthResult<Credential> {
        let mut stale = false;
        let result = self.acquire_once(interactive, child, valid_until, &mut stale);
        if result.is_ok() || !stale {
            return result;
        }
        // WAM can return a cached ID token past its expiry. Ask once for a fresh
        // response; the same identity checks apply to it.
        super::diagnostics::trace(Stage::WamAcquire, "force-refresh");
        let properties = self
            .request
            .Properties()
            .map_err(|error| Failure::at(Stage::WamAcquire, error).step("force-refresh"))?;
        properties
            .Insert(h!("forcerefresh"), h!("true"))
            .map_err(|error| Failure::at(Stage::WamAcquire, error).step("force-refresh"))?;
        let result = self.acquire_once(interactive, child, valid_until, &mut stale);
        let _ = properties.Remove(h!("forcerefresh"));
        result
    }

    fn acquire_once(
        &mut self,
        interactive: bool,
        child: Option<&process::Child>,
        valid_until: Option<u64>,
        stale: &mut bool,
    ) -> AuthResult<Credential> {
        let result = self.acquire_result(interactive, child, valid_until)?;
        self.credential(&result, stale)
    }

    fn credential(
        &mut self,
        result: &WebTokenRequestResult,
        stale: &mut bool,
    ) -> AuthResult<Credential> {
        let mut step = "response-count";
        super::diagnostics::trace(Stage::WamResponse, step);
        let (account, expires, token, owner) = (|| {
            if result.ResponseData()?.Size()? != 1 {
                return Err(invalid());
            }
            let response = result.ResponseData()?.GetAt(0)?;
            step = "expiry-property";
            let raw_expiry = response
                .Properties()?
                .Lookup(h!("TokenExpiresOn"))?
                .to_string();
            step = "expiry-format";
            let expires = windows_expiry(&raw_expiry).map_err(|_| invalid())?;
            step = "expiry-validity";
            if expires <= now()?.saturating_add(30) {
                *stale = true;
                return Err(invalid());
            }
            step = "account-properties";
            let account = response.WebAccount()?;
            if account.Id()?.is_empty() || account.WebAccountProvider()?.Id()?.is_empty() {
                return Err(invalid());
            }
            step = "account-continuity";
            if let Some(previous) = &self.account {
                if previous.Id()? != account.Id()? {
                    return Err(invalid());
                }
                step = "account-provider-continuity";
                if previous.WebAccountProvider()?.Id()? != account.WebAccountProvider()?.Id()? {
                    return Err(invalid());
                }
            }
            step = "token-read";
            let raw = response.Token()?;
            step = "token-size";
            if raw.len() > companion::token::MAX_TOKEN_BYTES {
                return Err(invalid());
            }
            step = "token-encoding";
            let mut bytes = Secret(alloc::vec::Vec::with_capacity(raw.len()));
            for unit in raw.iter() {
                bytes.0.push(u8::try_from(*unit).map_err(|_| invalid())?);
            }
            step = "token-format";
            let token = AccessToken::new(core::mem::take(&mut bytes.0)).map_err(|_| invalid())?;
            step = "tenant-property";
            let tenant = response.Properties()?.Lookup(h!("tid"))?.to_string();
            step = "identity-property";
            let identity = response.Properties()?.Lookup(h!("wamcompat_id_token"))?;
            if identity.len() > companion::token::MAX_TOKEN_BYTES {
                return Err(invalid());
            }
            let mut identity_bytes = Secret(alloc::vec::Vec::with_capacity(identity.len()));
            for unit in identity.iter() {
                identity_bytes
                    .0
                    .push(u8::try_from(*unit).map_err(|_| invalid())?);
            }
            step = "broker-identity";
            super::diagnostics::trace(Stage::WamResponse, step);
            let (owner, identity_expires) = match broker_identity(
                &identity_bytes,
                &self.request.ClientId()?.to_string(),
                &tenant,
                now()?,
            ) {
                Ok(identity) => identity,
                Err(companion::auth::Error::Expired) => {
                    *stale = true;
                    return Err(invalid());
                }
                Err(_) => return Err(invalid()),
            };
            step = "identity-expiry";
            let expires = expires.min(identity_expires);
            if expires <= now()?.saturating_add(30) {
                *stale = true;
                return Err(invalid());
            }
            Ok((account, expires, token, owner))
        })()
        .map_err(|error| Failure::at(Stage::WamResponse, error).step(step))?;
        if self.owner.is_some_and(|previous| previous != owner) || expires <= now()? {
            return Err(Failure::at(Stage::Identity, invalid()).step("owner-continuity"));
        }
        self.account = Some(account);
        self.owner = Some(owner);
        Ok(Credential {
            token,
            expires,
            owner,
        })
    }
}
