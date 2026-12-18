use super::super::presence_net;
use super::{
    CalendarUi, Cause, Error, Event, StoreFile, String, Vec, cache, diagnostic, live,
    range_retry_key, time, worker,
};

#[derive(Default)]
pub(super) struct ParticipantPhotos {
    photos: Vec<companion::photos::Photo>,
    tenant: String,
    keys: Option<companion::photo_keys::PhotoKeys>,
    resolved: Vec<(String, String, i64)>,
    decoded: Vec<(String, Option<crate::com::Image>)>,
    requested: Vec<(String, i64)>,
    retry: Vec<String>,
    in_flight: Vec<String>,
    selection: Option<(usize, Option<usize>, Vec<String>)>,
    generation: usize,
    pending: bool,
    reload: bool,
}

impl ParticipantPhotos {
    pub(super) fn read(
        tenant: &str,
        read: impl Fn(StoreFile) -> Result<Option<Vec<u8>>, ()>,
    ) -> Result<Self, ()> {
        let photos = match read(StoreFile::Photos)? {
            Some(bytes) => companion::photos::decode(&bytes).ok_or(())?,
            None => Vec::new(),
        };
        let keys = match read(StoreFile::PhotoKeys)? {
            Some(bytes) => {
                let keys = companion::photo_keys::PhotoKeys::decode(&bytes).ok_or(())?;
                keys.belongs_to(tenant).then_some(keys)
            }
            None => None,
        };
        Ok(Self {
            photos,
            tenant: String::from(tenant),
            keys,
            resolved: Vec::new(),
            decoded: Vec::new(),
            requested: Vec::new(),
            retry: Vec::new(),
            in_flight: Vec::new(),
            selection: None,
            generation: 0,
            pending: false,
            reload: false,
        })
    }

    fn id(&self, address: &str, now: i64, ttl: i64) -> Option<&str> {
        self.resolved
            .iter()
            .find(|(known, _, verified)| {
                known.eq_ignore_ascii_case(address)
                    && now
                        .checked_sub(*verified)
                        .is_some_and(|age| (0..ttl).contains(&age))
            })
            .map(|(_, id, _)| id.as_str())
            .or_else(|| {
                self.keys
                    .as_ref()
                    .and_then(|keys| keys.find(&self.tenant, address, now, ttl))
            })
    }

    fn reuse_decoded(&mut self, mut prior: Self, now: i64, ttl: i64) {
        if !self.tenant.eq_ignore_ascii_case(&prior.tenant) {
            return;
        }
        self.retry = core::mem::take(&mut prior.retry);
        self.resolved = prior
            .resolved
            .iter()
            .filter(|(address, id, verified)| {
                now.checked_sub(*verified)
                    .is_some_and(|age| (0..ttl).contains(&age))
                    && self
                        .keys
                        .as_ref()
                        .and_then(|keys| keys.find(&self.tenant, address, now, ttl))
                        .is_none_or(|known| known.eq_ignore_ascii_case(id))
            })
            .cloned()
            .collect();
        for (address, image) in core::mem::take(&mut prior.decoded) {
            let old_id = prior.id(&address, now, ttl);
            let new_id = self.id(&address, now, ttl);
            if let Some(id) =
                old_id.filter(|id| new_id.is_some_and(|new| id.eq_ignore_ascii_case(new)))
            {
                let old = prior
                    .photos
                    .iter()
                    .find(|photo| photo.id.eq_ignore_ascii_case(id));
                let new = self
                    .photos
                    .iter()
                    .find(|photo| photo.id.eq_ignore_ascii_case(id));
                if old.and_then(|photo| photo.bytes.as_deref()).is_some()
                    && old.and_then(|photo| photo.bytes.as_deref())
                        == new.and_then(|photo| photo.bytes.as_deref())
                {
                    self.decoded.push((address, image));
                }
            }
        }
    }

