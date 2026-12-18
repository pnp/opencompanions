use super::invalid;
use alloc::{boxed::Box, string::String, vec, vec::Vec};
use companion::auth::{Header, MAGIC};
use companion::token::{AccessToken, Secret};
use core::{ffi::c_void, mem::size_of, ptr};
use windows::core::{Error, HRESULT, Result};
use windows_sys::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, HANDLE_FLAG_INHERIT,
    INVALID_HANDLE_VALUE, LocalFree, SetHandleInformation, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::WriteFile;
#[cfg(any(test, feature = "diagnostic-tool"))]
use windows_sys::Win32::System::Console::STD_ERROR_HANDLE;
use windows_sys::Win32::System::Console::{GetStdHandle, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::Environment::SetEnvironmentVariableW;
use windows_sys::Win32::System::IO::CancelSynchronousIo;
use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, CreateProcessW, CreateThread, EXTENDED_STARTUPINFO_PRESENT,
    GetCurrentProcess, GetExitCodeProcess, GetExitCodeThread, GetProcessId, PROCESS_INFORMATION,
    ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, WaitForMultipleObjects,
    WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DestroyWindow, DispatchMessageW, IsWindow, MSG,
    PM_REMOVE, PeekMessageW, SW_SHOW, ShowWindow, TranslateMessage, WM_QUIT, WS_CAPTION,
    WS_SYSMENU,
};

struct Handle(HANDLE);

mod options;
pub(super) use options::{Options, options};

#[path = r"..\..\..\..\src\ffi\child_process.rs"]
mod child_process;
use child_process::{Attributes, Job};

fn child_error(code: u32) -> Error {
    Error::from_hresult(HRESULT::from_win32(code))
}

struct Arguments(*mut *mut u16);
impl Drop for Arguments {
    fn drop(&mut self) {
        // SAFETY: CommandLineToArgvW returns one LocalAlloc-owned allocation.
        unsafe { LocalFree(self.0.cast()) };
    }
}

struct Marker;
impl Drop for Marker {
    fn drop(&mut self) {
        // SAFETY: Remove only this helper-local non-secret marker.
        unsafe {
            SetEnvironmentVariableW(windows_sys::w!("OPENCOMPANION_BROKER_HANDOFF"), ptr::null())
        };
    }
}

impl Handle {
    fn new(raw: HANDLE) -> Result<Self> {
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            Err(Error::from_thread())
        } else {
            Ok(Self(raw))
        }
    }

    fn duplicate(&self) -> Result<Self> {
        let mut copy = ptr::null_mut();
        // SAFETY: Duplicate only this owned handle inside the current process.
        if unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                self.0,
                GetCurrentProcess(),
                &raw mut copy,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        } == 0
        {
            return Err(Error::from_thread());
        }
        Self::new(copy)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: Uniquely owned valid kernel handle.
        unsafe { CloseHandle(self.0) };
    }
}

pub(super) fn clear_environment() -> Result<()> {
    for name in [
        windows_sys::w!("OPENCOMPANION_DEV_TOKEN"),
        windows_sys::w!("OPENCOMPANION_BROKER_EXPIRES"),
        windows_sys::w!("OPENCOMPANION_BROKER_ID_EXPIRES"),
        windows_sys::w!("OPENCOMPANION_BROKER_OBJECT"),
        windows_sys::w!("OPENCOMPANION_BROKER_TENANT"),
        windows_sys::w!("OPENCOMPANION_BROKER_HANDOFF"),
    ] {
        // SAFETY: Static terminated names; changes are local to the helper process.
        if unsafe { SetEnvironmentVariableW(name, ptr::null()) } == 0 {
            return Err(Error::from_thread());
        }
    }
    Ok(())
}

fn write(handle: HANDLE, bytes: &[u8]) -> Result<()> {
    let mut remaining = bytes;
    while !remaining.is_empty() {
        let length = u32::try_from(remaining.len()).map_err(|_| invalid())?;
        let mut written = 0;
        // SAFETY: Synchronous handle and a live readable buffer.
        if unsafe {
            WriteFile(
                handle,
                remaining.as_ptr(),
                length,
                &raw mut written,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(Error::from_thread());
        }
        if written == 0 || written > length {
            return Err(invalid());
        }
        remaining = &remaining[usize::try_from(written).map_err(|_| invalid())?..];
    }
    Ok(())
}

pub(super) fn output(bytes: &[u8]) -> Result<()> {
    // SAFETY: Accesses only this process's standard output handle.
    write(unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }, bytes)
}

