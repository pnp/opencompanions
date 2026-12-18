use super::{Error, StoreFile, SyncLock, read_file, read_sync, write_file};
use alloc::string::String;
use companion::photo_keys::PhotoKeys;

pub(in super::super) fn merge(
    directory: &[u16],
    object: &str,
    tenant: &str,
    resolved: &[(String, String)],
    now: i64,
    ttl: i64,
    keep: impl Fn() -> bool,
) -> Result<bool, Error> {
    let lock = SyncLock::acquire()?;
    if !keep() || !read_sync(directory, &lock)?.owned_by(object) {
        return Ok(false);
    }
    let mut keys = match read_file(directory, StoreFile::PhotoKeys)? {
        Some(bytes) => {
            let keys = PhotoKeys::decode(&bytes).ok_or(Error::Corrupt)?;
            if keys.belongs_to(tenant) {
                keys
            } else {
                PhotoKeys::new(tenant).ok_or(Error::Corrupt)?
            }
        }
        None => PhotoKeys::new(tenant).ok_or(Error::Corrupt)?,
    };
    keys.prune(now, ttl);
    for (address, id) in resolved {
        if !keys.record(address, id, now) {
            return Err(Error::Corrupt);
        }
    }
    if !keep() {
        return Ok(false);
    }
    write_file(directory, StoreFile::PhotoKeys, &keys.encode())?;
    Ok(true)
}
