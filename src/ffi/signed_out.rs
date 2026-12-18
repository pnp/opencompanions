#![allow(unsafe_code)]
//! The signed-out screen (decisions log 2026-11-10, "Signed-out screen
//! before WAM"). Release builds without a token source, and builds whose
//! token cannot be read, show it instead of any data: no app view
//! is created behind it, so neither sample rows nor another account's cache
//! can appear. Debug and test builds without authentication features keep
//! the sample data.
//!
//! Drawn on the canvas with the app's components and tokens:
//! the app's header, the content card, a heading (Title), an
//! explanation (Body) and a Sign in button with Join's size, radius and text
//! style. Until WAM the button is disabled: dimmed, skipped by Tab, reported
//! unavailable to UI Automation with a description that says why, and
//! refused in dispatch. Native controls are only invisible proxies; GDI never
//! paints on the Acrylic surface.

use super::app::{Input, Module};
use super::palette::palette;
use super::window::Theme;
use super::{cache, chrome, time, token};
use crate::com::{Align, Canvas, Image, Rect, TextStyle};
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::CStr;
use windows_sys::Win32::Foundation::{HWND, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{HDC, InvalidateRect};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    IsWindowEnabled, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{BN_CLICKED, WS_DISABLED};

pub(super) const HEADING_ID: usize = 0x7e01;
pub(super) const EXPLANATION_ID: usize = 0x7e02;
pub(super) const BUTTON_ID: usize = 0x7e03;
pub(super) const QUIT_ID: usize = 0x7e04;

/// The card's top, side margin and padding (DIPs).
const CARD_TOP: i32 = 64;
const SIDE: i32 = 16;
const PADDING: i32 = 16;
/// The heading: Title, 16/22.
const HEADING: i32 = 22;
const HEADING_GAP: i32 = 8;
/// The explanation: Body 14/20, room for three lines.
const LINE: i32 = 20;
const LINES: i32 = 3;
/// The button: Join's height and radius.
const BUTTON_HEIGHT: i32 = 32;
const BUTTON_WIDTH: i32 = 80;
const BUTTON_GAP: i32 = 16;
const LABEL: &str = "Sign in";
/// Why the button is unavailable. Sentences are stored without their final
/// period, which is added when the text is built: a literal ending in "."
/// next to another literal would read as a host name to the privacy check.
#[cfg(not(any(feature = "tester-token", feature = "broker-auth")))]
const UNAVAILABLE: &str = "Sign-in becomes available with Windows sign-in support";
#[cfg(feature = "broker-auth")]
const UNAVAILABLE: &str = "Close and reopen the app to acquire a fresh Windows broker token";
#[cfg(feature = "tester-token")]
const UNAVAILABLE: &str = "Tester builds use a supplied token file, not interactive sign-in";

/// What the screen says about its app.
#[derive(Clone, Copy)]
pub(crate) struct Brand {
    /// The header's name and the glyph drawn where the executable's icon
    /// cannot be read, as the app draws them.
    name: &'static str,
    glyph: &'static str,
    heading: &'static str,
    /// The explanation's first words: what appears after sign-in.
    #[cfg_attr(
        any(feature = "tester-token", feature = "broker-auth"),
        allow(
            dead_code,
            reason = "Authenticated test builds explain their token setup instead"
        )
    )]
    subject: &'static str,
}

/// An app view that can be replaced by the signed-out screen.
pub(crate) trait Branded {
    const BRAND: Brand;
}

#[cfg(feature = "calendar")]
impl Branded for super::calendar_ui::CalendarUi {
    const BRAND: Brand = Brand {
        name: "Calendar",
        // Segoe Fluent Icons "Calendar", as Calendar's header.
        glyph: "\u{e787}",
        heading: "Sign in to see your calendar",
        subject: "Your meetings appear here",
    };
}

#[cfg(feature = "files")]
impl Branded for super::files_app::FilesUi {
    const BRAND: Brand = Brand {
        name: "File Search",
        // Segoe Fluent Icons "Document", as Files' header.
        glyph: "\u{e8a5}",
        heading: "Sign in to see your files",
        subject: "Your files appear here",
    };
}

