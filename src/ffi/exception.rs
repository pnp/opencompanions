#![allow(unsafe_code)]

use core::ffi::c_void;
use windows_sys::Win32::System::Diagnostics::Debug::RaiseFailFastException;

/// Fail fast if an exception reaches an abort-only Rust frame.
///
/// The MSVC Rust core can reference this personality with `panic = "abort"`.
/// The release size report rejects binaries with language-handler unwind
/// records, so this substitute cannot silently become release SEH behavior.
///
/// # Safety
///
/// This is the Windows x64 exception-personality entry point. Windows supplies
/// a valid exception record and context along with the dispatcher arguments.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn __CxxFrameHandler3(
    exception: *mut c_void,
    _frame: *mut c_void,
    context: *mut c_void,
    _dispatcher: *mut c_void,
) -> ! {
    // SAFETY: Windows supplies the compatible exception record and context;
    // preserving them allows fail-fast diagnostics to identify the fault.
    unsafe { RaiseFailFastException(exception.cast(), context.cast(), 0) };
    super::exit(1)
}
