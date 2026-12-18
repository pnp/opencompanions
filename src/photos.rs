#![forbid(unsafe_code)]
//! The photos store (`photos.bin`): profile photos of people the user
//! actually looked at, so a list draws them at once on the next open.
//!
//! - Only directory object IDs (GUIDs) are asked for, by a path built here.
//! - Each entry keeps when it was fetched and when it was last shown.
//! - Photos and 404s use the same rolling freshness interval.
//! - The file is account-bound and DPAPI-encrypted like every dataset.

use alloc::string::String;
use alloc::vec::Vec;

use crate::codec::{Reader, Writer};

/// The most photos kept.
pub const MAX_PHOTOS: usize = 200;
/// The largest photo accepted (the 48x48 JPEGs Graph returns are 1-7 KB).
pub const MAX_PHOTO_BYTES: usize = 16 * 1024;
const VERSION: u8 = 1;

/// One stored answer about a person's photo.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Photo {
    /// The directory object ID (always [`object_id`]-shaped).
    pub id: String,
    /// UTC seconds when Graph answered.
    pub fetched: i64,
    /// UTC seconds when the photo (or its absence) was last shown.
    pub used: i64,
    /// The encoded image, or `None` when Graph said there is none (404).
    pub bytes: Option<Vec<u8>>,
}

/// One signed-in user's photo, bound to the tenant as well as the object.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelfPhoto {
    pub tenant: String,
    pub photo: Photo,
}

#[must_use]
pub fn encode_self_photo(entry: &SelfPhoto) -> Vec<u8> {
    let mut writer = Writer::default();
    writer.text(&entry.tenant);
    write_photos(&mut writer, core::slice::from_ref(&entry.photo));
    writer.0
}

#[must_use]
pub fn decode_self_photo(bytes: &[u8]) -> Option<SelfPhoto> {
    let mut reader = Reader(bytes);
    let tenant = reader.text()?;
    if !object_id(&tenant) {
        return None;
    }
    let mut photos = decode(reader.0)?;
    if photos.len() != 1 {
        return None;
    }
    Some(SelfPhoto {
        tenant,
        photo: photos.remove(0),
    })
}

/// Returns a fresh answer only for the same tenant and signed-in object.
#[must_use]
pub fn fresh_self_photo<'a>(
    entry: &'a SelfPhoto,
    tenant: &str,
    object: &str,
    now: i64,
    ttl: i64,
) -> Option<&'a Photo> {
    (entry.tenant == tenant
        && entry.photo.id == object
        && !wanted(core::slice::from_ref(&entry.photo), object, now, ttl))
    .then_some(&entry.photo)
}

/// Whether `value` is a GUID in its canonical 8-4-4-4-12 form, the only
/// shape put into a photo path.
#[must_use]
pub fn object_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

/// `/v1.0/users/{id}/photos/48x48/$value`, or `None` for anything that is
/// not a GUID (no other text reaches the URL).
#[must_use]
pub fn photo_path(id: &str) -> Option<String> {
    if !object_id(id) {
        return None;
    }
    let mut path = String::from("/v1.0/users/");
    path.push_str(id);
    path.push_str("/photos/48x48/$value");
    Some(path)
}

/// Whether a photo for `id` should be fetched at `now`, including 404s.
#[must_use]
pub fn wanted(photos: &[Photo], id: &str, now: i64, ttl: i64) -> bool {
    object_id(id)
        && photos
            .iter()
            .find(|photo| photo.id == id)
            .is_none_or(|photo| {
                now.checked_sub(photo.fetched)
                    .is_none_or(|age| !(0..ttl).contains(&age))
            })
}

