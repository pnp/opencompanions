//! The People adapter for the native application shell.

use super::{
    CStr, Canvas, Drill, Error, FILE_ICON_MESSAGE, FileIconResult, GetWindowTextLengthW, HDC, HWND,
    Input, KillTimer, LIST_KEY_MESSAGE, LIST_MOVE_MESSAGE, LRESULT, ListUi, MEETING_TIMER, Module,
    Notice, Outcome, PEOPLE_MESSAGE, PEOPLE_START_MESSAGE, PRESENCE_TIMER, PRESENCE_TTL_SECONDS,
    PROGRESS_TIMER, PeopleUi, PostMessageW, SEARCH_TIMER, SECTIONS, SHELL_ICON_MESSAGE, SetFocus,
    ShellIconResult, Theme, UNDO_TIMER, WM_CONTEXTMENU, WM_CTLCOLORBTN, WM_CTLCOLOREDIT,
    WM_CTLCOLORSTATIC, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_TIMER, WPARAM, chrome, point, redraw_all,
    refresh_due, worker,
};

impl Module for PeopleUi {
    type Error = Error;

    fn create(parent: HWND, width: u32, height: u32, dpi: u32) -> Result<Self, Error> {
        Self::new(parent, width, height, dpi)
    }

    fn parent_window(&self) -> HWND {
        self.parent
    }

    fn take_popup(&mut self) -> Option<super::app::Popup> {
        self.settings.take_popup()
    }

    fn popup_result(&mut self, popup: super::app::Popup, chosen: u32) -> Result<(), Error> {
        self.settings_result(chosen, popup.at)
    }

    fn initial_focus(&self) -> HWND {
        if self.drill == Drill::None {
            self.search.0
        } else {
            self.back.0
        }
    }

    fn handles(message: u32, wparam: WPARAM) -> bool {
        matches!(
            message,
            LIST_KEY_MESSAGE
                | LIST_MOVE_MESSAGE
                | PEOPLE_MESSAGE
                | PEOPLE_START_MESSAGE
                | FILE_ICON_MESSAGE
                | SHELL_ICON_MESSAGE
                | WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_CONTEXTMENU
        ) || (message == WM_TIMER
            && matches!(
                wparam,
                UNDO_TIMER
                    | SEARCH_TIMER
                    | PROGRESS_TIMER
                    | PRESENCE_TIMER
                    | MEETING_TIMER
                    | super::app::RETRY_TIMER
            ))
    }

    fn handle(&mut self, input: Input) -> Result<(), Error> {
        match input {
            Input::Message {
                message: message @ (FILE_ICON_MESSAGE | SHELL_ICON_MESSAGE),
                lparam,
                ..
            } => self.apply_persona_icon(message, lparam),
            Input::Invalidate => Ok(redraw_all(self.parent, false)?),
            Input::Layout(width, height, dpi) => self.layout(width, height, dpi),
            Input::Scroll(delta) => self.scroll(delta),
            Input::Hover(hwnd, leave) => self.hover(hwnd, leave),
            Input::Command {
                id, notification, ..
            } => self.command(id, notification),
            Input::Message {
                message: LIST_KEY_MESSAGE,
                ..
            } => self.focus_first(self.generation),
            Input::Message {
                message: LIST_MOVE_MESSAGE,
                wparam,
                lparam,
            } => self.reorder(wparam, lparam as HWND),
            Input::Message {
                message: PEOPLE_MESSAGE,
                wparam,
                lparam,
            } => {
                // SAFETY: PEOPLE_MESSAGE is posted only by `worker::start`
                // with an owned outcome, and each message is delivered once.
                let outcome = unsafe { worker::take::<Outcome>(lparam) };
                self.receive(wparam, outcome)
            }
            Input::Message {
                message: PEOPLE_START_MESSAGE,
                ..
            } => self.start_preload(),
            Input::Message {
                message: WM_LBUTTONDOWN,
                lparam,
                ..
            } => {
                // A quick action under the pointer shows pressed.
                let (x, y) = point(lparam);
                let mut changed = false;
                for list in &mut self.lists {
                    changed |= list.press(x, y);
                }
                changed |= self.persona.list.press(x, y);
                if changed {
                    redraw_all(self.parent, false)?;
                }
                Ok(())
            }
            Input::Message {
                message: WM_LBUTTONUP,
                lparam,
                ..
            } => {
                let mut released = false;
                for list in &mut self.lists {
                    released |= list.release();
                }
                released |= self.persona.list.release();
                if released {
                    redraw_all(self.parent, false)?;
                }
                let (x, y) = point(lparam);
                if matches!(self.drill, Drill::Profile { .. }) {
                    let notice = self.persona.click_at(x, y);
                    if notice != Notice::None {
                        return self.persona_notice(notice);
                    }
                }
                for which in SECTIONS {
                    let notice = self.lists[which as usize].click_at(x, y);
                    if notice != Notice::None {
                        return self.notice_from(which, notice);
                    }
                }
                Ok(())
            }
            Input::Message {
                message: WM_CONTEXTMENU,
                lparam,
                ..
            } => self.context_menu(lparam),
            Input::Message {
                message: WM_TIMER,
                wparam,
                ..
            } => match wparam {
                SEARCH_TIMER => self.start_search(),
                PROGRESS_TIMER => self.release_progress(),
                MEETING_TIMER => self.expire_meeting(),
                PRESENCE_TIMER => self.arm_presence_timer(),
                super::app::RETRY_TIMER => self.retry_timer(),
                _ => self.expire_undo(),
            },
            Input::Message { .. } => Ok(()),
            Input::Notify(header) => {
                // SAFETY: The shell passes Windows' notification synchronously.
                unsafe { self.notify_lists(header) }
            }
        }
    }