    fn missing(&mut self, event: &Event, now: i64, ttl: i64) -> Vec<String> {
        self.requested
            .retain(|(_, requested)| now.saturating_sub(*requested) < ttl);
        if self.retry.len() > companion::photos::MAX_PHOTOS - 7 {
            return Vec::new();
        }
        let mut candidates = Vec::new();
        for address in core::iter::once(event.organizer_address.as_str()).chain(
            event
                .attendees
                .iter()
                .take(6)
                .map(|person| person.address.as_str()),
        ) {
            if !companion::files::kql_address(address) || address.contains('%') {
                continue;
            }
            if self
                .requested
                .iter()
                .any(|(requested, _)| requested.eq_ignore_ascii_case(address))
                || self
                    .retry
                    .iter()
                    .any(|retry| retry.eq_ignore_ascii_case(address))
                || self.id(address, now, ttl).is_some_and(|id| {
                    companion::photos::fresh(&self.photos, id, now, ttl).is_some()
                })
            {
                continue;
            }
            if self.requested.len() == companion::photos::MAX_PHOTOS {
                self.requested.remove(0);
            }
            self.requested.push((String::from(address), now));
            candidates.push(String::from(address));
        }
        candidates
    }

    fn merge(&mut self, updates: Vec<(String, companion::photos::Photo)>, now: i64) {
        let changed_addresses: Vec<String> =
            updates.iter().map(|(address, _)| address.clone()).collect();
        self.decoded.retain(|(address, _)| {
            !changed_addresses
                .iter()
                .any(|changed| changed.eq_ignore_ascii_case(address))
        });
        for (address, update) in updates {
            self.resolved
                .retain(|(known, _, _)| !known.eq_ignore_ascii_case(&address));
            if self.resolved.len() >= companion::photos::MAX_PHOTOS {
                self.resolved.remove(0);
            }
            self.resolved.push((address, update.id.clone(), now));
            self.photos
                .retain(|photo| !photo.id.eq_ignore_ascii_case(&update.id));
            if self.photos.len() >= companion::photos::MAX_PHOTOS {
                if let Some(oldest) = self
                    .photos
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, photo)| photo.used)
                    .map(|(index, _)| index)
                {
                    self.photos.remove(oldest);
                }
            }
            self.photos.push(update);
        }
    }

    fn refresh_candidates(&mut self, candidates: &[String]) {
        self.decoded.retain(|(address, _)| {
            !candidates
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(address))
        });
        self.resolved.retain(|(address, _, _)| {
            !candidates
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(address))
        });
    }

    pub(super) fn prepare(&mut self, event: &Event, now: i64, ttl: i64) {
        let addresses: Vec<&str> = core::iter::once(event.organizer_address.as_str())
            .chain(
                event
                    .attendees
                    .iter()
                    .take(6)
                    .map(|person| person.address.as_str()),
            )
            .collect();
        self.decoded.retain(|(known, _)| {
            addresses
                .iter()
                .any(|address| known.eq_ignore_ascii_case(address))
        });
        for address in addresses {
            if !companion::files::kql_address(address) {
                continue;
            }
            let id = self.id(address, now, ttl).map(String::from);
            let Some(id) = id else {
                self.decoded
                    .retain(|(known, _)| !known.eq_ignore_ascii_case(address));
                continue;
            };
            let Some(bytes) = companion::photos::fresh(&self.photos, &id, now, ttl)
                .and_then(|photo| photo.bytes.as_deref())
            else {
                self.decoded
                    .retain(|(known, _)| !known.eq_ignore_ascii_case(address));
                continue;
            };
            if self
                .decoded
                .iter()
                .any(|(known, _)| known.eq_ignore_ascii_case(address))
                || self.decoded.len() == companion::photos::MAX_PHOTOS
            {
                continue;
            }
            let image = crate::com::decode(bytes)
                .map_err(|_| {
                    diagnostic(
                        c"OpenCompanion: cached participant photo unavailable."
                            .as_ptr()
                            .cast(),
                    );
                })
                .ok();
            self.decoded.push((String::from(address), image));
        }
    }

    fn forget_requests(&mut self, candidates: &[String]) {
        self.requested.retain(|(requested, _)| {
            !candidates
                .iter()
                .any(|address| requested.eq_ignore_ascii_case(address))
        });
    }

    fn defer_requests(&mut self, candidates: &[String]) {
        self.forget_requests(candidates);
        self.retry.extend_from_slice(candidates);
    }

    fn retry_due(&mut self) {
        self.retry.clear();
    }

    fn accepts_job(&self, generation: usize, candidates: &[String]) -> bool {
        self.pending && self.generation == generation && self.in_flight == candidates
    }

    fn worker_started(&mut self, started: bool) -> bool {
        if !started {
            self.pending = false;
            self.in_flight.clear();
            self.selection = None;
        }
        started
    }

    pub(super) fn get(&self, address: &str) -> Option<&crate::com::Image> {
        self.decoded
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(address))
            .and_then(|(_, image)| image.as_ref())
    }
}

