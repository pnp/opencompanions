#![allow(unsafe_code)]
//! Native question, rich-text answer and nonblocking Work IQ worker.

use super::app::{Input, Module};
use super::ask_text::RichText;
use super::chrome::{self, Child, Error, Font};
use super::palette::palette;
use super::window::Theme;
use crate::com::{Align, Canvas, TextStyle};
use alloc::string::String;
use companion::ask::{Conversation, MAX_PROMPT_BYTES, Status};
#[path = "ask_sources.rs"]
mod sources;
use core::ffi::CStr;
use core::ptr;
use sources::Sources;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{HDC, InvalidateRect};
use windows_sys::Win32::UI::Controls::EM_LIMITTEXT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, BN_KILLFOCUS, BN_SETFOCUS, DestroyWindow, EN_KILLFOCUS, EN_SETFOCUS,
    GetWindowTextLengthW, GetWindowTextW, IsWindow, SendMessageW, SetWindowTextW, WM_APP,
    WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_SETFONT,
};

const LABEL_ID: usize = 0x8100;
const PROMPT_ID: usize = 0x8101;
const ASK_ID: usize = 0x8102;
const NEW_ID: usize = 0x8103;
const STATUS_ID: usize = 0x8104;
const ANSWER_ID: usize = 0x8105;
const STARTER_ID: usize = 0x8110;
const STARTERS: [(&str, &str); 3] = [
    ("Prepare for today", "What meetings do I have today?"),
    (
        "Catch up on work",
        "Summarize recent discussions about project risks",
    ),
    (
        "Draft a team update",
        "Help me draft a team update about my recent work",
    ),
];
const RESULT: u32 = WM_APP + 0x82;
const NOTIFIED: u32 = WM_APP + 0x83;
type Answer = Result<companion::workiq::Reply, &'static str>;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Notice {
    #[default]
    None,
    Pending,
    Sent,
    Unavailable,
}

pub(crate) struct AskUi {
    parent: HWND,
    label: Child,
    prompt: Child,
    ask: Child,
    new: Child,
    status: Child,
    answer: RichText,
    sources: Sources,
    starters: [Child; 3],
    font: Font,
    dpi: u32,
    width: i32,
    height: i32,
    hover: HWND,
    conversation: Conversation,
    notice: Notice,
    #[cfg(all(feature = "native-auth", not(test)))]
    notification: Option<super::ask_notify::Pending>,
    #[cfg(feature = "native-auth")]
    gate: super::worker::AccountGate,
}

impl AskUi {
    #[cfg(test)]
    pub(super) fn fixture_conversation(&mut self) -> &mut Conversation {
        &mut self.conversation
    }

    fn layout(&mut self, width: u32, height: u32, dpi: u32) -> Result<(), Error> {
        if dpi == 0 {
            return Err(Error::Window);
        }
        self.width =
            i32::try_from(u64::from(width) * 96 / u64::from(dpi)).map_err(|_| Error::Window)?;
        self.height =
            i32::try_from(u64::from(height) * 96 / u64::from(dpi)).map_err(|_| Error::Window)?;
        if self.dpi != dpi {
            let font = Font::new(dpi)?;
            // SAFETY: The live edit is owned by this UI thread. The new font
            // remains owned by the view until it is replaced or destroyed.
            unsafe { SendMessageW(self.prompt.0, WM_SETFONT, font.0 as usize, 1) };
            // SAFETY: The answer shares the same owned font and UI-thread lifetime.
            unsafe { SendMessageW(self.answer.control.0, WM_SETFONT, font.0 as usize, 1) };
            self.sources.font(font.0);
            self.font = font;
            self.dpi = dpi;
        }
        self.place_controls()?;
        self.render_answer()
    }

    fn welcome(&self) -> bool {
        self.conversation.prompt().is_empty() && self.conversation.answer().is_empty()
    }

    fn starter_rect(&self, index: i32) -> [i32; 4] {
        let step = (self.width - 52) / 3;
        let left = 32 + index * step;
        [left, 302, left + step - 12, 340]
    }

