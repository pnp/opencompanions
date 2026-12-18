//! People worker delivery and account-bound state transitions.

use super::{
    CHECK_FAILED_HELP, Cause, Check, Drill, Error, Favorites, KillTimer, MEETING_TIMER, Outcome,
    PRESENCE_TIMER, PeopleUi, State, StoreFile, String, UNCONFIRMED, cache, com, current_meeting,
    failure_state, photo_store, read_saved, redraw_all, time,
};

impl PeopleUi {
    pub(super) fn receive(&mut self, tag: usize, outcome: Outcome) -> Result<(), Error> {
        if tag != self.account as usize {
            return Ok(());
        }
        match outcome {
            Outcome::OrganizationHome(generation, result) => {
                self.receive_organization_home(generation, *result)
            }
            Outcome::Persona(generation, data) => {
                if self.persona.state.deliver(generation, *data) {
                    self.refresh_view()?;
                }
                Ok(())
            }
            other => self.deliver(other),
        }
    }

    /// The store was another account's: every account-owned state goes
    /// at once (people, favorites and Undo, the meeting, photos, presence,
    /// schedules, search results, drill-ins), and the account generation
    /// moves on so older jobs' results are dropped.
    pub(super) fn reset_account(&mut self) {
        // SAFETY: This timer belongs to the window's UI thread.
        unsafe { KillTimer(self.parent, PRESENCE_TIMER) };
        for slot in 0..4 {
            self.retries.clear(slot);
        }
        self.retry_enrichment = 0;
        self.account = self.account.wrapping_add(1);
        self.account_gate.advance(self.account as usize);
        self.stop_undo();
        self.people.clear();
        self.favorites = Favorites::default();
        self.saved.clear();
        self.removed = None;
        self.meeting = None;
        // SAFETY: This thread owns the parent window and its timer.
        unsafe { KillTimer(self.parent, MEETING_TIMER) };
        self.photos.clear();
        self.schedules.clear();
        self.drill = Drill::None;
        self.profile_person = None;
        self.profile_history.clear();
        self.persona.state.reset();
        self.persona.home_pending = None;
        self.best_id = None;
        self.searching = false;
        self.me = None;
        if let Some(live) = &mut self.live {
            live.server.clear();
            live.server_generation = None;
            live.server_partial = None;
            live.photos.clear();
            live.profiled.clear();
            live.profiles_in_flight.clear();
            live.enriching = false;
            live.enriched_at = None;
            live.group_profile = None;
            live.group_photos.clear();
            live.enriched = false;
            live.enrich_running = 0;
            live.enrich_failed = false;
            live.loading = false;
            live.refreshed = None;
            live.cached = false;
            live.incomplete = false;
            live.me_asked = false;
            live.me_in_flight = false;
            live.favorites_ready = live.directory.is_none();
        }
    }

    /// Invalidates account-scoped jobs and requires a fresh account check
    /// before a restored tester-token view can offer actions.
    #[cfg(any(feature = "tester-token", test))]
    pub(super) fn require_confirmation(&mut self) {
        if self.live.is_none() {
            return;
        }
        self.account = self.account.wrapping_add(1);
        self.account_gate.invalidate(self.account as usize);
        let generation = self.persona.state.generation.wrapping_add(1);
        self.persona.state.resume(generation);
        self.persona.home_pending = None;
        self.searching = false;
        if let Some(live) = &mut self.live {
            live.confirmed = false;
            live.check = None;
            live.me_asked = false;
            live.me_in_flight = false;
            live.loading = false;
            let enrichment_in_flight = live.enriching;
            live.enriching = false;
            live.group_photos.clear();
            live.enrich_running = 0;
            if enrichment_in_flight {
                live.enriched_at = None;
            }
            let invalidated = core::mem::take(&mut live.profiles_in_flight);
            live.profiled
                .retain(|(known, _)| !invalidated.contains(known));
        }
    }

    /// Whether actions may run: fixture mode always; live mode after this
    /// session confirmed the account. Otherwise says why.
    pub(super) fn may_act(&mut self) -> Result<bool, Error> {
        if self.confirmed() {
            return Ok(true);
        }
        let failed = self
            .live
            .as_ref()
            .is_some_and(|live| live.check == Some(Check::Failed));
        self.say(if failed {
            CHECK_FAILED_HELP
        } else {
            UNCONFIRMED
        })?;
        Ok(false)
    }