#[cfg(any(test, feature = "diagnostic-tool"))]
pub(super) fn diagnostic(bytes: &[u8]) -> Result<()> {
    // SAFETY: Accesses only this process's standard error handle.
    write(unsafe { GetStdHandle(STD_ERROR_HANDLE) }, bytes)
}

pub(super) struct Child {
    process: Handle,
    writer: Handle,
    job: Job,
}

impl Child {
    pub fn launch(app: crate::App) -> Result<Self> {
        let mut path = vec![0; 32_768];
        // SAFETY: Null selects this executable; the buffer has the stated capacity.
        let length = unsafe { GetModuleFileNameW(ptr::null_mut(), path.as_mut_ptr(), 32_768) };
        let length = usize::try_from(length).map_err(|_| invalid())?;
        if length == 0 || length >= path.len() {
            return Err(invalid());
        }
        path.truncate(length);
        let executable = path
            .iter()
            .rposition(|unit| *unit == u16::from(b'\\'))
            .ok_or_else(invalid)?;
        path.truncate(executable);
        let directory = path
            .iter()
            .rposition(|unit| *unit == u16::from(b'\\'))
            .ok_or_else(invalid)?;
        let name = String::from_utf16(&path[directory + 1..]).map_err(|_| invalid())?;
        if !name.eq_ignore_ascii_case("auth") {
            return Err(invalid());
        }
        // Helper must be in <package>\auth; apps are in <package>, never CWD/PATH.
        path.truncate(directory);
        path.extend(
            "\\".encode_utf16()
                .chain(app.name().encode_utf16())
                .chain(".exe".encode_utf16()),
        );
        let child = Self::spawn(path, &[])?;
        // SAFETY: The owned process is waiting for its initial credential, before UI.
        let id = unsafe { GetProcessId(child.process.0) };
        if id == 0 {
            return Err(Error::from_thread());
        }
        // SAFETY: Delegate only to this child, matching the original launcher's grant.
        if unsafe { AllowSetForegroundWindow(id) } == 0 {
            return Err(Error::from_thread());
        }
        Ok(child)
    }

    fn spawn(mut path: Vec<u16>, arguments: &[&str]) -> Result<Self> {
        let mut command = vec![u16::from(b'"')];
        command.extend_from_slice(&path);
        command.push(u16::from(b'"'));
        for argument in arguments {
            command.push(u16::from(b' '));
            command.extend(argument.encode_utf16());
        }
        command.push(0);
        path.push(0);
        if command.len() > 32_767 || path.len() > 32_768 {
            return Err(invalid());
        }
        let security = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).map_err(|_| invalid())?,
            lpSecurityDescriptor: ptr::null_mut(),
            bInheritHandle: 1,
        };
        let (mut reader, mut writer) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: Valid output pointers; only the read end will remain inheritable.
        if unsafe {
            CreatePipe(
                &raw mut reader,
                &raw mut writer,
                &raw const security,
                65_536,
            )
        } == 0
        {
            return Err(Error::from_thread());
        }
        let reader = Handle::new(reader)?;
        let writer = Handle::new(writer)?;
        // SAFETY: Owned writer must never be inherited by the child.
        if unsafe { SetHandleInformation(writer.0, HANDLE_FLAG_INHERIT, 0) } == 0 {
            return Err(Error::from_thread());
        }
        let inherited = [reader.0];
        let mut attributes = Attributes::new(&inherited).map_err(child_error)?;
        let job = Job::new().map_err(child_error)?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb =
            u32::try_from(size_of::<STARTUPINFOEXW>()).map_err(|_| invalid())?;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = reader.0;
        startup.lpAttributeList = attributes.pointer().cast();
        let mut process = PROCESS_INFORMATION::default();
        // SAFETY: Only this single-threaded helper creates a child. No credential
        // is stored in the environment; the marker only prevents a launch loop.
        if unsafe {
            SetEnvironmentVariableW(
                windows_sys::w!("OPENCOMPANION_BROKER_HANDOFF"),
                windows_sys::w!("1"),
            )
        } == 0
        {
            return Err(Error::from_thread());
        }
        let _marker = Marker;
        // SAFETY: Terminated absolute path/command, explicit inheritance list,
        // and suspended creation prevent an uncontained child from running.
        if unsafe {
            CreateProcessW(
                path.as_ptr(),
                command.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                1,
                CREATE_NO_WINDOW | CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT,
                ptr::null(),
                ptr::null(),
                &raw const startup.StartupInfo,
                &raw mut process,
            )
        } == 0
        {
            return Err(Error::from_thread());
        }
        let thread = Handle::new(process.hThread)?;
        let child = Self {
            process: Handle::new(process.hProcess)?,
            writer,
            job,
        };
        child.job.assign(child.process.0).map_err(child_error)?;
        // SAFETY: The owned primary thread is suspended exactly once.
        if unsafe { ResumeThread(thread.0) } == u32::MAX {
            return Err(Error::from_thread());
        }
        Ok(child)
    }

    /// False means the child exited; OS wait failures are not success.
    pub fn wait(&self, milliseconds: u32) -> Result<bool> {
        // SAFETY: Owned process handle remains live through the wait.
        match unsafe { WaitForSingleObject(self.process.0, milliseconds) } {
            WAIT_OBJECT_0 => {
                let mut code = u32::MAX;
                // SAFETY: The owned process exited; the output is writable.
                if unsafe { GetExitCodeProcess(self.process.0, &raw mut code) } == 0 {
                    return Err(Error::from_thread());
                }
                if code != 0 {
                    return Err(invalid());
                }
                Ok(false)
            }
            WAIT_TIMEOUT => Ok(true),
            _ => Err(Error::from_thread()),
        }
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        // SAFETY: Terminates only the exact child created by this helper, if still live.
        unsafe {
            TerminateProcess(self.process.0, 2);
            WaitForSingleObject(self.process.0, 1_000);
        }
    }
}

