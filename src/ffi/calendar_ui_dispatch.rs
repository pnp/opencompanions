use super::super::live::{Agenda, Note, Outcome};
use super::super::{app, utf};
#[cfg(any(test, debug_assertions))]
use super::FIXTURE;
use super::{
    CalendarUi, Cause, Date, Error, Failure, OTHER_DAYS, PROGRESS_DELAY_MS, PROGRESS_TIMER,
    SEARCH_DELAY_MS, SEARCH_TIMER, SetTimer, String, ToString, WINDOW_DAYS, diagnostic,
    failure_label, failure_text, live, page_notice, range_retry_key, same_event, time, worker,
};

/// Account-scoped Graph jobs and optional category metadata.
pub(super) struct Live {
    pub(super) refreshing: bool,
    pub(super) searching: bool,
    pub(super) queued: bool,
    pub(super) generation: u32,
    pub(super) account: u32,
    pub(super) gate: worker::AccountGate,
    pub(super) owner: Option<String>,
    pub(super) participant_account_ready: Option<usize>,
    pub(super) categories: alloc::vec::Vec<companion::calendar_categories::Category>,
    pub(super) categories_state: CategoryState,
    pub(super) categories_fetched: Option<i64>,
    pub(super) category_wait: super::super::calendar_category_net::AccountWait,
    pub(super) presence: super::presence_controller::State,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum CategoryState {
    Idle,
    Pending,
    Done,
}

impl Live {
    pub(super) fn new(owner: Option<String>) -> Self {
        Self {
            refreshing: false,
            searching: false,
            queued: false,
            generation: 0,
            account: 0,
            gate: worker::AccountGate::new(0),
            owner,
            participant_account_ready: None,
            categories: alloc::vec::Vec::new(),
            categories_state: CategoryState::Idle,
            categories_fetched: None,
            category_wait: super::super::calendar_category_net::AccountWait::default(),
            presence: super::presence_controller::State::default(),
        }
    }
}

impl CalendarUi {
    /// Fills an expanded server result (Search returns no links, organizer
    /// or attendees) from the same event in the store or the fetched days,
    /// else asks Graph for the events in its own time range. Local results
    /// are store events already. Enrichment never blocks: the card shows
    /// what it has meanwhile.
    pub(super) fn enrich_result(&mut self, index: usize) -> Result<(), Error> {
        if !app::visible(self.parent) {
            return Ok(());
        }
        let Some(server) = index
            .checked_sub(self.local)
            .and_then(|row| self.server_rows.get(row).copied())
        else {
            return Ok(());
        };
        let Some(result) = self
            .results
            .as_ref()
            .and_then(|results| results.events.get(server))
        else {
            return Ok(());
        };
        if result.outlook.is_some() || result.organizer.is_some() {
            return Ok(());
        }
        let found = [&self.calendar, &self.other_calendar]
            .into_iter()
            .flatten()
            .find_map(|calendar| same_event(calendar, result))
            .cloned();
        if let Some(found) = found {
            return self.merge_result(server, &found);
        }
        let (start, end) = (result.utc_start, result.utc_end);
        let Some(live) = &self.live else {
            return Ok(());
        };
        let job = live::Job::Detail {
            generation: live.generation,
            index: server,
            start,
            end,
        };
        if !live::start(self.parent, self.tag(), job) {
            diagnostic(
                c"OpenCompanion: detail request did not start."
                    .as_ptr()
                    .cast(),
            );
        }
        Ok(())
    }

