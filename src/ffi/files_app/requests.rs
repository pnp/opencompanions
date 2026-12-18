use super::{
    Cause, Error, FILES_MESSAGE, FilesUi, GetTickCount64, KillTimer, NOUN, Ordering, Outcome, ROW,
    SEARCH_PAUSE_MS, SEARCH_TIMER, SERVER_MIN_CHARS, SetTimer, State, String, Suggested, Vec,
    failure_state, files_net, redraw_all, stored_people, time, worker,
};

impl FilesUi {
    /// A query or filter change: filter locally, reset the selection and
    /// announce the result count.
    pub(super) fn apply_query(&mut self) -> Result<(), Error> {
        self.retries.clear(1);
        self.query.generation = self.query.generation.wrapping_add(1);
        self.latest_search
            .store(self.query.generation, Ordering::Relaxed);
        self.searching = false;
        self.search_deadline = None;
        // An older query's server tier leaves with the query.
        let stale = self.live.as_mut().is_some_and(|live| {
            live.server_generation = None;
            live.server_partial = false;
            live.server_next = 0;
            !core::mem::take(&mut live.server).is_empty()
        });
        if stale {
            self.set_lists()?;
        }
        self.notice = None;
        self.smart_changed()?;
        if !self.smart_route() && self.query.text.encode_utf16().count() > 256 {
            self.notice = Some(String::from(
                "File-name searches allow at most 256 characters",
            ));
        }
        self.feed.set_filter(
            if self.smart_route() {
                ""
            } else {
                &self.query.text
            },
            &self.locale,
        )?;
        self.recount();
        self.schedule_search()?;
        self.show_status()?;
        self.position()
    }

    /// Live mode: a server search after a pause in typing or a filter change.
    pub(super) fn schedule_search(&mut self) -> Result<(), Error> {
        // SAFETY: Kills this window's own timer; harmless if not running.
        unsafe { KillTimer(self.parent, SEARCH_TIMER) };
        self.search_deadline = None;
        if self.smart_route() || self.query.text.encode_utf16().count() > 256 {
            return Ok(());
        }
        let wanted = self.query.text.trim().chars().count() >= SERVER_MIN_CHARS
            || self.query.kind.is_some()
            || self.query.activity.is_some()
            || self.query.person.is_some();
        if self
            .live
            .as_ref()
            .is_some_and(|live| live.server_generation != Some(self.query.generation))
            && !self.searching
            && wanted
            && !self.retries.pending(1)
            && super::super::app::visible(self.parent)
            && self.confirmed()
        {
            // SAFETY: The parent is this thread's live window; no callback,
            // so the timer posts WM_TIMER, which the module claims.
            if unsafe { SetTimer(self.parent, SEARCH_TIMER, SEARCH_PAUSE_MS, None) } == 0 {
                return Err(Error::Window);
            }
            // SAFETY: GetTickCount64 has no preconditions.
            self.search_deadline = Some(unsafe { GetTickCount64() } + u64::from(SEARCH_PAUSE_MS));
        }
        Ok(())
    }

    /// Starts the server search for the current query generation; an older
    /// answer that arrives later is dropped.
    pub(super) fn start_search(&mut self) -> Result<(), Error> {
        // SAFETY: Kills this window's own timer; harmless if not running.
        unsafe { KillTimer(self.parent, SEARCH_TIMER) };
        let preserve_notice = self.search_deadline.is_some();
        self.search_deadline = None;
        self.start_search_at(0, preserve_notice)
    }