    fn composer(&self) -> [i32; 4] {
        if self.welcome() {
            [32, 164, self.width - 32, 262]
        } else {
            [24, 56, self.width - 24, 128]
        }
    }

    fn place_controls(&mut self) -> Result<(), Error> {
        let right = self.width - 24;
        let dpi = self.dpi;
        let welcome = self.welcome();
        let [left, top, edge, bottom] = self.composer();
        chrome::place(
            self.label.0,
            dpi,
            left + 16,
            top + 8,
            edge - 84,
            top + 28,
            true,
        )?;
        chrome::place(
            self.prompt.0,
            dpi,
            left + 16,
            top + 32,
            edge - 84,
            top + 62,
            true,
        )?;
        chrome::place(
            self.ask.0,
            dpi,
            edge - 68,
            top + 28,
            edge - 12,
            top + 64,
            true,
        )?;
        chrome::place(self.new.0, dpi, right - 148, 12, right, 44, !welcome)?;
        chrome::place(self.status.0, dpi, 24, bottom + 8, right, bottom + 32, true)?;
        chrome::place(
            self.answer.control.0,
            dpi,
            36,
            bottom + 50,
            right - 12,
            self.sources.answer_bottom(self.height),
            !welcome,
        )?;
        for (control, index) in self.starters.iter().zip(0..3) {
            let [left, top, right, bottom] = self.starter_rect(index);
            chrome::place(control.0, dpi, left, top, right, bottom, welcome)?;
        }
        self.sources
            .layout(self.width, self.height, self.dpi, self.prompt.0)
    }

    fn submit(&mut self) -> Result<(), Error> {
        if self.retain_on_dismiss() {
            return Ok(());
        }
        // SAFETY: The edit is live on this thread. Reading does not dispatch
        // app work; the edit limit and the second check bound the allocation.
        let length = usize::try_from(unsafe { GetWindowTextLengthW(self.prompt.0) })
            .map_err(|_| Error::Window)?;
        if length > MAX_PROMPT_BYTES + 1 {
            return Err(Error::Window);
        }
        let mut text = alloc::vec![0_u16; length + 1];
        // SAFETY: The buffer has the advertised writable UTF-16 capacity.
        let written = unsafe {
            GetWindowTextW(
                self.prompt.0,
                text.as_mut_ptr(),
                i32::try_from(text.len()).map_err(|_| Error::Window)?,
            )
        };
        let written = usize::try_from(written).map_err(|_| Error::Window)?;
        self.conversation
            .submit(&String::from_utf16_lossy(&text[..written]));
        self.sources.clear_warning();
        #[cfg(feature = "native-auth")]
        self.start_question();
        self.feedback()
    }

    fn feedback(&mut self) -> Result<(), Error> {
        self.render_answer()?;
        self.status_changed()
    }

    fn status_changed(&mut self) -> Result<(), Error> {
        chrome::set_text(self.status.0, self.message())?;
        // SAFETY: Both controls belong to this UI thread. Disabled commands also
        // have model guards, including while notification delivery is pending.
        unsafe {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(
                self.ask.0,
                i32::from(!self.retain_on_dismiss()),
            );
            windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(
                self.new.0,
                i32::from(!self.retain_on_dismiss()),
            );
        }
        chrome::announce(self.status.0);
        self.place_controls()?;
        self.invalidate();
        Ok(())
    }

    fn receive_answer(&mut self, lparam: LPARAM) -> Result<(), Error> {
        // SAFETY: Only our worker (or synthetic UI fixture) posts Answer for RESULT.
        let result = unsafe { super::worker::take::<Answer>(lparam) };
        let accepted = self.conversation.complete(result);
        if accepted {
            self.sources.clear_warning();
        }
        #[cfg(feature = "native-auth")]
        if accepted {
            self.notify_completion();
        }
        #[cfg(not(feature = "native-auth"))]
        let _ = accepted;
        self.feedback()
    }

