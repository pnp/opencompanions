//! People favorites persistence, Undo and reordering.

use super::{
    Drill, Error, FAVORITES_UNAVAILABLE, FULL_HELP, GetFocus, HWND, KillTimer, NOT_SAVED,
    NOT_STORED, PeopleUi, Person, Refused, SetFocus, SetTimer, StoreFile, String,
    UNDO_MILLISECONDS, UNDO_TIMER, VK_UP, Vec, Which, cache, encode_saved,
};

impl PeopleUi {
    /// Adds or removes `id` (Undo for 5 seconds after a removal).
    pub(super) fn toggle_favorite(&mut self, id: &str) -> Result<(), Error> {
        if !self.may_act()? {
            return Ok(());
        }
        if self
            .live
            .as_ref()
            .is_some_and(|live| live.directory.is_some() && !live.favorites_ready)
        {
            return self.say(FAVORITES_UNAVAILABLE);
        }
        let Some(person) = self.person(id).cloned() else {
            return Ok(());
        };
        let (id, name) = (person.id.clone(), String::from(person.display_name()));
        let at_home = self.drill == Drill::None && !self.searching_mode();
        if let Some(removed) = self.favorites.remove(&id) {
            self.removed = Some((removed, person));
            // SAFETY: The parent is this thread's live window; no callback,
            // so the timer posts WM_TIMER, which the module claims.
            unsafe { SetTimer(self.parent, UNDO_TIMER, UNDO_MILLISECONDS, None) };
            let failed = self.save_failure();
            self.rebuild()?;
            if at_home {
                self.focus_person(Which::Top, &id);
            }
            return self.say(&companion::text::concat(&[
                "Removed ",
                &name,
                " from favorites. Undo is available for 5 seconds",
                failed,
            ]));
        }
        match self.favorites.add(&id) {
            Ok(()) => {
                let saved = self.save_favorites();
                self.rebuild()?;
                if at_home {
                    self.focus_person(Which::Favorites, &id);
                }
                self.say(&companion::text::concat(&[
                    "Added ",
                    &name,
                    " to favorites",
                    saved,
                ]))
            }
            Err(Refused::Full) => self.say(FULL_HELP),
            Err(Refused::Duplicate | Refused::Invalid) => Ok(()),
        }
    }

    pub(super) fn undo(&mut self) -> Result<(), Error> {
        if !self.may_act()? {
            return Ok(());
        }
        if self
            .live
            .as_ref()
            .is_some_and(|live| live.directory.is_some() && !live.favorites_ready)
        {
            return self.say(FAVORITES_UNAVAILABLE);
        }
        self.stop_undo();
        let Some((removed, person)) = self.removed.take() else {
            return Ok(());
        };
        let id = removed.id.clone();
        let name = String::from(person.display_name());
        if !self.favorites.undo(removed) {
            return self.say("Couldn't restore the favorite");
        }
        if self.person(&id).is_none() {
            self.saved.push(person);
        }
        let failed = self.save_failure();
        self.rebuild()?;
        if self.drill == Drill::None && !self.searching_mode() {
            self.focus_person(Which::Favorites, &id);
        }
        self.say(&companion::text::concat(&[
            "Restored ",
            &name,
            " to favorites",
            failed,
        ]))
    }

    /// Captures the favorites' fields and, in live mode, writes them to
    /// `favorites.bin` for the confirmed account. Returns the status suffix:
    /// empty when saved. Fixture mode never saves.
    pub(super) fn save_favorites(&mut self) -> &'static str {
        if self
            .live
            .as_ref()
            .is_some_and(|live| live.directory.is_some() && !live.favorites_ready)
        {
            return NOT_STORED;
        }
        let captured: Vec<Person> = self
            .favorites
            .ids()
            .iter()
            .filter_map(|id| self.person(id))
            .cloned()
            .collect();
        self.saved = captured;
        let Some(live) = &self.live else {
            return NOT_SAVED;
        };
        let bytes = encode_saved(&self.favorites, &self.saved);
        let stored = live.directory.as_deref().is_some_and(|directory| {
            cache::store_owned(directory, &live.object, StoreFile::Favorites, &bytes)
                .unwrap_or(false)
        });
        if stored { "" } else { NOT_STORED }
    }

    /// Saves the favorites; the status suffix only when a live store write
    /// failed (the change then lasts only this session). Sample data says
    /// "not saved" where favorites are added.
    pub(super) fn save_failure(&mut self) -> &'static str {
        match self.save_favorites() {
            NOT_STORED => NOT_STORED,
            _ => "",
        }
    }

    pub(super) fn stop_undo(&self) {
        // SAFETY: Kills this window's own timer; harmless if not running.
        unsafe { KillTimer(self.parent, UNDO_TIMER) };
    }

    /// The Undo offer ran out.
    pub(super) fn expire_undo(&mut self) -> Result<(), Error> {
        self.stop_undo();
        self.removed = None;
        // SAFETY: Reads this thread's focus window.
        if unsafe { GetFocus() } == self.undo.0 {
            // SAFETY: The search control is live on this thread.
            unsafe { SetFocus(self.search.0) };
        }
        self.notice = None;
        self.show_status()?;
        self.refresh_view()
    }

    /// Alt+Up/Alt+Down on a favorite moves it and keeps it focused.
    pub(super) fn reorder(&mut self, key: usize, view: HWND) -> Result<(), Error> {
        if view != self.lists[Which::Favorites as usize].view() || self.searching_mode() {
            return Ok(());
        }
        let Some(id) = self.lists[Which::Favorites as usize]
            .focused()
            .map(|row| row.id.clone())
        else {
            return Ok(());
        };
        if !self.may_act()? {
            return Ok(());
        }
        let up = key == usize::from(VK_UP);
        let Some(position) = self.favorites.move_by(&id, up) else {
            return Ok(());
        };
        let failed = self.save_failure();
        self.rebuild()?;
        self.focus_person(Which::Favorites, &id);
        let name = self
            .person(&id)
            .map(|person| String::from(person.display_name()))
            .unwrap_or_default();
        let mut text = companion::text::concat(&["Moved ", &name, " to position "]);
        companion::text::push_decimal(&mut text, position + 1, 1);
        text.push_str(" of ");
        companion::text::push_decimal(&mut text, self.favorites.ids().len(), 1);
        text.push_str(failed);
        self.say(&text)
    }
}
