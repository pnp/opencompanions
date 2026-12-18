//! People preload, photo, schedule and presence jobs.

use super::{
    DateTime, Drill, Error, KillTimer, PEOPLE_MESSAGE, PHOTO_ROWS, PRESENCE_TIMER,
    PRESENCE_TTL_SECONDS, PeopleUi, SetTimer, State, String, Vec, availability, cache, com,
    people_net, photo_store, redraw_all, time, worker,
};

impl PeopleUi {
    /// Asks once per account for the signed-in user's header photo.
    pub(super) fn ask_me(&mut self) {
        if !super::app::visible(self.parent) {
            return;
        }
        let tag = self.account as usize;
        let Some(live) = self
            .live
            .as_mut()
            .filter(|live| live.confirmed && !live.me_asked && !live.me_in_flight)
        else {
            return;
        };
        let directory = live.directory.clone();
        let window = self.parent as usize;
        live.me_asked = worker::start(self.parent, PEOPLE_MESSAGE, tag, move || {
            people_net::me_photo(directory.as_deref(), window)
        });
        live.me_in_flight = live.me_asked;
    }

    pub(super) fn me_photo_check_on_reopen(&mut self) -> bool {
        let allowed = !self.retries.pending(2);
        if allowed {
            if let Some(live) = &mut self.live {
                live.me_asked = false;
            }
        }
        allowed
    }

