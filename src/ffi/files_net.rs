//! Files' network jobs, run on worker threads (`worker::start`): the feed
//! (stored in `files.bin` after the account is confirmed),
//! a typed or "My activity" server search, and the person filter's people
//! search (first pages, in memory only). Results return to the UI thread
//! owned by `FILES_MESSAGE`.

use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};

use companion::cache::File as StoreFile;
use companion::files::{self, Activity, Chip, File};
use companion::graph::{self, Cause};
use companion::people::{self, Person};
use companion::sync::{DatasetSync, Identity};

use super::net::Session;
use super::{cache, time, worker};

/// Posted with a boxed [`Outcome`] in `lparam`.
pub(super) const FILES_MESSAGE: u32 = 0x8020;

/// A completed feed refresh, or only this session's account check.
pub(super) struct Loaded {
    pub fetched: Option<companion::calendar::DateTime>,
    /// The feed (`None`: only the account was checked, or the check of the
    /// store's account failed).
    pub files: Option<files::Feed>,
    /// The user's address, for "My activity" (memory only).
    pub address: Option<String>,
    /// The object ID Graph confirmed; the view compares it with the
    /// account its rows were read for.
    pub object: String,
    /// The store's account check succeeded (or there is no store). When it
    /// failed (mutex, delete or write), no feed was fetched or stored and
    /// stored rows must keep their actions off (decisions log 2026-11-10).
    pub confirmed: bool,
    /// Whether the feed is stored in `files.bin`.
    pub stored: bool,
    /// The store belonged to another account and was cleared.
    pub changed: bool,
}

/// One server search page.
pub(super) struct Found {
    pub files: Vec<File>,
    pub partial: bool,
    pub hit_count: usize,
    pub address: Option<String>,
    pub correction: Option<String>,
}

pub(super) enum Outcome {
    Feed(Result<Loaded, Cause>),
    Search(u32, Result<Found, Cause>),
    SearchPage(u32, usize, Result<Found, Cause>),
    /// A person search's first page for the person filter (memory only).
    People(u32, Result<Vec<Person>, Cause>),
    /// The signed-in user's photo (`None`: Graph has none), memory only.
    Photo(Result<Option<Vec<u8>>, Cause>),
    PausedFeed(Option<Loaded>),
    FeedStopped(Loaded, Cause),
    PausedSearch(u32, usize),
    PausedPeople(u32),
    PausedPhoto,
}

enum WorkError {
    Cause(Cause),
    Paused,
}

impl From<Cause> for WorkError {
    fn from(cause: Cause) -> Self {
        Self::Cause(cause)
    }
}

fn request<T>(window: usize, send: impl FnOnce() -> Result<T, Cause>) -> Result<T, WorkError> {
    super::app::visible_request(window, send)
        .ok_or(WorkError::Paused)?
        .map_err(WorkError::Cause)
}

fn account(
    session: &Session<'_>,
    directory: Option<&[u16]>,
    window: usize,
) -> Result<(String, Option<String>, bool), WorkError> {
    #[cfg(feature = "broker-auth")]
    let identity = super::token::broker_identity();
    #[cfg(not(feature = "broker-auth"))]
    let identity: Option<(String, String)> = None;
    let mut cached = None;
    if let Some((directory, (object, tenant))) = directory.zip(identity.as_ref()) {
        let bytes = cache::read_owned(directory, object, StoreFile::Profile)
            .map_err(|_| WorkError::Cause(Cause::Local))?;
        if let Some(bytes) = bytes {
            let profile =
                graph::CachedAccount::decode(&bytes).ok_or(WorkError::Cause(Cause::Local))?;
            let now = time::utc_now().map_err(|_| WorkError::Cause(Cause::Local))?;
            let ttl =
                super::app::people_cache_ttl().map_err(|()| WorkError::Cause(Cause::Local))?;
            if profile.fresh(object, tenant, now.seconds(), ttl) {
                cached = Some(profile);
            }
        }
    }
    resolve_account(identity.as_ref(), cached, || {
        account_with(
            window,
            || session.respond(graph::OWNER_PATH, None, None),
            || session.fetch(graph::ACCOUNT_PATH, None, None),
        )
    })
}

fn resolve_account(
    identity: Option<&(String, String)>,
    cached: Option<graph::CachedAccount>,
    fetch: impl FnOnce() -> Result<(String, Option<String>), WorkError>,
) -> Result<(String, Option<String>, bool), WorkError> {
    if let Some(profile) = cached {
        return Ok((profile.object, profile.address, false));
    }
    let (object, address) = fetch()?;
    if identity.is_some_and(|(expected, _)| !object.eq_ignore_ascii_case(expected)) {
        return Err(WorkError::Cause(Cause::Malformed));
    }
    Ok((object, address, true))
}

