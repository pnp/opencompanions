#![allow(unsafe_code)]
//! Taskbar pin state through `Windows.UI.Shell.TaskbarManager`. A companion
//! pinned to the taskbar quits on dismissal (its pin relaunches it); any other
//! state, including an unknown or failed query, keeps it resident so its
//! taskbar button stays available. Queries are local shell calls: no token or
//! network request is made. Pinning happens only through the user's own
//! settings choice or fresh-install setup and the system's confirmation.
//!
//! Windows allows a pin request from an unpackaged app only when the process
//! has an explicit `AppUserModelID` and a Start menu shortcut carries the same
//! ID (measured 2026-12-01 on build 26300: either alone left pinning
//! disallowed). Each app therefore sets a stable per-app ID before its window
//! exists and keeps its own Start menu shortcut current; existing taskbar
//! pins of the same executable keep grouping by receiving the same ID.

use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, GetLastError, HWND, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
use windows_sys::Win32::Storage::FileSystem::{
    FindClose, FindFirstFileW, FindNextFileW, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
    WIN32_FIND_DATAW,
};
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows_sys::Win32::System::Threading::Sleep;
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Programs, FOLDERID_UserPinned, SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST,
    SEE_MASK_NOASYNC, SHCNF_PATHW, SHChangeNotify, SHELLEXECUTEINFOW, SHGetKnownFolderPath,
    SetCurrentProcessExplicitAppUserModelID, ShellExecuteExW, ShellLink,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
use windows_sys::core::GUID;

use super::window::App;

#[path = "taskbar_pin/setup.rs"]
pub(super) mod setup;

type Hstring = *mut c_void;

#[repr(C, align(8))]
struct StringHeader([u8; 24]);

#[link(name = "combase", kind = "raw-dylib")]
unsafe extern "system" {
    fn RoGetActivationFactory(class: Hstring, iid: *const GUID, factory: *mut *mut c_void) -> i32;
    fn WindowsCreateStringReference(
        text: *const u16,
        length: u32,
        header: *mut StringHeader,
        string: *mut Hstring,
    ) -> i32;
}

const IID_STATICS: GUID = GUID::from_u128(0xdb32ab74_de52_4fe6_b7b6_95ff9f8395df);
const IID_DESKTOP_SUPPORT: GUID = GUID::from_u128(0xcdfefd63_e879_4134_b9a7_8283f05f9480);
const IID_ASYNC_INFO: GUID = GUID::from_u128(0x00000036_0000_0000_c000_000000000046);

// IInspectable occupies vtable slots 0-5.
const GET_DEFAULT: usize = 6;
const IS_SUPPORTED: usize = 6;
const IS_PINNING_ALLOWED: usize = 7;
const IS_CURRENT_APP_PINNED: usize = 8;
const REQUEST_PIN_CURRENT_APP: usize = 10;
const GET_RESULTS: usize = 8;
const GET_STATUS: usize = 7;
const STARTED: i32 = 0;
const COMPLETED: i32 = 1;

const IID_SHELL_LINK: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
const IID_PERSIST_FILE: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);
const IID_PROPERTY_STORE: GUID = GUID::from_u128(0x886d8eeb_8cf2_4446_8d02_cdba1dbdcf99);
// IUnknown occupies slots 0-2 of these vtables.
const LINK_GET_PATH: usize = 3;
const LINK_SET_PATH: usize = 20;
const FILE_LOAD: usize = 5;
const FILE_SAVE: usize = 6;
const STORE_GET: usize = 5;
const STORE_SET: usize = 6;
const STORE_COMMIT: usize = 7;
const VT_LPWSTR: u16 = 31;

/// `PKEY_AppUserModel_ID`'s format ID.
const GUID_APP_USER_MODEL: GUID = GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3);

/// `PKEY_AppUserModel_ID`.
#[repr(C)]
struct PropertyKey {
    format: GUID,
    id: u32,
}

const APP_ID_KEY: PropertyKey = PropertyKey {
    format: GUID_APP_USER_MODEL,
    id: 5,
};

/// A `PROPVARIANT` holding at most a string pointer (24 bytes on x64).
#[repr(C)]
struct Variant {
    kind: u16,
    reserved: [u16; 3],
    text: *mut u16,
    rest: usize,
}

#[path = "taskbar_pin_identity.rs"]
mod identity;
use identity::{app_id_for, shortcut_name_for, utf16};

