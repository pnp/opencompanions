//! People's network jobs, run on worker threads (`worker::start`): the Top
//! people preload from `/me/people` (pages of up to 100, at most 100 total, each page
//! stored in `people.bin` before its next link, so a closed app resumes)
//! and a typed `person` Search (first page, in memory only). Results return
//! to the UI thread owned by `PEOPLE_MESSAGE`.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use companion::cache::File as StoreFile;
use companion::graph::{self, Cause};
use companion::people::{
    self, MAX_TOP_PEOPLE, Person, decode_top_people, encode_people, parse_people_page,
};
use companion::sync::{DatasetSync, Identity};

use companion::availability::{self, Schedule};
use companion::presence::{self, Presence};

use super::net::Session;
use super::{cache, presence_net, time, worker};

/// Posted with a boxed [`Outcome`] in `lparam`.
pub(super) const PEOPLE_MESSAGE: u32 = 0x8021;

pub(super) struct Loaded {
    pub fetched: companion::calendar::DateTime,
    pub people: Vec<Person>,
    /// The confirmed account's object ID (favorites are bound to it).
    pub object: String,
    /// Whether every page is stored in `people.bin`.
    pub stored: bool,
    /// The store belonged to another account and was cleared.
    pub changed: bool,
}

pub(super) enum Outcome {
    /// In-memory profile details, tagged with the selected-person generation.
    Persona(u32, Box<companion::persona::Data>),
    OrganizationHome(u32, Box<Result<companion::persona::Contact, Cause>>),
    Top(Result<Loaded, Cause>),
    Search(u32, Result<people::Found, Cause>),
    /// Each asked ID with its photo, or `None` for Graph's 404.
    Enrichment {
        photos: Vec<(String, Option<Vec<u8>>)>,
        profile: Option<String>,
        refresh_data: bool,
        data_fresh: bool,
    },
    /// The presence request paused.
    PresenceRetry {
        profile: Option<String>,
    },
    SearchCancelled {
        photos: Vec<(String, Option<Vec<u8>>)>,
        profile: Option<String>,
        presence: bool,
    },
    /// A photo request stopped before the remaining enrichment could finish.
    PhotoFailure(Cause),
    Photo(String, Option<Vec<u8>>),
    Photos(Vec<(String, Option<Vec<u8>>)>),
    /// A multi-request job stopped because its window was minimized.
    Paused,
    PausedSearch(u32),
    PausedMe,
    /// Preload confirmed an account, then stopped before completing the feed.
    PreloadStopped {
        object: String,
        changed: bool,
        cause: Option<Cause>,
    },
    /// Schedules for availability lines (kept in memory only).
    Schedules(Result<Vec<Schedule>, Cause>),
    /// Graph presence by object ID, kept in memory only. Only a list
    /// answer refreshes the list.
    Presence {
        found: Vec<(String, Presence)>,
        requested: Vec<String>,
        profile: Option<String>,
    },
    /// The signed-in user's photo for the header (`None` for Graph's 404).
    Me(Result<Option<Vec<u8>>, Cause>),
    /// This session's account check: the confirmed object ID, and whether
    /// the store was another account's (and was cleared).
    Account(Result<(String, bool), Cause>),
    /// Account-only enrichment stopped while its window was minimized.
    AccountPaused,
}

/// The signed-in user's 48-pixel photo.
pub(super) fn me_photo(directory: Option<&[u16]>, window: usize) -> Outcome {
    match super::net::me_photo(directory, &graph::PEOPLE_SCOPES, window) {
        Some(result) => Outcome::Me(result),
        None => Outcome::PausedMe,
    }
}