impl CalendarUi {
    pub(super) fn invalidate_participant_jobs(&mut self) {
        self.participant_generation = self.participant_generation.wrapping_add(1);
        self.participant_gate.advance(self.participant_generation);
    }

    pub(super) fn cancel_participant_jobs(&mut self) {
        self.invalidate_participant_jobs();
        if let Some(photos) = &mut self.participants {
            let in_flight = core::mem::take(&mut photos.in_flight);
            photos.forget_requests(&in_flight);
            photos.pending = false;
            photos.selection = None;
        }
    }

    fn clear_participant_cache(&mut self) {
        self.cancel_participant_jobs();
        self.participants = None;
    }

    fn start_participant_photo_job(
        &mut self,
        requests: Vec<String>,
        generation: usize,
        directory: Vec<u16>,
        owner: String,
        account_gate: worker::AccountGate,
    ) {
        let window = self.parent as usize;
        let tag = self.tag();
        let candidates = requests.clone();
        let retry_candidates = requests.clone();
        let participant_gate = self.participant_gate.clone();
        let started = worker::start(self.parent, live::LIVE_MESSAGE, tag, move || {
            live::Outcome::ParticipantPhotos(
                generation,
                candidates,
                presence_net::calendar_photos(&directory, &owner, &requests, || {
                    super::super::app::visible(window as _)
                        && account_gate.is_current(tag)
                        && participant_gate.is_current(generation)
                }),
            )
        });
        if let Some(photos) = &mut self.participants {
            if !photos.worker_started(started) {
                match self
                    .retries
                    .record(self.parent, 6, tag, companion::graph::Cause::Http(503))
                {
                    Ok(true) => photos.defer_requests(&retry_candidates),
                    Ok(false) => {}
                    Err(()) => diagnostic(
                        c"OpenCompanion: participant photo retry timer unavailable."
                            .as_ptr()
                            .cast(),
                    ),
                }
                diagnostic(
                    c"OpenCompanion: participant photo worker unavailable."
                        .as_ptr()
                        .cast(),
                );
            }
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "Coordinates account ownership, cached photos, and the worker"
    )]
    pub(super) fn prepare_participants(&mut self) {
        if !(self.confirmed || self.loading && !self.failed) || !self.expanded {
            if self
                .participants
                .as_ref()
                .is_some_and(|photos| photos.pending)
            {
                self.cancel_participant_jobs();
            }
            return;
        }
        let Some(((directory, owner), account_gate)) = self
            .directory
            .clone()
            .zip(self.live.as_ref().and_then(|live| live.owner.clone()))
            .zip(self.live.as_ref().map(|live| live.gate.clone()))
        else {
            self.clear_participant_cache();
            return;
        };
        #[cfg(feature = "broker-auth")]
        let identity = super::super::token::broker_identity();
        #[cfg(all(test, not(feature = "broker-auth")))]
        let identity = self.participant_identity_for_test.clone();
        #[cfg(all(not(test), not(feature = "broker-auth")))]
        let identity: Option<(String, String)> = None;
        let Ok((_, tenant)) = presence_net::verify_native_identity(&owner, identity) else {
            self.clear_participant_cache();
            return;
        };
        match cache::peek_sync_checked(&directory) {
            Ok(state) if state.owned_by(&owner) => {}
            Ok(_) => {
                self.clear_participant_cache();
                return;
            }
            Err(_) => {
                self.clear_participant_cache();
                diagnostic(
                    c"OpenCompanion: participant photo account unavailable."
                        .as_ptr()
                        .cast(),
                );
                return;
            }
        }
        let Some((now, ttl)) = time::utc_now()
            .ok()
            .zip(super::super::app::people_cache_ttl().ok())
        else {
            self.clear_participant_cache();
            diagnostic(
                c"OpenCompanion: participant photo age unavailable."
                    .as_ptr()
                    .cast(),
            );
            return;
        };
        let now = now.seconds();
        if self
            .participants
            .as_ref()
            .is_some_and(|photos| photos.pending && !photos.tenant.eq_ignore_ascii_case(&tenant))
        {
            self.cancel_participant_jobs();
        }
        let mut photos = match self.participants.take() {
            Some(photos) if !photos.reload && photos.tenant.eq_ignore_ascii_case(&tenant) => photos,
            prior => {
                if let Ok(mut photos) = ParticipantPhotos::read(&tenant, |file| {
                    cache::read_owned(&directory, &owner, file).map_err(|_| ())
                }) {
                    if let Some(prior) = prior {
                        photos.reuse_decoded(prior, now, ttl);
                    }
                    photos
                } else {
                    self.participants =
                        prior.filter(|photos| photos.tenant.eq_ignore_ascii_case(&tenant));
                    diagnostic(
                        c"OpenCompanion: participant photo cache unavailable."
                            .as_ptr()
                            .cast(),
                    );
                    return;
                }
            }
        };
        let selection = self
            .selected_event
            .zip(self.selected())
            .map(|(index, (_, event))| {
                let mut identity = alloc::vec![
                    event.id.clone(),
                    event.uid.clone(),
                    event.organizer_address.clone()
                ];
                identity.extend(
                    event
                        .attendees
                        .iter()
                        .take(6)
                        .map(|person| person.address.clone()),
                );
                (index, self.chosen_card, identity)
            });
        if photos.pending && photos.selection != selection {
            self.invalidate_participant_jobs();
            let in_flight = core::mem::take(&mut photos.in_flight);
            photos.forget_requests(&in_flight);
            photos.pending = false;
            photos.selection = None;
        }
        let requests = if let Some((_, event)) = self.selected() {
            photos.prepare(event, now, ttl);
            if photos.pending
                || self
                    .live
                    .as_ref()
                    .is_none_or(|live| live.participant_account_ready != Some(self.tag()))
            {
                Vec::new()
            } else {
                photos.missing(event, now, ttl)
            }
        } else {
            Vec::new()
        };
        let start = !photos.pending && !requests.is_empty();
        let job_generation = if start {
            self.invalidate_participant_jobs();
            let generation = self.participant_generation;
            photos.generation = generation;
            Some(generation)
        } else {
            None
        };
        if start {
            photos.pending = true;
            photos.in_flight.clone_from(&requests);
            photos.selection = selection;
        }
        self.participants = Some(photos);
        if let Some(generation) = job_generation {
            self.start_participant_photo_job(requests, generation, directory, owner, account_gate);
        }
    }