    fn receive_notice(&mut self, lparam: LPARAM) -> Result<(), Error> {
        // SAFETY: Only our delivery worker or a synthetic test owns this payload.
        let delivered = unsafe { super::worker::take::<Result<(), ()>>(lparam) };
        if self.notice == Notice::Pending {
            self.notice = if delivered.is_ok() {
                Notice::Sent
            } else {
                Notice::Unavailable
            };
            #[cfg(all(feature = "native-auth", not(test)))]
            {
                self.notification = None;
            }
            self.status_changed()?;
        }
        Ok(())
    }

    fn message(&self) -> &'static str {
        if let Some(message) = self.sources.warning() {
            return message;
        }
        match (self.conversation.status(), self.notice) {
            (Status::Answer, Notice::Pending) => {
                "Work IQ answered. Sending a Windows notification..."
            }
            (Status::Failed, Notice::Pending) => {
                "No answer received. Sending a Windows notification..."
            }
            (Status::Answer, Notice::Unavailable) => {
                "Work IQ answered. Windows notification unavailable"
            }
            (Status::Failed, Notice::Unavailable) => {
                "No answer received. Windows notification unavailable"
            }
            (Status::Ready, Notice::Unavailable) => {
                "Ready for Work IQ. Previous notification could not be cleared"
            }
            _ => self.conversation.status().message(),
        }
    }

    #[cfg(feature = "native-auth")]
    fn notify_completion(&mut self) {
        self.notice = Notice::Pending;
        #[cfg(not(test))]
        {
            let Ok(pending) =
                super::ask_notify::Pending::start(self.conversation.status() == Status::Answer)
            else {
                self.notice = Notice::Unavailable;
                return;
            };
            let waiting = pending.clone();
            self.notification = Some(pending);
            if !super::worker::start(self.parent, NOTIFIED, 0, move || waiting.wait()) {
                self.stop_notification();
                self.notice = Notice::Unavailable;
            }
        }
    }

    #[cfg(all(feature = "native-auth", not(test)))]
    fn stop_notification(&mut self) {
        let stopped = self
            .notification
            .take()
            .is_none_or(|pending| pending.cancel().is_ok());
        let cleared = super::ask_notify::clear().is_ok();
        if !stopped || !cleared {
            // SAFETY: This fixed diagnostic contains no account or task data.
            unsafe {
                windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringA(
                    c"Ask notification cleanup failed.".as_ptr().cast(),
                );
            }
        }
    }

    fn render_answer(&mut self) -> Result<(), Error> {
        let width = u32::try_from((self.width - 96).max(64)).map_err(|_| Error::Window)?;
        let sources = self.answer.set(self.conversation.answer(), width)?;
        self.sources.replace(sources)?;
        self.sources
            .theme(super::window::read_theme().map_err(|_| Error::Draw)?)?;
        self.place_controls()
    }

    #[cfg(test)]
    pub(super) fn fixture_theme(&self, theme: Theme) -> Result<(), Error> {
        self.sources.theme(theme)?;
        self.answer.theme(theme)
    }

    #[cfg(feature = "native-auth")]
    fn start_question(&mut self) {
        if !self.conversation.begin() {
            return;
        }
        let question = String::from(self.conversation.prompt());
        let context = self.conversation.context().map(String::from);
        let gate = self.gate.clone();
        if !super::worker::start(self.parent, RESULT, 0, move || {
            if !gate.is_current(0) {
                return Err("The Ask window was closed");
            }
            let token = super::token::acquire(companion::workiq::RESOURCE, &[])
                .map_err(|_| "Work IQ sign-in is unavailable. Close and reopen Ask")?;
            super::workiq_http::send(&token, &question, context.as_deref(), || {
                gate.is_current(0) && super::token::broker_usable()
            })
            .map_err(super::workiq_http::Error::message)
        }) {
            self.conversation
                .complete(Err("The Work IQ worker could not start"));
        }
    }

    fn reset(&mut self) -> Result<(), Error> {
        if self.retain_on_dismiss() {
            return Ok(());
        }
        #[cfg(all(feature = "native-auth", not(test)))]
        let cleared = self.notice == Notice::None || super::ask_notify::clear().is_ok();
        #[cfg(not(all(feature = "native-auth", not(test))))]
        let cleared = true;
        self.notice = if cleared {
            Notice::None
        } else {
            Notice::Unavailable
        };
        self.conversation.reset();
        // SAFETY: The edit is live and the literal is NUL-terminated.
        if unsafe { SetWindowTextW(self.prompt.0, windows_sys::w!("")) } == 0 {
            return Err(Error::Window);
        }
        // SAFETY: Focus stays in a live child owned by this UI thread.
        unsafe { SetFocus(self.prompt.0) };
        self.feedback()
    }

    fn invalidate(&self) {
        // SAFETY: The parent is live; a null rect invalidates its client area.
        unsafe { InvalidateRect(self.parent, ptr::null(), 0) };
    }
}

