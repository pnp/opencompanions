#![allow(unsafe_code)]

use core::ffi::c_void;
use core::ptr::{self, NonNull};
use std::time::{Duration, Instant};
use windows_sys::core::GUID;

type Hstring = *mut c_void;

// windows-sys does not expose these WinRT exports. Their Windows SDK ABI
// uses only opaque pointers, HRESULT and fixed-width integers.
#[link(name = "runtimeobject")]
unsafe extern "system" {
    fn RoInitialize(kind: u32) -> i32;
    fn RoUninitialize();
    fn RoGetActivationFactory(class: Hstring, iid: *const GUID, result: *mut *mut c_void) -> i32;
    fn WindowsCreateString(text: *const u16, length: u32, result: *mut Hstring) -> i32;
    fn WindowsDeleteString(text: Hstring) -> i32;
}

// Windows SDK 22621: windows.security.authentication.web.core.h,
// WebAuthenticationCoreManagerInterop.h and asyncinfo.h.
const IID_MANAGER: GUID = GUID::from_u128(0x6aca7c92_a581_4479_9c10_752eff44fd34);
const IID_DESKTOP: GUID = GUID::from_u128(0xf4b8e804_811e_4436_b69c_44cb67b72084);
const IID_ASYNC_INFO: GUID = GUID::from_u128(0x00000036_0000_0000_c000_000000000046);

#[repr(C)]
struct Unknown {
    query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct Manager {
    unknown: Unknown,
    inspectable: [usize; 3],
    // Five SDK methods precede provider lookup; none requests a token here.
    unused: [usize; 5],
    find_provider: unsafe extern "system" fn(*mut c_void, Hstring, *mut *mut c_void) -> i32,
    find_provider_with_authority:
        unsafe extern "system" fn(*mut c_void, Hstring, Hstring, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct ProviderOperation {
    unknown: Unknown,
    inspectable: [usize; 3],
    completed: [usize; 2],
    results: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct AsyncInfo {
    unknown: Unknown,
    inspectable: [usize; 3],
    id: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    status: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32,
    error: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32,
    cancel: unsafe extern "system" fn(*mut c_void) -> i32,
    close: unsafe extern "system" fn(*mut c_void) -> i32,
}

fn check(result: i32, stage: &str) {
    assert!(result >= 0, "{stage} failed: HRESULT {result:#010x}");
}

struct Apartment;

impl Apartment {
    fn new() -> Self {
        // SAFETY: Initializes this test thread, paired with RoUninitialize.
        check(unsafe { RoInitialize(1) }, "RoInitialize(MTA)");
        Self
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: This guard owns one successful initialization on this thread.
        unsafe { RoUninitialize() };
    }
}

struct Text(Hstring);

impl Text {
    fn new(text: &str) -> Self {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut handle = ptr::null_mut();
        // SAFETY: The valid UTF-16 buffer holds length units; the API copies it.
        check(
            unsafe {
                WindowsCreateString(
                    wide.as_ptr(),
                    u32::try_from(wide.len()).unwrap(),
                    &raw mut handle,
                )
            },
            "WindowsCreateString",
        );
        Self(handle)
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        // SAFETY: This guard owns the HSTRING returned by WindowsCreateString.
        check(
            unsafe { WindowsDeleteString(self.0) },
            "WindowsDeleteString",
        );
    }
}

struct Com(NonNull<c_void>);

impl Com {
    fn from_output(pointer: *mut c_void) -> Self {
        Self(NonNull::new(pointer).expect("successful COM call returned null"))
    }

    /// # Safety
    /// T must be the SDK vtable for the exact interface owned by this guard.
    unsafe fn table<T>(&self) -> &T {
        // SAFETY: The caller identifies the interface; COM puts its live vtable
        // pointer first, and this guard keeps the interface alive.
        unsafe { &**self.0.as_ptr().cast::<*const T>() }
    }

    fn query(&self, iid: &GUID) -> Self {
        let mut result = ptr::null_mut();
        // SAFETY: Every COM interface starts with IUnknown; the IID and output
        // are valid, and success transfers one owned reference.
        check(
            unsafe { (self.table::<Unknown>().query)(self.0.as_ptr(), iid, &raw mut result) },
            "QueryInterface",
        );
        Self::from_output(result)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: This guard owns one COM reference; no borrow survives release.
        unsafe { (self.table::<Unknown>().release)(self.0.as_ptr()) };
    }
}

#[test]
#[ignore = "Opt-in native WAM preflight; requires a Windows desktop broker"]
fn native_wam_and_organizational_provider_are_available() {
    let _apartment = Apartment::new();
    let class = Text::new("Windows.Security.Authentication.Web.Core.WebAuthenticationCoreManager");
    let mut factory = ptr::null_mut();
    // SAFETY: The class HSTRING, SDK IID and writable output are valid.
    check(
        unsafe { RoGetActivationFactory(class.0, ptr::from_ref(&IID_MANAGER), &raw mut factory) },
        "WAM activation",
    );
    let manager = Com::from_output(factory);
    let _desktop = manager.query(&IID_DESKTOP);
    let provider_id = Text::new("https://login.microsoft.com");
    let authority = Text::new("organizations");
    let mut operation = ptr::null_mut();
    // SAFETY: The factory implements the SDK Manager interface; both strings
    // outlive the call. Provider lookup requests no token or account data.
    check(
        unsafe {
            (manager.table::<Manager>().find_provider_with_authority)(
                manager.0.as_ptr(),
                provider_id.0,
                authority.0,
                &raw mut operation,
            )
        },
        "organizational provider lookup",
    );
    let operation = Com::from_output(operation);
    let info = operation.query(&IID_ASYNC_INFO);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let mut status = 0;
        // SAFETY: QueryInterface established the AsyncInfo vtable and the
        // output is writable; the operation remains alive while inspected.
        check(
            unsafe { (info.table::<AsyncInfo>().status)(info.0.as_ptr(), &raw mut status) },
            "provider lookup status",
        );
        match status {
            0 if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            0 => {
                // SAFETY: The live IAsyncInfo supports cancellation.
                check(
                    unsafe { (info.table::<AsyncInfo>().cancel)(info.0.as_ptr()) },
                    "provider lookup cancellation",
                );
                panic!("Provider lookup exceeded 30 seconds");
            }
            1 => break,
            3 => {
                let mut error = 0;
                // SAFETY: Reads only the failed operation's HRESULT.
                check(
                    unsafe { (info.table::<AsyncInfo>().error)(info.0.as_ptr(), &raw mut error) },
                    "provider lookup error",
                );
                panic!("Provider lookup failed: HRESULT {error:#010x}");
            }
            _ => panic!("Provider lookup did not complete: status {status}"),
        }
    }
    let mut provider = ptr::null_mut();
    // SAFETY: The lookup returns IAsyncOperation<WebAccountProvider>; it has
    // completed, so GetResults transfers the provider's owned COM reference.
    check(
        unsafe {
            (operation.table::<ProviderOperation>().results)(
                operation.0.as_ptr(),
                &raw mut provider,
            )
        },
        "provider lookup result",
    );
    assert!(
        !provider.is_null(),
        "WAM organizational provider is not installed"
    );
    let _provider = Com::from_output(provider);
    // SAFETY: The operation has completed; Close releases its async resources.
    check(
        unsafe { (info.table::<AsyncInfo>().close)(info.0.as_ptr()) },
        "provider lookup close",
    );
    eprintln!(
        "Native WAM activation, desktop interop and organizational provider passed; no tokens requested."
    );
}
