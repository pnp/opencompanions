use super::{
    CStr, Canvas, Error, FILE_ICON_MESSAGE, FILES_MESSAGE, FILES_START_MESSAGE, FILES_TTL_SECONDS,
    FileIconResult, FilesUi, GetCursorPos, GetTickCount64, GetWindowTextLengthW, HDC,
    HKEY_CURRENT_USER, HWND, Input, KillTimer, LIST_KEY_MESSAGE, LRESULT, Module, Notice, Outcome,
    PICKER_TIMER, POINT, PROGRESS_TIMER, Popup, PopupKind, PostMessageW, REG_DWORD,
    RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW, SEARCH_PAUSE_MS, SEARCH_TIMER, SHARE_FAILED,
    SHARE_MESSAGE, SHELL_ICON_MESSAGE, SMART_MESSAGE, SetFocus, SetTimer, ShellIconResult, Theme,
    WM_CONTEXTMENU, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_TIMER, WPARAM, chrome, ptr, redraw_all, worker,
};

#[cfg(any(test, feature = "tester-token"))]
use super::State;

#[cfg(any(test, feature = "tester-token"))]
impl FilesUi {
    pub(super) fn require_confirmation(&mut self) -> Result<(), Error> {
        self.reset_account();
        if let Some(live) = &mut self.live {
            live.due = true;
            live.refreshing = false;
            live.confirmed = false;
            live.unconfirmed = false;
        }
        // SAFETY: These timers belong to this window's UI thread.
        unsafe {
            KillTimer(self.parent, SEARCH_TIMER);
            KillTimer(self.parent, PICKER_TIMER);
        }
        self.state = State::Loading;
        self.show_status()?;
        self.rebuild()
    }
}

impl Drop for FilesUi {
    fn drop(&mut self) {
        // SAFETY: Kills this window's own timers; harmless if not running.
        unsafe {
            KillTimer(self.parent, SEARCH_TIMER);
            KillTimer(self.parent, PROGRESS_TIMER);
            KillTimer(self.parent, PICKER_TIMER);
            KillTimer(self.parent, super::super::app::RETRY_TIMER);
        }
    }
}

const SETTINGS_KEY: *const u16 = windows_sys::w!("Software\\OpenCompanion");
const OPEN_IN_DESKTOP: *const u16 = windows_sys::w!("FilesOpenInDesktop");

/// Whether Office files open in the desktop app (the app menu's choice);
/// the browser when unset or unreadable.
pub(in super::super) fn open_in_desktop() -> bool {
    let mut value = 0_u32;
    let mut bytes = 4_u32;
    // SAFETY: The key and value names are static UTF-16 strings; the DWORD
    // and size outputs have the advertised capacity.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            SETTINGS_KEY,
            OPEN_IN_DESKTOP,
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            (&raw mut value).cast(),
            &raw mut bytes,
        )
    };
    status == 0 && value == 1
}

/// Keeps the app menu's choice; `false` if the registry refused it.
pub(super) fn save_open_in_desktop(desktop: bool) -> bool {
    let value = u32::from(desktop);
    // SAFETY: The key and value names are static UTF-16 strings and the
    // data is one DWORD read during the call.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            SETTINGS_KEY,
            OPEN_IN_DESKTOP,
            REG_DWORD,
            (&raw const value).cast(),
            4,
        )
    };
    status == 0
}

impl Module for FilesUi {
    type Error = Error;

    fn create(parent: HWND, width: u32, height: u32, dpi: u32) -> Result<Self, Error> {
        Self::new(parent, width, height, dpi)
    }

    fn parent_window(&self) -> HWND {
        self.parent
    }

    fn initial_focus(&self) -> HWND {
        if self.details.is_some() || self.picker.is_some() {
            self.back.0
        } else {
            self.search.0
        }
    }

    fn handles(message: u32, wparam: WPARAM) -> bool {
        matches!(
            message,
            LIST_KEY_MESSAGE
                | FILES_MESSAGE
                | SMART_MESSAGE
                | FILE_ICON_MESSAGE
                | SHELL_ICON_MESSAGE
                | FILES_START_MESSAGE
                | WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_CONTEXTMENU
        ) || (message == WM_TIMER
            && matches!(
                wparam,
                SEARCH_TIMER | PROGRESS_TIMER | PICKER_TIMER | super::super::app::RETRY_TIMER
            ))
    }

    fn take_popup(&mut self) -> Option<Popup> {
        self.popup.take()
    }

