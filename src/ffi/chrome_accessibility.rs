use alloc::vec::Vec;
use core::ptr;
use windows_sys::Win32::Foundation::HWND;

/// `IID_IAccPropServices` (oleacc.idl).
const IID_ACC_PROP_SERVICES: windows_sys::core::GUID =
    windows_sys::core::GUID::from_u128(0x6e26_e776_04f0_495d_80e4_3330_352e_3169);
/// `VT_I4`.
const VT_I4: u16 = 3;

/// A `VARIANT` holding a 32-bit integer (24 bytes on x64).
#[repr(C)]
struct Variant {
    kind: u16,
    reserved: [u16; 3],
    value: i64,
    extra: usize,
}

/// The `IAccPropServices` methods used, in vtable order after `IUnknown`.
#[repr(C)]
struct AccPropVtable {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut AccProp) -> u32,
    set_prop_value: usize,
    set_prop_server: usize,
    clear_props: usize,
    set_hwnd_prop: unsafe extern "system" fn(
        *mut AccProp,
        HWND,
        u32,
        u32,
        windows_sys::core::GUID,
        Variant,
    ) -> i32,
    set_hwnd_prop_str: unsafe extern "system" fn(
        *mut AccProp,
        HWND,
        u32,
        u32,
        windows_sys::core::GUID,
        *const u16,
    ) -> i32,
}

#[repr(C)]
struct AccProp {
    vtable: *const AccPropVtable,
}

/// Dynamic Annotation for native controls: marks a status label as a polite
/// live region and sets accessible descriptions. Requires COM on the UI
/// thread (the shell initializes it).
pub(crate) struct Annotations(core::ptr::NonNull<AccProp>);

impl Annotations {
    /// `None` when the annotation service is unavailable; callers then
    /// simply do without the extra semantics.
    pub(crate) fn new() -> Option<Self> {
        let mut object = ptr::null_mut();
        // SAFETY: Documented CLSID/IID for an in-process server; the out
        // pointer receives an owned interface reference on success.
        let status = unsafe {
            windows_sys::Win32::System::Com::CoCreateInstance(
                &windows_sys::Win32::UI::Accessibility::CLSID_AccPropServices,
                ptr::null_mut(),
                windows_sys::Win32::System::Com::CLSCTX_INPROC_SERVER,
                &IID_ACC_PROP_SERVICES,
                &raw mut object,
            )
        };
        if status < 0 {
            return None;
        }
        core::ptr::NonNull::new(object.cast::<AccProp>()).map(Self)
    }

    /// Marks `hwnd` as a polite live region; announce changes with
    /// [`announce`].
    pub(crate) fn polite(&self, hwnd: HWND) -> bool {
        let value = Variant {
            kind: VT_I4,
            reserved: [0; 3],
            value: i64::from(windows_sys::Win32::UI::Accessibility::Polite),
            extra: 0,
        };
        // SAFETY: The interface is live (owned by `self`); slot 6 is
        // SetHwndProp; the HWND is a live control of this thread.
        let status = unsafe {
            ((*(*self.0.as_ptr()).vtable).set_hwnd_prop)(
                self.0.as_ptr(),
                hwnd,
                OBJID_CLIENT_U32,
                0,
                windows_sys::Win32::UI::Accessibility::LiveSetting_Property_GUID,
                value,
            )
        };
        status >= 0
    }

    /// Sets the accessible description of `hwnd`.
    #[cfg_attr(not(feature = "files"), allow(dead_code, reason = "Used by Files"))]
    pub(crate) fn describe(&self, hwnd: HWND, text: &str) -> bool {
        let mut value = Vec::new();
        if !crate::com::wide_into(text, &mut value) {
            return false;
        }
        value.push(0);
        // SAFETY: The interface is live; slot 7 is SetHwndPropStr; the
        // string is NUL-terminated and outlives the call (the service
        // copies it).
        let status = unsafe {
            ((*(*self.0.as_ptr()).vtable).set_hwnd_prop_str)(
                self.0.as_ptr(),
                hwnd,
                OBJID_CLIENT_U32,
                0,
                windows_sys::Win32::UI::Accessibility::PROPID_ACC_DESCRIPTION,
                value.as_ptr(),
            )
        };
        status >= 0
    }
}

impl Drop for Annotations {
    fn drop(&mut self) {
        // SAFETY: Releases the one reference this guard owns.
        unsafe { ((*(*self.0.as_ptr()).vtable).release)(self.0.as_ptr()) };
    }
}

/// `OBJID_CLIENT` (-4) as the DWORD the annotation methods take.
const OBJID_CLIENT_U32: u32 = 0xffff_fffc;

/// Tells assistive technology that a live region's text changed.
pub(crate) fn announce(hwnd: HWND) {
    // SAFETY: Scalar event notification for a live window of this thread.
    unsafe {
        windows_sys::Win32::UI::Accessibility::NotifyWinEvent(
            windows_sys::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_LIVEREGIONCHANGED,
            hwnd,
            windows_sys::Win32::UI::WindowsAndMessaging::OBJID_CLIENT,
            0,
        );
    }
}
