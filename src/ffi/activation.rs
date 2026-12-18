#![allow(unsafe_code)]
//! Per-app single-instance activation for the Windows flyouts.

use core::ptr;
use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, MB_ICONERROR, MB_OK,
    MessageBoxW, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
};

use super::window::{self, App};

const WAIT_MS: u32 = 100;
const ATTEMPTS: u32 = 600;
const MESSAGE_TIMEOUT_MS: u32 = 2_000;

const fn mutex_name_for(app: App, development: bool) -> *const u16 {
    match (app, development) {
        (App::Calendar, false) => windows_sys::w!("Local\\OpenCompanion_Calendar_v2"),
        (App::Files, false) => windows_sys::w!("Local\\OpenCompanion_Files_v2"),
        (App::People, false) => windows_sys::w!("Local\\OpenCompanion_People_v2"),
        (App::Ask, false) => windows_sys::w!("Local\\OpenCompanion_Ask_v2"),
        (App::Calendar, true) => windows_sys::w!("Local\\OpenCompanion_Calendar_Development_v2"),
        (App::Files, true) => windows_sys::w!("Local\\OpenCompanion_Files_Development_v2"),
        (App::People, true) => windows_sys::w!("Local\\OpenCompanion_People_Development_v2"),
        (App::Ask, true) => windows_sys::w!("Local\\OpenCompanion_Ask_Development_v2"),
    }
}

const fn mutex_name() -> *const u16 {
    mutex_name_for(crate::APP, window::development_identity())
}

/// Returns true only when an initialized instance accepted the activation.
pub(super) fn activate() -> Result<bool, ()> {
    activate_class(window::class_name())
}

fn activate_class(class: *const u16) -> Result<bool, ()> {
    // SAFETY: The class name is NUL-terminated and uniquely identifies the app.
    let hwnd = unsafe { FindWindowW(class, ptr::null()) };
    if hwnd.is_null() {
        return Ok(false);
    }
    let mut pid = 0;
    // SAFETY: The HWND was returned by Windows and pid is writable.
    unsafe { GetWindowThreadProcessId(hwnd, &raw mut pid) };
    if pid == 0 {
        return Err(());
    }
    // Windows decides whether this launch is entitled to transfer foreground rights.
    unsafe { AllowSetForegroundWindow(pid) };
    let mut response = 0_usize;
    // SAFETY: The scalar message contains no pointers and the output is writable.
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd,
            window::ACTIVATE_MESSAGE,
            0,
            0,
            SMTO_ABORTIFHUNG,
            MESSAGE_TIMEOUT_MS,
            &raw mut response,
        )
    };
    if sent == 0 {
        // A window can disappear between FindWindow and SendMessageTimeout.
        // The mutex still prevents another instance from starting prematurely.
        return if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(hwnd) } == 0 {
            Ok(false)
        } else {
            Err(())
        };
    }
    Ok(response == 1)
}

pub(super) struct Instance(HANDLE);

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: The owning UI thread acquired the mutex and owns its handle.
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

/// Serializes startup, including launches whose broker handoffs overlap.
pub(super) fn acquire() -> Result<Option<Instance>, ()> {
    // SAFETY: The name is static and the default security attributes apply.
    let handle = unsafe { CreateMutexW(ptr::null(), 0, mutex_name()) };
    if handle.is_null() {
        return Err(());
    }
    for _ in 0..ATTEMPTS {
        // SAFETY: The mutex handle remains live through this loop.
        match unsafe { WaitForSingleObject(handle, WAIT_MS) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => return Ok(Some(Instance(handle))),
            WAIT_TIMEOUT => match activate() {
                Ok(true) => {
                    // SAFETY: This process owns the handle, but not the mutex.
                    unsafe { CloseHandle(handle) };
                    return Ok(None);
                }
                Ok(false) => {}
                Err(()) => {
                    // SAFETY: This process owns the handle, but not the mutex.
                    unsafe { CloseHandle(handle) };
                    return Err(());
                }
            },
            _ => {
                // SAFETY: The handle is live and no ownership was acquired.
                unsafe { CloseHandle(handle) };
                return Err(());
            }
        }
    }
    // SAFETY: The handle is live and the mutex was not acquired.
    unsafe { CloseHandle(handle) };
    Err(())
}

