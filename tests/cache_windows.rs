extern crate alloc;

#[path = r"..\src\ffi\cache.rs"]
#[allow(dead_code)]
mod store;

use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

use companion::cache::File;
use companion::calendar::{
    self, Availability, Calendar, Change, Date, DateTime, DeltaPage, Event, PageLink, Source,
};
use companion::sync::{self, Identity, Plan, Stop};

const ZONE: &str = "Synthetic Local Time";

/// Wall times in the synthetic zone, at UTC offset 0.
fn wall()
-> impl Fn(&str, &str, bool) -> Result<companion::calendar::Time, companion::calendar::Error> {
    companion::calendar::from_wall(ZONE, Some)
}

/// Stored UTC times, shown at UTC offset 0.
fn utc()
-> impl Fn(&str, &str, bool) -> Result<companion::calendar::Time, companion::calendar::Error> {
    companion::calendar::from_utc(Some)
}
const START: &str = "/v1.0/me/calendarView/delta?startDateTime=2028-02-27T23:00:00Z";
const PAGE_2: &str = "/v1.0/me/calendarView/delta?$skiptoken=page-2";
const PAGE_3: &str = "/v1.0/me/calendarView/delta?$skiptoken=page-3";
const DELTA: &str = "/v1.0/me/calendarView/delta?$deltatoken=round-1";
const OWNER: &str = "00000000-0000-4000-8000-000000000001";

fn confirm_store(
    directory: &[u16],
    object: &str,
) -> Result<(Identity, sync::CalendarSync), store::ConfirmError> {
    match store::confirm(directory, object, || true) {
        Ok(Some(confirmation)) => Ok(confirmation),
        Ok(None) => unreachable!("always-current check"),
        Err(error) => Err(error),
    }
}

/// A private store directory, removed with everything in it.
struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "opencompanion-store-test-{}-{name}",
            std::process::id()
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn wide(&self) -> Vec<u16> {
        self.0.as_os_str().encode_wide().collect()
    }

    fn has(&self, name: &str) -> bool {
        self.0.join(name).exists()
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!("Unable to remove a synthetic test store: {error}");
        }
    }
}

fn monday() -> Date {
    Date::new(2028, 2, 28).unwrap()
}

fn refreshed() -> DateTime {
    DateTime::parse("2028-02-28T08:30:00").unwrap()
}

fn event(id: &str, hour: u8) -> Event {
    let at = |hour| DateTime {
        date: monday(),
        hour,
        minute: 0,
        second: 0,
    };
    Event {
        id: id.to_string(),
        uid: String::new(),
        start: at(hour),
        end: at(hour + 1),
        utc_start: at(hour),
        utc_end: at(hour + 1),
        all_day: false,
        cancelled: false,
        self_response: None,
        subject: format!("Synthetic {id}"),
        location: None,
        categories: Vec::new(),
        availability: Availability::Busy,
        response: companion::calendar::Response::None,
        join: None,
        outlook: None,
        attendees: Vec::new(),
        more_attendees: 0,
        organizer: None,
        organizer_address: String::new(),
        recurring: false,
    }
}

fn page(ids: &[(&str, u8)], link: PageLink) -> DeltaPage {
    DeltaPage {
        reconcile: false,
        changes: ids
            .iter()
            .map(|(id, hour)| Change::Upsert(event(id, *hour)))
            .collect(),
        link,
    }
}

fn empty() -> Calendar {
    Calendar {
        events: Vec::new(),
        first_page_only: false,
        response_schema: true,
        cached_at: None,
        categories_complete: true,
    }
}

fn ids(calendar: &Calendar) -> Vec<&str> {
    calendar
        .events
        .iter()
        .map(|event| event.id.as_str())
        .collect()
}

