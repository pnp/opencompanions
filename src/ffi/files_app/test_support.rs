use super::*;

#[cfg(test)]
impl FilesUi {
    #[cfg(not(feature = "broker-auth"))]
    pub(in super::super) fn set_onedrive_for_test(&mut self, account: &str) -> Result<(), Error> {
        self.onedrive = core::cell::OnceCell::new();
        let _ = self.onedrive.set(Some(String::from(account)));
        self.position()
    }

    /// Shows another honest state (tests render each one).
    pub(in super::super) fn set_state(&mut self, state: State) -> Result<(), Error> {
        self.state = state;
        self.notice = None;
        self.show_status()?;
        self.position()
    }

    pub(in super::super) fn status(&self) -> String {
        self.status_text()
    }

    pub(in super::super) fn empty_matches_for_test(&self) -> bool {
        self.empty_matches()
    }

    pub(in super::super) fn feed_list(&self) -> &ListUi {
        &self.feed
    }

    pub(in super::super) fn show_tip_for_test(&mut self) {
        self.tip.show(Some(("Internal", "Description")));
    }

    pub(in super::super) fn tip_shown_for_test(&self) -> bool {
        self.tip.shown_for_test()
    }

    pub(in super::super) fn search_window(&self) -> HWND {
        self.search.0
    }

    /// Copy link applies to the focused row (stored rows behind a failure
    /// state offer no actions).
    pub(in super::super) fn copy_available(&self) -> bool {
        self.action_available(ActionKind::Copy)
    }

    /// Live mode over the sample rows, without a store or requests.
    pub(in super::super) fn use_live(&mut self) {
        let Some(source) = token::source() else {
            return;
        };
        self.live = Some(Live {
            _source: source,
            directory: None,
            owner: String::from(TEST_ACCOUNT),
            due: false,
            refreshed: None,
            cached: false,
            cache_unsaved: false,
            refreshing: false,
            confirmed: false,
            unconfirmed: false,
            feed_partial: false,
            address: None,
            server: Vec::new(),
            server_generation: None,
            server_partial: false,
            server_next: 0,
            suggestions: Vec::new(),
            known: Vec::new(),
            claims: None,
        });
        // The photo job would reach the network.
        self.photo_asked = true;
        self.photo_in_flight = false;
        self.state = State::Ready {
            shown: 0,
            partial: false,
        };
        let _ = self.set_lists();
        self.recount();
    }

    #[cfg(test)]
    pub(in super::super) fn set_cache_directory_for_test(&mut self, directory: Vec<u16>) {
        self.live.as_mut().unwrap().directory = Some(directory);
    }

    pub(in super::super) fn receive_for_test(&mut self, tag: usize, outcome: Outcome) {
        self.receive(tag, outcome).unwrap();
    }

    #[cfg(test)]
    pub(in super::super) fn photo_state_for_test(&self) -> (bool, bool) {
        (self.photo_asked, self.photo_in_flight)
    }

    #[cfg(test)]
    pub(in super::super) fn set_photo_state_for_test(&mut self, asked: bool, in_flight: bool) {
        self.photo_asked = asked;
        self.photo_in_flight = in_flight;
    }

    #[cfg(test)]
    pub(in super::super) fn reset_photo_check_for_test(&mut self) {
        if self.photo_check_on_reopen() {
            self.photo_asked = false;
        }
    }

    pub(in super::super) fn account_tag(&self) -> usize {
        self.account as usize
    }

    pub(in super::super) fn require_confirmation_for_test(&mut self) {
        self.require_confirmation().unwrap();
    }

    pub(in super::super) fn start_search_for_test(&mut self) -> Result<(), Error> {
        self.start_search()
    }

    pub(in super::super) fn focus_first_file(&mut self) {
        self.feed.focus_row(0);
    }

    pub(in super::super) fn initial_focus_is_back_for_test(&self) -> bool {
        self.initial_focus() == self.back.0
    }

    pub(in super::super) fn focus_file_for_test(&mut self, position: usize) {
        self.feed.focus_row(position);
    }

    /// The link Copy link and Open use: the details view's file, else the
    /// focused row's.
    pub(in super::super) fn target_link(&self) -> Option<String> {
        self.target()
            .and_then(|file| file.link.as_ref())
            .map(|link| String::from(link.as_str()))
    }

    /// The file query's generation (server answers carry it).
    pub(in super::super) fn query_generation(&self) -> u32 {
        self.query.generation
    }

    pub(in super::super) fn next_page_for_test(&self) -> Option<usize> {
        self.next_page()
    }

    pub(in super::super) fn scroll_feed_for_test(&mut self, delta: i32) {
        self.feed.scroll_by(delta).unwrap();
    }

    pub(in super::super) fn intercept_searches_for_test(&mut self) {
        self.intercepted_searches = Some(Vec::new());
    }

    pub(in super::super) fn intercepted_searches_for_test(&self) -> &[usize] {
        self.intercepted_searches.as_deref().unwrap_or(&[])
    }

    /// The selected person's address, which the person filter's query uses.
    pub(in super::super) fn person_address(&self) -> Option<String> {
        self.query
            .person
            .and_then(|index| self.people.get(index))
            .map(|person| person.address.clone())
    }

    pub(in super::super) fn suggestion_count(&self) -> usize {
        self.people.len()
    }

    /// The text chip `slot` draws (and measures).
    pub(in super::super) fn chip_label_for_test(&self, slot: usize) -> String {
        self.chip_label(SLOTS[slot])
    }

    /// Whether a feed refresh or account check is running.
    pub(in super::super) fn refreshing(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.refreshing)
    }

    pub(in super::super) fn refresh_pending_for_test(&mut self) {
        let live = self.live.as_mut().unwrap();
        live.due = true;
        live.refreshing = true;
    }

    /// Replaces the person chips, built as at launch.
    pub(in super::super) fn set_people_for_test(&mut self, people: &[companion::people::Person]) {
        self.people = people
            .iter()
            .map(|person| Suggested::new(&self.locale, person, None))
            .collect();
        self.name_chips().unwrap();
        self.position().unwrap();
    }

    /// Replaces the person search's local tier (People's stored people).
    pub(in super::super) fn set_known_for_test(&mut self, known: Vec<companion::people::Person>) {
        self.known = known;
    }

    pub(in super::super) fn picker_list(&self) -> &ListUi {
        &self.picker_list
    }

    /// The person search's current generation (server answers carry it).
    pub(in super::super) fn picker_generation(&self) -> u32 {
        self.picker.as_ref().map_or(0, |picker| picker.generation)
    }

    /// Chooses row `position` of the people list (Enter or a click).
    pub(in super::super) fn pick_for_test(&mut self, position: usize) {
        self.choose(position).unwrap();
    }

    /// The relative modification time a feed row shows.
    pub(in super::super) fn relative_modified(&self, position: usize) -> String {
        self.file_at(position)
            .and_then(|file| when(file.time(Verb::Modified)))
            .unwrap_or_default()
    }
}
