#![allow(unsafe_code)]
//! Presence of other people and of the signed-in user from the running
//! Teams client, through the Office IM provider COM contract that Outlook
//! uses (issue #77). Graph is the fallback when the provider is unavailable.
//!
//! Teams must be the default IM provider, running and signed in to the
//! confirmed account. Calls are late-bound `IDispatch` calls by name: no
//! Microsoft binary or type library is shipped, and no Teams token or store
//! is read. Each query runs on its own thread in the multithreaded
//! apartment and never blocks the caller. An answer later than
//! [`MAX_AGE_MS`] is dropped. At most [`MAX_QUERIES`] queries run at once,
//! so the list and opened profiles do not drop each other; a call that
//! never returns keeps its thread and its slot.

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};

use companion::presence::{self, Presence};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, ERROR_PATH_NOT_FOUND, GetLastError,
    INVALID_HANDLE_VALUE, SysAllocStringLen, SysStringLen,
};
use windows_sys::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    DISPATCH_METHOD, DISPATCH_PROPERTYGET,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayCreateVector, SafeArrayUnaccessData,
};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, Sleep};
use windows_sys::Win32::System::Variant::{
    VT_ARRAY, VT_BSTR, VT_DISPATCH, VT_EMPTY, VT_I4, VT_INT, VT_UNKNOWN, VariantClear,
};
use windows_sys::core::GUID;

/// New Teams' IM provider (`DefaultIMApp` = `MsTeams`). Classic Teams is
/// retired; a stale classic entry is not used.
const CLSID_NEW: GUID = GUID::from_u128(0x8843_5f68_ffc1_445f_8edf_ef78_b84b_a1c7);
const IID_DISPATCH: GUID = GUID::from_u128(0x0002_0400_0000_0000_c000_0000_0000_0046);
const IID_NULL: GUID = GUID::from_u128(0);
/// The contract version Office asks for.
const VERSION: &str = "15.0.0.0";
const AUTHENTICATED: &str = "<authenticationinfo>";
/// `OIInterface.oiInterfaceILyncClient`.
const LYNC_CLIENT: i32 = 1;
/// `ClientState.ucClientStateSignedIn`.
const SIGNED_IN: i32 = 3;
/// `ContactInformationType.ucPresenceAvailability`.
const AVAILABILITY: i32 = 0;
/// `ContactInformationType.ucPresenceActivityId`.
const ACTIVITY: i32 = 1;
/// `ContactSubscriptionRefreshRate.ucSubscriptionRefreshRateHigh`.
const REFRESH_HIGH: i32 = 1;
/// Polls for subscribed values, then reads what arrived. Teams answered
/// after about 2.5 s in a live probe.
const POLL_MS: u32 = 250;
const POLLS: u32 = 20;
/// The oldest answer that is still delivered, from the query's start.
const MAX_AGE_MS: u64 = 10_000;

/// Query threads that are running (or never returned).
static RUNNING: AtomicU32 = AtomicU32::new(0);
/// Bounds the threads that a hung Teams client can hold.
const MAX_QUERIES: u32 = 4;

type Found = Vec<(String, Presence)>;

/// The default IM provider's CLSID when it is new Teams and reports itself up
/// and running. Reads two current-user registry values; no COM.
pub(super) fn provider() -> Result<Option<GUID>, ()> {
    let mut name = [0_u16; 16];
    let mut bytes = 32_u32;
    // SAFETY: Static NUL-terminated strings; `name` holds `bytes` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows_sys::w!("Software\\IM Providers"),
            windows_sys::w!("DefaultIMApp"),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            name.as_mut_ptr().cast(),
            &raw mut bytes,
        )
    };
    if status != 0 {
        return missing_registry_value(status);
    }
    let name = name
        .get(..(bytes as usize / 2).saturating_sub(1))
        .ok_or(())?;
    if name != wide("MsTeams").as_slice() {
        return Ok(None);
    }
    let mut running = 0_u32;
    let mut bytes = 4_u32;
    // SAFETY: Static NUL-terminated strings; `running` holds four bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows_sys::w!("Software\\IM Providers\\MsTeams"),
            windows_sys::w!("UpAndRunning"),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            (&raw mut running).cast(),
            &raw mut bytes,
        )
    };
    if status != 0 {
        return missing_registry_value(status);
    }
    if running != 2 {
        return Ok(None);
    }
    Ok(teams_running()?.then_some(CLSID_NEW))
}

fn missing_registry_value(status: u32) -> Result<Option<GUID>, ()> {
    if matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        Ok(None)
    } else {
        Err(())
    }
}

