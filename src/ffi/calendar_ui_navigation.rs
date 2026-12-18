use super::{
    CalendarUi, DAYS, Date, EnableWindow, Error, GetWindowRect, IsWindowEnabled, POINT,
    PREVIOUS_WEEK_ID, RECT, SetFocus, String, TODAY_ID, TodayControl, View, WEEK_ID, WINDOW_DAYS,
    chrome, month_start, push_decimal, search, set_text, time, week_start,
};

impl CalendarUi {
    /// Days that can be shown: in live mode a year either side of today
    /// (days outside the store's window load on demand); the fixture's
    /// today and tomorrow.
    pub(super) fn selectable(&self, date: Date) -> bool {
        if self.live.is_some() {
            let today = self.clock.now.date.days();
            return (today - 366..=today + 366).contains(&date.days());
        }
        self.in_window(date)
    }

    /// Days with stored data: the store's three-week window in live mode,
    /// today and tomorrow for the fixture.
    pub(super) fn in_window(&self, date: Date) -> bool {
        let today = self.clock.now.date;
        if self.live.is_some() {
            today.monday().is_some_and(|monday| {
                date >= monday && monday.add_days(WINDOW_DAYS).is_some_and(|end| date < end)
            })
        } else {
            date == today || Some(date) == today.next()
        }
    }

    /// The first date button's date, and how many buttons show.
    pub(super) fn first_shown(&self) -> Option<(Date, usize)> {
        if self.month {
            Some((week_start(self.anchor, self.first_weekday)?, DAYS))
        } else {
            Some((self.anchor, 7))
        }
    }

    /// Whether any of `count` days from `first` has data.
    pub(super) fn any_selectable(&self, first: Date, count: i32) -> bool {
        (0..count).any(|offset| {
            first
                .add_days(offset)
                .is_some_and(|date| self.selectable(date))
        })
    }

    pub(super) fn update_week(&mut self) -> Result<(), Error> {
        let today = self.clock.now.date;
        let tomorrow = today.next().ok_or(Error::Clock)?;
        let (first, count) = self.first_shown().ok_or(Error::Clock)?;
        // An arrow is enabled only when a day with data lies that way.
        let (before, after, span) = if self.month {
            (
                month_start(self.anchor, -1),
                month_start(self.anchor, 1),
                31,
            )
        } else {
            (self.anchor.add_days(-7), self.anchor.add_days(7), 7)
        };
        for (arrow, start) in self.arrows.iter().zip([before, after]) {
            let enabled = start.is_some_and(|date| self.any_selectable(date, span));
            // SAFETY: The arrow belongs to this UI thread. EnableWindow
            // returns its previous state, not a status.
            unsafe { EnableWindow(arrow.0, i32::from(enabled)) };
        }
        let unit = if self.month { "month" } else { "week" };
        for (arrow, word) in self.arrows.iter().zip(["Previous ", "Next "]) {
            let mut name = String::from(word);
            name.push_str(unit);
            set_text(arrow.0, &name)?;
        }
        let mut date = first;
        let initials = search::Locale::default();
        for index in 0..self.week.len() {
            let shown = index < count;
            let enabled = shown && self.selectable(date);
            let day = self.week.get_mut(index).ok_or(Error::Window)?;
            day.date = date;
            let weekday = time::weekday(date).map_err(|_| Error::Clock)?;
            day.short_name = initials.initial(&weekday).unwrap_or(weekday);
            day.number.clear();
            push_decimal(&mut day.number, usize::from(date.day), 1);
            let mut accessible = time::date(date).map_err(|_| Error::Clock)?;
            if date == today {
                accessible.push_str(", Today");
            } else if date == tomorrow {
                accessible.push_str(", Tomorrow");
            }
            if date == self.selected_date {
                accessible.push_str(", selected");
            }
            set_text(day.window.0, &accessible)?;
            // SAFETY: Each date button belongs to this UI thread. EnableWindow
            // returns its previous state, not a success or failure status.
            unsafe { EnableWindow(day.window.0, i32::from(enabled)) };
            date = date.next().ok_or(Error::Clock)?;
        }
        self.update_heading()
    }

    /// The date heading: the selected date without the year, or the month
    /// and year while the month grid shows another month.
    pub(super) fn update_heading(&mut self) -> Result<(), Error> {
        let date = self.selected_date;
        let other_month =
            self.month && (self.anchor.year, self.anchor.month) != (date.year, date.month);
        let label = if other_month {
            time::month_year(self.anchor).map_err(|_| Error::Clock)?
        } else {
            let mut label = time::full_weekday(date).map_err(|_| Error::Clock)?;
            label.push_str(", ");
            label.push_str(&time::month_day(date).map_err(|_| Error::Clock)?);
            label
        };
        let mut name = label.clone();
        name.push_str(if self.month {
            ". Close the month"
        } else {
            ". Choose a date"
        });
        set_text(self.date_button.0, &name)?;
        self.date_label = label;
        Ok(())
    }

