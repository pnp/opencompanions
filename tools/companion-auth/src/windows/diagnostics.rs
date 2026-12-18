use core::fmt;
use windows::core::{Error, HRESULT};

pub(super) fn trace(stage: Stage, step: &'static str) {
    #[cfg(feature = "diagnostic-tool")]
    {
        use core::sync::atomic::{AtomicU64, Ordering};
        static START: AtomicU64 = AtomicU64::new(0);
        // SAFETY: Monotonic system clock, no input pointers.
        let current = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
        let previous = START
            .compare_exchange(0, current.max(1), Ordering::Relaxed, Ordering::Relaxed)
            .unwrap_or_else(|value| value);
        let elapsed = if previous == 0 {
            0
        } else {
            current.saturating_sub(previous)
        };
        let message = alloc::format!(
            "Native auth checkpoint: stage={} step={step} elapsed_ms={elapsed}\n",
            stage.name(),
        );
        let _ = super::process::diagnostic(message.as_bytes());
    }
    #[cfg(not(feature = "diagnostic-tool"))]
    let _ = (stage, step);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Configuration,
    Notification,
    WamProvider,
    WamAcquire,
    WamResponse,
    GraphTransport,
    GraphHttp,
    Identity,
    Lifecycle,
    #[cfg(feature = "workiq-probe")]
    WorkIqTransport,
    #[cfg(feature = "workiq-probe")]
    WorkIqHttp,
}

impl Stage {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Configuration => "configuration",
            Self::Notification => "ask-notification",
            Self::WamProvider => "wam-provider",
            Self::WamAcquire => "wam-acquire",
            Self::WamResponse => "wam-response",
            Self::GraphTransport => "graph-transport",
            Self::GraphHttp => "graph-http",
            Self::Identity => "identity-validation",
            Self::Lifecycle => "session-lifecycle",
            #[cfg(feature = "workiq-probe")]
            Self::WorkIqTransport => "workiq-transport",
            #[cfg(feature = "workiq-probe")]
            Self::WorkIqHttp => "workiq-http",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Failure {
    pub(super) stage: Stage,
    pub(super) step: Option<&'static str>,
    code: HRESULT,
    pub(super) status: Option<u32>,
    pub(super) retry_after: Option<u64>,
    pub(super) service_code: Option<&'static str>,
    pub(super) throttle_reason: Option<&'static str>,
    lapsed: bool,
}

impl Failure {
    #[cfg(feature = "workiq-probe")]
    pub(super) fn workiq_http(status: u32) -> Self {
        let mut failure = Self::at(Stage::WorkIqHttp, super::invalid());
        failure.status = Some(status);
        failure
    }

    pub(super) fn at(stage: Stage, error: Error) -> Self {
        let code = error.code();
        drop(error);
        Self {
            stage,
            step: None,
            code,
            status: None,
            retry_after: None,
            service_code: None,
            throttle_reason: None,
            lapsed: false,
        }
    }

    /// Lifecycle failure with a step that identifies the failed operation.
    pub(super) fn lifecycle(step: &'static str) -> impl FnOnce(Error) -> Self + Copy {
        move |error| Self::at(Stage::Lifecycle, error).step(step)
    }

    /// Marks a failure that ended recovery of a lease that expired while suspended.
    pub(super) fn lapsed(mut self, lapsed: bool) -> Self {
        self.lapsed = lapsed;
        self
    }

    #[cfg(test)]
    pub(super) fn http(status: u32, retry_after: Option<u64>) -> Self {
        Self {
            stage: Stage::GraphHttp,
            step: None,
            code: HRESULT(i32::from_ne_bytes((0x8019_0000 | status).to_ne_bytes())),
            status: Some(status),
            retry_after,
            service_code: None,
            throttle_reason: None,
            lapsed: false,
        }
    }

    pub fn code(self) -> HRESULT {
        self.code
    }