    fn discard(input: Input) {
        match input {
            Input::Message {
                message: PEOPLE_MESSAGE,
                lparam,
                ..
            } => {
                // SAFETY: As in `handle`: the worker's owned outcome, taken once.
                drop(unsafe { worker::take::<Outcome>(lparam) });
            }
            Input::Message {
                message: FILE_ICON_MESSAGE,
                lparam,
                ..
            } => {
                // SAFETY: As in `handle`: the worker's owned result, taken once.
                drop(unsafe { worker::take::<FileIconResult>(lparam) });
            }
            Input::Message {
                message: SHELL_ICON_MESSAGE,
                lparam,
                ..
            } => {
                // SAFETY: As in `handle`: the worker's owned result, taken once.
                drop(unsafe { worker::take::<ShellIconResult>(lparam) });
            }
            _ => {}
        }
    }

    fn clear_search(&mut self) -> Result<bool, Error> {
        // Esc leaves a drill-in first.
        if self.close_drill()? {
            return Ok(true);
        }
        // SAFETY: The search control is live on this thread.
        if unsafe { GetWindowTextLengthW(self.search.0) } == 0 {
            return Ok(false);
        }
        // SAFETY: Clearing the edit sends EN_CHANGE, which refilters.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SetWindowTextW(
                self.search.0,
                windows_sys::w!(""),
            );
            SetFocus(self.search.0);
        };
        self.query.clear();
        self.apply_query()?;
        Ok(true)
    }

    fn paint(&self, canvas: &mut Canvas<'_>, theme: Theme, mica: bool) {
        self.paint_view(canvas, theme, mica);
    }

    fn redraw_all(parent: HWND, now: bool) -> Result<(), Error> {
        Ok(redraw_all(parent, now)?)
    }

    fn control_color(message: u32, dc: HDC, theme: Theme) -> Option<Result<LRESULT, Error>> {
        match message {
            WM_CTLCOLOREDIT => Some(chrome::edit_brush(dc, theme).map_err(Error::from)),
            WM_CTLCOLORBTN | WM_CTLCOLORSTATIC => Some(Ok(chrome::hollow_brush())),
            _ => None,
        }
    }

    fn start(parent: HWND) -> bool {
        // SAFETY: Posts a scalar message to this thread's live window.
        unsafe { PostMessageW(parent, PEOPLE_START_MESSAGE, 0, 0) != 0 }
    }

    fn suspend(parent: HWND) {
        // SAFETY: Both timers belong to this window's UI thread.
        unsafe {
            KillTimer(parent, SEARCH_TIMER);
            KillTimer(parent, PROGRESS_TIMER);
            KillTimer(parent, PRESENCE_TIMER);
            KillTimer(parent, super::app::RETRY_TIMER);
        }
    }

    fn reopen(&mut self) -> Result<(), Error> {
        self.retries
            .arm(self.parent)
            .map_err(|()| Error::RetryTimer)?;
        // The meeting timer is dropped while minimized; an invitee view
        // whose meeting ended meanwhile closes before it is shown again.
        self.expire_meeting()?;
        self.sync_meeting_timer()?;
        #[cfg(feature = "tester-token")]
        self.require_confirmation();
        #[cfg(not(feature = "tester-token"))]
        self.schedule_search();
        #[cfg(not(feature = "tester-token"))]
        let profile = match &self.drill {
            Drill::Profile { id, .. } => Some(id.clone()),
            _ => None,
        };
        let stale = self.live.as_ref().is_some_and(|live| {
            (live
                .enriched_at
                .is_some_and(|at| !super::app::refresh_fresh(Some(at), PRESENCE_TTL_SECONDS))
                || live.profiled.iter().any(|(_, refreshed)| {
                    !super::app::refresh_fresh(Some(*refreshed), PRESENCE_TTL_SECONDS)
                }))
                && !live.enriching
                && live.profiles_in_flight.is_empty()
        });
        if stale {
            self.expire_presence();
        }
        self.arm_presence_timer()?;
        if let Some(live) = &mut self.live {
            live.cache_ttl = super::app::people_cache_ttl().map_err(|()| Error::Settings)?;
            live.due = refresh_due(live.refreshed, live.incomplete, live.cache_ttl);
        }
        self.me_photo_check_on_reopen();
        #[cfg(feature = "tester-token")]
        self.start_preload()?;
        #[cfg(not(feature = "tester-token"))]
        if !self.retries.pending(0) {
            self.start_preload()?;
        }
        #[cfg(not(feature = "tester-token"))]
        if let Some(id) = profile {
            self.start_profile(&id);
        }
        Ok(())
    }

    fn has_content(&self) -> bool {
        !self.people.is_empty() || !self.saved.is_empty() || self.meeting.is_some()
    }

    fn animating(&self) -> bool {
        self.lists.iter().any(ListUi::animating) || self.persona.list.animating()
    }

    /// Hover fades and wheel glides repaint only their list's area.
    fn animate(&mut self, now: u64) -> Result<bool, Error> {
        if self.persona.list.animate(now)? {
            self.persona.list.invalidate()?;
        }
        for list in &mut self.lists {
            if list.animate(now)? {
                list.invalidate()?;
            }
        }
        self.search_photos();
        Ok(Module::animating(self))
    }

    fn describe(error: Error) -> &'static CStr {
        match error {
            Error::Window => c"Unable to create the People controls.",
            Error::RetryTimer => c"Unable to schedule the Graph retry timer.",
            Error::Draw => c"Unable to draw People.",
            Error::Data => c"Unable to read the sample people.",
            Error::Settings => c"Unable to read the shared people cache setting.",
        }
    }
}
