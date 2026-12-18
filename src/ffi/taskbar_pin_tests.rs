use super::*;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

fn production_names() -> (&'static str, &'static str) {
    match crate::APP {
        App::Calendar => ("PnP.OpenCompanion.Calendar", "OpenCompanion Calendar.lnk"),
        App::Files => ("PnP.OpenCompanion.Files", "OpenCompanion Files.lnk"),
        App::People => ("PnP.OpenCompanion.People", "OpenCompanion People.lnk"),
        App::Ask => ("PnP.OpenCompanion.Ask", "OpenCompanion Ask.lnk"),
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn link() -> Owned {
    let mut link = ptr::null_mut();
    // SAFETY: Creates a test-owned ShellLink object.
    assert!(
        unsafe {
            CoCreateInstance(
                &ShellLink,
                ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_SHELL_LINK,
                &raw mut link,
            )
        } >= 0
    );
    assert!(!link.is_null());
    Owned(link)
}

fn load(path: &[u16]) -> Owned {
    let link = link();
    let file = query_interface(link.0, &IID_PERSIST_FILE).unwrap();
    // SAFETY: The path is NUL-terminated and the file is test-owned.
    assert!(unsafe { call2(file.0, FILE_LOAD, path.as_ptr() as usize, 0) } >= 0);
    link
}

fn make_pin(path: &[u16], exe: &[u16], id: Option<&[u16]>) {
    let link = link();
    let file = query_interface(link.0, &IID_PERSIST_FILE).unwrap();
    // SAFETY: Both paths are NUL-terminated and the link is test-owned.
    assert!(unsafe { call_out(link.0, LINK_SET_PATH, exe.as_ptr().cast_mut().cast()) } >= 0);
    if let Some(id) = id {
        let store = query_interface(link.0, &IID_PROPERTY_STORE).unwrap();
        let key = APP_ID_KEY;
        let value = Variant {
            kind: VT_LPWSTR,
            reserved: [0; 3],
            text: id.as_ptr().cast_mut(),
            rest: 0,
        };
        // SAFETY: The key and NUL-terminated ID outlive these calls.
        unsafe {
            assert!(
                call2(
                    store.0,
                    STORE_SET,
                    (&raw const key) as usize,
                    (&raw const value) as usize,
                ) >= 0
            );
            assert!(call0(store.0, STORE_COMMIT) >= 0);
        }
    }
    // SAFETY: Saves only the test-owned shortcut at the supplied path.
    assert!(unsafe { call2(file.0, FILE_SAVE, path.as_ptr() as usize, 1) } >= 0);
}

fn shortcut_id(path: &[u16]) -> Id {
    let link = load(path);
    let store = query_interface(link.0, &IID_PROPERTY_STORE).unwrap();
    read_id(store.0)
}

struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!(
                "synthetic-shortcuts-{}-{name}-{nonce}",
                std::process::id()
            ));
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn exe(&self, name: &str) -> Vec<u16> {
        let path = self.0.join(name);
        std::fs::write(&path, []).unwrap();
        wide(&path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Com;

impl Com {
    fn new() -> Self {
        // SAFETY: The test thread joins the MTA and balances it on drop.
        assert!(unsafe { CoInitializeEx(ptr::null(), COINIT_MULTITHREADED as u32) } >= 0);
        Self
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: This test successfully initialized COM on this thread.
        unsafe { CoUninitialize() };
    }
}

#[cfg(not(any(feature = "tester-token", feature = "broker-auth")))]
#[test]
fn development_identity_uses_a_separate_taskbar_group() {
    let production: Vec<u16> = production_names().0.encode_utf16().chain([0]).collect();
    assert_ne!(app_id(), production.as_slice());
}

#[test]
fn development_identity_keeps_production_shell_names_for_all_apps() {
    let apps = [
        (
            App::Calendar,
            "PnP.OpenCompanion.Calendar",
            "\\OpenCompanion Calendar.lnk",
        ),
        (
            App::Files,
            "PnP.OpenCompanion.Files",
            "\\OpenCompanion Files.lnk",
        ),
        (
            App::People,
            "PnP.OpenCompanion.People",
            "\\OpenCompanion People.lnk",
        ),
    ];
    let mut ids = std::collections::HashSet::new();
    let mut shortcuts = std::collections::HashSet::new();
    for (app, production_id, production_shortcut) in apps {
        let expected_id: Vec<u16> = production_id.encode_utf16().chain([0]).collect();
        let expected_shortcut: Vec<u16> = production_shortcut.encode_utf16().chain([0]).collect();
        assert_eq!(app_id_for(app, false), expected_id);
        assert_eq!(shortcut_name_for(app, false), expected_shortcut);
        for development in [false, true] {
            assert!(ids.insert(app_id_for(app, development)));
            assert!(shortcuts.insert(shortcut_name_for(app, development)));
        }
    }
}

#[cfg(not(any(feature = "tester-token", feature = "broker-auth")))]
#[test]
fn development_identity_does_not_replace_a_production_shortcut() {
    let _com = Com::new();
    let directory = Directory::new("isolation");
    let production_exe = directory.exe("production.exe");
    let development_exe = directory.exe("development.exe");
    let moved_exe = directory.exe("moved-development.exe");
    let production_link = wide(&directory.0.join(production_names().1));
    let name = String::from_utf16(&shortcut_name()[1..shortcut_name().len() - 1]).unwrap();
    let development_link = wide(&directory.0.join(name));
    assert_ne!(
        production_link, development_link,
        "development and production use the same shortcut"
    );
    let production_id: Vec<u16> = production_names().0.encode_utf16().chain([0]).collect();
    make_pin(&production_link, &production_exe, Some(&production_id));
    assert!(update(&development_link, &development_exe, true));
    assert!(update(&development_link, &moved_exe, true));
    assert!(targets(load(&production_link).0, &production_exe));
    assert!(matches!(shortcut_id(&production_link), Id::Other));
    assert!(targets(load(&development_link).0, &moved_exe));
}

#[test]
fn development_identity_updates_a_stale_owned_shortcut() {
    let _com = Com::new();
    let directory = Directory::new("relocation");
    let old = directory.exe("old.exe");
    let current = directory.exe("current.exe");
    let shortcut = wide(&directory.0.join("companion.lnk"));
    assert!(update(&shortcut, &old, true));
    assert!(!update(&shortcut, &old, true), "current link was rewritten");
    assert!(
        update(&shortcut, &current, true),
        "the existing shortcut could not be updated"
    );
    assert!(targets(load(&shortcut).0, &current));
}

#[test]
fn development_identity_leaves_other_apps_shortcuts_untouched() {
    let _com = Com::new();
    let directory = Directory::new("other-app");
    let current = directory.exe("current.exe");
    let other_exe = directory.exe("other.exe");
    let other_id: Vec<u16> = "Other".encode_utf16().chain([0]).collect();
    for (name, target) in [("same.lnk", &current), ("different.lnk", &other_exe)] {
        let shortcut = wide(&directory.0.join(name));
        make_pin(&shortcut, target, Some(&other_id));
        assert!(!update(&shortcut, &current, true));
        assert!(matches!(shortcut_id(&shortcut), Id::Other));
        assert!(targets(load(&shortcut).0, target));
    }
}

#[test]
fn development_identity_leaves_unreadable_shortcuts_untouched() {
    let _com = Com::new();
    let directory = Directory::new("unreadable");
    let exe = directory.exe("current.exe");
    let shortcut = directory.0.join("damaged.lnk");
    let contents = b"not a shell link";
    std::fs::write(&shortcut, contents).unwrap();
    assert!(!update(&wide(&shortcut), &exe, true));
    assert_eq!(std::fs::read(&shortcut).unwrap(), contents);
}

#[test]
fn development_identity_only_unpins_its_own_shortcut() {
    let _com = Com::new();
    let directory = Directory::new("unpin");
    let exe = directory.exe("current.exe");
    let owned = wide(&directory.0.join("owned.lnk"));
    let foreign = wide(&directory.0.join("foreign.lnk"));
    let idless = wide(&directory.0.join("idless.lnk"));
    let missing = wide(&directory.0.join("missing.lnk"));
    let other_id: Vec<u16> = "Other".encode_utf16().chain([0]).collect();
    make_pin(&owned, &exe, Some(app_id()));
    make_pin(&foreign, &exe, Some(&other_id));
    make_pin(&idless, &exe, None);

    let mut invoked = false;
    for path in [&foreign, &idless, &missing] {
        assert!(!unpin_shortcut(path, || {
            invoked = true;
            true
        }));
        assert!(!invoked);
    }
    assert!(unpin_shortcut(&owned, || {
        invoked = true;
        true
    }));
    assert!(invoked);
}

#[test]
fn development_identity_adopts_only_matching_idless_pins() {
    let _com = Com::new();
    let directory = Directory::new("pins");
    let current = directory.exe("current.exe");
    let other_exe = directory.exe("other.exe");
    let matching = wide(&directory.0.join("matching.lnk"));
    let different = wide(&directory.0.join("different.lnk"));
    let assigned = wide(&directory.0.join("assigned.lnk"));
    let other_id: Vec<u16> = "Other".encode_utf16().chain([0]).collect();
    make_pin(&matching, &current, None);
    make_pin(&different, &other_exe, None);
    make_pin(&assigned, &current, Some(&other_id));
    assert!(update(&matching, &current, false));
    assert!(matches!(shortcut_id(&matching), Id::Ours));
    assert!(!update(&different, &current, false));
    assert!(matches!(shortcut_id(&different), Id::Absent));
    assert!(!update(&assigned, &current, false));
    assert!(matches!(shortcut_id(&assigned), Id::Other));
}