fn account_with(
    window: usize,
    owner: impl FnOnce() -> Result<super::http::Response, Cause>,
    fallback: impl FnOnce() -> Result<Vec<u8>, Cause>,
) -> Result<(String, Option<String>), WorkError> {
    let response = request(window, owner)?;
    match response.status {
        200 => graph::parse_owner(&response.body).map_err(|_| WorkError::Cause(Cause::Malformed)),
        403 | 404 => {
            let body = request(window, fallback)?;
            graph::parse_account(&body).map_err(|_| WorkError::Cause(Cause::Malformed))
        }
        status => Err(WorkError::Cause(Cause::Http(status))),
    }
}

#[cfg(test)]
pub(super) fn account_fallback_paused_for_test(window: usize) -> bool {
    let result = account_with(
        window,
        || {
            // SAFETY: The test owns this window.
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                    window as _,
                    windows_sys::Win32::UI::WindowsAndMessaging::SW_MINIMIZE,
                )
            };
            Ok(super::http::Response {
                status: 403,
                retry_after: None,
                server_date: None,
                request_id: None,
                body: Vec::new(),
            })
        },
        || panic!("the fallback must not be sent while minimized"),
    );
    matches!(result, Err(WorkError::Paused))
}

/// The signed-in user's 48-pixel photo for the header and the "Me" chip.
pub(super) fn photo(directory: Option<&[u16]>, window: usize) -> Outcome {
    match super::net::me_photo(directory, &graph::FILES_SCOPES, window) {
        Some(result) => Outcome::Photo(result),
        None => Outcome::PausedPhoto,
    }
}

/// The account check, then (with `feed`) the feed; the feed is stored only
/// for the confirmed account. Without `feed` (a fresh store) only the
/// account is checked, so stored rows offer actions only after this
/// session confirmed it.
pub(super) fn refresh(
    directory: Option<&[u16]>,
    feed: bool,
    window: usize,
    gate: &worker::AccountGate,
    tag: usize,
) -> Outcome {
    match load(directory, feed, window, gate, tag) {
        Ok(loaded) => Outcome::Feed(Ok(loaded)),
        Err(LoadError::Cause(cause)) => Outcome::Feed(Err(cause)),
        Err(LoadError::Paused(loaded)) => Outcome::PausedFeed(loaded),
        Err(LoadError::Stopped(loaded, cause)) => Outcome::FeedStopped(loaded, cause),
    }
}

enum LoadError {
    Cause(Cause),
    Paused(Option<Loaded>),
    Stopped(Loaded, Cause),
}

impl From<Cause> for LoadError {
    fn from(cause: Cause) -> Self {
        Self::Cause(cause)
    }
}

impl From<WorkError> for LoadError {
    fn from(error: WorkError) -> Self {
        match error {
            WorkError::Cause(cause) => Self::Cause(cause),
            WorkError::Paused => Self::Paused(None),
        }
    }
}