const fn app_id() -> &'static [u16] {
    app_id_for(crate::APP, super::window::development_identity())
}

const fn shortcut_name() -> &'static [u16] {
    shortcut_name_for(crate::APP, super::window::development_identity())
}

/// Timer that polls a pending pin request on the UI thread.
pub(super) const TIMER: usize = 0x5049;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub(super) enum Pin {
    /// Not yet queried.
    Unknown = 0,
    Pinned = 1,
    Unpinned = 2,
    /// The query failed or is unsupported; never treated as pinned.
    Error = 3,
}

/// The pin state in the low byte; the upper bits count local changes, so a
/// query started before a pin or unpin cannot overwrite its result.
static STATE: AtomicU32 = AtomicU32::new(Pin::Unknown as u32);
static ALLOWED: AtomicBool = AtomicBool::new(false);
static QUERYING: AtomicBool = AtomicBool::new(false);
/// Set when a refresh arrives during a query, which then queries again.
static AGAIN: AtomicBool = AtomicBool::new(false);
/// Whether the settings menu last offered "Unpin" rather than "Pin".
#[cfg(any(feature = "calendar", feature = "files", feature = "people"))]
static PIN_CHECKED: AtomicBool = AtomicBool::new(false);
static REGISTERED: AtomicBool = AtomicBool::new(false);
static REQUEST: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

/// Gives this process its stable per-app identity; must run before the
/// window exists so its taskbar button carries the ID.
pub(super) fn identify() {
    // SAFETY: The ID is a static NUL-terminated string.
    unsafe { SetCurrentProcessExplicitAppUserModelID(app_id().as_ptr()) };
}

pub(super) fn state() -> Pin {
    match STATE.load(Ordering::Acquire) & 0xff {
        1 => Pin::Pinned,
        2 => Pin::Unpinned,
        3 => Pin::Error,
        _ => Pin::Unknown,
    }
}

/// Records a locally known change and invalidates queries in flight.
fn store(pin: Pin) {
    let _ = STATE.fetch_update(Ordering::AcqRel, Ordering::Acquire, |value| {
        Some((value & !0xff).wrapping_add(0x100) | pin as u32)
    });
}

/// Publishes a query result unless a local change happened since `since`.
fn publish(since: u32, pin: Pin) {
    let _ = STATE.fetch_update(Ordering::AcqRel, Ordering::Acquire, |value| {
        (value & !0xff == since & !0xff).then_some((since & !0xff) | pin as u32)
    });
}

/// Only a definite pin quits on dismissal.
pub(super) fn quits_on_dismiss() -> bool {
    state() == Pin::Pinned
}

/// The "Pin to taskbar" checkbox. Unchecking remains available when pinned;
/// checking is enabled only while Windows allows a new pin request.
#[cfg(any(feature = "calendar", feature = "files", feature = "people"))]
pub(super) fn menu_item(id: u32) -> (u32, &'static str, bool) {
    let pinned = state() == Pin::Pinned;
    // The menu is modal and the state may change while it is open; the
    // chosen entry must do what its checkbox showed.
    PIN_CHECKED.store(pinned, Ordering::Release);
    if pinned {
        return (id | super::chrome::CHECKED, "Pin to taskbar", true);
    }
    let available = ALLOWED.load(Ordering::Acquire) && REQUEST.load(Ordering::Acquire).is_null();
    (id, "Pin to taskbar", available)
}

/// Forgets the last observation and re-reads it: on activation the user may
/// have unpinned in Explorer, so dismissal stays resident (the safe state)
/// until a current answer arrives. Queries in flight are invalidated.
pub(super) fn revalidate() {
    if cfg!(test) {
        return;
    }
    store(Pin::Unknown);
    refresh();
}

