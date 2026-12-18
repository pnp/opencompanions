#[path = "../../build/source_scan.rs"]
mod source_scan;

fn main() {
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=../../build/source_scan.rs");
    let mut pending = vec![std::path::PathBuf::from("src")];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(directory).expect("read helper source") {
            let path = entry.expect("helper source entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let source = std::fs::read_to_string(&path).expect("read helper Rust source");
                if let Some(finding) = source_scan::scan(&source).first() {
                    eprintln!(
                        "{}:{}: {}",
                        path.display(),
                        finding.line,
                        finding.kind.describe()
                    );
                    panic!("helper source privacy scan failed");
                }
            }
        }
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    for argument in [
        "/ENTRY:mainCRTStartup",
        "/SUBSYSTEM:CONSOLE",
        "/NODEFAULTLIB",
        "libcmt.lib",
        "/DYNAMICBASE",
        "/NXCOMPAT",
        "/GUARD:CF",
        "/NOCOFFGRPINFO",
        "/Brepro",
    ] {
        println!("cargo:rustc-link-arg-bin=companion-auth={argument}");
    }
}