impl Drop for AskUi {
    fn drop(&mut self) {
        #[cfg(feature = "native-auth")]
        self.gate.advance(1);
        #[cfg(all(feature = "native-auth", not(test)))]
        if self.notice != Notice::None {
            self.stop_notification();
        }
        for child in [
            &self.label,
            &self.prompt,
            &self.ask,
            &self.new,
            &self.status,
            &self.starters[0],
            &self.starters[1],
            &self.starters[2],
        ] {
            // SAFETY: These children belong to this UI thread. Destroy them
            // before releasing their font, unless the parent already did so.
            unsafe {
                if IsWindow(child.0) != 0 {
                    DestroyWindow(child.0);
                }
            }
        }
    }
}

impl Module for AskUi {
    type Error = Error;

    fn create(parent: HWND, width: u32, height: u32, dpi: u32) -> Result<Self, Error> {
        let label = Child::label(parent, "Ask about your work", LABEL_ID, 0)?;
        let prompt = Child::search(parent, PROMPT_ID)?;
        let font = Font::new(dpi)?;
        let ask = Child::button(parent, "Ask", 0, ASK_ID)?;
        let new = Child::button(parent, "New conversation", 0, NEW_ID)?;
        let status = Child::label(parent, "Work IQ is not connected", STATUS_ID, 0)?;
        let answer = RichText::new(parent, ANSWER_ID)?;
        let sources = Sources::new(parent)?;
        let starters = [
            Child::button(parent, STARTERS[0].0, 0, STARTER_ID)?,
            Child::button(parent, STARTERS[1].0, 0, STARTER_ID + 1)?,
            Child::button(parent, STARTERS[2].0, 0, STARTER_ID + 2)?,
        ];
        let mut view = Self {
            parent,
            label,
            prompt,
            ask,
            new,
            status,
            answer,
            sources,
            starters,
            font,
            dpi,
            width: 0,
            height: 0,
            hover: ptr::null_mut(),
            conversation: Conversation::default(),
            notice: Notice::None,
            #[cfg(all(feature = "native-auth", not(test)))]
            notification: None,
            #[cfg(feature = "native-auth")]
            gate: super::worker::AccountGate::new(0),
        };
        view.sources.font(view.font.0);
        // SAFETY: The view now owns all controls and their font. The extra
        // code unit lets the model reject oversized input instead of sending
        // a truncated question.
        unsafe {
            SendMessageW(view.prompt.0, EM_LIMITTEXT, MAX_PROMPT_BYTES + 1, 0);
            SendMessageW(view.prompt.0, WM_SETFONT, view.font.0 as usize, 1);
            SendMessageW(view.answer.control.0, WM_SETFONT, view.font.0 as usize, 1);
        }
        #[cfg(feature = "native-auth")]
        view.conversation.connect();
        view.layout(width, height, dpi)?;
        view.feedback()?;
        Ok(view)
    }

    fn parent_window(&self) -> HWND {
        self.parent
    }

    fn initial_focus(&self) -> HWND {
        self.prompt.0
    }

    fn handles(message: u32, _: WPARAM) -> bool {
        matches!(message, RESULT | NOTIFIED)
    }