/// Re-reads the pin state on a worker thread; the user may pin or unpin
/// from the taskbar at any time. A call during a query makes it query again.
pub(super) fn refresh() {
    if cfg!(test) {
        return;
    }
    AGAIN.store(true, Ordering::Release);
    if QUERYING.swap(true, Ordering::AcqRel) {
        return;
    }
    let started = super::worker::detach(|| {
        loop {
            AGAIN.store(false, Ordering::Release);
            let registered = !REGISTERED.swap(true, Ordering::AcqRel) && register();
            // Windows indexes a new shortcut within seconds; until then it
            // disallows pinning, so a fresh registration is asked again.
            let mut tries = if registered { 6 } else { 1 };
            loop {
                let since = STATE.load(Ordering::Acquire);
                let (pin, allowed) = query();
                ALLOWED.store(allowed, Ordering::Release);
                publish(since, pin);
                tries -= 1;
                if allowed || tries == 0 {
                    break;
                }
                // SAFETY: Sleeping this worker thread has no preconditions.
                unsafe { Sleep(2000) };
            }
            QUERYING.store(false, Ordering::Release);
            if !AGAIN.load(Ordering::Acquire) || QUERYING.swap(true, Ordering::AcqRel) {
                break;
            }
        }
    });
    if !started {
        QUERYING.store(false, Ordering::Release);
    }
}

/// Acts on the settings entry the user chose, as last labelled by
/// [`menu_item`]. Unchecking runs the shell's own "Unpin from taskbar" verb on
/// this app's Start menu shortcut, the same verb its context menu offers;
/// Windows has no unpin request for apps. Checking asks Windows to pin this
/// app; must run on the foreground UI thread, and completion is polled by
/// [`TIMER`]. `Err` carries the text to show.
#[cfg(any(feature = "calendar", feature = "files", feature = "people"))]
pub(super) fn request(window: HWND) -> Result<(), &'static str> {
    if PIN_CHECKED.load(Ordering::Acquire) {
        if !cfg!(test) && unpin(window) {
            // Resident is the safe state; the refresh confirms the result.
            store(Pin::Unpinned);
            refresh();
            return Ok(());
        }
        return Err("To unpin, right-click the taskbar button and choose Unpin");
    }
    pin(window)
}

fn pin(window: HWND) -> Result<(), &'static str> {
    const FAILED: &str = "Couldn't pin to the taskbar";
    if !REQUEST.load(Ordering::Acquire).is_null() || !ALLOWED.load(Ordering::Acquire) {
        return Err(FAILED);
    }
    let Some(manager) = manager() else {
        return Err(FAILED);
    };
    let mut operation: *mut c_void = ptr::null_mut();
    // SAFETY: The manager is live; the out pointer receives an owned reference.
    let status = unsafe {
        call_out(
            manager.0,
            REQUEST_PIN_CURRENT_APP,
            (&raw mut operation).cast(),
        )
    };
    if status < 0 || operation.is_null() {
        return Err(FAILED);
    }
    REQUEST.store(operation, Ordering::Release);
    // SAFETY: The timer belongs to this UI thread's live window.
    if unsafe { SetTimer(window, TIMER, 100, None) } == 0 {
        release(REQUEST.swap(ptr::null_mut(), Ordering::AcqRel));
        return Err(FAILED);
    }
    Ok(())
}

/// Invokes the "Unpin from taskbar" verb on this app's own Start menu shortcut
/// from the STA UI thread; `true` once the shell ran it.
#[cfg(any(feature = "calendar", feature = "files", feature = "people"))]
fn unpin(window: HWND) -> bool {
    let Some(mut path) = known_folder(&FOLDERID_Programs) else {
        return false;
    };
    path.extend_from_slice(shortcut_name());
    unpin_shortcut(&path, || {
        #[allow(clippy::cast_possible_truncation, reason = "The struct is 112 bytes")]
        let size = core::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        // SAFETY: An all-zero SHELLEXECUTEINFOW is a valid empty request.
        let mut info: SHELLEXECUTEINFOW = unsafe { core::mem::zeroed() };
        info.cbSize = size;
        info.fMask = SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
        info.hwnd = window;
        info.lpVerb = windows_sys::w!("taskbarunpin");
        info.lpFile = path.as_ptr();
        // SAFETY: The strings are NUL-terminated and outlive the synchronous call.
        unsafe { ShellExecuteExW(&raw mut info) != 0 }
    })
}

#[cfg(any(feature = "calendar", feature = "files", feature = "people"))]
fn unpin_shortcut(path: &[u16], invoke: impl FnOnce() -> bool) -> bool {
    let owned = {
        let Some((_link, file, store)) = shell_link() else {
            return false;
        };
        // SAFETY: The path is NUL-terminated and the file interface is live.
        (unsafe { call2(file.0, FILE_LOAD, path.as_ptr() as usize, 0) }) >= 0
            && read_id(store.0) == Id::Ours
    };
    owned && invoke()
}

