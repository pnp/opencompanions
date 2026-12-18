//! People query input, local results and server search.

use super::{
    Cause, Drill, Error, GetWindowTextLengthW, GetWindowTextW, KillTimer, NOUN, PEOPLE_MESSAGE,
    PeopleUi, SEARCH_PAUSE_MS, SEARCH_TIMER, SetFocus, SetTimer, String, Which, failure_state,
    people, people_net, search, worker,
};

impl PeopleUi {
    /// A query change: filter, reset the selection and announce the result
    /// count.
    pub(super) fn apply_query(&mut self) -> Result<(), Error> {
        self.retries.clear(1);
        self.generation = self.generation.wrapping_add(1);
        self.account_gate.advance_search();
        self.search_photo_ids = None;
        self.searching = false;
        if self.query.trim().is_empty()
            && let Some(live) = &mut self.live
        {
            live.enriched = false;
            if live.enrich_running != 0 || self.retries.pending(3) {
                self.retry_enrichment |= 4;
            }
        }
        // An older query's server tier leaves with the query.
        if let Some(live) = &mut self.live {
            live.server_generation = None;
            live.server_partial = None;
            live.server.clear();
        }
        self.notice = None;
        self.fill(true)?;
        self.search_photos();
        if self.query.trim().is_empty() && !self.retries.pending(0) && !self.retries.pending(3) {
            self.start_photos();
        }
        self.schedule_search();
        self.show_status()
    }

    pub(super) fn search_photos(&mut self) {
        if self.searching_mode() && self.confirmed() {
            let list = self.lists[Which::Top as usize].list();
            let range = list.viewport_rows();
            let ids = || {
                self.best_id.iter().chain(
                    list.visible()
                        .skip(range.start)
                        .take(range.len())
                        .map(|row| &row.id),
                )
            };
            if self
                .search_photo_ids
                .as_ref()
                .is_some_and(|known| known.iter().eq(ids()))
            {
                return;
            }
            self.search_photo_ids = Some(ids().cloned().collect());
            self.account_gate.advance_search();
            if let Some(live) = &mut self.live {
                live.enriched = false;
                if live.enrich_running != 0 || self.retries.pending(3) {
                    self.retry_enrichment |= 4;
                }
            }
            if !self.retries.pending(0) && !self.retries.pending(3) {
                self.start_photos();
            }
        }
    }

    pub(super) fn search_changed(&mut self) -> Result<(), Error> {
        // SAFETY: The search control is live and owned by this UI thread.
        let length = unsafe { GetWindowTextLengthW(self.search.0) };
        let length = usize::try_from(length).map_err(|_| Error::Window)?;
        if length > 256 {
            return Err(Error::Window);
        }
        let mut buffer = alloc::vec![0_u16; length + 1];
        // SAFETY: The buffer has room for the text and its terminator.
        let copied = unsafe {
            GetWindowTextW(
                self.search.0,
                buffer.as_mut_ptr(),
                i32::try_from(buffer.len()).map_err(|_| Error::Window)?,
            )
        };
        buffer.truncate(
            usize::try_from(copied)
                .map_err(|_| Error::Window)?
                .min(length),
        );
        search::replace_unpaired_surrogates(&mut buffer);
        self.query = super::utf::utf8(&buffer, false).unwrap_or_default();
        self.apply_query()
    }

    /// Enter in the search field (AGENTS.md 5.9 (12)): while typing, opens
    /// the first result's card only when the shown list is current for the
    /// exact query (local matching is synchronous; in live mode the server
    /// tier must have answered for this query generation); otherwise does
    /// nothing. Without a query, as Down.
    pub(super) fn enter(&mut self) -> Result<(), Error> {
        if !self.searching_mode() {
            return self.focus_first(self.generation);
        }
        let current = self
            .live
            .as_ref()
            .is_none_or(|live| live.server_generation == Some(self.generation));
        match self.best_id.clone() {
            Some(id) if current => self.open_profile(&id),
            _ => Ok(()),
        }
    }