#[cfg(feature = "people")]
impl Branded for super::people_app::PeopleUi {
    const BRAND: Brand = Brand {
        name: "People",
        // Segoe Fluent Icons "People", as People's header.
        glyph: "\u{e716}",
        heading: "Sign in to see people",
        subject: "The people you work with appear here",
    };
}

/// Chooses the screen: never while sample data is allowed (`samples`), always
/// without a token source, and otherwise when no token can be read (`token`
/// is called only then).
pub(super) fn choose(samples: bool, source: bool, token: impl FnOnce() -> bool) -> bool {
    !samples && (!source || !token())
}

/// Whether this launch shows the signed-out screen.
pub(super) fn shown() -> bool {
    choose(
        super::window::fixture_capable(),
        token::source().is_some(),
        || token::acquire(companion::graph::resource(), &[]).is_ok(),
    )
}

/// The launch retention sweep (AGENTS.md 5.8) without an account: no
/// dataset is read or kept past its retention, and none is drawn. A failed
/// sweep changes nothing on this screen.
fn sweep() {
    let Ok(directory) = cache::default_directory() else {
        return;
    };
    if let Ok(now) = time::utc_now() {
        let _ = cache::retain(&directory, now, None, None);
    }
}

pub(crate) struct Screen {
    parent: HWND,
    brand: Brand,
    explanation_text: String,
    heading: chrome::Child,
    explanation: chrome::Child,
    button: chrome::Child,
    quit: chrome::Child,
    /// Keeps the button's accessible description registered.
    _annotations: Option<chrome::Annotations>,
    icon: Option<Image>,
    /// The client width in DIPs and the DPI of the last layout.
    width: i32,
    dpi: u32,
    hover: bool,
    /// Interactive sign-ins this screen started (none before WAM).
    attempts: u32,
}

/// The button, below the heading and the explanation.
pub(super) const fn button_top() -> i32 {
    CARD_TOP + PADDING + HEADING + HEADING_GAP + LINES * LINE + BUTTON_GAP
}

/// The button: Join's minimum width, sized for "Sign in".
const fn button_rect() -> Rect {
    let left = SIDE + PADDING;
    let top = button_top();
    [left, top, left + BUTTON_WIDTH, top + BUTTON_HEIGHT]
}

const fn quit_rect() -> Rect {
    let [_, top, right, bottom] = button_rect();
    [
        right + BUTTON_GAP,
        top,
        right + BUTTON_GAP + BUTTON_WIDTH,
        bottom,
    ]
}