    pub(super) fn receive_participant_photos(
        &mut self,
        generation: usize,
        candidates: &[String],
        result: Result<Vec<(String, companion::photos::Photo)>, presence_net::Error>,
    ) -> Result<(), Error> {
        let Some(mut photos) = self.participants.take() else {
            return Ok(());
        };
        if generation != self.participant_generation || !photos.accepts_job(generation, candidates)
        {
            self.participants = Some(photos);
            return Ok(());
        }
        photos.pending = false;
        photos.in_flight.clear();
        photos.selection = None;
        match result {
            Ok(updates) => {
                if photos.retry.is_empty() {
                    self.retries.clear(6);
                }
                photos.refresh_candidates(candidates);
                let now = time::utc_now().map_err(|_| Error::Clock)?.seconds();
                photos.merge(updates, now);
                self.participants = Some(photos);
                self.prepare_participants();
                self.invalidate()
            }
            Err(presence_net::Error::Paused) => {
                photos.forget_requests(candidates);
                self.participants = Some(photos);
                Ok(())
            }
            Err(presence_net::Error::Cause(cause)) => {
                if matches!(
                    cause,
                    companion::graph::Cause::Deferred(_)
                        | companion::graph::Cause::Transport(_, _)
                        | companion::graph::Cause::Local
                        | companion::graph::Cause::Http(408 | 429 | 500..=599)
                ) {
                    let retry_cause = match cause {
                        companion::graph::Cause::Deferred(_)
                        | companion::graph::Cause::Http(429 | 503) => cause,
                        _ => companion::graph::Cause::Http(503),
                    };
                    if !self
                        .retries
                        .record(self.parent, 6, self.tag(), retry_cause)
                        .map_err(|()| Error::RetryTimer)?
                    {
                        self.retries
                            .postpone_for(self.parent, 6, self.tag(), 300)
                            .map_err(|()| Error::RetryTimer)?;
                    }
                    photos.defer_requests(candidates);
                }
                self.participants = Some(photos);
                diagnostic(
                    c"OpenCompanion: participant photo unavailable."
                        .as_ptr()
                        .cast(),
                );
                Ok(())
            }
        }
    }