/// Returns one unambiguous fresh answer for a case-insensitive directory ID.
#[must_use]
pub fn fresh<'a>(photos: &'a [Photo], id: &str, now: i64, ttl: i64) -> Option<&'a Photo> {
    if !object_id(id) {
        return None;
    }
    let mut matching = photos
        .iter()
        .filter(|photo| photo.id.eq_ignore_ascii_case(id));
    let photo = matching.next()?;
    if matching.next().is_some() || wanted(core::slice::from_ref(photo), &photo.id, now, ttl) {
        return None;
    }
    Some(photo)
}

/// Records Graph's answer for `id` (`None`: 404), replacing an older one.
/// Oversized images are stored as "no photo" rather than kept.
pub fn record(photos: &mut Vec<Photo>, id: &str, bytes: Option<Vec<u8>>, now: i64) {
    if !object_id(id) {
        return;
    }
    let bytes = bytes.filter(|bytes| !bytes.is_empty() && bytes.len() <= MAX_PHOTO_BYTES);
    photos.retain(|photo| photo.id != id);
    if photos.len() >= MAX_PHOTOS {
        // Make room by dropping the least recently shown entry.
        if let Some(oldest) = photos
            .iter()
            .enumerate()
            .min_by_key(|(_, photo)| photo.used)
            .map(|(index, _)| index)
        {
            photos.remove(oldest);
        }
    }
    photos.push(Photo {
        id: String::from(id),
        fetched: now,
        used: now,
        bytes,
    });
}

/// Marks `id` as shown at `now`.
pub fn mark_used(photos: &mut [Photo], id: &str, now: i64) {
    if let Some(photo) = photos.iter_mut().find(|photo| photo.id == id) {
        photo.used = photo.used.max(now);
    }
}

/// Removes entries unused for the freshness interval and fetched at least
/// that long ago. Future timestamps cannot be trusted after a clock change.
pub fn prune(photos: &mut Vec<Photo>, now: i64, ttl: i64) {
    photos.retain(|photo| {
        let used_age = now.checked_sub(photo.used);
        let fetched_age = now.checked_sub(photo.fetched);
        match (used_age, fetched_age) {
            (Some(used), Some(fetched)) if used >= 0 && fetched >= 0 => used < ttl || fetched < ttl,
            _ => false,
        }
    });
}

#[must_use]
pub fn encode(photos: &[Photo]) -> Vec<u8> {
    let mut writer = Writer::default();
    write_photos(&mut writer, photos);
    writer.0
}

fn write_photos(writer: &mut Writer, photos: &[Photo]) {
    writer.u8(VERSION);
    let count = photos.len().min(MAX_PHOTOS);
    writer.u16(u16::try_from(count).unwrap_or(0));
    for photo in photos.iter().take(count) {
        writer.text(&photo.id);
        writer.i64(photo.fetched);
        writer.i64(photo.used);
        let bytes = photo.bytes.as_deref().unwrap_or_default();
        writer.u16(u16::try_from(bytes.len()).unwrap_or(0));
        writer.0.extend_from_slice(bytes);
    }
}

/// Reads `photos.bin`. Fails closed on a version, count, ID, size or
/// trailing-byte error.
#[must_use]
pub fn decode(bytes: &[u8]) -> Option<Vec<Photo>> {
    let mut reader = Reader(bytes);
    if reader.u8()? != VERSION {
        return None;
    }
    let count = usize::from(reader.u16()?);
    if count > MAX_PHOTOS {
        return None;
    }
    let mut photos: Vec<Photo> = Vec::with_capacity(count);
    for _ in 0..count {
        let id = reader.text()?;
        let fetched = reader.i64()?;
        let used = reader.i64()?;
        let length = usize::from(reader.u16()?);
        if !object_id(&id) || length > MAX_PHOTO_BYTES || photos.iter().any(|photo| photo.id == id)
        {
            return None;
        }
        let bytes = reader.take(length)?;
        photos.push(Photo {
            id,
            fetched,
            used,
            bytes: (!bytes.is_empty()).then(|| bytes.to_vec()),
        });
    }
    reader.is_empty().then_some(photos)
}