struct WriteRequest {
    writer: Handle,
    bytes: Secret,
}

unsafe extern "system" fn write_thread(parameter: *mut c_void) -> u32 {
    // SAFETY: The creator transfers exactly one Box to this thread on success.
    let request = unsafe { Box::from_raw(parameter.cast::<WriteRequest>()) };
    u32::from(write(request.writer.0, &request.bytes).is_err())
}

pub(super) struct Channel {
    active: bool,
}

impl Channel {
    pub fn new() -> Self {
        Self { active: true }
    }

    pub fn send(
        &mut self,
        child: &Child,
        header: &Header,
        token: &AccessToken,
        first: bool,
    ) -> Result<()> {
        if !self.active || header.length() != token.bytes().len() {
            self.active = false;
            return Err(invalid());
        }
        self.active = false;
        let mut bytes = Secret(Vec::with_capacity(4 + 100 + token.bytes().len()));
        if first {
            bytes.0.extend_from_slice(MAGIC);
        }
        bytes.0.extend_from_slice(&header.encode());
        bytes.0.extend_from_slice(token.bytes());
        let request = Box::into_raw(Box::new(WriteRequest {
            writer: child.writer.duplicate()?,
            bytes,
        }));
        // SAFETY: A successful creation transfers the boxed request to the worker.
        let raw = unsafe {
            CreateThread(
                ptr::null(),
                0,
                Some(write_thread),
                request.cast(),
                0,
                ptr::null_mut(),
            )
        };
        if raw.is_null() {
            let error = Error::from_thread();
            // SAFETY: No worker started, so ownership remains with the creator.
            drop(unsafe { Box::from_raw(request) });
            return Err(error);
        }
        let thread = Handle::new(raw)?;
        let handles = [thread.0, child.process.0];
        // SAFETY: Both handles stay live; this bounds a stalled anonymous-pipe write.
        let completed = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, 10_000) };
        if completed != WAIT_OBJECT_0 {
            // SAFETY: Cancels only the owned writer thread; the request stays worker-owned.
            unsafe {
                CancelSynchronousIo(thread.0);
                WaitForSingleObject(thread.0, 1_000);
            }
            return Err(invalid());
        }
        let mut code = 1;
        // SAFETY: The worker has exited and the output is writable.
        if unsafe { GetExitCodeThread(thread.0, &raw mut code) } == 0 || code != 0 {
            return Err(invalid());
        }
        self.active = true;
        Ok(())
    }
}

pub(super) struct Window(windows_sys::Win32::Foundation::HWND);

