#![no_std]
#![no_main]

extern crate alloc;

#[path = "../../../src/ffi/exception.rs"]
mod exception;
#[path = "../../../src/ffi/memory.rs"]
mod memory;

fn exit(code: u32) -> ! {
    // SAFETY: All main-thread resources have been dropped before normal exit.
    unsafe { windows_sys::Win32::System::Threading::ExitProcess(code) }
}

#[unsafe(no_mangle)]
pub extern "C" fn mainCRTStartup() -> ! {
    let code = match companion_auth::windows::run() {
        Ok(()) => 0,
        Err(error) => {
            companion_auth::windows::report(&error);
            2
        }
    };
    exit(code)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    companion_auth::windows::report(&companion_auth::windows::panicked());
    exit(101)
}
