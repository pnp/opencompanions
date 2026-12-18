pub(crate) const MAX_CONTEXT_BYTES: usize = 8192;

pub(crate) fn from_context(buffer: &[u8], reported_size: i32) -> Option<u32> {
    let size = usize::try_from(reported_size).ok()?;
    if buffer.len() > MAX_CONTEXT_BYTES || size == 0 {
        return None;
    }
    let context = buffer.get(..size)?.strip_suffix(&[0])?;
    if context.contains(&0) {
        return None;
    }
    for (offset, candidate) in context.windows(6).enumerate() {
        if candidate != b"AADSTS" || offset > 0 && !boundary(context[offset - 1]) {
            continue;
        }
        let digits = &context[offset + 6..];
        let length = digits
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if !(5..=9).contains(&length) || digits.get(length).is_some_and(|byte| !boundary(*byte)) {
            continue;
        }
        let code = digits[..length]
            .iter()
            .fold(0_u32, |code, byte| code * 10 + u32::from(byte - b'0'));
        if code >= 10_000 {
            return Some(code);
        }
    }
    None
}

fn boundary(byte: u8) -> bool {
    byte.is_ascii() && !byte.is_ascii_alphanumeric() && byte != b'_'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(context: &[u8]) -> Option<u32> {
        from_context(context, i32::try_from(context.len()).unwrap())
    }

    #[test]
    fn returns_only_the_numeric_code_from_synthetic_private_context() {
        assert_eq!(
            parse(b"token=SYNTHETIC-SECRET; user=person@example.invalid; AADSTS65002: denied\0"),
            Some(65002)
        );
        for (context, expected) in [
            (&b"AADSTS10000\0"[..], 10_000),
            (&b"(AADSTS999999999)\0"[..], 999_999_999),
            (&b"invalid AADSTS1234; valid AADSTS65002\0"[..], 65002),
        ] {
            assert_eq!(parse(context), Some(expected));
        }
    }

    #[test]
    fn rejects_nonstandalone_malformed_or_unbounded_codes() {
        for context in [
            &b"broker=-51410\0"[..],
            b"aadsts65002\0",
            b"AADSTS6500\0",
            b"AADSTS00001\0",
            b"AADSTS1234567890\0",
            b"AADSTS-65002\0",
            b"AADSTS 65002\0",
            b"xAADSTS65002\0",
            b"_AADSTS65002\0",
            b"AADSTS65002x\0",
            b"AADSTS65002_\0",
            b"\xc3\xa9AADSTS65002\0",
            b"AADSTS65002\xc3\xa9\0",
        ] {
            assert_eq!(parse(context), None);
        }
    }

    #[test]
    fn rejects_invalid_lengths_and_missing_or_embedded_terminators() {
        let context = b"AADSTS65002\0";
        for size in [-1, 0, 1, 11, 13, i32::MAX] {
            assert_eq!(from_context(context, size), None);
        }
        assert_eq!(parse(b"AADSTS65002"), None);
        assert_eq!(parse(b"ignored\0AADSTS65002\0"), None);
        assert_eq!(parse(b"\0"), None);
    }

    #[test]
    fn ignores_oversized_context_and_bytes_outside_reported_size() {
        let mut context = vec![b' '; MAX_CONTEXT_BYTES];
        context[..11].copy_from_slice(b"AADSTS65002");
        context[MAX_CONTEXT_BYTES - 1] = 0;
        assert_eq!(parse(&context), Some(65002));
        context.push(0);
        assert_eq!(parse(&context), None);
        assert_eq!(from_context(b"safe\0AADSTS65002\0", 5), None);
    }
}
