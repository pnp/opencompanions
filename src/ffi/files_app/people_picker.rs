use super::{
    CHIP_HEIGHT, CHIP_TOP, CLEAR_SLOT, Cause, Chip, Error, FILES_MESSAGE, FIND_SLOT, FilesUi,
    KillTimer, LVN_KEYDOWN, MARGIN, MORE_WIDTH, NMLVKEYDOWN, Notice, PEOPLE_NOUN, PICKER_TIMER,
    Picker, Rect, SEARCH_PAUSE_MS, SLOTS, SUGGESTED, SetFocus, SetTimer, Slot, String, Suggested,
    VK_DOWN, VK_END, VK_NEXT, Vec, activity_label, failure_state, files, files_net,
    my_activity_label, person_slot, point, redraw_all, set_text, text_estimate, worker,
};

impl FilesUi {
    /// Opens the person search (decisions log 2026-11-10): the search field
    /// searches people (the file search text is kept for later), Back and
    /// Esc return, and the people list takes the file list's place.
    pub(super) fn open_picker(&mut self) -> Result<(), Error> {
        if self.picker.is_some() || self.details.is_some() {
            return Ok(());
        }
        self.picker_generation = self.picker_generation.wrapping_add(1);
        self.picker = Some(Picker {
            saved: self.query.text.clone(),
            generation: self.picker_generation,
            ..Picker::default()
        });
        set_text(self.search_label.0, "Search people")?;
        self.set_field("", windows_sys::w!("Type a person's name"))?;
        self.set_picker_rows(true)?;
        self.position()?;
        // SAFETY: The search control is live on this thread.
        unsafe { SetFocus(self.search.0) };
        self.show_status()?;
        Ok(redraw_all(self.parent, false)?)
    }

    /// Closes the person search, restoring the file search text, and
    /// selects the chosen person like a suggested chip.
    pub(super) fn close_picker(
        &mut self,
        chosen: Option<companion::people::Person>,
    ) -> Result<(), Error> {
        let Some(picker) = self.picker.take() else {
            return Ok(());
        };
        // SAFETY: Kills this window's own timer; harmless if not running.
        unsafe { KillTimer(self.parent, PICKER_TIMER) };
        set_text(self.search_label.0, "Search files")?;
        self.set_field(
            &picker.saved,
            windows_sys::w!("Type a file name or words in content"),
        )?;
        self.query.text = picker.saved;
        self.picker_list
            .set_rows(Vec::new(), Vec::new(), "", &self.locale)?;
        if let Some(person) = chosen {
            let index = self.adopt(&person);
            self.set_person(Some(index))?;
            if let Some(chip) = self.chips.get(person_slot(index)) {
                // SAFETY: The chip is a live child of this thread.
                unsafe { SetFocus(chip.0) };
            }
            return Ok(());
        }
        self.position()?;
        self.show_status()?;
        // SAFETY: The search control is live on this thread.
        unsafe { SetFocus(self.search.0) };
        Ok(redraw_all(self.parent, false)?)
    }

    /// The person index for a chosen person: the suggestion with the same
    /// stable ID or address, updated to the chosen record (its address and
    /// name may be newer), else the chosen-person chip (replacing an
    /// earlier choice).
    fn adopt(&mut self, person: &companion::people::Person) -> usize {
        let address = person.email.to_ascii_lowercase();
        let mut chip = Suggested::new(&self.locale, person, None);
        let suggested = self
            .people
            .iter_mut()
            .take(SUGGESTED)
            .enumerate()
            .find(|(_, known)| {
                known.id == person.id || (!address.is_empty() && known.address == address)
            });
        if let Some((index, known)) = suggested {
            // The stored photo is the same person's only by stable ID.
            if known.id == chip.id {
                chip.photo = known.photo.take();
            }
            *known = chip;
            return index;
        }
        self.people.truncate(SUGGESTED);
        self.people.push(chip);
        self.people.len() - 1
    }