#[test]
fn large_category_metadata_round_trips_without_losing_names() {
    let directory = Directory::new("category-size");
    let mut calendar = empty();
    calendar.events = (0..300)
        .map(|index| {
            let mut item = event(&format!("event-{index}"), 8);
            item.categories = vec!["x".repeat(255); 16];
            item
        })
        .collect();
    let encoded = companion::cache::encode(&calendar, refreshed()).unwrap();
    assert!(encoded.len() > companion::json::MAX_RESPONSE_BYTES);
    assert!(calendar::parse(&encoded, &utc(), Source::Graph).is_err());
    store::write_calendar(&directory.wide(), File::Calendar, &calendar, refreshed()).unwrap();
    let saved = store::read_calendar(&directory.wide(), File::Calendar, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert_eq!(saved.events.len(), 300);
    assert!(saved.categories_complete);
    assert_eq!(saved.events[0].categories, calendar.events[0].categories);
}

#[test]
fn calendar_store_limit_is_larger_without_changing_other_datasets() {
    let directory = Directory::new("calendar-store-limit");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let mut bytes = vec![b'x'; companion::cache::MAX_CALENDAR_BYTES];
    assert!(store::store_owned(&wide, OWNER, File::Calendar0, &bytes).unwrap());
    assert_eq!(
        store::read_owned(&wide, OWNER, File::Calendar0)
            .unwrap()
            .unwrap(),
        bytes
    );
    bytes.push(b'x');
    assert!(matches!(
        store::store_owned(&wide, OWNER, File::Calendar0, &bytes),
        Err(store::Error::TooLarge)
    ));
    bytes.truncate(companion::json::MAX_RESPONSE_BYTES + 1);
    assert!(matches!(
        store::store_owned(&wide, OWNER, File::People, &bytes),
        Err(store::Error::TooLarge)
    ));
}

#[test]
fn dpapi_store_round_trips_keeps_files_apart_and_rejects_tampering() {
    let directory = Directory::new("dpapi");
    let wide = directory.wide();
    assert!(!store::default_directory().unwrap().is_empty());
    let input = calendar::prepare_fixture(
        include_str!(r"..\fixtures\calendar\agenda.json"),
        monday(),
        ZONE,
    )
    .unwrap();
    let agenda = calendar::parse(input.as_bytes(), &wall(), Source::Graph).unwrap();

    assert!(
        store::read_calendar(&wide, File::Calendar, &utc(), Source::Cache)
            .unwrap()
            .is_none()
    );
    store::write_calendar(&wide, File::Fixture, &agenda, refreshed()).unwrap();
    assert!(
        store::read_calendar(&wide, File::Calendar, &utc(), Source::Cache)
            .unwrap()
            .is_none(),
        "fixture data never appears as account data"
    );
    let first = store::read_calendar(&wide, File::Fixture, &utc(), Source::Cache)
        .unwrap()
        .unwrap();
    assert_eq!(first.cached_at, Some(refreshed()));
    assert!(
        first
            .events
            .iter()
            .all(|event| event.join.is_none() && event.outlook.is_none())
    );
    let stored = store::read_calendar(&wide, File::Fixture, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert_eq!(stored.events[0].join, agenda.events[0].join);

    let file = directory.0.join(File::Fixture.name());
    let mut ciphertext = std::fs::read(&file).unwrap();
    assert!(
        !ciphertext
            .windows(b"Planning the community garden".len())
            .any(|part| part == b"Planning the community garden")
    );
    let middle = ciphertext.len() / 2;
    ciphertext[middle] ^= 0x80;
    std::fs::write(&file, ciphertext).unwrap();
    assert!(store::read_calendar(&wide, File::Fixture, &utc(), Source::Cache).is_err());
    store::remove(&wide, File::Fixture).unwrap();
    store::remove(&wide, File::Fixture).unwrap();
    assert!(
        std::fs::read_dir(&directory.0).unwrap().next().is_none(),
        "no temporary files"
    );
}

fn count(state: &sync::SyncState) -> u32 {
    state
        .other
        .iter()
        .find(|(name, _)| name == "test")
        .map_or(0, |(_, bytes)| {
            u32::from_le_bytes(bytes[..4].try_into().unwrap())
        })
}

#[test]
fn the_named_mutex_serializes_read_modify_write_across_threads() {
    let directory = Directory::new("mutex");
    let wide = directory.wide();
    // Each thread opens its own handle to the named mutex, as another
    // process would; a lost update would lower the final count.
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                for _ in 0..15 {
                    store::update_sync(&wide, |state| {
                        let next = count(state) + 1;
                        state.other = vec![("test".to_string(), next.to_le_bytes().to_vec())];
                    })
                    .unwrap();
                }
            });
        }
    });
    assert_eq!(count(&store::peek_sync(&wide)), 90);

    // A held lock makes other writers wait; they continue once it is released.
    let held = store::SyncLock::acquire().unwrap();
    std::thread::scope(|scope| {
        let waiter = scope.spawn(|| {
            let started = std::time::Instant::now();
            store::update_sync(&wide, |_| ()).unwrap();
            started.elapsed()
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        drop(held);
        assert!(waiter.join().unwrap() >= std::time::Duration::from_millis(250));
    });
}

#[test]
fn the_stored_throttle_is_monotonic_and_keeps_the_full_retry_after() {
    let directory = Directory::new("throttle");
    let wide = directory.wide();
    let now = DateTime::parse("2028-02-28T10:00:00").unwrap();
    let long = sync::throttle(now, 429, Some("900")).unwrap();
    let short = sync::throttle(now, 503, Some("2")).unwrap();
    store::raise_throttle(&wide, long).unwrap();
    // A writer whose response arrived later but asked for less cannot
    // shorten the stored wait.
    store::raise_throttle(&wide, short).unwrap();
    let state = store::peek_sync(&wide);
    assert_eq!(state.throttle, Some(long));
    assert_eq!(
        state.throttle.unwrap().not_before,
        DateTime::parse("2028-02-28T10:15:00").unwrap()
    );
    assert!(state.throttled(now).is_some());
}

#[test]
fn endpoint_waits_survive_first_confirmation_and_account_changes() {
    let directory = Directory::new("endpoint-identity");
    let wide = directory.wide();
    let now = DateTime::parse("2028-02-28T10:00:00").unwrap();
    let wait = sync::throttle(now, 429, Some("900")).unwrap();
    let endpoint = companion::graph::Endpoint::Account;
    store::raise_endpoint_throttle(&wide, endpoint, wait).unwrap();
    for (object, expected) in [
        (OWNER, Identity::First),
        ("00000000-0000-4000-8000-000000000002", Identity::Changed),
    ] {
        assert_eq!(
            store::confirm(&wide, object, || true).unwrap().unwrap().0,
            expected
        );
        assert_eq!(
            store::peek_sync_checked(&wide)
                .unwrap()
                .throttled_endpoint(endpoint, now),
            Ok(Some(wait))
        );
    }
}

#[test]
fn concurrent_endpoint_waits_preserve_the_longest_deadline() {
    let directory = Directory::new("endpoint-concurrent");
    let wide = directory.wide();
    let now = DateTime::parse("2028-02-28T10:00:00").unwrap();
    let endpoint = companion::graph::Endpoint::People;
    std::thread::scope(|scope| {
        for seconds in [100, 900, 20, 300, 600] {
            let wide = &wide;
            scope.spawn(move || {
                let wait = sync::throttle(now, 429, Some(&seconds.to_string())).unwrap();
                store::raise_endpoint_throttle(wide, endpoint, wait).unwrap();
            });
        }
    });
    let wait = sync::throttle(now, 429, Some("900")).unwrap();
    assert_eq!(
        store::peek_sync_checked(&wide)
            .unwrap()
            .throttled_endpoint(endpoint, now),
        Ok(Some(wait))
    );
}

#[test]
fn an_unreadable_sync_file_is_not_treated_as_an_absent_throttle() {
    let directory = Directory::new("bad-throttle");
    let wide = directory.wide();
    std::fs::write(directory.0.join("sync.bin"), b"not a protected store").unwrap();

    assert!(store::peek_sync_checked(&wide).is_err());
    let now = DateTime::parse("2028-02-28T10:00:00").unwrap();
    let throttle = sync::throttle(now, 429, Some("60")).unwrap();
    assert!(store::raise_throttle(&wide, throttle).is_err());
    assert!(store::retain(&wide, now, Some(OWNER), Some(File::People)).is_err());
    assert!(matches!(
        store::confirm(&wide, OWNER, || true),
        Err(store::ConfirmError::Read(_))
    ));
    assert_eq!(
        std::fs::read(directory.0.join("sync.bin")).unwrap(),
        b"not a protected store"
    );
}

#[test]
fn a_new_store_deletes_phase_3_files_and_an_account_change_clears_datasets() {
    let directory = Directory::new("identity");
    let wide = directory.wide();
    let legacy = ["calendar-7-fixture-8-calendar.bin", "calendar-1-a-1-b.bin"];
    let kept = ["calendar-notes.bin", "fixture.bin"];
    for name in legacy.iter().chain(&kept).chain(&["calendar.bin"]) {
        std::fs::write(directory.0.join(name), b"synthetic").unwrap();
    }
    std::fs::create_dir(directory.0.join("calendar-1-c-1-d.bin")).unwrap();

    let (identity, position) = confirm_store(&wide, OWNER).unwrap();
    assert_eq!(identity, Identity::First);
    assert_eq!(position, sync::CalendarSync::default());
    for name in legacy {
        assert!(!directory.has(name), "{name}");
    }
    assert!(!directory.has("calendar.bin"), "ownership was unknown");
    for name in kept {
        assert!(directory.has(name), "{name}");
    }
    assert!(
        directory.has("calendar-1-c-1-d.bin"),
        "directories are skipped"
    );
    assert!(store::peek_sync(&wide).owned_by(OWNER));

    std::fs::write(directory.0.join("calendar.bin"), b"synthetic").unwrap();
    assert_eq!(confirm_store(&wide, OWNER).unwrap().0, Identity::Same);
    assert!(directory.has("calendar.bin"));
    let other = "00000000-0000-4000-8000-000000000002";
    assert_eq!(confirm_store(&wide, other).unwrap().0, Identity::Changed);
    assert!(!directory.has("calendar.bin"));
    assert!(store::peek_sync(&wide).owned_by(other));
}

#[test]
fn datasets_and_favorites_are_written_only_for_the_owning_account() {
    let directory = Directory::new("datasets");
    let wide = directory.wide();
    let position = sync::DatasetSync {
        refreshed: Some(refreshed()),
        next: Some(String::from("/v1.0/me/people?$skip=100")),
    };
    let other = "00000000-0000-4000-8000-000000000002";
    // Nobody owns the store yet: nothing is written.
    assert!(!store::store_dataset(&wide, OWNER, File::People, b"people", &position).unwrap());
    assert!(!store::store_owned(&wide, OWNER, File::Favorites, b"favorites").unwrap());
    assert!(!directory.has("people.bin") && !directory.has("favorites.bin"));

    confirm_store(&wide, OWNER).unwrap();
    assert!(store::store_dataset(&wide, OWNER, File::People, b"people", &position).unwrap());
    assert!(store::store_owned(&wide, OWNER, File::Favorites, b"favorites").unwrap());
    assert_eq!(
        store::read_owned(&wide, OWNER, File::People)
            .unwrap()
            .as_deref(),
        Some(&b"people"[..])
    );
    assert_eq!(
        store::peek_sync(&wide).dataset(File::People.key()),
        position
    );
    assert!(!store::store_dataset(&wide, other, File::People, b"theirs", &position).unwrap());
    assert!(!store::store_owned(&wide, other, File::Favorites, b"theirs").unwrap());
    assert_eq!(
        store::read_owned(&wide, OWNER, File::Favorites)
            .unwrap()
            .as_deref(),
        Some(&b"favorites"[..])
    );

    // An account change clears the datasets and the favorites together.
    assert_eq!(confirm_store(&wide, other).unwrap().0, Identity::Changed);
    assert_eq!(store::read_owned(&wide, other, File::People).unwrap(), None);
    assert_eq!(
        store::read_owned(&wide, other, File::Favorites).unwrap(),
        None
    );
    assert_eq!(
        store::peek_sync(&wide).dataset(File::People.key()),
        sync::DatasetSync::default()
    );
}

#[cfg(feature = "files")]
#[test]
fn legacy_files_without_sharing_data_are_removed_once_for_the_owner() {
    use companion::files;

    let directory = Directory::new("files-sharing-migration");
    let wide = directory.wide();
    let other = "00000000-0000-4000-8000-000000000002";
    let position = sync::DatasetSync {
        refreshed: Some(refreshed()),
        next: None,
    };
    confirm_store(&wide, OWNER).unwrap();
    assert!(store::store_dataset(&wide, OWNER, File::People, b"people", &position).unwrap());

    let missing = files::File {
        id: "file-1".into(),
        name: "Synthetic.pdf".into(),
        ..files::File::default()
    };
    let legacy = files::encode_feed(core::slice::from_ref(&missing), false);
    assert!(store::store_owned(&wide, OWNER, File::Files, &legacy).unwrap());
    assert!(store::read_files_dataset(&wide, other).unwrap().is_none());
    assert!(
        directory.has("files.bin"),
        "another account cannot clear it"
    );
    assert!(store::read_files_dataset(&wide, OWNER).unwrap().is_none());
    assert!(!directory.has("files.bin"));
    assert_eq!(
        store::read_owned(&wide, OWNER, File::People)
            .unwrap()
            .as_deref(),
        Some(&b"people"[..])
    );

    // An older companion can still write the same format after migration.
    // Its missing metadata must not cause another deletion or refresh loop.
    assert!(store::store_owned(&wide, OWNER, File::Files, &legacy).unwrap());
    assert_eq!(
        store::read_files_dataset(&wide, OWNER)
            .unwrap()
            .unwrap()
            .files,
        vec![missing]
    );
    assert!(directory.has("files.bin"));

    assert_eq!(confirm_store(&wide, other).unwrap().0, Identity::Changed);
    assert!(store::store_owned(&wide, other, File::Files, &legacy).unwrap());
    assert!(
        store::read_files_dataset(&wide, other).unwrap().is_none(),
        "the migration is tied to the account"
    );
}

#[cfg(feature = "files")]
#[test]
fn legacy_complete_and_new_files_feeds_are_preserved() {
    use companion::files::{self, SharePointIds};
    use companion::url::AllowedUrl;

    let directory = Directory::new("files-sharing-preserved");
    let wide = directory.wide();
    let position = sync::DatasetSync::default();
    confirm_store(&wide, OWNER).unwrap();
    let missing = files::File {
        id: "file-1".into(),
        name: "Synthetic.pdf".into(),
        ..files::File::default()
    };
    let complete = files::File {
        sharepoint_ids: Some(SharePointIds {
            list_id: Some("00112233-4455-6677-8899-aabbccddeeff".into()),
            list_item_id: Some("42".into()),
            site_url: AllowedUrl::new("https://contoso.sharepoint.com/sites/synthetic").ok(),
            ..SharePointIds::default()
        }),
        ..missing.clone()
    };
    let complete_legacy = files::encode_feed(core::slice::from_ref(&complete), true);
    assert!(store::store_owned(&wide, OWNER, File::Files, &complete_legacy).unwrap());
    let feed = store::read_files_dataset(&wide, OWNER).unwrap().unwrap();
    assert_eq!(feed.files, vec![complete]);
    assert!(feed.partial);
    assert!(directory.has("files.bin"), "complete legacy data is kept");

    let current = files::encode_feed(core::slice::from_ref(&missing), false);
    assert!(store::store_dataset(&wide, OWNER, File::Files, &current, &position).unwrap());
    for _ in 0..2 {
        let feed = store::read_files_dataset(&wide, OWNER).unwrap().unwrap();
        assert_eq!(feed.files, vec![missing.clone()]);
        assert!(directory.has("files.bin"), "new results are not discarded");
    }
}

#[cfg(feature = "files")]
#[test]
fn version_six_files_without_sharing_data_are_removed() {
    let directory = Directory::new("files-sharing-version-six");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let file = companion::files::File {
        id: "file-1".into(),
        name: "Synthetic.pdf".into(),
        ..companion::files::File::default()
    };
    let mut version_six = companion::files::encode_feed(&[file], false);
    version_six[0] = 6;
    version_six.truncate(version_six.len() - 2);
    assert!(companion::files::decode_feed(&version_six).is_some());
    assert!(store::store_owned(&wide, OWNER, File::Files, &version_six).unwrap());
    assert!(store::read_files_dataset(&wide, OWNER).unwrap().is_none());
    assert!(!directory.has("files.bin"));
}

#[cfg(feature = "files")]
#[test]
fn legacy_files_migration_surfaces_corruption_and_deletion_errors() {
    let directory = Directory::new("files-sharing-migration-errors");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    assert!(store::store_owned(&wide, OWNER, File::Files, &[7]).unwrap());
    assert!(matches!(
        store::read_files_dataset(&wide, OWNER),
        Err(store::Error::Corrupt)
    ));
    assert!(directory.has("files.bin"));

    let file = companion::files::File {
        id: "file-1".into(),
        name: "Synthetic.pdf".into(),
        ..companion::files::File::default()
    };
    let legacy = companion::files::encode_feed(&[file], false);
    assert!(store::store_owned(&wide, OWNER, File::Files, &legacy).unwrap());
    let path = directory.0.join("files.bin");
    let permissions = std::fs::metadata(&path).unwrap().permissions();
    let mut readonly = permissions.clone();
    readonly.set_readonly(true);
    std::fs::set_permissions(&path, readonly).unwrap();
    let result = store::read_files_dataset(&wide, OWNER);
    std::fs::set_permissions(&path, permissions).unwrap();
    assert!(matches!(result, Err(store::Error::Io(_))));
    assert!(directory.has("files.bin"));
    // The pending clear is retried; the old feed is not used again.
    assert_eq!(store::read_files_dataset(&wide, OWNER).unwrap(), None);
    assert!(!directory.has("files.bin"));
}

#[cfg(feature = "files")]
#[test]
#[allow(
    unsafe_code,
    reason = "The temporary file name holds the process and thread IDs"
)]
fn a_failed_migration_marker_write_keeps_the_legacy_feed() {
    let directory = Directory::new("files-sharing-migration-write");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let file = companion::files::File {
        id: "file-1".into(),
        name: "Synthetic.pdf".into(),
        ..companion::files::File::default()
    };
    let legacy = companion::files::encode_feed(&[file], false);
    assert!(store::store_owned(&wide, OWNER, File::Files, &legacy).unwrap());
    // SAFETY: These calls take no arguments and return the current IDs.
    let (process, thread) = unsafe {
        (
            windows_sys::Win32::System::Threading::GetCurrentProcessId(),
            windows_sys::Win32::System::Threading::GetCurrentThreadId(),
        )
    };
    let temporary = directory
        .0
        .join(format!("sync.bin.tmp-{process}-{thread}-"));
    std::fs::create_dir(&temporary).unwrap();
    let result = store::read_files_dataset(&wide, OWNER);
    std::fs::remove_dir(&temporary).unwrap();
    assert!(matches!(result, Err(store::Error::Io(_))));
    assert_eq!(
        store::read_owned(&wide, OWNER, File::Files).unwrap(),
        Some(legacy)
    );
    assert_eq!(store::read_files_dataset(&wide, OWNER).unwrap(), None);
    assert!(!directory.has("files.bin"));
}