    pub(in super::super) fn refresh(&mut self) -> Result<(), Error> {
        if !app::visible(self.parent) {
            return Ok(());
        }
        let tag = self.tag();
        let Some(live) = &self.live else {
            #[cfg(not(any(test, debug_assertions)))]
            return Err(Error::Window);
            #[cfg(any(test, debug_assertions))]
            return self.refresh_fixture(FIXTURE);
        };
        if live.refreshing {
            return Ok(());
        }
        let clock = self.read_clock()?;
        let monday = clock.now.date.monday().ok_or(Error::Clock)?;
        let (start, end) = time::current_zone()
            .and_then(|zone| time::local_days_utc(&zone, monday, WINDOW_DAYS))
            .map_err(|_| Error::Clock)?;
        let job = live::Job::Refresh {
            window: live::Window { monday, start, end },
            zone: clock.zone,
            gate: live.gate.clone(),
            tag,
        };
        if live::start(self.parent, tag, job) {
            self.cancel_participant_jobs();
            if let Some(live) = &mut self.live {
                live.refreshing = true;
                live.participant_account_ready = None;
            }
            let mut status = String::from(if self.calendar.is_some() {
                "Cached \u{b7} Refreshing calendar..."
            } else if self.status.starts_with("Cache unavailable") {
                "Cache unavailable \u{b7} Loading calendar..."
            } else {
                "Loading calendar..."
            });
            if let Some(fetched) = self
                .calendar
                .as_ref()
                .and_then(|calendar| calendar.cached_at)
            {
                status.push_str(" \u{b7} Updated ");
                status.push_str(&time::fetched(fetched).map_err(|_| Error::Clock)?);
            }
            self.status = page_notice(&status, self.calendar.as_ref());
            self.loading = true;
            self.hold_progress();
            self.show_status()
        } else {
            self.show_failure(Cause::Local)
        }
    }

    /// A worker's result, posted with the account generation it was started
    /// for in `wparam`.
    pub(in super::super) fn receive(&mut self, tag: usize, outcome: Outcome) -> Result<(), Error> {
        if tag != self.tag() {
            return Ok(());
        }
        self.deliver(outcome)
    }

    /// The account generation jobs are started with.
    pub(super) fn tag(&self) -> usize {
        self.live.as_ref().map_or(0, |live| live.account as usize)
    }

    /// The refresh found another account than the shown data's: everything
    /// the previous account owned (search results, fetched days, the
    /// photo, the selection, running jobs) goes at once, and older jobs are
    /// dropped by the new generation. The refreshed agenda replaces the
    /// rest.
    pub(super) fn reset_account(&mut self) {
        for slot in 0..7 {
            self.retries.clear(slot);
        }
        if let Some(live) = &mut self.live {
            live.account = live.account.wrapping_add(1);
            live.gate.advance(live.account as usize);
            live.refreshing = false;
            live.participant_account_ready = None;
            live.generation = live.generation.wrapping_add(1);
            live.searching = false;
            live.queued = false;
            live.categories.clear();
            live.categories_state = CategoryState::Idle;
            live.categories_fetched = None;
            live.category_wait = super::super::calendar_category_net::AccountWait::default();
            live.presence.clear();
        }
        self.results = None;
        self.listed.clear();
        self.server_rows.clear();
        self.local = 0;
        self.other_calendar = None;
        self.other_first = None;
        self.other_failure = None;
        self.other_due = false;
        self.selected_event = None;
        self.chosen_card = None;
        self.expanded = false;
        self.confirmed = false;
        self.photo = None;
        self.participants = None;
        self.invalidate_participant_jobs();
        self.photo_asked = false;
        self.photo_in_flight = false;
    }

