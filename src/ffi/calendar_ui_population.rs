use super::{
    AGENDA_NAME, Calendar, CalendarUi, Cause, Date, DateTime, EVENT_ID, Error, Event, GetFocus,
    Kept, ListRow, MAX_AGENDA_CARDS, NMHDR, OTHER_DAYS, Placement, RESULTS_NAME, SEPARATOR,
    SetFocus, String, ToString, Vec, View, WINDOW_DAYS, agenda_time, calendar, calendar_grid, card,
    ptr, push_decimal, same_identity, search, set_text, time,
};

impl CalendarUi {
    #[inline(never)]
    pub(super) fn rebuild(&mut self) -> Result<(), Error> {
        self.populate()?;
        self.position_controls()?;
        self.invalidate()
    }

    /// Rebuilds the cards keeping the selection and focus (`rebuild_kept`)
    /// when the shown data itself did not change.
    pub(super) fn rebuild_keeping(&mut self, into_actions: bool) -> Result<(), Error> {
        let kept = self.keep();
        self.rebuild_kept(kept, into_actions)
    }

    /// The selected event and where keyboard focus is, taken before the
    /// shown data changes.
    pub(super) fn keep(&self) -> Kept {
        // SAFETY: GetFocus reads this thread's focus window without side effects.
        let focus = unsafe { GetFocus() };
        Kept {
            event: self.selected().map(|(_, event)| event.clone()),
            on_card: self.cards.iter().any(|card| card.window.0 == focus),
            on_action: self
                .buttons
                .iter()
                .position(|action| action.window.0 == focus),
            on_back: self.close.0 == focus,
        }
    }

    /// Rebuilds the cards after a refresh, fetched days, a search answer or
    /// enrichment. The selection and keyboard focus stay on the same event
    /// while it is still shown (AGENTS.md 5.9 (9)); otherwise the day's
    /// default selection applies and focus moves to the search box.
    /// `into_actions` moves focus from the event's row into its expanded
    /// card's first action (enrichment brought the actions).
    pub(super) fn rebuild_kept(&mut self, kept: Kept, into_actions: bool) -> Result<(), Error> {
        let Kept {
            event: kept,
            on_card,
            on_action,
            on_back,
        } = kept;
        self.selected_event = None;
        self.populate()?;
        let found = kept.as_ref().and_then(|kept| {
            self.cards
                .iter()
                .map(|card| card.placement.event)
                .find(|index| {
                    self.events()
                        .get(*index)
                        .is_some_and(|event| same_identity(event, kept))
                })
        });
        if found.is_some() {
            self.selected_event = found;
        } else {
            self.expanded = false;
        }
        self.update_action_names()?;
        self.position_controls()?;
        if on_card || on_back || on_action.is_some() {
            let layout = self.layout_dips()?;
            // Actions and "Back" outlive a rebuild; event proxies don't.
            let still = match on_action {
                Some(slot) => self
                    .action_rects(layout)
                    .get(slot)
                    .is_some_and(Option::is_some),
                None => on_back && self.back_rect(self.expanded_rect(layout)).is_some(),
            };
            if !still {
                let action = self
                    .buttons
                    .iter()
                    .find(|action| self.expanded && self.selected_link(action.kind).is_some())
                    .filter(|_| into_actions || !on_card)
                    .map(|action| action.window.0);
                let card = self.selected_card().filter(|_| action.is_none());
                if let Some(card) = card {
                    self.reveal(card)?;
                }
                let target = action
                    .or_else(|| {
                        card.and_then(|index| self.cards.get(index))
                            .map(|card| card.window.0)
                    })
                    .unwrap_or(self.search.0);
                // SAFETY: The target is a live control owned by this UI thread.
                unsafe { SetFocus(target) };
            }
        }
        self.invalidate()
    }

