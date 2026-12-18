#![cfg(all(windows, feature = "native-auth"))]
#![allow(unsafe_code)]

extern crate alloc;

#[cfg(feature = "workiq")]
#[derive(Clone, Copy, Eq, PartialEq)]
enum App {
    Calendar,
    Files,
    People,
    Ask,
}
#[cfg(feature = "ask")]
const APP: App = App::People;

#[allow(dead_code)]
#[path = r"..\src\ffi\token.rs"]
mod token;

use companion::auth::{Header, MAGIC, Owner};
use std::io::{BufRead, Write};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MODE: &str = "COMPANION_SYNTHETIC_AUTH_TEST";
const SAMPLE: &[u8] = b"e30.e30.sig";
const NEXT: &[u8] = b"e30.e30.new";
const ID: &str = "00000000-0000-4000-8000-000000000001";

fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !ready() {
        assert!(Instant::now() < deadline, "native receiver timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn receive(mode: &str) {
    // SAFETY: Captures this synthetic child's inherited input handle.
    let pipe = unsafe {
        windows_sys::Win32::System::Console::GetStdHandle(
            windows_sys::Win32::System::Console::STD_INPUT_HANDLE,
        )
    };
    assert!(std::env::var_os("OPENCOMPANION_DEV_TOKEN").is_some());
    let initialized = token::initialize_broker();
    assert!(std::env::var_os("OPENCOMPANION_DEV_TOKEN").is_none());
    if mode == "version" || mode == "oversized" || mode == "expired" {
        assert!(initialized.is_err());
        assert!(!token::broker_usable());
        return;
    }
    initialized.unwrap();
    assert_eq!(token::broker_identity(), Some((ID.into(), ID.into())));
    assert_eq!(
        token::acquire(companion::graph::resource(), &[])
            .unwrap()
            .bytes(),
        SAMPLE
    );
    token::start_broker_refresh().unwrap();
    let mut flags = u32::MAX;
    // SAFETY: The sender retains the pipe until our renewal acknowledgement.
    assert_ne!(
        unsafe { windows_sys::Win32::Foundation::GetHandleInformation(pipe, &raw mut flags) },
        0
    );
    assert_eq!(
        flags & windows_sys::Win32::Foundation::HANDLE_FLAG_INHERIT,
        0
    );
    // SAFETY: Queries only this child's standard input slot after detachment.
    assert!(
        unsafe {
            windows_sys::Win32::System::Console::GetStdHandle(
                windows_sys::Win32::System::Console::STD_INPUT_HANDLE,
            )
        }
        .is_null()
    );
    until(|| {
        token::acquire(companion::graph::resource(), &[]).is_ok_and(|token| token.bytes() == NEXT)
    });
    println!("native-renewed");
    until(|| !token::broker_connected());
    assert!(token::broker_identity().is_none());
    assert!(!token::broker_usable());
}

#[test]
fn native_private_pipe_contract() {
    if let Ok(mode) = std::env::var(MODE) {
        receive(&mode);
        return;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let owner = Owner::new(ID, ID).unwrap();
    for mode in [
        "version",
        "oversized",
        "expired",
        "owner",
        "generation",
        "eof",
    ] {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "native_private_pipe_contract", "--nocapture"])
            .env(MODE, mode)
            .env("OPENCOMPANION_DEV_TOKEN", "deliberately-invalid")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(0x0800_0000)
            .spawn()
            .unwrap();
        let mut writer = child.stdin.take().unwrap();
        let mut first = Header::new(owner, 1, now + 600, now + 500, SAMPLE.len(), now)
            .unwrap()
            .encode();
        if mode == "oversized" {
            first[96..].copy_from_slice(&u32::MAX.to_le_bytes());
        } else if mode == "expired" {
            first[16..24].copy_from_slice(&now.to_le_bytes());
        }
        let mut bytes = Vec::new();
        bytes.extend_from_slice(if mode == "version" { b"OC01" } else { MAGIC });
        bytes.extend_from_slice(&first);
        bytes.extend_from_slice(SAMPLE);
        writer.write_all(&bytes).unwrap();
        if matches!(mode, "owner" | "generation" | "eof") {
            let renewed = Header::new(owner, 1, now + 900, now + 800, NEXT.len(), now).unwrap();
            writer.write_all(&renewed.encode()).unwrap();
            writer.write_all(NEXT).unwrap();
            let mut reader = std::io::BufReader::new(child.stdout.take().unwrap());
            loop {
                let mut line = String::new();
                assert_ne!(
                    reader.read_line(&mut line).unwrap(),
                    0,
                    "receiver ended before renewal"
                );
                if line.contains("native-renewed") {
                    // Retain the output handle until the child finishes; the
                    // harness still reports its result after the acknowledgement.
                    child.stdout = Some(reader.into_inner());
                    break;
                }
            }
            if mode != "eof" {
                let changed = if mode == "owner" {
                    Owner::new(ID, "00000000-0000-4000-8000-000000000002").unwrap()
                } else {
                    owner
                };
                let generation = if mode == "generation" { 2 } else { 1 };
                let invalid = Header::new(
                    changed,
                    generation,
                    now + 1000,
                    now + 900,
                    SAMPLE.len(),
                    now,
                )
                .unwrap();
                writer.write_all(&invalid.encode()).unwrap();
                writer.write_all(SAMPLE).unwrap();
            }
        }
        drop(writer);
        let deadline = Instant::now() + Duration::from_secs(10);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                let _ = child.wait();
                panic!("native pipe child timed out for {mode}");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let output = child.wait_with_output().unwrap();
        assert!(
            status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
