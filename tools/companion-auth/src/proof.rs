use companion::json::{Reader, Seen};

pub(crate) const BUDGET_MS: u64 = 30_000;

pub(crate) fn throttle_reason(value: Option<&str>) -> Option<&'static str> {
    match value? {
        "CPULimitExceeded" => Some("CPULimitExceeded"),
        "WriteLimitExceeded" => Some("WriteLimitExceeded"),
        "ResourceUnitLimitExceeded" => Some("ResourceUnitLimitExceeded"),
        _ => None,
    }
}

pub(crate) fn retry_after(
    current: u64,
    header: Option<&str>,
    server_date: Option<&str>,
) -> Option<u64> {
    let header = header?;
    let current = i64::try_from(current)
        .ok()
        .and_then(companion::calendar::DateTime::from_seconds);
    Some(current.map_or(u64::MAX, |current| {
        companion::graph::retry_after_seconds_with_server_date(current, Some(header), server_date)
    }))
}

pub(crate) struct Retry {
    attempts: u8,
}

impl Retry {
    pub(crate) fn new() -> Self {
        Self { attempts: 1 }
    }

    pub(crate) fn delay(
        &mut self,
        status: u32,
        retry_after: Option<u64>,
        elapsed_ms: u64,
        validity_ms: u64,
    ) -> Option<u32> {
        if !matches!(status, 429 | 503) || self.attempts >= 3 {
            return None;
        }
        let fallback = 1_u64 << (self.attempts - 1);
        let delay = retry_after.unwrap_or(fallback).max(1).checked_mul(1000)?;
        let remaining = BUDGET_MS.saturating_sub(elapsed_ms).min(validity_ms);
        if delay >= remaining {
            return None;
        }
        self.attempts += 1;
        u32::try_from(delay).ok()
    }
}

pub(crate) fn service_code(body: &[u8]) -> Option<&'static str> {
    let parse = || {
        let mut reader = Reader::new(body)?;
        reader.begin_object()?;
        let mut outer = Seen::default();
        let mut code = None;
        while let Some(key) = reader.member()? {
            if key == "error" {
                outer.mark(0)?;
                reader.begin_object()?;
                let mut inner = Seen::default();
                while let Some(key) = reader.member()? {
                    if key == "code" {
                        inner.mark(0)?;
                        code = match reader.string()?.as_str() {
                            "TooManyRequests" => Some("TooManyRequests"),
                            "throttledRequest" => Some("throttledRequest"),
                            "activityLimitReached" => Some("activityLimitReached"),
                            "ApplicationThrottled" => Some("ApplicationThrottled"),
                            "UnknownError" => Some("UnknownError"),
                            "InvalidAuthenticationToken" => Some("InvalidAuthenticationToken"),
                            "Authorization_RequestDenied" => Some("Authorization_RequestDenied"),
                            "ErrorAccessDenied" => Some("ErrorAccessDenied"),
                            "AccessDenied" => Some("AccessDenied"),
                            _ => None,
                        };
                    } else {
                        reader.skip()?;
                    }
                }
            } else {
                reader.skip()?;
            }
        }
        reader.finish()?;
        Ok::<_, companion::json::Error>(code)
    };
    (body.len() <= 4096).then(parse)?.ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_diagnostics_allow_only_known_codes_not_messages_or_identities() {
        assert_eq!(
            service_code(
                br#"{"error":{"code":"TooManyRequests","message":"synthetic private detail"}}"#
            ),
            Some("TooManyRequests")
        );
        assert_eq!(
            service_code(br#"{"error":{"code":"synthetic.private.detail"}}"#),
            None
        );
        assert_eq!(
            throttle_reason(Some("CPULimitExceeded")),
            Some("CPULimitExceeded")
        );
        assert_eq!(throttle_reason(Some("synthetic private detail")), None);
        assert_eq!(
            service_code(br#"{"error":{"code":"TooManyRequests","code":"AccessDenied"}}"#),
            None
        );
        assert_eq!(
            service_code(br#"{"error":{"code":"TooManyRequests"}} trailing"#),
            None
        );
    }

    #[test]
    fn throttled_proof_can_recover_but_repeated_throttling_is_bounded() {
        let mut retry = Retry::new();
        assert_eq!(retry.delay(429, Some(21), 200, 60_000), Some(21_000));
        assert_eq!(retry.delay(429, Some(2), 21_400, 38_000), Some(2000));
        assert_eq!(retry.delay(429, Some(1), 23_600, 36_000), None);
        for status in [200, 400, 401, 403, 404] {
            assert_eq!(Retry::new().delay(status, Some(1), 0, 60_000), None);
        }
    }

    #[test]
    fn waits_never_cross_the_proof_budget_or_credential_validity() {
        for (elapsed, validity, delay) in [
            (29_000, 60_000, 1),
            (30_000, 60_000, 0),
            (0, 21_000, 21),
            (0, 0, 1),
            (0, 60_000, 300),
            (0, 60_000, u64::MAX),
        ] {
            assert_eq!(
                Retry::new().delay(429, Some(delay), elapsed, validity),
                None
            );
        }
    }

    #[test]
    fn absent_retry_guidance_backs_off_and_zero_does_not_spin() {
        let mut retry = Retry::new();
        assert_eq!(retry.delay(503, None, 100, 60_000), Some(1000));
        assert_eq!(retry.delay(503, None, 1200, 58_000), Some(2000));
        assert_eq!(Retry::new().delay(429, Some(0), 0, 60_000), Some(1000));
    }

    #[test]
    fn retry_headers_use_shared_date_parsing_without_shortening_long_delays() {
        let current = 1_700_000_000;
        assert_eq!(retry_after(current, Some("21"), None), Some(21));
        assert_eq!(retry_after(current, None, None), None);
        assert_eq!(retry_after(current, Some("invalid"), None), Some(1));
        assert_eq!(
            retry_after(current, Some("Tue, 14 Nov 2023 22:13:25 GMT"), None),
            Some(5)
        );
        assert_eq!(
            retry_after(
                current,
                Some("Tue, 14 Nov 2023 22:13:25 GMT"),
                Some("Tue, 14 Nov 2023 22:13:10 GMT"),
            ),
            Some(15)
        );
        assert_eq!(
            retry_after(current, Some("Tue, 14 Nov 2023 22:13:10 GMT"), None),
            Some(0)
        );
        assert_eq!(
            retry_after(current, Some("999999999999999999999999"), None),
            Some(u64::MAX)
        );
        assert_eq!(retry_after(u64::MAX, Some("21"), None), Some(u64::MAX));
    }
}
