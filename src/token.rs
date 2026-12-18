#![forbid(unsafe_code)]
//! The token seam. A provider returns an access token for a resource and
//! scopes; the token lives in memory for one request and is wiped on drop.
//! It has no `Debug` or `Display`, so it cannot be printed or logged by
//! accident. Claims are decoded locally only to select the account cache;
//! they are not verified and are not a security boundary.

use alloc::string::String;
use alloc::vec::Vec;

use crate::json::{self, Reader, Seen};

/// Longest accepted token. Entra ID access tokens are a few kilobytes.
pub const MAX_TOKEN_BYTES: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// No token source is configured; the user is signed out.
    Unavailable,
    /// The token or its claims are malformed.
    Invalid,
}

/// A bearer token. Only base64url JWT characters and `.` are accepted, so it
/// can never inject a header line.
pub struct AccessToken(Vec<u8>);

impl AccessToken {
    /// Validates a token's characters and size.
    ///
    /// # Errors
    ///
    /// Returns `Invalid` for empty, oversized or non-JWT text. The rejected
    /// buffer is wiped.
    pub fn new(value: Vec<u8>) -> Result<Self, Error> {
        let token = Self(value);
        let valid = !token.0.is_empty()
            && token.0.len() <= MAX_TOKEN_BYTES
            && token
                .0
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
        if valid {
            Ok(token)
        } else {
            Err(Error::Invalid)
        }
    }

    /// The token bytes, for building the Authorization header only.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for AccessToken {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Overwrites secret bytes; `black_box` keeps the stores from being elided.
pub fn wipe<T: Default + Copy>(buffer: &mut [T]) {
    buffer.fill(T::default());
    core::hint::black_box(buffer);
}

/// Supplies access tokens. Implementations must never print or log a token,
/// or persist a token.
pub trait TokenProvider {
    /// Gets an access token for `resource` with delegated `scopes`.
    ///
    /// # Errors
    ///
    /// Returns `Unavailable` when signed out and `Invalid` for a bad token.
    fn token(&self, resource: &str, scopes: &[&str]) -> Result<AccessToken, Error>;
}

/// The tenant (`tid`) and object (`oid`) claims, decoded without verification,
/// and the user's name claims (`given_name`, `family_name`, `name`) for the
/// account button's initials: empty when absent, not a string or repeated;
/// they never affect which account is selected.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Claims {
    pub tenant: String,
    pub object: String,
    pub given: String,
    pub family: String,
    pub name: String,
}

fn sextet(byte: u8) -> Option<u32> {
    Some(u32::from(match byte {
        b'A'..=b'Z' => byte - b'A',
        b'a'..=b'z' => byte - b'a' + 26,
        b'0'..=b'9' => byte - b'0' + 52,
        b'-' => 62,
        b'_' => 63,
        _ => return None,
    }))
}

/// Decodes unpadded base64url.
pub(crate) fn base64url(input: &[u8]) -> Option<Secret> {
    if input.len() % 4 == 1 {
        return None;
    }
    let mut output = Secret(Vec::with_capacity(input.len() / 4 * 3 + 2));
    for chunk in input.chunks(4) {
        let mut bits = 0_u32;
        for (index, byte) in chunk.iter().enumerate() {
            bits |= sextet(*byte)? << (18 - 6 * index);
        }
        for index in 0..chunk.len() - 1 {
            output.0.push(bits.to_be_bytes()[1 + index]);
        }
    }
    Some(output)
}

/// Owned temporary secret bytes, including decoded payloads and process output.
pub struct Secret(pub Vec<u8>);

impl core::ops::Deref for Secret {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl core::ops::DerefMut for Secret {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Reads `tid` and `oid` from the token payload to select the account cache.
///
/// # Errors
///
/// Returns `Invalid` when the token is not a JWT or lacks either claim.
pub fn claims(token: &AccessToken) -> Result<Claims, Error> {
    let mut parts = token.bytes().split(|byte| *byte == b'.');
    let (Some(_), Some(payload), Some(_), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Error::Invalid);
    };
    let mut payload = base64url(payload).ok_or(Error::Invalid)?;
    let result = read_claims(&payload).map_err(|_| Error::Invalid);
    wipe(&mut payload);
    result
}

/// Reads a tester's plaintext token file, allowing surrounding ASCII whitespace.
/// Locally decoded expiry/identity claims are convenience checks, not signature
/// verification: Graph still validates the token and confirms the account.
///
/// # Errors
///
/// Returns `Invalid` for oversized, malformed or expired input. Temporary
/// buffers, including rejected input, are wiped.
pub fn from_file(bytes: Vec<u8>, now: u64) -> Result<AccessToken, Error> {
    let mut bytes = Secret(bytes);
    if bytes.len() > MAX_TOKEN_BYTES + 8 {
        return Err(Error::Invalid);
    }
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .ok_or(Error::Invalid)?;
    let end = bytes
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .ok_or(Error::Invalid)?
        + 1;
    let length = end - start;
    bytes.0.copy_within(start..end, 0);
    wipe(&mut bytes.0[length..]);
    bytes.0.truncate(length);
    let token = AccessToken::new(core::mem::take(&mut bytes.0))?;
    let mut parts = token.bytes().split(|byte| *byte == b'.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Error::Invalid);
    };
    if header.is_empty() || payload.is_empty() || signature.is_empty() {
        return Err(Error::Invalid);
    }
    claims(&token)?;
    let payload = base64url(payload).ok_or(Error::Invalid)?;
    let expiry = read_expiry(&payload).map_err(|_| Error::Invalid)?;
    if u64::from(expiry) <= now {
        return Err(Error::Invalid);
    }
    Ok(token)
}

fn read_expiry(payload: &[u8]) -> Result<u32, json::Error> {
    let mut reader = Reader::new(payload)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut expiry = None;
    while let Some(member) = reader.member()? {
        if member == "exp" {
            seen.mark(0)?;
            expiry = Some(reader.unsigned(u32::MAX)?);
        } else {
            reader.skip()?;
        }
    }
    reader.finish()?;
    expiry.ok_or(json::Error::WrongType)
}

fn read_claims(payload: &[u8]) -> Result<Claims, json::Error> {
    let mut reader = Reader::new(payload)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    let (mut tenant, mut object) = (None, None);
    let mut names: [Option<String>; 3] = [None, None, None];
    let mut repeated = false;
    while let Some(member) = reader.member()? {
        let slot = match member.as_str() {
            "tid" => {
                seen.mark(0)?;
                tenant = Some(reader.string()?);
                continue;
            }
            "oid" => {
                seen.mark(1)?;
                object = Some(reader.string()?);
                continue;
            }
            "given_name" => 0,
            "family_name" => 1,
            "name" => 2,
            _ => {
                reader.skip()?;
                continue;
            }
        };
        if reader.kind()? == json::Kind::String {
            let value = reader.string()?;
            repeated |= names[slot].replace(value).is_some();
        } else {
            reader.skip()?;
        }
    }
    reader.finish()?;
    let [given, family, name] =
        if repeated { [None, None, None] } else { names }.map(Option::unwrap_or_default);
    Ok(Claims {
        tenant: tenant.ok_or(json::Error::WrongType)?,
        object: object.ok_or(json::Error::WrongType)?,
        given,
        family,
        name,
    })
}