    pub(super) fn restore_cached_photo(&mut self) {
        #[cfg(feature = "broker-auth")]
        let identity = super::super::token::broker_identity();
        #[cfg(not(feature = "broker-auth"))]
        let identity: Option<(String, String)> = None;
        self.restore_cached_photo_for(identity.as_ref());
    }

    pub(super) fn restore_cached_photo_for(&mut self, identity: Option<&(String, String)>) {
        if !self.confirmed || self.photo.is_some() {
            return;
        }
        let Some((directory, (object, tenant))) = self.directory.as_deref().zip(identity) else {
            return;
        };
        if !self
            .live
            .as_ref()
            .and_then(|live| live.owner.as_deref())
            .is_some_and(|owner| owner.eq_ignore_ascii_case(object))
        {
            return;
        }
        let result = (|| {
            let now = time::utc_now().map_err(|_| ())?.seconds();
            let ttl = super::super::app::people_cache_ttl()?;
            super::super::net::cached_self_photo(directory, object, tenant, now, ttl)
                .map_err(|_| ())
        })();
        match result {
            Ok(Some(bytes)) => {
                self.photo = crate::com::decode(&bytes)
                    .map_err(|_| {
                        diagnostic(
                            c"OpenCompanion: cached header photo unavailable."
                                .as_ptr()
                                .cast(),
                        );
                    })
                    .ok();
            }
            Ok(None) => {}
            Err(()) => diagnostic(
                c"OpenCompanion: header photo cache unavailable."
                    .as_ptr()
                    .cast(),
            ),
        }
    }

    /// Asks once for the signed-in user's photo (live mode).
    pub(super) fn ask_photo(&mut self) {
        if self.live.is_none()
            || !self.confirmed
            || self.photo_asked
            || self.photo_in_flight
            || !super::super::app::visible(self.parent)
        {
            return;
        }
        if live::start(self.parent, self.tag(), live::Job::Photo) {
            self.photo_asked = true;
            self.photo_in_flight = true;
        }
    }

    pub(super) fn photo_check_on_reopen(&mut self) -> bool {
        let allowed = !self.retries.pending(3);
        if allowed {
            self.photo_asked = false;
        }
        allowed
    }

    pub(in super::super) fn retry_timer(&mut self) -> Result<(), Error> {
        if !super::super::app::visible(self.parent) {
            return Ok(());
        }
        let now = time::utc_now().map_err(|_| Error::Clock)?.seconds();
        if self.retries.take_due(now, 0) == Some(self.tag()) {
            self.refresh()?;
        }
        if let Some(generation) = self.retries.take_due(now, 1) {
            if self
                .live
                .as_ref()
                .is_some_and(|live| live.generation as usize == generation)
            {
                self.start_search()?;
                let generation = self
                    .live
                    .as_ref()
                    .map_or(0, |live| live.generation as usize);
                self.retries.rekey(1, generation);
            }
        }
        if let Some(day) = self.retries.take_due(now, 2) {
            if self.other_first.is_some_and(|first| {
                range_retry_key(first) == day && self.other_covers(self.selected_date)
            }) {
                self.other_first = None;
                self.fetch_other(self.selected_date)?;
            }
        }
        if self.retries.take_due(now, 3) == Some(self.tag()) {
            self.photo_asked = false;
            self.ask_photo();
        }
        if let Some(server) = self.retries.take_due(now, 4) {
            if self.expanded {
                if let Some(index) = self.selected_event {
                    if index
                        .checked_sub(self.local)
                        .and_then(|row| self.server_rows.get(row))
                        .copied()
                        == Some(server)
                    {
                        self.enrich_result(index)?;
                    }
                }
            }
        }
        if self.retries.take_due(now, 5) == Some(self.tag()) {
            if let Some(live) = &mut self.live {
                live.categories_state = super::dispatch::CategoryState::Idle;
            }
            self.ask_categories();
        }
        if self.retries.take_due(now, 6) == Some(self.tag()) {
            if let Some(photos) = &mut self.participants {
                photos.retry_due();
            }
            self.prepare_participants();
        }
        self.retries
            .arm(self.parent)
            .map_err(|()| Error::RetryTimer)
    }

    #[cfg(test)]
    pub(in super::super) fn make_category_retry_due_for_test(&mut self) {
        self.retries.make_due(5);
    }