#[expect(
    clippy::result_large_err,
    reason = "The stopped outcome retains a confirmed account without allocating"
)]
fn load(
    directory: Option<&[u16]>,
    feed: bool,
    window: usize,
    gate: &worker::AccountGate,
    tag: usize,
) -> Result<Loaded, LoadError> {
    if !super::app::visible(window as _) {
        return Err(LoadError::Paused(None));
    }
    let session = Session::open(directory, &graph::FILES_SCOPES)?;
    // The user's OneDrive owner confirms the account, with `/me` as the
    // fallback when that endpoint is unavailable.
    let (object, address, fetched_account) = account(&session, directory, window)?;
    let mut changed = false;
    // A failed check of the store's account (mutex, delete or write) is
    // not success: nothing is fetched or stored, and the view keeps stored
    // rows without actions (decisions log 2026-11-10). Without a store
    // there is nothing stored to confirm.
    let confirmed = directory.is_none_or(|directory| {
        match cache::confirm(directory, &object, || gate.is_current(tag)) {
            Ok(Some((identity, _))) => {
                changed = identity == Identity::Changed;
                true
            }
            Ok(None) | Err(_) => false,
        }
    });
    if !gate.is_current(tag) {
        return Err(LoadError::Paused(None));
    }
    #[cfg(feature = "broker-auth")]
    if confirmed && fetched_account {
        if let Some((directory, (expected, tenant))) =
            directory.zip(super::token::broker_identity())
        {
            if object.eq_ignore_ascii_case(&expected) {
                let now = time::utc_now().map_err(|_| Cause::Local)?;
                let profile = graph::CachedAccount {
                    object: expected,
                    tenant,
                    address: address.clone(),
                    principal: None,
                    mail: None,
                    display_name: None,
                    fetched: now.seconds(),
                };
                let ttl = super::app::people_cache_ttl().map_err(|()| Cause::Local)?;
                if !cache::store_account_if_stale(directory, &profile, now.seconds(), ttl)
                    .map_err(|_| Cause::Local)?
                {
                    return Err(Cause::Local.into());
                }
            }
        }
    }
    #[cfg(not(feature = "broker-auth"))]
    let _ = fetched_account;
    let mut loaded = Loaded {
        fetched: None,
        files: None,
        address,
        object,
        confirmed,
        stored: false,
        changed,
    };
    if !feed || !confirmed {
        return Ok(loaded);
    }
    let result = (|| {
        let user = files::user_query(
            &loaded.object,
            loaded.address.as_deref().unwrap_or_default(),
        )
        .ok_or(WorkError::Cause(Cause::Malformed))?;
        let body = graph::files_feed_body(&user);
        let response = request(window, || {
            session.fetch(graph::SEARCH_PATH, None, Some(body.as_bytes()))
        })?;
        let feed =
            files::parse_search(&response).map_err(|_| WorkError::Cause(Cause::Malformed))?;
        let now = time::utc_now().map_err(|_| WorkError::Cause(Cause::Local))?;
        Ok((feed, now))
    })();
    drop(session);
    let (feed, now) = match result {
        Ok(result) => result,
        Err(WorkError::Cause(cause)) => return Err(LoadError::Stopped(loaded, cause)),
        Err(WorkError::Paused) => return Err(LoadError::Paused(Some(loaded))),
    };
    let position = DatasetSync {
        refreshed: Some(now),
        next: None,
    };
    loaded.stored = directory.is_some_and(|directory| {
        cache::store_dataset(
            directory,
            &loaded.object,
            StoreFile::Files,
            &files::encode_feed(&feed.files, feed.partial),
            &position,
        )
        .unwrap_or(false)
    });
    loaded.files = Some(feed);
    loaded.fetched = Some(now);
    Ok(loaded)
}

/// A person search for the person filter (`People.Read`): the first page
/// in Graph's order, memory only.
pub(super) fn people(
    directory: Option<&[u16]>,
    generation: u32,
    query: &str,
    window: usize,
) -> Outcome {
    if !super::app::visible(window as _) {
        return Outcome::PausedPeople(generation);
    }
    match find_people(directory, query, window) {
        Ok(people) => Outcome::People(generation, Ok(people)),
        Err(WorkError::Cause(cause)) => Outcome::People(generation, Err(cause)),
        Err(WorkError::Paused) => Outcome::PausedPeople(generation),
    }
}

fn find_people(
    directory: Option<&[u16]>,
    query: &str,
    window: usize,
) -> Result<Vec<Person>, WorkError> {
    let session = Session::open(directory, &graph::FILES_SCOPES)?;
    let body = graph::person_search_body(query);
    let response = request(window, || {
        session.fetch(graph::SEARCH_PATH, None, Some(body.as_bytes()))
    })?;
    drop(session);
    people::parse_person_search(&response).map_err(|_| WorkError::Cause(Cause::Malformed))
}

/// A server search for `text`, optionally limited to one activity of the
/// user ("My activity") or of a person (a person chip, by address), and to
/// the selected type chip (sent to Graph, AGENTS.md 5.9 (13)). The user's
/// address is read from `/me` when it is needed and not known yet. A search
/// superseded (`latest` moved past `generation`) before its request is sent
/// sends nothing; one already sent runs to the end and is dropped by the UI.
pub(super) fn search(
    directory: Option<&[u16]>,
    (generation, latest, offset, window): (u32, &AtomicU32, usize, usize),
    text: &str,
    (activity, person, chip): (Option<Activity>, Option<String>, Option<Chip>),
    address: Option<String>,
    object: Option<String>,
) -> Outcome {
    if !super::app::visible(window as _) {
        return Outcome::PausedSearch(generation, offset);
    }
    let current = || latest.load(Ordering::Relaxed) == generation;
    let result = find(
        directory,
        (&current, window),
        offset,
        text,
        (activity, person.as_deref(), chip),
        address,
        object,
    );
    match result {
        Err(WorkError::Paused) => Outcome::PausedSearch(generation, offset),
        result => {
            let result = result.map_err(|error| match error {
                WorkError::Cause(cause) => cause,
                WorkError::Paused => Cause::Local,
            });
            if offset == 0 {
                Outcome::Search(generation, result)
            } else {
                Outcome::SearchPage(generation, offset, result)
            }
        }
    }
}

