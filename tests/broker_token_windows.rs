#![cfg(all(windows, feature = "broker-auth", not(feature = "native-auth")))]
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

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "Exercises the broker handoff and renewal as one sequence"
)]
fn broker_token_is_removed_before_children() {
    const MODE: &str = "OPENCOMPANION_TEST_BROKER_MODE";
    const TOKEN: &str = "OPENCOMPANION_DEV_TOKEN";
    const EXPIRY: &str = "OPENCOMPANION_BROKER_EXPIRES";
    const OBJECT: &str = "OPENCOMPANION_BROKER_OBJECT";
    const TENANT: &str = "OPENCOMPANION_BROKER_TENANT";
    const ID_EXPIRY: &str = "OPENCOMPANION_BROKER_ID_EXPIRES";
    const ID: &str = "00000000-0000-4000-8000-000000000001";
    const SAMPLE: &str = "e30.e30.sig";
    match std::env::var(MODE).as_deref() {
        Ok("probe") => {
            assert!(std::env::var_os(TOKEN).is_none());
            assert!(std::env::var_os(EXPIRY).is_none());
            assert!(std::env::var_os(OBJECT).is_none());
            assert!(std::env::var_os(TENANT).is_none());
            assert!(std::env::var_os(ID_EXPIRY).is_none());
            token::clear_broker_environment().unwrap();
        }
        Ok("valid") => {
            token::initialize_broker().unwrap();
            assert!(std::env::var_os(TOKEN).is_none());
            assert!(std::env::var_os(EXPIRY).is_none());
            assert!(std::env::var_os(OBJECT).is_none());
            assert!(std::env::var_os(TENANT).is_none());
            assert!(std::env::var_os(ID_EXPIRY).is_none());
            assert!(token::broker_usable());
            assert_eq!(token::broker_identity(), Some((ID.into(), ID.into())));
            #[cfg(feature = "people")]
            assert_eq!(token::broker_object().as_deref(), Some(ID));
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "broker_token_is_removed_before_children"])
                .env(MODE, "probe")
                .status()
                .unwrap();
            assert!(status.success());
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    std::thread::spawn(|| {
                        for _ in 0..100 {
                            let token = token::acquire(companion::graph::resource(), &[]).unwrap();
                            assert_eq!(token.bytes(), SAMPLE.as_bytes());
                        }
                    })
                })
                .collect();
            for thread in threads {
                thread.join().unwrap();
            }
            token::clear_broker();
            assert!(!token::broker_usable());
            #[cfg(feature = "people")]
            assert_eq!(token::broker_object(), None);
            assert!(matches!(
                token::acquire(companion::graph::resource(), &[]),
                Err(companion::token::Error::Unavailable)
            ));
        }
        Ok("invalid") => {
            assert!(token::initialize_broker().is_err());
            assert!(std::env::var_os(TOKEN).is_none());
            assert!(std::env::var_os(EXPIRY).is_none());
            assert!(std::env::var_os(OBJECT).is_none());
            assert!(std::env::var_os(TENANT).is_none());
            assert!(std::env::var_os(ID_EXPIRY).is_none());
            assert!(!token::broker_usable());
        }
        Ok("expires") => {
            let expiry = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                + 2;
            // SAFETY: This child test process has no other threads yet.
            unsafe { std::env::set_var(EXPIRY, expiry.to_string()) };
            token::initialize_broker().unwrap();
            assert!(token::broker_usable());
            std::thread::sleep(std::time::Duration::from_secs(3));
            assert!(!token::broker_usable());
            assert!(matches!(
                token::acquire(companion::graph::resource(), &[]),
                Err(companion::token::Error::Unavailable)
            ));
        }
        Ok("refresh") => check_refresh(),
        #[cfg(feature = "people")]
        Ok("id-expires") => {
            let expiry = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                + 2;
            // SAFETY: This child test process has no other threads yet.
            unsafe { std::env::set_var(ID_EXPIRY, expiry.to_string()) };
            token::initialize_broker().unwrap();
            assert_eq!(token::broker_object().as_deref(), Some(ID));
            std::thread::sleep(std::time::Duration::from_secs(3));
            assert!(token::broker_usable());
            assert_eq!(token::broker_object(), None);
        }
        Ok("invalid-object") => {
            assert!(token::initialize_broker().is_err());
            assert!(std::env::var_os(OBJECT).is_none());
            assert!(!token::broker_usable());
        }
        Ok("legacy-identity") => {
            token::initialize_broker().unwrap();
            assert!(token::broker_usable());
            assert_eq!(token::broker_identity(), None);
        }
        _ => {
            let future = (std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                + 3600)
                .to_string();
            for (mode, sample, expiry) in [
                ("valid", SAMPLE, future.as_str()),
                ("invalid", "invalid!", future.as_str()),
                ("invalid", SAMPLE, "1"),
                ("invalid", SAMPLE, "not-a-time"),
                ("invalid", SAMPLE, "18446744073709551616"),
                ("invalid", SAMPLE, ""),
                ("expires", SAMPLE, future.as_str()),
                ("refresh", SAMPLE, future.as_str()),
            ] {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "broker_token_is_removed_before_children"])
                    .env(MODE, mode)
                    .env(TOKEN, sample)
                    .env(EXPIRY, expiry)
                    .env(OBJECT, ID)
                    .env(TENANT, ID)
                    .env(ID_EXPIRY, &future)
                    .status()
                    .unwrap();
                assert!(status.success());
            }
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "broker_token_is_removed_before_children"])
                .env(MODE, "legacy-identity")
                .env(TOKEN, SAMPLE)
                .env(EXPIRY, &future)
                .env(OBJECT, ID)
                .env_remove(TENANT)
                .env(ID_EXPIRY, &future)
                .status()
                .unwrap();
            assert!(status.success());
            #[cfg(feature = "people")]
            {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "broker_token_is_removed_before_children"])
                    .env(MODE, "id-expires")
                    .env(TOKEN, SAMPLE)
                    .env(EXPIRY, &future)
                    .env(OBJECT, ID)
                    .env(TENANT, ID)
                    .env(ID_EXPIRY, &future)
                    .status()
                    .unwrap();
                assert!(status.success());
            }
            for object in ["not-a-guid", "00000000-0000-0000-0000-000000000000"] {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "broker_token_is_removed_before_children"])
                    .env(MODE, "invalid-object")
                    .env(TOKEN, SAMPLE)
                    .env(EXPIRY, &future)
                    .env(OBJECT, object)
                    .env(TENANT, ID)
                    .env(ID_EXPIRY, &future)
                    .status()
                    .unwrap();
                assert!(status.success());
            }
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "broker_token_is_removed_before_children"])
                .env(MODE, "invalid-object")
                .env(TOKEN, SAMPLE)
                .env(EXPIRY, &future)
                .env(OBJECT, ID)
                .env(TENANT, "not-a-guid")
                .env(ID_EXPIRY, &future)
                .status()
                .unwrap();
            assert!(status.success());
            for expiry in ["", "1", "invalid"] {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "broker_token_is_removed_before_children"])
                    .env(MODE, "invalid-object")
                    .env(TOKEN, SAMPLE)
                    .env(EXPIRY, &future)
                    .env(OBJECT, ID)
                    .env(TENANT, ID)
                    .env(ID_EXPIRY, expiry)
                    .status()
                    .unwrap();
                assert!(status.success());
            }
        }
    }
}

