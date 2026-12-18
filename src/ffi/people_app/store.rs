//! People owned store reads and existing fixture data.

use super::{
    Cause, DateTime, Error, Favorites, Live, Meeting, Opened, Person, State, StoreFile, Stored,
    String, Vec, cache, decode_meetings, decode_saved, graph, people, photo_store, read_account,
    time, token,
};
#[cfg(all(
    not(any(feature = "tester-token", feature = "broker-auth")),
    any(test, debug_assertions)
))]
use super::{DEMO_FAVORITES, MEETING, PEOPLE};
#[cfg(any(test, debug_assertions))]
use super::{Presence, Schedule, Slot, Status, WorkingHours};

pub(super) fn refresh_due(refreshed: Option<DateTime>, incomplete: bool, ttl: i64) -> bool {
    incomplete || !super::app::refresh_fresh(refreshed, ttl)
}

#[cfg(all(
    not(any(feature = "tester-token", feature = "broker-auth")),
    any(test, debug_assertions)
))]
pub(super) fn sample_store() -> Result<Opened, Error> {
    let people = companion::people::parse_people(PEOPLE).map_err(|_| Error::Data)?;
    let invitees = companion::people::parse_invitees(MEETING).map_err(|_| Error::Data)?;
    let mut favorites = Favorites::default();
    for id in DEMO_FAVORITES {
        if people.iter().any(|person| person.id == id) {
            favorites.add(id).map_err(|_| Error::Data)?;
        }
    }
    // The sample meeting's first invitee organizes it.
    let now = time::utc_now().map_err(|_| Error::Data)?.seconds();
    let meeting = Meeting {
        start: now - 1800,
        end: now + 1800,
        subject: String::from("Garden planning"),
        organizer: invitees
            .first()
            .map(|person| person.id.clone())
            .unwrap_or_default(),
        invitees,
        ..Meeting::default()
    };
    Ok(Opened {
        live: None,
        people,
        meeting: Some(meeting),
        favorites,
        saved: Vec::new(),
        state: State::Sample { shown: 0 },
        claims: None,
    })
}

/// Selects live or fixture mode. Live mode runs the retention sweep for the
/// token's account and reads `people.bin` and `favorites.bin` only when the
/// store belongs to it. The meeting comes from Calendar's `invitees.bin`;
/// live mode never shows the synthetic meeting.
pub(super) fn open_store() -> Result<Opened, Error> {
    let Ok((source, object, claims)) = token::identity(graph::resource(), &graph::PEOPLE_SCOPES)
    else {
        // Release and tester builds have no samples: the signed-out screen replaces
        // the view (signed_out.rs).
        #[cfg(any(
            feature = "tester-token",
            feature = "broker-auth",
            not(any(test, debug_assertions))
        ))]
        return Err(Error::Data);
        #[cfg(all(
            not(any(feature = "tester-token", feature = "broker-auth")),
            any(test, debug_assertions)
        ))]
        return sample_store();
    };
    load_store(source, object, claims)
}

pub(super) fn load_store(
    source: token::Source,
    object: String,
    claims: Option<companion::token::Claims>,
) -> Result<Opened, Error> {
    let directory = cache::default_directory().ok();
    let claims = super::net::display_claims(claims);
    let now = time::utc_now().ok();
    let cache_ttl = super::app::people_cache_ttl().map_err(|()| Error::Settings)?;
    let state = cache::startup_state(directory.as_deref(), &object, StoreFile::People, now);
    let unavailable = state.is_err();
    let position = state
        .ok()
        .flatten()
        .map(|state| state.dataset(StoreFile::People.key()));
    let Stored {
        people,
        people_cached,
        cache_error,
        favorites,
        saved,
        mut photos,
        meeting,
    } = read_account(directory.as_deref().filter(|_| position.is_some()), &object);
    if let Some(now) = now {
        photo_store::prune(&mut photos, now.seconds(), cache_ttl);
    }
    let fresh = people_cached
        && position
            .as_ref()
            .zip(now)
            .is_some_and(|(position, now)| position.fresh(now, cache_ttl));
    let refreshed = people_cached
        .then(|| position.as_ref().and_then(|position| position.refreshed))
        .flatten();
    let favorites_ready = if directory.is_none() {
        true
    } else {
        position.is_some() && read_saved(directory.as_deref(), &object).is_ok()
    };
    let incomplete = position
        .as_ref()
        .is_some_and(|position| position.next.is_some());
    let state = match (people_cached, fresh) {
        (false, _) if cache_error || unavailable => State::CacheUnavailable,
        (false, _) => State::Loading,
        (true, true) => State::Ready {
            shown: 0,
            partial: false,
        },
        (true, false) => State::Refreshing {
            updated: refreshed
                .and_then(time::to_local)
                .and_then(|value| time::fetched(value).ok())
                .unwrap_or_default(),
        },
    };
    let live = Live {
        _source: source,
        directory,
        object,
        due: !fresh,
        refreshed,
        cached: people_cached,
        incomplete,
        cache_ttl,
        loading: false,
        server: Vec::new(),
        server_generation: None,
        server_partial: None,
        photos,
        enriching: false,
        enriched_at: None,
        group_profile: None,
        group_presence: false,
        group_photos: Vec::new(),
        enriched: false,
        enrich_running: 0,
        enrich_failed: false,
        profiled: Vec::new(),
        profiles_in_flight: Vec::new(),
        me_asked: false,
        me_in_flight: false,
        favorites_ready,
        confirmed: false,
        check: None,
    };
    Ok(Opened {
        live: Some(live),
        people,
        meeting,
        favorites,
        saved,
        state,
        claims,
    })
}