    /// The person search's rows: People's stored people matching every
    /// word, in the stored order, then the server tier for the current
    /// text appended in Graph's order (AGENTS.md 5.8). A server row is
    /// dropped only when the same person is visible in the local tier, so
    /// no hit is lost. Live mode offers only people with a plain address
    /// (the filter's query needs one); fixture mode matches its samples by
    /// name. `reset` drops the selection (a text change, AGENTS.md 5.9 (9)).
    pub(super) fn set_picker_rows(&mut self, reset: bool) -> Result<(), Error> {
        use companion::list::Text;
        let Some(picker) = &self.picker else {
            return Ok(());
        };
        let live = self.live.is_some();
        let usable =
            |person: &&companion::people::Person| !live || files::kql_address(&person.email);
        let words: Vec<&str> = picker.text.split_whitespace().collect();
        // The same word match as the lists' filter (`list::Row`), so the
        // rows passed here are exactly the visible local tier.
        let matches = |text: &str, word: &str| Text::contains(&self.locale, text, word);
        let local: Vec<companion::list::Row> = self
            .known
            .iter()
            .filter(usable)
            .map(|person| person.row(&self.locale))
            .filter(|row| {
                words
                    .iter()
                    .all(|word| matches(&row.primary, word) || matches(&row.secondary, word))
            })
            .collect();
        let server: Vec<companion::list::Row> =
            if picker.server_generation == Some(picker.generation) {
                picker
                    .server
                    .iter()
                    .filter(usable)
                    .map(|person| person.row(&self.locale))
                    .filter(|row| local.iter().all(|shown| shown.id != row.id))
                    .collect()
            } else {
                Vec::new()
            };
        let text = picker.text.clone();
        self.picker_list
            .set_rows(local, server, &text, &self.locale)?;
        if reset {
            self.picker_list.set_filter(&text, &self.locale)?;
        }
        Ok(())
    }

    /// The person search's text changed: filter the local tier now, and
    /// search the server after a pause in typing (live mode).
    pub(super) fn picker_changed(&mut self) -> Result<(), Error> {
        self.retries.clear(2);
        let Some(picker) = &mut self.picker else {
            return Ok(());
        };
        self.picker_generation = self.picker_generation.wrapping_add(1);
        picker.generation = self.picker_generation;
        picker.server = Vec::new();
        picker.server_generation = None;
        picker.searching = false;
        picker.notice = None;
        // SAFETY: Kills this window's own timer; harmless if not running.
        unsafe { KillTimer(self.parent, PICKER_TIMER) };
        self.schedule_people_search();
        self.set_picker_rows(true)?;
        self.show_status()?;
        self.position()?;
        Ok(redraw_all(self.parent, false)?)
    }

    pub(super) fn schedule_people_search(&self) {
        if self.confirmed()
            && self
                .picker
                .as_ref()
                .is_some_and(|picker| !picker.searching && !picker.text.trim().is_empty())
        {
            // SAFETY: The parent is this thread's live window; no callback,
            // so the timer posts WM_TIMER, which the module claims.
            unsafe { SetTimer(self.parent, PICKER_TIMER, SEARCH_PAUSE_MS, None) };
        }
    }

    /// Starts Search `person` for the person search's current text; an
    /// older answer that arrives later is dropped.
    pub(super) fn start_people_search(&mut self) -> Result<(), Error> {
        // SAFETY: Kills this window's own timer; harmless if not running.
        unsafe { KillTimer(self.parent, PICKER_TIMER) };
        if !super::super::app::visible(self.parent) {
            return Ok(());
        }
        let tag = self.account as usize;
        let (Some(live), Some(picker)) = (&self.live, &mut self.picker) else {
            return Ok(());
        };
        if !live.confirmed {
            return Ok(());
        }
        let query = String::from(picker.text.trim());
        if query.is_empty() || picker.searching {
            return Ok(());
        }
        let (directory, generation) = (live.directory.clone(), picker.generation);
        let window = self.parent as usize;
        let started = worker::start(self.parent, FILES_MESSAGE, tag, move || {
            files_net::people(directory.as_deref(), generation, &query, window)
        });
        picker.searching = started;
        if started {
            self.hold_progress();
        } else {
            picker.notice = Some(String::from("Couldn't search all people"));
        }
        self.show_status()?;
        Ok(redraw_all(self.parent, false)?)
    }

    /// A person search's answer, for the generation it was started for.
    pub(super) fn deliver_people(
        &mut self,
        generation: u32,
        result: Result<Vec<companion::people::Person>, Cause>,
    ) -> Result<(), Error> {
        let Some(picker) = &mut self.picker else {
            return Ok(());
        };
        if generation != picker.generation {
            return Ok(());
        }
        if let Err(cause) = &result {
            self.retries
                .record(self.parent, 2, generation as usize, *cause)
                .map_err(|()| Error::RetryTimer)?;
        } else {
            self.retries.clear(2);
        }
        picker.searching = false;
        match result {
            Ok(people) => {
                picker.server = people;
                picker.server_generation = Some(generation);
                picker.notice = None;
            }
            Err(cause) => {
                let mut text = String::from("Couldn't search all people: ");
                text.push_str(&failure_state(cause, true).text(PEOPLE_NOUN));
                picker.notice = Some(text);
            }
        }
        self.set_picker_rows(false)?;
        self.show_status()?;
        Ok(redraw_all(self.parent, false)?)
    }

