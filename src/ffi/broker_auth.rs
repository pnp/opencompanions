#![allow(unsafe_code)]

use alloc::{vec, vec::Vec};
use core::{mem::size_of, ptr};

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Environment::{GetEnvironmentVariableW, SetEnvironmentVariableW};
use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, MB_ICONERROR, MB_OK, MessageBoxW,
};

#[cfg(feature = "tester-token")]
compile_error!("broker-auth and tester-token are separate authentication modes");

pub(super) fn handoff_requested() -> bool {
    let mut buffer = [0_u16; 2];
    // SAFETY: The name is terminated and the output has two writable units.
    unsafe {
        GetEnvironmentVariableW(
            windows_sys::w!("OPENCOMPANION_BROKER_HANDOFF"),
            buffer.as_mut_ptr(),
            2,
        ) != 0
    }
}

pub(super) fn helper_path() -> Result<Vec<u16>, ()> {
    let mut path = vec![0_u16; 32_768];
    // SAFETY: Null selects this executable; the buffer has the stated capacity.
    let length = unsafe { GetModuleFileNameW(ptr::null_mut(), path.as_mut_ptr(), 32_768) };
    let length = usize::try_from(length).map_err(|_| ())?;
    if length == 0 || length >= path.len() {
        return Err(());
    }
    path.truncate(length);
    let end = path
        .iter()
        .rposition(|unit| *unit == u16::from(b'\\'))
        .ok_or(())?;
    path.truncate(end);
    #[cfg(not(feature = "native-auth"))]
    path.extend(r"\auth\AuthProbe.exe".encode_utf16());
    #[cfg(feature = "native-auth")]
    path.extend(
        c"\\auth\\companion-auth.exe"
            .to_bytes()
            .iter()
            .copied()
            .map(u16::from),
    );
    if path.len() + 1 > 32_768 {
        return Err(());
    }
    Ok(path)
}

/// The helper restarts this executable with a child-only token and marker.
/// The original process never opens a flyout or falls back to fixtures.
pub(super) fn handoff() -> Result<bool, ()> {
    let marker = windows_sys::w!("OPENCOMPANION_BROKER_HANDOFF");
    let mut buffer = [0_u16; 2];
    // SAFETY: Both strings are terminated and the output has two writable units.
    let length = unsafe { GetEnvironmentVariableW(marker, buffer.as_mut_ptr(), 2) };
    if length != 0 {
        // Do not let descendants accidentally bypass the broker on their next launch.
        // SAFETY: Null removes the named variable from this process only.
        if unsafe { SetEnvironmentVariableW(marker, ptr::null()) } == 0
            || length != 1
            || buffer[0] != u16::from(b'1')
        {
            super::token::clear_broker_environment().map_err(|_| ())?;
            return Err(());
        }
        super::token::initialize_broker().map_err(|_| ())?;
        super::token::start_broker_refresh().map_err(|_| ())?;
        return Ok(false);
    }
    super::token::clear_broker_environment().map_err(|_| ())?;
    let mut path = helper_path()?;
    let app = match crate::APP {
        super::App::Calendar => "calendar",
        super::App::Files => "files",
        super::App::People => "people",
        super::App::Ask => "ask",
    };
    let mut command = vec![u16::from(b'"')];
    command.extend_from_slice(&path);
    command.extend("\" --desktop ".encode_utf16());
    command.extend(app.encode_utf16().chain(Some(0)));
    if command.len() > 32_767 {
        return Err(());
    }
    path.push(0);
    let mut startup = STARTUPINFOW {
        cb: u32::try_from(size_of::<STARTUPINFOW>()).map_err(|_| ())?,
        ..STARTUPINFOW::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: The absolute executable path and writable command are terminated.
    // No handles are inherited; no token is placed in the command line.
    let started = unsafe {
        CreateProcessW(
            path.as_ptr(),
            command.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            CREATE_NO_WINDOW,
            ptr::null(),
            ptr::null(),
            &raw mut startup,
            &raw mut process,
        )
    };
    if started == 0 {
        return Err(());
    }
    // SAFETY: This process owns both handles returned by CreateProcessW.
    unsafe {
        // A foreground Explorer launch may delegate activation to its helper.
        // Windows remains free to refuse if this launch was not user initiated.
        AllowSetForegroundWindow(process.dwProcessId);
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
    }
    Ok(true)
}

pub(super) fn show_error() {
    #[cfg(feature = "native-auth")]
    let message = windows_sys::w!(
        "Native Windows sign-in could not start or accept a credential. \
         Keep auth\\companion-auth.exe beside this app and check \
         the Windows work account, registration and tenant policy. \
         Run the helper with --desktop and the app name followed by \
         --interactive for an explicit sign-in. No fallback or sample data was used."
    );
    #[cfg(not(feature = "native-auth"))]
    let message = windows_sys::w!(
        "Unable to start broker authentication or accept its token. \
         Keep the auth folder beside this app and install the matching \
         .NET 10 Desktop Runtime. Rebuild with scripts\\build-broker-app.ps1 \
         -ManagedReference if needed. \
         No sample data will be shown."
    );
    // SAFETY: Static terminated strings and no owner window.
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            message,
            windows_sys::w!("OpenCompanion sign-in"),
            MB_OK | MB_ICONERROR,
        )
    };
}