fn check_refresh() {
    use std::ptr;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Storage::FileSystem::WriteFile;
    use windows_sys::Win32::System::Console::{STD_INPUT_HANDLE, SetStdHandle};
    use windows_sys::Win32::System::Pipes::CreatePipe;

    token::initialize_broker().unwrap();
    let mut reader: HANDLE = ptr::null_mut();
    let mut writer: HANDLE = ptr::null_mut();
    // SAFETY: The output handles are writable and the pipe is local.
    assert_ne!(
        unsafe { CreatePipe(&raw mut reader, &raw mut writer, ptr::null(), 0) },
        0
    );
    // SAFETY: The test transfers its reader to the refresh worker.
    assert_ne!(unsafe { SetStdHandle(STD_INPUT_HANDLE, reader) }, 0);
    let handshake = b"OC01";
    let mut handshake_written = 0;
    // SAFETY: The bytes and output count are valid for this synchronous write.
    assert_ne!(
        unsafe {
            WriteFile(
                writer,
                handshake.as_ptr(),
                4,
                &raw mut handshake_written,
                ptr::null_mut(),
            )
        },
        0
    );
    assert_eq!(handshake_written, 4);
    token::start_broker_refresh().unwrap();
    let expiry = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    let replacement = b"e30.e30.new";
    let mut frame = expiry.to_le_bytes().to_vec();
    frame.extend_from_slice(&u32::try_from(replacement.len()).unwrap().to_le_bytes());
    frame.extend_from_slice(replacement);
    let mut written = 0;
    // SAFETY: frame and the count output are valid for this synchronous write.
    assert_ne!(
        unsafe {
            WriteFile(
                writer,
                frame.as_ptr(),
                u32::try_from(frame.len()).unwrap(),
                &raw mut written,
                ptr::null_mut(),
            )
        },
        0
    );
    assert_eq!(usize::try_from(written).unwrap(), frame.len());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while token::acquire(companion::graph::resource(), &[])
        .unwrap()
        .bytes()
        != replacement
    {
        assert!(
            std::time::Instant::now() < deadline,
            "renewal was not received"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    #[cfg(feature = "people")]
    assert_eq!(
        token::broker_object().as_deref(),
        Some("00000000-0000-4000-8000-000000000001")
    );
    // SAFETY: The writer belongs to this test.
    assert_ne!(unsafe { CloseHandle(writer) }, 0);
    while token::broker_usable() {
        assert!(
            std::time::Instant::now() < deadline,
            "pipe closure was not detected"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    #[cfg(feature = "people")]
    assert_eq!(token::broker_object(), None);
}