    fn start_search_at(&mut self, offset: usize, preserve_notice: bool) -> Result<(), Error> {
        if self.smart_route() {
            return Ok(());
        }
        if self.query.text.encode_utf16().count() > 256 {
            return self.say("File-name searches allow at most 256 characters");
        }
        if self.searching || !super::super::app::visible(self.parent) || !self.confirmed() {
            return Ok(());
        }
        let Some(live) = &self.live else {
            return Ok(());
        };
        let (directory, address) = (live.directory.clone(), live.address.clone());
        let object = live.confirmed.then(|| live.owner.clone());
        let (generation, text, activity, kind) = (
            self.query.generation,
            self.query.text.clone(),
            self.query.activity,
            self.query.kind,
        );
        let person = self
            .query
            .person
            .and_then(|index| self.people.get(index))
            .map(|person| person.address.clone());
        let tag = self.account as usize;
        let window = self.parent as usize;
        let latest = alloc::sync::Arc::clone(&self.latest_search);
        let job = move || {
            files_net::search(
                directory.as_deref(),
                (generation, &latest, offset, window),
                &text,
                (activity, person, kind),
                address,
                object,
            )
        };
        #[cfg(test)]
        let started = if let Some(searches) = &mut self.intercepted_searches {
            searches.push(offset);
            true
        } else {
            worker::start(self.parent, FILES_MESSAGE, tag, job)
        };
        #[cfg(not(test))]
        let started = worker::start(self.parent, FILES_MESSAGE, tag, job);
        self.searching = started;
        self.search_offset = offset;
        if started {
            self.hold_progress();
            if preserve_notice && self.notice.is_some() {
                self.show_status()?;
                return Ok(redraw_all(self.parent, false)?);
            }
        }
        self.say(if started && offset > 0 {
            "Loading more files..."
        } else if started {
            "Searching all files..."
        } else if offset > 0 {
            "Couldn't load more files"
        } else {
            "Couldn't search all files"
        })
    }

    /// Page only typed searches, on a user's movement to the list's end.
    pub(super) fn next_page(&self) -> Option<usize> {
        if self.details.is_some()
            || self.picker.is_some()
            || self.searching
            || self.query.text.trim().is_empty()
            || self.feed.list().scroll() < self.feed.list().max_scroll().saturating_sub(ROW)
        {
            return None;
        }
        let live = self.live.as_ref()?;
        (live.server_generation == Some(self.query.generation)
            && live.server_partial
            && live.server_next > 0)
            .then_some(live.server_next)
    }

    pub(super) fn load_more(&mut self) -> Result<(), Error> {
        if self.smart_route() {
            return Ok(());
        }
        if let Some(offset) = self.next_page() {
            self.start_search_at(offset, false)?;
        }
        Ok(())
    }

    pub(super) fn retry_timer(&mut self) -> Result<(), Error> {
        if !super::super::app::visible(self.parent) {
            return Ok(());
        }
        let now = time::utc_now().map_err(|_| Error::Window)?.seconds();
        if self.retries.take_due(now, 0) == Some(self.account as usize) {
            self.start_refresh()?;
        }
        if self.retries.take_due(now, 1) == Some(self.query.generation as usize) {
            let offset = self.retry_page;
            let valid = offset == 0
                || self.live.as_ref().is_some_and(|live| {
                    live.server_generation == Some(self.query.generation)
                        && live.server_next == offset
                });
            if valid {
                self.start_search_at(offset, false)?;
            }
        }
        if let Some(generation) = self.retries.take_due(now, 2) {
            if self
                .picker
                .as_ref()
                .is_some_and(|picker| picker.generation as usize == generation)
            {
                self.start_people_search()?;
            }
        }
        if self.retries.take_due(now, 3) == Some(self.account as usize) {
            self.photo_asked = false;
            self.ask_photo();
        }
        self.retries
            .arm(self.parent)
            .map_err(|()| Error::RetryTimer)
    }