#[cfg(feature = "files")]
#[test]
fn files_migration_does_not_clear_when_its_marker_cannot_be_recorded() {
    let directory = Directory::new("files-sharing-migration-full");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    store::update_sync(&wide, |state| {
        for index in 0..8 {
            assert!(state.set_section(&format!("section{index}"), vec![1]));
        }
    })
    .unwrap();
    let file = companion::files::File {
        id: "file-1".into(),
        name: "Synthetic.pdf".into(),
        ..companion::files::File::default()
    };
    let legacy = companion::files::encode_feed(&[file], false);
    assert!(store::store_owned(&wide, OWNER, File::Files, &legacy).unwrap());
    assert!(matches!(
        store::read_files_dataset(&wide, OWNER),
        Err(store::Error::Corrupt)
    ));
    assert!(directory.has("files.bin"));
    let position = sync::DatasetSync::default();
    assert!(matches!(
        store::store_dataset(&wide, OWNER, File::Files, b"new data", &position),
        Err(store::Error::Corrupt)
    ));
    assert_eq!(
        store::read_owned(&wide, OWNER, File::Files).unwrap(),
        Some(legacy)
    );
}

#[cfg(feature = "files")]
#[test]
fn malformed_files_migration_marker_is_not_silently_accepted() {
    let directory = Directory::new("files-sharing-migration-corrupt-marker");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    store::update_sync(&wide, |state| {
        assert!(state.set_section("filesShare1", vec![3]));
    })
    .unwrap();
    let file = companion::files::File {
        id: "file-1".into(),
        name: "Synthetic.pdf".into(),
        ..companion::files::File::default()
    };
    let legacy = companion::files::encode_feed(&[file], false);
    assert!(store::store_owned(&wide, OWNER, File::Files, &legacy).unwrap());
    assert!(matches!(
        store::read_files_dataset(&wide, OWNER),
        Err(store::Error::Corrupt)
    ));
    assert!(directory.has("files.bin"));
}

#[test]
fn photo_merges_preserve_newer_answers_and_other_companions_entries() {
    use companion::photos::{Photo, decode};

    let directory = Directory::new("photo-merge");
    let wide = directory.wide();
    let other = "00000000-0000-4000-8000-000000000002";
    let now = 1_800_000_000;
    let photo = |id: &str, fetched, byte| Photo {
        id: id.into(),
        fetched,
        used: fetched,
        bytes: Some(vec![byte]),
    };
    assert!(
        store::merge_photos(&wide, OWNER, &[], now, 172_800, || true)
            .unwrap()
            .is_none()
    );
    store::confirm(&wide, OWNER, || true).unwrap();
    let first = photo(OWNER, now, 1);
    let second = photo(other, now + 1, 2);
    store::merge_photos(
        &wide,
        OWNER,
        std::slice::from_ref(&first),
        now,
        172_800,
        || true,
    )
    .unwrap();
    store::merge_photos(
        &wide,
        OWNER,
        std::slice::from_ref(&second),
        now + 1,
        172_800,
        || true,
    )
    .unwrap();
    let newer = photo(OWNER, now + 2, 3);
    store::merge_photos(
        &wide,
        OWNER,
        std::slice::from_ref(&newer),
        now + 2,
        172_800,
        || true,
    )
    .unwrap();
    store::merge_photos(&wide, OWNER, &[first], now + 3, 172_800, || true).unwrap();
    let bytes = store::read_owned(&wide, OWNER, File::Photos)
        .unwrap()
        .unwrap();
    let saved = decode(&bytes).unwrap();
    assert!(saved.contains(&newer));
    assert!(saved.contains(&second));
    let checks = std::cell::Cell::new(0);
    assert!(
        store::merge_photos(
            &wide,
            OWNER,
            std::slice::from_ref(&newer),
            now + 3,
            172_800,
            || {
                checks.set(checks.get() + 1);
                checks.get() == 1
            }
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(
        store::read_owned(&wide, OWNER, File::Photos).unwrap(),
        Some(bytes)
    );
    store::confirm(&wide, other, || true).unwrap();
    assert!(
        store::merge_photos(&wide, OWNER, &[newer], now + 3, 172_800, || true)
            .unwrap()
            .is_none()
    );
}

type TestRound<'a, F> = store::StoreRound<'a, F, fn(&Calendar) -> Result<Calendar, &'static str>>;

fn round<'a>(
    wide: &'a [u16],
    pages: &'a [(&'a str, Option<DeltaPage>)],
) -> TestRound<'a, impl FnMut(&str) -> Result<DeltaPage, &'static str> + 'a> {
    owned_round(wide, OWNER, pages)
}

fn owned_round<'a>(
    wide: &'a [u16],
    object: &'a str,
    pages: &'a [(&'a str, Option<DeltaPage>)],
) -> TestRound<'a, impl FnMut(&str) -> Result<DeltaPage, &'static str> + 'a> {
    let state = store::peek_sync(wide);
    store::StoreRound::new(
        Some(store::Owned {
            directory: wide,
            object,
        }),
        (
            state.calendar.clone(),
            store::Generation::read(&state).unwrap(),
        ),
        monday(),
        ZONE,
        (refreshed(), DateTime::parse("2028-02-28T07:30:00").unwrap()),
        || DateTime::parse("2028-02-28T07:32:00").ok(),
        (
            move |path: &str| {
                pages
                    .iter()
                    .find(|(candidate, _)| *candidate == path)
                    .and_then(|(_, page)| page.clone())
                    .ok_or("offline")
            },
            |calendar: &Calendar| Ok(calendar.clone()),
        ),
    )
}

