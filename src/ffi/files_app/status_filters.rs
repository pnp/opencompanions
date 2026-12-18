use super::{
    ACTIVITIES, Activity, Cause, Check, Chip, EM_SETCUEBANNER, EM_SETSEL, Error, FILES_MESSAGE,
    FilesUi, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, HWND, NOUN, POINT, Popup,
    PopupKind, RECT, SLOTS, SendMessageW, SetFocus, Slot, State, String, TYPES, Vec,
    activity_index, activity_label, chrome, count_text, files_net, my_activity_label,
    picker_status, redraw_all, search, set_text, time, worker,
};

impl FilesUi {
    pub(super) fn status_text(&self) -> String {
        if self.smart_route() {
            return self.smart_status();
        }
        let text = self.status_text_without_cache_warning();
        if self.live.as_ref().is_some_and(|live| live.cache_unsaved) {
            if text.is_empty() {
                String::from("Couldn't save the file cache")
            } else {
                companion::text::concat(&["Couldn't save the file cache \u{b7} ", &text])
            }
        } else {
            text
        }
    }

    fn status_text_without_cache_warning(&self) -> String {
        if self.file_search_pending() {
            if let Some(notice) = &self.notice {
                if notice != "Searching all files..." {
                    return companion::text::concat(&[notice, " \u{b7} Searching all files..."]);
                }
            }
            return String::from("Searching all files...");
        }
        if self.in_progress() && !self.progress_due {
            return String::new();
        }
        if let Some(picker) = &self.picker {
            return picker_status(picker, self.picker_list.list().len());
        }
        if let Some(notice) = &self.notice {
            return notice.clone();
        }
        if self.live.as_ref().is_some_and(|live| live.unconfirmed) {
            let text = String::from(if self.files.is_empty() {
                "Couldn't confirm your account \u{b7} Reopen to try again"
            } else {
                "Couldn't confirm your account \u{b7} showing earlier data without actions"
            });
            let updated = self
                .live
                .as_ref()
                .and_then(|live| live.refreshed)
                .and_then(time::to_local)
                .and_then(|value| time::fetched(value).ok());
            return self.state.with_fetch(
                text,
                updated.as_deref(),
                self.live.as_ref().is_some_and(|live| live.cached),
            );
        }
        if self.feed.list().is_empty()
            && self.empty_matches()
            && self.notice.is_none()
            && !matches!(self.state, State::Sample { .. })
            && (!self.query.text.trim().is_empty()
                || self.query.kind.is_some()
                || self.query.activity.is_some()
                || self.query.person.is_some())
        {
            return String::from("No files match");
        }
        let updated = self
            .live
            .as_ref()
            .and_then(|live| live.refreshed)
            .and_then(time::to_local)
            .and_then(|value| time::fetched(value).ok());
        let mut text = self.state.with_fetch(
            self.state.text(NOUN),
            updated.as_deref(),
            self.live.as_ref().is_some_and(|live| live.cached),
        );
        // Rows kept through a shared wait have no actions until Graph
        // answers; nothing failed, so the line says only that.
        if matches!(self.state, State::Busy { .. }) && self.live.is_some() && !self.files.is_empty()
        {
            text = Check::Waiting.line(&text);
        }
        if self.query.activity.is_some() && self.query.person.is_none() && self.live.is_none() {
            text.push_str(" \u{b7} My activity filters need sign-in");
        }
        text
    }

    pub(super) fn file_search_pending(&self) -> bool {
        if self.smart_route() {
            return false;
        }
        self.picker.is_none()
            && ((self.search_deadline.is_some() && super::super::app::visible(self.parent))
                || (self.searching && self.search_offset == 0))
    }

