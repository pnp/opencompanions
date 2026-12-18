//! Platform-neutral contract for a single broker-owned companion session.

use crate::token::MAX_TOKEN_BYTES;

pub const MAGIC: &[u8; 4] = b"OC02";
pub const HEADER_BYTES: usize = 100;
const WINDOWS_EPOCH: u64 = 11_644_473_600;
const MAX_EXPIRY: u64 = 253_402_300_799;

/// # Errors
/// Rejects incomplete, expired, extra, or differently owned secondary token frames.
pub fn secondary_frame(
    bytes: &[u8],
    expected: Owner,
    now: u64,
) -> Result<(Header, crate::token::AccessToken), Error> {
    let offset = MAGIC.len() + HEADER_BYTES;
    if bytes.len() < offset || bytes.get(..MAGIC.len()) != Some(MAGIC.as_slice()) {
        return Err(Error::Invalid);
    }
    let raw = bytes[MAGIC.len()..offset]
        .try_into()
        .map_err(|_| Error::Invalid)?;
    let header = Header::decode(raw, now)?;
    if header.owner() != expected {
        return Err(Error::ChangedOwner);
    }
    if bytes.len() != offset + header.length() {
        return Err(Error::Invalid);
    }
    let token =
        crate::token::AccessToken::new(bytes[offset..].to_vec()).map_err(|_| Error::Invalid)?;
    Ok((header, token))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Expired,
    ChangedOwner,
    Stale,
    Closed,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Owner {
    tenant: [u8; 36],
    object: [u8; 36],
}

impl Owner {
    /// # Errors
    /// Rejects malformed or zero directory identifiers.
    pub fn new(tenant: &str, object: &str) -> Result<Self, Error> {
        Ok(Self {
            tenant: guid(tenant)?,
            object: guid(object)?,
        })
    }

    /// # Panics
    /// Only if the private validated-ASCII invariant is violated.
    #[must_use]
    pub fn tenant(&self) -> &str {
        // Construction accepts ASCII hexadecimal GUIDs only.
        core::str::from_utf8(&self.tenant).expect("validated ASCII owner")
    }

    /// # Panics
    /// Only if the private validated-ASCII invariant is violated.
    #[must_use]
    pub fn object(&self) -> &str {
        core::str::from_utf8(&self.object).expect("validated ASCII owner")
    }
}

/// # Errors
/// Rejects malformed or zero GUIDs.
pub fn guid(value: &str) -> Result<[u8; 36], Error> {
    if !crate::photos::object_id(value) || value.bytes().all(|byte| matches!(byte, b'0' | b'-')) {
        return Err(Error::Invalid);
    }
    let mut bytes: [u8; 36] = value.as_bytes().try_into().map_err(|_| Error::Invalid)?;
    bytes.make_ascii_lowercase();
    Ok(bytes)
}

/// # Errors
/// Rejects non-decimal, underflowing or out-of-range Windows-epoch seconds.
pub fn windows_expiry(value: &str) -> Result<u64, Error> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Error::Invalid);
    }

    value
        .parse::<u64>()
        .ok()
        .and_then(|seconds| seconds.checked_sub(WINDOWS_EPOCH))
        .filter(|seconds| *seconds > 0 && *seconds <= MAX_EXPIRY)
        .ok_or(Error::Invalid)
}

/// Parse only the directory object returned by the authenticated fixed-origin `/me`.
///
/// # Errors
/// Rejects oversized/malformed JSON, duplicate IDs and invalid directory GUIDs.
pub fn graph_object(body: &[u8]) -> Result<alloc::string::String, crate::json::Error> {
    use crate::json::{Error as JsonError, Reader, Seen};
    if body.len() > 4096 {
        return Err(JsonError::Malformed);
    }
    let mut reader = Reader::new(body)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut object = None;
    while let Some(key) = reader.member()? {
        if key == "id" {
            seen.mark(0)?;
            let value = reader.string()?;
            guid(&value).map_err(|_| JsonError::Malformed)?;
            object = Some(value.to_ascii_lowercase());
        } else {
            reader.skip()?;
        }
    }
    reader.finish()?;
    object.ok_or(JsonError::Malformed)
}

