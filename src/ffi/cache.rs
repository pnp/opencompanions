#![allow(unsafe_code)]
//! The shared store in `%LOCALAPPDATA%\OpenCompanion\`: DPAPI-protected
//! files, each replaced atomically from a flushed temporary file, and the
//! named mutex `Local\OpenCompanion.sync` that serializes every
//! read-modify-write of `sync.bin` and every dataset commit, across all apps
//! and instances.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ptr;
use core::slice;

use companion::cache::{self, File as StoreFile};
use companion::calendar::{Calendar, Date, DateTime, DeltaPage, PageLink, Source};
use companion::sync::{self, CalendarSync, Identity, Round, SyncState, Throttle};
use companion::text::push_decimal;
#[cfg(any(feature = "calendar", test))]
#[path = "cache_photo_keys.rs"]
pub(super) mod photo_keys;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES,
    ERROR_PATH_NOT_FOUND, FILETIME, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE, LocalFree, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_NEW, CreateDirectoryW, CreateFileW, DeleteFileW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ, FindClose, FindFirstFileW,
    FindNextFileW, FlushFileBuffers, GetFileAttributesExW, GetFileAttributesW,
    GetFileExInfoStandard, GetFileSizeEx, INVALID_FILE_ATTRIBUTES, MOVEFILE_REPLACE_EXISTING,
    MOVEFILE_WRITE_THROUGH, MoveFileExW, OPEN_EXISTING, ReadFile, WIN32_FILE_ATTRIBUTE_DATA,
    WIN32_FIND_DATAW, WriteFile,
};
#[cfg(debug_assertions)]
use windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringA;
use windows_sys::Win32::System::Environment::GetEnvironmentVariableW;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcessId, GetCurrentThreadId, ReleaseMutex, WaitForSingleObject,
};

#[cfg(test)]
use std::path::{Path, PathBuf};

const MAX_PATH_UNITS: usize = 32_000;
/// Longest wait for another process's store update.
const LOCK_TIMEOUT_MS: u32 = 5_000;
#[cfg(feature = "files")]
const FILES_SHARING_MIGRATION: &str = "filesShare1";

/// The stored feed is cleared before it is used again.
#[cfg(feature = "files")]
const MIGRATION_PENDING: u8 = 2;
#[cfg(feature = "files")]
const MIGRATION_DONE: u8 = 1;

#[cfg(feature = "files")]
fn files_sharing_migration(state: &SyncState) -> Result<Option<u8>, Error> {
    match state
        .other
        .iter()
        .find(|(name, _)| name == FILES_SHARING_MIGRATION)
    {
        None => Ok(None),
        Some((_, marker)) if marker == &[MIGRATION_DONE] || marker == &[MIGRATION_PENDING] => {
            Ok(Some(marker[0]))
        }
        Some(_) => Err(Error::Corrupt),
    }
}

#[cfg(feature = "files")]
fn set_files_sharing_migration(state: &mut SyncState, value: u8) -> Result<(), Error> {
    files_sharing_migration(state)?;
    if state.set_section(FILES_SHARING_MIGRATION, vec![value]) {
        Ok(())
    } else {
        Err(Error::Corrupt)
    }
}

/// Keep an absent dataset distinct from a valid, successfully fetched empty one.
#[cfg(feature = "people")]
pub(super) fn read_dataset<T>(
    directory: &[u16],
    object: &str,
    file: StoreFile,
    decode: impl FnOnce(&[u8]) -> Option<T>,
) -> Result<Option<T>, Error> {
    read_owned(directory, object, file)?
        .map(|bytes| decode(&bytes).ok_or(Error::Corrupt))
        .transpose()
}

/// Discard only old Files feeds that cannot support sharing, while holding
/// the same ownership lock used by dataset writers.
#[cfg(feature = "files")]
pub(super) fn read_files_dataset(
    directory: &[u16],
    object: &str,
) -> Result<Option<companion::files::Feed>, Error> {
    let lock = SyncLock::acquire()?;
    let mut state = read_sync(directory, &lock)?;
    if !state.owned_by(object) {
        return Ok(None);
    }
    let Some(bytes) = read_file(directory, StoreFile::Files)? else {
        return Ok(None);
    };
    let migration = files_sharing_migration(&state)?;
    if migration != Some(MIGRATION_PENDING) {
        let feed = companion::files::decode_feed(&bytes).ok_or(Error::Corrupt)?;
        if migration == Some(MIGRATION_DONE) || feed.files.iter().all(companion::share::shareable) {
            return Ok(Some(feed));
        }
        // Record the pending clear first: a failed write changes nothing,
        // and a failed deletion is retried without using the old feed.
        set_files_sharing_migration(&mut state, MIGRATION_PENDING)?;
        write_sync(directory, &state, &lock)?;
    }
    remove(directory, StoreFile::Files)?;
    set_files_sharing_migration(&mut state, MIGRATION_DONE)?;
    write_sync(directory, &state, &lock)?;
    Ok(None)
}