    /// The first refresh of a live feed that is not fresh.
    pub(super) fn start_refresh(&mut self) -> Result<(), Error> {
        if !super::super::app::visible(self.parent) {
            return Ok(());
        }
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        // Broker-confirmed fresh data needs no account or feed request.
        if (!live.due && live.confirmed) || live.refreshing {
            return Ok(());
        }
        let directory = live.directory.clone();
        let feed = live.due;
        let gate = self.account_gate.clone();
        let tag = self.account as usize;
        let window = self.parent as usize;
        self.state = if matches!(self.state, State::CacheUnavailable) {
            State::CacheUnavailable
        } else if self.files.is_empty() && live.refreshed.is_none() {
            State::Loading
        } else {
            State::Refreshing {
                updated: live
                    .refreshed
                    .and_then(time::to_local)
                    .and_then(|value| time::fetched(value).ok())
                    .unwrap_or_default(),
            }
        };
        live.refreshing = worker::start(self.parent, FILES_MESSAGE, tag, move || {
            files_net::refresh(directory.as_deref(), feed, window, &gate, tag)
        });
        if live.refreshing {
            self.hold_progress();
        } else {
            self.state = State::Failed {
                kept: !self.files.is_empty(),
            };
        }
        self.show_status()
    }

    /// A worker's result, posted with the account generation it was started
    /// for in `wparam`.
    pub(super) fn receive(&mut self, tag: usize, outcome: Outcome) -> Result<(), Error> {
        if tag != self.account as usize {
            return Ok(());
        }
        self.deliver(outcome)
    }

    /// Whether account and displayed data are confirmed (fixtures need no check).
    pub(super) fn confirmed(&self) -> bool {
        self.live.as_ref().is_none_or(|live| live.confirmed)
    }

    /// The token belongs to another account than the shown rows: everything
    /// owned by the previous account goes at once, older jobs are dropped by
    /// the new generation, and the feed is fetched again.
    pub(super) fn reset_account(&mut self) {
        self.smart.busy = false;
        self.smart.submitted = false;
        self.smart.files.clear();
        self.smart.cache = None;
        self.smart.owner = None;
        self.smart.message = None;
        for slot in 0..4 {
            self.retries.clear(slot);
        }
        self.account = self.account.wrapping_add(1);
        self.account_gate.advance(self.account as usize);
        self.onedrive = core::cell::OnceCell::new();
        self.files = Vec::new();
        self.people = Vec::new();
        self.known = Vec::new();
        self.details = None;
        self.query.person = None;
        self.query.generation = self.query.generation.wrapping_add(1);
        self.latest_search
            .store(self.query.generation, Ordering::Relaxed);
        self.searching = false;
        self.search_deadline = None;
        // SAFETY: This timer belongs to the window's UI thread.
        unsafe { KillTimer(self.parent, SEARCH_TIMER) };
        self.photo = None;
        self.photo_asked = false;
        self.photo_in_flight = false;
        if let Some(picker) = &mut self.picker {
            picker.server = Vec::new();
            picker.server_generation = None;
            picker.searching = false;
        }
        // (Suggested people were moved out of `live` at start.)
        if let Some(live) = &mut self.live {
            live.address = None;
            live.refreshed = None;
            live.cached = false;
            live.cache_unsaved = false;
            live.feed_partial = false;
            live.server = Vec::new();
            live.server_generation = None;
            live.server_partial = false;
            live.server_next = 0;
        }
    }