/// Polls a pending request; on completion records a granted pin and re-reads
/// the state, since the user may have declined.
pub(super) fn poll(window: HWND) {
    let operation = REQUEST.load(Ordering::Acquire);
    if !operation.is_null() {
        match status(operation) {
            Some(STARTED) => return,
            Some(COMPLETED) if result(operation) == Some(true) => store(Pin::Pinned),
            _ => {}
        }
        release(REQUEST.swap(ptr::null_mut(), Ordering::AcqRel));
    }
    // SAFETY: The timer belongs to this UI thread's window.
    unsafe { KillTimer(window, TIMER) };
    refresh();
}

/// Queries pin state with the calling thread joined to the multithreaded
/// apartment; returns the state and whether pin requests are allowed.
fn query() -> (Pin, bool) {
    // SAFETY: Joins this worker thread to the MTA with no reserved pointer.
    let joined = unsafe { CoInitializeEx(ptr::null(), COINIT_MULTITHREADED as u32) } >= 0;
    let answer =
        manager().map_or((Pin::Error, false), |manager| {
            let supported = flag(manager.0, IS_SUPPORTED) == Some(true);
            let allowed = supported && flag(manager.0, IS_PINNING_ALLOWED) == Some(true);
            if !supported {
                return (Pin::Error, false);
            }
            let mut operation: *mut c_void = ptr::null_mut();
            // SAFETY: The manager is live; the out pointer receives an owned reference.
            let status = unsafe {
                call_out(
                    manager.0,
                    IS_CURRENT_APP_PINNED,
                    (&raw mut operation).cast(),
                )
            };
            if status < 0 || operation.is_null() {
                return (Pin::Error, allowed);
            }
            let operation = Owned(operation);
            let pin = wait(operation.0).map_or(Pin::Error, |pinned| {
                if pinned { Pin::Pinned } else { Pin::Unpinned }
            });
            (pin, allowed)
        });
    if joined {
        // SAFETY: Balances the successful CoInitializeEx on this thread.
        unsafe { CoUninitialize() };
    }
    answer
}

/// Keeps this app's Start menu shortcut pointing at the running executable
/// with its ID. A current shortcut is only read. A missing or stale one is
/// rewritten unless it has another app ID, and only then are this executable's
/// existing ID-less taskbar pins given the ID.
/// Returns whether the shortcut was written.
fn register() -> bool {
    // SAFETY: Joins this worker thread to the MTA with no reserved pointer.
    let joined = unsafe { CoInitializeEx(ptr::null(), COINIT_MULTITHREADED as u32) } >= 0;
    let mut written = false;
    if let (Some(exe), Some(mut path)) = (module_path(), known_folder(&FOLDERID_Programs)) {
        path.extend_from_slice(shortcut_name());
        let fresh = setup::missing(&path);
        written = update(&path, &exe, true);
        setup::registered(fresh, written);
        if written {
            adopt_pins(&exe);
        }
    }
    if joined {
        // SAFETY: Balances the successful CoInitializeEx on this thread.
        unsafe { CoUninitialize() };
    }
    written
}