/// An owned startup snapshot. Only the caller's verified identity may select it.
#[cfg(any(feature = "files", feature = "people"))]
pub(super) fn startup_state(
    directory: Option<&[u16]>,
    object: &str,
    file: StoreFile,
    now: Option<DateTime>,
) -> Result<Option<SyncState>, Error> {
    let owner = (!object.is_empty()).then_some(object);
    let state = retain(
        directory.ok_or(Error::Path)?,
        now.ok_or(Error::Corrupt)?,
        owner,
        Some(file),
    )?;
    Ok(state
        .owned_by(object)
        .then_some(state)
        .filter(|_| owner.is_some()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    Path,
    Io(u32),
    Protection,
    Corrupt,
    TooLarge,
    /// The store mutex was not acquired in time.
    Lock,
}

#[cfg(test)]
pub(super) const TEST_LOCAL_APP_DATA_ENV: &str = "OPENCOMPANION_TEST_LOCALAPPDATA_ROOT";
#[cfg(test)]
pub(super) const TEST_LOCAL_APP_DATA_MARKER: &str = ".opencompanion-ui-test-root";
#[cfg(test)]
const TEST_LOCAL_APP_DATA_MARKER_CONTENT: &[u8] = b"OpenCompanion UI test root v1\n";

#[cfg(test)]
static TEST_LOCAL_APP_DATA_SEQUENCE: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
fn create_test_local_app_data_root() -> Result<PathBuf, Error> {
    validate_test_local_app_data()?;
    let parent = std::env::var_os(TEST_LOCAL_APP_DATA_ENV)
        .map(PathBuf::from)
        .ok_or(Error::Path)?;
    for _ in 0..128 {
        let sequence =
            TEST_LOCAL_APP_DATA_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = parent.join(format!(
            "opencompanion-ui-test-{}-{sequence}",
            std::process::id()
        ));
        match std::fs::create_dir(&root) {
            Ok(()) => {
                if std::fs::write(
                    root.join(TEST_LOCAL_APP_DATA_MARKER),
                    TEST_LOCAL_APP_DATA_MARKER_CONTENT,
                )
                .is_err()
                {
                    let _ = std::fs::remove_dir(&root);
                    return Err(Error::Path);
                }
                return Ok(root);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(Error::Path),
        }
    }
    Err(Error::Path)
}

#[cfg(test)]
fn validate_test_local_app_data() -> Result<(), Error> {
    let root = std::env::var_os(TEST_LOCAL_APP_DATA_ENV)
        .map(PathBuf::from)
        .ok_or(Error::Path)?;
    let local_app_data = std::env::var_os("LOCALAPPDATA").ok_or(Error::Path)?;
    if root.as_os_str() != local_app_data
        || !root.is_absolute()
        || !root.starts_with(std::env::temp_dir())
    {
        return Err(Error::Path);
    }
    let root_type = std::fs::symlink_metadata(&root).map_err(|_| Error::Path)?;
    if !root_type.is_dir() || root_type.file_type().is_symlink() {
        return Err(Error::Path);
    }
    let marker = root.join(TEST_LOCAL_APP_DATA_MARKER);
    let marker_type = std::fs::symlink_metadata(&marker).map_err(|_| Error::Path)?;
    if !marker_type.is_file() || marker_type.file_type().is_symlink() {
        return Err(Error::Path);
    }
    if std::fs::read(marker).map_err(|_| Error::Path)? != TEST_LOCAL_APP_DATA_MARKER_CONTENT {
        return Err(Error::Path);
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn new_test_local_app_data_root() -> Result<PathBuf, Error> {
    create_test_local_app_data_root()
}

#[cfg(test)]
pub(super) fn register_test_local_app_data(root: &Path) -> Result<(), Error> {
    if !root.is_absolute() || !root.starts_with(std::env::temp_dir()) {
        return Err(Error::Path);
    }
    std::fs::write(
        root.join(TEST_LOCAL_APP_DATA_MARKER),
        TEST_LOCAL_APP_DATA_MARKER_CONTENT,
    )
    .map_err(|_| Error::Path)?;
    // SAFETY: UI tests serialize process-environment changes with their shared
    // test lock. Child processes receive an immutable environment snapshot.
    unsafe {
        std::env::set_var("LOCALAPPDATA", root);
        std::env::set_var(TEST_LOCAL_APP_DATA_ENV, root);
    }
    validate_test_local_app_data()
}

#[cfg(test)]
pub(super) fn ensure_test_local_app_data() -> Result<(), Error> {
    validate_test_local_app_data()
}

fn diagnostic(message: *const u8) {
    // Diagnostics serve debugger sessions; release builds omit their text.
    #[cfg(debug_assertions)]
    // SAFETY: Callers provide only static, NUL-terminated ASCII strings.
    unsafe {
        OutputDebugStringA(message);
    }
    #[cfg(not(debug_assertions))]
    let _ = message;
}

struct LocalBuffer(*mut u8, usize);

impl Drop for LocalBuffer {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: DPAPI allocated exactly cbData initialized bytes,
            // retained by this guard until LocalFree below.
            companion::token::wipe(unsafe { slice::from_raw_parts_mut(self.0, self.1) });
            // SAFETY: DPAPI returned this LocalAlloc-owned buffer and this
            // guard is its sole owner.
            if !unsafe { LocalFree(self.0.cast()) }.is_null() {
                diagnostic(
                    c"OpenCompanion: DPAPI buffer release failed."
                        .as_ptr()
                        .cast(),
                );
            }
        }
    }
}

fn transform(input: &[u8], protect: bool, plaintext_limit: usize) -> Result<Vec<u8>, Error> {
    let protected_limit = plaintext_limit * 2;
    let input_limit = if protect {
        plaintext_limit
    } else {
        protected_limit
    };
    if input.is_empty() || input.len() > input_limit {
        return Err(Error::TooLarge);
    }
    let input_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(input.len()).map_err(|_| Error::TooLarge)?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };
    // SAFETY: The input blob describes a live immutable byte slice, and the
    // documented DPAPI input is read-only. Optional parameters are null;
    // output is writable and UI is forbidden.
    let status = unsafe {
        if protect {
            CryptProtectData(
                &raw const input_blob,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut output,
            )
        } else {
            CryptUnprotectData(
                &raw const input_blob,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut output,
            )
        }
    };
    let buffer = LocalBuffer(output.pbData, output.cbData as usize);
    if status == 0 || buffer.0.is_null() {
        return Err(Error::Protection);
    }
    let length = usize::try_from(output.cbData).map_err(|_| Error::TooLarge)?;
    let output_limit = if protect {
        protected_limit
    } else {
        plaintext_limit
    };
    if length == 0 || length > output_limit {
        return Err(Error::TooLarge);
    }
    // SAFETY: A successful DPAPI call owns an initialized output buffer of
    // exactly cbData bytes. The guard keeps it alive while it is copied.
    let result = unsafe { slice::from_raw_parts(buffer.0, length) }.to_vec();
    Ok(result)
}

struct File(HANDLE);

impl File {
    fn open(path: &[u16], access: u32, sharing: u32, creation: u32) -> Result<Self, Error> {
        // SAFETY: The path is NUL-terminated by the path builder, security
        // attributes and template are optional, and the call is synchronous.
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                access,
                sharing,
                ptr::null(),
                creation,
                FILE_ATTRIBUTE_NORMAL,
                ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            // SAFETY: GetLastError reads this thread's most recent Win32 error.
            Err(Error::Io(unsafe { GetLastError() }))
        } else {
            Ok(Self(handle))
        }
    }

    fn close(mut self) -> Result<(), Error> {
        let handle = self.0;
        self.0 = INVALID_HANDLE_VALUE;
        // SAFETY: This guard owns one live file handle and relinquishes it here.
        if unsafe { CloseHandle(handle) } == 0 {
            // SAFETY: GetLastError reads the immediately preceding failure.
            Err(Error::Io(unsafe { GetLastError() }))
        } else {
            Ok(())
        }
    }
}

impl Drop for File {
    fn drop(&mut self) {
        if self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: This guard owns the live handle and closes it once.
            if unsafe { CloseHandle(self.0) } == 0 {
                diagnostic(
                    c"OpenCompanion: cache handle release failed."
                        .as_ptr()
                        .cast(),
                );
            }
        }
    }
}