    pub(super) fn step(mut self, step: &'static str) -> Self {
        self.step = Some(step);
        self
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::at(Stage::Lifecycle, error)
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "{} failed: stage={} hresult=0x{:08X}",
            if self.stage == Stage::Notification {
                "Ask notification"
            } else {
                "Native authentication"
            },
            self.stage.name(),
            self.code.0
        )?;
        if let Some(step) = self.step {
            write!(out, " step={step}")?;
        }
        if let Some(status) = self.status {
            write!(out, " http_status={status}")?;
        }
        if let Some(seconds) = self.retry_after {
            write!(out, " retry_after_seconds={seconds}")?;
        }
        if let Some(code) = self.service_code {
            write!(out, " service_code={code}")?;
        }
        if let Some(reason) = self.throttle_reason {
            write!(out, " throttle_reason={reason}")?;
        }
        let advice = match self.stage {
            _ if self.lapsed => {
                "The sign-in session expired while Windows was asleep or the app was \
                 suspended, and silent renewal did not succeed. Open the companion again. \
                 If sign-in still fails, check the work account in Windows Settings. "
            }
            Stage::Notification => {
                "Windows could not complete the Ask notification operation. No Work IQ question was sent. "
            }
            Stage::Configuration => {
                "Check the command and client-ID override. --check requires an explicit \
                 OPENCOMPANION_AUTH_CLIENT_ID; normal desktop launches use the built-in default. "
            }
            Stage::WamProvider | Stage::WamAcquire => {
                "Windows broker sign-in failed. An explicit interactive sign-in may be required. "
            }
            Stage::WamResponse => "Windows returned an unusable account or token response. ",
            Stage::GraphHttp if self.status == Some(429) => {
                "Graph account verification was throttled. Wait before trying again. "
            }
            Stage::GraphHttp => "Graph account verification failed. Check service access. ",
            Stage::GraphTransport => "The Graph account verification request could not complete. ",
            Stage::Identity => "Account ownership or credential validity could not be verified. ",
            Stage::Lifecycle => "The companion session could not start or continue safely. ",
            #[cfg(feature = "workiq-probe")]
            Stage::WorkIqTransport => {
                "The Work IQ request did not complete. It was not automatically replayed. "
            }
            #[cfg(feature = "workiq-probe")]
            Stage::WorkIqHttp => {
                "Work IQ rejected the request. Check service access and tenant enablement. "
            }
        };
        writeln!(out, ". {advice}No fallback was used.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn notification_errors_name_the_native_step_without_authentication_advice() {
        let text = Failure::at(
            Stage::Notification,
            Error::from_hresult(HRESULT::from_win32(1168)),
        )
        .step("settings-after-show")
        .to_string();
        assert!(
            text.starts_with("Ask notification failed: stage=ask-notification hresult=0x80070490")
        );
        assert!(text.contains("step=settings-after-show"));
        assert!(!text.contains("--check"));
        assert!(!text.contains("client-ID"));
        assert!(!text.contains("Native authentication"));
    }

    #[test]
    fn same_hresult_preserves_different_failure_stages() {
        let error = || Error::from_hresult(HRESULT::from_win32(13));
        let config = Failure::at(Stage::Configuration, error()).to_string();
        let response = Failure::at(Stage::WamResponse, error()).to_string();
        assert!(config.contains("stage=configuration"));
        assert!(config.contains("--check requires"));
        assert!(response.contains("stage=wam-response"));
        assert!(!response.contains("OPENCOMPANION"));
        let expiry = Failure::at(Stage::WamResponse, error())
            .step("expiry-format")
            .to_string();
        assert!(expiry.contains("stage=wam-response"));
        assert!(expiry.contains("step=expiry-format"));
    }

    #[test]
    fn lifecycle_failures_name_their_step_and_sleep_recovery_advice() {
        let error = || Error::from_hresult(HRESULT::from_win32(13));
        let panic = Failure::lifecycle("panic")(error()).to_string();
        assert!(panic.contains("stage=session-lifecycle hresult=0x8007000D step=panic"));
        assert!(!panic.contains("asleep"));
        let lapsed = Failure::at(Stage::WamAcquire, error())
            .step("interaction-required")
            .lapsed(true)
            .to_string();
        assert!(lapsed.contains("stage=wam-acquire hresult=0x8007000D step=interaction-required"));
        assert!(lapsed.contains("expired while Windows was asleep"));
        assert!(lapsed.contains("Open the companion again"));
        assert!(!lapsed.contains("broker sign-in failed"));
    }

    #[test]
    fn graph_throttle_reports_only_safe_metadata_and_relevant_advice() {
        let message = Failure::http(429, Some(60)).to_string();
        assert!(message.contains("stage=graph-http hresult=0x801901AD"));
        assert!(message.contains("http_status=429 retry_after_seconds=60"));
        assert!(message.contains("throttled"));
        assert!(!message.contains("OPENCOMPANION"));
        assert!(!message.contains("interactive"));
    }
}