/// The preload's people, or why it failed: a failed account check
/// (`GET /me`, or the store's identity check under its lock) is reported as
/// [`Outcome::Account`], so the UI says the account couldn't be confirmed.
pub(super) fn preload(
    directory: Option<&[u16]>,
    window: usize,
    gate: &worker::AccountGate,
    tag: usize,
) -> Outcome {
    if !super::app::visible(window as _) {
        return Outcome::Paused;
    }
    let session = match Session::open(directory, &graph::PEOPLE_SCOPES) {
        Ok(session) => session,
        Err(cause) => return Outcome::Top(Err(cause)),
    };
    if !super::app::visible(window as _) {
        return Outcome::Paused;
    }
    match confirm(&session, directory, gate, tag) {
        Ok((object, changed)) => match load(
            &session,
            directory,
            object.clone(),
            changed,
            window,
            gate,
            tag,
        ) {
            Ok(loaded) => Outcome::Top(Ok(loaded)),
            Err(LoadError::Cause(cause)) => Outcome::PreloadStopped {
                object,
                changed,
                cause: Some(cause),
            },
            Err(LoadError::Paused) => Outcome::PreloadStopped {
                object,
                changed,
                cause: None,
            },
        },
        Err(cause) => Outcome::Account(Err(cause)),
    }
}

enum LoadError {
    Cause(Cause),
    Paused,
}

impl From<Cause> for LoadError {
    fn from(cause: Cause) -> Self {
        Self::Cause(cause)
    }
}

/// Follows `/me/people` pages for the confirmed account: from the stored
/// next link when an earlier preload stopped part-way, else from the first
/// page. Each page is stored with its position under one hold of the mutex.
fn load(
    session: &Session<'_>,
    directory: Option<&[u16]>,
    object: String,
    changed: bool,
    window: usize,
    gate: &worker::AccountGate,
    tag: usize,
) -> Result<Loaded, LoadError> {
    let position = directory
        .map(|directory| cache::peek_sync(directory).dataset(StoreFile::People.key()))
        .unwrap_or_default();
    // Resume only together with the people the stored link follows, and
    // only while the store still belongs to the confirmed account.
    let resumed = match (directory, &position.next) {
        (Some(directory), Some(next)) => cache::read_owned(directory, &object, StoreFile::People)
            .ok()
            .flatten()
            .and_then(|bytes| decode_top_people(&bytes))
            .filter(|people| people.len() < MAX_TOP_PEOPLE)
            .map(|people| (people, next.clone())),
        _ => None,
    };
    let (mut people, mut path) =
        resumed.unwrap_or_else(|| (Vec::new(), String::from(graph::PEOPLE_PATH)));
    let mut stored = directory.is_some();
    let mut fetched = None;
    // A round is at most PEOPLE_PAGES pages in one run; the last page's
    // link is dropped, so the round ends there.
    for page_number in 1..=graph::PEOPLE_PAGES {
        if !super::app::visible(window as _) || !gate.is_current(tag) {
            return Err(LoadError::Paused);
        }
        let body = session.fetch(&path, None, None)?;
        let (page, next) = parse_people_page(&body).map_err(|_| Cause::Malformed)?;
        let next = append_page(&mut people, page, next, page_number);
        let now = time::utc_now().map_err(|_| Cause::Local)?;
        fetched = Some(now);
        // Until the round completes, the last complete round's time stays.
        let position = DatasetSync {
            refreshed: if next.is_none() {
                Some(now)
            } else {
                position.refreshed
            },
            next: next.clone(),
        };
        if let Some(directory) = directory {
            if !gate.is_current(tag) {
                return Err(LoadError::Paused);
            }
            stored &= cache::store_dataset(
                directory,
                &object,
                StoreFile::People,
                &encode_people(&people),
                &position,
            )
            .unwrap_or(false);
        }
        match next {
            Some(next) => path = next,
            None => break,
        }
    }
    Ok(Loaded {
        fetched: fetched.ok_or(Cause::Local)?,
        people,
        object,
        stored,
        changed,
    })
}

fn append_page(
    people: &mut Vec<Person>,
    page: Vec<Person>,
    next: Option<String>,
    page_number: usize,
) -> Option<String> {
    for person in page {
        if people.len() < MAX_TOP_PEOPLE && !people.iter().any(|known| known.id == person.id) {
            people.push(person);
        }
    }
    next.filter(|_| people.len() < MAX_TOP_PEOPLE && page_number < graph::PEOPLE_PAGES)
}