    /// A feed refresh or account check. Every failure settles here: only an
    /// account change found by a successful check (with no feed fetched
    /// for the new account yet) asks for another refresh. Returns whether
    /// it does.
    fn deliver_feed(&mut self, result: Result<files_net::Loaded, Cause>) -> bool {
        let loaded = match result {
            Ok(loaded) => loaded,
            Err(cause) => {
                if let Some(live) = &mut self.live {
                    live.refreshing = false;
                }
                self.state = failure_state(cause, !self.files.is_empty());
                return false;
            }
        };
        // The view's rows and people were read for `owner`; a different
        // confirmed account clears them as a store change does.
        let other = self.live.as_ref().is_some_and(|live| {
            !live.owner.is_empty() && !live.owner.eq_ignore_ascii_case(&loaded.object)
        });
        if loaded.changed || other {
            self.reset_account();
        }
        if loaded.confirmed && self.people.is_empty() && self.known.is_empty() {
            let people = self.live.as_ref().and_then(|live| {
                live.directory
                    .as_deref()
                    .map(|directory| stored_people(directory, &loaded.object))
            });
            if let Some((suggestions, known)) = people {
                self.people = suggestions
                    .into_iter()
                    .map(|(person, photo)| Suggested::new(&self.locale, &person, photo))
                    .collect();
                self.known = known;
            }
        }
        let Some(live) = &mut self.live else {
            return false;
        };
        live.refreshing = false;
        live.owner = loaded.object;
        if !loaded.confirmed {
            // Fail closed, visibly: stored rows keep their actions off.
            live.confirmed = false;
            live.unconfirmed = true;
            self.state = State::Failed {
                kept: !self.files.is_empty(),
            };
            return false;
        }
        live.confirmed = true;
        live.unconfirmed = false;
        live.address = loaded.address.or(live.address.take());
        if let Some(feed) = loaded.files {
            live.cache_unsaved = live.directory.is_some() && !loaded.stored;
            live.due = false;
            live.refreshed = loaded.fetched;
            live.cached = false;
            live.feed_partial = feed.partial;
            self.files = feed.files;
            self.state = State::Ready {
                shown: 0,
                partial: feed.partial,
            };
            false
        } else if loaded.changed || other {
            // The previous account's fresh rows went: fetch this account's
            // feed (once: that refresh always asks for the feed).
            live.due = true;
            self.state = State::Loading;
            true
        } else {
            // A reopen can make the feed due while an account-only check
            // is still in flight.
            if !live.due {
                self.state = State::Ready {
                    shown: 0,
                    partial: live.feed_partial,
                };
            }
            live.due
        }
    }

