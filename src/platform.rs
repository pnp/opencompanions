#![forbid(unsafe_code)]

#[must_use]
pub const fn supports_mica(major: u32, build: u32) -> bool {
    major > 10 || (major == 10 && build >= 22_621)
}

#[cfg(test)]
mod tests {
    use super::supports_mica;

    #[test]
    fn mica_starts_at_windows_11_22h2_and_accepts_future_versions() {
        assert!(!supports_mica(10, 22_000));
        assert!(!supports_mica(10, 22_620));
        assert!(supports_mica(10, 22_621));
        assert!(supports_mica(10, 26_100));
        assert!(supports_mica(11, 0));
        assert!(!supports_mica(6, 99_999));
    }
}
