#[cfg(windows)]
mod debug;

#[cfg(windows)]
fn main() {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    if arguments == ["--check", "people"] {
        let code = match companion_auth::windows::run() {
            Ok(()) => 0,
            Err(error) => {
                companion_auth::windows::report(&error);
                2
            }
        };
        std::process::exit(code);
    }
    std::process::exit(debug::run(&arguments));
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This diagnostic tool requires Windows.");
    std::process::exit(2);
}
