#![allow(unsafe_code)]
//! Locale-aware text operations (AGENTS.md section 3a): NFC normalization,
//! case-insensitive matching and sorting through the Windows NLS functions,
//! and initials. No hand-written case tables.

use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::ptr;
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, GetLastError};
use windows_sys::Win32::Globalization::{
    C3_ALPHA, C3_NONSPACING, CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN, CT_CTYPE3,
    CompareStringEx, FIND_FROMSTART, FIND_STARTSWITH, FindNLSStringEx, GetStringTypeW,
    LCMAP_LINGUISTIC_CASING, LCMAP_UPPERCASE, LCMapStringEx, LINGUISTIC_IGNORECASE,
    NORM_LINGUISTIC_CASING, NormalizationC, NormalizeString, SORT_DIGITSASNUMBERS,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Error;

/// Replaces unpaired UTF-16 surrogates (possible in edit-control text) with
/// U+FFFD, so the text is valid UTF-16.
pub(super) fn replace_unpaired_surrogates(text: &mut [u16]) {
    let mut index = 0;
    while index < text.len() {
        let unit = text[index];
        if (0xd800..=0xdbff).contains(&unit)
            && text
                .get(index + 1)
                .is_some_and(|next| (0xdc00..=0xdfff).contains(next))
        {
            index += 2;
            continue;
        }
        if (0xd800..=0xdfff).contains(&unit) {
            text[index] = 0xfffd;
        }
        index += 1;
    }
}

/// Ignore case with the locale's linguistic casing, so Turkish dotless I
/// and dotted i stay distinct letters. Accents are not ignored.
const CASE: u32 = LINGUISTIC_IGNORECASE | NORM_LINGUISTIC_CASING;

fn length(text: &[u16]) -> Result<i32, Error> {
    i32::try_from(text.len()).map_err(|_| Error)
}

/// The NFC form of UTF-16 text.
pub(super) fn normalize(text: &[u16]) -> Result<Vec<u16>, Error> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let source = length(text)?;
    // SAFETY: Asks for the estimated length; the source has its length.
    let mut estimate =
        unsafe { NormalizeString(NormalizationC, text.as_ptr(), source, ptr::null_mut(), 0) };
    for _ in 0..4 {
        let capacity = usize::try_from(estimate).map_err(|_| Error)?;
        let mut output = alloc::vec![0_u16; capacity];
        // SAFETY: `output` holds `capacity` writable units.
        let written = unsafe {
            NormalizeString(
                NormalizationC,
                text.as_ptr(),
                source,
                output.as_mut_ptr(),
                estimate,
            )
        };
        if written > 0 {
            output.truncate(usize::try_from(written).map_err(|_| Error)?);
            return Ok(output);
        }
        // SAFETY: GetLastError reads the immediately preceding failure.
        if written == 0 || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
            return Err(Error);
        }
        // A negative result is the new estimate.
        estimate = written.checked_neg().ok_or(Error)?;
    }
    Err(Error)
}

/// Converts with `MultiByteToWideChar` at the boundary, then normalizes.
fn wide(text: &str) -> Result<Vec<u16>, Error> {
    let mut units = Vec::new();
    if !crate::com::wide_into(text, &mut units) {
        return Err(Error);
    }
    normalize(&units)
}

/// The golden render tests' locale name (NUL-terminated), as in `time.rs`
/// (each module also builds alone in some test crates). Null reads the
/// user's locale. Test builds only.
#[cfg(test)]
pub(super) static TEST_LOCALE: core::sync::atomic::AtomicPtr<u16> =
    core::sync::atomic::AtomicPtr::new(ptr::null_mut());

fn user_locale() -> *const u16 {
    #[cfg(test)]
    {
        TEST_LOCALE
            .load(core::sync::atomic::Ordering::Relaxed)
            .cast_const()
    }
    #[cfg(not(test))]
    {
        ptr::null()
    }
}

/// A locale for NLS calls: `None` is the user's locale
/// (`LOCALE_NAME_USER_DEFAULT`, or the golden tests' pinned locale),
/// otherwise a NUL-terminated name.
#[derive(Clone, Debug, Default)]
pub(super) struct Locale(Option<Vec<u16>>);

impl Locale {
    #[allow(dead_code, reason = "Tests and later lists pin a locale")]
    pub(super) fn named(name: &str) -> Self {
        Self(Some(name.encode_utf16().chain(Some(0)).collect()))
    }

    fn as_ptr(&self) -> *const u16 {
        self.0.as_ref().map_or_else(user_locale, Vec::as_ptr)
    }

