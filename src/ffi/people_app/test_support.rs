//! Existing synthetic People UI test controls.

use super::*;

#[cfg(test)]
impl PeopleUi {
    pub(in super::super) fn contact_enrichment_for_test(
        &mut self,
        id: &str,
        email: &str,
    ) -> people_net::Enrich {
        self.people.push(Person {
            id: String::from(id),
            email: String::from(email),
            ..Person::default()
        });
        self.enrichment(&[String::from(id)], Some(String::from(id)), false)
            .unwrap()
    }

    pub(in super::super) fn set_profile_for_test(&mut self, id: &str) {
        self.drill = Drill::Profile {
            id: String::from(id),
            from_meeting: false,
        };
    }

    pub(in super::super) fn use_store_for_test(&mut self, directory: Vec<u16>) {
        self.favorites = Favorites::default();
        self.saved.clear();
        self.meeting = None;
        if let Some(live) = &mut self.live {
            live.directory = Some(directory);
            live.confirmed = false;
            live.favorites_ready = false;
        }
    }

    pub(in super::super) fn saved_ids_for_test(&self) -> Vec<String> {
        self.saved.iter().map(|person| person.id.clone()).collect()
    }

    pub(in super::super) fn me_photo_state_for_test(&self) -> (bool, bool) {
        self.live
            .as_ref()
            .map_or((false, false), |live| (live.me_asked, live.me_in_flight))
    }

    pub(in super::super) fn set_me_photo_state_for_test(&mut self, asked: bool, in_flight: bool) {
        if let Some(live) = &mut self.live {
            live.me_asked = asked;
            live.me_in_flight = in_flight;
        }
    }

    pub(in super::super) fn reset_me_photo_check_for_test(&mut self) {
        self.me_photo_check_on_reopen();
    }

    pub(in super::super) fn expire_presence_for_test(&mut self) {
        if let Some(live) = &mut self.live {
            let expired =
                DateTime::from_seconds(time::utc_now().unwrap().seconds() - PRESENCE_TTL_SECONDS)
                    .unwrap();
            for (_, refreshed) in &mut live.profiled {
                *refreshed = expired;
            }
            live.enriched_at = Some(expired);
        }
        self.arm_presence_timer().unwrap();
    }

    pub(in super::super) fn has_presence_for_test(&self, id: &str) -> bool {
        self.photos.presence(id).is_some()
    }

    pub(in super::super) fn my_presence_for_test(&self) -> Option<Presence> {
        self.my_presence()
    }

    pub(in super::super) fn shown_enrichment_for_test(&self, mask: u8) -> people_net::Enrich {
        self.shown_enrichment(mask).unwrap()
    }

    pub(in super::super) fn intercept_enrichments_for_test(&mut self) {
        self.intercepted_enrichments = Some(0);
    }

    pub(in super::super) fn mark_fresh_for_test(&mut self) {
        if let Some(live) = &mut self.live {
            live.refreshed = time::utc_now().ok();
        }
    }

    pub(in super::super) fn enrichments_for_test(&self) -> usize {
        self.intercepted_enrichments.unwrap_or(0)
    }

    pub(in super::super) fn retry_for_test(&mut self, slot: usize) {
        self.retries.make_due(slot);
    }

    pub(in super::super) fn retry_enrichment_for_test(&self) -> u8 {
        self.retry_enrichment
    }

    pub(in super::super) fn set_enrichment_running_for_test(&mut self, count: u32) {
        if let Some(live) = &mut self.live {
            live.enrich_running = count;
            live.enriching = count != 0;
        }
    }

    pub(in super::super) fn group_photos_for_test(&mut self, ids: Vec<String>) {
        self.set_enrichment_running_for_test(1);
        self.live.as_mut().unwrap().group_photos = ids;
    }

    pub(in super::super) fn profile_enrichment_for_test(&self, id: &str) -> people_net::Enrich {
        self.profile_enrichment(id).unwrap()
    }

    pub(in super::super) fn enrichment_running_for_test(&self) -> u32 {
        self.live.as_ref().map_or(0, |live| live.enrich_running)
    }

    pub(in super::super) fn pending_retry_for_test(&self, slot: usize) -> bool {
        self.retries.pending(slot)
    }

    pub(in super::super) fn persona_for_test(&self) -> &persona_view::View {
        &self.persona
    }

    #[cfg(test)]
    pub(in super::super) fn persona_icon_requests_for_test(&mut self) -> Vec<String> {
        self.persona.list.file_icon_requests()
    }

    /// The account button's initials from synthetic token claims.
    pub(in super::super) fn set_account(&mut self, claims: &companion::token::Claims) {
        self.monogram = chrome::Monogram::new(&self.locale, claims);
    }

    pub(in super::super) fn status(&self) -> String {
        self.status_text()
    }

    pub(in super::super) fn list(&self, which: Which) -> &ListUi {
        &self.lists[which as usize]
    }

    pub(in super::super) fn favorite_ids(&self) -> &[String] {
        self.favorites.ids()
    }

    pub(in super::super) fn search_window(&self) -> HWND {
        self.search.0
    }

    pub(in super::super) fn undo_offered(&self) -> bool {
        self.removed.is_some()
    }

    /// Focuses a person as a click or arrow key would.
    pub(in super::super) fn focus_in(&mut self, which: Which, id: &str) {
        self.focus_person(which, id);
        let _ = self.notice_from(which, Notice::Changed);
    }

