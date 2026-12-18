//! People progress, status announcements and view synchronization.

use super::{
    CARD_ACTIONS, CardAction, Drill, Error, FULL_HELP, KillTimer, MEETING_TIMER, PROGRESS_DELAY_MS,
    PROGRESS_TIMER, PeopleUi, SECTIONS, Section, SetTimer, State, String, chrome, redraw_all,
    set_text, time,
};

impl PeopleUi {
    pub(super) fn sync_meeting_timer(&self) -> Result<(), Error> {
        // SAFETY: This UI thread owns the parent window and its timer.
        if self.meeting.is_some() {
            if unsafe { SetTimer(self.parent, MEETING_TIMER, 1000, None) } == 0 {
                return Err(Error::Window);
            }
        } else {
            unsafe { KillTimer(self.parent, MEETING_TIMER) };
        }
        Ok(())
    }

    /// Progress text ("Loading", "Refreshing", "Searching") is held back
    /// until the work has run 50 ms, so a fast answer never flashes an
    /// indicator (docs/ux-spec.md "Loading delay").
    pub(super) fn hold_progress(&mut self) {
        self.progress_due = false;
        // SAFETY: The parent is this thread's live window; no callback, so
        // the timer posts WM_TIMER, which the module claims.
        unsafe { SetTimer(self.parent, PROGRESS_TIMER, PROGRESS_DELAY_MS, None) };
    }

    /// The delay passed: show whatever progress is still running.
    pub(super) fn release_progress(&mut self) -> Result<(), Error> {
        // SAFETY: Kills this window's own timer; harmless if not running.
        unsafe { KillTimer(self.parent, PROGRESS_TIMER) };
        if self.progress_due {
            return Ok(());
        }
        self.progress_due = true;
        self.show_status()
    }

    /// Whether the status line would show progress.
    pub(super) fn in_progress(&self) -> bool {
        self.searching
            || (self.notice.is_none()
                && matches!(
                    self.state,
                    State::Loading | State::CacheUnavailable | State::Refreshing { .. }
                ))
    }

    /// The pending notice, else the limit help while a non-favorite is
    /// focused and Favorites is full, else the list state.
    pub(super) fn status_text(&self) -> String {
        if self.in_progress() && !self.progress_due {
            return String::new();
        }
        if let Some(notice) = &self.notice {
            return notice.clone();
        }
        let blocked = self.focused().is_some_and(|person| {
            self.favorites.is_full()
                && !self.favorites.contains(&person.id)
                && self.favoritable(&person.id)
        });
        if blocked {
            return String::from(FULL_HELP);
        }
        let mut text = self.state_text();
        if let Some(live) = &self.live {
            if !(self.drill == Drill::None
                && self.searching_mode()
                && self.search_found().is_some())
            {
                let updated = live
                    .refreshed
                    .and_then(time::to_local)
                    .and_then(|value| time::fetched(value).ok());
                text = self.state.with_fetch(text, updated.as_deref(), live.cached);
            }
        }
        match self.live.as_ref().and_then(|live| live.check) {
            Some(check) => check.line(&text),
            None => text,
        }
    }

    pub(super) fn show_status(&self) -> Result<(), Error> {
        set_text(self.status_control.0, &self.status_text())?;
        chrome::announce(self.status_control.0);
        Ok(())
    }

    /// A one-off status message; messages carry names, so the text is
    /// neutralized before it is drawn or announced.
    pub(super) fn say(&mut self, text: &str) -> Result<(), Error> {
        self.notice = Some(companion::text::neutralize(text));
        self.show_status()?;
        self.refresh_view()
    }

    /// Names the controls for screen readers and lays the view out.
    pub(super) fn refresh_view(&mut self) -> Result<(), Error> {
        self.start_persona();
        self.start_organization();
        self.persona.current = if matches!(self.drill, Drill::Profile { .. })
            && self.persona.state.section == Section::Organization
        {
            self.card_person().cloned()
        } else {
            None
        };
        self.persona.sync(&self.locale, self.confirmed())?;
        self.request_persona_icons();
        for which in SECTIONS {
            self.lists[which as usize].set_name(&self.heading(which));
        }
        if let Some(meeting) = &self.meeting {
            let mut name = String::from("Invited to this meeting: ");
            name.push_str(&self.banner_text(meeting));
            set_text(self.banner.0, &name)?;
        }
        let (card, best) = match self.card_person() {
            Some(person) => {
                let mut lines = person.details();
                lines.extend(self.card_lines(person).into_iter().map(|(_, line)| line));
                let mut best = String::from("Best match: ");
                best.push_str(&companion::text::join(&lines, ", "));
                (companion::text::join(&lines, ". "), best)
            }
            None => (String::new(), String::new()),
        };
        set_text(self.card_text.0, &card)?;
        set_text(self.best.0, &best)?;
        set_text(self.meeting_title.0, &self.meeting_subject())?;
        let name = self
            .card_person()
            .map(|person| String::from(person.display_name()))
            .unwrap_or_default();
        for (action, child) in CARD_ACTIONS.iter().zip(&self.card_actions) {
            let label = if *action == CardAction::More && !name.is_empty() {
                companion::text::concat(&["More options for ", &name])
            } else {
                String::from(action.label())
            };
            set_text(child.0, &label)?;
        }
        for (index, child) in self.sort.iter().enumerate() {
            let selected = self.alphabetical == (index == 1);
            let label = match (index, selected) {
                (0, true) => "Meeting order, selected",
                (0, false) => "Meeting order",
                (_, true) => "A to Z, selected",
                (_, false) => "A to Z",
            };
            set_text(child.0, label)?;
        }
        set_text(self.status_control.0, &self.status_text())?;
        self.position()?;
        Ok(redraw_all(self.parent, false)?)
    }
}
