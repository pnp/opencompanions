#![forbid(unsafe_code)]

use alloc::string::String;

/// Characters that can reorder or hide displayed text (AGENTS.md section
/// 3a): controls, bidirectional embeddings, overrides, isolates and marks
/// (U+202A-U+202E, U+2066-U+2069, U+200E, U+200F, U+061C), and zero-width
/// characters (U+200B-U+200D, U+FEFF).
#[must_use]
pub fn is_display_control(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{061c}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
                | '\u{feff}'
        )
}

/// Neutralizes untrusted text before display: line breaks and tabs become
/// spaces, and every other `is_display_control` character becomes a visible
/// U+FFFD, so a spoof such as `invoice<U+202E>fdp.exe` shows as
/// `invoice\u{fffd}fdp.exe` instead of reading as `invoiceexe.pdf`. Text is
/// replaced, not stripped, so a hidden character is never silently dropped.
#[inline(never)]
#[must_use]
pub fn neutralize(value: &str) -> String {
    value
        .chars()
        .map(|character| match character {
            '\t' | '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' => ' ',
            _ if is_display_control(character) => '\u{fffd}',
            _ => character,
        })
        .collect()
}

/// Appends an unsigned decimal number with a minimum number of digits.
pub fn push_decimal(output: &mut String, mut value: usize, min_digits: usize) {
    let mut digits = [0_u8; 20];
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b"0123456789"[value % 10];
        value /= 10;
        if value == 0 {
            break;
        }
    }
    for _ in digits.len() - start..min_digits {
        output.push('0');
    }
    for digit in &digits[start..] {
        output.push(char::from(*digit));
    }
}

/// `parts` with `separator` between them: the text of `[S]::join`, without
/// the library's generic copy routine (about 0.8 KB per binary).
#[must_use]
pub fn join<S: AsRef<str>>(parts: &[S], separator: &str) -> String {
    let mut text = String::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            text.push_str(separator);
        }
        text.push_str(part.as_ref());
    }
    text
}

/// `parts` one after another: the text of `[&str]::concat`.
#[must_use]
pub fn concat(parts: &[&str]) -> String {
    join(parts, "")
}