fn find(
    directory: Option<&[u16]>,
    (current, window): (&dyn Fn() -> bool, usize),
    offset: usize,
    text: &str,
    (activity, person, chip): (Option<Activity>, Option<&str>, Option<Chip>),
    mut address: Option<String>,
    mut object: Option<String>,
) -> Result<Found, WorkError> {
    if !current() {
        return Err(WorkError::Cause(Cause::Local));
    }
    let session = Session::open(directory, &graph::FILES_SCOPES)?;
    if object.is_none() || address.is_none() {
        let account = account(&session, directory, window)?;
        object = Some(account.0);
        address = account.1;
    }
    let me = address.as_deref().unwrap_or_default();
    let user =
        files::user_query(object.as_deref().unwrap_or_default(), me).ok_or(Cause::Malformed)?;
    let clause = match (person, activity) {
        (Some(person), Some(activity)) => {
            Some(files::activity_query(activity, person, me).ok_or(Cause::Malformed)?)
        }
        (Some(person), None) => Some(files::person_query(person).ok_or(Cause::Malformed)?),
        (None, Some(activity)) => {
            Some(files::my_activity_query(activity, me).ok_or(Cause::Malformed)?)
        }
        (None, None) => None,
    };
    let text = text.trim();
    let query = search_query(text, chip);
    let template = files::search_template(text, clause.as_deref(), chip, &user);
    let body = graph::files_search_page_body(
        query,
        Some(&template),
        offset,
        graph::SERVER_SEARCH_SIZE,
        false,
    );
    if !current() {
        return Err(WorkError::Cause(Cause::Local));
    }

    let response = request(window, || {
        session.fetch(graph::SEARCH_PATH, None, Some(body.as_bytes()))
    })?;
    drop(session);
    let feed = files::parse_search(&response).map_err(|_| Cause::Malformed)?;
    Ok(Found {
        files: feed.files,
        partial: feed.partial,
        hit_count: feed.hit_count,
        address,
        correction: feed.correction,
    })
}

pub(super) fn search_query(text: &str, chip: Option<Chip>) -> &str {
    let text = text.trim();
    if !text.is_empty() {
        text
    } else if chip.is_some() {
        "*"
    } else {
        graph::ZERO_QUERY
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    #[test]
    fn fresh_account_reuse_skips_graph_and_mismatches_fail_closed() {
        let object = String::from("object-one");
        let tenant = String::from("tenant-one");
        let identity = (object.clone(), tenant.clone());
        let profile = graph::CachedAccount {
            object: object.clone(),
            tenant,
            address: None,
            principal: None,
            mail: None,
            display_name: None,
            fetched: 100,
        };
        let result = resolve_account(Some(&identity), Some(profile), || {
            panic!("a fresh cached profile must not call Graph")
        });
        assert!(matches!(result, Ok((id, None, false)) if id == object));
        let mismatch = resolve_account(Some(&identity), None, || {
            Ok((String::from("another-object"), None))
        });
        assert!(matches!(mismatch, Err(WorkError::Cause(Cause::Malformed))));
        let throttled = resolve_account(Some(&identity), None, || {
            Err(WorkError::Cause(Cause::Http(429)))
        });
        assert!(matches!(throttled, Err(WorkError::Cause(Cause::Http(429)))));
    }

    #[test]
    fn account_fallback_handles_missing_drive_but_not_throttling() {
        // SAFETY: The desktop window is owned by Windows and is not changed.
        let window = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
        assert!(!window.is_null());
        for status in [403, 404] {
            let result = account_with(
                window as usize,
                || {
                    Ok(super::super::http::Response {
                        status,
                        retry_after: None,
                        server_date: None,
                        request_id: None,
                        body: Vec::new(),
                    })
                },
                || Ok(br#"{"id":"synthetic-account"}"#.to_vec()),
            );
            assert!(matches!(result, Ok((object, _)) if object == "synthetic-account"));
        }
        for status in [429, 503] {
            let called = Cell::new(false);
            let result = account_with(
                window as usize,
                || Err(Cause::Http(status)),
                || {
                    called.set(true);
                    Ok(Vec::new())
                },
            );
            assert!(matches!(result, Err(WorkError::Cause(Cause::Http(code))) if code == status));
            assert!(!called.get());
        }
    }
}