    #[cfg(test)]
    pub(in super::super) fn simulate_initial_refresh_for_test(&mut self) {
        self.confirmed = false;
        self.loading = true;
        if let Some(live) = &mut self.live {
            live.refreshing = true;
            live.participant_account_ready = None;
        }
    }

    #[cfg(test)]
    pub(in super::super) fn participant_job_pending_for_test(&self) -> bool {
        self.participants
            .as_ref()
            .is_some_and(|photos| photos.pending)
    }

    #[cfg(test)]
    pub(in super::super) fn participant_in_flight_for_test(&self) -> Vec<String> {
        self.participants
            .as_ref()
            .map_or_else(Vec::new, |photos| photos.in_flight.clone())
    }

    #[cfg(test)]
    pub(in super::super) fn participant_generation_for_test(&self) -> usize {
        self.participant_generation
    }

    #[cfg(test)]
    pub(in super::super) fn actions_ready_for_test(&self) -> bool {
        self.confirmed && !self.failed
    }

    #[cfg(test)]
    pub(in super::super) fn fail_participant_photo_for_test(&mut self, address: &str) {
        self.invalidate_participant_jobs();
        let candidate = String::from(address);
        self.participants = Some(ParticipantPhotos {
            tenant: self
                .participant_identity_for_test
                .as_ref()
                .map_or_else(String::new, |(_, tenant)| tenant.clone()),
            requested: alloc::vec![(candidate.clone(), 0)],
            in_flight: alloc::vec![candidate.clone()],
            generation: self.participant_generation,
            pending: true,
            ..ParticipantPhotos::default()
        });
        self.receive_participant_photos(
            self.participant_generation,
            &[candidate],
            Err(presence_net::Error::Cause(Cause::Http(503))),
        )
        .unwrap();
    }

    #[cfg(test)]
    pub(in super::super) fn participant_photo_retry_for_test(&self, address: &str) -> bool {
        self.retries.pending(6)
            && self.participants.as_ref().is_some_and(|photos| {
                photos
                    .retry
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(address))
            })
    }

    #[cfg(test)]
    pub(in super::super) fn make_participant_retry_due_for_test(&mut self) {
        self.retries.make_due(6);
    }

    #[cfg(test)]
    pub(in super::super) fn participant_retry_deadline_for_test(&self) -> Option<i64> {
        self.retries.deadline(6)
    }

    pub(in super::super) fn reopen_live(&mut self) -> Result<(), Error> {
        self.summary.timer_fired(self.parent);
        self.clock = self.read_clock()?;
        #[cfg(feature = "tester-token")]
        self.require_confirmation()?;
        self.prepare_presence()?;
        self.cancel_participant_jobs();
        if let Some(live) = &mut self.live {
            live.participant_account_ready = None;
        }
        if let Some(photos) = &mut self.participants {
            photos.reload = true;
            if self.expanded {
                self.prepare_participants();
                self.invalidate()?;
            }
        }
        self.retries
            .arm(self.parent)
            .map_err(|()| Error::RetryTimer)?;
        self.resume_search();
        if self.other_calendar.is_some() {
            self.other_calendar = None;
            self.other_first = None;
            self.other_failure = None;
            self.other_due = false;
        }
        if !self.retries.pending(0) {
            self.refresh()?;
        }
        if !self.retries.pending(2) {
            self.fetch_other(self.selected_date)?;
        }
        if self.photo_check_on_reopen() {
            self.ask_photo();
        }
        if let Some(live) = &mut self.live {
            if live.categories_state == super::dispatch::CategoryState::Done {
                live.categories_state = super::dispatch::CategoryState::Idle;
            }
        }
        self.ask_categories();
        self.position_controls()?;
        Ok(())
    }

    /// Decodes the user's photo; none, too large or undecodable keeps the
    /// generic picture.
    pub(super) fn apply_photo(
        &mut self,
        result: Result<Option<Vec<u8>>, Cause>,
    ) -> Result<(), Error> {
        let Ok(Some(bytes)) = result else {
            return Ok(());
        };
        if bytes.len() > companion::photos::MAX_PHOTO_BYTES {
            return Ok(());
        }
        self.photo = crate::com::decode(&bytes).ok();
        self.invalidate()
    }
}

#[cfg(test)]
#[path = "calendar_ui_live_tests.rs"]
mod tests;