    /// The people list's notifications: a row is chosen with Enter, Space
    /// or a click; Up from the first row returns to the search field.
    fn picker_notice(&mut self, notice: Notice) -> Result<(), Error> {
        match notice {
            Notice::Activate(position) => self.choose(position),
            Notice::ToSearch => {
                // SAFETY: The search control is live on this thread.
                unsafe { SetFocus(self.search.0) };
                Ok(redraw_all(self.parent, false)?)
            }
            Notice::Changed => Ok(redraw_all(self.parent, false)?),
            Notice::None | Notice::Quick(..) => Ok(()),
        }
    }

    /// A click on the canvas (the list proxies are click-through): the
    /// shown list's row; a hidden list ignores it.
    pub(super) fn click(&mut self, lparam: isize) -> Result<(), Error> {
        if self.picker_list.release() | self.feed.release() {
            redraw_all(self.parent, false)?;
        }
        let (x, y) = point(lparam);
        let picked = self.picker_list.click_at(x, y);
        if picked != Notice::None {
            return self.picker_notice(picked);
        }
        let notice = self.feed.click_at(x, y);
        self.notice_from(notice)
    }

    /// A list view notification for either list; each list ignores the
    /// other's.
    ///
    /// # Safety
    ///
    /// `header` is `WM_NOTIFY`'s `lparam`, valid for the duration of the
    /// call.
    pub(super) unsafe fn notify(
        &mut self,
        header: *const windows_sys::Win32::UI::Controls::NMHDR,
    ) -> Result<(), Error> {
        // SAFETY: Guaranteed by the caller.
        let picked = unsafe { self.picker_list.notify(header) };
        if picked != Notice::None {
            return self.picker_notice(picked);
        }
        // SAFETY: Guaranteed by the caller.
        let notice = unsafe { self.feed.notify(header) };
        self.notice_from(notice)?;
        // A Down/Page Down/End key at the last row can request or retry a
        // page even when the native list cannot move focus any further.
        // SAFETY: `header` is valid for this notification, and LVN_KEYDOWN
        // carries an NMLVKEYDOWN.
        let header_ref = unsafe { &*header };
        if header_ref.hwndFrom == self.feed.view() && header_ref.code == LVN_KEYDOWN {
            let key = unsafe { (*header.cast::<NMLVKEYDOWN>()).wVKey };
            if matches!(key, VK_DOWN | VK_NEXT | VK_END)
                && self
                    .focused_position()
                    .is_some_and(|position| Some(position) == self.feed.list().len().checked_sub(1))
            {
                self.load_more()?;
            }
        }
        Ok(())
    }

    /// Chooses the person in row `position` of the people list: a
    /// local-tier row's stored person, a server-tier row's Graph record (a
    /// server row shows while a hidden stored person has its ID).
    pub(super) fn choose(&mut self, position: usize) -> Result<(), Error> {
        let list = self.picker_list.list();
        let Some(id) = list.row(position).map(|row| row.id.as_str()) else {
            return Ok(());
        };
        let people = if list.from_server(position) {
            self.picker
                .as_ref()
                .map_or(&[][..], |picker| &picker.server)
        } else {
            &self.known
        };
        let person = people.iter().find(|person| person.id == id).cloned();
        if person.is_none() {
            return Ok(());
        }
        self.close_picker(person)
    }

    /// Chip bounds in view, left to right, and the chips behind "+N"
    /// (indices into [`SLOTS`]). "+N" follows the chips in view when any
    /// are hidden; "Clear filters" is kept in view last while a filter is
    /// selected.
    pub(super) fn chip_layout(&self, right: i32) -> (Vec<(usize, Rect)>, Vec<usize>) {
        let mut order: Vec<usize> = Vec::new();
        if let Some(person) = self.query.person {
            order.push(person_slot(person));
            order.extend([4, 5, 6, 1]);
        } else {
            order.extend([0, 1, FIND_SLOT]);
            order.extend((0..self.people.len().min(SUGGESTED)).map(person_slot));
        }
        let clear = self.filtered();
        let reserve = if clear {
            self.chip_width(Slot::Clear) + 8
        } else {
            0
        };
        let (mut shown, mut hidden) = (Vec::new(), Vec::new());
        let mut left = MARGIN;
        for (position, &slot) in order.iter().enumerate() {
            let width = self.chip_width(SLOTS[slot]);
            let room = if position + 1 == order.len() {
                right - reserve
            } else {
                right - reserve - MORE_WIDTH - 8
            };
            if hidden.is_empty() && left + width <= room {
                shown.push((slot, [left, CHIP_TOP, left + width, CHIP_TOP + CHIP_HEIGHT]));
                left += width + 8;
            } else {
                hidden.push(slot);
            }
        }
        if !hidden.is_empty() {
            shown.push((
                7,
                [left, CHIP_TOP, left + MORE_WIDTH, CHIP_TOP + CHIP_HEIGHT],
            ));
            left += MORE_WIDTH + 8;
        }
        if clear {
            let width = self.chip_width(Slot::Clear);
            shown.push((
                CLEAR_SLOT,
                [left, CHIP_TOP, left + width, CHIP_TOP + CHIP_HEIGHT],
            ));
        }
        (shown, hidden)
    }