    /// What the status control says to screen readers: the status line,
    /// led by the shown list's result count when the line does not give it
    /// (AGENTS.md 5.9 (13): the count is announced in every state).
    fn spoken_status(&self) -> String {
        let text = self.status_text();
        if self.smart_route() {
            let counted = self.smart.submitted && !self.smart.busy && self.smart.message.is_none();
            return if counted {
                text
            } else {
                companion::text::concat(&[
                    &count_text(self.feed.list().len(), NOUN),
                    " \u{b7} ",
                    &text,
                ])
            };
        }
        let counted = self.picker.is_some()
            || text == "No files match"
            || (self.notice.is_none()
                && !self.file_search_pending()
                && !self.live.as_ref().is_some_and(|live| live.unconfirmed)
                && matches!(
                    self.state,
                    State::Sample { .. } | State::Ready { .. } | State::Empty | State::Loading
                ));
        if counted || text.is_empty() || self.details.is_some() {
            return text;
        }
        let mut spoken = count_text(self.feed.list().len(), NOUN);
        spoken.push_str(" \u{b7} ");
        spoken.push_str(&text);
        spoken
    }

    /// Updates the status label; screen readers read it as the list's
    /// result count and outcome.
    pub(super) fn show_status(&self) -> Result<(), Error> {
        set_text(self.status_control.0, &self.spoken_status())?;
        chrome::announce(self.status_control.0);
        Ok(())
    }