    /// Down in the search field: focus the Best match, else the first
    /// person, when the view is current for the query.
    pub(super) fn focus_first(&mut self, generation: u32) -> Result<(), Error> {
        if generation != self.generation {
            return Ok(());
        }
        if self.card_person().is_some() && self.drill == Drill::None {
            // SAFETY: The card button is live on this thread.
            unsafe { SetFocus(self.best.0) };
            return self.refresh_view();
        }
        let order: &[Which] = if self.drill == Drill::Meeting {
            &[Which::Invited]
        } else {
            &[Which::Favorites, Which::Top]
        };
        for which in order {
            if self.lists[*which as usize].focus_first() {
                self.active = *which;
                return self.refresh_view();
            }
        }
        Ok(())
    }

    /// Focuses the row of `id` in `which`, if it is shown.
    pub(super) fn focus_person(&mut self, which: Which, id: &str) {
        let list = &mut self.lists[which as usize];
        let position = list.list().visible().position(|row| row.id == id);
        if let Some(position) = position {
            list.focus_row(position);
            self.active = which;
        }
    }

    /// Live mode: a server search after a pause in typing.
    pub(super) fn schedule_search(&self) {
        // SAFETY: Kills this window's own timer; harmless if not running.
        unsafe { KillTimer(self.parent, SEARCH_TIMER) };
        if !self.server_search_cached()
            && !self.searching
            && !self.query.trim().is_empty()
            && !self.retries.pending(1)
            && super::app::visible(self.parent)
            && self.confirmed()
        {
            // SAFETY: The parent is this thread's live window; no callback,
            // so the timer posts WM_TIMER, which the module claims.
            unsafe { SetTimer(self.parent, SEARCH_TIMER, SEARCH_PAUSE_MS, None) };
        }
    }

    pub(super) fn server_search_cached(&self) -> bool {
        self.live.as_ref().is_some_and(|live| {
            live.server_generation == Some(self.generation) && live.server_partial.is_some()
        })
    }

    /// Starts the server search for the current query generation; an older
    /// answer that arrives later is dropped.
    pub(super) fn start_search(&mut self) -> Result<(), Error> {
        // SAFETY: Kills this window's own timer; harmless if not running.
        unsafe { KillTimer(self.parent, SEARCH_TIMER) };
        if self.searching || !super::app::visible(self.parent) || !self.confirmed() {
            return Ok(());
        }
        let query = String::from(self.query.trim());
        let Some(live) = self.live.as_ref().filter(|_| !query.is_empty()) else {
            return Ok(());
        };
        let (directory, generation) = (live.directory.clone(), self.generation);
        let tag = self.account as usize;
        let window = self.parent as usize;
        let started = worker::start(self.parent, PEOPLE_MESSAGE, tag, move || {
            people_net::search(directory.as_deref(), generation, &query, window)
        });
        self.searching = started;
        if started {
            self.hold_progress();
        } else if let Some(live) = &mut self.live {
            // No server tier will come: the local tier is the answer.
            live.server_generation = Some(self.generation);
        }
        self.say(if started {
            "Searching the directory..."
        } else {
            "Couldn't search the directory"
        })
    }

    pub(super) fn deliver_search(
        &mut self,
        generation: u32,
        result: Result<people::Found, Cause>,
    ) -> Result<(), Error> {
        if generation != self.generation {
            return Ok(());
        }
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        self.searching = false;
        match result {
            Ok(found) => {
                live.server = found.people;
                live.server_partial = Some(found.partial);
                live.server_generation = Some(generation);
                self.notice = None;
            }
            Err(cause) => {
                live.server_generation = Some(generation);
                live.server_partial = None;
                let mut text = String::from("Couldn't search the directory: ");
                text.push_str(&failure_state(cause, true).text(NOUN));
                self.notice = Some(text);
            }
        }
        self.rebuild()?;
        self.show_status()
    }
}
