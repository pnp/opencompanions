use super::super::{app, net, presence_net};
use super::{CalendarUi, Error, String, Vec, card, live, set_text, worker};
use companion::presence::Presence;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

pub(super) const TIMER: usize = 4;
const FRESH_MS: u64 = 5 * 60 * 1000;
const TEAMS_TIMEOUT_MS: u64 = 5 * 1000;

struct Entry {
    address: String,
    state: Option<Presence>,
    fetched: u64,
}

pub(super) struct State {
    selection: Vec<String>,
    entries: Vec<Entry>,
    generation: usize,
    gate: worker::AccountGate,
    pending: Option<(usize, Vec<String>)>,
    teams_waiting: Option<(usize, u64)>,
    graph_only_next: bool,
    retry_at: u64,
    named: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            selection: Vec::new(),
            entries: Vec::new(),
            generation: 0,
            gate: worker::AccountGate::new(0),
            pending: None,
            teams_waiting: None,
            graph_only_next: false,
            retry_at: 0,
            named: false,
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.gate.advance(self.generation.wrapping_add(1));
    }
}

impl State {
    fn select(&mut self, addresses: Vec<String>) {
        if self.selection != addresses {
            self.generation = self.generation.wrapping_add(1);
            self.gate.advance(self.generation);
            // Let the cancelled worker drain before another query starts.
            self.selection = addresses;
        }
    }

    fn worker_started(&mut self, started: bool, now: u64) -> bool {
        if started {
            self.graph_only_next = false;
        } else {
            self.pending = None;
            self.retry_at = now.saturating_add(FRESH_MS);
        }
        started
    }

    fn retry_deadline(&self, now: u64) -> Option<u64> {
        (self.pending.is_none() && self.retry_at > now).then_some(self.retry_at)
    }