pub(super) fn search(
    directory: Option<&[u16]>,
    generation: u32,
    query: &str,
    window: usize,
) -> Outcome {
    if !super::app::visible(window as _) {
        return Outcome::PausedSearch(generation);
    }
    let session = match Session::open(directory, &graph::PEOPLE_SCOPES) {
        Ok(session) => session,
        Err(cause) => return Outcome::Search(generation, Err(cause)),
    };
    let body = graph::person_search_body(query);
    let Some(result) = super::app::visible_request(window, || {
        session.fetch(graph::SEARCH_PATH, None, Some(body.as_bytes()))
    }) else {
        return Outcome::PausedSearch(generation);
    };
    Outcome::Search(
        generation,
        result.and_then(|body| people::parse_person_results(&body).map_err(|_| Cause::Malformed)),
    )
}

/// Confirm the account with the broker's tenant-bound identity when available,
/// otherwise with `GET /me`, then check the store under its lock.
fn confirm(
    session: &Session<'_>,
    directory: Option<&[u16]>,
    gate: &worker::AccountGate,
    tag: usize,
) -> Result<(String, bool), Cause> {
    #[cfg(feature = "broker-auth")]
    let broker_object = super::token::broker_object();
    #[cfg(not(feature = "broker-auth"))]
    let broker_object: Option<String> = None;
    let object = account_object(broker_object, || {
        session.fetch(graph::ACCOUNT_PATH, None, None)
    })?;
    let changed = match directory {
        Some(directory) => {
            cache::confirm(directory, &object, || gate.is_current(tag))
                .map_err(|_| Cause::Local)?
                .ok_or(Cause::Local)?
                .0
                == Identity::Changed
        }
        None => false,
    };
    Ok((object, changed))
}

fn account_object(
    broker_object: Option<String>,
    fetch: impl FnOnce() -> Result<Vec<u8>, Cause>,
) -> Result<String, Cause> {
    if let Some(object) = broker_object {
        Ok(object)
    } else {
        let account = fetch()?;
        graph::parse_account(&account)
            .map(|(object, _)| object)
            .map_err(|_| Cause::Malformed)
    }
}

#[cfg(test)]
#[allow(
    clippy::items_after_test_module,
    reason = "Network tests sit beside the account helper"
)]
mod tests {
    use super::*;
    use core::cell::Cell;