    /// The first preload when Top people are not fresh, and the signed-in
    /// user's photo.
    pub(super) fn start_preload(&mut self) -> Result<(), Error> {
        if !super::app::visible(self.parent) {
            return Ok(());
        }
        self.ask_me();
        let tag = self.account as usize;
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        if !live.due {
            self.start_photos();
            return Ok(());
        }
        if live.loading {
            return Ok(());
        }
        let directory = live.directory.clone();
        let window = self.parent as usize;
        let gate = self.account_gate.clone();
        self.state = if matches!(self.state, State::CacheUnavailable) {
            State::CacheUnavailable
        } else if self.people.is_empty() && live.refreshed.is_none() {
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
        live.loading = worker::start(self.parent, PEOPLE_MESSAGE, tag, move || {
            people_net::preload(directory.as_deref(), window, &gate, tag)
        });
        live.incomplete |= live.loading;
        if live.loading {
            self.hold_progress();
        } else {
            self.state = State::Failed {
                kept: !self.people.is_empty(),
            };
            self.show_status()?;
        }
        self.show_status()
    }

    pub(super) fn retry_timer(&mut self) -> Result<(), Error> {
        if !super::app::visible(self.parent) {
            return Ok(());
        }
        let now = time::utc_now().map_err(|_| Error::Window)?.seconds();
        if self.retries.take_due(now, 0) == Some(self.account as usize) {
            if self
                .live
                .as_ref()
                .is_some_and(|live| live.enrich_running > 0)
            {
                self.retries
                    .postpone(self.parent, 0, self.account as usize)
                    .map_err(|()| Error::RetryTimer)?;
            } else {
                if let Some(live) = &mut self.live {
                    if !live.due {
                        live.enriched = false;
                    }
                }
                self.start_preload()?;
            }
        }
        if self.retries.take_due(now, 1) == Some(self.generation as usize) {
            self.start_search()?;
        }
        if self.retries.take_due(now, 2) == Some(self.account as usize) {
            if let Some(live) = &mut self.live {
                live.me_asked = false;
            }
            self.ask_me();
        }
        if self.retries.take_due(now, 3) == Some(self.account as usize) {
            if self.retries.pending(0)
                || self
                    .live
                    .as_ref()
                    .is_some_and(|live| live.enrich_running > 0)
            {
                self.retries
                    .postpone(self.parent, 3, self.account as usize)
                    .map_err(|()| Error::RetryTimer)?;
            } else {
                if let Some(live) = &mut self.live {
                    live.enriched = false;
                }
                let mask = core::mem::take(&mut self.retry_enrichment);
                self.start_enrichment(if mask == 0 { 7 } else { mask });
            }
        }
        self.retries
            .arm(self.parent)
            .map_err(|()| Error::RetryTimer)
    }

    pub(super) fn photo_ids(&self) -> Vec<String> {
        self.enrichment_ids(false)
    }

    fn enrichment_ids(&self, include_home: bool) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        if self.searching_mode() && !include_home {
            let list = self.lists[super::Which::Top as usize].list();
            let range = list.viewport_rows();
            let rows = list.visible().skip(range.start).take(range.len());
            for id in self.best_id.iter().chain(rows.map(|row| &row.id)) {
                if !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
            return ids;
        }
        for id in self.favorites.ids() {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        if let Drill::Profile { id, .. } = &self.drill {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        let invitees = self.invitees().into_iter().map(|(person, _)| person);
        for person in invitees.chain(self.people.iter().take(PHOTO_ROWS)) {
            if !ids.contains(&person.id) {
                ids.push(person.id.clone());
            }
        }
        if self.searching_mode() {
            for id in self.photo_ids() {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        ids
    }

    pub(super) fn start_photos(&mut self) {
        self.start_enrichment(4);
    }

    pub(super) fn shown_enrichment(&self, mask: u8) -> Option<people_net::Enrich> {
        let mut asked = self.enrichment(&self.enrichment_ids(true), None, mask & 8 != 0)?;
        if self.searching_mode() {
            let photos = self.photo_ids();
            asked.photos.retain(|id| photos.contains(id));
        }
        asked.addresses.clear();
        if mask == 1 {
            asked.clear_presence();
        }
        if mask & 3 != 0 {
            if let Drill::Profile { id, .. } = &self.drill {
                let profile =
                    self.enrichment(core::slice::from_ref(id), Some(id.clone()), false)?;
                if mask & 1 != 0 {
                    asked.merge_profile_presence(&profile, mask == 1, id);
                }
                if mask & 2 != 0 {
                    asked.addresses = profile.addresses;
                }
            }
        }
        if mask & 4 == 0 {
            asked.photos.clear();
        }
        asked.refresh_data = !asked.addresses.is_empty();
        Some(asked)
    }

    pub(super) fn start_enrichment(&mut self, mask: u8) {
        if !super::app::visible(self.parent) {
            return;
        }
        let tag = self.account as usize;
        let search = Some((self.account_gate.search_tag(), self.searching_mode()));
        if let Some(mut asked) = self.shown_enrichment(mask) {
            let Some(live) = self
                .live
                .as_mut()
                .filter(|live| (!live.enriched || !live.confirmed) && live.enrich_running == 0)
            else {
                return;
            };
            asked.confirm = !live.confirmed;
            live.group_presence = asked.profile.is_none() && !asked.presence_ids.is_empty();
            if !asked.confirm
                && asked.presence_ids.is_empty()
                && asked.addresses.is_empty()
                && asked.photos.is_empty()
            {
                return;
            }
            let profile = asked.profile.clone();
            #[cfg(test)]
            if let Some(count) = &mut self.intercepted_enrichments {
                *count += 1;
                live.enriched = profile.is_none();
                live.enriching = profile.is_some();
                live.profiles_in_flight.extend(profile);
                return;
            }
            live.group_profile = match (&self.drill, asked.refresh_data) {
                (Drill::Profile { id, .. }, true) => Some(id.clone()),
                _ => None,
            };
            let (directory, window) = (live.directory.clone(), self.parent as usize);
            let gate = self.account_gate.clone();
            let photos = if asked.confirm {
                Vec::new()
            } else {
                asked.photos.clone()
            };
            live.enriching = worker::start(self.parent, PEOPLE_MESSAGE, tag, move || {
                people_net::enrich(directory.as_deref(), (window, tag), &asked, &gate, search)
            });
            if live.enriching {
                live.group_photos = photos;
                live.enriched = profile.is_none();
                live.profiles_in_flight.extend(profile);
                live.enrich_failed = false;
                live.enrich_running += 1;
            }
        }
    }

    pub(super) fn enrichment(
        &self,
        ids: &[String],
        profile: Option<String>,
        force_presence: bool,
    ) -> Option<people_net::Enrich> {
        let now = time::utc_now().ok()?;
        let live = self.live.as_ref()?;
        let refresh_data = force_presence
            || profile.is_some()
            || !super::app::refresh_fresh(live.enriched_at, PRESENCE_TTL_SECONDS);
        let addresses: Vec<String> = ids
            .iter()
            .filter_map(|id| self.person(id))
            .map(|person| person.email.clone())
            .filter(|address| availability::plain_address(address))
            .take(availability::MAX_SCHEDULES)
            .collect();
        Some(people_net::Enrich {
            contacts: people_net::presence_contacts(
                ids.iter()
                    .filter_map(|id| self.person(id).map(|p| (id, &p.email))),
            ),
            photos: ids
                .iter()
                .filter(|id| photo_store::wanted(&live.photos, id, now.seconds(), live.cache_ttl))
                .cloned()
                .collect(),
            addresses: if refresh_data { addresses } else { Vec::new() },
            presence_ids: if refresh_data {
                people_net::presence_ids(
                    profile
                        .is_none()
                        .then_some(&live.object)
                        .into_iter()
                        .chain(ids),
                )
            } else {
                Vec::new()
            },
            object: live.object.clone(),
            confirm: false,
            profile,
            refresh_data,
        })
    }

    pub(super) fn start_profile(&mut self, id: &str) {
        if !super::app::visible(self.parent)
            || self.retries.pending(0)
            || self.retries.pending(3)
            || !self.confirmed()
        {
            return;
        }
        let Some(now) = time::utc_now().ok() else {
            return;
        };
        let covered = self
            .person(id)
            .is_some_and(|person| self.schedule(person).is_some());
        let Some(live) = self.live.as_ref() else {
            return;
        };
        let recent = live.profiled.iter().any(|(known, refreshed)| {
            known == id && super::app::refresh_fresh(Some(*refreshed), PRESENCE_TTL_SECONDS)
        });
        let covered_fresh = covered
            && (super::app::refresh_fresh(live.enriched_at, PRESENCE_TTL_SECONDS) || recent);
        if covered_fresh || recent {
            return;
        }
        let Some(request) = self.profile_enrichment(id) else {
            return;
        };
        if request.presence_ids.is_empty()
            && request.addresses.is_empty()
            && request.photos.is_empty()
        {
            return;
        }
        let Some(live) = self.live.as_mut() else {
            return;
        };
        live.profiles_in_flight.push(String::from(id));
        let (directory, window) = (live.directory.clone(), self.parent as usize);
        let tag = self.account as usize;
        let gate = self.account_gate.clone();
        let started = worker::start(self.parent, PEOPLE_MESSAGE, tag, move || {
            people_net::enrich(directory.as_deref(), (window, tag), &request, &gate, None)
        });
        if started {
            if live.enrich_running == 0 {
                live.enrich_failed = false;
            }
            live.enrich_running += 1;
            live.profiled.retain(|(known, _)| known != id);
            live.profiled.push((String::from(id), now));
        } else {
            live.profiles_in_flight.retain(|known| known != id);
        }
    }

    pub(super) fn profile_enrichment(&self, id: &str) -> Option<people_net::Enrich> {
        let mut request = self.enrichment(&[String::from(id)], Some(String::from(id)), false)?;
        if self
            .live
            .as_ref()
            .is_some_and(|live| live.enriching && live.group_photos.iter().any(|known| known == id))
        {
            request.photos.clear();
        }
        Some(request)
    }

    pub(super) fn deliver_photos(
        &mut self,
        answers: Vec<(String, Option<Vec<u8>>)>,
        persist: bool,
    ) -> Result<(), Error> {
        if answers.is_empty() {
            return Ok(());
        }
        let Ok(now) = time::utc_now().map(DateTime::seconds) else {
            return Ok(());
        };
        let shown = self.photo_ids();
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        for (id, bytes) in answers {
            let image = bytes.as_deref().and_then(|bytes| com::decode(bytes).ok());
            let bytes = bytes.filter(|_| image.is_some());
            match image {
                Some(image) => self.photos.set(&id, image),
                None => self.photos.remove(&id),
            }
            photo_store::record(&mut live.photos, &id, bytes, now);
        }
        if !persist {
            return Ok(redraw_all(self.parent, false)?);
        }
        for id in &shown {
            photo_store::mark_used(&mut live.photos, id, now);
        }
        photo_store::prune(&mut live.photos, now, live.cache_ttl);
        if let Some(directory) = &live.directory {
            match cache::merge_photos(
                directory,
                &live.object,
                &live.photos,
                now,
                live.cache_ttl,
                || true,
            ) {
                Ok(Some(photos)) => live.photos = photos,
                Ok(None) | Err(_) => {
                    return self.say("Couldn't save the people photo cache");
                }
            }
        }
        Ok(redraw_all(self.parent, false)?)
    }

    pub(super) fn finish_enrichment(
        &mut self,
        profile: Option<String>,
        refresh_data: bool,
        data_fresh: bool,
    ) -> Result<(), Error> {
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        live.enrich_running = live.enrich_running.saturating_sub(1);
        if live.enrich_running == 0
            && live.enriched
            && !live.enrich_failed
            && !self.retries.pending(3)
        {
            self.retries.clear(3);
            self.retry_enrichment = 0;
        }
        let now = time::utc_now().ok();
        if let Some(id) = profile {
            live.enriching &= live.enrich_running != 0;
            live.profiles_in_flight.retain(|known| known != &id);
            if data_fresh {
                if let Some(now) = now {
                    live.profiled.retain(|(known, _)| known != &id);
                    live.profiled.push((id, now));
                }
            } else {
                live.profiled.retain(|(known, _)| known != &id);
            }
        } else {
            live.enriching = false;
            live.group_photos.clear();
            if core::mem::take(&mut live.group_presence) {
                if !data_fresh {
                    live.enriched = false;
                } else if live.enriched_at.is_none() {
                    live.enriched_at = now;
                }
            }
            if refresh_data && data_fresh {
                if let (Some(id), Some(now)) = (live.group_profile.take(), now) {
                    live.profiled.retain(|(known, _)| known != &id);
                    live.profiled.push((id, now));
                }
            } else {
                live.group_profile = None;
            }
        }
        if refresh_data && !data_fresh {
            self.expire_presence();
        }
        self.arm_presence_timer()
    }

    pub(super) fn expire_presence(&mut self) {
        self.photos.clear_presence();
        self.schedules.clear();
        if let Some(live) = &mut self.live {
            live.profiled.clear();
            live.enriched_at = None;
            live.enriched = false;
        }
    }

    pub(super) fn arm_presence_timer(&mut self) -> Result<(), Error> {
        // SAFETY: This timer belongs to the window's UI thread.
        unsafe { KillTimer(self.parent, PRESENCE_TIMER) };
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        let oldest = live
            .enriched_at
            .into_iter()
            .chain(live.profiled.iter().map(|(_, at)| *at))
            .min_by_key(|at| at.seconds());
        let Some(oldest) = oldest else {
            return Ok(());
        };
        let now = time::utc_now().map_err(|_| Error::Window)?.seconds();
        let remaining = (oldest.seconds() + PRESENCE_TTL_SECONDS - now).max(0);
        if remaining == 0 {
            self.expire_presence();
            return self.rebuild();
        }
        if super::app::visible(self.parent) {
            let delay = u32::try_from(remaining * 1000).map_err(|_| Error::RetryTimer)?;
            // SAFETY: The parent is live and receives WM_TIMER on this thread.
            if unsafe { SetTimer(self.parent, PRESENCE_TIMER, delay, None) } == 0 {
                return Err(Error::RetryTimer);
            }
        }
        Ok(())
    }

    pub(super) fn deliver_enrichment(
        &mut self,
        photos: Vec<(String, Option<Vec<u8>>)>,
        profile: Option<String>,
        refresh_data: bool,
        data_fresh: bool,
    ) -> Result<(), Error> {
        let recheck = data_fresh
            || !matches!(&self.drill, Drill::Profile { id, .. } if Some(id) == profile.as_ref());
        self.finish_enrichment(profile, refresh_data, data_fresh)?;
        self.deliver_photos(photos, true)?;
        if self.retry_enrichment & 4 != 0
            && !self.retries.pending(0)
            && !self.retries.pending(3)
            && self.live.as_ref().is_some_and(|live| !live.enriched)
        {
            self.start_photos();
        }
        if let (true, Drill::Profile { id, .. }) = (recheck, &self.drill) {
            self.start_profile(&id.clone());
        }
        Ok(())
    }
}
