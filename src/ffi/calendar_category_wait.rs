use super::{Error, StoreFile, SyncLock, peek_sync_checked, read_file, remove, write_file};
use companion::calendar::DateTime;
use companion::codec::{Reader, Writer};

pub(super) fn remove_metadata(directory: &[u16]) -> Result<(), Error> {
    remove(directory, StoreFile::CalendarCategories)?;
    remove(directory, StoreFile::CalendarCategoryWait)
}

fn deadline(directory: &[u16], object: &str) -> Result<Option<DateTime>, Error> {
    let Some(bytes) = read_file(directory, StoreFile::CalendarCategoryWait)? else {
        return Ok(None);
    };
    let mut reader = Reader(&bytes);
    if reader.u8() != Some(1) {
        return Err(Error::Corrupt);
    }
    let owner = reader.text().ok_or(Error::Corrupt)?;
    let until = reader
        .i64()
        .and_then(DateTime::from_seconds)
        .ok_or(Error::Corrupt)?;
    if !reader.is_empty() || owner.is_empty() || owner.len() > 128 {
        return Err(Error::Corrupt);
    }
    Ok(owner.eq_ignore_ascii_case(object).then_some(until))
}

pub(crate) fn check(directory: &[u16], object: &str) -> Result<Option<DateTime>, Error> {
    let _lock = SyncLock::acquire()?;
    if !peek_sync_checked(directory)?.owned_by(object) {
        return Err(Error::Corrupt);
    }
    deadline(directory, object)
}

pub(crate) fn raise(directory: &[u16], object: &str, until: DateTime) -> Result<(), Error> {
    let _lock = SyncLock::acquire()?;
    if object.is_empty() || object.len() > 128 || !peek_sync_checked(directory)?.owned_by(object) {
        return Err(Error::Corrupt);
    }
    if deadline(directory, object)?.is_some_and(|current| current >= until) {
        return Ok(());
    }
    let mut writer = Writer::default();
    writer.u8(1);
    writer.text(object);
    writer.i64(until.seconds());
    write_file(directory, StoreFile::CalendarCategoryWait, &writer.0)
}
