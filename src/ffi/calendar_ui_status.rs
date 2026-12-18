#[cfg(debug_assertions)]
use super::graph;
use super::{
    Calendar, CalendarUi, Cause, Error, PROGRESS_DELAY_MS, PROGRESS_TIMER, SetTimer, String,
    page_notice, time,
};
use companion::status::Check;
use windows_sys::Win32::UI::WindowsAndMessaging::KillTimer;

impl CalendarUi {
    pub(super) fn apply_calendar(
        &mut self,
        calendar: Calendar,
        clock: time::Clock,
    ) -> Result<(), Error> {
        let day_changed = self.clock.now.date != clock.now.date;
        self.clock = clock;
        if day_changed {
            self.selected_date = self.clock.now.date;
            self.month = false;
            self.anchor =
                super::week_start(self.selected_date, self.first_weekday).ok_or(Error::Clock)?;
            self.update_week()?;
        }
        let kept = self.keep();
        self.calendar = Some(calendar);
        self.show_status()?;
        self.rebuild_kept(kept, false)
    }

    pub(super) fn show_failure(&mut self, cause: Cause) -> Result<(), Error> {
        self.set_diagnostic(Some(cause));
        self.failed = true;
        let mut status = super::failure_text(cause);
        if let Some(calendar) = &self.calendar {
            if Check::after(cause) == Check::Waiting {
                status = Check::Waiting.line(&status);
            }
            if let Some(cached) = calendar.cached_at {
                status.push_str(" \u{b7} updated ");
                status.push_str(&time::fetched(cached).map_err(|_| Error::Clock)?);
            } else {
                status.push_str(" \u{b7} showing earlier data");
            }
        }
        self.set_status(page_notice(&status, self.calendar.as_ref()));
        self.show_status()?;
        self.rebuild_keeping(false)
    }

    #[cfg_attr(
        not(debug_assertions),
        expect(unused_variables, clippy::unused_self, reason = "Debug only")
    )]
    pub(super) fn set_diagnostic(&mut self, cause: Option<Cause>) {
        #[cfg(debug_assertions)]
        {
            self.diagnostic = cause.map(graph::describe).unwrap_or_default();
        }
    }

    pub(super) fn searching(&self) -> bool {
        self.live.is_some() && !self.filter.is_empty()
    }

    pub(super) fn set_status(&mut self, status: String) {
        self.status = status;
        self.loading = false;
    }

    fn shows_progress(&self) -> bool {
        if self.notice.is_some() {
            false
        } else if self.searching() && !self.search_status.is_empty() {
            self.live.as_ref().is_some_and(|live| live.searching)
        } else {
            self.loading
        }
    }

    pub(super) fn hold_progress(&mut self) {
        self.progress_due = false;
        // SAFETY: The parent is this thread's live window; no callback, so
        // the timer posts WM_TIMER, which the module claims.
        unsafe { SetTimer(self.parent, PROGRESS_TIMER, PROGRESS_DELAY_MS, None) };
    }

    pub(in super::super) fn release_progress(&mut self) -> Result<(), Error> {
        // SAFETY: Kills this window's own timer; harmless if not running.
        unsafe { KillTimer(self.parent, PROGRESS_TIMER) };
        let was_held = !self.progress_due && self.shows_progress();
        self.progress_due = true;
        if was_held {
            self.show_status()?;
        }
        let note = self.other_note();
        self.other_due = true;
        if self.other_note() != note {
            self.rebuild_keeping(false)?;
        }
        Ok(())
    }

    fn status_text(&self) -> &str {
        self.current_status().0
    }

    fn current_status(&self) -> (&str, bool) {
        if self.shows_progress() && !self.progress_due {
            ("", false)
        } else if let Some(notice) = &self.notice {
            (notice, false)
        } else if self.searching() && !self.search_status.is_empty() {
            (&self.search_status, false)
        } else {
            (&self.status, true)
        }
    }

    pub(super) fn show_status(&self) -> Result<(), Error> {
        super::set_text(self.status_control.0, self.status_text())?;
        super::chrome::announce(self.status_control.0);
        Ok(())
    }

    pub(super) fn drawn_status(&self) -> &str {
        self.status_text()
    }
}