#[cfg(test)]
pub(in super::super) fn cached_start_for_test(object: &str) -> (State, bool, usize) {
    let opened = load_store(token::source().unwrap(), String::from(object), None).unwrap();
    (opened.state, opened.live.unwrap().due, opened.people.len())
}

pub(super) fn read_saved(
    directory: Option<&[u16]>,
    object: &str,
) -> Result<(Favorites, Vec<Person>), ()> {
    let Some(directory) = directory else {
        return Ok((Favorites::default(), Vec::new()));
    };
    match cache::read_owned(directory, object, StoreFile::Favorites).map_err(|_| ())? {
        Some(bytes) => decode_saved(&bytes).ok_or(()),
        None => Ok((Favorites::default(), Vec::new())),
    }
}

/// The meeting in progress, from the small
/// `invitees.bin` record Calendar writes beside `calendar.bin` (read only;
/// no request). `None` when Calendar has stored nothing for this account.
pub(super) fn current_meeting(stored: &[u8]) -> Option<Meeting> {
    let now = time::utc_now().ok()?;
    let meetings = decode_meetings(stored)?;
    people::invited(&meetings, now.seconds()).cloned()
}

/// Sample presence for the demo people (fixture mode only), so the badges
/// can be seen without an account.
#[cfg(any(test, debug_assertions))]
pub(super) fn sample_presence(people: &[Person]) -> Vec<(String, Presence)> {
    const STATES: [Presence; 6] = [
        Presence::Available,
        Presence::Busy,
        Presence::Away,
        Presence::Offline,
        Presence::OutOfOffice,
        Presence::DoNotDisturb,
    ];
    people
        .iter()
        .zip(STATES.iter().cycle())
        .map(|(person, state)| (person.id.clone(), *state))
        .collect()
}

/// Sample schedules (fixture mode only), relative to `now`: free until a
/// meeting in two hours, in a meeting now, or out of office for days; with
/// work hours in a few Windows time zones.
#[cfg(any(test, debug_assertions))]
pub(super) fn sample_schedules(people: &[Person], now: i64) -> Vec<Schedule> {
    let hour = 3600;
    let zones = [
        "W. Europe Standard Time",
        "Pacific Standard Time",
        "India Standard Time",
    ];
    people
        .iter()
        .enumerate()
        .map(|(index, person)| {
            let slot = match index % 6 {
                0 => Some((Status::Busy, now + 2 * hour, now + 3 * hour)),
                1 => Some((Status::Busy, now - hour / 2, now + hour / 2)),
                4 => Some((Status::OutOfOffice, now - 24 * hour, now + 72 * hour)),
                _ => None,
            };
            Schedule {
                address: person.email.to_ascii_lowercase(),
                slots: slot
                    .map(|(status, start, end)| Slot { status, start, end })
                    .into_iter()
                    .collect(),
                hours: Some(WorkingHours {
                    days: 0b0011_1110,
                    start: 9 * 60,
                    end: 17 * 60,
                    zone: String::from(zones[index % zones.len()]),
                }),
            }
        })
        .collect()
}

/// A UTC time as local clock text ("14:05").
pub(super) fn clock_time(value: Option<DateTime>) -> Option<String> {
    value
        .and_then(time::to_local)
        .and_then(|local| time::time(local).ok())
}

/// The state after a failed request; a shared wait says until when.
pub(super) fn failure_state(cause: Cause, kept: bool) -> State {
    let when = match cause {
        Cause::Deferred(utc) => clock_time(Some(utc)),
        _ => None,
    };
    State::after(graph::failure(cause), kept, when)
}

/// "9 hours", "1 hour", "5 hours 30 minutes".
pub(super) fn duration_text(minutes: i64) -> String {
    let (hours, rest) = (minutes / 60, minutes % 60);
    let mut text = String::new();
    if hours > 0 {
        companion::text::push_decimal(&mut text, usize::try_from(hours).unwrap_or(0), 1);
        text.push_str(if hours == 1 { " hour" } else { " hours" });
    }
    if rest > 0 {
        if !text.is_empty() {
            text.push(' ');
        }
        companion::text::push_decimal(&mut text, usize::try_from(rest).unwrap_or(0), 1);
        text.push_str(" minutes");
    }
    text
}

#[cfg(test)]
mod refresh_tests {
    use super::{DateTime, refresh_due, time};

    #[test]
    fn a_longer_preference_avoids_refresh_but_never_skips_an_incomplete_preload() {
        let refreshed = DateTime::from_seconds(time::utc_now().unwrap().seconds() - 30 * 60 * 60);
        assert!(refresh_due(refreshed, false, 24 * 60 * 60));
        assert!(!refresh_due(refreshed, false, 48 * 60 * 60));
        assert!(refresh_due(refreshed, true, 48 * 60 * 60));
        assert!(refresh_due(None, false, 48 * 60 * 60));
    }
}
