#![allow(unsafe_code)]
//! Calendar's implementation of the app-module interface: decodes the
//! shell's inputs into `CalendarUi` operations.

use core::ffi::CStr;
use windows_sys::Win32::Foundation::{HWND, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::HDC;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, BN_KILLFOCUS, BN_SETFOCUS, EN_CHANGE, EN_KILLFOCUS, EN_SETFOCUS, PostMessageW,
    WM_CONTEXTMENU, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_LBUTTONUP, WM_TIMER,
};

use super::app::{Input, Module};
use super::calendar_ui::{self, CalendarUi, Error};
use super::chrome;
use super::live;
use super::window::Theme;
use crate::com::Canvas;

/// Posted once after the cached frame is shown to start the refresh.
const REFRESH_MESSAGE: u32 = 0x8001;

fn command(
    calendar: &mut CalendarUi,
    id: usize,
    notification: u32,
    control: HWND,
) -> Result<(), Error> {
    let event = (calendar_ui::EVENT_ID..calendar_ui::ACTION_ID).contains(&id);
    match notification {
        EN_CHANGE if id == calendar_ui::SEARCH_ID => calendar.search_changed(),
        BN_CLICKED
            if id == calendar_ui::TODAY_ID
                || (calendar_ui::WEEK_ID..calendar_ui::WEEK_ID + calendar_ui::DAYS)
                    .contains(&id) =>
        {
            calendar.select_day(id)
        }
        BN_CLICKED | BN_SETFOCUS if event => {
            calendar.select_event(id, control, notification == BN_SETFOCUS)
        }
        BN_CLICKED if id == calendar_ui::SUMMARY_ID || id >= calendar_ui::ACTION_ID => {
            calendar.activate(id)
        }
        BN_CLICKED if id == calendar_ui::CLOSE_ID => calendar.close_card().map(|_| ()),
        BN_CLICKED if id == calendar_ui::MORE_ATTENDEES_ID => calendar.toggle_attendees(),
        BN_CLICKED if id == calendar_ui::VIEW_ID => calendar.view_menu(),
        BN_CLICKED if id == calendar_ui::DATE_ID => calendar.toggle_month(),
        BN_CLICKED if id == calendar_ui::SEE_ALL_ID => calendar.see_all(),
        BN_CLICKED if id == calendar_ui::MENU_ID => calendar.app_menu(),
        BN_CLICKED if id == calendar_ui::CLEAR_SEARCH_ID => {
            calendar.clear_text()?;
            // SAFETY: The search box is a live control of this UI thread.
            unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(calendar.search_window())
            };
            Ok(())
        }
        BN_CLICKED
            if (calendar_ui::PREVIOUS_WEEK_ID..=calendar_ui::PREVIOUS_WEEK_ID + 1)
                .contains(&id) =>
        {
            calendar.shift_week(id)
        }
        BN_SETFOCUS | BN_KILLFOCUS | EN_SETFOCUS | EN_KILLFOCUS => calendar.invalidate(),
        _ => Ok(()),
    }
}

impl Module for CalendarUi {
    type Error = Error;

    fn create(parent: HWND, width: u32, height: u32, dpi: u32) -> Result<Self, Error> {
        Self::new(parent, width, height, dpi)
    }

    fn parent_window(&self) -> HWND {
        CalendarUi::parent_window(self)
    }

    fn initial_focus(&self) -> HWND {
        self.search_window()
    }

    fn handles(message: u32, wparam: WPARAM) -> bool {
        matches!(
            message,
            REFRESH_MESSAGE
                | live::LIVE_MESSAGE
                | calendar_ui::SCROLL_MESSAGE
                | WM_CONTEXTMENU
                | WM_LBUTTONUP
        ) || (message == WM_TIMER
            && matches!(
                wparam,
                calendar_ui::SEARCH_TIMER
                    | calendar_ui::PROGRESS_TIMER
                    | calendar_ui::SUMMARY_TIMER
                    | calendar_ui::PRESENCE_TIMER
                    | super::app::RETRY_TIMER
            ))
    }

