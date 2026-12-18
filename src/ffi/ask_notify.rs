use alloc::sync::Arc;
use core::{mem::size_of, ptr};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, STILL_ACTIVE, WAIT_OBJECT_0},
    System::Threading::{
        CREATE_NO_WINDOW, CreateProcessW, GetExitCodeProcess, PROCESS_INFORMATION, STARTUPINFOW,
        TerminateProcess, WaitForSingleObject,
    },
};

struct Process(HANDLE);

// SAFETY: The owned Windows process handle permits concurrent waits and termination.
// It is immutable, and the final Arc closes it only after all users release it.
unsafe impl Send for Process {}
// SAFETY: As above. Windows synchronizes the process object's signaled/exit state.
unsafe impl Sync for Process {}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: This final owner releases the handle returned by CreateProcessW.
        unsafe { CloseHandle(self.0) };
    }
}

#[derive(Clone)]
pub(super) struct Pending(Arc<Process>);

impl Pending {
    pub(super) fn start(success: bool) -> Result<Self, ()> {
        start(if success { "success" } else { "failure" })
    }

    pub(super) fn wait(&self) -> Result<(), ()> {
        self.wait_for(10_000)
    }

    fn wait_for(&self, timeout: u32) -> Result<(), ()> {
        // SAFETY: The shared owner keeps this live process handle valid.
        if unsafe { WaitForSingleObject(self.0.0, timeout) } != WAIT_OBJECT_0 {
            self.cancel()?;
            return Err(());
        }
        let mut exit = 1;
        // SAFETY: The process completed and exit is writable.
        if unsafe { GetExitCodeProcess(self.0.0, &raw mut exit) } == 0 || exit != 0 {
            return Err(());
        }
        Ok(())
    }

    pub(super) fn cancel(&self) -> Result<(), ()> {
        let mut exit = 0;
        // SAFETY: This shared owner keeps its own notification-helper handle valid.
        if unsafe { GetExitCodeProcess(self.0.0, &raw mut exit) } == 0 {
            return Err(());
        }
        if exit == u32::try_from(STILL_ACTIVE).map_err(|_| ())? {
            // SAFETY: Terminate only our transient notification helper. Never Ask,
            // its auth lease, or a Work IQ worker. Notifications are not replayed.
            unsafe { TerminateProcess(self.0.0, 1) };
        }
        // SAFETY: Wait for this helper to stop before removing its notification.
        if unsafe { WaitForSingleObject(self.0.0, 1_000) } == WAIT_OBJECT_0 {
            Ok(())
        } else {
            Err(())
        }
    }
}

pub(super) fn clear() -> Result<(), ()> {
    start("clear")?.wait_for(2_000)
}

fn start(mode: &str) -> Result<Pending, ()> {
    let mut path = super::broker_auth::helper_path()?;
    let mut command = alloc::vec![u16::from(b'"')];
    command.extend_from_slice(&path);
    command.extend("\" --notify-ask ".encode_utf16());
    command.extend(mode.encode_utf16().chain(Some(0)));
    if command.len() > 32_767 {
        return Err(());
    }
    path.push(0);
    let startup = STARTUPINFOW {
        cb: u32::try_from(size_of::<STARTUPINFOW>()).map_err(|_| ())?,
        ..STARTUPINFOW::default()
    };
    let mut information = PROCESS_INFORMATION::default();
    // SAFETY: Both strings are terminated. This fixed helper receives no private data
    // or inherited handles; all process arguments are static notification commands.
    if unsafe {
        CreateProcessW(
            path.as_ptr(),
            command.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            CREATE_NO_WINDOW,
            ptr::null(),
            ptr::null(),
            &raw const startup,
            &raw mut information,
        )
    } == 0
    {
        return Err(());
    }
    // SAFETY: The primary thread handle is not needed. Keep the process handle
    // so explicit Quit can stop delivery before clearing this session's toast.
    unsafe { CloseHandle(information.hThread) };
    Ok(Pending(Arc::new(Process(information.hProcess))))
}