    #[inline(never)]
    pub(in super::super) fn select_day(&mut self, id: usize) -> Result<(), Error> {
        self.expanded = false;
        let date = if id == TODAY_ID {
            self.clock.now.date
        } else {
            let index = id.checked_sub(WEEK_ID).ok_or(Error::Window)?;
            self.week.get(index).ok_or(Error::Window)?.date
        };
        let returning = id == TODAY_ID && self.selected_date != date;
        if !self.selectable(date) {
            return Err(Error::Window);
        }
        // Choosing a date closes the month grid; the strip shows its week.
        let closing = self.month;
        self.month = false;
        self.anchor = week_start(date, self.first_weekday).ok_or(Error::Clock)?;
        self.selected_date = date;
        self.selected_event = None;
        self.scroll = self.open_scroll();
        self.fetch_other(date)?;
        self.update_week()?;
        self.rebuild()?;
        if returning || closing {
            // The button hides on today; keep keyboard focus on the strip.
            if let Some(day) = self.week.iter().find(|day| day.date == date) {
                // SAFETY: The date button is a live control of this UI thread.
                unsafe { SetFocus(day.window.0) };
            }
        }
        Ok(())
    }

    /// Moves the strip one week (the month grid one month) back
    /// (`PREVIOUS_WEEK_ID`) or forward, within the days that have data. The
    /// selected day stays; when the arrow becomes unavailable, focus moves
    /// to the first shown day with data.
    pub(in super::super) fn shift_week(&mut self, id: usize) -> Result<(), Error> {
        let forward = id != PREVIOUS_WEEK_ID;
        let arrow = self.arrows[usize::from(forward)].0;
        // SAFETY: IsWindowEnabled reads the state of this thread's control.
        if unsafe { IsWindowEnabled(arrow) } == 0 {
            return Ok(());
        }
        let step = if forward { 1 } else { -1 };
        self.anchor = if self.month {
            month_start(self.anchor, step)
        } else {
            self.anchor.add_days(7 * step)
        }
        .ok_or(Error::Clock)?;
        self.update_week()?;
        self.position_controls()?;
        // SAFETY: As above.
        if unsafe { IsWindowEnabled(arrow) } == 0 {
            if let Some(day) = self.week.iter().find(|day| self.selectable(day.date)) {
                // SAFETY: The date button is a live control of this thread.
                unsafe { SetFocus(day.window.0) };
            }
        }
        self.invalidate()
    }

    /// The date heading opens the month grid in place of the week strip,
    /// at the selected date's month, or closes it again.
    pub(in super::super) fn toggle_month(&mut self) -> Result<(), Error> {
        self.month = !self.month;
        self.anchor = if self.month {
            month_start(self.selected_date, 0)
        } else {
            week_start(self.selected_date, self.first_weekday)
        }
        .ok_or(Error::Clock)?;
        self.expanded = false;
        self.update_week()?;
        self.position_controls()?;
        self.invalidate()
    }

    /// The view menu (docs/visual-spec.md, Calendar "Day ∨"): Day or
    /// Agenda, the current one checked, then "Go to today".
    pub(in super::super) fn view_menu(&mut self) -> Result<(), Error> {
        let mut bounds = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: GetWindowRect writes the live button's screen rectangle.
        if unsafe { GetWindowRect(self.view_button.0, &raw mut bounds) } == 0 {
            return Ok(());
        }
        let checked = |view: View| {
            if self.view == view {
                chrome::CHECKED
            } else {
                0
            }
        };
        let today = self.clock.now.date;
        let chosen = chrome::popup(
            self.parent,
            &[
                (1 | checked(View::Day), "Day", true),
                (2 | checked(View::Agenda), "Agenda", true),
                (3, "Go to today", self.selected_date != today || self.month),
            ],
            POINT {
                x: bounds.left,
                y: bounds.bottom,
            },
        );
        match chosen {
            1 => self.set_view(View::Day),
            2 => self.set_view(View::Agenda),
            3 => self.select_day(TODAY_ID),
            _ => Ok(()),
        }
    }

    /// Shows the day grid or the agenda for the selected date.
    pub(in super::super) fn set_view(&mut self, view: View) -> Result<(), Error> {
        if self.view == view {
            return Ok(());
        }
        self.view = view;
        self.expanded = false;
        self.scroll = if view == View::Day {
            self.open_scroll()
        } else {
            0
        };
        set_text(
            self.view_button.0,
            if view == View::Day {
                "View: Day"
            } else {
                "View: Agenda"
            },
        )?;
        self.rebuild()
    }

    /// Starts weeks on another day, so tests can place today in the strip.
    #[cfg(test)]
    pub(in super::super) fn set_first_weekday(&mut self, first: u8) -> Result<(), Error> {
        self.first_weekday = first;
        self.anchor = week_start(self.selected_date, first).ok_or(Error::Clock)?;
        self.update_week()?;
        self.position_controls()
    }

    /// The current view, for tests.
    #[cfg(test)]
    pub(in super::super) const fn current_view(&self) -> View {
        self.view
    }

    /// The control after the date heading, or `None` while search results
    /// are shown.
    pub(super) fn today_control(&self) -> Option<TodayControl> {
        (!self.showing_results())
            .then(|| TodayControl::for_date(self.selected_date, self.clock.now.date))
    }
}