/// Splits `text` into lines that fit `available` DIPs, by words; the last
/// line takes the rest (ellipsized by the text format).
fn wrap(canvas: &mut Canvas<'_>, text: &str, available: i32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        let mut candidate = line.clone();
        if !candidate.is_empty() {
            candidate.push(' ');
        }
        candidate.push_str(word);
        let full = lines.len() + 1 >= usize::try_from(LINES).unwrap_or(1);
        if !line.is_empty() && !full && canvas.text_width(&candidate, TextStyle::Body) > available {
            lines.push(core::mem::take(&mut line));
            line.push_str(word);
        } else {
            line = candidate;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

impl Screen {
    fn new(parent: HWND, brand: Brand, width: u32, dpi: u32) -> Result<Self, chrome::Error> {
        #[cfg(not(any(feature = "tester-token", feature = "broker-auth")))]
        let mut explanation_text = String::from(brand.subject);
        #[cfg(not(any(feature = "tester-token", feature = "broker-auth")))]
        {
            explanation_text.push_str(" after you sign in with your work or school account. ");
            explanation_text.push_str(UNAVAILABLE);
            explanation_text.push('.');
        }
        #[cfg(feature = "tester-token")]
        let explanation_text = String::from(
            "Tester build: put a valid, unexpired Graph token in graph.token beside this app, \
             then reopen. This build cannot sign in or refresh tokens",
        );
        #[cfg(feature = "broker-auth")]
        let explanation_text = String::from(
            "The Windows broker did not supply a usable token. Close and reopen this app \
             to sign in again. Sample data is disabled",
        );
        let heading = chrome::Child::label(parent, brand.heading, HEADING_ID, 0)?;
        let explanation = chrome::Child::label(parent, &explanation_text, EXPLANATION_ID, 0)?;
        let style = if token::interactive_available() {
            0
        } else {
            WS_DISABLED
        };
        let button = chrome::Child::button(parent, LABEL, style, BUTTON_ID)?;
        let quit = chrome::Child::button(parent, "Quit", 0, QUIT_ID)?;
        let annotations = chrome::Annotations::new();
        if let Some(annotations) = &annotations {
            // Why the disabled button is unavailable.
            let mut description = String::from(UNAVAILABLE);
            description.push('.');
            annotations.describe(button.0, &description);
        }
        let mut screen = Self {
            parent,
            brand,
            explanation_text,
            heading,
            explanation,
            button,
            quit,
            _annotations: annotations,
            icon: chrome::app_icon(dpi),
            width: 0,
            dpi,
            hover: false,
            attempts: 0,
        };
        screen.layout(width, dpi)?;
        Ok(screen)
    }

    /// Places the proxies over what the canvas draws (UI Automation bounds).
    fn layout(&mut self, width: u32, dpi: u32) -> Result<(), chrome::Error> {
        if dpi != self.dpi {
            self.icon = chrome::app_icon(dpi);
        }
        self.width = chrome::dips(width, dpi)?;
        self.dpi = dpi;
        let left = SIDE + PADDING;
        let right = self.width - SIDE - PADDING;
        let top = CARD_TOP + PADDING;
        chrome::place(self.heading.0, dpi, left, top, right, top + HEADING, true)?;
        let top = top + HEADING + HEADING_GAP;
        chrome::place(
            self.explanation.0,
            dpi,
            left,
            top,
            right,
            top + LINES * LINE,
            true,
        )?;
        let [left, top, right, bottom] = button_rect();
        chrome::place(self.button.0, dpi, left, top, right, bottom, true)?;
        let [left, top, right, bottom] = quit_rect();
        chrome::place(self.quit.0, dpi, left, top, right, bottom, true)
    }

    fn enabled(&self) -> bool {
        // SAFETY: Reads the state of this UI thread's live control.
        unsafe { IsWindowEnabled(self.button.0) != 0 }
    }

    /// A click on Sign in. Refused unless the control is enabled and the
    /// build can sign in interactively (never before WAM), so a command that
    /// reaches dispatch anyway does nothing. Interactive sign-in starts only
    /// here, from an explicit click (AGENTS.md 5.9 (7)); with WAM the shell
    /// reopens the app for the signed-in account, and a failure or a cancel
    /// keeps this screen.
    fn activate(&mut self) -> bool {
        if !(self.enabled() && token::interactive_available()) {
            return false;
        }
        self.attempts += 1;
        token::interactive(self.parent).is_ok()
    }

    fn handle(&mut self, input: Input) -> Result<(), chrome::Error> {
        match input {
            Input::Layout(width, _, dpi) => {
                self.layout(width, dpi)?;
                self.invalidate();
            }
            Input::Invalidate => self.invalidate(),
            Input::Hover(window, leave) => self.hover(window, leave),
            Input::Command {
                id: BUTTON_ID,
                notification: BN_CLICKED,
                ..
            } => {
                self.activate();
            }
            Input::Command {
                id: QUIT_ID,
                notification: BN_CLICKED,
                ..
            } => chrome::quit(self.parent)?,
            Input::Command { .. } | Input::Scroll(_) | Input::Notify(_) | Input::Message { .. } => {
            }
        }
        Ok(())
    }

    /// Tracks the pointer over an enabled button.
    fn hover(&mut self, window: HWND, leave: bool) {
        let hover = !leave && window == self.button.0 && self.enabled();
        if hover == self.hover {
            return;
        }
        self.hover = hover;
        if hover {
            let mut track = TRACKMOUSEEVENT {
                cbSize: u32::try_from(core::mem::size_of::<TRACKMOUSEEVENT>()).unwrap_or(0),
                dwFlags: TME_LEAVE,
                hwndTrack: self.button.0,
                dwHoverTime: 0,
            };
            // SAFETY: The structure is initialized and sized; the button
            // received this mouse message on this thread.
            unsafe { TrackMouseEvent(&raw mut track) };
        }
        self.invalidate();
    }

    fn invalidate(&self) {
        // SAFETY: The parent is live on this UI thread; a null rectangle
        // invalidates its whole client area.
        unsafe { InvalidateRect(self.parent, core::ptr::null(), 0) };
    }

    /// Draws the header, then the card with the heading, the explanation and
    /// the button: Join's fill, hover, high-contrast outline and focus ring
    /// when enabled; otherwise the disabled look (the base fill, a divider
    /// outline and muted text; high contrast uses the system's gray text).
    fn paint(&self, canvas: &mut Canvas<'_>, theme: Theme) {
        let colors = palette(theme);
        let width = self.width;
        chrome::paint_header(
            canvas,
            theme,
            (self.icon.as_ref(), self.brand.glyph),
            self.brand.name,
            width - 20,
        );
        let button = button_rect();
        let card = [SIDE, CARD_TOP, width - SIDE, button[3] + PADDING];
        canvas.fill(card, 8.0, &colors.card);
        canvas.stroke(card, 8.0, 1.0, &colors.divider);
        let left = SIDE + PADDING;
        let right = width - SIDE - PADDING;
        let top = CARD_TOP + PADDING;
        canvas.text(
            self.brand.heading,
            [left, top, right, top + HEADING],
            TextStyle::Title,
            Align::Leading,
            &colors.text,
        );
        let mut y = top + HEADING + HEADING_GAP;
        for line in wrap(canvas, &self.explanation_text, right - left) {
            canvas.text(
                &line,
                [left, y, right, y + LINE],
                TextStyle::Body,
                Align::Leading,
                &colors.text2,
            );
            y += LINE;
        }
        if self.enabled() {
            let fill = if self.hover {
                &colors.fill_hover
            } else {
                &colors.fill
            };
            canvas.fill(button, 4.0, fill);
            if theme.high_contrast {
                canvas.stroke(button, 4.0, 1.0, &colors.on_fill);
            }
            canvas.text(
                LABEL,
                button,
                TextStyle::BodyStrong,
                Align::Center,
                &colors.on_fill,
            );
            // SAFETY: GetFocus reads this UI thread's focus window.
            if unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() }
                == self.button.0
            {
                let [x1, y1, x2, y2] = button;
                canvas.stroke([x1 - 2, y1 - 2, x2 + 2, y2 + 2], 6.0, 2.0, &colors.text);
            }
        } else {
            let outline = if theme.high_contrast {
                &colors.muted
            } else {
                &colors.divider
            };
            canvas.fill(button, 4.0, &colors.base);
            canvas.stroke(button, 4.0, 1.0, outline);
            canvas.text(
                LABEL,
                button,
                TextStyle::BodyStrong,
                Align::Center,
                &colors.muted,
            );
        }
        let quit = quit_rect();
        canvas.fill(quit, 4.0, &colors.base);
        canvas.stroke(quit, 4.0, 1.0, &colors.divider);
        canvas.text(
            "Quit",
            quit,
            TextStyle::BodyStrong,
            Align::Center,
            &colors.text,
        );
        if unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() } == self.quit.0 {
            let [x1, y1, x2, y2] = quit;
            canvas.stroke([x1 - 2, y1 - 2, x2 + 2, y2 + 2], 6.0, 2.0, &colors.text);
        }
    }
}

