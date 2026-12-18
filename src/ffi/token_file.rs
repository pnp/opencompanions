#![allow(unsafe_code)]

use alloc::vec;
use alloc::vec::Vec;
use core::ptr;

use companion::token::{self, AccessToken, Error, MAX_TOKEN_BYTES, Secret};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, FILETIME, GENERIC_READ, GetLastError,
    HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_TYPE_DISK,
    GetFileInformationByHandle, GetFileSizeEx, GetFileType, OPEN_EXISTING, ReadFile,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

struct File(HANDLE);

impl Drop for File {
    fn drop(&mut self) {
        // SAFETY: This guard exclusively owns the synchronous file handle.
        unsafe { CloseHandle(self.0) };
    }
}

pub(super) fn path() -> Result<Vec<u16>, Error> {
    let mut path = vec![0_u16; 32_768];
    // SAFETY: Null selects this executable; the buffer holds the stated units.
    let length = unsafe { GetModuleFileNameW(ptr::null_mut(), path.as_mut_ptr(), 32_768) };
    let length = usize::try_from(length).map_err(|_| Error::Invalid)?;
    if length == 0 || length >= path.len() {
        return Err(Error::Invalid);
    }
    path.truncate(length);
    let end = path
        .iter()
        .rposition(|unit| *unit == u16::from(b'\\'))
        .ok_or(Error::Invalid)?;
    path.truncate(end);
    path.extend(r"\graph.token".encode_utf16().chain(Some(0)));
    if path.len() > 32_768 {
        return Err(Error::Invalid);
    }
    Ok(path)
}

pub(super) fn load() -> Result<AccessToken, Error> {
    let mut now = FILETIME::default();
    // SAFETY: The output is writable for the duration of this call.
    unsafe { GetSystemTimeAsFileTime(&raw mut now) };
    let ticks = (u64::from(now.dwHighDateTime) << 32) | u64::from(now.dwLowDateTime);
    let now = ticks
        .checked_sub(116_444_736_000_000_000)
        .ok_or(Error::Invalid)?
        / 10_000_000;
    read(&path()?, now)
}

pub(super) fn read(path: &[u16], now: u64) -> Result<AccessToken, Error> {
    if path.len() > 32_768 || path.last() != Some(&0) || path[..path.len() - 1].contains(&0) {
        return Err(Error::Invalid);
    }
    // SAFETY: The validated path is NUL-terminated. Opening is synchronous,
    // read-only, and does not follow a reparse point at the token file.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ,
            ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        // SAFETY: Read immediately after the failed open, on the same thread.
        return Err(match unsafe { GetLastError() } {
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Error::Unavailable,
            _ => Error::Invalid,
        });
    }
    let file = File(handle);
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut size = 0_i64;
    // SAFETY: The guard owns the handle and both output structures are writable.
    if unsafe {
        GetFileType(file.0) != FILE_TYPE_DISK
            || GetFileInformationByHandle(file.0, &raw mut info) == 0
            || GetFileSizeEx(file.0, &raw mut size) == 0
    } || info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) != 0
    {
        return Err(Error::Invalid);
    }
    let size = usize::try_from(size).map_err(|_| Error::Invalid)?;
    if size == 0 || size > MAX_TOKEN_BYTES + 8 {
        return Err(Error::Invalid);
    }
    let mut bytes = Secret(vec![0; size]);
    let mut position = 0;
    while position < size {
        let remaining = u32::try_from(size - position).map_err(|_| Error::Invalid)?;
        let mut read = 0;
        // SAFETY: The handle is synchronous, the remaining buffer is writable,
        // and `read` receives the initialized byte count.
        if unsafe {
            ReadFile(
                file.0,
                bytes[position..].as_mut_ptr(),
                remaining,
                &raw mut read,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(Error::Invalid);
        }
        let read = usize::try_from(read).map_err(|_| Error::Invalid)?;
        if read == 0 || read > size - position {
            return Err(Error::Invalid);
        }
        position += read;
    }
    token::from_file(core::mem::take(&mut bytes.0), now)
}