fn teams_running() -> Result<bool, ()> {
    let mut session = 0;
    // SAFETY: The output pointer is valid.
    if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &raw mut session) } == 0 {
        return Err(());
    }
    // SAFETY: A process snapshot takes no caller-owned pointers.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(());
    }
    let mut entry = PROCESSENTRY32W {
        dwSize: u32::try_from(core::mem::size_of::<PROCESSENTRY32W>())
            .expect("PROCESSENTRY32W fits in u32"),
        ..Default::default()
    };
    // SAFETY: The snapshot and initialized entry are valid.
    let mut more = unsafe { Process32FirstW(snapshot, &raw mut entry) } != 0;
    let mut found = false;
    let mut failed = !more;
    while more {
        let length = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = &entry.szExeFile[..length];
        let mut process_session = 0;
        // SAFETY: The output pointer is valid.
        if name.len() == b"ms-teams.exe".len()
            && name.iter().zip(b"ms-teams.exe").all(|(&unit, &ascii)| {
                unit == u16::from(ascii)
                    || (ascii.is_ascii_lowercase() && unit == u16::from(ascii.to_ascii_uppercase()))
            })
        {
            if unsafe { ProcessIdToSessionId(entry.th32ProcessID, &raw mut process_session) } == 0 {
                failed = true;
            } else if process_session == session {
                found = true;
                break;
            }
        }
        // SAFETY: The snapshot and entry remain valid.
        more = unsafe { Process32NextW(snapshot, &raw mut entry) } != 0;
        // SAFETY: GetLastError reads this thread's last error.
        if !more && unsafe { GetLastError() } != ERROR_NO_MORE_FILES {
            failed = true;
        }
    }
    // SAFETY: A successful snapshot returns an owned handle.
    unsafe { CloseHandle(snapshot) };
    if found {
        Ok(true)
    } else if failed {
        Err(())
    } else {
        Ok(false)
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// Starts a query for `(object ID, address)` pairs at the Teams provider
/// `clsid`, plus the signed-in user as `me` (the confirmed object ID).
/// `deliver` distinguishes a valid result from a failed, mismatched or stale
/// query. The caller can use another provider after a failure.
pub(super) fn presences(
    clsid: GUID,
    (me, principal, mail): (String, Option<String>, Option<String>),
    contacts: Vec<(String, String)>,
    deliver: impl FnOnce(Result<Found, ()>) + Send + 'static,
) -> bool {
    if RUNNING
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |running| {
            (running < MAX_QUERIES).then_some(running + 1)
        })
        .is_err()
    {
        return false;
    }
    // SAFETY: GetTickCount64 has no preconditions.
    let started = unsafe { GetTickCount64() };
    let detached = super::worker::detach(move || {
        // SAFETY: Joins this new thread to the multithreaded apartment, so
        // cross-process calls never pump a window's messages; balanced
        // below.
        let initialized = unsafe { CoInitializeEx(ptr::null(), COINIT_MULTITHREADED as u32) } >= 0;
        let found = query(
            &clsid,
            (&me, principal.as_deref(), mail.as_deref()),
            &contacts,
        );
        if initialized {
            // SAFETY: Balances the successful CoInitializeEx above; every
            // COM reference was released when `query` returned.
            unsafe { CoUninitialize() };
        }
        RUNNING.fetch_sub(1, Ordering::AcqRel);
        // SAFETY: GetTickCount64 has no preconditions.
        let age = unsafe { GetTickCount64() }.saturating_sub(started);
        deliver(found.filter(|_| age <= MAX_AGE_MS).ok_or(()));
    });
    if !detached {
        RUNNING.fetch_sub(1, Ordering::AcqRel);
    }
    detached
}

