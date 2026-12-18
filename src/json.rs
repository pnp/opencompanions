#![forbid(unsafe_code)]
//! A bounded, iterative pull reader for untrusted JSON.
//!
//! Callers walk the document and keep only the values they display; every
//! other value is validated and skipped without allocation. Memory therefore
//! depends on the retained fields, not on the response: a hostile response
//! cannot grow a tree of values. Input size, nesting depth and string length
//! are capped, and malformed input fails closed without panicking or
//! reading out of bounds.
//!
//! Text (AGENTS.md section 3a): structure and member names must be valid
//! UTF-8 and fail closed otherwise. In string values, invalid UTF-8
//! sequences and lone `\u` surrogates become U+FFFD; `\u` surrogate pairs
//! decode to their scalar value; an escaped NUL is rejected.

use alloc::string::String;

pub const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
pub const MAX_DEPTH: usize = 32;
pub const MAX_STRING_BYTES: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    ResponseTooLarge,
    InvalidUtf8,
    Malformed,
    TooDeep,
    StringTooLong,
    DuplicateKey,
    WrongType,
}

/// The kind of the next value, without consuming it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Object,
    Array,
    String,
    Number,
    Bool,
    Null,
}

/// Tracks members read once per object; a repeated name is ambiguous input
/// (two different links or subjects) and is rejected.
#[derive(Default)]
pub struct Seen(u32);

impl Seen {
    /// Marks member `index` (below 32) as read.
    ///
    /// # Errors
    ///
    /// Returns `DuplicateKey` when the member was already read.
    pub fn mark(&mut self, index: u32) -> Result<(), Error> {
        let bit = 1_u32.checked_shl(index).ok_or(Error::Malformed)?;
        if self.0 & bit != 0 {
            return Err(Error::DuplicateKey);
        }
        self.0 |= bit;
        Ok(())
    }
}

pub struct Reader<'a> {
    input: &'a [u8],
    position: usize,
    depth: usize,
    first: bool,
}

impl<'a> Reader<'a> {
    /// Starts reading one bounded document.
    ///
    /// # Errors
    ///
    /// Rejects oversized input and invalid UTF-8.
    pub fn new(input: &'a [u8]) -> Result<Self, Error> {
        Self::bounded(input, MAX_RESPONSE_BYTES)
    }

