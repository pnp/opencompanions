#[allow(dead_code)]
#[path = r"..\..\src\ffi\activation.rs"]
mod activation;

#[allow(dead_code)]
#[path = r"..\..\src\ffi\utf.rs"]
mod utf;

#[allow(dead_code)]
#[path = r"..\..\src\ffi\app.rs"]
mod app;
#[cfg(any(feature = "calendar", feature = "files", feature = "people"))]
#[path = r"..\..\src\ffi\settings.rs"]
mod settings;
#[cfg(feature = "broker-auth")]
#[allow(dead_code)]
#[path = r"..\..\src\ffi\broker_auth.rs"]
mod broker_auth;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\cache.rs"]
mod cache;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\calendar_app.rs"]
mod calendar_app;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\calendar_ui.rs"]
mod calendar_ui;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\chrome.rs"]
mod chrome;
#[path = r"..\..\src\com\mod.rs"]
mod com;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\file_icons.rs"]
mod file_icons;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\files_app.rs"]
mod files_app;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\files_net.rs"]
mod files_net;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\hour_list.rs"]
mod hour_list;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\http.rs"]
mod http;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\link.rs"]
mod link;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\list_ui.rs"]
mod list_ui;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\live.rs"]
mod live;
#[path = r"..\..\src\ffi\calendar_category_net.rs"]
mod calendar_category_net;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\motion.rs"]
mod motion;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\net.rs"]
mod net;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\palette.rs"]
mod palette;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\people_app.rs"]
mod people_app;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\people_net.rs"]
mod people_net;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\persona_net.rs"]
mod persona_net;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\presence_net.rs"]
mod presence_net;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\persona_view.rs"]
mod persona_view;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\search.rs"]
mod search;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\share.rs"]
mod share;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\signed_out.rs"]
mod signed_out;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\taskbar_pin.rs"]
mod taskbar_pin;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\teams_presence.rs"]
mod teams_presence;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\time.rs"]
mod time;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\token.rs"]
mod token;
#[cfg(feature = "tester-token")]
#[path = r"..\..\src\ffi\token_file.rs"]
mod token_file;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\worker.rs"]
mod worker;

#[allow(dead_code)]
#[path = r"..\..\src\ffi\frame.rs"]
mod frame;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\platform.rs"]
mod platform;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\render_slot.rs"]
mod render_slot;
#[allow(dead_code)]
#[path = r"..\..\src\ffi\timing.rs"]
mod timing;

#[path = r"..\..\src\ffi\window.rs"]
#[allow(dead_code)]
mod window;