pub(super) fn show_error() {
    // SAFETY: Static terminated strings and no owner window.
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            windows_sys::w!("Unable to activate the companion. Please try again."),
            windows_sys::w!("OpenCompanion"),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicUsize, Ordering};
    use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW,
        RegisterClassExW, SetWindowLongPtrW, UnregisterClassW, WNDCLASSEXW,
    };

    fn same(left: *const u16, right: *const u16) -> bool {
        // SAFETY: All names supplied by these tests are NUL-terminated.
        unsafe { CompareStringOrdinal(left, -1, right, -1, 1) == CSTR_EQUAL }
    }

    #[test]
    fn development_identity_uses_a_new_single_instance_namespace() {
        for app in [App::Calendar, App::Files, App::People, App::Ask] {
            let (legacy_class, legacy_mutex) = match app {
                App::Calendar => (
                    windows_sys::w!("OpenCompanionCalendarWindow"),
                    windows_sys::w!("Local\\OpenCompanion_Calendar"),
                ),
                App::Files => (
                    windows_sys::w!("OpenCompanionFilesWindow"),
                    windows_sys::w!("Local\\OpenCompanion_Files"),
                ),
                App::People => (
                    windows_sys::w!("OpenCompanionPeopleWindow"),
                    windows_sys::w!("Local\\OpenCompanion_People"),
                ),
                App::Ask => (
                    windows_sys::w!("OpenCompanionAskWindow"),
                    windows_sys::w!("Local\\OpenCompanion_Ask"),
                ),
            };
            for development in [false, true] {
                assert!(
                    !same(window::class_name_for(app, development), legacy_class),
                    "a new launch can find the legacy window"
                );
                assert!(
                    !same(mutex_name_for(app, development), legacy_mutex),
                    "a legacy process can hold the new launch's mutex"
                );
            }
            assert!(!same(
                window::class_name_for(app, false),
                window::class_name_for(app, true)
            ));
            assert!(!same(mutex_name_for(app, false), mutex_name_for(app, true)));
        }
    }

    static HITS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

    unsafe extern "system" fn test_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == window::ACTIVATE_MESSAGE {
            // SAFETY: Each synthetic window stores its own index after creation.
            let index = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
            if let Some(hits) = usize::try_from(index)
                .ok()
                .and_then(|index| HITS.get(index))
            {
                hits.fetch_add(1, Ordering::SeqCst);
                return 1;
            }
        }
        // SAFETY: The unhandled message belongs to this window procedure.
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    struct TestWindow {
        hwnd: HWND,
        instance: HINSTANCE,
        class: Vec<u16>,
    }

    impl TestWindow {
        fn new(name: *const u16, index: usize) -> Self {
            let mut length = 0;
            // SAFETY: The selected class name is a static NUL-terminated string.
            while unsafe { *name.add(length) } != 0 {
                length += 1;
            }
            // SAFETY: `length` units precede the terminator.
            let mut class = unsafe { core::slice::from_raw_parts(name, length) }.to_vec();
            class.extend(format!("_Test{}", std::process::id()).encode_utf16());
            class.push(0);
            // SAFETY: A null name requests the current test executable module.
            let instance = unsafe { GetModuleHandleW(ptr::null()) };
            assert!(!instance.is_null());
            let registration = WNDCLASSEXW {
                cbSize: u32::try_from(core::mem::size_of::<WNDCLASSEXW>()).unwrap(),
                lpfnWndProc: Some(test_proc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..WNDCLASSEXW::default()
            };
            // SAFETY: The class buffer and procedure remain live until drop.
            assert_ne!(unsafe { RegisterClassExW(&raw const registration) }, 0);
            // SAFETY: Creates a hidden top-level window owned by this test thread.
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    windows_sys::w!(""),
                    0,
                    0,
                    0,
                    0,
                    0,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    instance,
                    ptr::null(),
                )
            };
            assert!(!hwnd.is_null());
            // SAFETY: The test owns this window and its unused user-data slot.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, isize::try_from(index).unwrap()) };
            Self {
                hwnd,
                instance,
                class,
            }
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            // SAFETY: This test owns the window and registered class.
            unsafe {
                DestroyWindow(self.hwnd);
                UnregisterClassW(self.class.as_ptr(), self.instance);
            }
        }
    }

    #[test]
    fn development_identity_routes_only_to_the_matching_synthetic_window() {
        for hits in &HITS {
            hits.store(0, Ordering::SeqCst);
        }
        let production = TestWindow::new(window::class_name_for(App::Calendar, false), 0);
        let development = TestWindow::new(window::class_name_for(App::Calendar, true), 1);
        let _legacy = TestWindow::new(windows_sys::w!("OpenCompanionCalendarWindow"), 2);
        assert_eq!(activate_class(production.class.as_ptr()), Ok(true));
        assert_eq!(activate_class(development.class.as_ptr()), Ok(true));
        assert_eq!(HITS[0].load(Ordering::SeqCst), 1);
        assert_eq!(HITS[1].load(Ordering::SeqCst), 1);
        assert_eq!(HITS[2].load(Ordering::SeqCst), 0);
    }
}
