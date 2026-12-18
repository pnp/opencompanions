#![allow(unsafe_code)]
//! The single background request. The UI thread starts one worker thread
//! per job; the worker gets a token, talks to Graph over `WinHTTP`, keeps the
//! shared store (`sync.bin`, `calendar.bin`) up to date, and posts the result
//! back to the window. The job moves into the worker and the result moves
//! back through `PostMessageW`; the store is shared with other processes
//! only under its named mutex.

#[path = "calendar_refresh_state.rs"]
mod refresh_state;

use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;

use companion::calendar::{self, Calendar, Date, DateTime, DeltaPage, SearchResults, Source};
use companion::graph::{self, Cause};
use companion::sync::{self, CalendarSync, Identity, Stop};
use companion::token as tokens;
use windows_sys::Win32::Foundation::HWND;

use super::cache::{self, Generation, Interrupt, Owned, StoreRound};
use super::net::{Session, acquire, store_diagnostic};
use super::{calendar_category_net, time, token, worker};
use refresh_state::{continuation, empty, predict, recent};

#[path = "calendar_view.rs"]
mod view;
#[cfg(test)]
pub(super) use view::range_for_test;
use view::view_pages;

/// Posted to the window with a boxed `Outcome` in `lparam`.
pub(super) const LIVE_MESSAGE: u32 = 0x8003;

/// The agenda window: three weeks from a local Monday, with its UTC bounds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Window {
    pub monday: Date,
    pub start: DateTime,
    pub end: DateTime,
}

pub(super) enum Job {
    /// The agenda: a delta round for the window, in the local time zone.
    Refresh {
        window: Window,
        zone: String,
        gate: worker::AccountGate,
        tag: usize,
    },
    Search {
        query: String,
        generation: u32,
    },
    /// Days outside the stored window (the month grid), kept in memory only.
    Range {
        first: Date,
        start: DateTime,
        end: DateTime,
    },
    /// The signed-in user's 48x48 photo for the header.
    Photo,
    Categories {
        object: String,
        gate: worker::AccountGate,
        tag: usize,
        local_wait: calendar_category_net::AccountWait,
    },
    /// An expanded search result's own time range, to find its links,
    /// organizer and attendees (Search returns none); memory only.
    Detail {
        generation: u32,
        index: usize,
        start: DateTime,
        end: DateTime,
    },
}

/// What happened to the store during a refresh.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Note {
    /// The events shown are stored.
    Stored,
    /// The store belonged to another account and was cleared.
    AccountChanged,
    /// The events are shown but could not be stored.
    StoreUnavailable,
}

pub(super) struct Agenda {
    pub calendar: Calendar,
    pub cached: bool,
    pub note: Note,
    /// The account the agenda belongs to: the object ID Graph confirmed, or
    /// on the fresh-store path the token's, which the store names.
    pub object: String,
}

pub(super) enum Outcome {
    Refresh(Result<Agenda, Cause>),
    /// The account check succeeded, but its delta part was throttled.
    RefreshFailure(Cause, String, Note),
    #[cfg_attr(
        not(feature = "broker-auth"),
        allow(dead_code, reason = "Posted with broker auth")
    )]
    ParticipantAccountReady(String),
    Search(u32, Result<SearchResults, Cause>),
    /// The days from `first`, as asked by [`Job::Range`].
    Range(Date, Result<Calendar, Cause>),
    /// The signed-in user's photo bytes; `Ok(None)` when there is none.
    Photo(Result<Option<Vec<u8>>, Cause>),
    Categories(Result<companion::calendar_categories::Snapshot, Cause>),
    Presence(
        usize,
        Result<Vec<(String, companion::presence::Presence)>, super::presence_net::Error>,
    ),
    PresencePending(usize),
    PresenceTeamsUnavailable(usize),
    ParticipantPhotos(
        usize,
        Vec<String>,
        Result<Vec<(String, companion::photos::Photo)>, super::presence_net::Error>,
    ),
    /// The events around search result `index` of search `generation`.
    Detail(u32, usize, Result<Calendar, Cause>),
    Paused(Paused),
}

