use super::account_for_key;
use core::ptr;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_ALL_ACCESS, REG_CREATED_NEW_KEY, REG_OPTION_VOLATILE, REG_QWORD,
    REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW,
};

const TENANT: &str = "11111111-1111-4111-8111-111111111111";
const OTHER_TENANT: &str = "22222222-2222-4222-8222-222222222222";

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: The guard owns this open registry key.
            unsafe { RegCloseKey(self.0) };
        }
    }
}

struct TestRegistry {
    path: Vec<u16>,
    key: Key,
}

impl TestRegistry {
    fn new() -> Self {
        // SAFETY: This reads the ID of the current thread.
        let thread = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
        let path: Vec<u16> = format!(
            "Software\\OpenCompanionShareTest-{}-{thread}",
            std::process::id()
        )
        .encode_utf16()
        .chain([0])
        .collect();
        let mut handle = ptr::null_mut();
        let mut disposition = 0;
        // SAFETY: The path is NUL-terminated and the output pointers are writable.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                0,
                ptr::null_mut(),
                REG_OPTION_VOLATILE,
                KEY_ALL_ACCESS,
                ptr::null(),
                &raw mut handle,
                &raw mut disposition,
            )
        };
        assert_eq!(status, 0);
        if disposition != REG_CREATED_NEW_KEY {
            // SAFETY: This unexpected existing key was opened above.
            unsafe { RegCloseKey(handle) };
            panic!("test key must be new");
        }
        Self {
            path,
            key: Key(handle),
        }
    }

    fn child(&self, name: &str) -> Key {
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let mut handle = ptr::null_mut();
        // SAFETY: The parent is open and the name and output pointer are valid.
        let status = unsafe {
            RegCreateKeyExW(
                self.key.0,
                name.as_ptr(),
                0,
                ptr::null_mut(),
                REG_OPTION_VOLATILE,
                KEY_ALL_ACCESS,
                ptr::null(),
                &raw mut handle,
                ptr::null_mut(),
            )
        };
        assert_eq!(status, 0);
        Key(handle)
    }
}

impl Drop for TestRegistry {
    fn drop(&mut self) {
        drop(core::mem::replace(&mut self.key, Key(ptr::null_mut())));
        // SAFETY: This exact per-test key was created by this guard.
        let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, self.path.as_ptr()) };
        if status != 0 {
            eprintln!("Unable to remove the synthetic registry key: {status}");
        }
    }
}

fn set_text(key: &Key, name: *const u16, value: &str) {
    let value: Vec<u16> = value.encode_utf16().chain([0]).collect();
    // SAFETY: The key is open, the name is NUL-terminated, and the data is live.
    let status = unsafe {
        RegSetValueExW(
            key.0,
            name,
            0,
            REG_SZ,
            value.as_ptr().cast(),
            u32::try_from(value.len() * 2).unwrap(),
        )
    };
    assert_eq!(status, 0);
}

#[test]
fn an_onboarding_only_key_does_not_hide_a_configured_account() {
    let root = TestRegistry::new();
    let account = root.child("Business1");
    set_text(&account, windows_sys::w!("ConfiguredTenantId"), TENANT);
    set_text(&account, windows_sys::w!("cid"), "abc");
    let placeholder = root.child("Business2");
    let timestamp = 0_u64;
    // SAFETY: The key is open and the QWORD points to a live value.
    let status = unsafe {
        RegSetValueExW(
            placeholder.0,
            windows_sys::w!("KFMOnboardingEnabledStartTime"),
            0,
            REG_QWORD,
            (&raw const timestamp).cast(),
            8,
        )
    };
    assert_eq!(status, 0);
    assert_eq!(account_for_key(root.key.0, TENANT).as_deref(), Some("ABC"));

    set_text(
        &placeholder,
        windows_sys::w!("UserEmail"),
        "other@example.test",
    );
    assert_eq!(account_for_key(root.key.0, TENANT), None);
}

#[test]
fn empty_keys_are_skipped_but_partial_or_ambiguous_accounts_are_not() {
    let root = TestRegistry::new();
    let account = root.child("Business1");
    set_text(&account, windows_sys::w!("ConfiguredTenantId"), TENANT);
    set_text(&account, windows_sys::w!("cid"), "abc");
    let other = root.child("Business2");
    assert_eq!(account_for_key(root.key.0, TENANT).as_deref(), Some("ABC"));

    let nested = root.child("Business2\\Nested");
    assert_eq!(account_for_key(root.key.0, TENANT), None);
    drop(nested);

    set_text(&other, windows_sys::w!("ConfiguredTenantId"), OTHER_TENANT);
    assert_eq!(account_for_key(root.key.0, TENANT), None);
    set_text(&other, windows_sys::w!("cid"), "invalid!");
    assert_eq!(account_for_key(root.key.0, TENANT), None);
    set_text(&other, windows_sys::w!("cid"), "def");
    assert_eq!(account_for_key(root.key.0, TENANT).as_deref(), Some("ABC"));
    set_text(
        &other,
        windows_sys::w!("ConfiguredTenantId"),
        "not-a-tenant",
    );
    assert_eq!(account_for_key(root.key.0, TENANT), None);
    set_text(&other, windows_sys::w!("ConfiguredTenantId"), TENANT);
    assert_eq!(account_for_key(root.key.0, TENANT), None);
}