    /// Whether `query` occurs in `text`, linguistically ignoring case but
    /// not accents, after both are normalized to NFC.
    pub(super) fn contains(&self, text: &str, query: &[u16]) -> Result<bool, Error> {
        let query = normalize(query)?;
        if query.is_empty() {
            return Ok(true);
        }
        let text = wide(text)?;
        if text.is_empty() {
            return Ok(false);
        }
        // SAFETY: Both strings have their explicit UTF-16 lengths and remain
        // live through the call; the locale is null or NUL-terminated; the
        // reserved arguments are null or zero.
        let index = unsafe {
            FindNLSStringEx(
                self.as_ptr(),
                FIND_FROMSTART | CASE,
                text.as_ptr(),
                length(&text)?,
                query.as_ptr(),
                length(&query)?,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                0,
            )
        };
        if index >= 0 {
            return Ok(true);
        }
        // SAFETY: FindNLSStringEx clears last error for an ordinary non-match.
        if unsafe { GetLastError() } == ERROR_SUCCESS {
            Ok(false)
        } else {
            Err(Error)
        }
    }

    /// The UTF-16 ranges in `text` where a word of `query` first occurs,
    /// linguistically ignoring case, for bold query matches. Matching runs
    /// on the displayed text as drawn; a word not found adds nothing.
    #[cfg_attr(test, allow(dead_code, reason = "Some test crates omit the lists"))]
    pub(super) fn marks(&self, text: &[u16], query: &str) -> Vec<(u32, u32)> {
        let mut marks = Vec::new();
        let Ok(text_length) = length(text) else {
            return marks;
        };
        for word in query.split_whitespace() {
            let word: Vec<u16> = word.encode_utf16().collect();
            let (Ok(word_length), false) = (length(&word), text.is_empty()) else {
                continue;
            };
            let mut found = 0_i32;
            // SAFETY: Both strings have their explicit UTF-16 lengths and
            // stay live through the call; the locale is null or
            // NUL-terminated; `found` receives the matched length.
            let index = unsafe {
                FindNLSStringEx(
                    self.as_ptr(),
                    FIND_FROMSTART | CASE,
                    text.as_ptr(),
                    text_length,
                    word.as_ptr(),
                    word_length,
                    &raw mut found,
                    ptr::null(),
                    ptr::null(),
                    0,
                )
            };
            if let (Ok(start), Ok(found)) = (u32::try_from(index), u32::try_from(found)) {
                if found > 0 {
                    marks.push((start, found));
                }
            }
        }
        marks
    }

