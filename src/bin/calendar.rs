//! The Calendar companion. Shared modules are compiled into each app binary.
#![no_std]
#![no_main]

extern crate alloc;

#[path = "../com/mod.rs"]
mod com;
#[path = "../ffi/mod.rs"]
mod ffi;

const APP: ffi::App = ffi::App::Calendar;
type AppModule = ffi::CalendarUi;
