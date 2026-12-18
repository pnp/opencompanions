#![cfg(all(
    windows,
    feature = "ask",
    feature = "people",
    not(any(feature = "calendar", feature = "files", feature = "broker-auth"))
))]
#![allow(
    dead_code,
    reason = "This single-app harness compiles the shared native shell"
)]
#![allow(unsafe_code)]

extern crate alloc;

#[path = r"..\src\ffi\activation.rs"]
mod activation;
#[path = r"..\src\ffi\app.rs"]
mod app;
#[path = r"..\src\ffi\ask_app.rs"]
mod ask_app;
#[path = r"..\src\ffi\ask_text.rs"]
mod ask_text;
#[path = r"..\src\ffi\cache.rs"]
mod cache;
#[path = r"..\src\ffi\chrome.rs"]
mod chrome;
#[path = r"..\src\com\mod.rs"]
mod com;
#[path = r"..\src\ffi\file_icons.rs"]
mod file_icons;
#[path = r"..\src\ffi\frame.rs"]
mod frame;
#[path = r"..\src\ffi\http.rs"]
mod http;
#[path = r"..\src\ffi\link.rs"]
mod link;
#[path = r"..\src\ffi\list_ui.rs"]
mod list_ui;
#[path = r"..\src\ffi\motion.rs"]
mod motion;
#[path = r"..\src\ffi\net.rs"]
mod net;
#[path = r"..\src\ffi\palette.rs"]
mod palette;
#[path = r"..\src\ffi\people_app.rs"]
mod people_app;
#[path = r"..\src\ffi\people_net.rs"]
mod people_net;
#[path = r"..\src\ffi\persona_net.rs"]
mod persona_net;
#[path = r"..\src\ffi\persona_view.rs"]
mod persona_view;
#[path = r"..\src\ffi\platform.rs"]
mod platform;
#[path = r"..\src\ffi\render_slot.rs"]
mod render_slot;
#[path = r"..\src\ffi\search.rs"]
mod search;
#[cfg(feature = "files")]
#[path = r"..\src\ffi\settings.rs"]
mod settings;
#[path = r"..\src\ffi\signed_out.rs"]
mod signed_out;
#[path = r"..\src\ffi\taskbar_pin.rs"]
mod taskbar_pin;
#[path = r"..\src\ffi\time.rs"]
mod time;
#[path = r"..\src\ffi\timing.rs"]
mod timing;
#[path = r"..\src\ffi\token.rs"]
mod token;
#[path = r"..\src\ffi\utf.rs"]
mod utf;
#[path = r"..\src\ffi\worker.rs"]
mod worker;

macro_rules! window_test_support {
    () => {
        mod ask_interaction {
            include!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                r"\tests\support\ask_interaction.rs"
            ));
        }
    };
}

#[path = r"..\src\ffi\window.rs"]
mod window;
use window::App;
const APP: App = App::Ask;
type AppModule = ask_app::AskUi;