    #[test]
    fn broker_identity_avoids_me_and_missing_identity_requires_it() {
        let object = "synthetic-object";
        assert_eq!(
            account_object(Some(String::from(object)), || panic!(
                "unexpected Graph request"
            )),
            Ok(String::from(object))
        );
        assert_eq!(
            account_object(None, || Err(Cause::Http(429))),
            Err(Cause::Http(429))
        );
        assert_eq!(
            account_object(None, || Ok(br#"{"id":"synthetic-object"}"#.to_vec())),
            Ok(String::from(object))
        );
    }

    #[test]
    fn preload_stops_at_one_hundred_unique_people_even_with_more_pages() {
        let make = |id| Person {
            id: alloc::format!("person-{id}"),
            ..Person::default()
        };
        let mut people = Vec::new();
        let next = Some(String::from("next"));
        assert_eq!(
            append_page(&mut people, (0..60).map(make).collect(), next.clone(), 1),
            next
        );
        assert_eq!(
            append_page(&mut people, (50..120).map(make).collect(), next, 2),
            None
        );
        assert_eq!(people.len(), MAX_TOP_PEOPLE);
        assert_eq!(people[0].id, "person-0");
        assert_eq!(people[99].id, "person-99");
    }

    #[test]
    fn profile_presence_stays_within_the_graph_limit_and_has_priority() {
        let mut requested: Vec<String> = (0..presence::MAX_IDS)
            .map(|id| alloc::format!("person-{id}"))
            .collect();
        let profile = [String::from("open-profile")];

        merge_presence_ids(&mut requested, &profile);

        assert_eq!(requested.len(), presence::MAX_IDS);
        assert_eq!(requested.last(), profile.first());
        assert!(!requested.contains(&String::from("person-49")));
    }

    #[test]
    fn presence_ids_deduplicate_before_the_limit() {
        let account = alloc::format!("abcdefab-0000-4000-8000-{:012}", 0);
        let duplicate = account.to_ascii_uppercase();
        let people: Vec<String> = (1..=49)
            .map(|id| alloc::format!("00000000-0000-4000-8000-{id:012}"))
            .collect();
        let result = presence_ids(
            core::iter::once(&account)
                .chain([&duplicate])
                .chain(&people),
        );
        assert_eq!(result.len(), presence::MAX_IDS);
        assert_eq!(result.last(), people.last());
    }

    #[test]
    fn failed_optional_presence_does_not_invalidate_other_enrichment() {
        let asked = Enrich {
            presence_ids: alloc::vec![String::from("person")],
            contacts: Vec::new(),
            object: String::from("account"),
            addresses: Vec::new(),
            photos: Vec::new(),
            confirm: false,
            profile: None,
            refresh_data: true,
        };
        let failed_posted = Cell::new(false);
        let post = |outcome| {
            assert!(matches!(
                outcome,
                Outcome::Presence {
                    found,
                    requested,
                    ..
                } if found.is_empty() && requested.is_empty()
            ));
            failed_posted.set(true);
            true
        };
        assert!(matches!(
            post_presence_result(
                Err(presence_net::Error::Cause(Cause::Http(403))),
                &asked,
                &post
            ),
            Ok(true)
        ));
        assert!(failed_posted.get());

        let posted = Cell::new(false);
        let post = |outcome| {
            assert!(matches!(
                outcome,
                Outcome::Presence {
                    found,
                    requested,
                    ..
                } if found.is_empty()
                    && requested.as_slice() == asked.presence_ids.as_slice()
            ));
            posted.set(true);
            true
        };
        assert!(matches!(
            post_presence_result(Ok(Vec::new()), &asked, &post),
            Ok(true)
        ));
        assert!(posted.get());

        let posted = Cell::new(false);
        let post = |_| {
            posted.set(true);
            true
        };
        assert!(matches!(
            post_presence_result(
                Err(presence_net::Error::Cause(Cause::Http(503))),
                &asked,
                &post
            ),
            Ok(true)
        ));
        assert!(posted.get());
    }
}

/// What one enrichment job asks for: Graph presence and schedules for the
/// shown people, and the photos not answered today; first the account
/// check when this session has not confirmed the account yet (a fresh
/// store sends no preload).
pub(super) struct Enrich {
    pub presence_ids: Vec<String>,
    pub contacts: Vec<(String, String)>,
    /// The confirmed account's object ID.
    pub object: String,
    pub addresses: Vec<String>,
    pub photos: Vec<String>,
    pub confirm: bool,
    pub profile: Option<String>,
    pub refresh_data: bool,
}

impl Enrich {
    pub(super) fn clear_presence(&mut self) {
        self.presence_ids.clear();
        self.contacts.clear();
    }

    pub(super) fn merge_profile_presence(&mut self, profile: &Self, only_profile: bool, id: &str) {
        merge_presence_ids(&mut self.presence_ids, &profile.presence_ids);
        merge_presence_contacts(&mut self.contacts, profile.contacts.clone());
        self.profile = only_profile.then(|| String::from(id));
    }
}

fn post_presence(
    session: &Session,
    (window, tag): (usize, usize),
    asked: &Enrich,
    gate: &worker::AccountGate,
    answers: &mut Vec<(String, Option<Vec<u8>>)>,
    post: &impl Fn(Outcome) -> bool,
) -> Result<bool, Outcome> {
    if asked.presence_ids.is_empty() {
        return Ok(true);
    }
    if !answers.is_empty() {
        post(Outcome::Photos(core::mem::take(answers)));
    }
    if !super::app::visible(window as _) || !gate.is_current(tag) {
        return Err(Outcome::PresenceRetry {
            profile: asked.profile.clone(),
        });
    }
    let Ok(provider) = super::teams_presence::provider() else {
        super::net::store_diagnostic(c"OpenCompanion: Teams process check unavailable.");
        return Ok(true);
    };
    if let Some(clsid) = provider {
        if !super::app::visible(window as _) || !gate.is_current(tag) {
            return Err(Outcome::PresenceRetry {
                profile: asked.profile.clone(),
            });
        }
        let profile = session
            .fetch(graph::ACCOUNT_PATH, None, None)
            .and_then(|body| graph::parse_account_profile(&body).map_err(|_| Cause::Malformed))
            .and_then(|profile| {
                if profile.object.eq_ignore_ascii_case(&asked.object) {
                    Ok(profile)
                } else {
                    Err(Cause::Token)
                }
            });
        if !super::app::visible(window as _) || !gate.is_current(tag) {
            return Err(Outcome::PresenceRetry {
                profile: asked.profile.clone(),
            });
        }
        if let Ok(profile) = profile {
            let job = asked.profile.clone();
            super::teams_presence::presences(
                clsid,
                (asked.object.clone(), profile.principal, profile.mail),
                asked.contacts.clone(),
                move |result| {
                    if result.is_err() {
                        super::net::store_diagnostic(c"OpenCompanion: Teams presence unavailable.");
                    }
                    if let Ok(found) = result
                        && !found.is_empty()
                    {
                        worker::post_tagged(
                            window as _,
                            PEOPLE_MESSAGE,
                            tag,
                            Box::new(Outcome::Presence {
                                found,
                                requested: Vec::new(),
                                profile: job,
                            }),
                        );
                    }
                },
            );
        } else if let Err(cause) = profile {
            presence_net::diagnose(cause);
        }
        return Ok(true);
    }
    let Some(result) = presence_net::people(session, asked, window, tag, gate) else {
        return Ok(true);
    };
    post_presence_result(result, asked, post)
}

fn post_presence_result(
    result: Result<Vec<(String, Presence)>, presence_net::Error>,
    asked: &Enrich,
    post: &impl Fn(Outcome) -> bool,
) -> Result<bool, Outcome> {
    let found = match result {
        Ok(found) => found,
        Err(presence_net::Error::Cause(cause)) => {
            presence_net::diagnose(cause);
            post(Outcome::Presence {
                found: Vec::new(),
                requested: Vec::new(),
                profile: asked.profile.clone(),
            });
            return Ok(true);
        }
        Err(presence_net::Error::Paused) => {
            return Err(Outcome::PresenceRetry {
                profile: asked.profile.clone(),
            });
        }
    };
    post(Outcome::Presence {
        found,
        requested: asked.presence_ids.clone(),
        profile: asked.profile.clone(),
    });
    Ok(true)
}

pub(super) fn fetch_photos(
    ids: &[String],
    mut fetch: impl FnMut(&str) -> Result<Vec<u8>, Cause>,
    mut paused: impl FnMut() -> bool,
    current: impl Fn() -> bool,
    post: &impl Fn(Outcome) -> bool,
    stream: bool,
) -> Vec<(String, Option<Vec<u8>>)> {
    let mut answers = Vec::new();
    for id in ids {
        if paused() || !current() {
            break;
        }
        let Some(path) = companion::photos::photo_path(id) else {
            continue;
        };
        let response = fetch(&path);
        if !current() {
            break;
        }
        let answer = match response {
            Ok(bytes) => (id.clone(), Some(bytes)),
            Err(Cause::Http(404)) => (id.clone(), None),
            Err(cause) => {
                post(Outcome::PhotoFailure(cause));
                break;
            }
        };
        if stream {
            post(Outcome::Photo(answer.0.clone(), answer.1.clone()));
        }
        answers.push(answer);
    }
    answers
}

/// One session for schedules, photos and optional presence. The final
/// outcome carries the photos and tells the UI that the job ended.
pub(super) fn enrich(
    directory: Option<&[u16]>,
    (window, tag): (usize, usize),
    asked: &Enrich,
    gate: &worker::AccountGate,
    search: Option<(usize, bool)>,
) -> Outcome {
    if asked.confirm {
        if !super::app::visible(window as _) {
            return Outcome::AccountPaused;
        }
        let session = Session::open(directory, &graph::PEOPLE_SCOPES);
        if !super::app::visible(window as _) {
            return Outcome::AccountPaused;
        }
        return Outcome::Account(
            session.and_then(|session| confirm(&session, directory, gate, tag)),
        );
    }
    let mut data_fresh = true;
    let finished = |photos, data_fresh| Outcome::Enrichment {
        photos,
        profile: asked.profile.clone(),
        refresh_data: asked.refresh_data,
        data_fresh,
    };
    let post =
        |outcome| super::worker::post_tagged(window as _, PEOPLE_MESSAGE, tag, Box::new(outcome));
    if !super::app::visible(window as _) {
        post(Outcome::Paused);
        return finished(Vec::new(), false);
    }
    let Ok(session) = Session::open(directory, &graph::PEOPLE_SCOPES) else {
        return finished(Vec::new(), false);
    };
    let paused = || {
        if super::app::visible(window as _) {
            false
        } else {
            post(Outcome::Paused);
            true
        }
    };
    if paused() {
        return finished(Vec::new(), false);
    }
    let addresses: Vec<&str> = asked.addresses.iter().map(String::as_str).collect();
    if let Some(body) = time::utc_now()
        .ok()
        .and_then(|now| availability::schedule_body(&addresses, now))
    {
        let result = session
            .fetch(graph::SCHEDULE_PATH, None, Some(body.as_bytes()))
            .and_then(|response| {
                availability::parse_schedules(&response).map_err(|_| Cause::Malformed)
            });
        data_fresh &= result.is_ok();
        let throttled = matches!(result, Err(Cause::Deferred(_) | Cause::Http(429 | 503)));
        post(Outcome::Schedules(result));
        if throttled {
            return finished(Vec::new(), false);
        }
    }
    if paused() {
        return finished(Vec::new(), false);
    }
    let mut answers = fetch_photos(
        &asked.photos,
        |path| session.fetch(path, None, None),
        paused,
        || gate.is_current(tag) && search.is_none_or(|(tag, _)| gate.search_is_current(tag)),
        &post,
        search.is_some_and(|(_, stream)| stream),
    );
    if paused() || !gate.is_current(tag) {
        return finished(answers, false);
    }
    if search.is_some_and(|(tag, _)| !gate.search_is_current(tag)) {
        return Outcome::SearchCancelled {
            photos: answers,
            profile: asked.profile.clone(),
            presence: !asked.presence_ids.is_empty(),
        };
    }
    data_fresh &= match post_presence(&session, (window, tag), asked, gate, &mut answers, &post) {
        Ok(fresh) => fresh,
        Err(outcome) => return outcome,
    };
    finished(answers, data_fresh)
}

pub(super) fn merge_presence_ids(requested: &mut Vec<String>, profile: &[String]) {
    for id in profile {
        if requested.iter().any(|known| known.eq_ignore_ascii_case(id)) {
            continue;
        }

        if requested.len() >= presence::MAX_IDS {
            requested.truncate(presence::MAX_IDS - 1);
        }
        requested.push(id.clone());
    }
}

pub(super) fn merge_presence_contacts(
    requested: &mut Vec<(String, String)>,
    contacts: Vec<(String, String)>,
) {
    for (id, address) in contacts {
        if !requested
            .iter()
            .any(|(known, _)| known.eq_ignore_ascii_case(&id))
        {
            if requested.len() == presence::MAX_IDS {
                requested.remove(0);
            }
            requested.push((id, address));
        }
    }
}

pub(super) fn presence_contacts<'a>(
    people: impl Iterator<Item = (&'a String, &'a String)>,
) -> Vec<(String, String)> {
    let mut contacts: Vec<(String, String)> = Vec::new();
    for (id, address) in people {
        if companion::photos::object_id(id)
            && availability::plain_address(address)
            && !contacts
                .iter()
                .any(|(known, _)| known.eq_ignore_ascii_case(id))
        {
            contacts.push((id.clone(), address.clone()));
            if contacts.len() == presence::MAX_IDS {
                break;
            }
        }
    }
    contacts
}

pub(super) fn presence_ids<'a>(ids: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    for id in ids {
        if companion::photos::object_id(id)
            && !result.iter().any(|known| known.eq_ignore_ascii_case(id))
        {
            result.push(id.clone());
            if result.len() == presence::MAX_IDS {
                break;
            }
        }
    }
    result
}