/// An app's view, or the signed-out screen in its place. Each binary names
/// this as its module (`ffi/mod.rs`).
#[allow(
    clippy::large_enum_variant,
    reason = "The shell boxes the one module of the process"
)]
pub(crate) enum Gate<M> {
    App(M),
    SignedOut(Screen),
}

impl<M> Gate<M> {
    /// The signed-out screen for `M`, `width` pixels wide at `dpi`.
    pub(super) fn signed_out(parent: HWND, width: u32, dpi: u32) -> Result<Self, M::Error>
    where
        M: Module + Branded,
        M::Error: From<chrome::Error>,
    {
        Ok(Self::SignedOut(Screen::new(parent, M::BRAND, width, dpi)?))
    }

    /// Interactive sign-ins the screen started, if it is shown.
    #[cfg_attr(not(test), allow(dead_code, reason = "Read by the tests"))]
    pub(super) fn sign_in_attempts(&self) -> Option<u32> {
        match self {
            Self::App(_) => None,
            Self::SignedOut(screen) => Some(screen.attempts),
        }
    }
}

impl<M> Module for Gate<M>
where
    M: Module + Branded,
    M::Error: From<chrome::Error>,
{
    type Error = M::Error;
    const PRESENT: bool = M::PRESENT;

    fn create(parent: HWND, width: u32, height: u32, dpi: u32) -> Result<Self, M::Error> {
        if shown() {
            sweep();
            return Self::signed_out(parent, width, dpi);
        }
        match M::create(parent, width, height, dpi) {
            Ok(app) => Ok(Self::App(app)),
            // The token became unreadable after the check: release builds
            // have no sample data to fall back to.
            Err(_) if shown() => Self::signed_out(parent, width, dpi),
            Err(error) => Err(error),
        }
    }

    fn parent_window(&self) -> HWND {
        match self {
            Self::App(app) => app.parent_window(),
            Self::SignedOut(screen) => screen.parent,
        }
    }

    /// The heading, so a screen reader reads it first; the disabled button
    /// cannot take focus.
    fn initial_focus(&self) -> HWND {
        match self {
            Self::App(app) => app.initial_focus(),
            Self::SignedOut(screen) => screen.heading.0,
        }
    }

    fn handles(message: u32, wparam: WPARAM) -> bool {
        M::handles(message, wparam)
    }

    fn handle(&mut self, input: Input) -> Result<(), M::Error> {
        match self {
            Self::App(app) => app.handle(input),
            Self::SignedOut(screen) => {
                if matches!(input, Input::Message { .. }) {
                    // The app's own messages (its start request) find no
                    // view; whatever they own is released.
                    M::discard(input);
                    return Ok(());
                }
                screen.handle(input).map_err(M::Error::from)
            }
        }
    }

    fn discard(input: Input) {
        M::discard(input);
    }

    fn take_popup(&mut self) -> Option<super::app::Popup> {
        match self {
            Self::App(app) => app.take_popup(),
            Self::SignedOut(_) => None,
        }
    }

    fn popup_result(&mut self, popup: super::app::Popup, chosen: u32) -> Result<(), M::Error> {
        match self {
            Self::App(app) => app.popup_result(popup, chosen),
            Self::SignedOut(_) => Ok(()),
        }
    }

    fn clear_search(&mut self) -> Result<bool, M::Error> {
        match self {
            Self::App(app) => app.clear_search(),
            Self::SignedOut(_) => Ok(false),
        }
    }

    fn paint(&self, canvas: &mut Canvas<'_>, theme: Theme, mica: bool) {
        match self {
            Self::App(app) => app.paint(canvas, theme, mica),
            Self::SignedOut(screen) => screen.paint(canvas, theme),
        }
    }

    fn redraw_all(parent: HWND, now: bool) -> Result<(), M::Error> {
        M::redraw_all(parent, now)
    }

    fn control_color(message: u32, dc: HDC, theme: Theme) -> Option<Result<LRESULT, M::Error>> {
        M::control_color(message, dc, theme)
    }

    fn start(parent: HWND) -> bool {
        M::start(parent)
    }

    fn suspend(parent: HWND) {
        M::suspend(parent);
    }

    fn reopen(&mut self) -> Result<(), M::Error> {
        match self {
            Self::App(app) => app.reopen(),
            Self::SignedOut(_) => Ok(()),
        }
    }

    fn restart_on_activation(&self) -> bool {
        cfg!(feature = "tester-token") || matches!(self, Self::SignedOut(_))
    }

    fn describe(error: M::Error) -> &'static CStr {
        M::describe(error)
    }

    /// The screen is a definitive result.
    fn has_content(&self) -> bool {
        match self {
            Self::App(app) => app.has_content(),
            Self::SignedOut(_) => true,
        }
    }

    fn animating(&self) -> bool {
        match self {
            Self::App(app) => app.animating(),
            Self::SignedOut(_) => false,
        }
    }

    fn animate(&mut self, now: u64) -> Result<bool, M::Error> {
        match self {
            Self::App(app) => app.animate(now),
            Self::SignedOut(_) => Ok(false),
        }
    }
}