    fn handle(&mut self, input: Input) -> Result<(), Error> {
        match input {
            Input::Invalidate => self.invalidate(),
            Input::Layout(width, height, dpi) => self.layout(width, height, dpi),
            Input::Scroll(delta) => self.wheel(delta),
            // SAFETY: The shell passes WM_NOTIFY's lparam unchanged and
            // synchronously.
            Input::Notify(header) => unsafe { self.notify(header) },
            Input::Hover(hwnd, leave) => self.hover(hwnd, leave),
            Input::Command {
                id,
                notification,
                control,
            } => command(self, id, notification, control),
            Input::Message {
                message,
                wparam,
                lparam,
            } => match message {
                REFRESH_MESSAGE => self.refresh(),
                live::LIVE_MESSAGE => {
                    // SAFETY: LIVE_MESSAGE is posted only by the worker with
                    // an owned outcome, and each message is delivered once.
                    let outcome = unsafe { live::take(lparam) };
                    self.receive(wparam, outcome)
                }
                calendar_ui::SCROLL_MESSAGE => self.scroll_key(wparam),
                // Shift+F10 or the menu key send -1; a right click its point.
                WM_CONTEXTMENU => self.menu(lparam == -1),
                WM_LBUTTONUP => self.click(),
                WM_TIMER if wparam == calendar_ui::PROGRESS_TIMER => self.release_progress(),
                WM_TIMER if wparam == calendar_ui::SUMMARY_TIMER => self.summary_timer(),
                WM_TIMER if wparam == calendar_ui::PRESENCE_TIMER => self.presence_timer(),
                WM_TIMER if wparam == super::app::RETRY_TIMER => self.retry_timer(),
                WM_TIMER => self.search_timer(),
                _ => Ok(()),
            },
        }
    }

    fn discard(input: Input) {
        if let Input::Message {
            message: live::LIVE_MESSAGE,
            lparam,
            ..
        } = input
        {
            // SAFETY: As in `handle`: the worker's owned outcome, taken once.
            drop(unsafe { live::take(lparam) });
        }
    }

    fn clear_search(&mut self) -> Result<bool, Error> {
        CalendarUi::clear_search(self)
    }

    fn take_popup(&mut self) -> Option<super::app::Popup> {
        self.take_settings_popup()
    }

    fn popup_result(&mut self, popup: super::app::Popup, chosen: u32) -> Result<(), Error> {
        self.app_menu_result(chosen, popup.at)
    }

    fn paint(&self, canvas: &mut Canvas<'_>, theme: Theme, mica: bool) {
        CalendarUi::paint(self, canvas, theme, mica);
    }

    fn redraw_all(parent: HWND, now: bool) -> Result<(), Error> {
        Ok(chrome::redraw_all(parent, now)?)
    }

    fn control_color(message: u32, dc: HDC, theme: Theme) -> Option<Result<LRESULT, Error>> {
        match message {
            WM_CTLCOLOREDIT => Some(chrome::edit_brush(dc, theme).map_err(Error::from)),
            WM_CTLCOLORBTN | WM_CTLCOLORSTATIC => Some(Ok(chrome::hollow_brush())),
            _ => None,
        }
    }

    fn start(parent: HWND) -> bool {
        // SAFETY: This posts only scalar data to the owning window's queue.
        unsafe { PostMessageW(parent, REFRESH_MESSAGE, 0, 0) != 0 }
    }

    fn suspend(parent: HWND) {
        // SAFETY: Both timers belong to this window's UI thread.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(
                parent,
                calendar_ui::SEARCH_TIMER,
            );
            windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(
                parent,
                calendar_ui::PROGRESS_TIMER,
            );
            windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(
                parent,
                calendar_ui::SUMMARY_TIMER,
            );
            windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(parent, super::app::RETRY_TIMER);
            windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(
                parent,
                calendar_ui::PRESENCE_TIMER,
            );
        }
    }

    fn reopen(&mut self) -> Result<(), Error> {
        self.reopen_live()
    }

    fn has_content(&self) -> bool {
        self.shows_content()
    }

    fn animating(&self) -> bool {
        CalendarUi::animating(self)
    }

    fn animate(&mut self, now: u64) -> Result<bool, Error> {
        CalendarUi::animate(self, now)
    }

    fn describe(error: Error) -> &'static CStr {
        match error {
            Error::Clock => c"Unable to read the local calendar date or time.",
            Error::Window => c"Unable to create the calendar controls.",
            Error::RetryTimer => c"Unable to schedule the Graph retry timer.",
            Error::Draw => c"Unable to draw the calendar.",
            Error::Search => c"Unable to search the calendar.",
        }
    }
}
