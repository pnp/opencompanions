#[cfg(any(test, debug_assertions))]
use super::Activity;
#[cfg(all(
    not(any(feature = "tester-token", feature = "broker-auth")),
    any(test, debug_assertions)
))]
use super::FIXTURE;
use super::{
    Ago, Error, FILES_TTL_SECONDS, File, Live, SUGGESTED, State, StoreFile, StoredPeople, String,
    Vec, cache, files, graph, time, token,
};

/// Selects live or fixture mode. Live mode runs the retention sweep for the
/// token's account and reads `files.bin` only when the store belongs to it;
/// stored rows offer no actions until a refresh confirms the account, unless
/// the stored feed is fresh for the same account (as Calendar does).
pub(super) fn open_store() -> Result<(Option<Live>, Vec<File>, State), Error> {
    let Ok((source, object, claims)) = token::identity(graph::resource(), &graph::FILES_SCOPES)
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
        {
            let files = companion::files::parse_search(FIXTURE)
                .map_err(|_| Error::Data)?
                .files;
            return Ok((None, files, State::Sample { shown: 0 }));
        }
    };
    Ok(load_store(source, object, claims))
}

pub(super) fn load_store(
    source: token::Source,
    object: String,
    claims: Option<companion::token::Claims>,
) -> (Option<Live>, Vec<File>, State) {
    let directory = cache::default_directory().ok();
    let claims = super::super::net::display_claims(claims);
    let now = time::utc_now().ok();
    let state = cache::startup_state(directory.as_deref(), &object, StoreFile::Files, now);
    let unavailable = state.is_err();
    let position = state
        .ok()
        .flatten()
        .map(|state| state.dataset(StoreFile::Files.key()));
    let stored_feed = match (&position, directory.as_deref()) {
        (Some(_), Some(directory)) => cache::read_files_dataset(directory, &object),
        _ => Ok(None),
    };
    let unavailable = unavailable || stored_feed.is_err();
    let cached = stored_feed.ok().flatten();
    let usable = cached.is_some();
    let feed = cached.unwrap_or_default();
    let (suggestions, known) = directory
        .as_deref()
        .filter(|_| position.is_some())
        .map_or_else(
            || (Vec::new(), Vec::new()),
            |directory| stored_people(directory, &object),
        );
    let files = feed.files;
    let owned = position.is_some();
    let fresh = usable
        && position
            .as_ref()
            .zip(now)
            .is_some_and(|(position, now)| position.fresh(now, FILES_TTL_SECONDS));
    let refreshed = usable
        .then(|| position.as_ref().and_then(|position| position.refreshed))
        .flatten();
    let shown = files.len();
    let status = match (usable, fresh) {
        (false, _) if unavailable => State::CacheUnavailable,
        (false, _) => State::Loading,
        (true, true) => State::Ready {
            shown,
            partial: feed.partial,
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
        // Only a store that belongs to the token's account was read.
        owner: if owned { object } else { String::new() },
        // An absent or unreadable dataset cannot use a fresh sync stamp.
        due: !fresh,
        refreshed,
        cached: usable,
        cache_unsaved: false,
        refreshing: false,
        confirmed: fresh,
        unconfirmed: false,
        feed_partial: feed.partial,
        address: None,
        server: Vec::new(),
        server_generation: None,
        server_partial: false,
        server_next: 0,
        suggestions,
        known,
        claims,
    };
    (Some(live), files, status)
}

pub(super) fn stored_people(directory: &[u16], object: &str) -> StoredPeople {
    suggestions(|file| cache::read_owned(directory, object, file).ok().flatten())
}

/// The first top people in People's store (Graph's ranking, never
/// re-sorted) with a plain address, and their stored photos. Also every
/// stored person with a plain address, in the stored order: the person
/// search's local tier. Read-only: Files never writes People's datasets.
pub(super) fn suggestions(read: impl Fn(StoreFile) -> Option<Vec<u8>>) -> StoredPeople {
    let people = read(StoreFile::People)
        .and_then(|bytes| companion::people::decode_top_people(&bytes))
        .unwrap_or_default();
    let photos = read(StoreFile::Photos)
        .and_then(|bytes| companion::photos::decode(&bytes))
        .unwrap_or_default();
    let photo_of = |person: &companion::people::Person| {
        photos
            .iter()
            .find(|photo| photo.id == person.id)
            .and_then(|photo| photo.bytes.clone())
    };
    let mut chosen: Vec<(companion::people::Person, Option<Vec<u8>>)> = Vec::new();
    let people: Vec<companion::people::Person> = people
        .into_iter()
        .filter(|person| files::kql_address(&person.email) && !person.name.trim().is_empty())
        .collect();
    for person in &people {
        if chosen.len() == SUGGESTED {
            break;
        }
        if chosen
            .iter()
            .all(|(known, _)| !known.email.eq_ignore_ascii_case(&person.email))
        {
            let photo = photo_of(person);
            chosen.push((person.clone(), photo));
        }
    }
    (chosen, people)
}

/// The details view's breadcrumb: the location, then the folders.
pub(super) fn crumbs(file: &File) -> String {
    let mut crumbs = String::new();
    if let Some(location) = file.location() {
        crumbs.push_str(location);
    }
    let folders = file.folders();
    if !folders.is_empty() {
        if !crumbs.is_empty() {
            crumbs.push_str(companion::files::SEPARATOR);
        }
        crumbs.push_str(&companion::text::join(&folders, " \u{203a} "));
    }
    crumbs
}

/// Fixture mode's person filter: the synthetic people match by name (live
/// mode asks Graph by address).
#[cfg(any(test, debug_assertions))]
pub(super) fn sample_match(file: &File, name: &str, activity: Option<Activity>) -> bool {
    let modified = file.modifier.as_deref() == Some(name);
    let created = file.creator.as_deref() == Some(name);
    match activity {
        None => modified || created,
        Some(Activity::Created) => created,
        Some(Activity::Edited) => modified,
        Some(Activity::Shared) => false,
    }
}

/// Synthetic people for fixture mode, named as in the demo feed: the first
/// `count` (the two suggested chips, or everyone for the person search).
/// They need no address: fixture mode matches them by name.
#[cfg(any(test, debug_assertions))]
pub(super) fn sample_people(count: usize) -> Vec<(companion::people::Person, Option<Vec<u8>>)> {
    [
        ("sample-avery", "Avery Fernsby", "Avery", "Fernsby"),
        ("sample-briar", "Briar Quillon", "Briar", "Quillon"),
        ("sample-cedar", "Cedar Ollowell", "Cedar", "Ollowell"),
        ("sample-dune", "Dune Marrick", "Dune", "Marrick"),
        ("sample-ember", "Ember Taliore", "Ember", "Taliore"),
    ]
    .into_iter()
    .take(count)
    .map(|(id, name, given, surname)| {
        let person = companion::people::Person {
            id: String::from(id),
            name: String::from(name),
            given: String::from(given),
            surname: String::from(surname),
            ..companion::people::Person::default()
        };
        (person, None)
    })
    .collect()
}

/// A UTC time as local clock text ("14:05").
pub(super) fn clock_time(value: Option<companion::calendar::DateTime>) -> Option<String> {
    value
        .and_then(time::to_local)
        .and_then(|local| time::time(local).ok())
}

/// A UTC time as relative text by docs/visual-spec.md "Relative-time
/// rules": "just now", "5 minutes ago", "3 h ago", "yesterday", a weekday,
/// the month and day, or a short date with the year.
pub(super) fn when(value: Option<companion::calendar::DateTime>) -> Option<String> {
    let then = value?;
    let now = time::utc_now().ok()?;
    let local = time::to_local(then)?.date;
    let today = time::to_local(now)?.date;
    let count = |value: i64, unit: &str| {
        let mut text = String::new();
        companion::text::push_decimal(&mut text, usize::try_from(value).unwrap_or(0), 1);
        text.push_str(unit);
        text
    };
    Some(
        match files::ago(
            then.seconds(),
            now.seconds(),
            local.days(),
            today.days(),
            local.year == today.year,
        )? {
            Ago::JustNow => String::from("just now"),
            Ago::Minutes(1) => String::from("1 minute ago"),
            Ago::Minutes(minutes) => count(minutes, " minutes ago"),
            Ago::Hours(hours) => count(hours, " h ago"),
            Ago::Yesterday => String::from("yesterday"),
            Ago::Weekday => time::full_weekday(local).ok()?,
            Ago::ThisYear => time::month_day(local).ok()?,
            Ago::Older => time::short_date(local).ok()?,
        },
    )
}