    /// Live mode without a store or requests, for state tests.
    pub(in super::super) fn use_live(&mut self) {
        let Some(source) = token::source() else {
            return;
        };
        self.live = Some(Live {
            _source: source,
            directory: None,
            object: String::from("test-account-1"),
            due: false,
            refreshed: None,
            cached: false,
            incomplete: false,
            cache_ttl: companion::sync::PEOPLE_TTL_SECONDS,
            loading: false,
            server: Vec::new(),
            server_generation: None,
            server_partial: None,
            photos: Vec::new(),
            enriching: false,
            enriched_at: time::utc_now().ok(),
            group_profile: None,
            group_presence: false,
            group_photos: Vec::new(),
            enriched: true,
            enrich_running: 0,
            enrich_failed: false,
            profiled: Vec::new(),
            profiles_in_flight: Vec::new(),
            me_asked: true,
            me_in_flight: false,
            favorites_ready: true,
            confirmed: false,
            check: None,
        });
        self.schedules.clear();
        let _ = self.rebuild();
    }

    /// Delivers a worker outcome as its message would.
    pub(in super::super) fn receive_for_test(&mut self, tag: usize, outcome: Outcome) {
        self.receive(tag, outcome).unwrap();
    }

    /// The account generation jobs are tagged with.
    pub(in super::super) fn account_tag(&self) -> usize {
        self.account as usize
    }

    /// Whether a meeting is known (banner or drill-in).
    pub(in super::super) fn has_meeting(&self) -> bool {
        self.meeting.is_some()
    }

    /// Shows a one-off status message, as an action would.
    pub(in super::super) fn tell(&mut self, text: &str) {
        let _ = self.say(text);
    }

    /// The Best match's stable ID while searching.
    pub(in super::super) fn best(&self) -> Option<&str> {
        self.best_id.as_deref()
    }

    /// "home", "meeting" or the profile's stable ID.
    pub(in super::super) fn drill(&self) -> &str {
        match &self.drill {
            Drill::None => "home",
            Drill::Meeting => "meeting",
            Drill::Profile { id, .. } => id,
        }
    }

    /// The banner's names line as announced.
    pub(in super::super) fn banner(&self) -> Option<String> {
        self.meeting
            .as_ref()
            .filter(|_| self.banner_shown())
            .map(|meeting| self.banner_text(meeting))
    }

    /// The card's extended lines.
    pub(in super::super) fn card(&self) -> Vec<String> {
        self.card_person()
            .map(|person| {
                self.card_lines(person)
                    .into_iter()
                    .map(|(_, line)| line)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The menu's favorite toggle for the focused person.
    pub(in super::super) fn toggle_focused(&mut self) {
        if let Some(id) = self.focused().map(|person| person.id.clone()) {
            let _ = self.toggle_favorite(&id);
        }
    }

    /// The menu's Copy contact for the focused person.
    pub(in super::super) fn copy_focused(&mut self) {
        if let Some(person) = self.focused().cloned() {
            let _ = self.copy_contact(&person);
        }
    }

    /// The query generation a server search is tagged with.
    pub(in super::super) fn search_generation(&self) -> u32 {
        self.generation
    }

    pub(in super::super) fn search_gate_for_test(&self) -> worker::AccountGate {
        self.account_gate.clone()
    }

    /// Whether `id` shows a decoded photo.
    pub(in super::super) fn has_photo(&self, id: &str) -> bool {
        self.photos.get(id).is_some()
    }

    /// Whether the header shows the signed-in user's photo.
    pub(in super::super) fn has_me_photo(&self) -> bool {
        self.me.is_some()
    }

    pub(in super::super) fn presence_asked(&self, id: &str) -> bool {
        self.enrichment(&[String::from(id)], Some(String::from(id)), false)
            .is_some_and(|asked| !asked.presence_ids.is_empty())
    }

    pub(in super::super) fn prepare_empty_people_for_confirmation(&mut self) {
        self.people.clear();
    }

    pub(in super::super) fn start_photos_for_test(&mut self) {
        self.start_photos();
    }

    pub(in super::super) fn enrichment_pending_for_test(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.enriching)
    }

    pub(in super::super) fn prepare_stale_profile_for_test(&mut self, person: Person) {
        let live = self.live.as_mut().unwrap();
        live.server.push(person.clone());
        live.enriched_at = None;
        live.refreshed = time::utc_now().ok();
        live.confirmed = true;
        self.profile_person = Some(person.clone());
        self.drill = Drill::Profile {
            id: person.id,
            from_meeting: false,
        };
    }

    pub(in super::super) fn reopen_for_test(&mut self) {
        self.reopen().unwrap();
    }

    pub(in super::super) fn require_confirmation_for_test(&mut self) {
        self.require_confirmation();
    }

    pub(in super::super) fn profile_enrichment_pending_for_test(&self, id: &str) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| live.profiles_in_flight.iter().any(|known| known == id))
    }

    pub(in super::super) fn profile_enrichment_recent_for_test(&self, id: &str) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| live.profiled.iter().any(|(known, _)| known == id))
    }

    pub(in super::super) fn start_profile_for_test(&mut self, id: &str) {
        self.start_profile(id);
    }

    pub(in super::super) fn start_search_for_test(&mut self) -> Result<(), Error> {
        self.start_search()
    }

    pub(in super::super) fn searching_for_test(&self) -> bool {
        self.searching
    }

    pub(in super::super) fn initial_focus_is_back_for_test(&self) -> bool {
        self.initial_focus() == self.back.0
    }

    pub(in super::super) fn server_search_cached_for_test(&self) -> bool {
        self.server_search_cached()
    }
}
