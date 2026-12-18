use companion::cache::{self, Error, File};
use companion::calendar::{self, Date, DateTime, Source};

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

fn sample() -> (calendar::Calendar, DateTime) {
    let today = Date::new(2028, 2, 28).unwrap();
    let fixture = calendar::prepare_fixture(
        include_str!(r"..\fixtures\calendar\agenda.json"),
        today,
        ZONE,
    )
    .unwrap();
    let calendar = calendar::parse(fixture.as_bytes(), &wall(), Source::Graph).unwrap();
    let refreshed = DateTime {
        date: today,
        hour: 8,
        minute: 30,
        second: 0,
    };
    (calendar, refreshed)
}

#[test]
fn first_frame_drops_every_link_and_retains_displayed_fields() {
    let (calendar, refreshed) = sample();
    let bytes = cache::encode(&calendar, refreshed).unwrap();
    let restored = cache::decode(&bytes, &utc(), Source::Cache).unwrap();
    assert_eq!(restored.cached_at, Some(refreshed));
    assert_eq!(restored.first_page_only, calendar.first_page_only);
    assert_eq!(restored.events.len(), calendar.events.len());
    for (fresh, stale) in calendar.events.iter().zip(restored.events.iter()) {
        assert_eq!(stale.subject, fresh.subject);
        assert_eq!(stale.location, fresh.location);
        assert_eq!((stale.start, stale.end), (fresh.start, fresh.end));
        assert_eq!(
            (stale.all_day, stale.cancelled),
            (fresh.all_day, fresh.cancelled)
        );
        assert_eq!(stale.availability, fresh.availability);
        assert!(stale.join.is_none());
        assert!(stale.outlook.is_none());
    }
}

#[test]
fn cache_uses_the_graph_format_and_the_same_reader() {
    let (calendar, refreshed) = sample();
    let bytes = cache::encode(&calendar, refreshed).unwrap();
    // The cache is a Graph-shaped document: the Graph parser reads its events.
    let as_graph = calendar::parse(&bytes, &utc(), Source::Graph).unwrap();
    assert_eq!(as_graph.events.len(), calendar.events.len());
    assert_eq!(
        as_graph.cached_at, None,
        "only the cache source reads cachedAt"
    );
    // A Graph response is not a cache: it has no refresh time.
    let fixture = calendar::prepare_fixture(
        include_str!(r"..\fixtures\calendar\agenda.json"),
        refreshed.date,
        ZONE,
    )
    .unwrap();
    assert_eq!(
        cache::decode(fixture.as_bytes(), &utc(), Source::Cache),
        Err(Error::Invalid)
    );
    // A store written before the move to UTC (local times) is not shown.
    assert_eq!(
        cache::decode(&bytes, &wall(), Source::Cache),
        Err(Error::Invalid)
    );
    // Only the cache sources read the store.
    assert_eq!(
        cache::decode(&bytes, &utc(), Source::Graph),
        Err(Error::Invalid)
    );
    // The confirmed refresh keeps the links, checked again.
    let stored = cache::decode(&bytes, &utc(), Source::Store).unwrap();
    for (fresh, stale) in calendar.events.iter().zip(stored.events.iter()) {
        assert_eq!(stale.join, fresh.join);
        assert_eq!(stale.outlook, fresh.outlook);
    }
}

#[test]
fn cache_rejects_truncation_trailing_data_and_invalid_fields() {
    let (calendar, refreshed) = sample();
    let bytes = cache::encode(&calendar, refreshed).unwrap();
    for end in 0..bytes.len() {
        assert!(
            cache::decode(&bytes[..end], &utc(), Source::Cache).is_err(),
            "prefix {end}"
        );
    }
    let mut trailing = bytes.clone();
    trailing.push(b'x');
    assert_eq!(
        cache::decode(&trailing, &utc(), Source::Cache),
        Err(Error::Invalid)
    );
    let text = String::from_utf8(bytes).unwrap();
    let bad_boolean = text.replacen("\"isAllDay\":false", "\"isAllDay\":0", 1);
    assert_eq!(
        cache::decode(bad_boolean.as_bytes(), &utc(), Source::Cache),
        Err(Error::Invalid)
    );
    let duplicate = text.replacen("\"subject\":", "\"subject\":\"x\",\"subject\":", 1);
    assert_eq!(
        cache::decode(duplicate.as_bytes(), &utc(), Source::Cache),
        Err(Error::Invalid)
    );
}

#[test]
fn cached_controls_and_bidirectional_overrides_stay_inert() {
    let (mut calendar, refreshed) = sample();
    for character in [
        '\0', '\n', '\u{061c}', '\u{200b}', '\u{200c}', '\u{200d}', '\u{200e}', '\u{200f}',
        '\u{202a}', '\u{202e}', '\u{2066}', '\u{2069}', '\u{feff}',
    ] {
        calendar.events[0].subject = format!("before{character}after");
        let bytes = cache::encode(&calendar, refreshed).unwrap();
        let restored = cache::decode(&bytes, &utc(), Source::Cache);
        if character == '\0' {
            // JSON can encode NUL, but the reader never accepts it.
            assert_eq!(restored, Err(Error::Invalid));
        } else {
            let expected = if character == '\n' {
                "before after"
            } else {
                "before\u{fffd}after"
            };
            assert_eq!(restored.unwrap().events[0].subject, expected);
        }
    }
}

#[test]
fn store_names_are_fixed_and_only_phase_3_files_are_legacy() {
    assert_eq!(File::Sync.name(), "sync.bin");
    assert_eq!(File::Calendar.name(), "calendar.bin");
    assert_eq!(File::Fixture.name(), "fixture.bin");
    assert_eq!(File::Files.name(), "files.bin");
    assert_eq!(File::People.name(), "people.bin");
    assert!(
        !File::ACCOUNT.contains(&File::Fixture),
        "the fixture is not account data"
    );
    assert!(File::DATASETS.iter().all(|file| *file != File::Sync));
    for temporary in [
        "calendar.bin.tmp-1200-3400-",
        "sync.bin.tmp-1-2-",
        "people.bin.tmp-7",
    ] {
        assert!(cache::is_temporary(temporary), "{temporary}");
    }
    for other in [
        "calendar.bin.tmp-",
        "calendar.bin.tmp-1a",
        "notes.bin.tmp-1-2-",
        "calendar.bin",
        "calendar.bin.tmp-1-2-.exe",
        "xcalendar.bin.tmp-1",
    ] {
        assert!(!cache::is_temporary(other), "{other}");
    }
    assert_eq!(cache::legacy_pattern(), "calendar-*.bin");
    for legacy in [
        "calendar-7-fixture-8-calendar.bin",
        "calendar-36-00000000-0000-4000-8000-000000000000-36-00000000-0000-4000-8000-000000000001.bin",
        "calendar-1-a-1-b.bin",
    ] {
        assert!(cache::is_legacy(legacy), "{legacy}");
    }
    for other in [
        "calendar.bin",
        "sync.bin",
        "calendar-notes.bin",
        "calendar-7-fixture-8-calendar.bin.tmp-1-2-",
        "calendar-7-fixture-8-calendar.txt",
        "calendar-7-fixture-9-calendar.bin",
        "calendar-7-fixture-8-calendar-extra.bin",
        "calendar-0--1-a.bin",
        "calendar-+1-a-1-b.bin",
        "calendar-1-a-1-b.bin.bin",
        "calendar-1-.-1-b.bin",
        "calendar-1-\u{e9}-1-b.bin",
        "Calendar-1-a-1-b.bin",
    ] {
        assert!(!cache::is_legacy(other), "{other}");
    }
}
