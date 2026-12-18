#![allow(unsafe_code)]
//! Asks the installed `OneDrive` client to open its Share dialog through its
//! COM interface ([`companion::share`], issue #5). A failure only hides the
//! action or reports that the dialog did not open. Nothing here changes
//! access.

#[cfg(feature = "broker-auth")]
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

#[cfg(feature = "broker-auth")]
use windows_sys::Win32::Foundation::ERROR_NO_MORE_ITEMS;
use windows_sys::Win32::Foundation::{SysAllocStringLen, SysFreeString};
use windows_sys::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoAllowSetForegroundWindow, CoCreateInstance,
    CoInitializeEx, CoUninitialize,
};
#[cfg(feature = "broker-auth")]
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_QWORD, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW,
    RegGetValueW, RegOpenKeyExW, RegQueryInfoKeyW,
};
use windows_sys::core::GUID;

#[cfg(feature = "broker-auth")]
use super::utf;

/// The `OneDrive` client's local COM server.
const CLSID_ONEDRIVE: GUID = GUID::from_u128(0x9426_9c4e_071a_4116_90e6_52e5_5706_7e4e);
/// The interface with the one string-in, string-out method used here.
const IID_INVOKE: GUID = GUID::from_u128(0x6a82_1279_ab49_48f8_9a27_f6c5_9b4f_f024);
/// The method's vtable slot, after the three `IUnknown` methods.
const INVOKE: usize = 3;
/// The longest registry text read (key names, tenant and account IDs).
#[cfg(feature = "broker-auth")]
const MAX_TEXT: u32 = 128;

/// The account ID of the one `OneDrive` work account configured for
/// `tenant`, or `None` (no `OneDrive`, no match or more than one match).
/// Reads the current user's `OneDrive` settings; no network or COM.
#[cfg(feature = "broker-auth")]
pub(super) fn account(tenant: &str) -> Option<String> {
    let mut key: HKEY = ptr::null_mut();
    // SAFETY: The path is a static NUL-terminated string; `key` receives
    // an owned handle, closed below.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            windows_sys::w!("Software\\Microsoft\\OneDrive\\Accounts"),
            0,
            KEY_READ,
            &raw mut key,
        )
    };
    if status != 0 {
        return None;
    }
    let selected = account_for_key(key, tenant);
    // SAFETY: Closes the handle opened above.
    unsafe { RegCloseKey(key) };
    selected
}

