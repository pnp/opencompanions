#![forbid(unsafe_code)]
//! A small binary record codec for the Files and People datasets: unsigned
//! LEB-free fixed-width integers and length-prefixed UTF-8 strings. Reading
//! fails closed (`None`) on truncation, invalid UTF-8 or oversized fields.

use alloc::string::String;
use alloc::vec::Vec;

/// The longest string field stored.
pub const MAX_FIELD: usize = 4096;

#[derive(Default)]
pub struct Writer(pub Vec<u8>);

impl Writer {
    pub fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    pub fn u16(&mut self, value: u16) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    pub fn i64(&mut self, value: i64) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    /// A string, truncated at a character boundary to [`MAX_FIELD`] bytes.
    pub fn text(&mut self, value: &str) {
        let mut end = value.len().min(MAX_FIELD);
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        self.u16(u16::try_from(end).unwrap_or(0));
        self.0
            .extend_from_slice(value.as_bytes().get(..end).unwrap_or_default());
    }
}

pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(count)?;
        self.0 = tail;
        Some(head)
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    pub fn i64(&mut self) -> Option<i64> {
        Some(i64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    pub fn text(&mut self) -> Option<String> {
        let length = usize::from(self.u16()?);
        if length > MAX_FIELD {
            return None;
        }
        Some(String::from(core::str::from_utf8(self.take(length)?).ok()?))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
