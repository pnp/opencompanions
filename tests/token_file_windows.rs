#![allow(unsafe_code)]
extern crate alloc;

#[allow(dead_code)]
#[path = r"..\src\ffi\token_file.rs"]
mod token_file;

use companion::token::{Error, MAX_TOKEN_BYTES};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "companions-token-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn synthetic_token() -> Vec<u8> {
    // Unsigned synthetic JWT: {"tid":"t","oid":"o","exp":2000}.
    b"e30.eyJ0aWQiOiJ0Iiwib2lkIjoibyIsImV4cCI6MjAwMH0.c2ln".to_vec()
}

#[test]
fn token_path_is_anchored_to_the_executable() {
    let expected = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join("graph.token");
    assert_eq!(token_file::path().unwrap(), wide(&expected));
}

#[test]
fn a_bounded_file_is_loaded_and_its_handle_is_released() {
    let directory = Directory::new();
    let path = directory.0.join("graph.token");
    let mut text = synthetic_token();
    text.extend_from_slice(b"\r\n");
    std::fs::write(&path, text).unwrap();
    let token = token_file::read(&wide(&path), 1000).unwrap();
    assert_eq!(token.bytes(), synthetic_token());
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn missing_invalid_expired_and_oversized_files_fail_closed() {
    let directory = Directory::new();
    let path = directory.0.join("graph.token");
    assert_eq!(
        token_file::read(&wide(&path), 1000).err(),
        Some(Error::Unavailable)
    );
    for contents in [
        Vec::new(),
        b"invalid".to_vec(),
        vec![b'a'; MAX_TOKEN_BYTES + 9],
    ] {
        std::fs::write(&path, contents).unwrap();
        assert_eq!(
            token_file::read(&wide(&path), 1000).err(),
            Some(Error::Invalid)
        );
        std::fs::remove_file(&path).unwrap();
    }
    std::fs::write(&path, synthetic_token()).unwrap();
    assert_eq!(
        token_file::read(&wide(&path), 2000).err(),
        Some(Error::Invalid)
    );
    std::fs::remove_file(&path).unwrap();
    assert_eq!(token_file::read(&[], 1000).err(), Some(Error::Invalid));
    assert_eq!(token_file::read(&[0, 0], 1000).err(), Some(Error::Invalid));
    assert_eq!(
        token_file::read(&wide(&directory.0), 1000).err(),
        Some(Error::Invalid)
    );
}