fn query(
    clsid: &GUID,
    (me, principal, mail): (&str, Option<&str>, Option<&str>),
    contacts: &[(String, String)],
) -> Option<Found> {
    let client = Dispatch::create(clsid)?;
    let info = client.call("GetAuthenticationInfo", &mut [Variant::text(VERSION)?])?;
    if info.string()? != AUTHENTICATED {
        return None;
    }
    let lync = client
        .call(
            "GetInterface",
            &mut [Variant::text(VERSION)?, Variant::number(LYNC_CLIENT)],
        )?
        .dispatch()?;
    if lync.get("State")?.int()? != SIGNED_IN {
        return None;
    }
    let uri = lync.get("Uri")?.string()?;
    if !presence::same_account(&uri, principal, mail) {
        return None;
    }
    let manager = lync.get("ContactManager")?.dispatch()?;
    let mut people = Vec::new();
    let me = (String::from(me), uri);
    for (id, address) in contacts
        .iter()
        .filter(|(id, _)| !id.eq_ignore_ascii_case(&me.0))
        .chain(core::iter::once(&me))
    {
        let contact = Variant::text(address)
            .and_then(|uri| manager.call("GetContactByUri", &mut [uri]))
            .and_then(Variant::dispatch);
        if let Some(contact) = contact {
            people.push((id, contact));
        }
    }
    if people.is_empty() {
        return Some(Vec::new());
    }
    let subscription = manager.call("CreateSubscription", &mut [])?.dispatch()?;
    for (_, contact) in &people {
        subscription.call("AddContact", &mut [Variant::object(contact)])?;
    }
    subscription.call(
        "Subscribe",
        &mut [
            Variant::number(REFRESH_HIGH),
            Variant::ints(&[AVAILABILITY, ACTIVITY])?,
        ],
    )?;
    let read = |contact: &Dispatch| {
        contact
            .call(
                "GetContactInformation",
                &mut [Variant::number(AVAILABILITY)],
            )
            .and_then(|value| value.int())
            .unwrap_or(0)
    };
    for _ in 0..POLLS {
        if people.iter().all(|(_, contact)| read(contact) != 0) {
            break;
        }
        // SAFETY: Plain sleep on the query thread.
        unsafe { Sleep(POLL_MS) };
    }
    // Teams reported Offline for its own signed-in, active user in live
    // probes, so the user's own Offline is not shown (issue #77).
    let found = people
        .iter()
        .filter_map(|(id, contact)| Some(((*id).clone(), presence::office_family(read(contact))?)))
        .filter(|(id, state)| !(id == &me.0 && *state == Presence::Offline))
        .collect();
    let _ = subscription.call("Unsubscribe", &mut []);
    Some(found)
}

/// One owned `IDispatch` reference.
struct Dispatch(*mut c_void);

impl Dispatch {
    fn create(clsid: &GUID) -> Option<Self> {
        let mut object: *mut c_void = ptr::null_mut();
        // SAFETY: The IDs are valid; on success `object` is an owned
        // reference.
        let status = unsafe {
            CoCreateInstance(
                clsid,
                ptr::null_mut(),
                CLSCTX_LOCAL_SERVER,
                &IID_DISPATCH,
                &raw mut object,
            )
        };
        (status >= 0 && !object.is_null()).then_some(Self(object))
    }

    fn slot(&self, index: usize) -> usize {
        // SAFETY: `self.0` is a live `IDispatch`; its vtable has 7 slots.
        unsafe { *(*self.0.cast::<*const usize>()).add(index) }
    }

    fn get(&self, name: &str) -> Option<Variant> {
        self.invoke(name, DISPATCH_PROPERTYGET, &mut [])
    }

    fn call(&self, name: &str, args: &mut [Variant]) -> Option<Variant> {
        self.invoke(name, DISPATCH_METHOD, args)
    }