    /// Applies a worker result posted to the window.
    #[expect(
        clippy::too_many_lines,
        reason = "Dispatches the distinct worker outcomes"
    )]
    pub(in super::super) fn deliver(&mut self, outcome: Outcome) -> Result<(), Error> {
        match outcome {
            Outcome::Paused(paused) => self.paused(paused),
            Outcome::Refresh(result) => {
                if let Some(live) = &mut self.live {
                    live.refreshing = false;
                    live.participant_account_ready = None;
                }

                match result {
                    Ok(agenda) => {
                        self.retries.clear(0);
                        self.apply_agenda(agenda)
                    }
                    Err(cause) => {
                        self.retries
                            .record(self.parent, 0, self.tag(), cause)
                            .map_err(|()| Error::RetryTimer)?;
                        self.show_failure(cause)
                    }
                }
            }
            Outcome::RefreshFailure(cause, object, note) => {
                if let Some(live) = &mut self.live {
                    live.refreshing = false;
                    live.participant_account_ready = None;
                }
                let other = self.live.as_mut().is_some_and(|live| {
                    let other = live
                        .owner
                        .as_deref()
                        .is_none_or(|owner| !owner.eq_ignore_ascii_case(&object));
                    live.owner = Some(object);
                    other
                });
                if other || note == Note::AccountChanged {
                    self.reset_account();
                    self.calendar = None;
                }
                self.confirmed = note != Note::StoreUnavailable;
                let tag = self.tag();
                if let Some(live) = &mut self.live {
                    live.participant_account_ready = self.confirmed.then_some(tag);
                }
                self.restore_cached_photo();
                self.ask_photo();
                self.retries
                    .record(self.parent, 0, self.tag(), cause)
                    .map_err(|()| Error::RetryTimer)?;
                self.show_failure(cause)
            }
            Outcome::ParticipantAccountReady(object) => {
                let tag = self.tag();
                if let Some(live) = &mut self.live {
                    if live.refreshing
                        && live
                            .owner
                            .as_deref()
                            .is_some_and(|owner| owner.eq_ignore_ascii_case(&object))
                    {
                        live.participant_account_ready = Some(tag);
                        self.prepare_participants();
                        self.invalidate()?;
                    }
                }
                Ok(())
            }
            Outcome::Range(first, result) => {
                if self.other_first == Some(first) {
                    if let Err(cause) = result {
                        self.retries
                            .record(self.parent, 2, range_retry_key(first), cause)
                            .map_err(|()| Error::RetryTimer)?;
                    } else {
                        self.retries.clear(2);
                    }
                }
                self.apply_other(first, result)
            }
            Outcome::Photo(result) => {
                self.photo_in_flight = false;
                if let Err(cause) = result {
                    self.retries
                        .record(self.parent, 3, self.tag(), cause)
                        .map_err(|()| Error::RetryTimer)?;
                } else {
                    self.retries.clear(3);
                }
                self.apply_photo(result)
            }
            Outcome::Presence(generation, result) => self.receive_presence(generation, result),
            Outcome::PresencePending(generation) => self.note_presence_pending(generation),
            Outcome::PresenceTeamsUnavailable(generation) => {
                self.fallback_presence_to_graph(generation)
            }
            Outcome::ParticipantPhotos(generation, candidates, result) => {
                self.receive_participant_photos(generation, &candidates, result)
            }
            Outcome::Categories(result) => {
                if let Err(cause) = &result {
                    self.retries
                        .record(self.parent, 5, self.tag(), *cause)
                        .map_err(|()| Error::RetryTimer)?;
                } else {
                    self.retries.clear(5);
                }
                if let Some(live) = &mut self.live {
                    live.categories_state = CategoryState::Done;
                    match result {
                        Ok(snapshot)
                            if super::super::calendar_category_net::snapshot_is_current(
                                &snapshot,
                                live.owner.as_deref(),
                            ) =>
                        {
                            live.categories = snapshot.categories;
                            live.categories_fetched = Some(snapshot.fetched);
                        }
                        Ok(_) => {
                            live.categories.clear();
                            live.categories_fetched = None;
                            diagnostic(c"OpenCompanion: category account changed.".as_ptr().cast());
                        }
                        Err(cause) => {
                            live.categories_fetched = None;
                            diagnostic(
                                c"OpenCompanion: category metadata unavailable."
                                    .as_ptr()
                                    .cast(),
                            );
                            self.set_diagnostic(Some(cause));
                        }
                    }
                }
                self.invalidate()
            }
            Outcome::Detail(generation, index, result) => {
                if self
                    .live
                    .as_ref()
                    .is_some_and(|live| live.generation == generation)
                {
                    if let Err(cause) = &result {
                        self.retries
                            .record(self.parent, 4, index, *cause)
                            .map_err(|()| Error::RetryTimer)?;
                    } else {
                        self.retries.clear(4);
                    }
                }
                self.apply_detail(generation, index, result)
            }
            Outcome::Search(generation, result) => {
                let Some(live) = &mut self.live else {
                    return Ok(());
                };
                live.searching = false;
                let current = live.generation == generation;
                if core::mem::take(&mut live.queued) && app::visible(self.parent) {
                    return self.start_search();
                }
                if !current || self.filter.is_empty() {
                    return Ok(());
                }
                let kept = self.keep();
                if let Err(cause) = result {
                    self.retries
                        .record(self.parent, 1, generation as usize, cause)
                        .map_err(|()| Error::RetryTimer)?;
                } else {
                    self.retries.clear(1);
                }
                match result {
                    Ok(results) => {
                        self.search_status = if results.partial {
                            "Search results \u{b7} partial".to_string()
                        } else {
                            "Search results".to_string()
                        };
                        self.results = Some(results);
                    }
                    Err(cause) => {
                        self.results = None;
                        self.set_diagnostic(Some(cause));
                        self.search_status = failure_text(cause);
                        self.search_status
                            .push_str(" \u{b7} showing matches from this view");
                    }
                }
                // The server tier follows the local one; the query is the
                // same, so a focused event keeps focus (5.9 (9)).
                self.scroll = 0;
                self.show_status()?;
                self.rebuild_kept(kept, false)
            }
        }
    }

    pub(super) fn paused(&mut self, paused: live::Paused) -> Result<(), Error> {
        let (slot, key) = match paused {
            live::Paused::Refresh(account) => {
                if let Some(live) = &mut self.live {
                    live.refreshing = false;
                    live.participant_account_ready = None;
                }
                if let Some((object, note)) = account {
                    let other = self.live.as_ref().is_some_and(|live| {
                        live.owner
                            .as_deref()
                            .is_none_or(|owner| !owner.eq_ignore_ascii_case(&object))
                    });
                    if other || note == Note::AccountChanged {
                        self.reset_account();
                        self.calendar = None;
                        self.set_status(String::from("Checking the account..."));
                        if let Some(live) = &mut self.live {
                            live.owner = Some(object);
                        }
                        self.show_status()?;
                        self.rebuild_keeping(false)?;
                    } else if note == Note::StoreUnavailable {
                        self.confirmed = false;
                        self.rebuild_keeping(false)?;
                    }
                }
                let mut status = String::from("Refresh paused \u{b7} reopen to continue");
                if let Some(fetched) = self
                    .calendar
                    .as_ref()
                    .and_then(|calendar| calendar.cached_at)
                {
                    status.push_str(" \u{b7} Updated ");
                    status.push_str(&time::fetched(fetched).map_err(|_| Error::Clock)?);
                }
                self.set_status(status);
                self.show_status()?;
                (0, self.tag())
            }
            live::Paused::Search(generation) => {
                let Some(live) = &mut self.live else {
                    return Ok(());
                };
                live.searching = false;
                live.queued = false;
                if self.filter.is_empty() || live.generation != generation {
                    if !self.filter.is_empty() && app::visible(self.parent) {
                        self.resume_search();
                    }
                    return Ok(());
                }
                (1, generation as usize)
            }
            live::Paused::Range(first) => {
                if self.other_first != Some(first) || !self.other_covers(self.selected_date) {
                    return Ok(());
                }
                let key = range_retry_key(first);
                if self.retries.pending(2) {
                    self.retries.rekey_operation(2, key);
                }
                (2, key)
            }
            live::Paused::Photo => {
                self.photo_in_flight = false;
                (3, self.tag())
            }
            live::Paused::Categories => {
                if let Some(live) = &mut self.live {
                    live.categories_state = CategoryState::Idle;
                }
                self.ask_categories();
                return Ok(());
            }
            live::Paused::Detail(generation, index) => {
                if self
                    .live
                    .as_ref()
                    .is_none_or(|live| live.generation != generation)
                {
                    return Ok(());
                }
                (4, index)
            }
        };
        if !self.retries.pending(slot) {
            self.retries
                .postpone(self.parent, slot, key)
                .map_err(|()| Error::RetryTimer)?;
        }
        Ok(())
    }

    fn apply_agenda(&mut self, agenda: Agenda) -> Result<(), Error> {
        let clock = self.read_clock()?;
        let mut status = String::new();
        if agenda.cached {
            status.push_str("Cached \u{b7} ");
        }
        if let Some(fetched) = agenda.calendar.cached_at {
            status.push_str("Updated ");
            status.push_str(&time::fetched(fetched).map_err(|_| Error::Clock)?);
        } else {
            status.push_str("Calendar loaded \u{b7} fetch time unavailable");
        }
        // The worker stored the events before their link; it reports how.
        // Only a store that confirmed the account enables actions; a failed
        // check is shown and keeps them off (decisions log 2026-11-10).
        // What is shown was read or fetched for `owner`: another confirmed
        // account resets it too, even when another process had already
        // switched the store, so this worker's check found no change.
        let (other, known) = self.live.as_mut().map_or((false, false), |live| {
            let same = live
                .owner
                .as_deref()
                .is_some_and(|owner| owner.eq_ignore_ascii_case(&agenda.object));
            let known = live.owner.is_some();
            live.owner = Some(agenda.object);
            (!same, known)
        });
        let changed = agenda.note == Note::AccountChanged || other;
        if changed {
            self.reset_account();
        }
        let mut notes = String::new();
        if agenda.note == Note::AccountChanged || (other && known) {
            notes.push_str(" \u{b7} account changed, cache cleared");
        }
        if agenda.note == Note::StoreUnavailable {
            notes.push_str(" \u{b7} account couldn't be confirmed; actions unavailable");
        }
        status.push_str(&notes);
        self.confirmed = agenda.note != Note::StoreUnavailable;
        let tag = self.tag();
        if let Some(live) = &mut self.live {
            live.participant_account_ready = self.confirmed.then_some(tag);
        }
        self.restore_cached_photo();
        self.failed = false;
        self.set_status(page_notice(&status, Some(&agenda.calendar)));
        self.set_diagnostic(None);
        self.ask_photo();
        self.apply_calendar(agenda.calendar, clock)?;
        self.ask_categories();
        if changed || self.other_first.is_none() {
            self.fetch_other(self.selected_date)?;
        }

        if changed {
            // The new account's own search results.
            self.start_search()?;
        } else if self.results.is_none() && !self.filter.is_empty() {
            // An account restore may have consumed the old debounce timer.
            // Search only after this refresh confirms the current account.
            unsafe { SetTimer(self.parent, SEARCH_TIMER, SEARCH_DELAY_MS, None) };
        }
        Ok(())
    }

    pub(super) fn ask_categories(&mut self) {
        if !self.confirmed || !app::visible(self.parent) || self.retries.pending(5) {
            return;
        }
        let Some(live) = &mut self.live else { return };
        let Some(object) = live.owner.clone() else {
            return;
        };
        if live.categories_state == CategoryState::Done
            && live.categories_fetched.is_some_and(|fetched| {
                time::utc_now()
                    .ok()
                    .and_then(|now| now.seconds().checked_sub(fetched))
                    .is_some_and(|age| !(0..3600).contains(&age))
            })
        {
            live.categories_state = CategoryState::Idle;
        }
        if live.categories_state != CategoryState::Idle {
            return;
        }
        let tag = live.account as usize;
        let job = live::Job::Categories {
            object,
            gate: live.gate.clone(),
            tag,
            local_wait: live.category_wait.clone(),
        };
        if live::start(self.parent, tag, job) {
            live.categories_state = CategoryState::Pending;
        } else {
            diagnostic(
                c"OpenCompanion: category request did not start."
                    .as_ptr()
                    .cast(),
            );
        }
    }

    pub(super) fn start_search(&mut self) -> Result<(), Error> {
        if !app::visible(self.parent) || !self.confirmed {
            return Ok(());
        }
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        if self.filter.is_empty() {
            return Ok(());
        }
        if live.searching {
            live.queued = true;
            return Ok(());
        }
        live.generation = live.generation.wrapping_add(1);
        let job = live::Job::Search {
            query: utf::utf8(&self.filter, true).ok_or(Error::Search)?,
            generation: live.generation,
        };
        if live::start(self.parent, live.account as usize, job) {
            live.searching = true;
            self.search_status = "Searching...".to_string();
            self.hold_progress();
        } else {
            self.search_status = failure_label(Failure::Failed).to_string();
            self.set_diagnostic(Some(Cause::Local));
        }
        self.show_status()?;
        self.invalidate()
    }

    /// Fetches the days from `date` when they are outside the store's
    /// window and not fetched yet (live mode).
    pub(super) fn fetch_other(&mut self, date: Date) -> Result<(), Error> {
        if !app::visible(self.parent) {
            return Ok(());
        }
        let fetched = self.other_covers(date) && self.other_failure.is_none();
        if !self.confirmed || self.live.is_none() || self.in_window(date) || fetched {
            return Ok(());
        }
        let (start, end) = time::current_zone()
            .and_then(|zone| time::local_days_utc(&zone, date, OTHER_DAYS))
            .map_err(|_| Error::Clock)?;
        self.other_first = Some(date);
        self.other_calendar = None;
        self.other_failure = None;
        // "Loading..." waits 50 ms, like every loading indicator.
        self.other_due = false;
        // SAFETY: The parent is this thread's live window; no callback, so
        // the timer posts WM_TIMER, which the module claims.
        unsafe { SetTimer(self.parent, PROGRESS_TIMER, PROGRESS_DELAY_MS, None) };
        if !live::start(
            self.parent,
            self.tag(),
            live::Job::Range {
                first: date,
                start,
                end,
            },
        ) {
            self.other_failure = Some(Cause::Local);
        }
        Ok(())
    }
}