impl Window {
    pub fn new() -> Result<Self> {
        // SAFETY: Uses the system STATIC class; no borrowed creation parameters.
        let raw = unsafe {
            CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                windows_sys::w!("Companions sign-in"),
                WS_CAPTION | WS_SYSMENU,
                0,
                0,
                360,
                120,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if raw.is_null() {
            return Err(Error::from_thread());
        }
        // SAFETY: Only reached after explicit --interactive opt-in.
        unsafe { ShowWindow(raw, SW_SHOW) };
        Ok(Self(raw))
    }

    pub fn raw(&self) -> windows_sys::Win32::Foundation::HWND {
        self.0
    }

    pub fn pump(&self) -> bool {
        let mut message = MSG::default();
        // SAFETY: Pumps this thread's queue while the owner window remains alive.
        unsafe {
            while PeekMessageW(&raw mut message, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT {
                    return false;
                }
                TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
            IsWindow(self.0) != 0
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: This thread owns the window; destroying an already closed one is harmless.
        unsafe { DestroyWindow(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use companion::auth::Owner;
    use std::io::Read;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Threading::GetExitCodeProcess;

    fn child(test: &str) -> Child {
        let path = std::env::current_exe().unwrap();
        Child::spawn(
            path.as_os_str().encode_wide().collect(),
            &["--exact", test, "--ignored", "--nocapture"],
        )
        .unwrap()
    }

    fn header(length: usize) -> Header {
        let part = "1234";
        let id = alloc::format!("{part}{part}-{part}-{part}-{part}-{part}{part}{part}");
        Header::new(
            Owner::new(&id, &id).unwrap(),
            1,
            super::super::now().unwrap() + 600,
            super::super::now().unwrap() + 600,
            length,
            super::super::now().unwrap(),
        )
        .unwrap()
    }

    #[test]
    #[ignore = "spawned by the parent pipe test"]
    fn receiver() {
        let mut input = std::io::stdin().lock();
        let mut magic = [0; 4];
        input.read_exact(&mut magic).unwrap();
        assert_eq!(&magic, MAGIC);
        for expected in [b"e30.e30.sig", b"e30.e30.new"] {
            let mut raw = [0; companion::auth::HEADER_BYTES];
            input.read_exact(&mut raw).unwrap();
            let header = Header::decode(&raw, super::super::now().unwrap()).unwrap();
            let mut token = vec![0; header.length()];
            input.read_exact(&mut token).unwrap();
            assert_eq!(token, expected);
        }
    }

    #[test]
    fn private_writer_delivers_complete_frames_and_observes_child_exit() {
        let child = child("windows::process::tests::receiver");
        let mut channel = Channel::new();
        for (index, sample) in [b"e30.e30.sig", b"e30.e30.new"].iter().enumerate() {
            let token = AccessToken::new(sample.to_vec()).unwrap();
            channel
                .send(&child, &header(token.bytes().len()), &token, index == 0)
                .unwrap();
        }
        assert!(!child.wait(8_000).unwrap(), "receiver remained alive");
        let mut code = u32::MAX;
        // SAFETY: Owned exited process and a writable output.
        assert_ne!(
            unsafe { GetExitCodeProcess(child.process.0, &raw mut code) },
            0
        );
        assert_eq!(code, 0, "synthetic receiver failed");
    }

    #[test]
    #[ignore = "spawned by the parent stall test"]
    fn stalled_receiver() {
        // SAFETY: Sleeps only this synthetic child, which its owner terminates.
        unsafe { windows_sys::Win32::System::Threading::Sleep(30_000) };
    }

    #[test]
    fn stalled_private_writer_is_bounded_and_cannot_be_reused() {
        let child = child("windows::process::tests::stalled_receiver");
        let token = AccessToken::new(vec![b'a'; companion::token::MAX_TOKEN_BYTES]).unwrap();
        let header = header(token.bytes().len());
        let mut channel = Channel::new();
        let started = std::time::Instant::now();
        let mut rejected = false;
        for index in 0..8 {
            if channel.send(&child, &header, &token, index == 0).is_err() {
                rejected = true;
                break;
            }
        }
        assert!(rejected);
        assert!(started.elapsed() >= std::time::Duration::from_secs(9));
        assert!(started.elapsed() < std::time::Duration::from_secs(15));
        assert!(child.wait(0).unwrap(), "stalled child must still be alive");
        assert!(channel.send(&child, &header, &token, false).is_err());
    }
}
