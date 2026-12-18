//! The shell (`window.rs`) reaches an app's view only through the
//! app-module interface (`app.rs`); only `app.rs` selects the module and
//! only the app's module file implements it.

fn source(name: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("ffi")
            .join(name),
    )
    .unwrap()
}

fn ffi_sources() -> Vec<(std::path::PathBuf, String)> {
    fn visit(directory: &std::path::Path, sources: &mut Vec<(std::path::PathBuf, String)>) {
        for entry in std::fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                visit(&path, sources);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                sources.push((path.clone(), std::fs::read_to_string(path).unwrap()));
            }
        }
    }

    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("ffi");
    let mut sources = Vec::new();
    visit(&directory, &mut sources);
    sources
}

fn numeric_timer_value(expression: &str) -> Option<usize> {
    match expression.strip_prefix("0x") {
        Some(hex) => usize::from_str_radix(hex, 16).ok(),
        None => expression.parse().ok(),
    }
}

fn timer_value(
    expression: &str,
    source_path: &std::path::Path,
    sources: &[(std::path::PathBuf, String)],
) -> usize {
    if let Some(value) = numeric_timer_value(expression) {
        return value;
    }

    let (module, constant) = expression
        .split_once("::")
        .expect("timer values must be numeric or a module constant");
    let owner = sources
        .iter()
        .find(|(path, _)| path == source_path)
        .map(|(_, source)| source)
        .expect("timer source must be in the source list");
    let declaration = format!("mod {module};");
    let lines: Vec<_> = owner.lines().collect();
    let module_index = lines
        .iter()
        .position(|line| line.trim() == declaration)
        .expect("timer module must be declared by its source");
    let module_file = lines[..module_index]
        .iter()
        .rev()
        .find_map(|line| {
            line.trim()
                .strip_prefix("#[path = \"")
                .and_then(|path| path.strip_suffix("\"]"))
        })
        .unwrap_or(module);
    let module_path = source_path
        .parent()
        .expect("source file must have a parent directory")
        .join(module_file)
        .with_extension("rs");
    let module_source = sources
        .iter()
        .find(|(path, _)| path == &module_path)
        .map(|(_, source)| source)
        .expect("timer module source must be in the source list");
    let prefix = format!("const {constant}: usize = ");
    let value = module_source
        .lines()
        .find_map(|line| line.split_once(&prefix).map(|(_, value)| value.trim()))
        .expect("aliased timer must have a constant definition");
    numeric_timer_value(value.trim_end_matches(';')).expect("timer constant must be numeric")
}

fn timer_scope(path: &std::path::Path) -> u8 {
    const CALENDAR: u8 = 0b001;
    const FILES: u8 = 0b010;
    const PEOPLE: u8 = 0b100;
    const ALL_APPS: u8 = CALENDAR | FILES | PEOPLE;

    let file = path.file_name().unwrap().to_string_lossy();
    if file == "app.rs" || file == "motion.rs" {
        ALL_APPS
    } else if file.starts_with("calendar_") {
        CALENDAR
    } else if file.starts_with("files_app")
        || path
            .components()
            .any(|component| component.as_os_str() == "files_app")
    {
        FILES
    } else if file.starts_with("people_app")
        || path
            .components()
            .any(|component| component.as_os_str() == "people_app")
    {
        PEOPLE
    } else {
        ALL_APPS
    }
}

fn timers_share_window(left: &std::path::Path, right: &std::path::Path) -> bool {
    timer_scope(left) & timer_scope(right) != 0
}