    pub(super) fn populate(&mut self) -> Result<(), Error> {
        self.notice = None;
        // Event proxies are recreated below; forget a hover on a destroyed one.
        if self.cards.iter().any(|card| card.window.0 == self.hover) {
            self.hover = ptr::null_mut();
        }
        self.cards.clear();
        self.chosen_card = None;
        self.hours.clear();
        self.rows.clear();
        self.listed.clear();
        self.server_rows.clear();
        self.local = 0;
        let results = self.showing_results();
        let mut truncated = false;
        // The calendar holding the day (`day_calendar`), borrowed by field
        // so cards can be added while it is read.
        let stored = self.in_window(self.selected_date);
        let covered = stored || self.other_covers(self.selected_date);
        let source = if stored {
            &self.calendar
        } else {
            &self.other_calendar
        };
        if results {
            self.populate_results()?;
        } else if self.view == View::Agenda {
            self.populate_agenda()?;
        } else if let Some(calendar) = source.as_ref().filter(|_| covered) {
            let mut indices = Vec::new();
            for (index, event) in calendar.events.iter().enumerate() {
                if !event.occurs_on(self.selected_date) {
                    continue;
                }
                let subject =
                    search::contains(&event.subject, &self.filter).map_err(|_| Error::Search)?;
                let location = event.location.as_ref().map_or(Ok(false), |location| {
                    search::contains(location, &self.filter).map_err(|_| Error::Search)
                })?;
                if subject || location {
                    indices.push(index);
                }
            }
            // A day shows its first events by start time, as many as fit the
            // grid's column limit; the schedule's name says when more exist.
            truncated = indices.len() > calendar::MAX_EVENTS;
            indices.truncate(calendar::MAX_EVENTS);
            let placements = calendar_grid::arrange(self.selected_date, &calendar.events, &indices)
                .map_err(|_| Error::Window)?;
            for placement in placements {
                let event = calendar.events.get(placement.event).ok_or(Error::Window)?;
                let container = if placement.all_day {
                    self.all_day.0
                } else {
                    self.grid.0
                };
                let id = EVENT_ID + self.cards.len();
                self.cards
                    .push(card(self.parent, container, id, placement, event, None)?);
            }
        }
        self.grid_message = self.grid_note(results);
        let mut grid_name = String::from("Schedule");
        if truncated {
            grid_name.push_str(". First 25 events shown");
        }
        if !self.grid_message.is_empty() {
            grid_name.push_str(". ");
            grid_name.push_str(&self.grid_message);
        }
        set_text(self.grid.0, &grid_name)?;
        // Only a resting day selects its default event; a query starts with
        // no selection (AGENTS.md 5.9 (9)).
        if !self
            .cards
            .iter()
            .any(|card| Some(card.placement.event) == self.selected_event)
        {
            self.selected_event = None;
            if !results && self.filter.is_empty() {
                self.select_default();
            }
        }
        self.update_action_names()?;
        self.name_rows();
        for hour in 0..if self.list_mode() { 0 } else { 24 } {
            let label = time::time(DateTime {
                date: self.selected_date,
                hour,
                minute: 0,
                second: 0,
            })
            .map_err(|_| Error::Clock)?;
            self.hours.push(label);
        }
        let names: Vec<String> = self
            .hours
            .iter()
            .enumerate()
            .map(|(hour, label)| self.hour_name(hour, label))
            .collect();
        self.hour_list.set_names(names.iter().map(String::as_str));
        Ok(())
    }

    /// The day panel's note: no events or results, or fetched days loading.
    pub(super) fn grid_note(&self, results: bool) -> String {
        if self.view == View::Agenda && !results && self.other_note().is_none() {
            String::new()
        } else if results && self.cards.is_empty() {
            "No results".to_string()
        } else if let Some(text) = self.other_note().filter(|_| !results) {
            text.to_string()
        } else if self.day_calendar().is_some() && self.cards.is_empty() && !results {
            let first_page = self
                .day_calendar()
                .is_some_and(|calendar| calendar.first_page_only);
            match (self.filter.is_empty(), first_page) {
                (true, false) => "No events",
                (true, true) => "No events on this page",
                (false, false) => "No matching events",
                (false, true) => "No matching events on this page",
            }
            .to_string()
        } else {
            String::new()
        }
    }

    /// One hour's accessible name: its label and the events during it.
    pub(super) fn hour_name(&self, hour: usize, label: &str) -> String {
        let start = u16::try_from(hour * 60).unwrap_or(u16::MAX);
        let end = start.saturating_add(60);
        let events = self.events();
        let mut name = String::from(label);
        let mut any = false;
        for card in &self.cards {
            let placement = card.placement;
            if placement.all_day || placement.start >= end || placement.end <= start {
                continue;
            }
            if let Some(event) = events.get(placement.event) {
                name.push_str(if any { "; " } else { ". " });
                name.push_str(&event.subject);
                any = true;
            }
        }
        if !any {
            name.push_str(". No events");
        }
        name
    }

    /// Follows a scroll of the hour list or the rows' proxy by assistive
    /// technology, so the grid or the list shows what the Scroll pattern
    /// reports.
    ///
    /// # Safety
    ///
    /// `header` is the `lparam` of a `WM_NOTIFY` being handled synchronously.
    pub(in super::super) unsafe fn notify(&mut self, header: *const NMHDR) -> Result<(), Error> {
        // SAFETY: Guaranteed by the caller; each list ignores the other's
        // notifications.
        let (hours, rows) =
            unsafe { (self.hour_list.notify(header), self.row_list.notify(header)) };
        let origin = if self.list_mode() {
            rows
        } else {
            hours.filter(|_| !self.hours.is_empty())
        };
        match origin {
            Some(origin) if origin != self.scroll => self.scroll_by(origin - self.scroll),
            _ => Ok(()),
        }
    }