#[test]
fn an_interrupted_round_resumes_from_its_stored_next_link() {
    let directory = Directory::new("round");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();

    // Page 1 is stored, then the app closes before page 2 arrives.
    let first = [
        (
            START,
            Some(page(
                &[("a", 9), ("b", 11)],
                PageLink::Next(PAGE_2.to_string()),
            )),
        ),
        (PAGE_2, None),
    ];
    let mut dataset = empty();
    let mut interrupted = round(&wide, &first);
    assert!(matches!(
        sync::run(&mut interrupted, &mut dataset, START.to_string()),
        Err(Stop::Io(store::Interrupt::Fetch("offline")))
    ));
    assert!(interrupted.stored());
    drop(interrupted);
    let state = store::peek_sync(&wide);
    assert_eq!(
        state.calendar.link,
        Some(PageLink::Next(PAGE_2.to_string()))
    );
    assert_eq!(state.calendar.window, Some(monday()));
    assert_eq!(state.calendar.synced, None, "no delta link yet");
    let saved = store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert_eq!(ids(&saved), ["a", "b"]);

    // The next launch continues with page 2 and the stored events.
    let Plan::Continue(path) = sync::plan(&state.calendar, monday(), ZONE) else {
        panic!("resume")
    };
    assert_eq!(path, PAGE_2);
    let rest = [(
        PAGE_2,
        Some(DeltaPage {
            reconcile: false,
            changes: vec![
                Change::Remove("b".to_string()),
                Change::Upsert(event("c", 8)),
            ],
            link: PageLink::Delta(DELTA.to_string()),
        }),
    )];
    let mut resumed = saved;
    let mut finishing = round(&wide, &rest);
    sync::run(&mut finishing, &mut resumed, path).unwrap();
    let completed = DateTime::parse("2028-02-28T07:32:00").unwrap();
    assert_eq!(finishing.completed(), Some(completed));
    drop(finishing);
    let state = store::peek_sync(&wide);
    assert_eq!(
        state.calendar.link,
        Some(PageLink::Delta(DELTA.to_string()))
    );
    assert_eq!(state.calendar.synced, Some(completed));
    assert!(state.owned_by(OWNER), "the identity is kept");
    let saved = store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert_eq!(ids(&saved), ["c", "a"]);
    assert_eq!(saved.cached_at, Some(refreshed()));
}

#[test]
fn large_category_round_resumes_without_losing_earlier_pages() {
    let directory = Directory::new("large-category-round");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let changes = |start: usize| {
        (start..start + 150)
            .map(|index| {
                let mut item = event(&format!("event-{index}"), 8);
                item.categories = vec!["x".repeat(255); 16];
                Change::Upsert(item)
            })
            .collect()
    };
    let first = [
        (
            START,
            Some(DeltaPage {
                changes: changes(0),
                link: PageLink::Next(PAGE_2.to_string()),
                reconcile: false,
            }),
        ),
        (
            PAGE_2,
            Some(DeltaPage {
                changes: changes(150),
                link: PageLink::Next(PAGE_3.to_string()),
                reconcile: false,
            }),
        ),
        (PAGE_3, None),
    ];
    let mut dataset = empty();
    let mut interrupted = round(&wide, &first);
    interrupted.begin_new_round();
    assert!(matches!(
        sync::run(&mut interrupted, &mut dataset, START.to_string()),
        Err(Stop::Io(store::Interrupt::Fetch("offline")))
    ));
    drop(interrupted);
    let ((position, _), saved, staged) = store::round_snapshot(
        store::Owned {
            directory: &wide,
            object: OWNER,
        },
        &utc(),
    )
    .unwrap();
    let mut saved = saved.unwrap().unwrap();
    assert!(staged && saved.categories_complete);
    assert_eq!(saved.events.len(), 300);
    assert_eq!(saved.events[0].categories.len(), 16);
    let Plan::Continue(path) = sync::plan(&position, monday(), ZONE) else {
        panic!("resume");
    };
    assert_eq!(path, PAGE_3);
    let last = [(
        PAGE_3,
        Some(page(&[("last", 9)], PageLink::Delta(DELTA.to_string()))),
    )];
    let mut resumed = round(&wide, &last);
    resumed.begin_new_round();
    sync::run(&mut resumed, &mut saved, path).unwrap();
    drop(resumed);
    let completed = store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert_eq!(completed.events.len(), 301);
    assert_eq!(
        completed
            .events
            .iter()
            .filter(|event| !event.categories.is_empty())
            .count(),
        300
    );
}

#[test]
fn a_partial_new_round_keeps_the_completed_snapshot_and_resumes() {
    let directory = Directory::new("owned-snapshot");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let complete = [(
        START,
        Some(page(&[("a", 9)], PageLink::Delta(DELTA.to_string()))),
    )];
    sync::run(
        &mut round(&wide, &complete),
        &mut empty(),
        START.to_string(),
    )
    .unwrap();
    let completed = store::peek_sync(&wide).calendar.synced;
    assert!(completed.is_some());

    // Changes after a completed round keep its time: the old events stay.
    let changes = [
        (
            DELTA,
            Some(page(&[("b", 10)], PageLink::Next(PAGE_2.to_string()))),
        ),
        (PAGE_2, None),
    ];
    let mut stored = store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert!(sync::run(&mut round(&wide, &changes), &mut stored, DELTA.to_string()).is_err());
    let position = store::peek_sync(&wide).calendar;
    assert_eq!(position.synced, completed);

    // A new round keeps the last visible data until it completes.
    let partial = [
        (
            START,
            Some(page(&[("c", 11)], PageLink::Next(PAGE_2.to_string()))),
        ),
        (PAGE_2, None),
    ];
    let mut partial_round = round(&wide, &partial);
    partial_round.begin_new_round();
    assert!(sync::run(&mut partial_round, &mut empty(), START.to_string()).is_err());
    drop(partial_round);
    let (calendar, position) =
        store::read_calendar_owned_position(&wide, OWNER, &utc(), Source::Store)
            .unwrap()
            .unwrap();
    assert_eq!(ids(&calendar), ["a", "b"]);
    assert_eq!(position.synced, completed);
    assert!(matches!(position.link, Some(PageLink::Next(_))));

    // A new process reads the staged data rather than the visible snapshot.
    let owned = store::Owned {
        directory: &wide,
        object: OWNER,
    };
    let (_, staged, is_staged) = store::round_snapshot(owned, &utc()).unwrap();
    assert!(is_staged);
    let mut resumed = staged.unwrap().unwrap();
    assert_eq!(ids(&resumed), ["c"]);
    let more = [(
        PAGE_2,
        Some(page(&[("d", 12)], PageLink::Next(PAGE_3.to_string()))),
    )];
    let mut resumed_round = round(&wide, &more);
    resumed_round.begin_new_round();
    assert!(sync::run(&mut resumed_round, &mut resumed, PAGE_2.to_string()).is_err());
    drop(resumed_round);
    assert_eq!(store::peek_sync(&wide).calendar.synced, completed);
    let last = [(
        PAGE_3,
        Some(page(&[("e", 13)], PageLink::Delta(DELTA.to_string()))),
    )];
    let (_, staged, _) = store::round_snapshot(owned, &utc()).unwrap();
    let mut finishing = round(&wide, &last);
    finishing.begin_new_round();
    sync::run(
        &mut finishing,
        &mut staged.unwrap().unwrap(),
        PAGE_3.to_string(),
    )
    .unwrap();
    drop(finishing);
    let visible = store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert_eq!(ids(&visible), ["c", "d", "e"]);
    assert!(
        store::read_calendar_owned_position(&wide, "other", &utc(), Source::Store)
            .unwrap()
            .is_none()
    );
}

#[test]
fn category_migration_keeps_legacy_data_until_a_staged_round_finishes() {
    let directory = Directory::new("category-migration");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let complete = [(
        START,
        Some(page(&[("legacy", 9)], PageLink::Delta(DELTA.to_string()))),
    )];
    let mut legacy = empty();
    legacy.categories_complete = false;
    sync::run(&mut round(&wide, &complete), &mut legacy, START.into()).unwrap();

    let mut first_event = event("one", 10);
    first_event.categories.push("Blue".into());
    let partial = [(
        START,
        Some(DeltaPage {
            changes: vec![Change::Upsert(first_event)],
            link: PageLink::Next(PAGE_2.into()),
            reconcile: false,
        }),
    )];
    let mut migration = round(&wide, &partial);
    migration.begin_new_round();
    assert!(sync::run(&mut migration, &mut empty(), START.into()).is_err());
    drop(migration);
    let visible = store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert_eq!(ids(&visible), ["legacy"]);
    assert!(!visible.categories_complete);

    let owned = store::Owned {
        directory: &wide,
        object: OWNER,
    };
    let (_, staged, is_staged) = store::round_snapshot(owned, &utc()).unwrap();
    assert!(is_staged);
    let mut staged = staged.unwrap().unwrap();
    assert!(staged.categories_complete);
    assert_eq!(staged.events[0].categories, ["Blue"]);
    let final_page = [(
        PAGE_2,
        Some(page(&[("two", 11)], PageLink::Delta(DELTA.into()))),
    )];
    let mut finishing = round(&wide, &final_page);
    finishing.begin_new_round();
    sync::run(&mut finishing, &mut staged, PAGE_2.into()).unwrap();
    drop(finishing);
    let visible = store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert!(visible.categories_complete);
    assert_eq!(ids(&visible), ["one", "two"]);
    assert_eq!(visible.events[0].categories, ["Blue"]);
}