/// Interprets an ID token returned directly by a successful OS broker operation.
///
/// The caller must establish broker provenance. This does not verify a JWT
/// signature and must never establish trust in a file, environment value or
/// access-token payload.
///
/// # Errors
/// Rejects malformed, ambiguous, expired or incorrectly bound broker identity.
pub fn broker_identity(
    id_token: &[u8],
    client: &str,
    tenant: &str,
    now: u64,
) -> Result<(Owner, u64), Error> {
    use crate::json::{Reader, Seen};
    let client = guid(client)?;
    let tenant = guid(tenant)?;
    if id_token.len() > MAX_TOKEN_BYTES
        || !id_token
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(Error::Invalid);
    }
    let mut parts = id_token.split(|byte| *byte == b'.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Error::Invalid);
    };
    if header.is_empty() || payload.is_empty() || signature.is_empty() {
        return Err(Error::Invalid);
    }
    let payload = crate::token::base64url(payload).ok_or(Error::Invalid)?;
    let parse = || -> Result<_, crate::json::Error> {
        let mut reader = Reader::new(&payload)?;
        reader.begin_object()?;
        let mut seen = Seen::default();
        let (mut object, mut realm, mut audience, mut issuer, mut expiry, mut not_before) =
            (None, None, None, None, None, None);
        while let Some(key) = reader.member()? {
            match key.as_str() {
                "oid" => {
                    seen.mark(0)?;
                    object = Some(reader.string()?);
                }
                "tid" => {
                    seen.mark(1)?;
                    realm = Some(reader.string()?);
                }
                "aud" => {
                    seen.mark(2)?;
                    audience = Some(reader.string()?);
                }
                "iss" => {
                    seen.mark(3)?;
                    issuer = Some(reader.string()?);
                }
                "exp" => {
                    seen.mark(4)?;
                    expiry = Some(u64::from(reader.unsigned(u32::MAX)?));
                }
                "nbf" => {
                    seen.mark(5)?;
                    not_before = Some(u64::from(reader.unsigned(u32::MAX)?));
                }
                _ => reader.skip()?,
            }
        }
        reader.finish()?;
        Ok((object, realm, audience, issuer, expiry, not_before))
    };
    let (object, realm, audience, issuer, expiry, not_before) =
        parse().map_err(|_| Error::Invalid)?;
    let owner = Owner::new(
        realm.as_deref().ok_or(Error::Invalid)?,
        object.as_deref().ok_or(Error::Invalid)?,
    )?;
    let audience = guid(audience.as_deref().ok_or(Error::Invalid)?)?;
    let issuer = issuer.ok_or(Error::Invalid)?;
    let expires = expiry.ok_or(Error::Invalid)?;
    let issuer_tenant = issuer
        .strip_prefix("https://sts.windows.net/")
        .and_then(|value| value.strip_suffix('/'))
        .or_else(|| {
            issuer
                .strip_prefix("https://login.microsoftonline.com/")
                .and_then(|value| value.strip_suffix("/v2.0"))
        });
    if owner.tenant != tenant || audience != client || issuer_tenant != Some(owner.tenant()) {
        return Err(Error::Invalid);
    }
    if expires <= now || not_before.is_some_and(|start| start > now) {
        return Err(Error::Expired);
    }
    Ok((owner, expires))
}

#[derive(Clone, Copy)]
pub struct Header {
    owner: Owner,
    generation: u64,
    expires: u64,
    identity_expires: u64,
    length: u32,
}

impl Header {
    /// # Errors
    /// Rejects zero generations, invalid lengths and invalid or expired leases.
    pub fn new(
        owner: Owner,
        generation: u64,
        expires: u64,
        identity_expires: u64,
        length: usize,
        now: u64,
    ) -> Result<Self, Error> {
        if generation == 0
            || length == 0
            || length > MAX_TOKEN_BYTES
            || expires > MAX_EXPIRY
            || identity_expires > expires
        {
            return Err(Error::Invalid);
        }
        if expires <= now || identity_expires <= now {
            return Err(Error::Expired);
        }
        Ok(Self {
            owner,
            generation,
            expires,
            identity_expires,
            length: u32::try_from(length).map_err(|_| Error::Invalid)?,
        })
    }

    #[must_use]
    pub fn encode(&self) -> [u8; HEADER_BYTES] {
        let mut bytes = [0; HEADER_BYTES];
        bytes[..8].copy_from_slice(&self.generation.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.expires.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.identity_expires.to_le_bytes());
        bytes[24..60].copy_from_slice(&self.owner.tenant);
        bytes[60..96].copy_from_slice(&self.owner.object);
        bytes[96..].copy_from_slice(&self.length.to_le_bytes());
        bytes
    }

    /// # Errors
    /// Rejects malformed fields or expired credentials before payload allocation.
    pub fn decode(bytes: &[u8; HEADER_BYTES], now: u64) -> Result<Self, Error> {
        let number = |start| {
            bytes[start..start + 8]
                .try_into()
                .map(u64::from_le_bytes)
                .map_err(|_| Error::Invalid)
        };
        let tenant = core::str::from_utf8(&bytes[24..60]).map_err(|_| Error::Invalid)?;
        let object = core::str::from_utf8(&bytes[60..96]).map_err(|_| Error::Invalid)?;
        let length = u32::from_le_bytes(bytes[96..].try_into().map_err(|_| Error::Invalid)?);
        Self::new(
            Owner::new(tenant, object)?,
            number(0)?,
            number(8)?,
            number(16)?,
            usize::try_from(length).map_err(|_| Error::Invalid)?,
            now,
        )
    }

    #[must_use]
    pub fn owner(&self) -> Owner {
        self.owner
    }

    #[must_use]
    pub fn expires(&self) -> u64 {
        self.expires
    }

    #[must_use]
    pub fn identity_expires(&self) -> u64 {
        self.identity_expires
    }

    #[must_use]
    pub fn length(&self) -> usize {
        self.length as usize
    }
}

/// One private channel has one owner and generation. Rejection closes it.
pub struct Lease {
    last: Header,
    active: bool,
}

impl Lease {
    #[must_use]
    pub fn new(first: Header) -> Self {
        Self {
            last: first,
            active: true,
        }
    }

    /// # Errors
    /// Closes the lease on changed ownership, stale generations/proofs or expiry.
    pub fn accept(&mut self, next: Header, now: u64) -> Result<(), Error> {
        let result = if !self.active {
            Err(Error::Closed)
        } else if next.owner != self.last.owner {
            Err(Error::ChangedOwner)
        } else if next.generation != self.last.generation
            || next.expires < self.last.expires
            || next.identity_expires < self.last.identity_expires
        {
            Err(Error::Stale)
        } else if next.expires <= now || next.identity_expires <= now {
            Err(Error::Expired)
        } else {
            Ok(())
        };
        if result.is_ok() {
            self.last = next;
        } else {
            self.active = false;
        }
        result
    }
}