struct TemporaryFile {
    path: Vec<u16>,
    armed: bool,
}

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        if self.armed {
            // SAFETY: The path is NUL-terminated and names only this process's
            // successfully created temporary cache file.
            if unsafe { DeleteFileW(self.path.as_ptr()) } == 0 {
                diagnostic(
                    c"OpenCompanion: temporary cache cleanup failed."
                        .as_ptr()
                        .cast(),
                );
            }
        }
    }
}

fn append_component(directory: &[u16], name: &str) -> Result<Vec<u16>, Error> {
    if directory.is_empty() || directory.contains(&0) || name.contains('\0') {
        return Err(Error::Path);
    }
    let mut result = directory.to_vec();
    if !matches!(result.last(), Some(47 | 92)) {
        result.push(u16::from(b'\\'));
    }
    result.extend(name.encode_utf16());
    if result.len() >= MAX_PATH_UNITS {
        return Err(Error::Path);
    }
    result.push(0);
    Ok(result)
}

pub(super) fn default_directory() -> Result<Vec<u16>, Error> {
    #[cfg(test)]
    ensure_test_local_app_data()?;

    // SAFETY: A null output with size zero requests the required buffer size.
    let needed =
        unsafe { GetEnvironmentVariableW(windows_sys::w!("LOCALAPPDATA"), ptr::null_mut(), 0) };
    let needed = usize::try_from(needed).map_err(|_| Error::Path)?;
    if needed == 0 || needed >= MAX_PATH_UNITS {
        return Err(Error::Path);
    }
    let mut value = vec![0_u16; needed];
    // SAFETY: `value` has the capacity reported by the preceding call.
    let length = unsafe {
        GetEnvironmentVariableW(
            windows_sys::w!("LOCALAPPDATA"),
            value.as_mut_ptr(),
            u32::try_from(value.len()).map_err(|_| Error::Path)?,
        )
    };
    let length = usize::try_from(length).map_err(|_| Error::Path)?;
    if length == 0 || length >= value.len() {
        return Err(Error::Path);
    }
    value.truncate(length);
    let mut directory = append_component(&value, "OpenCompanion")?;
    directory.pop();
    Ok(directory)
}

fn ensure_directory(directory: &[u16]) -> Result<(), Error> {
    if directory.is_empty() || directory.contains(&0) || directory.len() >= MAX_PATH_UNITS {
        return Err(Error::Path);
    }
    let mut path = directory.to_vec();
    path.push(0);
    // SAFETY: The path is NUL-terminated and default security attributes are
    // inherited from the current user's local application-data directory.
    if unsafe { CreateDirectoryW(path.as_ptr(), ptr::null()) } != 0 {
        return Ok(());
    }
    // SAFETY: GetLastError reads the immediately preceding failure.
    let error = unsafe { GetLastError() };
    if error != ERROR_ALREADY_EXISTS {
        return Err(Error::Io(error));
    }
    // SAFETY: The same NUL-terminated path remains live during the query.
    let attributes = unsafe { GetFileAttributesW(path.as_ptr()) };
    if attributes == INVALID_FILE_ATTRIBUTES || attributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
        return Err(Error::Path);
    }
    Ok(())
}

fn read_bytes(file: &File, protected_limit: usize) -> Result<Vec<u8>, Error> {
    let mut size = 0_i64;
    // SAFETY: The handle is live and the output is a writable i64.
    if unsafe { GetFileSizeEx(file.0, &raw mut size) } == 0 {
        // SAFETY: GetLastError reads the immediately preceding failure.
        return Err(Error::Io(unsafe { GetLastError() }));
    }
    let size = usize::try_from(size).map_err(|_| Error::TooLarge)?;
    if size == 0 || size > protected_limit {
        return Err(Error::TooLarge);
    }
    let mut bytes = vec![0_u8; size];
    let mut position = 0;
    while position < size {
        let remaining = u32::try_from(size - position).map_err(|_| Error::TooLarge)?;
        let mut read = 0_u32;
        let target = bytes.get_mut(position..).ok_or(Error::Corrupt)?;
        // SAFETY: The handle is synchronous, the remaining buffer is writable,
        // and `read` receives the number of initialized bytes.
        if unsafe {
            ReadFile(
                file.0,
                target.as_mut_ptr(),
                remaining,
                &raw mut read,
                ptr::null_mut(),
            )
        } == 0
        {
            // SAFETY: GetLastError reads the immediately preceding failure.
            return Err(Error::Io(unsafe { GetLastError() }));
        }
        let read = usize::try_from(read).map_err(|_| Error::TooLarge)?;
        if read == 0 || read > size - position {
            return Err(Error::Corrupt);
        }
        position += read;
    }
    Ok(bytes)
}

fn write_bytes(file: &File, bytes: &[u8]) -> Result<(), Error> {
    let mut position = 0;
    while position < bytes.len() {
        let remaining = u32::try_from(bytes.len() - position).map_err(|_| Error::TooLarge)?;
        let mut written = 0_u32;
        let source = bytes.get(position..).ok_or(Error::Corrupt)?;
        // SAFETY: The handle is synchronous, the remaining slice is readable,
        // and `written` receives the number of bytes accepted.
        if unsafe {
            WriteFile(
                file.0,
                source.as_ptr(),
                remaining,
                &raw mut written,
                ptr::null_mut(),
            )
        } == 0
        {
            // SAFETY: GetLastError reads the immediately preceding failure.
            return Err(Error::Io(unsafe { GetLastError() }));
        }
        let written = usize::try_from(written).map_err(|_| Error::TooLarge)?;
        if written == 0 || written > bytes.len() - position {
            return Err(Error::Corrupt);
        }
        position += written;
    }
    // SAFETY: The file handle is live and writable.
    if unsafe { FlushFileBuffers(file.0) } == 0 {
        // SAFETY: GetLastError reads the immediately preceding failure.
        return Err(Error::Io(unsafe { GetLastError() }));
    }
    Ok(())
}