#[test]
fn category_throttle_is_account_bound_and_does_not_block_calendar() {
    let directory = Directory::new("category-throttle");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let first = DateTime::parse("2028-02-28T07:31:00").unwrap();
    let later = DateTime::parse("2028-02-28T07:32:00").unwrap();
    store::raise_category_wait(&wide, OWNER, later).unwrap();
    store::raise_category_wait(&wide, OWNER, first).unwrap();
    assert_eq!(store::category_wait(&wide, OWNER).unwrap(), Some(later));
    let state = store::peek_sync(&wide);
    assert_eq!(
        state
            .throttled_endpoint(companion::graph::Endpoint::CalendarDelta, first)
            .unwrap(),
        None
    );
    assert!(store::category_wait(&wide, "other").is_err());
    // Older versions do not know the wait file when they switch accounts.
    store::update_sync(&wide, |state| state.identity = Some("other".into())).unwrap();
    assert_eq!(store::category_wait(&wide, "other").unwrap(), None);
    store::update_sync(&wide, |state| state.identity = Some(OWNER.into())).unwrap();
    confirm_store(&wide, "other").unwrap();
    assert_eq!(store::category_wait(&wide, "other").unwrap(), None);
}

#[test]
fn new_round_keeps_completed_calendar_until_delta_link() {
    let directory = Directory::new("new-round-snapshot");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let complete = [(
        START,
        Some(page(&[("old", 9)], PageLink::Delta(DELTA.to_string()))),
    )];
    sync::run(
        &mut round(&wide, &complete),
        &mut empty(),
        START.to_string(),
    )
    .unwrap();

    let partial = [
        (
            START,
            Some(page(&[("new", 10)], PageLink::Next(PAGE_2.to_string()))),
        ),
        (PAGE_2, None),
    ];
    let mut new_round = round(&wide, &partial);
    new_round.begin_new_round();
    assert!(sync::run(&mut new_round, &mut empty(), START.to_string()).is_err());
    drop(new_round);

    let visible = store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert_eq!(ids(&visible), ["old"]);
}

#[test]
fn round_snapshot_uses_the_latest_position_and_reports_unreadable_data() {
    let directory = Directory::new("snapshot-latest");
    let wide = directory.wide();
    let (_, confirmed) = confirm_store(&wide, OWNER).unwrap();
    let complete = [(
        START,
        Some(page(&[("new", 9)], PageLink::Delta(DELTA.to_string()))),
    )];
    sync::run(
        &mut round(&wide, &complete),
        &mut empty(),
        START.to_string(),
    )
    .unwrap();
    let owned = store::Owned {
        directory: &wide,
        object: OWNER,
    };
    assert!(matches!(
        store::round_snapshot(
            store::Owned {
                directory: &wide,
                object: "other",
            },
            &utc()
        ),
        Err(store::SnapshotError::OwnerChanged)
    ));
    let ((position, generation), data, staged) = store::round_snapshot(owned, &utc()).unwrap();
    assert_ne!(position, confirmed);
    assert_eq!(ids(&data.unwrap().unwrap()), ["new"]);
    assert!(!staged);

    std::fs::write(directory.0.join(generation.active().name()), b"damaged").unwrap();
    let ((current, _), data, _) = store::round_snapshot(owned, &utc()).unwrap();
    assert_eq!(current, position);
    assert!(data.is_err());
    let mut restarted = round(&wide, &complete);
    restarted.begin_new_round();
    sync::run(&mut restarted, &mut empty(), START.to_string()).unwrap();
    drop(restarted);
    assert_eq!(
        ids(
            &store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
                .unwrap()
                .unwrap()
        ),
        ["new"]
    );
}

#[test]
fn legacy_calendar_is_visible_and_can_start_a_staged_round() {
    let directory = Directory::new("generation-legacy");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let mut legacy = empty();
    legacy.response_schema = false;
    legacy.apply(vec![Change::Upsert(event("old", 9))]).unwrap();
    store::write_calendar(&wide, File::Calendar, &legacy, refreshed()).unwrap();
    store::update_sync(&wide, |state| {
        state.calendar = sync::CalendarSync {
            window: Some(monday()),
            zone: ZONE.to_string(),
            link: Some(PageLink::Delta(DELTA.to_string())),
            synced: Some(refreshed()),
        };
    })
    .unwrap();
    let owned = store::Owned {
        directory: &wide,
        object: OWNER,
    };
    let (_, saved, staged) = store::round_snapshot(owned, &utc()).unwrap();
    assert!(!staged);
    let saved = saved.unwrap().unwrap();
    assert_eq!(ids(&saved), ["old"]);
    assert!(!saved.response_schema);
    assert!(matches!(
        store::round_snapshot(
            store::Owned {
                directory: &wide,
                object: "00000000-0000-4000-8000-000000000002",
            },
            &utc()
        ),
        Err(store::SnapshotError::OwnerChanged)
    ));
    let partial = [(
        START,
        Some(page(&[("new", 10)], PageLink::Next(PAGE_2.to_string()))),
    )];
    let mut writer = round(&wide, &partial);
    writer.begin_new_round();
    assert!(sync::run(&mut writer, &mut empty(), START.to_string()).is_err());
    drop(writer);
    let visible = store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert_eq!(ids(&visible), ["old"]);
    assert!(!visible.response_schema);
    let ((_, generation), saved, staged) = store::round_snapshot(owned, &utc()).unwrap();
    assert!(staged);
    assert!(generation.needs_repair());
    let mut saved = saved.unwrap().unwrap();
    assert!(saved.events.is_empty());
    assert!(saved.response_schema);
    let state = store::peek_sync(&wide);
    let mut writer = store::StoreRound::new(
        Some(owned),
        (state.calendar.clone(), generation),
        monday(),
        ZONE,
        (refreshed(), DateTime::parse("2028-02-28T07:30:00").unwrap()),
        || DateTime::parse("2028-02-28T07:32:00").ok(),
        (
            |_path: &str| Ok::<_, &'static str>(page(&[], PageLink::Delta(DELTA.to_string()))),
            |_calendar: &Calendar| {
                let mut full_view = empty();
                full_view
                    .apply(vec![Change::Upsert(event("new", 10))])
                    .unwrap();
                Ok::<_, &'static str>(full_view)
            },
        ),
    );
    writer.begin_new_round();
    sync::run(&mut writer, &mut saved, PAGE_2.to_string()).unwrap();
    drop(writer);
    let visible = store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert!(visible.response_schema);
    assert_eq!(ids(&visible), ["new"]);
}

#[test]
#[allow(
    unsafe_code,
    reason = "The fault target includes the current process and thread IDs"
)]
#[allow(
    clippy::too_many_lines,
    reason = "One round exercises each commit boundary"
)]
fn interrupted_generation_writes_leave_the_selected_snapshot_and_cursor_intact() {
    let directory = Directory::new("generation-interrupt");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let mut old = event("old", 9);
    old.attendees.push(calendar::Attendee {
        id: "00000000-0000-4000-8000-000000000003".to_string(),
        name: "Synthetic attendee".to_string(),
        address: "fixture@example.invalid".to_string(),
        response: calendar::Response::Accepted,
    });
    let complete = [(
        START,
        Some(DeltaPage {
            reconcile: false,
            changes: vec![Change::Upsert(old)],
            link: PageLink::Delta(DELTA.to_string()),
        }),
    )];
    sync::run(
        &mut round(&wide, &complete),
        &mut empty(),
        START.to_string(),
    )
    .unwrap();
    let old_invitees = store::read_owned(&wide, OWNER, File::Invitees).unwrap();
    assert!(old_invitees.is_some());

    let partial = [
        (
            START,
            Some(page(&[("one", 10)], PageLink::Next(PAGE_2.to_string()))),
        ),
        (PAGE_2, None),
    ];
    let mut first = round(&wide, &partial);
    first.begin_new_round();
    assert!(sync::run(&mut first, &mut empty(), START.to_string()).is_err());
    drop(first);
    let before = store::peek_sync(&wide).calendar;
    let owned = store::Owned {
        directory: &wide,
        object: OWNER,
    };

    // An exit after the dataset write but before the pointer write.
    let (_, staged, _) = store::round_snapshot(owned, &utc()).unwrap();
    let mut next = staged.unwrap().unwrap();
    next.apply(vec![Change::Upsert(event("two", 11))]).unwrap();
    let mut writer = round(&wide, &[]);
    writer.begin_new_round();
    sync::Round::save(&mut writer, &next).unwrap();
    drop(writer);
    assert_eq!(store::peek_sync(&wide).calendar, before);
    let (_, staged, _) = store::round_snapshot(owned, &utc()).unwrap();
    assert_eq!(ids(&staged.unwrap().unwrap()), ["one"]);

    // A failed pointer write after the final dataset write has the same result.
    // SAFETY: Both functions return the current process or thread identifier.
    let (process, thread) = unsafe {
        (
            windows_sys::Win32::System::Threading::GetCurrentProcessId(),
            windows_sys::Win32::System::Threading::GetCurrentThreadId(),
        )
    };
    let temporary = directory
        .0
        .join(format!("sync.bin.tmp-{process}-{thread}-"));
    std::fs::create_dir(&temporary).unwrap();
    let mut writer = round(&wide, &[]);
    writer.begin_new_round();
    sync::Round::save(&mut writer, &next).unwrap();
    sync::Round::promote(&mut writer, &PageLink::Delta(DELTA.to_string())).unwrap();
    assert!(!writer.stored());
    drop(writer);
    std::fs::remove_dir(&temporary).unwrap();
    assert_eq!(store::peek_sync(&wide).calendar, before);
    let (_, staged, _) = store::round_snapshot(owned, &utc()).unwrap();
    assert_eq!(ids(&staged.unwrap().unwrap()), ["one"]);
    let visible = store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert_eq!(ids(&visible), ["old"]);
    assert_eq!(
        store::read_owned(&wide, OWNER, File::Invitees).unwrap(),
        old_invitees
    );

    // A later process can resume and atomically select the finished generation.
    let last = [(
        PAGE_2,
        Some(page(&[("two", 11)], PageLink::Delta(DELTA.to_string()))),
    )];
    let mut writer = round(&wide, &last);
    writer.begin_new_round();
    let (_, staged, _) = store::round_snapshot(owned, &utc()).unwrap();
    sync::run(
        &mut writer,
        &mut staged.unwrap().unwrap(),
        PAGE_2.to_string(),
    )
    .unwrap();
    drop(writer);
    let visible = store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert_eq!(ids(&visible), ["one", "two"]);
    assert_ne!(
        store::read_owned(&wide, OWNER, File::Invitees).unwrap(),
        old_invitees
    );
    assert_eq!(
        store::peek_sync(&wide).calendar.link,
        Some(PageLink::Delta(DELTA.to_string()))
    );
}