    pub(super) fn confirmed(&self) -> bool {
        self.live.as_ref().is_none_or(|live| live.confirmed)
    }

    pub(super) fn favorites_ready(&self) -> bool {
        self.live
            .as_ref()
            .is_none_or(|live| live.directory.is_none() || live.favorites_ready)
    }

    /// A worker's result. A search answer counts only for the generation it
    /// was started for; a preload replaces Top people and keeps focus on a
    /// surviving person. Presence and schedules add to what is known.
    #[expect(
        clippy::too_many_lines,
        reason = "Dispatches the distinct worker outcomes"
    )]
    pub(super) fn deliver(&mut self, outcome: Outcome) -> Result<(), Error> {
        let outcome = match outcome {
            Outcome::PreloadStopped {
                object,
                changed,
                cause,
            } => {
                let Some(live) = &mut self.live else {
                    return Ok(());
                };
                let other = live.confirm(object, changed);
                if other {
                    self.reset_account();
                    if let Some(live) = &mut self.live {
                        live.due = true;
                    }
                    self.rebuild()?;
                }
                if !self.retries.pending(2) {
                    self.ask_me();
                }
                match cause {
                    Some(cause) => Outcome::Top(Err(cause)),
                    None => Outcome::Paused,
                }
            }
            outcome => outcome,
        };
        let throttle = |cause: &Cause| matches!(cause, Cause::Deferred(_) | Cause::Http(429 | 503));
        let mask = match &outcome {
            Outcome::Schedules(Err(cause)) if throttle(cause) => 6,
            Outcome::PhotoFailure(cause) if throttle(cause) => 4,
            Outcome::Paused => 7,
            _ => 0,
        };
        if mask != 0 {
            self.retry_enrichment |= mask;
            if let Some(live) = &mut self.live {
                live.enrich_failed = true;
            }
        }
        let retry = match &outcome {
            Outcome::Account(Err(cause)) | Outcome::Top(Err(cause)) => {
                Some((0, self.account as usize, *cause))
            }
            Outcome::Search(generation, Err(cause)) if *generation == self.generation => {
                Some((1, *generation as usize, *cause))
            }
            Outcome::Me(Err(cause)) => Some((2, self.account as usize, *cause)),
            Outcome::Schedules(Err(cause)) | Outcome::PhotoFailure(cause)
                if matches!(cause, Cause::Deferred(_) | Cause::Http(429 | 503)) =>
            {
                Some((3, self.account as usize, *cause))
            }
            _ => None,
        };
        if let Some((slot, key, cause)) = retry {
            self.retries
                .record(self.parent, slot, key, cause)
                .map_err(|()| Error::RetryTimer)?;
        } else {
            match &outcome {
                Outcome::Account(Ok(_)) | Outcome::Top(Ok(_)) => self.retries.clear(0),
                Outcome::Search(generation, Ok(_)) if *generation == self.generation => {
                    self.retries.clear(1);
                }
                Outcome::Me(Ok(_)) => self.retries.clear(2),
                _ => {}
            }
        }
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        let mut resave = false;
        let mut photos = false;
        let profile_on_confirm = matches!(&outcome, Outcome::Account(Ok(_)) | Outcome::Top(Ok(_)));
        let (received_presence, refreshes_list) = match &outcome {
            Outcome::Schedules(Ok(_)) => (true, true),
            Outcome::Presence { found, profile, .. } => match profile {
                Some(id)
                    if !live.profiles_in_flight.contains(id)
                        && !live.profiled.iter().any(|(known, _)| known == id)
                        && !matches!(&self.drill, Drill::Profile { id: current, .. } if current == id) =>
                {
                    return Ok(());
                }
                _ => (!found.is_empty(), profile.is_none()),
            },
            _ => (false, false),
        };
        if received_presence && refreshes_list && live.enriched_at.is_none() {
            live.enriched_at = Some(time::utc_now().map_err(|_| Error::Window)?);
        }
        match outcome {
            Outcome::Persona(..) | Outcome::OrganizationHome(..) => {
                unreachable!("Handled before the live-data guard")
            }
            Outcome::Enrichment {
                photos,
                profile,
                refresh_data,
                data_fresh,
            } => return self.deliver_enrichment(photos, profile, refresh_data, data_fresh),
            Outcome::PreloadStopped { .. } | Outcome::PhotoFailure(_) => return Ok(()),
            Outcome::Photo(id, photo) => {
                return self.deliver_photos(alloc::vec![(id, photo)], false);
            }
            Outcome::Photos(photos) => return self.deliver_photos(photos, true),
            Outcome::SearchCancelled {
                photos,
                profile,
                presence,
            } => {
                let mask = if presence {
                    if profile.is_none() { 9 } else { 1 }
                } else {
                    0
                };
                self.finish_enrichment(profile, false, false)?;
                self.deliver_photos(photos, true)?;
                self.retry_enrichment |= mask;
                if self.retry_enrichment != 0
                    && !self.retries.pending(0)
                    && !self.retries.pending(3)
                {
                    let mask = core::mem::take(&mut self.retry_enrichment);
                    self.start_enrichment(mask);
                }
                return Ok(());
            }
            Outcome::PresenceRetry { profile, .. } => {
                let mask = if profile.is_none() { 9 } else { 1 };
                self.finish_enrichment(profile, false, false)?;
                self.retry_enrichment |= mask;
                return if self.retries.pending(3) {
                    Ok(())
                } else {
                    self.retries
                        .postpone(self.parent, 3, self.account as usize)
                        .map_err(|()| Error::RetryTimer)
                };
            }
            Outcome::PausedSearch(generation) => {
                if generation == self.generation && !self.query.trim().is_empty() {
                    self.searching = false;
                    if !self.retries.pending(1) {
                        self.retries
                            .postpone(self.parent, 1, generation as usize)
                            .map_err(|()| Error::RetryTimer)?;
                    }
                }
                return Ok(());
            }
            Outcome::PausedMe => {
                live.me_in_flight = false;
                if !self.retries.pending(2) {
                    self.retries
                        .postpone(self.parent, 2, self.account as usize)
                        .map_err(|()| Error::RetryTimer)?;
                }
                return Ok(());
            }
            Outcome::AccountPaused => {
                live.enriching = false;
                live.group_photos.clear();
                live.enrich_running = live.enrich_running.saturating_sub(1);
                live.enriched = false;
                if !self.retries.pending(0) {
                    self.retries
                        .postpone(self.parent, 0, self.account as usize)
                        .map_err(|()| Error::RetryTimer)?;
                }
                return Ok(());
            }
            Outcome::Paused => {
                live.loading = false;
                live.enriched = false;
                let slot = if live.due || !live.confirmed { 0 } else { 3 };
                if !self.retries.pending(slot) {
                    self.retries
                        .postpone(self.parent, slot, self.account as usize)
                        .map_err(|()| Error::RetryTimer)?;
                }
                if slot == 0 {
                    self.state = State::Paused;
                    self.show_status()?;
                }
                return Ok(());
            }
            Outcome::Me(result) => {
                live.me_in_flight = false;
                if let Ok(Some(bytes)) = result {
                    if bytes.len() <= photo_store::MAX_PHOTO_BYTES {
                        self.me = com::decode(&bytes).ok();
                    }
                }
                return Ok(redraw_all(self.parent, false)?);
            }
            Outcome::Account(result) => return self.deliver_account(result),
            Outcome::Presence {
                found, requested, ..
            } => self.photos.set_presence(&requested, found),
            Outcome::Schedules(result) => {
                for schedule in result.unwrap_or_default() {
                    self.schedules
                        .retain(|known| known.address != schedule.address);
                    self.schedules.push(schedule);
                }
            }
            Outcome::Top(Ok(loaded)) => {
                let object = loaded.object.clone();
                live.loading = false;
                live.due = false;
                if live.confirm(loaded.object, loaded.changed) {
                    self.reset_account();
                    self.ask_me();
                }
                self.restore_account_data(&object)?;
                if let Some(live) = &mut self.live {
                    live.refreshed = Some(loaded.fetched);
                    live.cached = false;
                    live.incomplete = false;
                }
                self.people = loaded.people;
                self.state = State::Ready {
                    shown: 0,
                    partial: false,
                };
                #[cfg(feature = "tester-token")]
                {
                    self.schedule_search();
                    if let Drill::Profile { id, .. } = &self.drill {
                        let id = id.clone();
                        self.start_profile(&id);
                    }
                }
                // Favorites added before the account was confirmed.
                resave = loaded.stored && !self.favorites.ids().is_empty();
                photos = true;
            }
            Outcome::Top(Err(cause)) => {
                live.loading = false;
                self.state = failure_state(cause, !self.people.is_empty());
            }
            Outcome::Search(generation, result) => return self.deliver_search(generation, result),
        }
        if resave {
            let _ = self.save_favorites();
        }
        if photos && !self.retries.pending(3) {
            self.start_photos();
        }
        if profile_on_confirm {
            if !self.retries.pending(2) {
                self.ask_me();
            }
            if let Drill::Profile { id, .. } = &self.drill {
                self.start_profile(&id.clone());
            }
        }
        if received_presence {
            self.arm_presence_timer()?;
        }
        self.rebuild()?;
        self.show_status()
    }

    pub(super) fn deliver_account(
        &mut self,
        result: Result<(String, bool), Cause>,
    ) -> Result<(), Error> {
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        let resume_enrichment = live.enriching;
        live.enriching = false;
        live.group_photos.clear();
        if resume_enrichment {
            live.enrich_running = live.enrich_running.saturating_sub(1);
            live.enriched = false;
        }
        match result {
            Err(cause) => {
                // Cached people stay without actions; the status says why.
                live.loading = false;
                live.check = Some(Check::after(cause));
                let progress = matches!(
                    self.state,
                    State::Loading | State::CacheUnavailable | State::Refreshing { .. }
                );
                if !matches!(cause, Cause::Local) || progress {
                    self.state = failure_state(cause, !self.people.is_empty());
                }
            }
            Ok((object, changed)) => {
                let changed_account = live.confirm(object, changed);
                if changed_account {
                    self.reset_account();
                    if let Some(live) = &mut self.live {
                        live.due = true;
                    }
                    self.state = State::Loading;
                }
                let object = self.live.as_ref().map(|live| live.object.clone());
                if let Some(object) = object {
                    self.restore_account_data(&object)?;
                }
                if self.live.as_ref().is_some_and(|live| !live.due) {
                    self.state = State::Ready {
                        shown: 0,
                        partial: false,
                    };
                }
                if changed_account {
                    self.start_preload()?;
                }
                self.schedule_search();
                if let Drill::Profile { id, .. } = &self.drill {
                    let id = id.clone();
                    self.start_profile(&id);
                }
                if resume_enrichment && !changed_account {
                    self.start_photos();
                }
            }
        }
        self.rebuild()?;
        self.show_status()
    }

    /// Restores account-owned People data only after this session confirmed
    /// the same owner. A damaged favorites file keeps edits disabled rather
    /// than allowing an incomplete list to overwrite it.
    pub(super) fn restore_account_data(&mut self, object: &str) -> Result<(), Error> {
        let Some(live) = self.live.as_ref() else {
            return Ok(());
        };
        if !live.confirmed || !live.object.eq_ignore_ascii_case(object) {
            return Ok(());
        }
        let Some(directory) = live.directory.clone() else {
            return Ok(());
        };
        if let Ok((favorites, saved)) = read_saved(Some(&directory), object) {
            self.favorites = favorites;
            self.saved = saved;
            if let Some(live) = &mut self.live {
                live.favorites_ready = true;
            }
            self.removed = None;
        } else {
            if let Some(live) = &mut self.live {
                live.favorites_ready = false;
            }
            super::net::store_diagnostic(
                c"OpenCompanion: saved favorites unavailable after account confirmation.",
            );
        }
        if let Ok(meeting) = cache::read_owned(&directory, object, StoreFile::Invitees) {
            self.meeting = meeting.and_then(|bytes| current_meeting(&bytes));
            self.sync_meeting_timer()?;
        }
        let Some(live) = self.live.as_mut().filter(|live| live.photos.is_empty()) else {
            return Ok(());
        };
        let stored = cache::read_owned(&directory, object, StoreFile::Photos).and_then(|bytes| {
            bytes
                .map(|bytes| photo_store::decode(&bytes).ok_or(cache::Error::Corrupt))
                .transpose()
        });
        let mut photos = match stored {
            Ok(Some(photos)) => photos,
            Ok(None) => return Ok(()),
            Err(_) => {
                super::net::store_diagnostic(
                    c"OpenCompanion: saved photos unavailable after account confirmation.",
                );
                return Ok(());
            }
        };
        if let Ok(now) = time::utc_now() {
            photo_store::prune(&mut photos, now.seconds(), live.cache_ttl);
        }
        for photo in &photos {
            if let Some(image) = photo
                .bytes
                .as_deref()
                .and_then(|bytes| com::decode(bytes).ok())
            {
                self.photos.set(&photo.id, image);
            }
        }
        live.photos = photos;
        Ok(())
    }
}
