//! Opt-in native Work IQ companion.
#![no_std]
#![no_main]

#[cfg(any(
    all(feature = "broker-auth", not(feature = "native-auth")),
    feature = "tester-token"
))]
compile_error!("Ask live access requires native-auth and the Work IQ-enabled native helper");

extern crate alloc;

#[path = "../com/mod.rs"]
mod com;
#[path = "../ffi/mod.rs"]
mod ffi;

const APP: ffi::App = ffi::App::Ask;
type AppModule = ffi::AskUi;