#[test]
#[allow(
    unsafe_code,
    reason = "The fault targets include the current process and thread IDs"
)]
fn failed_generation_write_and_rejected_cursor_keep_the_previous_generation() {
    let directory = Directory::new("generation-restart");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let complete = [(
        START,
        Some(page(&[("old", 9)], PageLink::Delta(DELTA.to_string()))),
    )];
    sync::run(
        &mut round(&wide, &complete),
        &mut empty(),
        START.to_string(),
    )
    .unwrap();
    let partial = [(
        START,
        Some(page(&[("first", 10)], PageLink::Next(PAGE_2.to_string()))),
    )];
    let mut first = round(&wide, &partial);
    first.begin_new_round();
    assert!(sync::run(&mut first, &mut empty(), START.to_string()).is_err());
    drop(first);
    let before = store::peek_sync(&wide).calendar;
    let owned = store::Owned {
        directory: &wide,
        object: OWNER,
    };

    // A rejected continuation starts a fresh round. A crash before its
    // pointer commit must not replace the earlier staged round either.
    let replacement = Calendar {
        events: vec![event("replacement", 11)],
        ..empty()
    };
    let mut restarted = round(&wide, &[]);
    restarted.begin_new_round();
    sync::Round::save(&mut restarted, &replacement).unwrap();
    drop(restarted);
    let (_, staged, _) = store::round_snapshot(owned, &utc()).unwrap();
    assert_eq!(ids(&staged.unwrap().unwrap()), ["first"]);

    // Block every candidate's temporary file, so the dataset write fails.
    // SAFETY: Both functions return the current process or thread identifier.
    let (process, thread) = unsafe {
        (
            windows_sys::Win32::System::Threading::GetCurrentProcessId(),
            windows_sys::Win32::System::Threading::GetCurrentThreadId(),
        )
    };
    let blocked: Vec<_> = [File::Calendar, File::Calendar0, File::Calendar1]
        .iter()
        .map(|file| {
            directory
                .0
                .join(format!("{}.tmp-{process}-{thread}-", file.name()))
        })
        .collect();
    for path in &blocked {
        std::fs::create_dir(path).unwrap();
    }
    let mut restarted = round(&wide, &[]);
    restarted.begin_new_round();
    sync::Round::save(&mut restarted, &replacement).unwrap();
    assert!(!restarted.stored());
    drop(restarted);
    for path in &blocked {
        std::fs::remove_dir(path).unwrap();
    }
    assert_eq!(store::peek_sync(&wide).calendar, before);
    let (_, staged, _) = store::round_snapshot(owned, &utc()).unwrap();
    assert_eq!(ids(&staged.unwrap().unwrap()), ["first"]);
    assert_eq!(
        ids(
            &store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
                .unwrap()
                .unwrap()
        ),
        ["old"]
    );
}

#[test]
fn account_change_removes_all_calendar_generations() {
    let directory = Directory::new("generation-account");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let complete = [(
        START,
        Some(page(&[("old", 9)], PageLink::Delta(DELTA.to_string()))),
    )];
    sync::run(
        &mut round(&wide, &complete),
        &mut empty(),
        START.to_string(),
    )
    .unwrap();
    let partial = [(
        START,
        Some(page(&[("new", 10)], PageLink::Next(PAGE_2.to_string()))),
    )];
    let mut writer = round(&wide, &partial);
    writer.begin_new_round();
    assert!(sync::run(&mut writer, &mut empty(), START.to_string()).is_err());
    drop(writer);
    assert!(directory.has(&File::Calendar0.name()) || directory.has(&File::Calendar1.name()));
    let other = "00000000-0000-4000-8000-000000000002";
    confirm_store(&wide, other).unwrap();
    for file in [
        File::Calendar,
        File::Calendar0,
        File::Calendar1,
        File::Invitees,
        File::Invitees0,
        File::Invitees1,
    ] {
        assert!(!directory.has(&file.name()));
    }
    assert!(
        store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
            .unwrap()
            .is_none()
    );
    assert!(
        store::read_calendar_owned(&wide, other, &utc(), Source::Store)
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_stale_writer_is_rejected_even_when_the_link_is_unchanged() {
    let directory = Directory::new("generation-conflict");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let first = [(
        START,
        Some(page(&[("a", 9)], PageLink::Delta(DELTA.to_string()))),
    )];
    sync::run(&mut round(&wide, &first), &mut empty(), START.to_string()).unwrap();
    let pages = [(
        DELTA,
        Some(page(&[("b", 10)], PageLink::Delta(DELTA.to_string()))),
    )];
    let mut stale = round(&wide, &pages);
    let mut winner = round(&wide, &pages);
    let initial = store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    sync::run(&mut winner, &mut initial.clone(), DELTA.to_string()).unwrap();
    drop(winner);
    assert!(matches!(
        sync::run(&mut stale, &mut initial.clone(), DELTA.to_string()),
        Err(Stop::Io(store::Interrupt::Conflict))
    ));
}

#[test]
fn calendar_retention_removes_all_generations_and_the_selector() {
    let directory = Directory::new("generation-retention");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let complete = [(
        START,
        Some(page(&[("old", 9)], PageLink::Delta(DELTA.to_string()))),
    )];
    sync::run(
        &mut round(&wide, &complete),
        &mut empty(),
        START.to_string(),
    )
    .unwrap();
    let partial = [(
        START,
        Some(page(&[("new", 10)], PageLink::Next(PAGE_2.to_string()))),
    )];
    let mut writer = round(&wide, &partial);
    writer.begin_new_round();
    assert!(sync::run(&mut writer, &mut empty(), START.to_string()).is_err());
    drop(writer);
    assert!(store::store_owned(&wide, OWNER, File::CalendarCategories, b"synthetic").unwrap());
    store::raise_category_wait(&wide, OWNER, refreshed()).unwrap();
    store::update_sync(&wide, |state| {
        state.mark_used("calendar", refreshed());
    })
    .unwrap();
    let later = refreshed().saturating_add(9 * 86_400);
    let state = store::retain(&wide, later, Some(OWNER), None).unwrap();
    assert_eq!(state.calendar, sync::CalendarSync::default());
    assert_eq!(
        store::Generation::read(&state).unwrap(),
        store::Generation::default()
    );
    for file in [
        File::Calendar,
        File::Calendar0,
        File::Calendar1,
        File::CalendarCategories,
        File::CalendarCategoryWait,
    ] {
        assert!(!directory.has(&file.name()));
    }
}

#[test]
fn a_round_stores_nothing_once_another_process_moved_the_position() {
    let directory = Directory::new("conflict");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let pages = [(
        START,
        Some(page(&[("a", 9)], PageLink::Delta(DELTA.to_string()))),
    )];
    let mut stale = round(&wide, &pages);
    // Another instance completes a round after this one read the position.
    let other = [(
        START,
        Some(page(
            &[("z", 7)],
            PageLink::Delta(PAGE_2.replace("skiptoken", "deltatoken")),
        )),
    )];
    let mut winner = round(&wide, &other);
    let mut theirs = empty();
    sync::run(&mut winner, &mut theirs, START.to_string()).unwrap();
    drop(winner);
    let mut ours = empty();
    assert!(matches!(
        sync::run(&mut stale, &mut ours, START.to_string()),
        Err(Stop::Io(store::Interrupt::Conflict))
    ));
    drop(stale);
    let saved = store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
        .unwrap()
        .unwrap();
    assert_eq!(ids(&saved), ["z"]);
    assert_eq!(
        store::peek_sync(&wide).calendar.link,
        Some(PageLink::Delta(PAGE_2.replace("skiptoken", "deltatoken")))
    );
}

/// A confirms a new store and starts a round; B confirms meanwhile, which
/// resets the position to the same default. A's round must store nothing:
/// its events would otherwise sit under B's identity.
#[test]
fn a_round_is_refused_once_another_account_confirmed_the_store() {
    let directory = Directory::new("interleaved");
    let wide = directory.wide();
    let other = "00000000-0000-4000-8000-000000000002";
    assert_eq!(confirm_store(&wide, OWNER).unwrap().0, Identity::First);
    let pages = [(
        START,
        Some(page(&[("a", 9)], PageLink::Delta(DELTA.to_string()))),
    )];
    let mut stale = round(&wide, &pages);
    assert_eq!(confirm_store(&wide, other).unwrap().0, Identity::Changed);
    let mut ours = empty();
    assert!(matches!(
        sync::run(&mut stale, &mut ours, START.to_string()),
        Err(Stop::Io(store::Interrupt::Conflict))
    ));
    drop(stale);
    assert!(!directory.has("calendar.bin"), "nothing stored for B");
    let after = store::peek_sync(&wide);
    assert!(after.owned_by(other));
    assert_eq!(after.calendar, sync::CalendarSync::default());
}

/// Conflict recovery and resumed rounds read stored events only while the
/// store is still their account's.
#[test]
fn stored_events_are_read_only_for_the_owning_account() {
    let directory = Directory::new("owned-read");
    let wide = directory.wide();
    let other = "00000000-0000-4000-8000-000000000002";
    let read = |object| {
        store::read_calendar_owned(&wide, object, &utc(), Source::Store)
            .unwrap()
            .map(|calendar| ids(&calendar).join(","))
    };
    confirm_store(&wide, OWNER).unwrap();
    let mine = [(
        START,
        Some(page(&[("a", 9)], PageLink::Delta(DELTA.to_string()))),
    )];
    sync::run(&mut round(&wide, &mine), &mut empty(), START.to_string()).unwrap();
    assert_eq!(read(OWNER).as_deref(), Some("a"));
    assert_eq!(read(other), None);

    confirm_store(&wide, other).unwrap();
    let theirs = [(
        START,
        Some(page(&[("z", 7)], PageLink::Delta(DELTA.to_string()))),
    )];
    sync::run(
        &mut owned_round(&wide, other, &theirs),
        &mut empty(),
        START.to_string(),
    )
    .unwrap();
    assert_eq!(read(OWNER), None, "never another account's events");
    assert_eq!(read(other).as_deref(), Some("z"));
}

/// Every failure of the account check is its own error, and none of them
/// records the account (the lock timeout is not exercised here: holding the
/// shared mutex for five seconds would stall the other tests).
#[test]
#[allow(
    unsafe_code,
    reason = "The temporary file name holds the process and thread IDs"
)]
fn a_failed_account_check_names_its_cause_and_confirms_nothing() {
    let directory = Directory::new("confirm-errors");
    let wide = directory.wide();
    let position = sync::DatasetSync {
        refreshed: Some(refreshed()),
        next: None,
    };
    assert_eq!(
        store::confirm(&wide, "not an object id", || true),
        Err(store::ConfirmError::Invalid)
    );

    // A dataset that cannot be deleted (here a directory in its place).
    std::fs::create_dir(directory.0.join("people.bin")).unwrap();
    assert!(matches!(
        store::confirm(&wide, OWNER, || true),
        Err(store::ConfirmError::Delete(store::Error::Io(_)))
    ));
    assert_eq!(store::peek_sync(&wide).identity, None);
    assert!(!store::store_dataset(&wide, OWNER, File::Files, b"files", &position).unwrap());
    std::fs::remove_dir(directory.0.join("people.bin")).unwrap();

    // A blocked temporary file prevents the subsequent state write.
    // SAFETY: These calls take no arguments and return the current IDs.
    let (process, thread) = unsafe {
        (
            windows_sys::Win32::System::Threading::GetCurrentProcessId(),
            windows_sys::Win32::System::Threading::GetCurrentThreadId(),
        )
    };
    let temporary = directory
        .0
        .join(format!("sync.bin.tmp-{process}-{thread}-"));
    std::fs::create_dir(&temporary).unwrap();
    assert!(matches!(
        store::confirm(&wide, OWNER, || true),
        Err(store::ConfirmError::Write(store::Error::Io(_)))
    ));
    std::fs::remove_dir(&temporary).unwrap();
    assert_eq!(store::peek_sync(&wide).identity, None);
    assert_eq!(confirm_store(&wide, OWNER).unwrap().0, Identity::First);
}