    /// The text a chip shows.
    pub(super) fn chip_label(&self, slot: Slot) -> String {
        match slot {
            Slot::Me => String::from(match (self.query.person, self.query.activity) {
                (None, Some(activity)) => my_activity_label(activity),
                _ => "Me",
            }),
            Slot::Type => String::from(self.query.kind.map_or("Type", Chip::label)),
            Slot::Person(index) => self
                .people
                .get(index)
                .map(|person| person.name.clone())
                .unwrap_or_default(),
            Slot::Activity(activity) => String::from(activity_label(activity)),
            Slot::Find | Slot::Clear => String::new(),
            Slot::More => {
                let mut text = String::from("+");
                let count = self.chip_layout(self.right()).1.len();
                companion::text::push_decimal(&mut text, count, 1);
                text
            }
        }
    }

    fn chip_width(&self, slot: Slot) -> i32 {
        let text = text_estimate(&self.chip_label(slot));
        match slot {
            // Picture 24, the label and the chevron.
            Slot::Me => 4 + 24 + 8 + text + 6 + 16 + 12,
            // Icon 16, the label and the chevron.
            Slot::Type => 12 + 16 + 6 + text + 6 + 16 + 12,
            Slot::Person(index) => {
                let dismiss = if self.query.person == Some(index) {
                    22
                } else {
                    0
                };
                4 + 24 + 8 + text.min(150) + dismiss + 14
            }
            Slot::Activity(_) => 14 + text + 14,
            // Round icon chips, as tall as the others.
            Slot::Find | Slot::Clear => CHIP_HEIGHT,
            Slot::More => MORE_WIDTH,
        }
    }

    /// Whether a chip shows as selected (brand fill).
    pub(super) fn chip_selected(&self, slot: Slot) -> bool {
        match slot {
            Slot::Me => self.query.person.is_none() && self.query.activity.is_some(),
            Slot::Type => self.query.kind.is_some(),
            Slot::Person(index) => self.query.person == Some(index),
            Slot::Activity(activity) => {
                self.query.person.is_some() && self.query.activity == Some(activity)
            }
            Slot::Find | Slot::Clear | Slot::More => false,
        }
    }

    pub(super) fn right(&self) -> i32 {
        self.dips().map_or(530, |(width, _)| width - MARGIN)
    }

    /// Accessible chip names carry the selected state and value.
    pub(super) fn name_chips(&self) -> Result<(), Error> {
        for (index, chip) in self.chips.iter().enumerate() {
            set_text(chip.0, &self.chip_name(SLOTS[index]))?;
        }
        Ok(())
    }

    fn chip_name(&self, slot: Slot) -> String {
        let selected = self.chip_selected(slot);
        let mut name = match slot {
            Slot::Me => {
                let mut name = String::from("My activity filter: ");
                name.push_str(match (self.query.person, self.query.activity) {
                    (None, Some(activity)) => my_activity_label(activity),
                    _ => "any",
                });
                name
            }
            Slot::Type => {
                let mut name = String::from("Type filter: ");
                name.push_str(self.query.kind.map_or("any type", Chip::label));
                name
            }
            Slot::Person(_) => {
                let mut name = self.chip_label(slot);
                name.push_str(if selected {
                    " filter, selected, press to remove"
                } else {
                    " filter"
                });
                return name;
            }
            Slot::Activity(activity) => {
                let mut name = String::from(activity_label(activity));
                name.push_str(" filter");
                name
            }
            Slot::Find => return String::from("Search for a person to filter by"),
            Slot::Clear => return String::from("Clear all filters"),
            Slot::More => {
                let mut name = self.chip_label(slot);
                name.push_str(" more filters");
                return name;
            }
        };
        // Every filter chip says when it is selected (AGENTS.md 5.9 (13)).
        if selected {
            name.push_str(", selected");
        }
        name
    }
}