pub(super) enum Paused {
    Refresh(Option<(String, Note)>),
    Search(u32),
    Range(Date),
    Photo,
    Categories,
    Detail(u32, usize),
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

const fn assert_send<T: Send>() {}
const _: () = assert_send::<Job>();
const _: () = assert_send::<Outcome>();

/// Starts `job` on a new worker thread that posts its outcome to `window`
/// with the account generation `tag` in `wparam`. Returns `false` if the
/// thread could not start.
pub(super) fn start(window: HWND, tag: usize, job: Job) -> bool {
    let owner = window as usize;
    worker::start(window, LIVE_MESSAGE, tag, move || run(owner, job))
}

/// Takes ownership of an outcome posted with `LIVE_MESSAGE`.
///
/// # Safety
///
/// `lparam` must come from a `LIVE_MESSAGE` posted by `start`, and each
/// message must be taken once.
pub(super) unsafe fn take(lparam: isize) -> Outcome {
    // SAFETY: Guaranteed by the caller.
    unsafe { worker::take::<Outcome>(lparam) }
}

fn run(owner: usize, job: Job) -> Outcome {
    if !super::app::visible(owner as HWND) {
        return Outcome::Paused(match job {
            Job::Refresh { .. } => Paused::Refresh(None),
            Job::Search { generation, .. } => Paused::Search(generation),
            Job::Range { first, .. } => Paused::Range(first),
            Job::Photo => Paused::Photo,
            Job::Categories { .. } => Paused::Categories,
            Job::Detail {
                generation, index, ..
            } => Paused::Detail(generation, index),
        });
    }
    let directory = cache::default_directory().ok();
    let directory = directory.as_deref();
    match job {
        Job::Refresh {
            window,
            zone,
            gate,
            tag,
        } => match refresh(directory, &window, &zone, owner, &gate, tag) {
            Ok(agenda) => Outcome::Refresh(Ok(agenda)),
            Err(RefreshError::Cause(cause)) => Outcome::Refresh(Err(cause)),
            Err(RefreshError::ConfirmedFailure(cause, object, note)) => {
                Outcome::RefreshFailure(cause, object, note)
            }
            Err(RefreshError::Paused(account)) => Outcome::Paused(Paused::Refresh(account)),
        },
        Job::Search { query, generation } => match search(directory, &query, owner) {
            Ok(results) => Outcome::Search(generation, Ok(results)),
            Err(WorkError::Cause(cause)) => Outcome::Search(generation, Err(cause)),
            Err(WorkError::Paused) => Outcome::Paused(Paused::Search(generation)),
        },
        Job::Range { first, start, end } => match range(directory, start, end, owner) {
            Ok(calendar) => Outcome::Range(first, Ok(calendar)),
            Err(WorkError::Cause(cause)) => Outcome::Range(first, Err(cause)),
            Err(WorkError::Paused) => Outcome::Paused(Paused::Range(first)),
        },
        Job::Photo => match photo(directory, owner) {
            Ok(photo) => Outcome::Photo(Ok(photo)),
            Err(WorkError::Cause(cause)) => Outcome::Photo(Err(cause)),
            Err(WorkError::Paused) => Outcome::Paused(Paused::Photo),
        },
        Job::Categories {
            object,
            gate,
            tag,
            local_wait,
        } => {
            match calendar_category_net::load(directory, &object, &gate, tag, owner, &local_wait) {
                Ok(snapshot) => Outcome::Categories(Ok(snapshot)),
                Err(calendar_category_net::Error::Cause(cause)) => Outcome::Categories(Err(cause)),
                Err(calendar_category_net::Error::Paused) => Outcome::Paused(Paused::Categories),
            }
        }
        Job::Detail {
            generation,
            index,
            start,
            end,
        } => match range(directory, start, end, owner) {
            Ok(calendar) => Outcome::Detail(generation, index, Ok(calendar)),
            Err(WorkError::Cause(cause)) => Outcome::Detail(generation, index, Err(cause)),
            Err(WorkError::Paused) => Outcome::Paused(Paused::Detail(generation, index)),
        },
    }
}

#[cfg(test)]
pub(super) fn run_for_test(owner: HWND, job: Job) -> Outcome {
    run(owner as usize, job)
}

/// Why one delta page produced nothing.
#[derive(Clone, Copy)]
enum Fetch {
    Cause(Cause),
    Paused,
    /// Graph rejected the stored link (with this status); a new round starts.
    Rejected(u32),
}

fn page(
    session: &Session<'_>,
    path: &str,
    size: &Cell<usize>,
    times: &calendar::TimeReader<'_>,
    owner: usize,
) -> Result<DeltaPage, Fetch> {
    sized(size, |page_size| {
        let response = request(owner, || {
            session.respond(path, Some(&graph::prefer_delta(page_size)), None)
        })
        .map_err(Fetch::from)?;
        delta_outcome(response.status, &response.body, times)
    })
}

impl From<WorkError> for Fetch {
    fn from(error: WorkError) -> Self {
        match error {
            WorkError::Cause(cause) => Self::Cause(cause),
            WorkError::Paused => Self::Paused,
        }
    }
}

fn shrink(size: &Cell<usize>) -> bool {
    if let Some(smaller) = graph::smaller_page_size(size.get()) {
        size.set(smaller);
        true
    } else {
        false
    }
}

/// Retries oversized delta pages at progressively smaller sizes.
fn sized<T>(
    size: &Cell<usize>,
    mut send: impl FnMut(usize) -> Result<T, Fetch>,
) -> Result<T, Fetch> {
    loop {
        match send(size.get()) {
            Err(Fetch::Cause(Cause::TooLarge)) if shrink(size) => {}
            other => return other,
        }
    }
}

#[cfg(test)]
pub(super) fn sized_for_test<T>(
    size: &Cell<usize>,
    mut send: impl FnMut(usize) -> Result<T, Cause>,
) -> Result<T, Cause> {
    sized(size, |page_size| send(page_size).map_err(Fetch::Cause)).map_err(|error| match error {
        Fetch::Cause(cause) => cause,
        Fetch::Paused => Cause::Local,
        Fetch::Rejected(status) => Cause::Http(status),
    })
}

fn calendar_cause(error: calendar::Error) -> Cause {
    match error {
        calendar::Error::TooManyEvents
        | calendar::Error::Json(companion::json::Error::ResponseTooLarge) => Cause::TooLarge,
        _ => Cause::Malformed,
    }
}

/// Reads one delta response: a page, a rejected link, or a failure.
fn delta_outcome(
    status: u32,
    body: &[u8],
    times: &calendar::TimeReader<'_>,
) -> Result<DeltaPage, Fetch> {
    if status == 200 {
        calendar::parse_delta(body, times).map_err(|error| {
            // Debug builds name the reader's reason; no content is logged.
            #[cfg(debug_assertions)]
            {
                let line: Vec<u16> =
                    alloc::format!("OpenCompanion graph: page rejected: {error:?}\n")
                        .encode_utf16()
                        .chain(Some(0))
                        .collect();
                // SAFETY: The line is NUL-terminated and outlives the call.
                unsafe {
                    windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW(
                        line.as_ptr(),
                    );
                }
            }
            Fetch::Cause(calendar_cause(error))
        })
    } else if graph::delta_rejected(status, graph::parse_error(body).as_ref()) {
        Err(Fetch::Rejected(status))
    } else {
        Err(Fetch::Cause(Cause::Http(status)))
    }
}

fn stop_cause(stop: &Stop<Interrupt<Fetch>>) -> Cause {
    match *stop {
        Stop::Io(Interrupt::Fetch(Fetch::Cause(cause))) => cause,
        Stop::Io(Interrupt::Fetch(Fetch::Rejected(status))) => Cause::Http(status),
        Stop::Io(Interrupt::Fetch(Fetch::Paused) | Interrupt::Conflict | Interrupt::Clock) => {
            Cause::Local
        }
        Stop::Dataset(_) | Stop::TooManyPages => Cause::Malformed,
    }
}

enum RefreshError {
    Cause(Cause),
    ConfirmedFailure(Cause, String, Note),
    Paused(Option<(String, Note)>),
}

impl From<Cause> for RefreshError {
    fn from(cause: Cause) -> Self {
        Self::Cause(cause)
    }
}

fn refresh_stop(stop: &Stop<Interrupt<Fetch>>, object: &str, note: Note) -> RefreshError {
    if matches!(stop, Stop::Io(Interrupt::Fetch(Fetch::Paused))) {
        RefreshError::Paused(Some((String::from(object), note)))
    } else {
        RefreshError::ConfirmedFailure(stop_cause(stop), String::from(object), note)
    }
}

fn matches_broker(object: &str, verified: Option<&str>) -> bool {
    verified.is_none_or(|expected| object.eq_ignore_ascii_case(expected))
}

fn initial(
    size: &Cell<usize>,
    batch: impl FnOnce(usize) -> Result<graph::BatchReply, WorkError>,
    account: impl FnOnce() -> Result<Vec<u8>, WorkError>,
) -> Result<(Vec<u8>, Option<graph::Part>), WorkError> {
    match batch(size.get()) {
        Ok(reply) if reply.me.status == 200 => Ok((reply.me.body, Some(reply.delta))),
        Ok(reply) => Err(WorkError::Cause(Cause::Http(reply.me.status))),
        Err(WorkError::Cause(Cause::TooLarge)) if shrink(size) => Ok((account()?, None)),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
pub(super) fn initial_for_test(
    size: &Cell<usize>,
    batch: impl FnOnce(usize) -> Result<graph::BatchReply, Cause>,
    account: impl FnOnce() -> Result<Vec<u8>, Cause>,
) -> Result<(Vec<u8>, Option<graph::Part>), Cause> {
    initial(
        size,
        |page_size| batch(page_size).map_err(WorkError::Cause),
        || account().map_err(WorkError::Cause),
    )
    .map_err(|error| match error {
        WorkError::Cause(cause) => cause,
        WorkError::Paused => Cause::Local,
    })
}

#[cfg(test)]
pub(super) fn matches_broker_for_test(object: &str, verified: Option<&str>) -> bool {
    matches_broker(object, verified)
}

#[cfg(feature = "broker-auth")]
fn save_profile(owned: Owned<'_>, object: &str, body: &[u8], now: DateTime) {
    let Some((expected, tenant)) = token::broker_identity() else {
        return;
    };
    if !object.eq_ignore_ascii_case(&expected) {
        return;
    }
    let saved = graph::parse_account_profile(body)
        .map_err(|_| ())
        .and_then(|profile| {
            let entry = graph::CachedAccount {
                object: expected,
                tenant,
                address: profile.principal.clone().or_else(|| profile.mail.clone()),
                principal: profile.principal,
                mail: profile.mail,
                display_name: profile.display_name,
                fetched: now.seconds(),
            };
            cache::store_owned(
                owned.directory,
                object,
                companion::cache::File::Profile,
                &entry.encode(),
            )
            .map_err(|_| ())
            .and_then(|written| written.then_some(()).ok_or(()))
        });
    if saved.is_err() {
        store_diagnostic(c"OpenCompanion: account profile cache unavailable.");
    }
}

/// Confirms the account, then runs Calendar's delta round: a new round for
/// a new week or time zone, otherwise the stored next link (an interrupted
/// round) or delta link. Each page is stored before its link.
///
/// The account check and the first page travel in one `$batch`. The first
/// path is predicted from the stored position and matching dataset, and
/// only for the token's own account; the prefetched page is used only if
/// the position confirmed under the lock leads to the same path, and like
/// every page it is applied and stored only after the account is confirmed.
#[expect(
    clippy::too_many_lines,
    reason = "The delta round coordinates account and store state"
)]
fn refresh(
    directory: Option<&[u16]>,
    window: &Window,
    zone: &str,
    owner: usize,
    gate: &worker::AccountGate,
    tag: usize,
) -> Result<Agenda, RefreshError> {
    let page_size = Cell::new(graph::DELTA_PAGE_SIZE);
    let size = &page_size;
    // Graph sends UTC; events are shown in the current Windows time zone.
    let local = time::current_zone().map_err(|_| Cause::Local)?;
    let times = calendar::from_utc(|utc| time::to_local_in(&local, utc));
    let times: &calendar::TimeReader<'_> = &times;
    let token = acquire(&graph::CALENDAR_SCOPES)?;
    if let Some(agenda) = recent(directory, &token, window, zone, times) {
        return Ok(agenda);
    }
    let start = graph::calendar_delta_path(window.start, window.end);
    let guess = predict(directory, window, zone, times).unwrap_or_else(|| start.clone());
    let session = Session::with_token(token, directory)?;
    let (me, delta) = initial(
        size,
        |page_size| {
            request(owner, || {
                session.batch(&guess, &graph::prefer_delta(page_size))
            })
        },
        || request(owner, || session.fetch(graph::ME_PATH, None, None)),
    )
    .map_err(|error| match error {
        WorkError::Paused => RefreshError::Paused(None),
        WorkError::Cause(cause) => RefreshError::Cause(cause),
    })?;
    let object = calendar::parse_object_id(&me).map_err(|_| Cause::Malformed)?;
    if !matches_broker(&object, token::verified_object().as_deref()) {
        return Err(RefreshError::Cause(Cause::Malformed));
    }
    let refreshed = time::clock().map_err(|_| Cause::Local)?.now;
    let now = time::utc_now().map_err(|_| Cause::Local)?;
    let mut note = Note::Stored;
    let mut store = None;
    let mut expected = CalendarSync::default();
    if let Some(directory) = directory {
        match cache::confirm(directory, &object, || gate.is_current(tag)) {
            Ok(Some((identity, position))) => {
                if identity == Identity::Changed {
                    note = Note::AccountChanged;
                }
                store = Some(Owned {
                    directory,
                    object: &object,
                });
                expected = position;
            }
            Ok(None) => return Err(RefreshError::Cause(Cause::Local)),
            Err(_) => note = Note::StoreUnavailable,
        }
    }
    if store.is_none() && note == Note::Stored {
        note = Note::StoreUnavailable;
    }
    #[cfg(feature = "broker-auth")]
    if note == Note::Stored
        && gate.is_current(tag)
        && !worker::post_tagged(
            owner as HWND,
            LIVE_MESSAGE,
            tag,
            alloc::boxed::Box::new(Outcome::ParticipantAccountReady(object.clone())),
        )
    {
        store_diagnostic(c"OpenCompanion: participant account confirmation unavailable.");
    }
    #[cfg(feature = "broker-auth")]
    if let Some(owned) = store {
        save_profile(owned, &object, &me, now);
    }
    drop(me);
    if let Some(status @ (429 | 503)) = delta.as_ref().map(|part| part.status) {
        return Err(RefreshError::ConfirmedFailure(
            session.part_throttle_cause(&guess, status),
            object,
            note,
        ));
    }
    let mut dataset = empty();
    let mut first = start.clone();
    let mut generation = Generation::default();
    let mut staged = false;
    let mut read_failure_note = None;
    if let Some(owned) = store {
        let snapshot = match cache::round_snapshot(owned, times) {
            Ok(snapshot) => Some(snapshot),
            Err(cache::SnapshotError::OwnerChanged) => {
                return Err(RefreshError::ConfirmedFailure(Cause::Local, object, note));
            }
            Err(cache::SnapshotError::Store) => {
                store = None;
                note = Note::StoreUnavailable;
                None
            }
        };
        if let Some(((position, snapshot), saved, is_staged)) = snapshot {
            expected = position;
            generation = snapshot;
            let saved = if let Ok(saved) = saved {
                saved
            } else {
                read_failure_note = Some(note);
                note = Note::StoreUnavailable;
                None
            };
            if let Some(stored) = saved {
                if let Some(path) = continuation(&expected, window.monday, zone, &stored) {
                    dataset = stored;
                    first = path;
                    staged = is_staged;
                }
            }
        }
    }
    let continuing = first != start;
    let mut prefetched = if first == guess {
        delta.and_then(|part| {
            let outcome = delta_outcome(part.status, &part.body, times);
            if matches!(&outcome, Err(Fetch::Cause(Cause::TooLarge))) && shrink(size) {
                None
            } else {
                Some((guess, outcome))
            }
        })
    } else {
        None
    };
    let mut round = StoreRound::new(
        store,
        (expected, generation),
        window.monday,
        zone,
        (refreshed, now),
        || time::utc_now().ok(),
        (
            |path: &str| match prefetched.take_if(|(first, _)| first == path) {
                Some((_, outcome)) => outcome,
                None => page(&session, path, size, times, owner),
            },
            |_: &Calendar| {
                view_pages(
                    window.start,
                    window.end,
                    graph::CALENDAR_VIEW_PAGE_SIZE,
                    times,
                    |path| request(owner, || session.fetch(path, None, None)),
                )
                .and_then(|view| {
                    if view.events.iter().any(|event| event.id.is_empty()) {
                        Err(WorkError::Cause(Cause::Malformed))
                    } else {
                        Ok(view)
                    }
                })
                .map_err(|error| match error {
                    WorkError::Paused => Fetch::Paused,
                    WorkError::Cause(cause) => Fetch::Cause(cause),
                })
            },
        ),
    );
    if !continuing || staged {
        round.begin_new_round();
    }
    let mut fetched = true;
    match sync::run(&mut round, &mut dataset, first) {
        Ok(()) => {}
        Err(Stop::Io(Interrupt::Fetch(Fetch::Rejected(_)))) if continuing => {
            // Graph no longer knows the stored position: one new round.
            dataset = empty();
            round.begin_new_round();
            sync::run(&mut round, &mut dataset, start)
                .map_err(|stop| refresh_stop(&stop, &object, note))?;
        }
        Err(Stop::Io(Interrupt::Conflict)) => {
            fetched = false;
            // Another instance moved the position; show what it stored, but
            // only while the store is still this account's.
            let (mut saved, position) = store
                .and_then(|owned| {
                    cache::read_calendar_owned_position(
                        owned.directory,
                        owned.object,
                        times,
                        Source::Store,
                    )
                    .ok()
                    .flatten()
                })
                .ok_or_else(|| {
                    RefreshError::ConfirmedFailure(Cause::Local, object.clone(), note)
                })?;
            saved.cached_at = position.synced.and_then(time::to_local);
            dataset = saved;
        }
        Err(stop) => return Err(refresh_stop(&stop, &object, note)),
    }
    if !round.stored() && note == Note::Stored {
        note = Note::StoreUnavailable;
    }
    if fetched && round.stored() {
        if let Some(previous) = read_failure_note {
            note = previous;
        }
    }
    if fetched {
        dataset.cached_at = Some(
            round
                .completed()
                .and_then(time::to_local)
                .ok_or(Cause::Local)?,
        );
    }
    drop(round);
    drop(session);
    Ok(Agenda {
        calendar: dataset,
        cached: !fetched,
        note,
        object,
    })
}

fn search(
    directory: Option<&[u16]>,
    query: &str,
    owner: usize,
) -> Result<SearchResults, WorkError> {
    let session = Session::open(directory, &graph::CALENDAR_SCOPES)?;
    let request = graph::search_body(query);
    let body = self::request(owner, || {
        session.fetch(graph::SEARCH_PATH, None, Some(request.as_bytes()))
    })?;
    drop(session);
    calendar::parse_search(&body, time::to_local).map_err(|_| WorkError::Cause(Cause::Malformed))
}

/// `calendarView` pages for days outside the store's window. Like Search, the
/// answer is shown and never stored.
fn range(
    directory: Option<&[u16]>,
    start: DateTime,
    end: DateTime,
    owner: usize,
) -> Result<Calendar, WorkError> {
    let local = time::current_zone().map_err(|_| Cause::Local)?;
    let times = calendar::from_utc(|utc| time::to_local_in(&local, utc));
    let session = Session::open(directory, &graph::CALENDAR_SCOPES)?;
    view_pages(start, end, graph::CALENDAR_VIEW_PAGE_SIZE, &times, |path| {
        request(owner, || session.fetch(path, None, None))
    })
}

/// The signed-in user's photo; a 404 means the user has none.
fn photo(directory: Option<&[u16]>, owner: usize) -> Result<Option<Vec<u8>>, WorkError> {
    super::net::me_photo(directory, &graph::CALENDAR_SCOPES, owner)
        .ok_or(WorkError::Paused)?
        .map_err(WorkError::Cause)
}

/// Releases the token immediately if the caller only needed its claims.
pub(super) fn claims() -> Result<tokens::Claims, tokens::Error> {
    let token = token::acquire(graph::resource(), &graph::CALENDAR_SCOPES)?;
    tokens::claims(&token)
}
