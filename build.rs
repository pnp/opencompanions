use std::path::{Path, PathBuf};
use std::{env, fs, process::Command};

#[path = "build/source_scan.rs"]
mod source_scan;

const APPS: [&str; 4] = ["calendar", "files", "people", "ask"];

/// Finds the Windows SDK resource compiler: on PATH (a developer shell), or
/// the newest x64 one under the Windows Kits directory.
fn resource_compiler() -> PathBuf {
    if let Some(path) = env::var_os("PATH") {
        if let Some(found) = env::split_paths(&path)
            .map(|directory| directory.join("rc.exe"))
            .find(|candidate| candidate.is_file())
        {
            return found;
        }
    }
    let kits = env::var_os("ProgramFiles(x86)")
        .map_or_else(|| PathBuf::from(r"C:\Program Files (x86)"), PathBuf::from)
        .join(r"Windows Kits\10\bin");
    let mut found: Vec<PathBuf> = fs::read_dir(&kits)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join(r"x64\rc.exe"))
        .filter(|candidate| candidate.is_file())
        .collect();
    found.sort();
    found
        .pop()
        .unwrap_or_else(|| panic!("rc.exe was not found; install the Windows SDK"))
}

/// Embeds each enabled app's icon as resource ID 1, the main application
/// icon that Explorer, Start and pinned taskbar shortcuts show. Local overrides
/// take precedence over the approved, tracked app icons.
fn embed_icons(root: &Path) {
    println!("cargo:rerun-if-changed=res/app");
    println!("cargo:rerun-if-changed=assets.local");
    let local = root.join("assets.local");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    let mut compiler = None;
    for app in APPS {
        if env::var_os(format!("CARGO_FEATURE_{}", app.to_uppercase())).is_none() {
            continue;
        }
        let product = local.join(format!("{app}.ico"));
        let icon = if product.is_file() {
            product
        } else if app == "ask" {
            // Ask has no approved product artwork yet.
            root.join("res").join("placeholder").join("people.ico")
        } else {
            root.join("res").join("app").join(format!("{app}.ico"))
        };
        let script = out.join(format!("{app}.rc"));
        let path = icon.display().to_string().replace('\\', "\\\\");
        fs::write(&script, format!("1 ICON \"{path}\"\n")).expect("write the icon script");
        let resource = out.join(format!("{app}.res"));
        let rc = compiler.get_or_insert_with(resource_compiler);
        let status = Command::new(&*rc)
            .arg("/nologo")
            .arg("/fo")
            .arg(&resource)
            .arg(&script)
            .status()
            .expect("start rc.exe");
        assert!(status.success(), "rc.exe failed for the {app} icon");
        println!("cargo:rustc-link-arg-bin={app}={}", resource.display());
    }
}

/// Fails the build when `src/` holds a hostname outside the allowlist, a
/// GUID-shaped literal or a token-shaped value (`build/source_scan.rs`).
/// Findings name the file, line and kind, never the value.
fn scan_sources(root: &Path) {
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=build/source_scan.rs");
    let mut pending = vec![root.join("src")];
    let mut findings = Vec::new();
    while let Some(directory) = pending.pop() {
        let entries = fs::read_dir(&directory).expect("read a source directory");
        for entry in entries {
            let path = entry.expect("read a source directory entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let source = fs::read_to_string(&path).expect("read a source file");
                let name = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .display()
                    .to_string();
                for finding in source_scan::scan(&source) {
                    findings.push(format!(
                        "{name}:{}: {}",
                        finding.line,
                        finding.kind.describe()
                    ));
                }
            }
        }
    }
    assert!(
        findings.is_empty(),
        "source privacy scan failed:\n{}",
        findings.join("\n")
    );
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    scan_sources(Path::new(env!("CARGO_MANIFEST_DIR")));
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    embed_icons(Path::new(env!("CARGO_MANIFEST_DIR")));
    println!("cargo:rerun-if-changed=res/compatibility.manifest");
    // Declaring Windows 10/11 support enables layered child windows, which
    // keep the GDI search field opaque over the Mica client area.
    let compatibility = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("res")
        .join("compatibility.manifest");
    println!(
        "cargo:rustc-link-arg=/MANIFESTINPUT:{}",
        compatibility.display()
    );
    for argument in [
        "/MANIFEST:EMBED",
        "/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'",
    ] {
        println!("cargo:rustc-link-arg={argument}");
    }
    // MSVC's static CFG support supplies the loader-wired guard dispatch.
    // A 64-bit process always runs as invoker without UAC virtualization, so
    // the manifest omits the redundant trustInfo block.
    for argument in [
        "/ENTRY:companion_entry",
        "/SUBSYSTEM:WINDOWS",
        "/NODEFAULTLIB",
        "/DYNAMICBASE",
        "/NXCOMPAT",
        "/GUARD:CF",
        "/MANIFESTUAC:NO",
        // No COFF group table in the debug directory: linker diagnostics
        // only, nothing the loader or the app reads (about 0.5 KiB).
        "/NOCOFFGRPINFO",
        "libcmt.lib",
    ] {
        println!("cargo:rustc-link-arg-bins={argument}");
    }
}