#[test]
fn without_a_store_a_round_runs_in_memory_and_stores_nothing() {
    let pages = [(
        START,
        Some(page(&[("a", 9)], PageLink::Delta(DELTA.to_string()))),
    )];
    let mut memory = store::StoreRound::new(
        None,
        (sync::CalendarSync::default(), store::Generation::default()),
        monday(),
        ZONE,
        (refreshed(), refreshed()),
        || Some(refreshed()),
        (
            |path: &str| {
                pages
                    .iter()
                    .find(|(candidate, _)| *candidate == path)
                    .and_then(|(_, page)| page.clone())
                    .ok_or("offline")
            },
            |calendar: &Calendar| Ok(calendar.clone()),
        ),
    );
    let mut dataset = empty();
    sync::run(&mut memory, &mut dataset, START.to_string()).unwrap();
    assert!(!memory.stored());
    assert_eq!(memory.completed(), Some(refreshed()));
    assert_eq!(ids(&dataset), ["a"]);
}

#[test]
fn clock_failure_does_not_promote_a_completed_round() {
    let directory = Directory::new("round-clock");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    let mut round = store::StoreRound::new(
        Some(store::Owned {
            directory: &wide,
            object: OWNER,
        }),
        (
            store::peek_sync(&wide).calendar,
            store::Generation::read(&store::peek_sync(&wide)).unwrap(),
        ),
        monday(),
        ZONE,
        (refreshed(), refreshed()),
        || None,
        (
            |_: &str| Ok::<_, &'static str>(page(&[("a", 9)], PageLink::Delta(DELTA.to_string()))),
            |calendar: &Calendar| Ok(calendar.clone()),
        ),
    );
    assert!(matches!(
        sync::run(&mut round, &mut empty(), START.to_string()),
        Err(Stop::Io(store::Interrupt::Clock))
    ));
    drop(round);
    assert_eq!(store::peek_sync(&wide).calendar.synced, None);
    assert_eq!(store::peek_sync(&wide).calendar.link, None);
}

fn utc_now() -> DateTime {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    DateTime::from_seconds(i64::try_from(seconds).unwrap()).unwrap()
}

/// Writes a synthetic file whose last write time is `age` in the past.
fn aged(directory: &Directory, name: &str, age: std::time::Duration) {
    let path = directory.0.join(name);
    std::fs::write(&path, b"synthetic").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - age)
        .unwrap();
}

const HOUR: std::time::Duration = std::time::Duration::from_secs(3600);
const DAY_SECONDS: i64 = 86_400;

#[test]
fn unreadable_calendar_selector_does_not_block_other_retention() {
    let directory = Directory::new("retention-unknown-generation");
    let wide = directory.wide();
    let now = utc_now();
    confirm_store(&wide, OWNER).unwrap();
    for file in [
        File::Calendar,
        File::Calendar0,
        File::Calendar1,
        File::Invitees,
        File::Invitees0,
        File::Invitees1,
        File::People,
    ] {
        assert!(store::store_owned(&wide, OWNER, file, b"synthetic").unwrap());
    }
    let recent = DateTime::from_seconds(now.seconds() - DAY_SECONDS).unwrap();
    store::update_sync(&wide, |state| {
        state.calendar.link = Some(PageLink::Delta(DELTA.to_string()));
        state.used = vec![
            ("calendar".to_string(), recent),
            ("invitees".to_string(), recent),
        ];
        assert!(state.set_section("calgen", vec![99]));
    })
    .unwrap();
    let before = store::peek_sync(&wide);
    assert!(matches!(
        store::round_snapshot(
            store::Owned {
                directory: &wide,
                object: OWNER,
            },
            &utc()
        ),
        Err(store::SnapshotError::Store)
    ));
    for reading in [Some(File::People), Some(File::Files), None] {
        let state = store::retain(&wide, now, Some(OWNER), reading).unwrap();
        assert_eq!(state.calendar, before.calendar);
        assert_eq!(state.last_use("calendar"), Some(recent));
        assert_eq!(state.last_use("invitees"), Some(recent));
        assert_eq!(state.other, before.other);
        for file in [
            File::Calendar,
            File::Calendar0,
            File::Calendar1,
            File::Invitees,
            File::Invitees0,
            File::Invitees1,
        ] {
            assert!(directory.has(&file.name()));
        }
    }
    assert!(store::retain(&wide, now, Some(OWNER), Some(File::Calendar)).is_err());
    assert!(
        store::read_owned(&wide, OWNER, File::People)
            .unwrap()
            .is_some()
    );
    let old = DateTime::from_seconds(now.seconds() - 8 * DAY_SECONDS).unwrap();
    store::update_sync(&wide, |state| {
        state.used = vec![("calendar".to_string(), old), ("invitees".to_string(), old)];
    })
    .unwrap();
    let state = store::retain(&wide, now, Some(OWNER), Some(File::Calendar)).unwrap();
    assert_eq!(state.calendar, sync::CalendarSync::default());
    assert!(!state.other.iter().any(|(name, _)| name == "calgen"));
    for file in [
        File::Calendar,
        File::Calendar0,
        File::Calendar1,
        File::Invitees,
        File::Invitees0,
        File::Invitees1,
    ] {
        assert!(!directory.has(&file.name()));
    }
}