    pub(super) fn showing_results(&self) -> bool {
        self.searching() && self.results.is_some()
    }

    /// The events behind the cards: the listed search results or the agenda.
    pub(super) fn events(&self) -> &[Event] {
        if self.showing_results() {
            &self.listed
        } else {
            self.day_calendar().map_or(&[], |calendar| &calendar.events)
        }
    }

    /// The calendar holding the selected date: the store's, or the days
    /// fetched for the month grid.
    pub(super) fn day_calendar(&self) -> Option<&Calendar> {
        if self.in_window(self.selected_date) {
            self.calendar.as_ref()
        } else {
            self.other_calendar
                .as_ref()
                .filter(|_| self.other_covers(self.selected_date))
        }
    }

    /// The day panel's note while fetched days load (after the 50 ms
    /// loading delay) or failed.
    pub(super) fn other_note(&self) -> Option<&'static str> {
        if self.in_window(self.selected_date) || self.day_calendar().is_some() {
            return None;
        }
        if self.other_failure.is_some() {
            Some("Couldn't load this day")
        } else {
            self.other_due.then_some("Loading...")
        }
    }

    /// Whether the fetched days include `date`.
    pub(super) fn other_covers(&self, date: Date) -> bool {
        self.other_first
            .is_some_and(|first| (first.days()..first.days() + OTHER_DAYS).contains(&date.days()))
    }

    /// Applies fetched days if they are still the ones asked for.
    pub(super) fn apply_other(
        &mut self,
        first: Date,
        result: Result<Calendar, Cause>,
    ) -> Result<(), Error> {
        if self.other_first != Some(first) {
            return Ok(());
        }
        let kept = self.keep();
        match result {
            Ok(calendar) => self.other_calendar = Some(calendar),
            Err(cause) => {
                self.set_diagnostic(Some(cause));
                self.other_failure = Some(cause);
            }
        }
        if !self.in_window(self.selected_date) && self.other_covers(self.selected_date) {
            self.rebuild_kept(kept, false)?;
        }
        Ok(())
    }

    /// Names the list modes' scroll proxy and its one item, which spans the
    /// rows ("Agenda. 12 events"); the day grid's hours have their own.
    pub(super) fn name_rows(&mut self) {
        let results = self.showing_results();
        let name = if results { RESULTS_NAME } else { AGENDA_NAME };
        if name != self.row_name {
            self.row_list.set_label(name);
            self.row_name = name;
        }
        let count = self.cards.len();
        let mut item = String::from(name);
        item.push_str(". ");
        push_decimal(&mut item, count, 1);
        item.push_str(if results { " result" } else { " event" });
        if count != 1 {
            item.push('s');
        }
        let shown = self.list_mode();
        self.row_list
            .set_names(shown.then_some(item.as_str()).into_iter());
    }

    /// Lists the search results as rows, each with its date tile: the local
    /// tier (stored and fetched events matching the query, in stored
    /// order), then the server tier in Graph's order. A server result is
    /// dropped only when the local tier lists the same event (5.8, decisions
    /// log 2026-11-10); neither tier is re-sorted.
    pub(super) fn populate_results(&mut self) -> Result<(), Error> {
        let Some(results) = &self.results else {
            return Ok(());
        };
        let mut listed: Vec<Event> = Vec::new();
        let room = MAX_AGENDA_CARDS.saturating_sub(results.events.len());
        for event in [&self.calendar, &self.other_calendar]
            .into_iter()
            .flatten()
            .flat_map(|calendar| calendar.events.iter())
        {
            if listed.len() >= room {
                break;
            }
            if self.matches(event)? && !listed.iter().any(|shown| same_identity(shown, event)) {
                listed.push(event.clone());
            }
        }
        let local = listed.len();
        let mut server_rows = Vec::new();
        for (index, event) in results.events.iter().enumerate() {
            let listed_locally = !event.uid.is_empty()
                && listed
                    .get(..local)
                    .is_some_and(|tier| tier.iter().any(|shown| shown.uid == event.uid));
            if !listed_locally {
                listed.push(event.clone());
                server_rows.push(index);
            }
        }
        for (index, event) in listed.iter().enumerate() {
            let placement = Placement {
                event: index,
                start: 0,
                end: 0,
                column: 0,
                columns: 1,
                all_day: event.all_day,
            };
            let date = time::date(event.start.date).map_err(|_| Error::Clock)?;
            let id = EVENT_ID + self.cards.len();
            self.cards.push(card(
                self.parent,
                self.grid.0,
                id,
                placement,
                event,
                Some(date),
            )?);
            let mut day = String::new();
            push_decimal(&mut day, usize::from(event.start.date.day), 2);
            self.rows.push(ListRow {
                card: Some(self.cards.len() - 1),
                label: time::month_abbreviation(event.start.date).map_err(|_| Error::Clock)?,
                day,
                heading: false,
                top: 0,
                height: 0,
            });
        }
        self.listed = listed;
        self.local = local;
        self.server_rows = server_rows;
        Ok(())
    }

    /// The agenda: from the selected date to the end of the days with
    /// data, each day with events under its heading (the selected day
    /// always, with "No events" when empty), in start order.
    pub(super) fn populate_agenda(&mut self) -> Result<(), Error> {
        let stored = self.in_window(self.selected_date);
        let covered = stored || self.other_covers(self.selected_date);
        let source = if stored {
            &self.calendar
        } else {
            &self.other_calendar
        };
        let Some(calendar) = source.as_ref().filter(|_| covered) else {
            return Ok(());
        };
        let mut date = self.selected_date;
        for _ in 0..WINDOW_DAYS {
            let held = if stored {
                self.in_window(date)
            } else {
                self.other_covers(date)
            };
            if !held {
                break;
            }
            let mut indices = Vec::new();
            for (index, event) in calendar.events.iter().enumerate() {
                if event.occurs_on(date) && self.matches(event)? {
                    indices.push(index);
                }
            }
            // All-day events first, then by start: a stable insertion sort
            // (one day's events are few; the library's sorts cost kilobytes).
            let key = |index: usize| {
                calendar
                    .events
                    .get(index)
                    .map(|event| (!event.all_day, event.utc_start))
            };
            for next in 1..indices.len() {
                let mut at = next;
                while at > 0 && key(indices[at]) < key(indices[at - 1]) {
                    indices.swap(at, at - 1);
                    at -= 1;
                }
            }
            if !indices.is_empty() || date == self.selected_date {
                let label = self.day_heading(date)?;
                self.rows.push(ListRow {
                    card: None,
                    label,
                    day: String::new(),
                    heading: true,
                    top: 0,
                    height: 0,
                });
            }
            if indices.is_empty() && date == self.selected_date {
                self.rows.push(ListRow {
                    card: None,
                    label: if self.filter.is_empty() {
                        "No events"
                    } else {
                        "No matching events"
                    }
                    .to_string(),
                    day: String::new(),
                    heading: false,
                    top: 0,
                    height: 0,
                });
            }
            for index in indices {
                if self.cards.len() >= MAX_AGENDA_CARDS {
                    return Ok(());
                }
                let event = calendar.events.get(index).ok_or(Error::Window)?;
                let placement = Placement {
                    event: index,
                    start: 0,
                    end: 0,
                    column: 0,
                    columns: 1,
                    all_day: event.all_day,
                };
                let id = EVENT_ID + self.cards.len();
                self.cards
                    .push(card(self.parent, self.grid.0, id, placement, event, None)?);
                self.rows.push(ListRow {
                    card: Some(self.cards.len() - 1),
                    label: agenda_time(event, date)?,
                    day: String::new(),
                    heading: false,
                    top: 0,
                    height: 0,
                });
            }
            date = date.next().ok_or(Error::Clock)?;
        }
        Ok(())
    }

    /// Whether the typed filter matches an event's subject or location.
    pub(super) fn matches(&self, event: &Event) -> Result<bool, Error> {
        let subject = search::contains(&event.subject, &self.filter).map_err(|_| Error::Search)?;
        let location = event.location.as_ref().map_or(Ok(false), |location| {
            search::contains(location, &self.filter).map_err(|_| Error::Search)
        })?;
        Ok(subject || location)
    }

    /// An agenda day heading: "Wednesday, September 4", with "Today" or
    /// "Tomorrow" after it.
    pub(super) fn day_heading(&self, date: Date) -> Result<String, Error> {
        let today = self.clock.now.date;
        let mut heading = time::full_weekday(date).map_err(|_| Error::Clock)?;
        heading.push_str(", ");
        heading.push_str(&time::month_day(date).map_err(|_| Error::Clock)?);
        if date == today {
            heading.push_str(SEPARATOR);
            heading.push_str("Today");
        } else if Some(date) == today.next() {
            heading.push_str(SEPARATOR);
            heading.push_str("Tomorrow");
        }
        Ok(heading)
    }
}