    pub(super) fn search_changed(&mut self) -> Result<(), Error> {
        if self.picker.is_none() {
            self.smart.restore_pending = false;
        }
        // SAFETY: The search control is live and owned by this UI thread.
        let length = unsafe { GetWindowTextLengthW(self.search.0) };
        let length = usize::try_from(length).map_err(|_| Error::Window)?;
        if length > companion::files_smart::MAX_QUERY_BYTES {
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
        let text = super::super::utf::utf8(&buffer, false).unwrap_or_default();
        if let Some(picker) = &mut self.picker {
            picker.text = text;
            return self.picker_changed();
        }
        self.query.text = text;
        self.apply_query()
    }

    /// Enter in the search field (AGENTS.md 5.9 (12)): local filtering is
    /// synchronous, so the shown list is always current for the exact query
    /// and filters; activate its first row. With an account, a list that is
    /// not current would start the server search instead.
    pub(super) fn enter(&mut self) -> Result<(), Error> {
        if self.smart_route() {
            return self.smart_submit();
        }
        if let Some(picker) = &self.picker {
            let current = self.live.is_none()
                || picker.text.trim().is_empty()
                || picker.server_generation == Some(picker.generation);
            if !current {
                return self.start_people_search();
            }
            if self.picker_list.list().is_empty() {
                return Ok(());
            }
            return self.choose(0);
        }
        let generation = self.query.generation;
        let searched = self
            .live
            .as_ref()
            .is_none_or(|live| live.server_generation == Some(generation));
        let filtered = !self.query.text.trim().is_empty()
            || self.query.kind.is_some()
            || self.query.activity.is_some()
            || self.query.person.is_some();
        if !searched && filtered {
            return self.start_search();
        }
        if self.feed.list().is_empty() {
            return Ok(());
        }
        self.activate(0, generation)
    }

    /// Asks once for the signed-in user's photo (live mode).
    pub(super) fn ask_photo(&mut self) {
        if !super::super::app::visible(self.parent) {
            return;
        }
        let Some(live) = self.live.as_ref().filter(|live| live.confirmed) else {
            return;
        };
        if self.photo_asked || self.photo_in_flight || !live.confirmed {
            return;
        }
        let directory = live.directory.clone();
        let tag = self.account as usize;
        let window = self.parent as usize;
        if worker::start(self.parent, FILES_MESSAGE, tag, move || {
            files_net::photo(directory.as_deref(), window)
        }) {
            self.photo_asked = true;
            self.photo_in_flight = true;
        }
    }

    pub(super) fn photo_check_on_reopen(&self) -> bool {
        !self.retries.pending(3)
    }

    /// Decodes the user's photo; none, too large or undecodable keeps the
    /// person glyph.
    pub(super) fn apply_photo(
        &mut self,
        result: Result<Option<Vec<u8>>, Cause>,
    ) -> Result<(), Error> {
        if let Ok(Some(bytes)) = result {
            if bytes.len() <= companion::photos::MAX_PHOTO_BYTES {
                self.photo = crate::com::decode(&bytes).ok();
            }
        }
        Ok(redraw_all(self.parent, false)?)
    }

    /// A chip was pressed: "Me" and "Type" open their menus, a person chip
    /// selects or clears that person, an activity chip toggles, "+N" lists
    /// the chips that did not fit.
    pub(super) fn chip(&mut self, index: usize) -> Result<(), Error> {
        let Some(slot) = SLOTS.get(index).copied() else {
            return Ok(());
        };
        let at = self.below(self.chips[index].0);
        match slot {
            Slot::Me => {
                let items = self.me_items();
                self.pick(items, at);
                Ok(())
            }
            Slot::Type => {
                let items = self.type_items();
                self.pick(items, at);
                Ok(())
            }
            Slot::Person(person) => {
                self.set_person((self.query.person != Some(person)).then_some(person))
            }
            Slot::Activity(activity) => {
                self.set_activity((self.query.activity != Some(activity)).then_some(activity))
            }
            Slot::Find => self.open_picker(),
            Slot::Clear => self.clear_filters(),
            Slot::More => {
                let (_, hidden) = self.chip_layout(self.right());
                let mut items: Vec<(u32, String, bool)> = Vec::new();
                for slot in hidden {
                    match SLOTS[slot] {
                        Slot::Me => items.extend(self.me_items()),
                        Slot::Type => items.extend(self.type_items()),
                        Slot::Person(person) => {
                            if let Some(suggested) = self.people.get(person) {
                                let checked = self.checked(self.query.person == Some(person));
                                let id = 30 + u32::try_from(person).unwrap_or(0);
                                items.push((id | checked, suggested.name.clone(), true));
                            }
                        }
                        Slot::Activity(activity) => {
                            let checked = self.checked(self.query.activity == Some(activity));
                            items.push((
                                (40 + activity_index(activity)) | checked,
                                String::from(activity_label(activity)),
                                true,
                            ));
                        }
                        Slot::Find => {
                            items.push((50, String::from("Search for a person..."), true));
                        }
                        Slot::Clear => items.push((51, String::from("Clear all filters"), true)),
                        Slot::More => {}
                    }
                }
                self.pick(items, at);
                Ok(())
            }
        }
    }

    const fn checked(&self, on: bool) -> u32 {
        let _ = self;
        if on { chrome::CHECKED } else { 0 }
    }

    /// The "Me" menu: the user's own activity (IDs 10 to 12).
    fn me_items(&self) -> Vec<(u32, String, bool)> {
        let mine = self.query.person.is_none();
        ACTIVITIES
            .iter()
            .map(|&activity| {
                let checked = self.checked(mine && self.query.activity == Some(activity));
                (
                    (10 + activity_index(activity)) | checked,
                    String::from(my_activity_label(activity)),
                    true,
                )
            })
            .collect()
    }

    /// The "Type" menu (IDs 20 to 23).
    fn type_items(&self) -> Vec<(u32, String, bool)> {
        TYPES
            .iter()
            .enumerate()
            .map(|(index, &kind)| {
                let checked = self.checked(self.query.kind == Some(kind));
                let id = 20 + u32::try_from(index).unwrap_or(0);
                (id | checked, String::from(kind.label()), true)
            })
            .collect()
    }

    /// Shows a chip menu and applies the choice; choosing the checked entry
    /// clears that filter.
    fn pick(&mut self, items: Vec<(u32, String, bool)>, at: POINT) {
        self.popup = Some(Popup {
            kind: PopupKind::Filters(self.account),
            items,
            at,
        });
    }

    pub(super) fn picked(
        &mut self,
        items: &[(u32, String, bool)],
        chosen: u32,
    ) -> Result<(), Error> {
        let on = |id: u32| {
            items
                .iter()
                .any(|(item, _, _)| item & !chrome::CHECKED == id && item & chrome::CHECKED != 0)
        };
        match chosen {
            10..=12 => {
                let activity = ACTIVITIES[(chosen - 10) as usize];
                if self.query.person.is_some() {
                    self.query.person = None;
                    self.query.activity = None;
                }
                self.set_activity((!on(chosen)).then_some(activity))
            }
            20..=23 => {
                let kind = TYPES[(chosen - 20) as usize];
                self.set_kind((!on(chosen)).then_some(kind))
            }
            30..=32 => {
                let person = (chosen - 30) as usize;
                self.set_person((!on(chosen)).then_some(person))
            }
            40..=42 => {
                let activity = ACTIVITIES[(chosen - 40) as usize];
                self.set_activity((!on(chosen)).then_some(activity))
            }
            50 => self.open_picker(),
            51 => self.clear_filters(),
            _ => Ok(()),
        }
    }

    /// The screen point below a control (where its menu opens).
    fn below(&self, hwnd: HWND) -> POINT {
        let _ = self;
        let mut bounds = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: GetWindowRect writes the live control's screen rectangle.
        unsafe { GetWindowRect(hwnd, &raw mut bounds) };
        POINT {
            x: bounds.left,
            y: bounds.bottom,
        }
    }

    pub(in super::super) fn set_kind(&mut self, kind: Option<Chip>) -> Result<(), Error> {
        self.query.kind = kind;
        self.filters_changed()
    }

    pub(in super::super) fn set_activity(
        &mut self,
        activity: Option<Activity>,
    ) -> Result<(), Error> {
        self.query.activity = activity;
        self.filters_changed()
    }

    /// Selects a person chip (their activity chips replace "Me"), or clears
    /// the person and their activity.
    pub(in super::super) fn set_person(&mut self, person: Option<usize>) -> Result<(), Error> {
        let person = person.filter(|&index| index < self.people.len());
        self.query.person = person;
        self.query.activity = None;
        self.filters_changed()?;
        if person.is_none() {
            // The chip under focus may have gone: focus the search field.
            // SAFETY: The search control is live on this thread.
            unsafe { SetFocus(self.search.0) };
        }
        Ok(())
    }

    /// Any filter selected (type, activity or person).
    pub(super) const fn filtered(&self) -> bool {
        self.query.kind.is_some() || self.query.activity.is_some() || self.query.person.is_some()
    }

    /// "Clear filters": every filter goes, the search text stays, and the
    /// new result count is announced (AGENTS.md 5.9 (13)).
    fn clear_filters(&mut self) -> Result<(), Error> {
        self.query.kind = None;
        self.query.activity = None;
        self.query.person = None;
        self.filters_changed()?;
        // The pressed chip is gone: focus the search field.
        // SAFETY: The search control is live on this thread.
        unsafe { SetFocus(self.search.0) };
        Ok(())
    }

    fn filters_changed(&mut self) -> Result<(), Error> {
        self.name_chips()?;
        self.rebuild()?;
        self.position()?;
        Ok(redraw_all(self.parent, false)?)
    }

    /// The search field's text: the person search's, else the file search's.
    pub(super) fn field_text(&self) -> &str {
        self.picker
            .as_ref()
            .map_or(self.query.text.as_str(), |picker| picker.text.as_str())
    }

    /// Replaces the search field's text and its cue, caret at the end. The
    /// edit's own `EN_CHANGE` arrives while this view is busy and is not
    /// handled, so callers update the model themselves.
    pub(super) fn set_field(&self, text: &str, cue: *const u16) -> Result<(), Error> {
        // The user's own text goes back verbatim (`set_text` is for
        // buttons and labels: it doubles `&`).
        let mut units = Vec::new();
        if !crate::com::wide_into(text, &mut units) {
            units.clear();
        }
        let end = units.len();
        units.push(0);
        // SAFETY: The edit is live on this thread; the text and the cue are
        // NUL-terminated and outlive the calls; the selection is scalar.
        unsafe {
            if windows_sys::Win32::UI::WindowsAndMessaging::SetWindowTextW(
                self.search.0,
                units.as_ptr(),
            ) == 0
            {
                return Err(Error::Window);
            }
            SendMessageW(self.search.0, EM_SETCUEBANNER, 1, cue as isize);
            SendMessageW(
                self.search.0,
                EM_SETSEL,
                end,
                isize::try_from(end).unwrap_or(0),
            );
        }
        Ok(())
    }
}