#[cfg(feature = "broker-auth")]
fn account_for_key(key: HKEY, tenant: &str) -> Option<String> {
    scan_accounts(tenant, |index| {
        let mut name = [0_u16; MAX_TEXT as usize];
        let mut length = MAX_TEXT;
        // SAFETY: `key` is open; `name` holds `length` units.
        let status = unsafe {
            RegEnumKeyExW(
                key,
                index,
                name.as_mut_ptr(),
                &raw mut length,
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            return AccountEntry::End;
        }
        if status != 0 {
            return AccountEntry::Invalid;
        }
        let Some(units) = name.get(..length as usize) else {
            return AccountEntry::Invalid;
        };
        if !units.starts_with(&BUSINESS) {
            return AccountEntry::Skip;
        }
        // RegEnumKeyExW wrote a NUL after the name.
        let subkey = name.as_ptr();
        let Some(owner) = text(key, subkey, windows_sys::w!("ConfiguredTenantId")) else {
            return if onboarding_placeholder(key, subkey) {
                AccountEntry::Skip
            } else {
                AccountEntry::Invalid
            };
        };
        let Some(id) = text(key, subkey, windows_sys::w!("cid")) else {
            return AccountEntry::Invalid;
        };
        if companion::auth::guid(&owner).is_err()
            || companion::share::account([(owner.as_str(), id.as_str())], &owner).is_none()
        {
            return AccountEntry::Invalid;
        }
        AccountEntry::Business(owner, Some(id))
    })
}

#[cfg(feature = "broker-auth")]
fn onboarding_placeholder(parent: HKEY, name: *const u16) -> bool {
    let mut key = ptr::null_mut();
    // SAFETY: The parent is open and the enumerated name is NUL-terminated.
    if unsafe { RegOpenKeyExW(parent, name, 0, KEY_READ, &raw mut key) } != 0 {
        return false;
    }
    let mut subkeys = 0;
    let mut values = 0;
    // SAFETY: The key is open; optional outputs are null and counts are writable.
    let status = unsafe {
        RegQueryInfoKeyW(
            key,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
            &raw mut subkeys,
            ptr::null_mut(),
            ptr::null_mut(),
            &raw mut values,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    let mut timestamp = 0_u64;
    let mut size = 8;
    let marker = values == 1
        // SAFETY: The key is open and the QWORD output buffer has `size` bytes.
        && unsafe {
            RegGetValueW(
                key,
                ptr::null(),
                windows_sys::w!("KFMOnboardingEnabledStartTime"),
                RRF_RT_REG_QWORD,
                ptr::null_mut(),
                (&raw mut timestamp).cast(),
                &raw mut size,
            )
        } == 0
        && size == 8;
    // SAFETY: Closes the handle opened above.
    unsafe { RegCloseKey(key) };
    status == 0 && subkeys == 0 && (values == 0 || marker)
}

#[cfg(feature = "broker-auth")]
enum AccountEntry {
    End,
    Skip,
    Business(String, Option<String>),
    Invalid,
}

#[cfg(feature = "broker-auth")]
fn scan_accounts(tenant: &str, mut next: impl FnMut(u32) -> AccountEntry) -> Option<String> {
    let mut accounts: Vec<(String, String)> = Vec::new();
    for index in 0..=16 {
        match next(index) {
            AccountEntry::End => {
                return companion::share::account(
                    accounts
                        .iter()
                        .map(|(owner, id)| (owner.as_str(), id.as_str())),
                    tenant,
                );
            }
            AccountEntry::Invalid => return None,
            _ if index == 16 => return None,
            AccountEntry::Skip => {}
            AccountEntry::Business(owner, id) => accounts.push((owner, id.unwrap_or_default())),
        }
    }
    None
}

#[cfg(all(test, feature = "broker-auth"))]
#[path = r"..\..\tests\support\share_account_tests.rs"]
mod account_registry_tests;

#[cfg(all(test, feature = "broker-auth"))]
mod account_tests {
    use super::{AccountEntry, scan_accounts};

    #[test]
    fn account_scan_requires_complete_unambiguous_records() {
        let valid = || AccountEntry::Business("tenant".into(), Some("abc".into()));
        assert_eq!(
            scan_accounts("tenant", |i| if i == 0 {
                valid()
            } else {
                AccountEntry::End
            })
            .as_deref(),
            Some("ABC")
        );
        assert_eq!(
            scan_accounts("tenant", |i| match i {
                0 => valid(),
                1 => AccountEntry::Business("tenant".into(), None),
                _ => AccountEntry::End,
            }),
            None
        );
        assert_eq!(
            scan_accounts("tenant", |i| if i == 0 {
                valid()
            } else {
                AccountEntry::Invalid
            }),
            None
        );
        assert_eq!(
            scan_accounts("tenant", |i| if i == 0 {
                valid()
            } else {
                AccountEntry::Skip
            }),
            None
        );
        assert_eq!(
            scan_accounts("tenant", |i| match i {
                0 => valid(),
                1..16 => AccountEntry::Skip,
                _ => AccountEntry::End,
            })
            .as_deref(),
            Some("ABC")
        );
    }
}

/// `Business` in UTF-16: `OneDrive`'s work account key names.
#[cfg(feature = "broker-auth")]
const BUSINESS: [u16; 8] = [66, 117, 115, 105, 110, 101, 115, 115];

/// One string value of `key\subkey`, or `None`.
#[cfg(feature = "broker-auth")]
fn text(key: HKEY, subkey: *const u16, value: *const u16) -> Option<String> {
    let mut buffer = [0_u16; MAX_TEXT as usize];
    let mut bytes = MAX_TEXT * 2;
    // SAFETY: `subkey` and `value` are NUL-terminated; the buffer holds
    // `bytes` bytes.
    let status = unsafe {
        RegGetValueW(
            key,
            subkey,
            value,
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &raw mut bytes,
        )
    };
    if status != 0 {
        return None;
    }
    let units = buffer.get(..(bytes as usize / 2).saturating_sub(1))?;
    utf::utf8(units, true).filter(|text| !text.is_empty())
}

/// Sends `request` (from [`companion::share::request`]) to the `OneDrive`
/// client. Call only on a worker thread: the thread joins the
/// multithreaded apartment, so the cross-process call never pumps the
/// window's messages. Returns whether `OneDrive` accepted the request.
pub(super) fn open(request: &str) -> bool {
    let wide: Vec<u16> = request.encode_utf16().collect();
    let Ok(length) = u32::try_from(wide.len()) else {
        return false;
    };
    // SAFETY: Initializes COM for this worker thread; balanced below.
    let initialized = unsafe { CoInitializeEx(ptr::null(), COINIT_MULTITHREADED as u32) } >= 0;
    let accepted = invoke(&wide, length);
    if initialized {
        // SAFETY: Balances the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
    accepted
}

fn invoke(wide: &[u16], length: u32) -> bool {
    let mut object: *mut c_void = ptr::null_mut();
    // SAFETY: The IDs are valid; on success `object` is an owned reference.
    let status = unsafe {
        CoCreateInstance(
            &CLSID_ONEDRIVE,
            ptr::null_mut(),
            CLSCTX_LOCAL_SERVER,
            &IID_INVOKE,
            &raw mut object,
        )
    };
    if status < 0 || object.is_null() {
        return false;
    }
    let object = Owned(object);
    // `OneDrive`'s process may bring its dialog to the front. Failure only
    // leaves the dialog behind other windows.
    // SAFETY: `object` is a live proxy.
    unsafe { CoAllowSetForegroundWindow(object.0, ptr::null()) };
    // SAFETY: `wide` holds `length` units; the string is freed below.
    let input = unsafe { SysAllocStringLen(wide.as_ptr(), length) };
    if input.is_null() {
        return false;
    }
    let mut output: *const u16 = ptr::null();
    // SAFETY: Slot 3 takes an input string and writes an owned output
    // string (or null); both are freed below.
    let status = unsafe {
        let method: unsafe extern "system" fn(*mut c_void, *const u16, *mut *const u16) -> i32 =
            core::mem::transmute(*(*object.0.cast::<*const usize>()).add(INVOKE));
        method(object.0, input, &raw mut output)
    };
    // SAFETY: Both strings were allocated by the system string allocator;
    // null is allowed.
    unsafe {
        SysFreeString(input);
        SysFreeString(output);
    }
    status >= 0
}

struct Owned(*mut c_void);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: Slot 2 of every COM vtable is Release; this owns one
        // reference.
        unsafe {
            let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                core::mem::transmute(*(*self.0.cast::<*const usize>()).add(2));
            release(self.0);
        }
    }
}