    fn popup_result(&mut self, popup: Popup, chosen: u32) -> Result<(), Error> {
        match popup.kind {
            PopupKind::Filters(account) if account == self.account => {
                self.picked(&popup.items, chosen)
            }
            PopupKind::Filters(_) => Ok(()),
            PopupKind::Row => self.menu_result(chosen),
            PopupKind::App(_) => self.app_menu_result(chosen, popup.at),
            PopupKind::PeopleCache => match super::super::app::save_people_cache_choice(chosen) {
                Ok(true) => self.say("People cache setting saved"),
                Ok(false) => Ok(()),
                Err(()) => self.say("Couldn't read or save the people cache setting"),
            },
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "Dispatches the Files window messages"
    )]
    fn handle(&mut self, input: Input) -> Result<(), Error> {
        match input {
            #[cfg(feature = "native-auth")]
            Input::Message {
                message: SMART_MESSAGE,
                wparam,
                lparam,
            } => {
                // SAFETY: Only the Smart worker posts this owned outcome; taken once.
                let outcome =
                    unsafe { worker::take::<super::super::files_smart_net::Outcome>(lparam) };
                self.smart_deliver(wparam, outcome)
            }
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
            } => {
                let moved = if self.picker.is_some() {
                    self.picker_list.focus_first()
                } else {
                    self.feed.focus_first()
                };
                if moved {
                    self.notice_from(Notice::Changed)?;
                }
                Ok(())
            }
            Input::Message {
                message: FILES_MESSAGE,
                wparam,
                lparam,
            } => {
                // SAFETY: FILES_MESSAGE is posted only by `worker::start`
                // with an owned outcome, and each message is delivered once.
                let outcome = unsafe { worker::take::<Outcome>(lparam) };
                self.receive(wparam, outcome)
            }
            Input::Message {
                message: FILE_ICON_MESSAGE,
                lparam,
                ..
            } => {
                // SAFETY: The icon worker posts one owned result per message.
                let result = unsafe { worker::take::<FileIconResult>(lparam) };
                self.apply_file_icon(&result)
            }
            Input::Message {
                message: SHELL_ICON_MESSAGE,
                lparam,
                ..
            } => {
                // SAFETY: The shell icon worker posts one owned result per message.
                let result = unsafe { worker::take::<ShellIconResult>(lparam) };
                self.apply_shell_icon(result)
            }
            Input::Message {
                message: SHARE_MESSAGE,
                wparam,
                lparam,
            } => {
                // SAFETY: SHARE_MESSAGE is posted only by `worker::start` in
                // `share` with an owned bool, and each message is delivered once.
                let opened = unsafe { worker::take::<bool>(lparam) };
                if opened || wparam != self.account as usize {
                    Ok(())
                } else {
                    self.say(SHARE_FAILED)
                }
            }
            Input::Message {
                message: FILES_START_MESSAGE,
                ..
            } => {
                self.ask_photo();
                self.start_refresh()
            }
            Input::Message {
                message: WM_LBUTTONDOWN,
                lparam,
                ..
            } => self.press(lparam),
            Input::Message {
                message: WM_LBUTTONUP,
                lparam,
                ..
            } => self.click(lparam),
            Input::Message {
                message: WM_CONTEXTMENU,
                lparam,
                ..
            } => {
                // Shift+F10 or the menu key send -1: open at the focused row.
                let at = if lparam == -1 {
                    self.feed.menu_point()
                } else {
                    // A right click: open where the pointer is.
                    let mut cursor = POINT { x: 0, y: 0 };
                    // SAFETY: GetCursorPos writes the cursor position.
                    (unsafe { GetCursorPos(&raw mut cursor) } != 0).then_some(cursor)
                };
                match at {
                    Some(at)
                        if self.details.is_none()
                            && self.picker.is_none()
                            && self.focused_position().is_some() =>
                    {
                        self.menu(at);
                        Ok(())
                    }
                    _ => Ok(()),
                }
            }
            Input::Message {
                message: WM_TIMER,
                wparam: PROGRESS_TIMER,
                ..
            } => self.release_progress(),
            Input::Message {
                message: WM_TIMER,
                wparam: PICKER_TIMER,
                ..
            } => self.start_people_search(),
            Input::Message {
                message: WM_TIMER,
                wparam: super::super::app::RETRY_TIMER,
                ..
            } => self.retry_timer(),
            Input::Message {
                message: WM_TIMER,
                wparam: SEARCH_TIMER,
                ..
            } => {
                // A timer message queued before a newer keystroke must not
                // start that newer query before its own debounce expires.
                if self.search_deadline.is_some_and(|deadline| {
                    // SAFETY: GetTickCount64 has no preconditions.
                    (unsafe { GetTickCount64() }) >= deadline
                }) {
                    self.start_search()
                } else {
                    Ok(())
                }
            }
            Input::Message { .. } => Ok(()),
            // SAFETY: The shell passes WM_NOTIFY's lparam unchanged and
            // synchronously.
            Input::Notify(header) => unsafe { self.notify(header) },
        }
    }

    fn discard(input: Input) {
        match input {
            #[cfg(feature = "native-auth")]
            Input::Message {
                message: SMART_MESSAGE,
                lparam,
                ..
            } => {
                // SAFETY: The Smart worker's owned outcome is reclaimed exactly once.
                drop(unsafe { worker::take::<super::super::files_smart_net::Outcome>(lparam) });
            }
            Input::Message {
                message: FILES_MESSAGE,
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
                // SAFETY: As in `handle`, this is the icon worker's owned result.
                drop(unsafe { worker::take::<FileIconResult>(lparam) });
            }
            Input::Message {
                message: SHELL_ICON_MESSAGE,
                lparam,
                ..
            } => {
                // SAFETY: As in `handle`, this is the worker's owned result.
                drop(unsafe { worker::take::<ShellIconResult>(lparam) });
            }
            Input::Message {
                message: SHARE_MESSAGE,
                lparam,
                ..
            } => {
                // SAFETY: As in `handle`, this is the Share worker's owned result.
                let _ = unsafe { worker::take::<bool>(lparam) };
            }
            _ => {}
        }
    }

    fn clear_search(&mut self) -> Result<bool, Error> {
        // Esc leaves the details view first.
        if self.close_details()? {
            return Ok(true);
        }
        // In the person search, Esc clears its text, then closes it.
        if let Some(picker) = &self.picker {
            if picker.text.is_empty() {
                self.close_picker(None)?;
            } else {
                self.set_field("", windows_sys::w!("Type a person's name"))?;
                if let Some(picker) = &mut self.picker {
                    picker.text.clear();
                }
                self.picker_changed()?;
            }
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
        self.query.text.clear();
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
        unsafe { PostMessageW(parent, FILES_START_MESSAGE, 0, 0) != 0 }
    }

    fn suspend(parent: HWND) {
        // SAFETY: These timers belong to this window's UI thread.
        unsafe {
            KillTimer(parent, SEARCH_TIMER);
            KillTimer(parent, PROGRESS_TIMER);
            KillTimer(parent, PICKER_TIMER);
            KillTimer(parent, super::super::app::RETRY_TIMER);
        }
    }

    fn reopen(&mut self) -> Result<(), Error> {
        // OneDrive accounts can change while the window is hidden. Read the
        // snapshot again here, not during paint.
        self.onedrive = core::cell::OnceCell::new();
        let _ = self.onedrive_account();
        if self.smart_route() && !self.smart.busy {
            self.smart.cache = None;
            self.apply_query()?;
        }
        self.position()?;
        self.retries
            .arm(self.parent)
            .map_err(|()| Error::RetryTimer)?;
        self.schedule_search()?;
        if self.picker.as_ref().is_some_and(|picker| {
            !picker.searching
                && !picker.text.trim().is_empty()
                && picker.server_generation != Some(picker.generation)
        }) && !self.retries.pending(2)
        {
            // SAFETY: The timer belongs to this window's UI thread.
            if unsafe { SetTimer(self.parent, PICKER_TIMER, SEARCH_PAUSE_MS, None) } == 0 {
                return Err(Error::Window);
            }
        }
        #[cfg(feature = "tester-token")]
        self.require_confirmation()?;
        self.schedule_search()?;
        self.schedule_people_search();
        if let Some(live) = &mut self.live {
            live.due |= !super::super::app::refresh_fresh(live.refreshed, FILES_TTL_SECONDS);
        }
        if !self.retries.pending(0) {
            self.start_refresh()?;
        }
        if !self.retries.pending(3) {
            self.ask_photo();
        }
        self.show_status()?;
        redraw_all(self.parent, false)?;
        Ok(())
    }

    fn has_content(&self) -> bool {
        !self.files.is_empty()
    }

    fn animating(&self) -> bool {
        self.feed.animating() || self.picker_list.animating() || self.spinning()
    }

    /// Hover fades and the search spinner repaint only their own areas.
    fn animate(&mut self, now: u64) -> Result<bool, Error> {
        let previous_scroll = self.feed.list().scroll();
        for list in [&mut self.feed, &mut self.picker_list] {
            if list.animate(now)? {
                list.invalidate()?;
            }
        }
        let current_scroll = self.feed.list().scroll();
        if current_scroll != previous_scroll {
            self.tip.show(None);
        }
        if current_scroll > previous_scroll {
            self.load_more()?;
        }
        if self.spinning() {
            self.invalidate_spinner()?;
        }
        Ok(Module::animating(self))
    }

    fn describe(error: Error) -> &'static CStr {
        match error {
            Error::Window => c"Unable to create the Files controls.",
            Error::RetryTimer => c"Unable to schedule the Graph retry timer.",
            Error::Draw => c"Unable to draw Files.",
            Error::Data => c"Unable to read the sample files.",
        }
    }
}