    /// Calls `name` with `args` in written order.
    fn invoke(&self, name: &str, flags: u16, args: &mut [Variant]) -> Option<Variant> {
        let mut name = wide(name);
        name.push(0);
        let names = [name.as_ptr()];
        let mut id = 0_i32;
        // SAFETY: Slot 5 is GetIDsOfNames; one NUL-terminated name in, one
        // ID out.
        let status = unsafe {
            let method: unsafe extern "system" fn(
                *mut c_void,
                *const GUID,
                *const *const u16,
                u32,
                u32,
                *mut i32,
            ) -> i32 = core::mem::transmute(self.slot(5));
            method(self.0, &IID_NULL, names.as_ptr(), 1, 0, &raw mut id)
        };
        if status < 0 {
            return None;
        }
        // IDispatch takes arguments last first.
        args.reverse();
        let mut params = DispParams {
            args: args.as_mut_ptr(),
            named: ptr::null_mut(),
            count: u32::try_from(args.len()).ok()?,
            named_count: 0,
        };
        let mut result = Variant::EMPTY;
        // SAFETY: Slot 6 is Invoke; `params` points at `args`, which the
        // callee only reads; `result` receives an owned value; no exception
        // details are asked for.
        let status = unsafe {
            let method: unsafe extern "system" fn(
                *mut c_void,
                i32,
                *const GUID,
                u32,
                u16,
                *mut DispParams,
                *mut Variant,
                *mut c_void,
                *mut u32,
            ) -> i32 = core::mem::transmute(self.slot(6));
            method(
                self.0,
                id,
                &IID_NULL,
                0,
                flags,
                &raw mut params,
                &raw mut result,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        (status >= 0).then_some(result)
    }
}

impl Drop for Dispatch {
    fn drop(&mut self) {
        // SAFETY: Slot 2 is Release; this owns one reference.
        unsafe {
            let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                core::mem::transmute(self.slot(2));
            release(self.0);
        }
    }
}

#[repr(C)]
struct DispParams {
    args: *mut Variant,
    named: *mut i32,
    count: u32,
    named_count: u32,
}

/// The `VARIANT` layout: a type, three reserved words, then a union of two
/// pointers. Owned values are cleared on drop.
#[repr(C)]
struct Variant {
    kind: u16,
    reserved: [u16; 3],
    value: usize,
    extra: usize,
}

const _: () = assert!(
    core::mem::size_of::<Variant>()
        == core::mem::size_of::<windows_sys::Win32::System::Variant::VARIANT>()
);

impl Variant {
    const EMPTY: Self = Self {
        kind: VT_EMPTY,
        reserved: [0; 3],
        value: 0,
        extra: 0,
    };

    fn number(value: i32) -> Self {
        Self {
            kind: VT_I4,
            value: u32::from_ne_bytes(value.to_ne_bytes()) as usize,
            ..Self::EMPTY
        }
    }

    fn text(text: &str) -> Option<Self> {
        let wide = wide(text);
        // SAFETY: `wide` holds that many units; the string is owned by the
        // variant and freed when it is cleared.
        let string = unsafe { SysAllocStringLen(wide.as_ptr(), u32::try_from(wide.len()).ok()?) };
        (!string.is_null()).then_some(Self {
            kind: VT_BSTR,
            value: string as usize,
            ..Self::EMPTY
        })
    }

    /// A counted reference to `object`, released when cleared.
    fn object(object: &Dispatch) -> Self {
        // SAFETY: Slot 1 is AddRef on a live reference.
        unsafe {
            let add: unsafe extern "system" fn(*mut c_void) -> u32 =
                core::mem::transmute(object.slot(1));
            add(object.0);
        }
        Self {
            kind: VT_DISPATCH,
            value: object.0 as usize,
            ..Self::EMPTY
        }
    }

    /// A one-dimensional array of 32-bit integers.
    fn ints(values: &[i32]) -> Option<Self> {
        // SAFETY: Creates a vector of `values.len()` integers, owned by the
        // variant and destroyed when it is cleared.
        let array = unsafe { SafeArrayCreateVector(VT_I4, 0, u32::try_from(values.len()).ok()?) };
        if array.is_null() {
            return None;
        }
        let variant = Self {
            kind: VT_ARRAY | VT_I4,
            value: array as usize,
            ..Self::EMPTY
        };
        let mut data: *mut c_void = ptr::null_mut();
        // SAFETY: The array holds `values.len()` integers; access is
        // balanced below.
        if unsafe { SafeArrayAccessData(array, &raw mut data) } < 0 {
            return None;
        }
        // SAFETY: `data` points at `values.len()` integers.
        unsafe {
            ptr::copy_nonoverlapping(values.as_ptr(), data.cast::<i32>(), values.len());
            SafeArrayUnaccessData(array);
        }
        Some(variant)
    }

    fn int(&self) -> Option<i32> {
        u32::try_from(self.value & 0xFFFF_FFFF)
            .ok()
            .filter(|_| matches!(self.kind, VT_I4 | VT_INT))
            .map(|value| i32::from_ne_bytes(value.to_ne_bytes()))
    }

    fn string(&self) -> Option<String> {
        if self.kind != VT_BSTR || self.value == 0 {
            return (self.kind == VT_BSTR).then(String::new);
        }
        let string = self.value as *const u16;
        // SAFETY: A system string; its length is stored before it.
        let units = unsafe { core::slice::from_raw_parts(string, SysStringLen(string) as usize) };
        String::from_utf16(units).ok()
    }

    /// Takes the object reference out of the variant.
    fn dispatch(mut self) -> Option<Dispatch> {
        let object = self.value as *mut c_void;
        if object.is_null() {
            return None;
        }
        match self.kind {
            VT_DISPATCH => {
                self.kind = VT_EMPTY;
                Some(Dispatch(object))
            }
            VT_UNKNOWN => {
                let mut found: *mut c_void = ptr::null_mut();
                // SAFETY: Slot 0 is QueryInterface on a live reference; on
                // success `found` is an owned reference. `self` keeps its
                // own reference and releases it when cleared.
                let status = unsafe {
                    let query: unsafe extern "system" fn(
                        *mut c_void,
                        *const GUID,
                        *mut *mut c_void,
                    ) -> i32 = core::mem::transmute(*(*object.cast::<*const usize>()));
                    query(object, &IID_DISPATCH, &raw mut found)
                };
                (status >= 0 && !found.is_null()).then_some(Dispatch(found))
            }
            _ => None,
        }
    }
}

impl Drop for Variant {
    fn drop(&mut self) {
        if self.kind != VT_EMPTY {
            // SAFETY: The variant owns its value; the layout matches
            // `VARIANT`.
            unsafe { VariantClear((&raw mut *self).cast()) };
        }
    }
}