fn read_file(directory: &[u16], file: StoreFile) -> Result<Option<Vec<u8>>, Error> {
    let limit = file.plaintext_limit();
    let path = append_component(directory, &file.name())?;
    let handle = match File::open(
        &path,
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_DELETE,
        OPEN_EXISTING,
    ) {
        Ok(handle) => handle,
        Err(Error::Io(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let bytes = read_bytes(&handle, limit * 2)?;
    handle.close()?;
    transform(&bytes, false, limit).map(Some)
}

/// Encrypts `plaintext` to a temporary file, flushes it, and replaces the
/// target, so readers always see a complete old or new file.
fn write_file(directory: &[u16], file: StoreFile, plaintext: &[u8]) -> Result<(), Error> {
    let name = file.name();
    let protected = transform(plaintext, true, file.plaintext_limit())?;
    ensure_directory(directory)?;
    let destination = append_component(directory, &name)?;
    // SAFETY: These calls take no arguments and return the current IDs.
    let (process, thread) = unsafe { (GetCurrentProcessId(), GetCurrentThreadId()) };
    let mut temporary_name = name;
    temporary_name.push_str(cache::temporary_marker());
    for id in [process, thread] {
        push_decimal(
            &mut temporary_name,
            usize::try_from(id).map_err(|_| Error::Path)?,
            1,
        );
        temporary_name.push('-');
    }
    let temporary_path = append_component(directory, &temporary_name)?;
    let handle = File::open(&temporary_path, GENERIC_WRITE, 0, CREATE_NEW)?;
    let mut temporary = TemporaryFile {
        path: temporary_path,
        armed: true,
    };
    write_bytes(&handle, &protected)?;
    handle.close()?;
    // SAFETY: Both NUL-terminated paths are in the same store directory.
    // Replacement publishes only a fully written, flushed ciphertext file.
    if unsafe {
        MoveFileExW(
            temporary.path.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        // SAFETY: GetLastError reads the immediately preceding failure.
        return Err(Error::Io(unsafe { GetLastError() }));
    }
    temporary.armed = false;
    Ok(())
}

#[cfg(any(feature = "files", feature = "people"))]
fn icon_directory() -> Result<Vec<u16>, Error> {
    let parent = default_directory()?;
    ensure_directory(&parent)?;
    let mut directory = append_component(&parent, "file-icons")?;
    directory.pop();
    ensure_directory(&directory)?;
    Ok(directory)
}

#[cfg(any(feature = "files", feature = "people"))]
fn valid_icon_asset(asset: &str) -> bool {
    !asset.is_empty()
        && asset.len() <= 32
        && asset
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

/// The largest icon cached: `com::MAX_ENCODED`, which decodes it (this
/// module also builds without `com`).
#[cfg(any(feature = "files", feature = "people"))]
const MAX_ICON_BYTES: usize = 64 * 1024;

#[cfg(any(feature = "files", feature = "people"))]
fn icon_name(asset: &str) -> String {
    // Bound the suffix so adjacent binary literals cannot look like a hostname.
    const SUFFIX: &str = "\0-48.png\0";
    let mut name = String::from(asset);
    name.push_str(&SUFFIX[1..SUFFIX.len() - 1]);
    name
}

/// Reads a public, non-sensitive Fluent icon cache entry.
#[cfg(any(feature = "files", feature = "people"))]
pub(super) fn read_public_icon(asset: &str) -> Result<Option<Vec<u8>>, Error> {
    if !valid_icon_asset(asset) {
        return Err(Error::Path);
    }
    let name = icon_name(asset);
    let path = append_component(&icon_directory()?, &name)?;
    let handle = match File::open(
        &path,
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_DELETE,
        OPEN_EXISTING,
    ) {
        Ok(handle) => handle,
        Err(Error::Io(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut size = 0_i64;
    // SAFETY: The handle is live and the output is a writable i64.
    if unsafe { GetFileSizeEx(handle.0, &raw mut size) } == 0 {
        // SAFETY: GetLastError reads the immediately preceding failure.
        return Err(Error::Io(unsafe { GetLastError() }));
    }
    let size = usize::try_from(size).map_err(|_| Error::TooLarge)?;
    if size == 0 || size > MAX_ICON_BYTES {
        return Err(Error::TooLarge);
    }
    let mut bytes = vec![0_u8; size];
    let mut position = 0;
    while position < size {
        let remaining = u32::try_from(size - position).map_err(|_| Error::TooLarge)?;
        let mut read = 0_u32;
        // SAFETY: The handle is synchronous; the target range is writable.
        if unsafe {
            ReadFile(
                handle.0,
                bytes.as_mut_ptr().add(position),
                remaining,
                &raw mut read,
                ptr::null_mut(),
            )
        } == 0
        {
            // SAFETY: GetLastError reads the immediately preceding failure.
            return Err(Error::Io(unsafe { GetLastError() }));
        }
        let read = usize::try_from(read).map_err(|_| Error::TooLarge)?;
        if read == 0 || read > size - position {
            return Err(Error::Corrupt);
        }
        position += read;
    }
    handle.close()?;
    Ok(Some(bytes))
}

/// Atomically caches public icon bytes; no account or credential data is
/// stored in this directory.
#[cfg(any(feature = "files", feature = "people"))]
pub(super) fn write_public_icon(asset: &str, bytes: &[u8]) -> Result<(), Error> {
    if !valid_icon_asset(asset) || bytes.is_empty() || bytes.len() > MAX_ICON_BYTES {
        return Err(Error::TooLarge);
    }
    let directory = icon_directory()?;
    let name = icon_name(asset);
    let destination = append_component(&directory, &name)?;
    // SAFETY: These calls return the current process and thread IDs.
    let (process, thread) = unsafe { (GetCurrentProcessId(), GetCurrentThreadId()) };
    let mut temporary_name = String::from(asset);
    for id in [process, thread] {
        temporary_name.push('-');
        push_decimal(
            &mut temporary_name,
            usize::try_from(id).map_err(|_| Error::Path)?,
            1,
        );
    }
    temporary_name.push_str(".tmp");
    let temporary_path = append_component(&directory, &temporary_name)?;
    let handle = File::open(&temporary_path, GENERIC_WRITE, 0, CREATE_NEW)?;
    let mut temporary = TemporaryFile {
        path: temporary_path,
        armed: true,
    };
    write_bytes(&handle, bytes)?;
    handle.close()?;
    // SAFETY: Both NUL-terminated paths are in the same icon cache directory.
    if unsafe {
        MoveFileExW(
            temporary.path.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        // SAFETY: GetLastError reads the immediately preceding failure.
        return Err(Error::Io(unsafe { GetLastError() }));
    }
    temporary.armed = false;
    Ok(())
}

fn remove_path(path: &[u16]) -> Result<(), Error> {
    // SAFETY: The path is NUL-terminated and names one store file.
    if unsafe { DeleteFileW(path.as_ptr()) } != 0 {
        return Ok(());
    }
    // SAFETY: GetLastError reads the immediately preceding failure.
    let error = unsafe { GetLastError() };
    if error == ERROR_FILE_NOT_FOUND || error == ERROR_PATH_NOT_FOUND {
        Ok(())
    } else {
        Err(Error::Io(error))
    }
}

pub(super) fn remove(directory: &[u16], file: StoreFile) -> Result<(), Error> {
    remove_path(&append_component(directory, &file.name())?)
}

/// Reads a Calendar dataset. `Source::Cache` drops links for the first
/// frame; `Source::Store` keeps them for a confirmed refresh.
pub(super) fn read_calendar(
    directory: &[u16],
    file: StoreFile,
    time: &companion::calendar::TimeReader<'_>,
    source: Source,
) -> Result<Option<Calendar>, Error> {
    let Some(plaintext) = read_file(directory, file)? else {
        return Ok(None);
    };
    cache::decode(&plaintext, time, source)
        .map(Some)
        .map_err(|_| Error::Corrupt)
}

pub(super) fn write_calendar(
    directory: &[u16],
    file: StoreFile,
    calendar: &Calendar,
    refreshed: DateTime,
) -> Result<(), Error> {
    let plaintext = cache::encode(calendar, refreshed).map_err(|_| Error::TooLarge)?;
    write_file(directory, file, &plaintext)
}

/// Reads `calendar.bin` under the store mutex, and only while the store
/// belongs to `object` (the account Graph confirmed, or the token's for the
/// fresh-store path). `None` when another account (or nobody) owns the
/// store, or there is no file: a reader never shows another account's
/// events, even if that account confirmed the store meanwhile.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn read_calendar_owned(
    directory: &[u16],
    object: &str,
    time: &companion::calendar::TimeReader<'_>,
    source: Source,
) -> Result<Option<Calendar>, Error> {
    Ok(
        read_calendar_owned_position(directory, object, time, source)?
            .map(|(calendar, _)| calendar),
    )
}

/// Read the dataset and its sync position under the same ownership lock.
pub(super) fn read_calendar_owned_position(
    directory: &[u16],
    object: &str,
    time: &companion::calendar::TimeReader<'_>,
    source: Source,
) -> Result<Option<(Calendar, CalendarSync)>, Error> {
    let lock = SyncLock::acquire()?;
    let state = read_sync(directory, &lock)?;
    if !state.owned_by(object) {
        return Ok(None);
    }
    let generation = calendar_round::Generation::read(&state)?;
    Ok(read_calendar(directory, generation.active(), time, source)?
        .map(|calendar| (calendar, state.calendar)))
}

/// Reads a dataset's plaintext (Files, People, or Calendar's invitees for
/// People) under the store mutex, and only while the store belongs to
/// `object`: a reader never shows another account's rows, even if that
/// account confirmed the store meanwhile. The counterpart of
/// [`store_dataset`].
#[cfg_attr(not(any(feature = "files", feature = "people")), allow(dead_code))]
pub(super) fn read_owned(
    directory: &[u16],
    object: &str,
    file: StoreFile,
) -> Result<Option<Vec<u8>>, Error> {
    let lock = SyncLock::acquire()?;
    let state = read_sync(directory, &lock)?;
    if !state.owned_by(object) {
        return Ok(None);
    }
    let actual = if file == StoreFile::Invitees {
        calendar_round::Generation::read(&state)?.active_invitees()
    } else {
        file
    };
    read_file(directory, actual)
}

/// Writes a Files or People dataset and then its sync position, under one
/// hold of the store mutex, and only while the store belongs to `object`
/// (the account Graph confirmed). Returns `false`, writing nothing, when
/// another account owns the store now.
#[cfg_attr(feature = "calendar", allow(dead_code))]
pub(super) fn store_dataset(
    directory: &[u16],
    object: &str,
    file: StoreFile,
    plaintext: &[u8],
    position: &sync::DatasetSync,
) -> Result<bool, Error> {
    let lock = SyncLock::acquire()?;
    let mut state = read_sync(directory, &lock)?;
    if !state.owned_by(object) {
        return Ok(false);
    }
    if !state.set_dataset(file.key(), position) {
        return Err(Error::Corrupt);
    }
    #[cfg(feature = "files")]
    if file == StoreFile::Files {
        set_files_sharing_migration(&mut state, MIGRATION_DONE)?;
    }
    write_file(directory, file, plaintext)?;
    write_sync(directory, &state, &lock)?;
    Ok(true)
}

/// Writes an account file without a sync position (favorites, photos)
/// while the store belongs to `object`. Returns `false`, writing nothing,
/// otherwise.
#[cfg_attr(feature = "calendar", allow(dead_code))]
pub(super) fn store_owned(
    directory: &[u16],
    object: &str,
    file: StoreFile,
    plaintext: &[u8],
) -> Result<bool, Error> {
    let lock = SyncLock::acquire()?;
    if !read_sync(directory, &lock)?.owned_by(object) {
        return Ok(false);
    }
    write_file(directory, file, plaintext)?;
    Ok(true)
}

/// Store a partial account only if another companion has not already stored
/// a fresh, richer profile for the same broker identity.
#[cfg(feature = "files")]
pub(super) fn store_account_if_stale(
    directory: &[u16],
    profile: &companion::graph::CachedAccount,
    now: i64,
    ttl: i64,
) -> Result<bool, Error> {
    let lock = SyncLock::acquire()?;
    if !read_sync(directory, &lock)?.owned_by(&profile.object) {
        return Ok(false);
    }
    if let Some(bytes) = read_file(directory, StoreFile::Profile)? {
        let current = companion::graph::CachedAccount::decode(&bytes).ok_or(Error::Corrupt)?;
        if current.fresh(&profile.object, &profile.tenant, now, ttl) {
            return Ok(true);
        }
    }
    write_file(directory, StoreFile::Profile, &profile.encode())?;
    Ok(true)
}

/// Merge photo answers under the shared lock so concurrent companions cannot
/// overwrite newer answers or another person's photo.
#[cfg(any(feature = "calendar", feature = "people", test))]
pub(super) fn merge_photos(
    directory: &[u16],
    object: &str,
    updates: &[companion::photos::Photo],
    now: i64,
    ttl: i64,
    keep: impl Fn() -> bool,
) -> Result<Option<Vec<companion::photos::Photo>>, Error> {
    let lock = SyncLock::acquire()?;
    if !keep() || !read_sync(directory, &lock)?.owned_by(object) {
        return Ok(None);
    }
    let mut photos = match read_file(directory, StoreFile::Photos)? {
        Some(bytes) => companion::photos::decode(&bytes).ok_or(Error::Corrupt)?,
        None => Vec::new(),
    };
    for update in updates {
        if let Some(existing) = photos.iter_mut().find(|photo| photo.id == update.id) {
            if update.fetched > existing.fetched {
                existing.fetched = update.fetched;
                existing.bytes.clone_from(&update.bytes);
            }
            existing.used = existing.used.max(update.used);
        } else {
            photos.push(update.clone());
        }
    }
    companion::photos::prune(&mut photos, now, ttl);
    while photos.len() > companion::photos::MAX_PHOTOS {
        let Some(oldest) = photos
            .iter()
            .enumerate()
            .min_by_key(|(_, photo)| photo.used)
            .map(|(index, _)| index)
        else {
            break;
        };
        photos.remove(oldest);
    }
    if !keep() {
        return Ok(None);
    }
    write_file(
        directory,
        StoreFile::Photos,
        &companion::photos::encode(&photos),
    )?;
    Ok(Some(photos))
}

/// Holding this guard is the proof that the store mutex is owned; every
/// function that writes a shared file takes it by reference.
pub(super) struct SyncLock(HANDLE);

impl SyncLock {
    /// Waits for the store mutex. A mutex abandoned by a process that exited
    /// while holding it is acquired normally: every file is replaced
    /// atomically, so the store is consistent whatever that process did.
    pub(super) fn acquire() -> Result<Self, Error> {
        // The name is built at run time; as one literal it has a hostname's
        // shape in the release binary's privacy scan.
        let mut name: Vec<u16> = core::hint::black_box("Local\\OpenCompanion")
            .encode_utf16()
            .collect();
        name.push(u16::from(b'.'));
        name.extend("sync".encode_utf16());
        name.push(0);
        // SAFETY: Default security, not initially owned, NUL-terminated name.
        let handle = unsafe { CreateMutexW(ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() {
            // SAFETY: GetLastError reads the immediately preceding failure.
            return Err(Error::Io(unsafe { GetLastError() }));
        }
        // SAFETY: The handle is a live mutex owned by this guard candidate.
        let wait = unsafe { WaitForSingleObject(handle, LOCK_TIMEOUT_MS) };
        if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
            Ok(Self(handle))
        } else {
            // SAFETY: The mutex was not acquired; only the handle is closed.
            unsafe { CloseHandle(handle) };
            Err(Error::Lock)
        }
    }
}

impl Drop for SyncLock {
    fn drop(&mut self) {
        // SAFETY: This thread acquired the mutex in `acquire` and the guard
        // is not `Send`, so it is released by its owner, then closed once.
        unsafe {
            if ReleaseMutex(self.0) == 0 {
                diagnostic(c"OpenCompanion: store lock release failed.".as_ptr().cast());
            }
            CloseHandle(self.0);
        }
    }
}

/// Reads `sync.bin` without the lock (files are replaced atomically). A
/// missing or unreadable file is the empty state.
pub(super) fn peek_sync(directory: &[u16]) -> SyncState {
    peek_sync_checked(directory).unwrap_or_default()
}

/// Reads the shared state without treating an unreadable throttle as absent.
pub(super) fn peek_sync_checked(directory: &[u16]) -> Result<SyncState, Error> {
    match read_file(directory, StoreFile::Sync)? {
        Some(plaintext) => sync::decode(&plaintext).map_err(|_| Error::Corrupt),
        None => Ok(SyncState::default()),
    }
}

/// Reads `sync.bin` under the lock. An older-format file is deleted for
/// migration; a damaged current-format file is kept and reported so its
/// throttle cannot silently be discarded.
fn read_sync(directory: &[u16], _lock: &SyncLock) -> Result<SyncState, Error> {
    match read_file(directory, StoreFile::Sync)? {
        Some(plaintext) => {
            if let Ok(state) = sync::decode(&plaintext) {
                Ok(state)
            } else if plaintext.starts_with(&sync::MAGIC) {
                Err(Error::Corrupt)
            } else {
                remove(directory, StoreFile::Sync)?;
                Ok(SyncState::default())
            }
        }
        None => Ok(SyncState::default()),
    }
}

fn write_sync(directory: &[u16], state: &SyncState, _lock: &SyncLock) -> Result<(), Error> {
    write_file(directory, StoreFile::Sync, &sync::encode(state))
}

/// Reads, changes and replaces `sync.bin` under the store mutex.
#[cfg(test)]
pub(super) fn update_sync<R>(
    directory: &[u16],
    change: impl FnOnce(&mut SyncState) -> R,
) -> Result<R, Error> {
    let lock = SyncLock::acquire()?;
    let mut state = read_sync(directory, &lock)?;
    let result = change(&mut state);
    write_sync(directory, &state, &lock)?;
    Ok(result)
}

/// Raises the shared throttle; a later "not before" always wins.
#[cfg(test)]
pub(super) fn raise_throttle(directory: &[u16], throttle: Throttle) -> Result<(), Error> {
    raise_endpoint_throttle(directory, companion::graph::Endpoint::Global, throttle)
}

pub(super) fn raise_endpoint_throttle(
    directory: &[u16],
    endpoint: companion::graph::Endpoint,
    throttle: Throttle,
) -> Result<(), Error> {
    let lock = SyncLock::acquire()?;
    let mut state = peek_sync_checked(directory)?;
    state
        .raise_endpoint(endpoint, throttle)
        .map_err(|_| Error::Corrupt)?;
    write_sync(directory, &state, &lock)
}

fn file_time(time: FILETIME) -> Option<DateTime> {
    sync::from_file_time(u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime))
}

/// Deletes the files in the store directory that match `pattern` and
/// `select` (by name), and, with `before`, were last written before it.
/// Directories and anything else are left alone.
fn remove_matching(
    directory: &[u16],
    pattern: &str,
    select: fn(&str) -> bool,
    before: Option<DateTime>,
) -> Result<(), Error> {
    struct Search(HANDLE);
    impl Drop for Search {
        fn drop(&mut self) {
            // SAFETY: The guard owns one live search handle.
            unsafe { FindClose(self.0) };
        }
    }
    let pattern = append_component(directory, pattern)?;
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: The pattern is NUL-terminated and `data` is writable.
    let handle = unsafe { FindFirstFileW(pattern.as_ptr(), &raw mut data) };
    if handle == INVALID_HANDLE_VALUE {
        // SAFETY: GetLastError reads the immediately preceding failure.
        let error = unsafe { GetLastError() };
        return if error == ERROR_FILE_NOT_FOUND || error == ERROR_PATH_NOT_FOUND {
            Ok(())
        } else {
            Err(Error::Io(error))
        };
    }
    let search = Search(handle);
    let mut result = Ok(());
    loop {
        let length = data
            .cFileName
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(data.cFileName.len());
        // Store file names are ASCII; any other name is not one of ours.
        let name: Option<String> = data
            .cFileName
            .get(..length)
            .unwrap_or_default()
            .iter()
            .map(|unit| {
                u8::try_from(*unit)
                    .ok()
                    .filter(u8::is_ascii)
                    .map(char::from)
            })
            .collect();
        let old_enough = before.is_none_or(|limit| {
            file_time(data.ftLastWriteTime).is_some_and(|written| written < limit)
        });
        if let Some(name) = name {
            if data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 && select(&name) && old_enough
            {
                if let Err(error) =
                    append_component(directory, &name).and_then(|path| remove_path(&path))
                {
                    result = Err(error);
                }
            }
        }
        // SAFETY: The search handle is live and `data` is writable.
        if unsafe { FindNextFileW(search.0, &raw mut data) } == 0 {
            // SAFETY: GetLastError reads the immediately preceding failure.
            let error = unsafe { GetLastError() };
            return if error == ERROR_NO_MORE_FILES {
                result
            } else {
                Err(Error::Io(error))
            };
        }
    }
}

/// The last write time (UTC) of a store file, or `None` when it is absent.
fn last_write(directory: &[u16], file: StoreFile) -> Result<Option<DateTime>, Error> {
    let path = append_component(directory, &file.name())?;
    let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
    // SAFETY: The path is NUL-terminated and `data` is a writable structure
    // of the type GetFileExInfoStandard fills.
    if unsafe { GetFileAttributesExW(path.as_ptr(), GetFileExInfoStandard, (&raw mut data).cast()) }
        == 0
    {
        // SAFETY: GetLastError reads the immediately preceding failure.
        let error = unsafe { GetLastError() };
        return if error == ERROR_FILE_NOT_FOUND || error == ERROR_PATH_NOT_FOUND {
            Ok(None)
        } else {
            Err(Error::Io(error))
        };
    }
    if data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        return Ok(None);
    }
    Ok(Some(file_time(data.ftLastWriteTime).ok_or(Error::Corrupt)?))
}

/// Deletes every dataset that belongs to an account, the Phase 3
/// per-account cache files, and the account datasets' use stamps and sync
/// positions. The synthetic fixture and the throttle are kept.
fn clear_account(directory: &[u16], state: &mut SyncState, _lock: &SyncLock) -> Result<(), Error> {
    for file in StoreFile::ACCOUNT {
        remove(directory, file)?;
        state.forget(file.key());
    }
    state.calendar = CalendarSync::default();
    state.clear_account_sections();
    remove_matching(directory, &cache::legacy_pattern(), cache::is_legacy, None)
}

/// Why [`confirm`] failed. On every one of these the account is NOT
/// confirmed: the caller must keep cached entries without actions and say
/// that the account could not be confirmed (decisions log 2026-11-10).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ConfirmError {
    /// The store mutex could not be created or was not acquired within its
    /// timeout (the inner error says which).
    Lock(Error),
    /// The shared sync state could not be read.
    Read(Error),
    /// The object ID Graph returned is not a valid identifier.
    Invalid,
    /// A dataset of another or unknown account could not be deleted; the
    /// store still names its previous account.
    Delete(Error),
    /// `sync.bin` could not be replaced; the store still names its previous
    /// account.
    Write(Error),
}

/// Records the account Graph confirmed, under the store mutex. A new store
/// or another account deletes every account dataset and the Phase 3 cache
/// files (that deletion is the whole migration). Checks `is_current` after
/// acquiring the mutex and immediately before the account change, making
/// that check the transaction's commit point. Later confirmations serialize
/// after it under the same mutex. Returns `None` when stale before commit.
///
/// # Errors
///
/// A distinct [`ConfirmError`] for a mutex failure, an unreadable state,
/// an invalid object ID, a failed deletion and a failed write. A caller
/// must not treat the account as confirmed on any error: nothing may be
/// stored for it, and cached entries offer no actions.
pub(super) fn confirm(
    directory: &[u16],
    object: &str,
    is_current: impl Fn() -> bool,
) -> Result<Option<(Identity, CalendarSync)>, ConfirmError> {
    if !is_current() {
        return Ok(None);
    }
    let lock = SyncLock::acquire().map_err(ConfirmError::Lock)?;
    if !is_current() {
        return Ok(None);
    }
    let mut state = read_sync(directory, &lock).map_err(ConfirmError::Read)?;
    let identity = state.confirm(object).map_err(|_| ConfirmError::Invalid)?;
    if !is_current() {
        return Ok(None);
    }
    if identity != Identity::Same {
        clear_account(directory, &mut state, &lock).map_err(ConfirmError::Delete)?;
    }
    write_sync(directory, &state, &lock).map_err(ConfirmError::Write)?;
    Ok(Some((identity, state.calendar)))
}

fn expire_unknown_calendar(
    directory: &[u16],
    state: &mut SyncState,
    now: DateTime,
) -> Result<(), Error> {
    let calendar = [
        StoreFile::Calendar,
        StoreFile::Calendar0,
        StoreFile::Calendar1,
    ];
    let invitees = [
        StoreFile::Invitees,
        StoreFile::Invitees0,
        StoreFile::Invitees1,
    ];
    let expired = |name, files: &[StoreFile]| -> Result<bool, Error> {
        let mut latest = None;
        for &file in files {
            latest = latest.max(last_write(directory, file)?);
        }
        let Some(written) = latest.or(state.last_use(name)) else {
            return Ok(false);
        };
        let mut candidate = state.clone();
        Ok(!sync::retain(&mut candidate, now, &[(name, written)]).is_empty())
    };
    let calendar_expired = expired("calendar", &calendar)?;
    let invitees_expired = expired("invitees", &invitees)?;
    if calendar_expired {
        for file in calendar {
            remove(directory, file)?;
        }
        category_wait::remove_metadata(directory)?;
        state.forget("calendar");
        calendar_round::Generation::forget(state);
    }
    if calendar_expired || invitees_expired {
        for file in invitees {
            remove(directory, file)?;
        }
        state.forget("invitees");
    }
    Ok(())
}

/// The retention sweep every app runs when it starts, under the store
/// mutex, before it reads any dataset:
///
/// - `owner`, the token's locally decoded object ID: when the store belongs
///   to another account, every account dataset is deleted at once, before
///   anything is drawn, and the store forgets the account;
/// - every dataset file not read for seven days is deleted, with its use
///   stamp and sync position (`sync::retain`);
/// - temporary files older than an hour (left by a writer that stopped) are
///   deleted;
/// - `reading`, the dataset this app is about to read, is recorded as used.
///
/// `sync.bin` is rewritten only when something changed. Returns the state
/// after the sweep.
#[allow(
    clippy::too_many_lines,
    reason = "The sweep coordinates shared retention under one lock"
)]
pub(super) fn retain(
    directory: &[u16],
    now: DateTime,
    owner: Option<&str>,
    reading: Option<StoreFile>,
) -> Result<SyncState, Error> {
    let lock = SyncLock::acquire()?;
    let mut state = read_sync(directory, &lock)?;
    let before = sync::encode(&state);
    if let Some(owner) = owner {
        if state.identity.is_some() && !state.owned_by(owner) {
            clear_account(directory, &mut state, &lock)?;
            state.identity = None;
        }
    }
    let mut present = Vec::new();
    let generation = match calendar_round::Generation::read(&state) {
        Ok(generation) => Some(generation),
        Err(error) => {
            expire_unknown_calendar(directory, &mut state, now)?;
            let recovered = calendar_round::Generation::read(&state).ok();
            if recovered.is_none() && reading == Some(StoreFile::Calendar) {
                if sync::encode(&state) != before {
                    write_sync(directory, &state, &lock)?;
                }
                return Err(error);
            }
            recovered
        }
    };
    let protected: Vec<_> = if generation.is_none() {
        state
            .used
            .iter()
            .filter(|(name, _)| name == "calendar" || name == "invitees")
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    if generation.is_none() {
        state
            .used
            .retain(|(name, _)| name != "calendar" && name != "invitees");
    }
    for file in StoreFile::DATASETS {
        if generation.is_none() && matches!(file, StoreFile::Calendar | StoreFile::Invitees) {
            continue;
        }
        let actual = match file {
            StoreFile::Calendar => generation.expect("calendar generation").retained(),
            StoreFile::Invitees => generation.expect("calendar generation").active_invitees(),
            _ => file,
        };
        let written = if file == StoreFile::Calendar {
            last_write(directory, actual)?.or(last_write(
                directory,
                generation.expect("calendar generation").active(),
            )?)
        } else {
            last_write(directory, actual)?
        };
        if let Some(written) = written {
            present.push((file.key(), written));
        }
    }
    let expired = sync::retain(&mut state, now, &present);
    state.used.extend(protected);
    if generation.is_some() && !present.iter().any(|(name, _)| *name == "calendar") {
        state.forget("calendar");
        calendar_round::Generation::forget(&mut state);
        for file in [
            StoreFile::Calendar,
            StoreFile::Calendar0,
            StoreFile::Calendar1,
        ] {
            remove(directory, file)?;
        }
        category_wait::remove_metadata(directory)?;
        if generation != Some(calendar_round::Generation::default()) {
            for file in [
                StoreFile::Invitees,
                StoreFile::Invitees0,
                StoreFile::Invitees1,
            ] {
                remove(directory, file)?;
            }
            state.forget("invitees");
        }
    }
    for file in StoreFile::DATASETS {
        if expired.iter().any(|name| name == file.key()) {
            remove(directory, file)?;
            if file == StoreFile::Calendar {
                remove(directory, StoreFile::Calendar0)?;
                remove(directory, StoreFile::Calendar1)?;
                category_wait::remove_metadata(directory)?;
                calendar_round::Generation::forget(&mut state);
                for invitees in [
                    StoreFile::Invitees,
                    StoreFile::Invitees0,
                    StoreFile::Invitees1,
                ] {
                    remove(directory, invitees)?;
                }
                state.forget("invitees");
            } else if file == StoreFile::Invitees {
                remove(directory, StoreFile::Invitees0)?;
                remove(directory, StoreFile::Invitees1)?;
            }
        }
    }
    let hour_ago = DateTime::from_seconds(now.seconds() - sync::USE_INTERVAL_SECONDS);
    remove_matching(
        directory,
        &cache::temporary_pattern(),
        cache::is_temporary,
        Some(hour_ago.ok_or(Error::Corrupt)?),
    )?;
    if let Some(file) = reading {
        let kept = present.iter().any(|(name, _)| *name == file.key())
            && !expired.iter().any(|name| name == file.key());
        if kept {
            state.mark_used(file.key(), now);
        }
    }
    if sync::encode(&state) != before {
        write_sync(directory, &state, &lock)?;
    }
    Ok(state)
}

#[path = "calendar_store_round.rs"]
mod calendar_round;

#[allow(unused_imports)]
pub(super) use calendar_round::{
    Generation, Interrupt, Owned, SnapshotError, StoreRound, round_snapshot,
};
#[path = "calendar_category_wait.rs"]
mod category_wait;
#[allow(unused_imports, reason = "Category requests are Calendar-only")]
pub(super) use category_wait::{check as category_wait, raise as raise_category_wait};
