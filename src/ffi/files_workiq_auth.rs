#![allow(unsafe_code)]

use super::child_process::{Attributes, Job};
use alloc::{vec, vec::Vec};
use companion::{
    auth::{self, Header, Owner},
    token::{AccessToken, MAX_TOKEN_BYTES, Secret},
};
use core::{mem::size_of, ptr};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_BROKEN_PIPE, GetLastError, HANDLE, HANDLE_FLAG_INHERIT,
        SetHandleInformation, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::SECURITY_ATTRIBUTES,
    Storage::FileSystem::{ReadFile, WriteFile},
    System::{
        Pipes::{CreatePipe, PeekNamedPipe},
        SystemInformation::GetTickCount64,
        Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, CreateProcessW, EXTENDED_STARTUPINFO_PRESENT,
            GetExitCodeProcess, PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES,
            STARTUPINFOEXW, Sleep, TerminateProcess, WaitForSingleObject,
        },
    },
};

const TIMEOUT_MS: u64 = 120_000;
const MAX_FRAME: usize = auth::MAGIC.len() + auth::HEADER_BYTES + MAX_TOKEN_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    Cancelled,
    Timeout,
    Start,
    Windows(u32),
    Helper(u32),
    Frame(auth::Error),
}

impl Error {
    pub(super) const fn message(self) -> &'static str {
        match self {
            Self::Cancelled => "Work IQ sign-in cancelled. No question was sent",
            Self::Timeout => "Work IQ sign-in timed out. No question was sent",
            Self::Frame(auth::Error::ChangedOwner) => {
                "Work IQ returned a different account. No question was sent"
            }
            Self::Frame(auth::Error::Expired) => "Work IQ sign-in expired. No question was sent",
            Self::Start => "Could not start auth\\companion-auth.exe. No question was sent",
            Self::Helper(_) => {
                "Work IQ sign-in for the current Files account failed. Check account, registration and consent. No question was sent"
            }
            Self::Windows(_) | Self::Frame(_) => {
                "Could not accept a verified Work IQ credential. No question was sent"
            }
        }
    }
}

fn last_error() -> Error {
    // SAFETY: Read this thread's immediately preceding Windows API failure.
    Error::Windows(unsafe { GetLastError() })
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: Uniquely owns a handle returned by a successful Windows call.
        unsafe { CloseHandle(self.0) };
    }
}

struct Process(Handle);
impl Process {
    fn finished(&self) -> Result<bool, Error> {
        // SAFETY: The process handle remains owned through this nonblocking wait.
        match unsafe { WaitForSingleObject(self.0.0, 0) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(last_error()),
        }
    }

    fn stop(&self) -> Result<(), Error> {
        if !self.finished()? {
            // SAFETY: Terminate only the exact transient helper created by this request.
            if unsafe { TerminateProcess(self.0.0, 2) } == 0 {
                return Err(last_error());
            }
        }
        // SAFETY: Wait only for the owned helper, with a bounded cleanup deadline.
        if unsafe { WaitForSingleObject(self.0.0, 1000) } != WAIT_OBJECT_0 {
            return Err(last_error());
        }
        Ok(())
    }
}

fn pipe(parent_writer: bool) -> Result<(Handle, Handle), Error> {
    let security = SECURITY_ATTRIBUTES {
        nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).map_err(|_| Error::Start)?,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: 1,
    };
    let (mut reader, mut writer) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: Writable handle outputs and initialized attributes create an owned pipe pair.
    if unsafe { CreatePipe(&raw mut reader, &raw mut writer, &raw const security, 0) } == 0 {
        return Err(last_error());
    }
    let (reader, writer) = (Handle(reader), Handle(writer));
    let parent = if parent_writer { writer.0 } else { reader.0 };
    // SAFETY: Only the child end is inheritable; parent handles must never be inherited.
    if unsafe { SetHandleInformation(parent, HANDLE_FLAG_INHERIT, 0) } == 0 {
        return Err(last_error());
    }
    Ok((reader, writer))
}

fn spawn(input: &Handle, output: &Handle, job: &Job) -> Result<Process, Error> {
    let inherited = [input.0, output.0];
    let mut attributes = Attributes::new(&inherited).map_err(Error::Windows)?;
    let mut path = super::broker_auth::helper_path().map_err(|()| Error::Start)?;
    let mut command = vec![u16::from(b'"')];
    command.extend_from_slice(&path);
    command.extend(
        "\" --files-workiq-token files"
            .encode_utf16()
            .chain(Some(0)),
    );
    if command.len() > 32_767 {
        return Err(Error::Start);
    }
    path.push(0);
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb =
        u32::try_from(size_of::<STARTUPINFOEXW>()).map_err(|_| Error::Start)?;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = input.0;
    startup.StartupInfo.hStdOutput = output.0;
    startup.StartupInfo.hStdError = output.0;
    startup.lpAttributeList = attributes.pointer().cast();
    let mut information = PROCESS_INFORMATION::default();
    // SAFETY: Terminated fixed command; only listed child pipe ends are inherited.
    // Suspended creation permits job containment before any helper code runs.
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
            &raw mut information,
        )
    } == 0
    {
        return Err(last_error());
    }
    let process = Process(Handle(information.hProcess));
    let thread = Handle(information.hThread);
    if let Err(code) = job.assign(process.0.0) {
        process.stop()?;
        return Err(Error::Windows(code));
    }
    // SAFETY: The owned primary thread was created suspended exactly once.
    if unsafe { ResumeThread(thread.0) } == u32::MAX {
        let error = last_error();
        process.stop()?;
        return Err(error);
    }
    drop(thread);
    Ok(process)
}