    pub(crate) fn bounded(input: &'a [u8], limit: usize) -> Result<Self, Error> {
        if input.len() > limit {
            return Err(Error::ResponseTooLarge);
        }
        // Bytes outside strings must be ASCII structure (any other byte is
        // `Malformed`); strings are checked as they are scanned.
        Ok(Self {
            input,
            position: 0,
            depth: 0,
            first: true,
        })
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.position).copied()
    }

    fn consume(&mut self, expected: u8) -> Result<(), Error> {
        if self.peek() != Some(expected) {
            return Err(Error::Malformed);
        }
        self.position += 1;
        Ok(())
    }

    fn whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.position += 1;
        }
    }

    /// The kind of the next value.
    ///
    /// # Errors
    ///
    /// Returns `Malformed` when no value starts here.
    pub fn kind(&mut self) -> Result<Kind, Error> {
        self.whitespace();
        Ok(match self.peek() {
            Some(b'{') => Kind::Object,
            Some(b'[') => Kind::Array,
            Some(b'"') => Kind::String,
            Some(b't' | b'f') => Kind::Bool,
            Some(b'n') => Kind::Null,
            Some(b'-' | b'0'..=b'9') => Kind::Number,
            _ => return Err(Error::Malformed),
        })
    }

    fn open(&mut self, bracket: u8) -> Result<(), Error> {
        self.whitespace();
        if self.peek() != Some(bracket) {
            return Err(Error::WrongType);
        }
        if self.depth >= MAX_DEPTH {
            return Err(Error::TooDeep);
        }
        self.position += 1;
        self.depth += 1;
        self.first = true;
        Ok(())
    }

    /// Enters an object; read its members with `member`.
    ///
    /// # Errors
    ///
    /// Returns `WrongType` for another value and `TooDeep` past the limit.
    pub fn begin_object(&mut self) -> Result<(), Error> {
        self.open(b'{')
    }

    /// Enters an array; read its items with `item`.
    ///
    /// # Errors
    ///
    /// Returns `WrongType` for another value and `TooDeep` past the limit.
    pub fn begin_array(&mut self) -> Result<(), Error> {
        self.open(b'[')
    }

    /// Advances to the next element of the current container, or leaves it
    /// and returns `false` at its end.
    fn next(&mut self, closing: u8) -> Result<bool, Error> {
        self.whitespace();
        if self.peek() == Some(closing) {
            self.position += 1;
            self.depth = self.depth.checked_sub(1).ok_or(Error::Malformed)?;
            // The closed container was an element of its parent.
            self.first = false;
            return Ok(false);
        }
        if !self.first {
            self.consume(b',')?;
            self.whitespace();
        }
        self.first = false;
        Ok(true)
    }

    /// The next member name of the current object, or `None` after its end.
    /// The caller must then read or `skip` the member's value.
    ///
    /// # Errors
    ///
    /// Rejects malformed separators and names.
    pub fn member(&mut self) -> Result<Option<String>, Error> {
        if !self.next(b'}')? {
            return Ok(None);
        }
        let name = self.decode(MAX_STRING_BYTES, false)?;
        self.whitespace();
        self.consume(b':')?;
        Ok(Some(name))
    }

    /// Whether the current array has another item; `false` after its end.
    ///
    /// # Errors
    ///
    /// Rejects malformed separators, including a trailing comma.
    pub fn item(&mut self) -> Result<bool, Error> {
        if !self.next(b']')? {
            return Ok(false);
        }
        if self.peek() == Some(b']') {
            return Err(Error::Malformed);
        }
        Ok(true)
    }

    fn hex_quad(&mut self) -> Result<u16, Error> {
        let mut value = 0_u16;
        for _ in 0..4 {
            let digit = match self.peek() {
                Some(byte @ b'0'..=b'9') => byte - b'0',
                Some(byte @ b'a'..=b'f') => byte - b'a' + 10,
                Some(byte @ b'A'..=b'F') => byte - b'A' + 10,
                _ => return Err(Error::Malformed),
            };
            self.position += 1;
            value = (value << 4) | u16::from(digit);
        }
        Ok(value)
    }

    /// The `\u` escape that follows a high surrogate, if it is a low one;
    /// otherwise nothing is consumed.
    fn low_surrogate(&mut self) -> Option<u16> {
        let start = self.position;
        if self.input.get(start..start + 2) != Some(b"\\u".as_slice()) {
            return None;
        }
        self.position += 2;
        if let Ok(unit @ 0xdc00..=0xdfff) = self.hex_quad() {
            Some(unit)
        } else {
            self.position = start;
            None
        }
    }

    /// Scans one string, passing decoded pieces to `sink`. Validates escapes
    /// and NUL whether or not the text is kept; `limit` bounds the decoded
    /// length. Kept strings default to `MAX_STRING_BYTES`; a skipped string
    /// allocates nothing, so only the response cap bounds it (Graph event
    /// bodies, which are skipped, often exceed 16 KiB). With `lossy`,
    /// invalid UTF-8 becomes U+FFFD; otherwise it fails.
    fn scan(&mut self, limit: usize, lossy: bool, mut sink: impl FnMut(&str)) -> Result<(), Error> {
        self.whitespace();
        self.consume(b'"')?;
        let mut length = 0_usize;
        let mut add = |piece: &str, length: &mut usize| {
            *length += piece.len();
            if *length > limit {
                return Err(Error::StringTooLong);
            }
            sink(piece);
            Ok(())
        };
        loop {
            let start = self.position;
            while matches!(self.peek(), Some(0x20..=0x21 | 0x23..=0x5b | 0x5d..=0xff)) {
                self.position += 1;
            }
            let segment = self
                .input
                .get(start..self.position)
                .ok_or(Error::Malformed)?;
            // Segments end at ASCII delimiters, so no sequence is split.
            for chunk in segment.utf8_chunks() {
                add(chunk.valid(), &mut length)?;
                if !chunk.invalid().is_empty() {
                    if !lossy {
                        return Err(Error::InvalidUtf8);
                    }
                    add("\u{fffd}", &mut length)?;
                }
            }
            match self.peek() {
                Some(b'"') => {
                    self.position += 1;
                    return Ok(());
                }
                Some(b'\\') => {
                    self.position += 1;
                    let escape = self.peek().ok_or(Error::Malformed)?;
                    self.position += 1;
                    let character = match escape {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{0008}',
                        b'f' => '\u{000c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let first = self.hex_quad()?;
                            let scalar = match first {
                                0xd800..=0xdbff => self.low_surrogate().map_or(0xfffd, |second| {
                                    0x1_0000
                                        + ((u32::from(first) - 0xd800) << 10)
                                        + (u32::from(second) - 0xdc00)
                                }),
                                // A lone low surrogate.
                                0xdc00..=0xdfff => 0xfffd,
                                _ => u32::from(first),
                            };
                            char::from_u32(scalar).unwrap_or('\u{fffd}')
                        }
                        _ => return Err(Error::Malformed),
                    };
                    if character == '\0' {
                        return Err(Error::Malformed);
                    }
                    let mut buffer = [0_u8; 4];
                    add(character.encode_utf8(&mut buffer), &mut length)?;
                }
                _ => return Err(Error::Malformed),
            }
        }
    }

    fn decode(&mut self, limit: usize, lossy: bool) -> Result<String, Error> {
        let mut text = String::new();
        self.scan(limit, lossy, |piece| text.push_str(piece))?;
        Ok(text)
    }

    /// Reads a string value.
    ///
    /// # Errors
    ///
    /// Returns `WrongType` for another value, or a scanning error.
    pub fn string(&mut self) -> Result<String, Error> {
        self.string_bounded(MAX_STRING_BYTES)
    }

    /// Reads a string value with a caller-selected decoded UTF-8 byte limit.
    ///
    /// # Errors
    ///
    /// Returns `WrongType` for another value, `StringTooLong` above the limit,
    /// or a scanning error. The reader's input and nesting limits still apply.
    pub fn string_bounded(&mut self, limit: usize) -> Result<String, Error> {
        if self.kind()? != Kind::String {
            return Err(Error::WrongType);
        }
        self.decode(limit, true)
    }

    /// Reads a string value or `null`.
    ///
    /// # Errors
    ///
    /// Returns `WrongType` for another value, or a scanning error.
    pub fn optional_string(&mut self) -> Result<Option<String>, Error> {
        if self.null()? {
            Ok(None)
        } else {
            self.string().map(Some)
        }
    }

    fn literal(&mut self, expected: &[u8]) -> Result<(), Error> {
        for byte in expected {
            self.consume(*byte)?;
        }
        Ok(())
    }

    /// Reads a boolean value.
    ///
    /// # Errors
    ///
    /// Returns `WrongType` for another value.
    pub fn boolean(&mut self) -> Result<bool, Error> {
        match self.kind()? {
            Kind::Bool if self.peek() == Some(b't') => self.literal(b"true").map(|()| true),
            Kind::Bool => self.literal(b"false").map(|()| false),
            _ => Err(Error::WrongType),
        }
    }

    /// Consumes `null` and returns `true`, or returns `false` for any other
    /// value, which is left unread.
    ///
    /// # Errors
    ///
    /// Returns `Malformed` when no value starts here.
    pub fn null(&mut self) -> Result<bool, Error> {
        if self.kind()? == Kind::Null {
            self.literal(b"null")?;
            return Ok(true);
        }
        Ok(false)
    }

    fn digits(&mut self) -> usize {
        let start = self.position;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.position += 1;
        }
        self.position - start
    }

    fn number(&mut self) -> Result<(), Error> {
        if self.peek() == Some(b'-') {
            self.position += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.position += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(Error::Malformed);
                }
            }
            Some(b'1'..=b'9') => {
                self.digits();
            }
            _ => return Err(Error::Malformed),
        }
        if self.peek() == Some(b'.') {
            self.position += 1;
            if self.digits() == 0 {
                return Err(Error::Malformed);
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.position += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.position += 1;
            }
            if self.digits() == 0 {
                return Err(Error::Malformed);
            }
        }
        Ok(())
    }

    /// Validates and skips one value of any kind, iteratively.
    ///
    /// # Errors
    ///
    /// Rejects malformed input and nesting past the depth limit.
    pub fn skip(&mut self) -> Result<(), Error> {
        let base = self.depth;
        // One bit per open container below `base`: set for objects.
        let mut objects = 0_u64;
        loop {
            match self.kind()? {
                Kind::Object => {
                    self.begin_object()?;
                    objects |= 1 << (self.depth - base - 1);
                }
                Kind::Array => {
                    self.begin_array()?;
                    objects &= !(1 << (self.depth - base - 1));
                }
                Kind::String => self.scan(usize::MAX, true, |_| ())?,
                Kind::Number => self.number()?,
                Kind::Bool => {
                    self.boolean()?;
                }
                Kind::Null => {
                    self.null()?;
                }
            }
            // Close finished containers until another value is due.
            loop {
                if self.depth == base {
                    return Ok(());
                }
                let object = objects & (1 << (self.depth - base - 1)) != 0;
                let more = if object {
                    self.member()?.is_some()
                } else {
                    self.item()?
                };
                if more {
                    break;
                }
            }
        }
    }

    /// Validates and skips one value and returns its exact bytes, so a
    /// nested document (a `$batch` response body) can be read on its own.
    ///
    /// # Errors
    ///
    /// As `skip`.
    pub fn raw(&mut self) -> Result<&'a [u8], Error> {
        self.whitespace();
        let start = self.position;
        self.skip()?;
        self.input.get(start..self.position).ok_or(Error::Malformed)
    }

    /// Reads an integer of at most `max`, without sign, fraction or
    /// exponent.
    ///
    /// # Errors
    ///
    /// Returns `WrongType` for another value or number, or one above `max`.
    pub fn unsigned(&mut self, max: u32) -> Result<u32, Error> {
        if self.kind()? != Kind::Number {
            return Err(Error::WrongType);
        }
        let start = self.position;
        self.number()?;
        let text = self
            .input
            .get(start..self.position)
            .ok_or(Error::Malformed)?;
        let mut value = 0_u32;
        for &byte in text {
            if !byte.is_ascii_digit() {
                return Err(Error::WrongType);
            }
            value = value
                .checked_mul(10)
                .and_then(|value| value.checked_add(u32::from(byte - b'0')))
                .filter(|value| *value <= max)
                .ok_or(Error::WrongType)?;
        }
        Ok(value)
    }

    /// Requires that only whitespace follows the root value.
    ///
    /// # Errors
    ///
    /// Returns `Malformed` for trailing data or an unfinished container.
    pub fn finish(mut self) -> Result<(), Error> {
        self.whitespace();
        if self.depth != 0 || self.position != self.input.len() {
            return Err(Error::Malformed);
        }
        Ok(())
    }
}

/// Validates a complete document, skipping every value.
///
/// # Errors
///
/// Rejects invalid UTF-8 outside string values, malformed JSON, NUL, and
/// the response, depth and member-name limits. Skipped string values are not length-limited.
pub fn validate(input: &[u8]) -> Result<(), Error> {
    let mut reader = Reader::new(input)?;
    reader.skip()?;
    reader.finish()
}

/// Appends `value` as a JSON string literal.
pub fn push_string(output: &mut String, value: &str) {
    output.push('"');
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{0}'..='\u{1f}' => {
                output.push_str("\\u00");
                for nibble in [u32::from(character) >> 4, u32::from(character) & 15] {
                    output.push(char::from_digit(nibble, 16).unwrap_or('0'));
                }
            }
            _ => output.push(character),
        }
    }
    output.push('"');
}
