const CACHE_ISOLATION_CHILD: &str = "OPENCOMPANION_TEST_CACHE_ISOLATION_CHILD";
const CACHE_ISOLATION_EXPECTED: &str = "OPENCOMPANION_TEST_CACHE_ISOLATION_EXPECTED";
const CACHE_ISOLATION_PROOF: &str = "OPENCOMPANION_TEST_CACHE_ISOLATION_PROOF";

fn cache_isolation_child(mode: &str) -> std::process::Command {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "cache_isolation_child_process_observes_only_its_synthetic_root",
            "--nocapture",
        ])
        .env(CACHE_ISOLATION_CHILD, mode)
        .env_remove("OPENCOMPANION_DEV_TOKEN")
        .env_remove("OPENCOMPANION_BROKER_EXPIRES")
        .env_remove("OPENCOMPANION_BROKER_OBJECT")
        .env_remove("OPENCOMPANION_BROKER_TENANT")
        .env_remove("OPENCOMPANION_BROKER_ID_EXPIRES");
    command
}

fn assert_cache_isolation_child(child: std::process::Child) {
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "child stdout: {}\nchild stderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn cache_isolation_child_process_observes_only_its_synthetic_root() {
    use std::os::windows::ffi::OsStringExt;

    let Some(mode) = std::env::var_os(CACHE_ISOLATION_CHILD) else {
        return;
    };
    let mode = mode.to_string_lossy();
    if mode == "fail-closed" || mode == "missing" {
        assert_eq!(cache::default_directory(), Err(cache::Error::Path));
        return;
    }

    if mode == "fresh" {
        let _lock = ui_lock();
        let root = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
        let expected = root.join("OpenCompanion");
        assert_eq!(
            std::path::PathBuf::from(std::ffi::OsString::from_wide(
                &cache::default_directory().unwrap()
            )),
            expected
        );
        if !cfg!(feature = "broker-auth") {
            for _ in 0..2 {
                let window = signed_out_parent(450, 724);
                let ui = calendar_ui::CalendarUi::new(window.0, 450, 724, 96).unwrap();
                drop(ui);
                drop(window);
            }
        }
        std::fs::write(
            std::env::var_os(CACHE_ISOLATION_PROOF).unwrap(),
            root.as_os_str().to_string_lossy().as_bytes(),
        )
        .unwrap();
        return;
    }

    let expected = std::path::PathBuf::from(std::env::var_os(CACHE_ISOLATION_EXPECTED).unwrap());
    let actual = std::path::PathBuf::from(std::ffi::OsString::from_wide(
        &cache::default_directory().unwrap(),
    ));
    assert_eq!(actual, expected);
    if mode == "write" {
        std::fs::create_dir_all(&actual).unwrap();
        std::fs::write(
            actual.join("isolation-proof"),
            std::env::var(CACHE_ISOLATION_PROOF).unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn ui_cache_isolation_covers_constructor_reopen_children_and_concurrency() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::process::Stdio;

    let _lock = ui_lock();
    let local_app_data = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
    let expected = local_app_data.join("OpenCompanion");
    assert_eq!(
        PathBuf::from(OsString::from_wide(&cache::default_directory().unwrap())),
        expected
    );

    let inherited = cache_isolation_child("inherited")
        .env(CACHE_ISOLATION_EXPECTED, &expected)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert_cache_isolation_child(inherited);

    let explicit_root = cache::new_test_local_app_data_root().unwrap();
    let explicit = cache_isolation_child("explicit")
        .env("LOCALAPPDATA", &explicit_root)
        .env(cache::TEST_LOCAL_APP_DATA_ENV, &explicit_root)
        .env(
            CACHE_ISOLATION_EXPECTED,
            explicit_root.join("OpenCompanion"),
        )
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert_cache_isolation_child(explicit);
    std::fs::remove_dir_all(&explicit_root).unwrap();

    let concurrent_roots = [
        cache::new_test_local_app_data_root().unwrap(),
        cache::new_test_local_app_data_root().unwrap(),
    ];
    let concurrent_proofs = [
        local_app_data.join("child-one-root"),
        local_app_data.join("child-two-root"),
    ];
    let mut concurrent = Vec::new();
    for (root, proof) in concurrent_roots.iter().zip(&concurrent_proofs) {
        concurrent.push(
            cache_isolation_child("fresh")
                .env(CACHE_ISOLATION_PROOF, proof)
                .env("LOCALAPPDATA", root)
                .env(cache::TEST_LOCAL_APP_DATA_ENV, root)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
    }
    for child in concurrent {
        assert_cache_isolation_child(child);
    }
    let roots = concurrent_proofs
        .iter()
        .map(|proof| std::path::PathBuf::from(std::fs::read_to_string(proof).unwrap()))
        .collect::<Vec<_>>();
    assert_ne!(roots[0], roots[1], "each concurrent UI process needs its own root");
    assert_eq!(roots, concurrent_roots);
    for root in &concurrent_roots {
        assert!(root.starts_with(std::env::temp_dir()));
        assert!(root.join(cache::TEST_LOCAL_APP_DATA_MARKER).is_file());
        std::fs::remove_dir_all(root).unwrap();
    }
    for proof in &concurrent_proofs {
        std::fs::remove_file(proof).unwrap();
    }

    let mismatch_marker = cache::new_test_local_app_data_root().unwrap();
    let mismatch_local = cache::new_test_local_app_data_root().unwrap();
    let fail_closed = cache_isolation_child("fail-closed")
        .env("LOCALAPPDATA", &mismatch_local)
        .env(cache::TEST_LOCAL_APP_DATA_ENV, &mismatch_marker)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert_cache_isolation_child(fail_closed);
    std::fs::remove_dir_all(&mismatch_marker).unwrap();
    std::fs::remove_dir_all(&mismatch_local).unwrap();

    let missing = cache_isolation_child("missing")
        .env_remove("LOCALAPPDATA")
        .env_remove(cache::TEST_LOCAL_APP_DATA_ENV)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert_cache_isolation_child(missing);
}