    fn take_retry_due(&mut self, now: u64) -> bool {
        if self.pending.is_none() && self.retry_at != 0 && now >= self.retry_at {
            self.retry_at = 0;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
impl CalendarUi {
    pub(in super::super) fn pending_presence_for_test(&mut self, addresses: &[&str]) -> usize {
        let state = &mut self
            .live
            .as_mut()
            .expect("synthetic live calendar")
            .presence;
        let addresses: Vec<String> = addresses
            .iter()
            .map(|address| String::from(*address))
            .collect();
        state.select(addresses.clone());
        state.generation = state.generation.wrapping_add(1);
        state.gate.advance(state.generation);
        state.pending = Some((state.generation, addresses));
        state.generation
    }
}

impl State {
    fn begin_graph_fallback(&mut self, generation: usize) -> bool {
        if self
            .pending
            .as_ref()
            .is_none_or(|(pending, _)| *pending != generation)
        {
            return false;
        }
        self.pending = None;
        self.teams_waiting = None;
        self.graph_only_next = true;
        self.retry_at = 0;
        self.generation = self.generation.wrapping_add(1);
        self.gate.advance(self.generation);
        true
    }

    pub(super) fn clear(&mut self) {
        self.select(Vec::new());
        self.pending = None;
        self.teams_waiting = None;
        self.graph_only_next = false;
        self.entries.clear();
        self.retry_at = 0;
    }

    fn cached(&self, address: &str, now: u64) -> Option<&Entry> {
        self.entries.iter().find(|entry| {
            entry.address.eq_ignore_ascii_case(address)
                && now.saturating_sub(entry.fetched) < FRESH_MS
        })
    }

    fn remember(&mut self, addresses: Vec<String>, found: &[(String, Presence)], now: u64) {
        self.entries.retain(|entry| {
            now.saturating_sub(entry.fetched) < FRESH_MS
                && !addresses
                    .iter()
                    .any(|address| entry.address.eq_ignore_ascii_case(address))
        });
        for address in addresses {
            if self.entries.len() == companion::presence::MAX_IDS {
                self.entries.remove(0);
            }
            let state = found
                .iter()
                .find(|(known, _)| known.eq_ignore_ascii_case(&address))
                .map(|(_, state)| *state);
            self.entries.push(Entry {
                address,
                state,
                fetched: now,
            });
        }
    }
}

fn ticks() -> u64 {
    // SAFETY: GetTickCount64 has no preconditions.
    unsafe { GetTickCount64() }
}

impl CalendarUi {
    pub(super) fn prepare_presence(&mut self) -> Result<(), Error> {
        let mut addresses = Vec::new();
        if self.confirmed && self.expanded && app::visible(self.parent) {
            if let Some((_, event)) = self.selected() {
                for address in core::iter::once(&event.organizer_address)
                    .chain(event.attendees.iter().take(6).map(|person| &person.address))
                {
                    if !address.is_empty()
                        && !addresses
                            .iter()
                            .any(|known: &String| known.eq_ignore_ascii_case(address))
                    {
                        addresses.push(address.to_ascii_lowercase());
                    }
                }
            }
        }
        let tag = self.tag();
        let now = ticks();
        let Some(state) = self.live.as_mut() else {
            return Ok(());
        };
        state.presence.select(addresses);
        let needed: Vec<String> = state
            .presence
            .selection
            .iter()
            .filter(|address| state.presence.cached(address, now).is_none())
            .cloned()
            .collect();
        if needed.is_empty() {
            state.presence.graph_only_next = false;
        }
        if !needed.is_empty() && state.presence.pending.is_none() && now >= state.presence.retry_at
        {
            if let Some(object) = state.owner.clone() {
                state.presence.retry_at = 0;
                state.presence.generation = state.presence.generation.wrapping_add(1);
                let generation = state.presence.generation;
                state.presence.gate.advance(generation);
                state.presence.pending = Some((generation, needed.clone()));
                let graph_only = state.presence.graph_only_next;
                let account = state.gate.clone();
                let selection = state.presence.gate.clone();
                let directory = self.directory.clone();
                let window = self.parent as usize;
                let started = worker::start(self.parent, live::LIVE_MESSAGE, tag, move || {
                    live::Outcome::Presence(
                        generation,
                        match presence_net::calendar(
                            directory.as_deref(),
                            &object,
                            &needed,
                            graph_only,
                            || {
                                app::visible(window as _)
                                    && account.is_current(tag)
                                    && selection.is_current(generation)
                            },
                            move |result| {
                                let outcome = match result {
                                    Ok(found) => live::Outcome::Presence(generation, Ok(found)),
                                    Err(()) => live::Outcome::PresenceTeamsUnavailable(generation),
                                };
                                worker::post_tagged(
                                    window as _,
                                    live::LIVE_MESSAGE,
                                    tag,
                                    alloc::boxed::Box::new(outcome),
                                );
                            },
                        ) {
                            Ok(Some(found)) => Ok(found),
                            Ok(None) => return live::Outcome::PresencePending(generation),
                            Err(error) => Err(error),
                        },
                    )
                });
                if !state.presence.worker_started(started, now) {
                    net::store_diagnostic(c"OpenCompanion: presence worker unavailable.");
                }
            }
        }
        self.arm_presence_timer()?;
        self.presence_names()?;
        Ok(())
    }

    pub(super) fn presence_for(&self, address: &str) -> Option<Presence> {
        if !self.confirmed || !self.expanded {
            return None;
        }
        self.live
            .as_ref()?
            .presence
            .cached(address, ticks())
            .and_then(|entry| entry.state)
    }

    pub(super) fn receive_presence(
        &mut self,
        generation: usize,
        result: Result<Vec<(String, Presence)>, presence_net::Error>,
    ) -> Result<(), Error> {
        let Some(state) = self.live.as_mut().map(|live| &mut live.presence) else {
            return Ok(());
        };
        if state
            .pending
            .as_ref()
            .is_none_or(|(pending, _)| *pending != generation)
        {
            return Ok(());
        }
        let (_, addresses) = state.pending.take().ok_or(Error::Window)?;
        state.teams_waiting = None;
        if state.generation != generation {
            return self.prepare_presence();
        }
        match result {
            Ok(found) => state.remember(addresses, &found, ticks()),
            Err(presence_net::Error::Paused) => {}
            Err(presence_net::Error::Cause(cause)) => {
                state.retry_at = ticks().saturating_add(FRESH_MS);
                presence_net::diagnose(cause);
            }
        }
        self.arm_presence_timer()?;
        self.presence_names()?;
        self.invalidate()
    }

    pub(super) fn note_presence_pending(&mut self, generation: usize) -> Result<(), Error> {
        let Some(state) = self.live.as_mut().map(|live| &mut live.presence) else {
            return Ok(());
        };
        if state
            .pending
            .as_ref()
            .is_none_or(|(pending, _)| *pending != generation)
        {
            return Ok(());
        }
        state.teams_waiting = Some((generation, ticks()));
        self.arm_presence_timer()?;
        Ok(())
    }

    pub(super) fn fallback_presence_to_graph(&mut self, generation: usize) -> Result<(), Error> {
        let Some(state) = self.live.as_mut().map(|live| &mut live.presence) else {
            return Ok(());
        };
        if !state.begin_graph_fallback(generation) {
            return Ok(());
        }
        self.prepare_presence()
    }

    fn presence_names(&mut self) -> Result<(), Error> {
        let Some(state) = self.live.as_ref().map(|live| &live.presence) else {
            return Ok(());
        };
        if state.entries.is_empty() && !state.named {
            return Ok(());
        }
        let selected = self
            .selected_card()
            .filter(|_| self.confirmed && self.expanded);
        for (index, card) in self.cards.iter().enumerate() {
            let Some(event) = self.events().get(card.placement.event) else {
                continue;
            };
            let mut name = card::accessible_name(event, self.showing_results())?;
            if Some(index) == selected {
                for (person, address) in core::iter::once((
                    event.organizer.as_deref().unwrap_or("Organizer"),
                    event.organizer_address.as_str(),
                ))
                .chain(
                    event
                        .attendees
                        .iter()
                        .take(6)
                        .map(|person| (person.name.as_str(), person.address.as_str())),
                ) {
                    if let Some(state) = self.presence_for(address) {
                        name.push_str(". ");
                        name.push_str(person);
                        name.push_str(": Current presence: ");
                        name.push_str(state.label());
                    }
                }
            }
            set_text(card.window.0, &name)?;
        }
        if let Some(live) = &mut self.live {
            live.presence.named = self.expanded && !live.presence.entries.is_empty();
        }
        Ok(())
    }

    fn arm_presence_timer(&mut self) -> Result<(), Error> {
        // SAFETY: The timer belongs to this UI thread's live parent window.
        unsafe { KillTimer(self.parent, TIMER) };
        let now = ticks();
        let deadline = self.live.as_ref().and_then(|live| {
            let cache_deadline = live
                .presence
                .entries
                .iter()
                .filter(|entry| {
                    entry.state.is_some() && now.saturating_sub(entry.fetched) < FRESH_MS
                })
                .map(|entry| entry.fetched.saturating_add(FRESH_MS))
                .min();
            let teams_deadline = live
                .presence
                .teams_waiting
                .map(|(_, started)| started.saturating_add(TEAMS_TIMEOUT_MS));
            let retry_deadline = live.presence.retry_deadline(now);
            cache_deadline
                .into_iter()
                .chain(teams_deadline)
                .chain(retry_deadline)
                .min()
        });
        if let Some(deadline) = deadline {
            let delay = u32::try_from(deadline.saturating_sub(now).max(1)).unwrap_or(u32::MAX);
            // SAFETY: The timer is owned by this UI thread; there is no callback.
            if unsafe { SetTimer(self.parent, TIMER, delay, None) } == 0 {
                let teams_pending = self.live.as_ref().and_then(|live| {
                    live.presence
                        .teams_waiting
                        .map(|(generation, _)| generation)
                });
                if let Some(generation) = teams_pending {
                    self.fallback_presence_to_graph(generation)?;
                    return Ok(());
                }
                if let Some(live) = &mut self.live {
                    live.presence.entries.clear();
                }
                net::store_diagnostic(c"OpenCompanion: presence expiry timer unavailable.");
            }
        }
        Ok(())
    }

    pub(in super::super) fn presence_timer(&mut self) -> Result<(), Error> {
        let now = ticks();
        let timed_out = self.live.as_ref().and_then(|live| {
            live.presence
                .teams_waiting
                .and_then(|(generation, started)| {
                    (now.saturating_sub(started) >= TEAMS_TIMEOUT_MS).then_some(generation)
                })
        });
        if let Some(generation) = timed_out {
            return self.fallback_presence_to_graph(generation);
        }
        let retry_due = self
            .live
            .as_mut()
            .is_some_and(|live| live.presence.take_retry_due(now));
        if retry_due {
            return self.prepare_presence();
        }
        if let Some(live) = &mut self.live {
            live.presence
                .entries
                .retain(|entry| now.saturating_sub(entry.fetched) < FRESH_MS);
        }
        self.arm_presence_timer()?;
        self.presence_names()?;
        self.invalidate()
    }
}

#[cfg(test)]
mod tests {
    use super::{FRESH_MS, State};
    use alloc::string::String;
    use alloc::vec;
    use companion::presence::Presence;

    #[test]
    fn presence_cache_reuses_known_and_unavailable_states_until_expiry() {
        let mut state = State::default();
        let first = String::from("first@contoso.example");
        let missing = String::from("external@contoso.example");
        state.remember(
            vec![first.clone(), missing.clone()],
            &[(first.clone(), Presence::Busy)],
            100,
        );
        assert_eq!(
            state.cached(&first, 101).unwrap().state,
            Some(Presence::Busy)
        );
        assert_eq!(state.cached(&missing, 101).unwrap().state, None);
        state.select(vec![missing]);
        state.select(vec![first.clone()]);
        assert_eq!(
            state.cached(&first, 100 + FRESH_MS - 1).unwrap().state,
            Some(Presence::Busy)
        );
        assert!(state.cached(&first, 100 + FRESH_MS).is_none());
    }

    #[test]
    fn selection_account_reset_and_drop_invalidate_in_flight_work() {
        let mut state = State::default();
        state.select(vec![String::from("first@contoso.example")]);
        let gate = state.gate.clone();
        let first = state.generation;
        state.pending = Some((first, state.selection.clone()));
        state.select(vec![String::from("second@contoso.example")]);
        assert!(!gate.is_current(first));
        assert!(
            state.pending.is_some(),
            "the cancelled worker must drain first"
        );
        state.remember(state.selection.clone(), &[], 100);
        let second = state.generation;
        state.clear();
        assert!(!gate.is_current(second));
        assert!(state.pending.is_none());
        assert!(state.entries.is_empty());
        let current = state.generation;
        drop(state);
        assert!(!gate.is_current(current));
    }

    #[test]
    fn graph_fallback_invalidates_pending_teams_result() {
        let mut state = State::default();
        let generation = 1;
        state.generation = generation;
        state.gate.advance(generation);
        let gate = state.gate.clone();
        state.pending = Some((generation, vec![String::from("person@contoso.example")]));
        state.teams_waiting = Some((generation, 100));

        assert!(state.begin_graph_fallback(generation));
        assert!(!gate.is_current(generation));
        assert!(state.pending.is_none());
        assert!(state.teams_waiting.is_none());
        assert!(state.graph_only_next);
        assert!(!state.begin_graph_fallback(generation));
    }

    #[test]
    fn presence_worker_start_keeps_success_pending_and_recovers_failure() {
        let mut state = State::default();
        state.pending = Some((1, vec![String::from("person@contoso.example")]));
        state.graph_only_next = true;
        assert!(state.worker_started(true, 100));
        assert!(state.pending.is_some());
        assert!(!state.graph_only_next);

        assert!(!state.worker_started(false, 200));
        assert!(state.pending.is_none());
        assert_eq!(state.retry_at, 200 + FRESH_MS);
    }

    #[test]
    fn presence_retry_deadline_is_armed_and_consumed_when_due() {
        let mut state = State::default();
        assert!(!state.worker_started(false, 100));
        assert_eq!(state.retry_deadline(100), Some(100 + FRESH_MS));
        assert!(!state.take_retry_due(100 + FRESH_MS - 1));
        assert!(state.take_retry_due(100 + FRESH_MS));
        assert_eq!(state.retry_at, 0);
        assert_eq!(state.retry_deadline(100 + FRESH_MS), None);
    }

    #[test]
    fn presence_cache_is_bounded_across_different_meetings() {
        let mut state = State::default();
        for index in 0..60 {
            state.remember(
                vec![alloc::format!("person{index}@contoso.example")],
                &[],
                index,
            );
        }
        assert_eq!(state.entries.len(), companion::presence::MAX_IDS);
        assert!(state.cached("person0@contoso.example", 60).is_none());
        assert!(state.cached("person59@contoso.example", 60).is_some());
    }
}