#[test]
fn the_launch_sweep_deletes_datasets_unread_for_seven_days() {
    let directory = Directory::new("retention");
    let wide = directory.wide();
    let now = utc_now();
    confirm_store(&wide, OWNER).unwrap();
    for name in ["calendar.bin", "people.bin", "fixture.bin"] {
        aged(&directory, name, HOUR);
    }
    // files.bin has no use stamp and was last written ten days ago.
    aged(&directory, "files.bin", 240 * HOUR);
    let unread = DateTime::from_seconds(now.seconds() - 8 * DAY_SECONDS).unwrap();
    let recent = DateTime::from_seconds(now.seconds() - DAY_SECONDS).unwrap();
    store::update_sync(&wide, |state| {
        state.used = vec![
            ("calendar".to_string(), unread),
            ("people".to_string(), recent),
        ];
        state.calendar.link = Some(PageLink::Delta(DELTA.to_string()));
        state.calendar.window = Some(monday());
        state.calendar.zone = ZONE.to_string();
        state.other = vec![("people".to_string(), b"offset 100".to_vec())];
    })
    .unwrap();

    let state = store::retain(&wide, now, Some(OWNER), Some(File::People)).unwrap();
    assert!(!directory.has("calendar.bin"), "unread for eight days");
    assert!(
        !directory.has("files.bin"),
        "no stamp, written ten days ago"
    );
    assert!(directory.has("people.bin") && directory.has("fixture.bin"));
    assert_eq!(
        state.calendar,
        sync::CalendarSync::default(),
        "position cleared"
    );
    assert_eq!(state.last_use("calendar"), None);
    assert_eq!(state.last_use("people"), Some(now), "the app is reading it");
    assert!(
        state.last_use("fixture").is_some(),
        "its clock starts at its write"
    );
    assert_eq!(state.other.len(), 1, "People's position is kept");
    assert!(state.owned_by(OWNER));
    assert_eq!(
        store::peek_sync(&wide),
        state,
        "the sweep stored its result"
    );

    // A second launch within the hour changes nothing and writes nothing.
    let bytes = std::fs::read(directory.0.join("sync.bin")).unwrap();
    store::retain(&wide, now, Some(OWNER), Some(File::People)).unwrap();
    assert_eq!(std::fs::read(directory.0.join("sync.bin")).unwrap(), bytes);
}

#[test]
fn a_token_for_another_account_deletes_every_account_dataset_at_launch() {
    let directory = Directory::new("owner");
    let wide = directory.wide();
    let now = utc_now();
    confirm_store(&wide, OWNER).unwrap();
    let throttle = sync::throttle(now, 429, Some("600")).unwrap();
    store::raise_throttle(&wide, throttle).unwrap();
    for name in [
        "calendar.bin",
        "files.bin",
        "people.bin",
        "fixture.bin",
        "calendar-1-a-1-b.bin",
    ] {
        aged(&directory, name, HOUR);
    }
    let other = "00000000-0000-4000-8000-000000000002";
    let state = store::retain(&wide, now, Some(other), Some(File::Calendar)).unwrap();
    for name in [
        "calendar.bin",
        "files.bin",
        "people.bin",
        "calendar-1-a-1-b.bin",
    ] {
        assert!(!directory.has(name), "{name}");
    }
    assert!(
        directory.has("fixture.bin"),
        "synthetic data is not account data"
    );
    assert_eq!(state.identity, None, "the store forgets the old account");
    assert!(
        !state.owned_by(other),
        "nothing is drawn before Graph confirms"
    );
    assert_eq!(
        state.throttle,
        Some(throttle),
        "the throttle protects the client"
    );
    assert!(state.used.iter().all(|(name, _)| name == "fixture"));
    // The same token's own store is left alone.
    aged(&directory, "calendar.bin", HOUR);
    confirm_store(&wide, other).unwrap();
    aged(&directory, "calendar.bin", HOUR);
    store::retain(&wide, now, Some(other), Some(File::Calendar)).unwrap();
    assert!(directory.has("calendar.bin"));
}

#[test]
#[cfg(feature = "files")]
fn partial_account_update_preserves_fresh_profile_and_respects_ownership() {
    let directory = Directory::new("profile-merge");
    let wide = directory.wide();
    let tenant = "00000000-0000-4000-8000-000000000003";
    store::confirm(&wide, OWNER, || true).unwrap();
    let profile = companion::graph::CachedAccount {
        object: OWNER.into(),
        tenant: tenant.into(),
        address: Some("first@example.invalid".into()),
        principal: Some("login@example.invalid".into()),
        mail: Some("first@example.invalid".into()),
        display_name: Some("Example User".into()),
        fetched: 100,
    };
    assert!(store::store_owned(&wide, OWNER, File::Profile, &profile.encode()).unwrap());
    let mut partial = profile.clone();
    partial.display_name = None;
    partial.principal = None;
    partial.mail = None;
    partial.fetched = 101;
    assert!(store::store_account_if_stale(&wide, &partial, 101, 100).unwrap());
    let saved = store::read_owned(&wide, OWNER, File::Profile)
        .unwrap()
        .unwrap();
    assert_eq!(
        companion::graph::CachedAccount::decode(&saved),
        Some(profile)
    );
    let other = "00000000-0000-4000-8000-000000000002";
    store::confirm(&wide, other, || true).unwrap();
    assert!(!store::store_account_if_stale(&wide, &partial, 101, 100).unwrap());
}

#[test]
fn a_confirmed_account_change_deletes_every_account_dataset() {
    let directory = Directory::new("change");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    for name in ["calendar.bin", "files.bin", "people.bin", "fixture.bin"] {
        aged(&directory, name, HOUR);
    }
    store::update_sync(&wide, |state| {
        state.used = vec![("files".to_string(), utc_now())];
        state.other = vec![("files".to_string(), Vec::new())];
    })
    .unwrap();
    let other = "00000000-0000-4000-8000-000000000002";
    assert_eq!(confirm_store(&wide, other).unwrap().0, Identity::Changed);
    for name in ["calendar.bin", "files.bin", "people.bin"] {
        assert!(!directory.has(name), "{name}");
    }
    assert!(directory.has("fixture.bin"));
    let state = store::peek_sync(&wide);
    assert!(state.used.is_empty() && state.other.is_empty());
}

#[test]
fn leftover_temporary_files_older_than_an_hour_are_deleted() {
    let directory = Directory::new("temporary");
    let wide = directory.wide();
    aged(&directory, "calendar.bin.tmp-100-200-", 2 * HOUR);
    aged(&directory, "favorites.bin.tmp-100-200-", 2 * HOUR);
    aged(
        &directory,
        "sync.bin.tmp-100-200-",
        std::time::Duration::from_secs(60),
    );
    aged(&directory, "notes.bin.tmp-100-200-", 2 * HOUR);
    store::retain(&wide, utc_now(), None, None).unwrap();
    assert!(!directory.has("calendar.bin.tmp-100-200-"));
    assert!(
        !directory.has("favorites.bin.tmp-100-200-"),
        "favorites use the shared writer"
    );
    assert!(
        directory.has("sync.bin.tmp-100-200-"),
        "may belong to a live writer"
    );
    assert!(directory.has("notes.bin.tmp-100-200-"), "not a store file");
}

#[test]
fn an_undecodable_sync_file_is_deleted_as_the_migration() {
    let directory = Directory::new("migration");
    let wide = directory.wide();
    // Valid DPAPI, but not the binary sync format (as a version-1 JSON file).
    let agenda = companion::calendar::parse(
        br#"{"value":[]}"#,
        &wall(),
        companion::calendar::Source::Graph,
    )
    .unwrap();
    store::write_calendar(&wide, File::Sync, &agenda, refreshed()).unwrap();
    assert!(directory.has("sync.bin"));
    assert_eq!(store::peek_sync(&wide), sync::SyncState::default());
    store::retain(&wide, utc_now(), Some(OWNER), None).unwrap();
    assert!(!directory.has("sync.bin"), "deleted under the lock");
    confirm_store(&wide, OWNER).unwrap();
    assert!(store::peek_sync(&wide).owned_by(OWNER));
}

#[test]
fn a_damaged_current_sync_file_is_not_deleted_by_a_store_update() {
    let directory = Directory::new("damaged-current-sync");
    let wide = directory.wide();
    store::confirm(&wide, OWNER, || true).unwrap();
    assert!(store::store_owned(&wide, OWNER, File::Sync, &sync::MAGIC).unwrap());

    assert!(store::peek_sync_checked(&wide).is_err());
    assert!(store::retain(&wide, utc_now(), Some(OWNER), None).is_err());
    assert!(store::confirm(&wide, OWNER, || true).is_err());
    assert!(directory.has("sync.bin"));
}

#[test]
#[allow(
    unsafe_code,
    reason = "The temporary file name holds the process and thread IDs"
)]
fn a_failed_invitee_write_leaves_no_stale_meetings() {
    let directory = Directory::new("invitees");
    let wide = directory.wide();
    confirm_store(&wide, OWNER).unwrap();
    assert!(store::store_owned(&wide, OWNER, File::Invitees, b"stale meetings").unwrap());
    // Block the invitee record's temporary file (a directory of that name),
    // so its write fails while the calendar page itself is stored.
    // SAFETY: These calls take no arguments and return the current IDs.
    let (process, thread) = unsafe {
        (
            windows_sys::Win32::System::Threading::GetCurrentProcessId(),
            windows_sys::Win32::System::Threading::GetCurrentThreadId(),
        )
    };
    let blocked: Vec<_> = [File::Invitees, File::Invitees0, File::Invitees1]
        .iter()
        .map(|file| {
            directory.0.join(format!(
                "{}{}{process}-{thread}-",
                file.name(),
                companion::cache::temporary_marker()
            ))
        })
        .collect();
    for path in &blocked {
        std::fs::create_dir(path).unwrap();
    }
    let pages = [(
        START,
        Some(page(&[("a", 9)], PageLink::Delta(DELTA.to_string()))),
    )];
    let mut dataset = empty();
    let mut stored = round(&wide, &pages);
    sync::run(&mut stored, &mut dataset, START.to_string()).unwrap();
    drop(stored);
    for path in &blocked {
        std::fs::remove_dir(path).unwrap();
    }
    assert!(
        store::read_calendar_owned(&wide, OWNER, &utc(), Source::Store)
            .unwrap()
            .is_some()
    );
    assert_eq!(
        store::read_owned(&wide, OWNER, File::Invitees).unwrap(),
        None,
        "the previous meetings are not left behind"
    );
}
