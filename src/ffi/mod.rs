#![allow(unsafe_code)]
#![cfg_attr(
    any(
        all(feature = "calendar", feature = "files"),
        all(feature = "calendar", feature = "people"),
        all(feature = "files", feature = "people"),
        feature = "ask"
    ),
    allow(
        dead_code,
        unused_imports,
        reason = "Each binary links only its view; the Ask scaffold uses a subset of the shared shell"
    )
)]

mod activation;
mod app;
#[cfg(feature = "ask")]
mod ask_app;
#[cfg(all(feature = "ask", feature = "native-auth"))]
mod ask_notify;
#[cfg(feature = "ask")]
mod ask_text;
#[cfg(feature = "broker-auth")]
mod broker_auth;
// Calendar-only modules are compiled only into the Calendar binary. The
// shared store and the clock are in every app: each runs the retention sweep.
#[cfg_attr(
    not(feature = "calendar"),
    allow(dead_code, reason = "Only the sweep is used before the app is built")
)]
mod cache;
#[cfg(feature = "calendar")]
mod calendar_app;
#[cfg(feature = "calendar")]
mod calendar_category_net;
#[cfg(feature = "calendar")]
mod calendar_ui;
#[cfg(all(feature = "files", feature = "native-auth"))]
mod child_process;
mod chrome;
mod exception;
#[cfg(any(feature = "files", feature = "people"))]
mod file_icons;
#[cfg(feature = "files")]
mod files_app;
#[cfg(feature = "files")]
mod files_net;
#[cfg(all(feature = "files", feature = "native-auth"))]
mod files_smart_net;
#[cfg(all(feature = "files", feature = "native-auth"))]
mod files_workiq_auth;
mod frame;
#[cfg(feature = "calendar")]
mod hour_list;
mod http;
#[cfg(any(
    feature = "calendar",
    feature = "files",
    feature = "people",
    feature = "ask"
))]
mod link;
#[cfg(any(feature = "files", feature = "people"))]
mod list_ui;
#[cfg(feature = "calendar")]
mod live;
mod memory;
mod motion;
mod net;
#[cfg_attr(
    not(feature = "calendar"),
    allow(dead_code, reason = "Until Files and People use the list")
)]
mod palette;
#[cfg(feature = "people")]
mod people_app;
#[cfg(feature = "people")]
mod people_net;
#[cfg(feature = "people")]
mod persona_net;
#[cfg(feature = "people")]
mod persona_view;
mod platform;
#[cfg(any(feature = "calendar", feature = "people"))]
mod presence_net;
mod render_slot;
#[cfg(any(feature = "calendar", feature = "files", feature = "people"))]
mod search;
#[cfg(any(feature = "calendar", feature = "files", feature = "people"))]
mod settings;
#[cfg(feature = "files")]
mod share;
mod signed_out;
mod taskbar_pin;
#[cfg(any(feature = "calendar", feature = "people"))]
mod teams_presence;
#[cfg_attr(
    not(feature = "calendar"),
    allow(
        dead_code,
        reason = "Only the UTC clock is used before the app is built"
    )
)]
mod time;
mod token;
#[cfg(feature = "tester-token")]
mod token_file;
mod utf;
mod window;
mod worker;
#[cfg(all(any(feature = "ask", feature = "files"), feature = "native-auth"))]
mod workiq_http;

#[cfg(debug_assertions)]
mod timing;

use core::panic::PanicInfo;

#[allow(unused_imports, reason = "Only binaries without a view name it")]
pub(crate) use app::Placeholder;
// Each view is replaced by the signed-out screen when the build has no
// token to show (signed_out.rs).
#[cfg(feature = "calendar")]
pub(crate) type CalendarUi = signed_out::Gate<calendar_ui::CalendarUi>;
#[cfg(feature = "files")]
pub(crate) type FilesUi = signed_out::Gate<files_app::FilesUi>;
#[cfg(feature = "people")]
pub(crate) type PeopleUi = signed_out::Gate<people_app::PeopleUi>;
#[cfg(feature = "ask")]
pub(crate) use ask_app::AskUi;
pub use window::App;

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    exit(1)
}

#[unsafe(no_mangle)]
pub extern "system" fn companion_entry() -> ! {
    #[cfg(debug_assertions)]
    timing::stage(b"OpenCompanion entry_ms=");
    #[cfg(feature = "broker-auth")]
    let broker_child = broker_auth::handoff_requested();
    #[cfg(not(feature = "broker-auth"))]
    let broker_child = false;
    if !broker_child {
        match activation::activate() {
            Ok(true) => exit(0),
            Ok(false) => {}
            Err(()) => {
                activation::show_error();
                exit(1);
            }
        }
    }
    #[cfg(feature = "broker-auth")]
    match broker_auth::handoff() {
        Ok(true) => exit(0),
        Ok(false) => {}
        Err(()) => {
            broker_auth::show_error();
            exit(1);
        }
    }
    #[cfg(debug_assertions)]
    timing::stage(b"OpenCompanion account_ready_ms=");
    let instance = match activation::acquire() {
        Ok(Some(instance)) => instance,
        Ok(None) => exit(0),
        Err(()) => {
            activation::show_error();
            exit(1);
        }
    };
    let status = match window::run() {
        Ok(()) => 0,
        Err(error) => {
            window::show_error(error);
            1
        }
    };
    #[cfg(feature = "broker-auth")]
    token::clear_broker();
    drop(instance);
    exit(status)
}

pub fn exit(status: u32) -> ! {
    // SAFETY: Exiting the current process with a fixed status has no preconditions.
    unsafe { windows_sys::Win32::System::Threading::ExitProcess(status) }
}