    /// Whether every word of `query` starts a word of some field, linguistically
    /// ignoring case but not accents, after NFC normalization (People's local
    /// tier: given name, surname, display name, email, job title). A word starts
    /// the text or follows a space or one of `.@-_,;:()/'"+&`. An empty query
    /// matches; text that cannot be converted does not.
    #[cfg_attr(
        not(feature = "people"),
        allow(dead_code, reason = "People's local search")
    )]
    pub(super) fn matches_words(&self, fields: &[&str], query: &str) -> bool {
        let mut words = Vec::new();
        for word in query.split_whitespace() {
            let mut units = Vec::new();
            match crate::com::wide_into(word, &mut units)
                .then(|| normalize(&units))
                .and_then(Result::ok)
            {
                Some(units) => words.push(units),
                None => return false,
            }
        }
        if words.is_empty() {
            return true;
        }
        let fields: Vec<Vec<u16>> = fields.iter().filter_map(|field| wide(field).ok()).collect();
        words.iter().all(|word| {
            fields
                .iter()
                .any(|field| self.starts_a_word(field, word).unwrap_or(false))
        })
    }

    /// Whether `word` (NFC) starts one of the words of `text` (NFC).
    fn starts_a_word(&self, text: &[u16], word: &[u16]) -> Result<bool, Error> {
        let separator = |unit: u16| {
            char::from_u32(u32::from(unit))
                .is_some_and(|c| c.is_whitespace() || ".@-_,;:()/'\"+&".contains(c))
        };
        let word_length = length(word)?;
        for start in 0..text.len() {
            let after_separator = start == 0 || separator(text[start - 1]);
            if !after_separator || separator(text[start]) {
                continue;
            }
            let rest = &text[start..];
            // SAFETY: Both strings have their explicit UTF-16 lengths and
            // stay live through the call; the locale is null or
            // NUL-terminated; the reserved arguments are null or zero.
            let index = unsafe {
                FindNLSStringEx(
                    self.as_ptr(),
                    FIND_STARTSWITH | CASE,
                    rest.as_ptr(),
                    length(rest)?,
                    word.as_ptr(),
                    word_length,
                    ptr::null_mut(),
                    ptr::null(),
                    ptr::null(),
                    0,
                )
            };
            if index >= 0 {
                return Ok(true);
            }
            // SAFETY: FindNLSStringEx clears last error for an ordinary
            // non-match.
            if unsafe { GetLastError() } != ERROR_SUCCESS {
                return Err(Error);
            }
        }
        Ok(false)
    }

    /// Orders two names for a local list: the locale's sort order, ignoring
    /// case, with digits compared as numbers.
    #[allow(
        dead_code,
        reason = "The locale sort for People's invitees (AGENTS.md 3a); unused elsewhere"
    )]
    pub(super) fn compare(&self, first: &str, second: &str) -> Result<Ordering, Error> {
        let first = wide(first)?;
        let second = wide(second)?;
        // SAFETY: Both strings have explicit lengths and stay live; the
        // locale is null or NUL-terminated; the reserved arguments are null.
        let result = unsafe {
            CompareStringEx(
                self.as_ptr(),
                CASE | SORT_DIGITSASNUMBERS,
                first.as_ptr(),
                length(&first)?,
                second.as_ptr(),
                length(&second)?,
                ptr::null(),
                ptr::null(),
                0,
            )
        };
        match result {
            CSTR_LESS_THAN => Ok(Ordering::Less),
            CSTR_EQUAL => Ok(Ordering::Equal),
            CSTR_GREATER_THAN => Ok(Ordering::Greater),
            _ => Err(Error),
        }
    }

    /// The first grapheme of `text` that starts with a letter, uppercased
    /// with the locale's linguistic casing: the NFC base character (a
    /// surrogate pair counts as one) and the combining marks that follow it.
    pub(super) fn initial(&self, text: &str) -> Option<String> {
        let units = wide(text).ok()?;
        let normalized = super::utf::utf8(&units, true)?;
        let start: usize = normalized
            .chars()
            .take_while(|c| !c.is_alphabetic())
            .map(char::len_utf16)
            .sum();
        let rest = units.get(start..)?;
        let first = char::decode_utf16(rest.iter().copied()).next()?.ok()?;
        let mut end = first.len_utf16();
        let mut types = alloc::vec![0_u16; rest.len()];
        // SAFETY: `rest` and `types` have the same length, as required.
        if unsafe {
            GetStringTypeW(
                CT_CTYPE3,
                rest.as_ptr(),
                length(rest).ok()?,
                types.as_mut_ptr(),
            )
        } != 0
        {
            while types
                .get(end)
                // Combining marks are nonspacing and not letters; Windows
                // also flags precomposed letters such as `ø` as nonspacing,
                // and those must not join the initial.
                .is_some_and(|kind| {
                    let kind = u32::from(*kind);
                    kind & C3_NONSPACING != 0 && kind & C3_ALPHA == 0
                })
            {
                end += 1;
            }
        }
        let grapheme = rest.get(..end)?;
        let mut upper = alloc::vec![0_u16; grapheme.len() * 3 + 4];
        // SAFETY: The source has its length; the destination holds the
        // given number of writable units; the reserved arguments are null.
        let written = unsafe {
            LCMapStringEx(
                self.as_ptr(),
                LCMAP_UPPERCASE | LCMAP_LINGUISTIC_CASING,
                grapheme.as_ptr(),
                length(grapheme).ok()?,
                upper.as_mut_ptr(),
                length(&upper).ok()?,
                ptr::null(),
                ptr::null(),
                0,
            )
        };
        upper.truncate(usize::try_from(written).ok().filter(|count| *count > 0)?);
        super::utf::utf8(&upper, true)
    }
}

/// Whether `query` occurs in `text` for the user's locale.
#[cfg_attr(
    not(feature = "calendar"),
    allow(dead_code, reason = "Used by Calendar")
)]
pub(super) fn contains(text: &str, query: &[u16]) -> Result<bool, Error> {
    Locale::default().contains(text, query)
}

impl companion::list::Text for Locale {
    fn contains(&self, text: &str, word: &str) -> bool {
        let mut units = Vec::new();
        crate::com::wide_into(word, &mut units)
            && Locale::contains(self, text, &units).unwrap_or(false)
    }

    fn initial(&self, text: &str) -> Option<String> {
        Locale::initial(self, text)
    }
}
