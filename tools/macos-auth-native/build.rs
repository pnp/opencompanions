use std::{env, path::PathBuf};

fn main() {
    assert_eq!(
        env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("macos"),
        "This diagnostic targets macOS"
    );
    println!("cargo:rerun-if-env-changed=OPENCOMPANION_MSAL_RUNTIME");
    let path = PathBuf::from(
        env::var_os("OPENCOMPANION_MSAL_RUNTIME")
            .expect("Use scripts/build-macos-auth-native.sh to supply the pinned native SDK"),
    );
    assert!(path.join("libmsalruntime.dylib").is_file());
    println!("cargo:rustc-link-search=native={}", path.display());
    println!("cargo:rustc-link-lib=dylib=msalruntime");
    println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path");
    println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../../..");
    if env::var("PROFILE").as_deref() != Ok("release") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", path.display());
    }
}