fn adopt_pins(exe: &[u16]) {
    /// `SHCNE_UPDATEITEM`.
    const UPDATE_ITEM: i32 = 0x2000;
    const TASKBAR: [u16; 9] = utf16(b"\\TaskBar\\");
    const PATTERN: [u16; 6] = utf16(b"*.lnk\0");
    let Some(mut folder) = known_folder(&FOLDERID_UserPinned) else {
        return;
    };
    folder.extend_from_slice(&TASKBAR);
    let mut pattern = folder.clone();
    pattern.extend_from_slice(&PATTERN);
    // SAFETY: All-zero bytes are a valid WIN32_FIND_DATAW.
    let mut found: WIN32_FIND_DATAW = unsafe { core::mem::zeroed() };
    // SAFETY: The pattern is NUL-terminated and `found` is writable.
    let search = unsafe { FindFirstFileW(pattern.as_ptr(), &raw mut found) };
    if search == INVALID_HANDLE_VALUE {
        return;
    }
    loop {
        let name = &found.cFileName;
        let length = name
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(name.len());
        let mut path = folder.clone();
        path.extend_from_slice(&name[..length]);
        path.push(0);
        if update(&path, exe, false) {
            // SAFETY: The path is NUL-terminated; the hint has no outputs.
            unsafe {
                SHChangeNotify(UPDATE_ITEM, SHCNF_PATHW, path.as_ptr().cast(), ptr::null());
            }
        }
        // SAFETY: The search handle is live and `found` is writable.
        if unsafe { FindNextFileW(search, &raw mut found) } == 0 {
            break;
        }
    }
    // SAFETY: Closes the search handle opened above.
    unsafe { FindClose(search) };
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Id {
    Absent,
    Ours,
    Other,
}

fn shell_link() -> Option<(Owned, Owned, Owned)> {
    let mut link = ptr::null_mut();
    // SAFETY: Creates an owned in-process IShellLinkW reference.
    let created = unsafe {
        CoCreateInstance(
            &ShellLink,
            ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_SHELL_LINK,
            &raw mut link,
        )
    };
    if created < 0 || link.is_null() {
        return None;
    }
    let link = Owned(link);
    let file = query_interface(link.0, &IID_PERSIST_FILE)?;
    let store = query_interface(link.0, &IID_PROPERTY_STORE)?;
    Some((link, file, store))
}

/// Loads the shortcut at NUL-terminated `path`. With `create`, (re)writes it
/// unless it already targets `exe` with this app's ID or has another ID.
/// Otherwise only gives an ID-less shortcut to `exe` the ID.
/// Returns whether it was saved.
fn update(path: &[u16], exe: &[u16], create: bool) -> bool {
    const STGM_READWRITE: usize = 2;
    let Some((link, file, store)) = shell_link() else {
        return false;
    };
    // SAFETY: IPersistFile::Load reads the NUL-terminated path (STGM_READ).
    let loaded = unsafe { call2(file.0, FILE_LOAD, path.as_ptr() as usize, 0) } >= 0;
    if !loaded {
        if !create {
            return false;
        }
        // Never replace a shortcut that exists but cannot be inspected.
        // SAFETY: The path is NUL-terminated.
        let attributes = unsafe { GetFileAttributesW(path.as_ptr()) };
        if attributes != INVALID_FILE_ATTRIBUTES
            || !matches!(
                unsafe { GetLastError() },
                ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND
            )
        {
            return false;
        }
    }
    let (target, id) = if loaded {
        (targets(link.0, exe), read_id(store.0))
    } else {
        (false, Id::Absent)
    };
    if !needs_update(create, target, id) {
        return false;
    }
    if loaded {
        // A read-only load cannot change the property store. Recheck the link
        // after reopening it in case another process updated it in between.
        // SAFETY: The path is NUL-terminated and the file interface is live.
        if unsafe { call2(file.0, FILE_LOAD, path.as_ptr() as usize, STGM_READWRITE) } < 0
            || !needs_update(create, targets(link.0, exe), read_id(store.0))
        {
            return false;
        }
    }
    // SAFETY: SetPath copies the NUL-terminated executable path.
    if create && unsafe { call_out(link.0, LINK_SET_PATH, exe.as_ptr().cast_mut().cast()) } < 0 {
        return false;
    }
    let key = APP_ID_KEY;
    let value = Variant {
        kind: VT_LPWSTR,
        reserved: [0; 3],
        text: app_id().as_ptr().cast_mut(),
        rest: 0,
    };
    // SAFETY: SetValue copies the key and string; Commit and Save take only
    // the live store, the NUL-terminated path and a BOOL.
    unsafe {
        call2(
            store.0,
            STORE_SET,
            (&raw const key) as usize,
            (&raw const value) as usize,
        ) >= 0
            && call0(store.0, STORE_COMMIT) >= 0
            && call2(file.0, FILE_SAVE, path.as_ptr() as usize, 1) >= 0
    }
}

fn needs_update(create: bool, target: bool, id: Id) -> bool {
    if create {
        id != Id::Other && !(target && id == Id::Ours)
    } else {
        target && id == Id::Absent
    }
}

fn targets(link: *mut c_void, exe: &[u16]) -> bool {
    const SLGP_RAWPATH: usize = 4;
    let mut target = alloc::vec![0_u16; 1024];
    // SAFETY: GetPath writes at most the buffer's length, NUL included; the
    // find data is optional.
    let read = unsafe {
        call4(
            link,
            LINK_GET_PATH,
            target.as_mut_ptr() as usize,
            target.len(),
            0,
            SLGP_RAWPATH,
        )
    };
    read == 0 && same(&target, exe)
}

fn read_id(store: *mut c_void) -> Id {
    let key = APP_ID_KEY;
    let mut value = Variant {
        kind: 0,
        reserved: [0; 3],
        text: ptr::null_mut(),
        rest: 0,
    };
    // SAFETY: GetValue writes one PROPVARIANT, owned by this caller.
    if unsafe {
        call2(
            store,
            STORE_GET,
            (&raw const key) as usize,
            (&raw mut value) as usize,
        )
    } < 0
    {
        return Id::Other;
    }
    match value.kind {
        0 => Id::Absent,
        VT_LPWSTR if !value.text.is_null() => {
            // SAFETY: A VT_LPWSTR value is a NUL-terminated string.
            let ours = unsafe { CompareStringOrdinal(value.text, -1, app_id().as_ptr(), -1, 1) }
                == CSTR_EQUAL;
            // SAFETY: The caller owns the string, allocated with CoTaskMemAlloc.
            unsafe { CoTaskMemFree(value.text.cast()) };
            if ours { Id::Ours } else { Id::Other }
        }
        _ => Id::Other,
    }
}

/// Whether two NUL-terminated paths are equal, ignoring case.
fn same(left: &[u16], right: &[u16]) -> bool {
    // SAFETY: Both slices contain a terminating NUL.
    unsafe { CompareStringOrdinal(left.as_ptr(), -1, right.as_ptr(), -1, 1) == CSTR_EQUAL }
}

/// The running executable's NUL-terminated path.
fn module_path() -> Option<Vec<u16>> {
    let mut path = alloc::vec![0_u16; 32_768];
    // SAFETY: The buffer holds 32,768 units, the maximum path length.
    let length = unsafe { GetModuleFileNameW(ptr::null_mut(), path.as_mut_ptr(), 32_768) } as usize;
    if length == 0 || length >= path.len() {
        return None;
    }
    path.truncate(length + 1);
    Some(path)
}

/// A known folder's path, without a terminating NUL.
fn known_folder(id: &GUID) -> Option<Vec<u16>> {
    let mut text = ptr::null_mut();
    // SAFETY: Writes an owned CoTaskMemAlloc string, freed below in all cases.
    let status = unsafe { SHGetKnownFolderPath(id, 0, ptr::null_mut(), &raw mut text) };
    let path = (status >= 0 && !text.is_null()).then(|| {
        // SAFETY: On success the string is NUL-terminated.
        let mut length = 0;
        while unsafe { *text.add(length) } != 0 {
            length += 1;
        }
        // SAFETY: `length` units precede the NUL.
        unsafe { core::slice::from_raw_parts(text, length) }.to_vec()
    });
    // SAFETY: Frees the string Windows allocated (null is allowed).
    unsafe { CoTaskMemFree(text.cast()) };
    path
}

/// Waits up to two seconds for a worker-thread operation.
fn wait(operation: *mut c_void) -> Option<bool> {
    for _ in 0..100 {
        match status(operation)? {
            STARTED => {
                // SAFETY: Sleeping the worker thread has no preconditions.
                unsafe { Sleep(20) };
            }
            COMPLETED => return result(operation),
            _ => return None,
        }
    }
    None
}

struct Owned(*mut c_void);

impl Drop for Owned {
    fn drop(&mut self) {
        release(self.0);
    }
}

fn manager() -> Option<Owned> {
    // 31 characters and a terminating NUL.
    const CLASS: [u16; 32] = utf16(b"Windows.UI.Shell.TaskbarManager\0");
    let mut header = StringHeader([0; 24]);
    let mut name = ptr::null_mut();
    // SAFETY: The NUL-terminated constant outlives the reference string,
    // which is used only within this function while `header` is alive.
    let created =
        unsafe { WindowsCreateStringReference(CLASS.as_ptr(), 31, &raw mut header, &raw mut name) };
    if created < 0 {
        return None;
    }
    let mut factory = ptr::null_mut();
    // SAFETY: The class name is a valid HSTRING; the factory is owned below.
    if unsafe { RoGetActivationFactory(name, &IID_STATICS, &raw mut factory) } < 0 {
        return None;
    }
    let factory = Owned(factory);
    // Desktop apps may use the manager only where Windows declares support.
    query_interface(factory.0, &IID_DESKTOP_SUPPORT)?;
    let mut manager: *mut c_void = ptr::null_mut();
    // SAFETY: GetDefault writes an owned ITaskbarManager reference.
    let status = unsafe { call_out(factory.0, GET_DEFAULT, (&raw mut manager).cast()) };
    (status >= 0 && !manager.is_null()).then_some(Owned(manager))
}

fn slot(object: *mut c_void, index: usize) -> usize {
    // SAFETY: Callers pass live COM objects whose vtables have `index`.
    unsafe { *(*object.cast::<*const usize>()).add(index) }
}

unsafe fn call_out(object: *mut c_void, index: usize, out: *mut c_void) -> i32 {
    // SAFETY: The caller names a method taking one out pointer.
    let method: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32 =
        unsafe { core::mem::transmute(slot(object, index)) };
    // SAFETY: Guaranteed by the caller.
    unsafe { method(object, out) }
}

unsafe fn call0(object: *mut c_void, index: usize) -> i32 {
    // SAFETY: The caller names a method taking no arguments.
    let method: unsafe extern "system" fn(*mut c_void) -> i32 =
        unsafe { core::mem::transmute(slot(object, index)) };
    // SAFETY: Guaranteed by the caller.
    unsafe { method(object) }
}

/// Calls a method taking two pointer-sized (or narrower integer) arguments.
unsafe fn call2(object: *mut c_void, index: usize, first: usize, second: usize) -> i32 {
    // SAFETY: The caller names a method with this shape on x64.
    let method: unsafe extern "system" fn(*mut c_void, usize, usize) -> i32 =
        unsafe { core::mem::transmute(slot(object, index)) };
    // SAFETY: Guaranteed by the caller.
    unsafe { method(object, first, second) }
}

unsafe fn call4(
    object: *mut c_void,
    index: usize,
    first: usize,
    second: usize,
    third: usize,
    fourth: usize,
) -> i32 {
    // SAFETY: The caller names a method with this shape on x64.
    let method: unsafe extern "system" fn(*mut c_void, usize, usize, usize, usize) -> i32 =
        unsafe { core::mem::transmute(slot(object, index)) };
    // SAFETY: Guaranteed by the caller.
    unsafe { method(object, first, second, third, fourth) }
}

fn flag(object: *mut c_void, index: usize) -> Option<bool> {
    let mut value = 0u8;
    // SAFETY: Boolean property getters write one byte.
    (unsafe { call_out(object, index, (&raw mut value).cast()) } >= 0).then_some(value != 0)
}

fn result(operation: *mut c_void) -> Option<bool> {
    flag(operation, GET_RESULTS)
}

fn status(operation: *mut c_void) -> Option<i32> {
    let info = query_interface(operation, &IID_ASYNC_INFO)?;
    let mut value = 0i32;
    // SAFETY: IAsyncInfo::get_Status writes one AsyncStatus value.
    (unsafe { call_out(info.0, GET_STATUS, (&raw mut value).cast()) } >= 0).then_some(value)
}

fn query_interface(object: *mut c_void, iid: &GUID) -> Option<Owned> {
    // SAFETY: Slot 0 of every COM vtable is QueryInterface.
    let method: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
        unsafe { core::mem::transmute(slot(object, 0)) };
    let mut out = ptr::null_mut();
    // SAFETY: On success `out` holds an owned reference.
    (unsafe { method(object, iid, &raw mut out) } >= 0 && !out.is_null()).then_some(Owned(out))
}

fn release(object: *mut c_void) {
    if object.is_null() {
        return;
    }
    // SAFETY: Slot 2 of every COM vtable is Release; the caller owns one reference.
    let method: unsafe extern "system" fn(*mut c_void) -> u32 =
        unsafe { core::mem::transmute(slot(object, 2)) };
    // SAFETY: Releases exactly the reference the caller owns.
    unsafe { method(object) };
}

#[cfg(test)]
pub(super) fn set_for_test(pin: Pin, allowed: bool) {
    store(pin);
    ALLOWED.store(allowed, Ordering::Release);
}

#[cfg(test)]
pub(super) fn query_for_test() -> Pin {
    query().0
}

/// Publishes `found` from a query that started before a local change to
/// `changed`; returns the resulting state.
#[cfg(test)]
pub(super) fn stale_query_for_test(changed: Pin, found: Pin) -> Pin {
    let since = STATE.load(Ordering::Acquire);
    store(changed);
    publish(since, found);
    state()
}

#[cfg(test)]
#[path = "taskbar_pin_tests.rs"]
mod tests;
