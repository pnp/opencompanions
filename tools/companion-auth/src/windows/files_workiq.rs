use super::{AuthResult, Failure, Stage, WORKIQ_CLIENT_ID, invalid, now, process, wam};
use companion::auth::{Header, MAGIC, Owner};
use core::ptr;
use windows::core::{Error, Result};
use windows_sys::Win32::{
    Foundation::{ERROR_BROKEN_PIPE, GetLastError, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType, ReadFile},
    System::Console::{GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
};

pub(super) fn run() -> AuthResult<()> {
    // SAFETY: Query only this process's standard output handle.
    let output = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    if output.is_null() || output == INVALID_HANDLE_VALUE {
        return Err(Failure::at(Stage::Configuration, invalid()).step("private-output"));
    }
    // SAFETY: Valid standard handle; this does not read or write its contents.
    if unsafe { GetFileType(output) } != FILE_TYPE_PIPE {
        return Err(Failure::at(Stage::Configuration, invalid()).step("private-output"));
    }
    let expected =
        read_owner().map_err(|error| Failure::at(Stage::Identity, error).step("expected-owner"))?;
    let client = super::client_id_for(
        windows_sys::w!("OPENCOMPANION_WORKIQ_CLIENT_ID"),
        Some(WORKIQ_CLIENT_ID),
    )
    .map_err(|error| Failure::at(Stage::Configuration, error))?;
    process::clear_environment().map_err(Failure::lifecycle("clear-environment"))?;
    let mut broker =
        wam::Broker::workiq(&client).map_err(|error| Failure::at(Stage::WamProvider, error))?;
    broker.allow_sso_permission(&client);
    let credential = broker.acquire(false, None, None)?;
    if credential.owner != expected {
        return Err(Failure::at(Stage::Identity, invalid()).step("owner-mismatch"));
    }
    let header = Header::new(
        credential.owner,
        1,
        credential.expires,
        credential.expires,
        credential.token.bytes().len(),
        now().map_err(Failure::lifecycle("clock"))?,
    )
    .map_err(|_| Failure::at(Stage::Identity, invalid()).step("header"))?;
    let output = Failure::lifecycle("output");
    process::output(MAGIC).map_err(output)?;
    process::output(&header.encode()).map_err(output)?;
    process::output(credential.token.bytes()).map_err(output)
}

fn read_owner() -> Result<Owner> {
    // SAFETY: Reads only this helper's standard input handle.
    let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(invalid());
    }
    // SAFETY: The valid standard handle is queried without reading its contents.
    if unsafe { GetFileType(handle) } != FILE_TYPE_PIPE {
        return Err(invalid());
    }
    let mut bytes = [0; 73];
    let mut used = 0;
    loop {
        let mut read = 0;
        let remaining = u32::try_from(bytes.len() - used).map_err(|_| invalid())?;
        // SAFETY: Valid pipe and writable bounded output. Parent closes input after one owner.
        let result = unsafe {
            ReadFile(
                handle,
                bytes[used..].as_mut_ptr().cast(),
                remaining,
                &raw mut read,
                ptr::null_mut(),
            )
        };
        if result == 0 {
            // SAFETY: Read immediately after ReadFile.
            if unsafe { GetLastError() } == ERROR_BROKEN_PIPE {
                break;
            }
            return Err(Error::from_thread());
        }
        if read == 0 {
            break;
        }
        used += usize::try_from(read).map_err(|_| invalid())?;
        if used == bytes.len() {
            return Err(invalid());
        }
    }
    if used != 72 {
        return Err(invalid());
    }
    Owner::new(
        core::str::from_utf8(&bytes[..36]).map_err(|_| invalid())?,
        core::str::from_utf8(&bytes[36..72]).map_err(|_| invalid())?,
    )
    .map_err(|_| invalid())
}