#[test]
fn the_shell_reaches_calendar_only_through_the_module_interface() {
    let shell = source("window.rs");
    let shared_feature_cfg =
        "#[cfg(any(feature = \"calendar\", feature = \"files\", feature = \"people\"))]";
    assert!(
        shell.contains(shared_feature_cfg),
        "window.rs keeps its feature gate shared across apps"
    );
    let shell = shell.replace(shared_feature_cfg, "");
    for forbidden in [
        "calendar_ui",
        "CalendarUi",
        "calendar_app",
        "live::",
        "feature = \"calendar\"",
    ] {
        assert!(!shell.contains(forbidden), "window.rs names {forbidden}");
    }
    for required in [
        "Module::handle(",
        "Module::paint(",
        "Active::create(",
        "Input::Command",
    ] {
        assert!(shell.contains(required), "window.rs lacks {required}");
    }
    let app = source("app.rs");
    assert!(app.contains("pub(super) type Active = crate::AppModule;"));
    let bin = |name: &str| {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src")
                .join("bin")
                .join(name),
        )
        .unwrap()
    };
    // Each binary names only its own module, so it links only its own view.
    assert!(bin("calendar.rs").contains("type AppModule = ffi::CalendarUi;"));
    for other in ["files.rs", "people.rs"] {
        assert!(!bin(other).contains("CalendarUi"), "{other}");
    }
    assert!(
        !app.contains("calendar_ui::Error"),
        "app.rs stays app-agnostic"
    );
    let calendar = source("calendar_app.rs");
    assert!(calendar.contains("impl Module for CalendarUi"));
}

#[test]
fn split_view_modules_share_their_app_timer_scope() {
    let ffi = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("ffi");
    let files = ffi.join("files_app.rs");
    let files_requests = ffi.join("files_app").join("requests.rs");
    let people = ffi.join("people_app.rs");
    let motion = ffi.join("motion.rs");

    assert!(timers_share_window(&files, &files_requests));
    assert!(!timers_share_window(&files, &people));
    assert!(timers_share_window(&files, &motion));
}

/// Private window messages share one window procedure: the frame handles
/// its own before any module sees a message, so two equal values would make
/// one feature silently swallow the other's messages.
#[test]
fn private_window_messages_are_unique() {
    let mut seen: Vec<(u32, String)> = Vec::new();
    for (path, text) in ffi_sources() {
        for line in text.lines() {
            let Some((name, value)) = line
                .split_once("_MESSAGE: u32 = 0x")
                .filter(|_| line.contains("const "))
            else {
                continue;
            };
            let value = u32::from_str_radix(value.trim_end_matches(';').trim(), 16).unwrap();
            let name = format!("{}: {}", path.display(), name.trim());
            if let Some((_, other)) = seen.iter().find(|(known, _)| *known == value) {
                panic!("{name} and {other} both use {value:#x}");
            }
            seen.push((value, name));
        }
    }
    assert!(seen.len() >= 5, "found {seen:?}");
}

/// Timers share the window too: the shell's motion frame timer and every
/// view's timers need distinct ids, or one would stop or swallow another.
#[test]
fn window_timer_ids_are_unique() {
    let sources = ffi_sources();
    let mut seen: Vec<(std::path::PathBuf, usize, String)> = Vec::new();
    for (path, text) in &sources {
        for line in text.lines() {
            let Some((name, value)) = line
                .split_once("_TIMER: usize = ")
                .filter(|_| line.contains("const "))
            else {
                continue;
            };
            let value = value.trim_end_matches(';').trim();
            let value = timer_value(value, path, &sources);
            let name = name.trim().rsplit(' ').next().unwrap().to_owned();
            // Shared shell timers must differ from every view timer. Split
            // view modules also share timer IDs with their app's other files.
            for (other_path, known, other) in &seen {
                assert!(
                    !(timers_share_window(path, other_path) && *known == value),
                    "{}: {name} and {}: {other} both use {value:#x}",
                    path.display(),
                    other_path.display()
                );
            }
            seen.push((path.clone(), value, name));
        }
    }
    assert!(
        seen.iter().any(|(path, _, _)| path.ends_with("motion.rs")),
        "found {seen:?}"
    );
    assert!(seen.len() >= 8, "found {seen:?}");
}