pub(super) fn acquire(
    expected: Owner,
    current: impl Fn() -> bool,
) -> Result<(Header, AccessToken), Error> {
    if !current() {
        return Err(Error::Cancelled);
    }
    let (input, writer) = pipe(true)?;
    let (reader, output) = pipe(false)?;
    let job = Job::new().map_err(Error::Windows)?;
    let process = spawn(&input, &output, &job)?;
    drop(input);
    drop(output);
    let result = receive(&process, &reader, writer, expected, current);
    if result.is_err() {
        process.stop()?;
    }
    drop(job);
    result
}

fn receive(
    process: &Process,
    reader: &Handle,
    writer: Handle,
    expected: Owner,
    current: impl Fn() -> bool,
) -> Result<(Header, AccessToken), Error> {
    let mut owner = [0; 72];
    owner[..36].copy_from_slice(expected.tenant().as_bytes());
    owner[36..].copy_from_slice(expected.object().as_bytes());
    let mut written = 0;
    // SAFETY: The small fixed owner frame fits the empty private pipe.
    if unsafe {
        WriteFile(
            writer.0,
            owner.as_ptr().cast(),
            72,
            &raw mut written,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(last_error());
    }
    if written != 72 {
        return Err(Error::Frame(auth::Error::Invalid));
    }
    drop(writer);
    // SAFETY: The monotonic clock has no preconditions.
    let started = unsafe { GetTickCount64() };
    let mut bytes = Secret(Vec::new());
    loop {
        if !current() {
            return Err(Error::Cancelled);
        }
        // SAFETY: The monotonic clock has no preconditions.
        if unsafe { GetTickCount64() }.saturating_sub(started) >= TIMEOUT_MS {
            return Err(Error::Timeout);
        }
        let pending = available(reader.0)?;
        if pending != 0 {
            let before = bytes.0.len();
            let capacity = MAX_FRAME + 1 - before;
            if capacity == 0 {
                return Err(Error::Frame(auth::Error::Invalid));
            }
            let length = usize::try_from(pending)
                .map_err(|_| Error::Start)?
                .min(capacity);
            bytes.0.resize(before + length, 0);
            let mut read = 0;
            // SAFETY: Peek found bytes; the owned pipe and bounded writable tail remain live.
            if unsafe {
                ReadFile(
                    reader.0,
                    bytes.0[before..].as_mut_ptr().cast(),
                    u32::try_from(length).map_err(|_| Error::Start)?,
                    &raw mut read,
                    ptr::null_mut(),
                )
            } == 0
            {
                return Err(last_error());
            }
            let read = usize::try_from(read).map_err(|_| Error::Start)?;
            if read == 0 || read > length {
                return Err(Error::Frame(auth::Error::Invalid));
            }
            bytes.0.truncate(before + read);
            if bytes.0.len() > MAX_FRAME {
                return Err(Error::Frame(auth::Error::Invalid));
            }
        }
        if process.finished()? && available(reader.0)? == 0 {
            let mut exit = 0;
            // SAFETY: The completed process is owned and the exit-code output is writable.
            if unsafe { GetExitCodeProcess(process.0.0, &raw mut exit) } == 0 {
                return Err(last_error());
            }
            if exit != 0 {
                return Err(Error::Helper(exit));
            }
            let now = super::time::utc_now().map_err(|_| Error::Frame(auth::Error::Invalid))?;
            let now =
                u64::try_from(now.seconds()).map_err(|_| Error::Frame(auth::Error::Invalid))?;
            return auth::secondary_frame(&bytes.0, expected, now).map_err(Error::Frame);
        }
        // SAFETY: Delay only this bounded authentication worker.
        unsafe { Sleep(20) };
    }
}

fn available(pipe: HANDLE) -> Result<u32, Error> {
    let mut bytes = 0;
    // SAFETY: Owned readable pipe and a writable available-byte count; consumes no data.
    if unsafe {
        PeekNamedPipe(
            pipe,
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            &raw mut bytes,
            ptr::null_mut(),
        )
    } == 0
    {
        // SAFETY: Capture the immediate pipe failure.
        let error = unsafe { GetLastError() };
        if error == ERROR_BROKEN_PIPE {
            return Ok(0);
        }
        return Err(Error::Windows(error));
    }
    Ok(bytes)
}