    fn handle(&mut self, input: Input) -> Result<(), Error> {
        if self.sources.handle(&input)? {
            self.status_changed()?;
            return Ok(());
        }
        match input {
            Input::Layout(width, height, dpi) => self.layout(width, height, dpi)?,
            Input::Command {
                notification: BN_SETFOCUS | BN_KILLFOCUS | EN_SETFOCUS | EN_KILLFOCUS,
                control,
                ..
            } if [self.prompt.0, self.ask.0, self.new.0, self.answer.control.0]
                .contains(&control)
                || self.starters.iter().any(|child| child.0 == control)
                || self.sources.owns(control) =>
            {
                chrome::redraw_all(self.parent, false)?;
            }
            Input::Command {
                id,
                notification: BN_CLICKED,
                control,
            } if self.welcome() && (STARTER_ID..STARTER_ID + STARTERS.len()).contains(&id) => {
                let index = id - STARTER_ID;
                if self.starters[index].0 == control {
                    chrome::set_text(self.prompt.0, STARTERS[index].1)?;
                    // SAFETY: Focus returns to the live edit; choosing an example never submits.
                    unsafe { SetFocus(self.prompt.0) };
                    self.invalidate();
                }
            }
            Input::Command {
                id,
                notification,
                control,
            } if notification == BN_CLICKED
                && ((id == ASK_ID && control == self.ask.0)
                    || (id == PROMPT_ID && control == self.prompt.0)) =>
            {
                self.submit()?;
            }
            Input::Command {
                id: NEW_ID,
                notification: BN_CLICKED,
                control,
            } if control == self.new.0 => self.reset()?,
            Input::Invalidate => {
                self.sources
                    .theme(super::window::read_theme().map_err(|_| Error::Draw)?)?;
                self.answer
                    .theme(super::window::read_theme().map_err(|_| Error::Draw)?)?;
                self.invalidate();
            }
            Input::Hover(hwnd, leave) => {
                self.hover = if leave { ptr::null_mut() } else { hwnd };
                self.invalidate();
            }
            Input::Message {
                message: RESULT,
                lparam,
                ..
            } => {
                self.receive_answer(lparam)?;
            }
            Input::Message {
                message: NOTIFIED,
                lparam,
                ..
            } => {
                self.receive_notice(lparam)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn discard(input: Input) {
        if let Input::Message {
            message: NOTIFIED,
            lparam,
            ..
        } = input
        {
            // SAFETY: This is the same single-owner payload contract as handle.
            let _ = unsafe { super::worker::take::<Result<(), ()>>(lparam) };
            return;
        }
        if let Input::Message {
            message: RESULT,
            lparam,
            ..
        } = input
        {
            // SAFETY: Same owned payload contract as handle; take exactly once.
            drop(unsafe { super::worker::take::<Answer>(lparam) });
        }
    }

    fn clear_search(&mut self) -> Result<bool, Error> {
        if self.retain_on_dismiss() {
            return Ok(false);
        }
        // SAFETY: The edit is a live child on this UI thread.
        if unsafe { GetWindowTextLengthW(self.prompt.0) } == 0 {
            return Ok(false);
        }
        self.reset()?;
        Ok(true)
    }

    fn paint(&self, canvas: &mut Canvas<'_>, theme: Theme, _: bool) {
        let colors = palette(theme);
        let right = self.width - 24;
        chrome::paint_header(canvas, theme, (None, "\u{e8bd}"), "Ask", right);
        if self.welcome() {
            canvas.text(
                "What can I help with?",
                [24, 64, right, 112],
                TextStyle::Hero,
                Align::Center,
                &colors.text,
            );
            canvas.text(
                "Answers from your Microsoft 365 work",
                [24, 120, right, 144],
                TextStyle::Body,
                Align::Center,
                &colors.text2,
            );
        } else {
            canvas.fill(
                [24, self.composer()[3] + 38, right, self.height - 40],
                12.0,
                &colors.card,
            );
        }
        let [left, top, edge, bottom] = self.composer();
        if !self.welcome()
            || self.notice == Notice::Unavailable
            || !matches!(
                self.conversation.status(),
                Status::Ready | Status::NotConnected
            )
        {
            canvas.text(
                self.message(),
                [24, bottom + 8, right, bottom + 32],
                TextStyle::Caption,
                Align::Leading,
                &colors.text2,
            );
        }
        canvas.text(
            if cfg!(feature = "native-auth") {
                "Questions can use Copilot Credits"
            } else {
                "Offline build - nothing is sent"
            },
            [24, self.height - 28, right, self.height - 8],
            TextStyle::Caption,
            Align::Center,
            &colors.text2,
        );
        // SAFETY: Reads this thread's current focus handle.
        let focus = unsafe { GetFocus() };
        let (_, stroke) = chrome::field_colors(theme, focus == self.prompt.0);
        let fill = chrome::search_fill(theme, focus == self.prompt.0);
        canvas.fill([left, top, edge, bottom], 18.0, &fill);
        canvas.stroke([left, top, edge, bottom], 18.0, 1.0, &stroke);
        canvas.text(
            "Ask about your work",
            [left + 16, top + 8, edge - 84, top + 28],
            TextStyle::Caption,
            Align::Leading,
            &colors.text2,
        );
        if self.welcome() {
            canvas.text(
                "Work IQ",
                [left + 16, bottom - 32, edge - 84, bottom - 8],
                TextStyle::CaptionStrong,
                Align::Leading,
                &colors.text2,
            );
        }
        self.paint_buttons(canvas, theme, focus);
        self.sources.paint(canvas, theme, self.hover, focus);
    }

    fn redraw_all(parent: HWND, now: bool) -> Result<(), Error> {
        chrome::redraw_all(parent, now)
    }

    fn control_color(message: u32, dc: HDC, theme: Theme) -> Option<Result<LRESULT, Error>> {
        match message {
            WM_CTLCOLOREDIT => Some(chrome::edit_brush(dc, theme)),
            WM_CTLCOLORBTN | WM_CTLCOLORSTATIC => Some(Ok(chrome::hollow_brush())),
            _ => None,
        }
    }

    fn start(_: HWND) -> bool {
        true
    }

    fn retain_on_dismiss(&self) -> bool {
        self.conversation.status() == Status::Busy || self.notice == Notice::Pending
    }

    fn describe(_: Error) -> &'static CStr {
        c"The Ask window could not be updated."
    }

    fn has_content(&self) -> bool {
        true
    }
}

impl AskUi {
    fn paint_buttons(&self, canvas: &mut Canvas<'_>, theme: Theme, focus: HWND) {
        let colors = palette(theme);
        let right = self.width - 24;
        let [_, top, edge, _] = self.composer();
        let mut buttons = [
            (
                self.ask.0,
                "Ask",
                [edge - 68, top + 28, edge - 12, top + 64],
            ),
            (self.new.0, "New conversation", [right - 148, 12, right, 44]),
            (self.starters[0].0, STARTERS[0].0, self.starter_rect(0)),
            (self.starters[1].0, STARTERS[1].0, self.starter_rect(1)),
            (self.starters[2].0, STARTERS[2].0, self.starter_rect(2)),
        ];
        if self.welcome() {
            buttons[1].0 = ptr::null_mut();
        } else {
            for button in &mut buttons[2..] {
                button.0 = ptr::null_mut();
            }
        }
        for (control, text, rect) in buttons {
            if control.is_null() {
                continue;
            }
            let primary = control == self.ask.0;
            let fill = match (primary, self.hover == control) {
                (true, true) => &colors.fill_hover,
                (true, false) => &colors.fill,
                (false, true) => &colors.card_hover,
                (false, false) => &colors.card,
            };
            canvas.fill(rect, 18.0, fill);
            canvas.stroke(rect, 18.0, 1.0, &colors.divider);
            canvas.text(
                text,
                rect,
                TextStyle::BodyStrong,
                Align::Center,
                if primary {
                    &colors.on_fill
                } else {
                    &colors.text
                },
            );
            if focus == control {
                let [left, top, right, bottom] = rect;
                canvas.stroke(
                    [left - 2, top - 2, right + 2, bottom + 2],
                    6.0,
                    2.0,
                    &colors.text,
                );
            }
        }
    }
}