    /// A worker's result. A search answer counts only for the generation it
    /// was started for; a refresh replaces the stored rows and keeps focus on
    /// a surviving file.
    #[expect(
        clippy::too_many_lines,
        reason = "Dispatches the distinct worker outcomes"
    )]
    fn deliver(&mut self, outcome: Outcome) -> Result<(), Error> {
        if self.live.is_none() {
            return Ok(());
        }
        let follow_up = match outcome {
            Outcome::FeedStopped(loaded, cause) => {
                self.deliver_feed(Ok(loaded));
                self.retries
                    .record(self.parent, 0, self.account as usize, cause)
                    .map_err(|()| Error::RetryTimer)?;
                self.deliver_feed(Err(cause))
            }
            Outcome::PausedFeed(loaded) => {
                if let Some(loaded) = loaded {
                    self.deliver_feed(Ok(loaded));
                } else if let Some(live) = &mut self.live {
                    live.refreshing = false;
                }
                self.state = if self
                    .live
                    .as_ref()
                    .is_some_and(|live| live.due || !live.confirmed)
                {
                    State::Paused
                } else {
                    State::Ready {
                        shown: 0,
                        partial: self.live.as_ref().is_some_and(|live| live.feed_partial),
                    }
                };
                self.pause_retry(0, self.account as usize)?;
                false
            }
            Outcome::PausedSearch(generation, offset) => {
                if generation != self.query.generation
                    || (offset != 0
                        && !self.live.as_ref().is_some_and(|live| {
                            live.server_generation == Some(generation) && live.server_next == offset
                        }))
                {
                    return Ok(());
                }
                self.searching = false;
                self.retry_page = offset;
                self.notice = Some(String::from("Search paused \u{b7} reopen to continue"));
                self.pause_retry(1, generation as usize)?;
                false
            }
            Outcome::PausedPeople(generation) => {
                let Some(picker) = &mut self.picker else {
                    return Ok(());
                };
                if picker.generation != generation {
                    return Ok(());
                }
                picker.searching = false;
                self.pause_retry(2, generation as usize)?;
                false
            }
            Outcome::PausedPhoto => {
                self.photo_in_flight = false;
                self.pause_retry(3, self.account as usize)?;
                return Ok(());
            }
            Outcome::Photo(result) => {
                self.photo_in_flight = false;
                if let Err(cause) = result {
                    self.retries
                        .record(self.parent, 3, self.account as usize, cause)
                        .map_err(|()| Error::RetryTimer)?;
                } else {
                    self.retries.clear(3);
                }

                return self.apply_photo(result);
            }
            Outcome::People(generation, result) => return self.deliver_people(generation, result),
            Outcome::Feed(result) => {
                if let Err(cause) = &result {
                    self.retries
                        .record(self.parent, 0, self.account as usize, *cause)
                        .map_err(|()| Error::RetryTimer)?;
                } else {
                    self.retries.clear(0);
                }
                let follow_up = self.deliver_feed(result);
                if self.confirmed() {
                    self.schedule_search()?;
                    self.schedule_people_search();
                    self.ask_photo();
                }
                follow_up
            }
            Outcome::Search(generation, result) => {
                if generation != self.query.generation {
                    return Ok(());
                }
                if let Err(cause) = &result {
                    self.retry_page = 0;
                    self.retries
                        .record(self.parent, 1, generation as usize, *cause)
                        .map_err(|()| Error::RetryTimer)?;
                } else {
                    self.retries.clear(1);
                }
                self.deliver_search(generation, 0, result);
                false
            }
            Outcome::SearchPage(generation, offset, result) => {
                if generation != self.query.generation
                    || !self.live.as_ref().is_some_and(|live| {
                        live.server_generation == Some(generation) && live.server_next == offset
                    })
                {
                    return Ok(());
                }
                if let Err(cause) = &result {
                    self.retry_page = offset;
                    self.retries
                        .record(self.parent, 1, generation as usize, *cause)
                        .map_err(|()| Error::RetryTimer)?;
                } else {
                    self.retries.clear(1);
                }
                self.deliver_search(generation, offset, result);
                false
            }
        };
        if self.restore_smart_query()? {
            self.apply_query()?;
        }
        if follow_up && super::super::app::visible(self.parent) {
            self.start_refresh()?;
        }
        if self.photo_check_on_reopen() {
            self.photo_asked = false;
            self.ask_photo();
        }
        self.set_lists()?;
        if self.picker.is_some() {
            self.set_picker_rows(false)?;
        }
        self.recount();
        self.name_chips()?;
        self.show_status()?;
        self.name_actions()?;
        self.position()?;
        Ok(redraw_all(self.parent, false)?)
    }

    fn pause_retry(&mut self, slot: usize, key: usize) -> Result<(), Error> {
        if !self.retries.pending(slot) {
            self.retries
                .postpone(self.parent, slot, key)
                .map_err(|()| Error::RetryTimer)?;
        }
        Ok(())
    }

    fn deliver_search(
        &mut self,
        generation: u32,
        offset: usize,
        result: Result<files_net::Found, Cause>,
    ) {
        self.searching = false;
        if offset == 0 {
            self.search_deadline = None;
            // SAFETY: This timer belongs to the window's UI thread.
            unsafe { KillTimer(self.parent, SEARCH_TIMER) };
        }
        match result {
            Ok(found) => {
                let Some(live) = &mut self.live else {
                    return;
                };
                live.address = found.address.or(live.address.take());
                if offset == 0 {
                    live.server.clear();
                }
                for file in found.files {
                    if !live.server.iter().any(|known| known.id == file.id) {
                        live.server.push(file);
                    }
                }
                live.server_generation = Some(generation);
                let next = offset
                    .checked_add(found.hit_count)
                    .filter(|next| i32::try_from(*next).is_ok());
                let stalled = found.partial && (found.hit_count == 0 || next.is_none());
                live.server_partial = found.partial && !stalled;
                live.server_next = next.unwrap_or(offset);
                self.notice = if stalled {
                    Some(String::from("Couldn't load more files: invalid Graph page"))
                } else {
                    found.correction.map(|corrected| {
                        let mut message = String::from("Showing results for ");
                        message.push_str(&companion::text::neutralize(&corrected));
                        message
                    })
                };
            }
            Err(cause) => {
                let mut text = String::from(if offset == 0 {
                    "Couldn't search all files: "
                } else {
                    "Couldn't load more files: "
                });
                text.push_str(&failure_state(cause, true).text(NOUN));
                self.notice = Some(text);
            }
        }
    }
}
