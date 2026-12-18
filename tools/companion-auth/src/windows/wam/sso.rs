//! Windows SSO permission for the Work IQ resource.

use super::{
    Broker, HWND, IAsyncOperation, IWebAuthenticationCoreManagerInterop, Result,
    WebAuthenticationCoreManager, WebTokenRequest, WebTokenRequestResult, WebTokenRequestStatus, h,
    process, wait,
};

/// True only for the exact Windows SSO permission error: native `0xCAA2000C`
/// with a bounded `AADSTS9002341` marker.
pub(super) fn permission_required(
    status: WebTokenRequestStatus,
    code: u32,
    message: &[u16],
) -> bool {
    if !matches!(
        status,
        WebTokenRequestStatus::UserInteractionRequired | WebTokenRequestStatus::ProviderError
    ) || code != 0xCAA2_000C
        || message.len() > 4096
    {
        return false;
    }
    let marker = b"AADSTS9002341";
    message
        .windows(marker.len())
        .enumerate()
        .any(|(index, text)| {
            text.iter()
                .copied()
                .eq(marker.iter().map(|byte| u16::from(*byte)))
                && (index == 0
                    || !u8::try_from(message[index - 1])
                        .is_ok_and(|byte| byte.is_ascii_alphanumeric()))
                && message
                    .get(index + marker.len())
                    .is_none_or(|unit| *unit == u16::from(b':') || *unit == u16::from(b' '))
        })
}

/// Opens one native WAM window for the broker's own client and account.
pub(super) fn request_permission(
    broker: &Broker,
    child: Option<&process::Child>,
    valid_until: Option<u64>,
) -> Result<WebTokenRequestResult> {
    // The window request needs an explicit scope; the silent resource-only form
    // is rejected there with a missing-scope error.
    let request = WebTokenRequest::Create(
        &broker.request.WebAccountProvider()?,
        h!("api://workiq.svc.cloud.microsoft/WorkIQAgent.Ask"),
        &broker.request.ClientId()?,
    )?;
    request.Properties()?.Insert(h!("wam_compat"), h!("2.0"))?;
    let window = process::Window::new()?;
    let interop = windows::core::factory::<
        WebAuthenticationCoreManager,
        IWebAuthenticationCoreManagerInterop,
    >()?;
    // SAFETY: This thread owns the live window and pumps it until completion.
    let operation: IAsyncOperation<WebTokenRequestResult> = unsafe {
        if let Some(account) = &broker.account {
            interop.RequestTokenWithWebAccountForWindowAsync(
                HWND(window.raw()),
                &request,
                account,
            )?
        } else {
            interop.RequestTokenForWindowAsync(HWND(window.raw()), &request)?
        }
    };
    wait(operation, child, Some(&window), valid_until)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn message(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn permission_requires_exact_broker_and_aadsts_errors() {
        for status in [
            WebTokenRequestStatus::UserInteractionRequired,
            WebTokenRequestStatus::ProviderError,
        ] {
            assert!(permission_required(
                status,
                0xCAA2_000C,
                &message("Error: AADSTS9002341: User is required to permit SSO.")
            ));
            for text in [
                "",
                "User is required to permit SSO.",
                "AADSTS65001: consent required",
                "AADSTS90023410: another error",
                "XAADSTS9002341: another marker",
                "AADSTS9002341suffix",
            ] {
                assert!(!permission_required(status, 0xCAA2_000C, &message(text)));
            }
            for code in [0, 0x8007_000D, 0x8007_0005] {
                assert!(!permission_required(
                    status,
                    code,
                    &message("AADSTS9002341: permission")
                ));
            }
        }
    }

    #[test]
    fn success_cancel_and_account_errors_never_enable_ui() {
        for status in [
            WebTokenRequestStatus::Success,
            WebTokenRequestStatus::UserCancel,
            WebTokenRequestStatus::AccountSwitch,
            WebTokenRequestStatus::AccountProviderNotAvailable,
        ] {
            assert!(!permission_required(
                status,
                0xCAA2_000C,
                &message("AADSTS9002341: permission")
            ));
        }
    }

    #[test]
    fn oversized_native_error_fails_closed() {
        let mut text = message("AADSTS9002341: ");
        text.resize(4097, u16::from(b' '));
        assert!(!permission_required(
            WebTokenRequestStatus::UserInteractionRequired,
            0xCAA2_000C,
            &text
        ));
    }
}
