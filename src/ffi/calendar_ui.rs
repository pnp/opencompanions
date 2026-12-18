#![allow(unsafe_code)]

#[path = "calendar_ui_actions.rs"]
mod actions;
#[path = "calendar_ui_card.rs"]
mod card;
#[path = "calendar_ui_details.rs"]
mod details;
#[path = "calendar_ui_dispatch.rs"]
mod dispatch;
#[path = "calendar_ui_interaction.rs"]
mod interaction;
#[path = "calendar_ui_layout.rs"]
mod layout;
#[path = "calendar_ui_live.rs"]
mod live_controller;
#[path = "calendar_ui_navigation.rs"]
mod navigation;
#[path = "calendar_ui_paint.rs"]
mod paint;
#[path = "calendar_ui_people.rs"]
mod people;
#[path = "calendar_ui_population.rs"]
mod population;
#[path = "calendar_ui_presence.rs"]
mod presence_controller;
#[path = "calendar_ui_status.rs"]
mod status;
#[path = "calendar_ui_summary.rs"]
mod summary;

use actions::{Action, ActionKind};
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use card::{card, row_detail};
use core::ptr;
use core::sync::atomic::{AtomicBool, Ordering};
use dispatch::Live;
use live_controller::ParticipantPhotos;
use paint::outlined;
use summary::Summary;

use companion::cache::File as StoreFile;
use companion::calendar::{
    self, Availability, Calendar, Date, DateTime, Event, Link, Response, SearchResults,
};
use companion::calendar_grid::{self, Placement, TodayControl};
use companion::motion::Scroll;
use companion::sync::WINDOW_DAYS;
use companion::text::push_decimal;
use companion::token;
use companion::url::AllowedUrl;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::Controls::NMHDR;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, IsWindowEnabled, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_DOWN, VK_END, VK_HOME, VK_NEXT, VK_PRIOR, VK_UP,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DLGC_WANTARROWS, GetCursorPos, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, KillTimer,
    PostMessageW, SendMessageW, SetTimer, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLORSTATIC,
    WM_DRAWITEM, WM_GETDLGCODE, WM_KEYDOWN, WM_LBUTTONUP, WM_NCDESTROY, WM_NOTIFY, WS_DISABLED,
};

use super::live;
#[cfg(test)]
use super::live::Outcome;
use super::worker;
use crate::com::{Align, Canvas, Color, Rect, TextStyle};
use companion::graph::{self, Cause, Failure};

use super::chrome::{self, Child, Font, diagnostic, dips, place, redraw_all, set_text, subclass};
use super::hour_list::HourList;
use super::palette::{Palette, palette, rgb};
use super::window::Theme;
use super::{cache, link, motion, search, time};

/// Separates the parts of a secondary line in every app.
pub(super) use super::chrome::SEPARATOR;

const SEARCH_LABEL_ID: usize = 102;
pub(super) const SEARCH_ID: usize = 103;
pub(super) const STATUS_ID: usize = 104;
pub(super) const GRID_ID: usize = 105;
pub(super) const ALL_DAY_ID: usize = 108;
/// The hour items (UI Automation); the naming label uses the next ID.
pub(super) const HOURS_ID: usize = 110;
/// The agenda's or the results' scroll proxy (UI Automation); the naming
/// label uses the next ID.
pub(super) const ROWS_ID: usize = 120;
/// `ROWS_ID`'s names in the agenda and in the search results.
const AGENDA_NAME: &str = "Agenda";
const RESULTS_NAME: &str = "Search results";
pub(super) const TODAY_ID: usize = 109;
/// The view button ("Day" or "Agenda"), which opens the view menu.
pub(super) const VIEW_ID: usize = 112;
/// The date heading, which opens and closes the month grid.
pub(super) const DATE_ID: usize = 113;
/// "See all results" below the quick results.
pub(super) const SEE_ALL_ID: usize = 114;
/// The search box's clear button (×).
pub(super) const CLEAR_SEARCH_ID: usize = 115;
/// "Back": closes the expanded meeting card (111 names the hour list).
pub(super) const CLOSE_ID: usize = 116;
/// The header's "More options" (the app menu).
pub(super) const MENU_ID: usize = 117;
pub(super) const SUMMARY_ID: usize = 118;
pub(super) const MORE_ATTENDEES_ID: usize = 124;
/// "Previous week" and "Next week" (`PREVIOUS_WEEK_ID + 1`).
pub(super) const PREVIOUS_WEEK_ID: usize = 106;
pub(super) const WEEK_ID: usize = 200;
pub(super) const EVENT_ID: usize = 300;
pub(super) const ACTION_ID: usize = 1000;
pub(super) const SCROLL_MESSAGE: u32 = 0x8002;

// Layout in device-independent pixels.
/// DIPs per hour: the companion timeline's 64 (32 per half-hour).
const HOUR: i32 = 64;
const GRID_PAD: i32 = 8;
const CONTENT: i32 = GRID_PAD * 2 + 24 * HOUR;
const MARGIN: i32 = 20;
const GUTTER: i32 = 48;
const SEARCH_TOP: i32 = 56;
/// The date heading and the view button, 16 below the search box.
const DATE_TOP: i32 = 104;
/// The weekday letters, 16 below the date row; the day numbers start 20
/// DIPs lower, and the panel 12 below them.
const WEEK_TOP: i32 = 152;
/// The status line's distance from the window's bottom edge (as in Files
/// and People); the panel ends 8 above it.
const STATUS_FROM_BOTTOM: i32 = 30;
/// The week arrows' width, inside the margins; the strip sits between them.
const ARROW: i32 = 24;
/// The month grid's row pitch.
const MONTH_ROW: i32 = 36;
/// Date buttons: six weeks for the month grid; the strip uses seven.
pub(super) const DAYS: usize = 42;
/// Agenda rows, day headings in the agenda, and search result rows.
const AGENDA_ROW: i32 = 52;
const HEADING_ROW: i32 = 36;
const RESULT_ROW: i32 = 64;
/// Search results shown before "See all results".
const QUICK_RESULTS: usize = 5;
/// Days fetched at once outside the store's window.
const OTHER_DAYS: i32 = 7;

fn range_retry_key(first: Date) -> usize {
    usize::try_from(first.days() + 719_468).unwrap_or_default()
}
/// The most agenda rows with events, so card IDs stay below `ACTION_ID`.
const MAX_AGENDA_CARDS: usize = 200;
/// The expanded card's header: title, time and place (or the date tile).
const CARD_HEADER: i32 = 80;
const FOOTER: i32 = 32;
const MIN_EVENT: i32 = 18;

#[cfg(any(test, debug_assertions))]
const FIXTURE: &str = include_str!(r"..\..\fixtures\calendar\agenda.json");

// Segoe Fluent Icons code points, drawn from the system font.
const ICON_CALENDAR: &str = "\u{e787}";
/// Segoe Fluent Icons "Contact".
const ICON_PERSON: &str = "\u{e77b}";
const ICON_VIDEO: &str = "\u{e714}";
const ICON_OPEN: &str = "\u{e8a7}";
const ICON_REPEAT: &str = "\u{e8ee}";
const ICON_CHECK: &str = "\u{e73e}";
const ICON_CLOSE: &str = "\u{e711}";
/// Segoe Fluent Icons "Back".
const ICON_BACK: &str = "\u{e72b}";
const ICON_MORE: &str = "\u{e712}";
const ICON_DOWN: &str = "\u{e70d}";
const ICON_UP: &str = "\u{e70e}";
/// Segoe Fluent Icons `CaretLeftSolid8` and `CaretRightSolid8`.
const ICON_CARETS: [&str; 2] = ["\u{edd9}", "\u{edda}"];
/// Segoe Fluent Icons `CalendarDay` and `List` for the view button.
const ICON_DAY: &str = "\u{e8bf}";
const ICON_AGENDA: &str = "\u{ea37}";
/// Segoe Fluent Icons "Link".
const ICON_LINK: &str = "\u{e71b}";
const ICON_HELP: &str = "\u{e9ce}";

#[derive(Clone, Copy, Debug)]
pub enum Error {
    Clock,
    Window,
    RetryTimer,
    Draw,
    Search,
}

impl From<chrome::Error> for Error {
    fn from(error: chrome::Error) -> Self {
        match error {
            chrome::Error::Window => Self::Window,
            chrome::Error::Draw => Self::Draw,
        }
    }
}

struct Weekday {
    date: Date,
    short_name: String,
    number: String,
    window: Child,
}

struct Card {
    placement: Placement,
    /// The event's time ("9:00 AM - 10:00 AM" or "All day").
    time: String,
    detail: String,
    blocked: String,
    window: Child,
}

/// The day grid or the agenda (docs/visual-spec.md, Calendar "Day ∨").
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum View {
    Day,
    Agenda,
}

/// One row of the agenda or of the search results.
struct ListRow {
    /// The event's card, or `None` for a day heading or a note.
    card: Option<usize>,
    /// A heading's text, an agenda row's start time, or a result's month.
    label: String,
    /// A result's day of the month, for its date tile.
    day: String,
    /// A day heading (else a note such as "No events" when `card` is None).
    heading: bool,
    /// In list coordinates; a row beyond the quick results has height 0.
    top: i32,
    height: i32,
}

/// The selection and keyboard focus before a rebuild (`CalendarUi::keep`).
struct Kept {
    /// The selected event, found again by `same_identity`.
    event: Option<Event>,
    on_card: bool,
    /// The action (by slot) or "Back" that had focus.
    on_action: Option<usize>,
    on_back: bool,
}

#[derive(Clone, Copy)]
struct Layout {
    width: i32,
    height: i32,
    lane: bool,
    /// The panel behind the day grid or the agenda.
    panel_top: i32,
    panel_bottom: i32,
    grid_top: i32,
    grid_bottom: i32,
}

impl Layout {
    const fn inner_left() -> i32 {
        MARGIN
    }

    const fn inner_right(self) -> i32 {
        self.width - MARGIN
    }

    const fn viewport(self) -> i32 {
        self.grid_bottom - self.grid_top
    }

    /// The status line, at the bottom like Files' and People's.
    const fn status(self) -> Rect {
        let top = self.height - STATUS_FROM_BOTTOM;
        rect(MARGIN + 4, top, self.width - MARGIN, top + 16)
    }
}

/// Waits this long after typing stops before searching Graph.
pub(super) const SEARCH_TIMER: usize = 1;
const SEARCH_DELAY_MS: u32 = 400;
/// Progress text waits this long, so a fast answer never flashes it
/// (docs/ux-spec.md "Loading delay"; the same rule as Files and People).
pub(super) const PROGRESS_TIMER: usize = 2;
pub(super) const SUMMARY_TIMER: usize = 3;
pub(super) const PRESENCE_TIMER: usize = presence_controller::TIMER;
const PROGRESS_DELAY_MS: u32 = 50;

#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent view states: card, month grid, results, progress, photo, account check"
)]
pub(crate) struct CalendarUi {
    parent: HWND,
    retries: super::app::Retries,
    cards: Vec<Card>,
    search_label: Child,
    /// The header's "…" app menu button.
    app_menu: super::settings::Menu,
    /// The signed-in user's photo for the header, once fetched (live).
    photo: Option<crate::com::Image>,
    participants: Option<ParticipantPhotos>,
    participant_generation: usize,
    participant_gate: super::worker::AccountGate,
    #[cfg(test)]
    participant_identity_for_test: Option<(String, String)>,
    /// The signed-in user's initials (token claims) while no photo shows.
    monogram: Option<chrome::Monogram>,
    /// The app's own icon (resource 1) for the header; the glyph without it.
    app_icon: Option<crate::com::Image>,
    /// The self-photo cache was checked since this window last reopened.
    photo_asked: bool,
    /// A self-photo cache check or request is still in flight.
    photo_in_flight: bool,
    search: Child,
    /// "Clear search", shown while the search box has text.
    clear: Child,
    status_control: Child,
    summary: Summary,
    /// The date buttons: the strip's week, or the month grid's six weeks.
    week: Vec<Weekday>,
    /// The strip's first day, or the first day of the month grid's month.
    anchor: Date,
    /// The month grid is open instead of the week strip.
    month: bool,
    /// The user's first day of the week, from 0 for Monday.
    first_weekday: u8,
    view: View,
    /// The date heading ("Wednesday, September 4 ∨").
    date_button: Child,
    view_button: Child,
    /// "Previous week" and "Next week" (or month).
    arrows: [Child; 2],
    /// The agenda's or the results' rows, and their total height.
    rows: Vec<ListRow>,
    content: i32,
    /// "See all results" was chosen for the current results.
    see_all: bool,
    see_all_button: Child,
    all_day: Child,
    grid: Child,
    /// The grid's hours as list items, with the Scroll pattern.
    hour_list: HourList,
    /// The agenda's or the results' Scroll pattern: one item spanning the
    /// rows, so UI Automation scrolls the list modes as it scrolls the hours.
    row_list: HourList,
    /// The name `row_list` currently has.
    row_name: &'static str,
    /// "Today": shown as a button only while another day is selected.
    today: Child,
    /// "Back" at the expanded card's start, before its actions.
    close: Child,
    /// In visual and tab order: Join, Open in Outlook, Copy link.
    buttons: [Action; 3],
    attendees: people::AttendeeList,
    hours: Vec<String>,
    calendar: Option<Calendar>,
    /// Days outside the stored window, fetched from `other_first` for the
    /// month grid (live mode, memory only); `None` while loading.
    other_calendar: Option<Calendar>,
    other_first: Option<Date>,
    other_failure: Option<Cause>,
    /// The fetched days' loading note waited its 50 ms.
    other_due: bool,
    /// This session's account check passed: a refresh confirmed the
    /// account (live), or the fixture loaded. Until then nothing offers
    /// actions (AGENTS.md 5.3).
    confirmed: bool,
    /// The last refresh failed: the text stays, the actions don't.
    failed: bool,
    clock: time::Clock,
    selected_date: Date,
    selected_event: Option<usize>,
    /// The selected event's card in a list (an event spanning days has a
    /// row on each); `None` means its first card.
    chosen_card: Option<usize>,
    /// The selected event's expanded card is open (activation); Escape or
    /// another selection closes it.
    expanded: bool,
    hover: HWND,
    date_label: String,
    grid_message: String,
    #[cfg_attr(
        not(any(test, debug_assertions)),
        allow(dead_code, reason = "Read by the fixture refresh only")
    )]
    directory: Option<Vec<u16>>,
    /// The agenda's state line (the status control's complete text).
    status: String,
    /// `status` is a loading text, set until the first agenda or failure.
    loading: bool,
    /// The 50 ms progress delay has passed.
    progress_due: bool,
    /// A one-off action result ("Link copied"), cleared by the next change.
    notice: Option<String>,
    /// Live Graph state; `None` shows the synthetic fixture.
    live: Option<Live>,
    /// Event Search results for the current query (the server tier, in
    /// Graph's order), shown after the local matches instead of the day.
    results: Option<SearchResults>,
    /// The shown results: the local tier (stored order), then the server
    /// tier without the events the local tier already lists.
    listed: Vec<Event>,
    /// How many of `listed` are local; `server_rows[n]` is the index in
    /// `results` of `listed[local + n]`.
    local: usize,
    server_rows: Vec<usize>,
    /// The state line while a live search is shown.
    search_status: String,
    /// Debug builds: the technical cause of the last failure.
    diagnostic: String,
    filter: Vec<u16>,
    dpi: u32,
    width: u32,
    height: u32,
    scroll: i32,
    /// The expanded day event and its independent scroll position.
    details: Option<(usize, i32)>,
    /// A wheel scroll gliding to its target (docs/ux-spec.md, "Motion").
    glide: Scroll,
    font: Font,
    /// Test-only fixed local time of day, applied to every clock read.
    #[cfg(test)]
    test_time: Option<(u8, u8)>,
}

/// The first day of `date`'s week, which starts on `first` (0 for Monday).
fn week_start(date: Date, first: u8) -> Option<Date> {
    let back = (date.weekday() + 7 - first % 7) % 7;
    date.add_days(-i32::from(back))
}

/// The first day of the month `offset` months from `date`'s.
fn month_start(date: Date, offset: i32) -> Option<Date> {
    let index = i32::from(date.year) * 12 + i32::from(date.month) - 1 + offset;
    Date::new(
        u16::try_from(index.div_euclid(12)).ok()?,
        u8::try_from(index.rem_euclid(12) + 1).ok()?,
        1,
    )
}

fn column(width: i32, index: usize, count: usize) -> Result<(i32, i32), Error> {
    if width <= 0 || count == 0 || index >= count {
        return Err(Error::Window);
    }
    let width = i64::from(width);
    let index = i64::try_from(index).map_err(|_| Error::Window)?;
    let count = i64::try_from(count).map_err(|_| Error::Window)?;
    let left = i32::try_from(width * index / count).map_err(|_| Error::Window)?;
    let right = i32::try_from(width * (index + 1) / count).map_err(|_| Error::Window)?;
    Ok((left, right))
}

const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    [left, top, right, bottom]
}

const fn inflate(value: Rect, by: i32) -> Rect {
    [value[0] - by, value[1] - by, value[2] + by, value[3] + by]
}

/// The day grid's hour and half-hour rules: hairlines in the text's own hue
/// at low alpha, the half-hour one barely there, so events, labels and the
/// now line carry the grid. High contrast uses its divider colour.
fn grid_rules(colors: &Palette, theme: Theme) -> (Color, Color) {
    if theme.high_contrast {
        return (colors.divider, colors.divider);
    }
    let ink = |alpha: f32| {
        let mut color = if theme.dark {
            rgb(0xff, 0xff, 0xff)
        } else {
            rgb(0x00, 0x00, 0x00)
        };
        color.alpha = alpha;
        color
    };
    if theme.dark {
        (ink(0.10), ink(0.04))
    } else {
        (ink(0.09), ink(0.035))
    }
}

// Independently chosen event tints: light surface, dark surface, accent.
const EVENT_COLORS: [[Color; 3]; 3] = [
    [
        rgb(0xe5, 0xf1, 0xfc),
        rgb(0x1c, 0x38, 0x50),
        rgb(0x0f, 0x6c, 0xbd),
    ],
    [
        rgb(0xfa, 0xe9, 0xf1),
        rgb(0x4b, 0x26, 0x39),
        rgb(0xbc, 0x4b, 0x7d),
    ],
    [
        rgb(0xf0, 0xe9, 0xfa),
        rgb(0x39, 0x2a, 0x4c),
        rgb(0x86, 0x55, 0xb9),
    ],
];

unsafe extern "system" fn container_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    id: usize,
    parent: usize,
) -> isize {
    if matches!(
        message,
        WM_DRAWITEM | WM_COMMAND | WM_NOTIFY | WM_CTLCOLORBTN | WM_CTLCOLORSTATIC
    ) {
        // SAFETY: Forwarding is synchronous, so message pointers stay valid.
        return unsafe { SendMessageW(parent as HWND, message, wparam, lparam) };
    }
    // SAFETY: Windows supplies the callback arguments for the current subclass.
    let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    if message == WM_NCDESTROY {
        // SAFETY: This is the same subclass identifier installed on this HWND.
        unsafe { RemoveWindowSubclass(hwnd, Some(container_proc), id) };
    }
    result
}

/// Set while an event proxy handles a left-button release, so its
/// `BN_CLICKED` is known to come from the mouse (Enter and Space must not
/// hit-test the pointer). The UI thread is the only user.
static MOUSE_CLICK: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn event_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    id: usize,
    parent: usize,
) -> isize {
    if message == WM_KEYDOWN
        && [VK_UP, VK_DOWN, VK_PRIOR, VK_NEXT, VK_HOME, VK_END]
            .iter()
            .any(|key| usize::from(*key) == wparam)
    {
        // SAFETY: The parent is the live calendar window; the message is scalar.
        if unsafe { PostMessageW(parent as HWND, SCROLL_MESSAGE, wparam, 0) } == 0 {
            diagnostic(c"OpenCompanion: unable to scroll the grid.".as_ptr().cast());
        }
        return 0;
    }
    let mouse = message == WM_LBUTTONUP;
    if mouse {
        MOUSE_CLICK.store(true, Ordering::Relaxed);
    }
    // SAFETY: Windows supplies the callback arguments for the current subclass.
    let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    if mouse {
        MOUSE_CLICK.store(false, Ordering::Relaxed);
    }
    if message == WM_GETDLGCODE {
        #[expect(
            clippy::cast_possible_wrap,
            reason = "The Win32 DLGC_WANTARROWS flag is 1 and fits in an isize"
        )]
        return result | DLGC_WANTARROWS as isize;
    }
    if message == WM_NCDESTROY {
        // SAFETY: This is the same subclass identifier installed on this HWND.
        unsafe { RemoveWindowSubclass(hwnd, Some(event_proc), id) };
    }
    result
}

/// The event in `calendar` that a search result names: the one event with
/// the result's identity (`iCalUId`) and its UTC start and end. A result
/// without an identity, or an identity more than one event carries, names
/// none, so no links, organizer or attendees are attached by look-alikes.
fn same_event<'a>(calendar: &'a Calendar, target: &Event) -> Option<&'a Event> {
    if target.uid.is_empty() {
        return None;
    }
    let mut found = calendar
        .events
        .iter()
        .filter(|event| event.uid == target.uid);
    let event = found.next()?;
    (found.next().is_none()
        && event.utc_start == target.utc_start
        && event.utc_end == target.utc_end)
        .then_some(event)
}

/// Whether two shown events are the same one, to keep selection and focus
/// on it across a rebuild (never to attach actions): the Graph ID, else the
/// identity, else (synthetic events without either) subject and times.
fn same_identity(first: &Event, second: &Event) -> bool {
    if !first.id.is_empty() && !second.id.is_empty() {
        first.id == second.id
    } else if !first.uid.is_empty() || !second.uid.is_empty() {
        first.uid == second.uid
    } else {
        first.subject == second.subject
            && first.utc_start == second.utc_start
            && first.utc_end == second.utc_end
    }
}

/// An agenda row's time on `date`: the start, "All day", or the end of an
/// event that began on an earlier day.
fn agenda_time(event: &Event, date: Date) -> Result<String, Error> {
    if event.all_day {
        return Ok("All day".to_string());
    }
    if event.start.date == date {
        return time::time(event.start).map_err(|_| Error::Clock);
    }
    if event.end.date == date {
        let mut label = String::from("Until ");
        label.push_str(&time::time(event.end).map_err(|_| Error::Clock)?);
        return Ok(label);
    }
    Ok("All day".to_string())
}

#[inline(never)]
fn page_notice(status: &str, calendar: Option<&Calendar>) -> String {
    let mut status = status.to_string();
    if calendar.is_some_and(|value| value.first_page_only) {
        status.push_str(" \u{b7} first page only");
    }
    status
}

/// "Previous week", the date buttons and "Next week", in tab order
/// (an arrow is disabled, so skipped, until a week with data lies that way).
fn week_controls(parent: HWND, date: Date) -> Result<([Child; 2], Vec<Weekday>), Error> {
    let previous = Child::button(parent, "Previous week", WS_DISABLED, PREVIOUS_WEEK_ID)?;
    let mut week = Vec::new();
    for index in 0..DAYS {
        week.push(Weekday {
            date,
            short_name: String::new(),
            number: String::new(),
            window: Child::button(parent, "Date", WS_DISABLED, WEEK_ID + index)?,
        });
    }
    let next = Child::button(parent, "Next week", WS_DISABLED, PREVIOUS_WEEK_ID + 1)?;
    Ok(([previous, next], week))
}

/// Selects live or fixture mode, runs the store's retention sweep, and reads
/// the cache for the first frame. In live mode that is the shared store, and
/// only when `sync.bin` names the token's account; fixture mode has its own
/// synthetic file. If the sweep cannot run, nothing cached is drawn.
#[expect(clippy::type_complexity, reason = "Constructor parts, used once")]
fn open_cache() -> Result<
    (
        Option<Live>,
        Option<Vec<u16>>,
        Option<Calendar>,
        String,
        Option<companion::token::Claims>,
    ),
    Error,
> {
    // A token selects live mode; only broker identity selects the store.
    let (claims, live) = match live::claims() {
        Ok(claims) => (Some(claims), true),
        Err(token::Error::Invalid) if !cfg!(feature = "tester-token") => (None, true),
        // Release and authenticated builds cannot fall back to samples.
        Err(token::Error::Unavailable) if super::window::fixture_capable() => (None, false),
        Err(_) => return Err(Error::Window),
    };
    let claims = super::net::display_claims(claims);
    let object = super::token::verified_object();
    let directory = cache::default_directory().ok();
    let reading = if live {
        StoreFile::Calendar
    } else {
        StoreFile::Fixture
    };
    let state = directory
        .as_deref()
        .map(|directory| {
            let now = time::utc_now().map_err(|_| cache::Error::Corrupt)?;
            cache::retain(directory, now, object.as_deref(), Some(reading))
        })
        .transpose();
    let unavailable = directory.is_none() || state.is_err();
    let state = state.ok().flatten();
    let loading = if live {
        "Loading calendar..."
    } else {
        "Loading synthetic fixture..."
    };
    // Nothing cached is drawn without a completed sweep; live data only for
    // the token's account (`stored_calendar`).
    let account = match (live, &object, &state) {
        (false, _, Some(_)) => Some(None),
        (true, Some(object), Some(_)) => Some(Some(object.as_str())),
        _ => None,
    };
    let (calendar, status) = match (&directory, account, time::current_zone()) {
        (Some(directory), Some(account), Ok(zone)) => {
            // The store holds UTC; it is shown in the current time zone.
            let times = calendar::from_utc(|utc| time::to_local_in(&zone, utc));
            match stored_calendar(directory, account, &times) {
                Ok(Some(calendar)) => {
                    let mut label = String::from("Cached ");
                    if let Some(refreshed) = calendar.cached_at {
                        label.push_str(&time::fetched(refreshed).map_err(|_| Error::Clock)?);
                    } else {
                        label.push_str("data; refresh incomplete");
                    }
                    label.push_str(" \u{b7} Refreshing; actions unavailable");
                    (Some(calendar), label)
                }
                Ok(None) => (None, loading.to_string()),
                Err(_) => (None, "Cache unavailable \u{b7} loading...".to_string()),
            }
        }
        _ if unavailable => (None, "Cache unavailable \u{b7} loading...".to_string()),
        _ => (None, loading.to_string()),
    };
    // The shown data belongs to the token's account; refreshes compare
    // their confirmed account with it.
    let live = live.then(|| Live::new(object.filter(|object| !object.is_empty())));
    Ok((live, directory, calendar, status, claims))
}

/// The stored calendar for the first frame: the synthetic fixture's file
/// (`account` `None`), or `calendar.bin` for `account`, read under the
/// store mutex together with the ownership check, so another process that
/// switches the store to another account after the launch sweep never has
/// its events drawn for this one.
pub(super) fn stored_calendar(
    directory: &[u16],
    account: Option<&str>,
    times: &calendar::TimeReader<'_>,
) -> Result<Option<Calendar>, cache::Error> {
    match account {
        None => cache::read_calendar(
            directory,
            StoreFile::Fixture,
            times,
            calendar::Source::Cache,
        ),
        Some(object) => Ok(cache::read_calendar_owned_position(
            directory,
            object,
            times,
            calendar::Source::Cache,
        )?
        .map(|(mut calendar, position)| {
            calendar.cached_at = position.synced.and_then(time::to_local);
            calendar
        })),
    }
}

/// The failure line. A request deferred by the shared throttle says until
/// when, in local time.
fn failure_text(cause: Cause) -> String {
    if let Cause::Deferred(utc) = cause {
        if let Some(local) = time::to_local(utc).and_then(|value| time::time(value).ok()) {
            let mut text = String::from("Microsoft Graph is busy until ");
            text.push_str(&local);
            return text;
        }
    }
    failure_label(graph::failure(cause)).to_string()
}

fn failure_label(failure: Failure) -> &'static str {
    match failure {
        Failure::SignedOut => "Sign-in required",
        Failure::NoAccess => "No access to this calendar",
        Failure::Busy => "Microsoft Graph is busy \u{b7} try again later",
        Failure::Offline => "Offline",
        Failure::Failed => "Couldn't refresh",
    }
}

impl CalendarUi {
    #[cfg(test)]
    pub(super) fn awaiting_account_confirmation(&self) -> bool {
        self.live.is_some() && self.calendar.is_none() && !self.confirmed
    }

    pub(super) fn parent_window(&self) -> HWND {
        self.parent
    }

    /// Whether an agenda (cached, fixture or live) is shown.
    #[cfg_attr(
        not(debug_assertions),
        allow(dead_code, reason = "Launch timing is logged by debug builds only")
    )]
    pub(super) const fn shows_content(&self) -> bool {
        self.calendar.is_some()
    }

    pub(super) fn search_window(&self) -> HWND {
        self.search.0
    }

    #[cfg(test)]
    pub(super) fn scroll_position(&self) -> i32 {
        self.scroll
    }

    #[cfg(test)]
    pub(super) fn account_tag(&self) -> usize {
        self.tag()
    }

    #[cfg(test)]
    pub(super) fn pending_retry_for_test(&self, slot: usize) -> bool {
        self.retries.pending(slot)
    }

    #[cfg(test)]
    pub(super) fn retry_deadline_for_test(&self, slot: usize) -> Option<i64> {
        self.retries.deadline(slot)
    }

    #[cfg(test)]
    pub(super) fn account_owner_for_test(&self) -> Option<&str> {
        self.live.as_ref().and_then(|live| live.owner.as_deref())
    }

    #[cfg(test)]
    pub(super) fn range_retry_state_for_test(&self) -> (Option<i64>, usize, u8) {
        self.retries.state(2)
    }

    #[cfg(test)]
    pub(super) fn queue_range_retry_for_test(&mut self, first: Date, cause: Cause) {
        self.retries
            .record(self.parent, 2, range_retry_key(first), cause)
            .unwrap();
    }

    #[cfg(test)]
    pub(super) fn pause_range_for_test(&mut self, first: Date) {
        self.other_first = Some(first);
        self.selected_date = first;
        self.paused(live::Paused::Range(first)).unwrap();
    }

    /// The current search generation (0 without live mode).
    #[cfg(test)]
    pub(super) fn search_generation(&self) -> u32 {
        self.live.as_ref().map_or(0, |live| live.generation)
    }

    #[cfg(test)]
    pub(super) fn diagnostic(&self) -> &str {
        &self.diagnostic
    }

    /// Searches Graph for the current query once typing has paused.
    pub(super) fn search_timer(&mut self) -> Result<(), Error> {
        // SAFETY: The timer belongs to the parent window on this thread.
        unsafe { KillTimer(self.parent, SEARCH_TIMER) };
        self.start_search()
    }

    pub(super) fn resume_search(&self) {
        if self.live.as_ref().is_some_and(|live| !live.searching)
            && self.results.is_none()
            && !self.filter.is_empty()
            && !self.retries.pending(1)
        {
            // SAFETY: The timer belongs to this UI thread's live parent.
            unsafe { SetTimer(self.parent, SEARCH_TIMER, SEARCH_DELAY_MS, None) };
        }
    }

    /// Selects the meeting in progress, else the next one, among the shown
    /// cards. Events are compared by UTC instant; the clock is local.
    fn select_default(&mut self) {
        let candidates: Vec<usize> = self.cards.iter().map(|card| card.placement.event).collect();
        let now = time::current_zone()
            .ok()
            .and_then(|zone| time::to_utc_in(&zone, self.clock.now).ok());
        self.selected_event = self
            .day_calendar()
            .zip(now)
            .and_then(|(calendar, now)| calendar.default_event(&candidates, now));
    }

    #[inline(never)]
    #[cfg(any(test, debug_assertions))]
    pub(super) fn refresh_fixture(&mut self, fixture: &str) -> Result<(), Error> {
        let clock = self.read_clock()?;
        // The fixture is written in local wall times for today.
        let zone = time::current_zone().map_err(|_| Error::Clock)?;
        let response = {
            let times =
                calendar::from_wall(&clock.zone, |local| time::to_utc_in(&zone, local).ok());
            calendar::prepare_fixture(fixture, clock.now.date, &clock.zone).and_then(|value| {
                calendar::parse(value.as_bytes(), &times, calendar::Source::Graph)
            })
        };
        let Ok(calendar) = response else {
            // The previous text stays; the failure state turns actions off.
            self.failed = true;
            self.set_status(page_notice(
                if self.calendar.is_some() {
                    "Fixture error \u{b7} previous text shown; actions unavailable"
                } else {
                    "Fixture data could not be loaded"
                },
                self.calendar.as_ref(),
            ));
            set_text(self.status_control.0, &self.status)?;
            chrome::announce(self.status_control.0);
            return self.rebuild();
        };
        let stored = self.directory.as_ref().is_some_and(|directory| {
            cache::write_calendar(directory, StoreFile::Fixture, &calendar, clock.now).is_ok()
        });
        self.set_status(page_notice(
            if stored {
                "Synthetic fixture \u{b7} no account connected"
            } else {
                "Synthetic fixture \u{b7} cache unavailable"
            },
            Some(&calendar),
        ));
        // Synthetic data has no account to check.
        self.confirmed = true;
        self.failed = false;
        self.apply_calendar(calendar, clock)
    }

    #[inline(never)]
    pub(super) fn search_changed(&mut self) -> Result<(), Error> {
        self.retries.clear(1);
        self.retries.clear(4);
        // A new query or another day closes an expanded card and folds the
        // results back to the quick results.
        self.expanded = false;
        self.see_all = false;
        // SAFETY: The search control is live and owned by this UI thread.
        let length = unsafe { GetWindowTextLengthW(self.search.0) };
        let length = usize::try_from(length).map_err(|_| Error::Window)?;
        if length > 256 {
            return Err(Error::Window);
        }
        let mut buffer = alloc::vec![0_u16; length + 1];
        // SAFETY: The buffer has room for the reported text and its terminator.
        let copied = unsafe {
            GetWindowTextW(
                self.search.0,
                buffer.as_mut_ptr(),
                i32::try_from(buffer.len()).map_err(|_| Error::Window)?,
            )
        };
        let copied = usize::try_from(copied).map_err(|_| Error::Window)?;
        if copied > length {
            return Err(Error::Window);
        }
        buffer.truncate(copied);
        search::replace_unpaired_surrogates(&mut buffer);
        let was_searching = self.searching();
        self.filter = buffer;
        // A query change resets the selection to none (AGENTS.md 5.9 (9));
        // an empty query's day selects its default event again.
        self.selected_event = None;
        self.chosen_card = None;
        if let Some(live) = &mut self.live {
            // Every query change is a new generation, so an answer for an
            // earlier query (even one arriving during this query's pause)
            // is never shown for this one.
            live.generation = live.generation.wrapping_add(1);
            // Typing filters this view at once; Graph is searched after a pause.
            self.results = None;
            self.search_status.clear();
            if self.filter.is_empty() {
                // SAFETY: The timer belongs to the parent window on this thread.
                unsafe { KillTimer(self.parent, SEARCH_TIMER) };
                if was_searching {
                    self.scroll = self.open_scroll();
                }
            } else if self.confirmed {
                // SAFETY: The parent window belongs to this thread; without a
                // callback the timer posts WM_TIMER to it.
                unsafe { SetTimer(self.parent, SEARCH_TIMER, SEARCH_DELAY_MS, None) };
            }
            self.show_status()?;
        }
        self.rebuild()
    }

    fn selected(&self) -> Option<(&Card, &Event)> {
        let index = self.selected_event?;
        let card = self.cards.get(self.selected_card()?)?;
        Some((card, self.events().get(index)?))
    }

    /// Whether the agenda or the search results are shown as rows.
    fn list_mode(&self) -> bool {
        self.showing_results() || self.view == View::Agenda
    }

    /// A row's rectangle in window DIPs: `full` includes an expanded card.
    fn row_rect(&self, layout: Layout, row: &ListRow, full: bool) -> Rect {
        let top = layout.grid_top + row.top - self.scroll;
        let collapsed = match row.card {
            Some(_) if self.showing_results() => RESULT_ROW,
            Some(_) => AGENDA_ROW,
            None => row.height,
        };
        let height = if full {
            row.height
        } else {
            collapsed.min(row.height)
        };
        rect(
            Layout::inner_left(),
            top,
            layout.inner_right(),
            top + height,
        )
    }

    /// The rectangle of card `index`: its block in the day grid, or its row.
    fn card_rect(&self, layout: Layout, index: usize) -> Option<Rect> {
        if self.list_mode() {
            let row = self.rows.iter().find(|row| row.card == Some(index))?;
            (row.height > 0).then(|| self.row_rect(layout, row, false))
        } else {
            let card = self.cards.get(index)?;
            let (left, top, right, bottom) =
                Self::event_rect(layout, card.placement, self.scroll).ok()?;
            Some(rect(left, top, right, bottom))
        }
    }

    /// Recomputes row positions: the expanded row grows to hold its card,
    /// and results beyond the quick results wait for "See all results".
    fn relayout_rows(&mut self) {
        let results = self.showing_results();
        let expanded = if self.expanded {
            self.selected_card()
        } else {
            None
        };
        let mut grown = false;
        let mut shown = 0;
        let mut y = if results { 0 } else { 4 };
        for index in 0..self.rows.len() {
            let Some(row) = self.rows.get(index) else {
                break;
            };
            let card_index = row.card;
            let card = card_index.and_then(|card| self.cards.get(card));
            let mut height = match (row.card, results) {
                (Some(_), true) => RESULT_ROW,
                (Some(_), false) => AGENDA_ROW,
                (None, _) => HEADING_ROW,
            };
            if results && row.card.is_some() {
                shown += 1;
                if shown > QUICK_RESULTS && !self.see_all {
                    height = 0;
                }
            }
            if let Some(card) = card {
                if !grown && height > 0 && card_index.is_some() && expanded == card_index {
                    if let Some(event) = self.events().get(card.placement.event) {
                        height = self.expanded_height(event, card);
                        grown = true;
                    }
                }
            }
            if let Some(row) = self.rows.get_mut(index) {
                row.top = y;
                row.height = height;
            }
            y += height + i32::from(height > 0 && results) * 8;
        }
        // "See all results" sits below the quick results.
        if self.see_all_shown() {
            y += 48;
        }
        self.content = y + 8;
    }

    /// Whether "See all results" is offered: more results than the quick
    /// results, not yet all shown.
    fn see_all_shown(&self) -> bool {
        self.showing_results()
            && !self.see_all
            && self.rows.iter().filter(|row| row.card.is_some()).count() > QUICK_RESULTS
    }

    pub(super) fn see_all(&mut self) -> Result<(), Error> {
        self.see_all = true;
        let next = self
            .rows
            .iter()
            .filter_map(|row| row.card)
            .nth(QUICK_RESULTS)
            .and_then(|card| self.cards.get(card))
            .map(|card| card.window.0);
        self.position_controls()?;
        if let Some(next) = next {
            // SAFETY: The row's proxy is a live control of this UI thread.
            unsafe { SetFocus(next) };
        }
        self.invalidate()
    }

    /// The event rectangle in window DIPs.
    fn event_rect(
        layout: Layout,
        placement: Placement,
        scroll: i32,
    ) -> Result<(i32, i32, i32, i32), Error> {
        let left = Layout::inner_left() + GUTTER;
        let available = layout.inner_right() - left - if placement.all_day { 0 } else { 8 };
        let (first, last) = column(
            available,
            usize::from(placement.column),
            usize::from(placement.columns),
        )?;
        if placement.all_day {
            let top = layout.panel_top;
            return Ok((left + first, top + 4, left + last - 4, top + 34));
        }
        let top = layout.grid_top + GRID_PAD + i32::from(placement.start) * HOUR / 60 - scroll;
        let height = (i32::from(placement.end - placement.start) * HOUR / 60).max(MIN_EVENT);
        Ok((left + first, top, left + last - 3, top + height - 2))
    }

    /// The header's "…" and the account picture after it.
    const fn app_menu_rect(layout: Layout) -> Rect {
        let right = layout.width - MARGIN;
        rect(right - 68, 12, right - 40, 40)
    }

    const fn account_rect(layout: Layout) -> Rect {
        let right = layout.width - MARGIN;
        rect(right - 28, 12, right, 40)
    }

    #[cfg(any(test, feature = "tester-token"))]
    fn require_confirmation(&mut self) -> Result<(), Error> {
        self.reset_account();
        self.calendar = None;
        // SAFETY: The search timer belongs to this window's UI thread.
        unsafe { KillTimer(self.parent, SEARCH_TIMER) };
        self.set_status("Confirming account...".to_string());
        self.show_status()?;
        self.rebuild()
    }

    #[cfg(test)]
    pub(super) fn require_confirmation_for_test(&mut self) {
        self.require_confirmation().unwrap();
    }

    #[cfg(test)]
    pub(super) fn searching_for_test(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.searching)
    }

    #[cfg(test)]
    pub(super) fn receive_for_test(&mut self, tag: usize, outcome: Outcome) {
        self.receive(tag, outcome).unwrap();
    }

    #[cfg(test)]
    pub(super) fn photo_state_for_test(&self) -> (bool, bool) {
        (self.photo_asked, self.photo_in_flight)
    }

    #[cfg(test)]
    pub(super) fn set_photo_state_for_test(&mut self, asked: bool, in_flight: bool) {
        self.photo_asked = asked;
        self.photo_in_flight = in_flight;
    }

    #[cfg(test)]
    pub(super) fn use_photo_store_for_test(&mut self, directory: Vec<u16>, object: &str) {
        self.directory = Some(directory);
        self.live = Some(Live::new(Some(String::from(object))));
        self.participant_identity_for_test = Some((
            String::from(object),
            alloc::format!("66666666-7777-4888-8999-{:012}", 1),
        ));
    }

    #[cfg(test)]
    pub(super) fn participant_photo_for_test(&self, address: &str) -> Option<&crate::com::Image> {
        self.participants.as_ref()?.get(address)
    }

    #[cfg(test)]
    pub(super) fn restore_header_for_test(&mut self, object: &str, tenant: &str) -> bool {
        self.restore_cached_photo_for(Some(&(String::from(object), String::from(tenant))));
        self.photo.is_some()
    }

    #[cfg(test)]
    pub(super) fn reset_photo_check_for_test(&mut self) {
        self.photo_check_on_reopen();
    }

    /// The search box's clear button at its end.
    const fn clear_rect(layout: Layout) -> Rect {
        let right = layout.width - MARGIN;
        rect(right - 32, SEARCH_TOP + 4, right - 8, SEARCH_TOP + 28)
    }

    /// "See all results", centered below the quick results while visible.
    fn see_all_rect(&self, layout: Layout) -> Option<Rect> {
        if !self.see_all_shown() {
            return None;
        }
        let top = layout.grid_top + self.content - 48 - self.scroll;
        let middle = layout.width / 2;
        (top >= layout.grid_top && top + 32 <= layout.grid_bottom)
            .then(|| rect(middle - 64, top, middle + 64, top + 32))
    }

    /// The UI clock's now as a UTC instant (tests set the clock).
    fn now_utc(&self) -> Option<companion::calendar::DateTime> {
        time::to_utc_in(&time::current_zone().ok()?, self.clock.now).ok()
    }

    /// The selected event's chosen card, else its first.
    fn selected_card(&self) -> Option<usize> {
        let event = self.selected_event?;
        self.chosen_card
            .filter(|index| {
                self.cards
                    .get(*index)
                    .is_some_and(|card| card.placement.event == event)
            })
            .or_else(|| {
                self.cards
                    .iter()
                    .position(|card| card.placement.event == event)
            })
    }

    /// The expanded card while open: over the day panel, or the expanded
    /// row of the agenda or the results.
    fn expanded_rect(&self, layout: Layout) -> Option<Rect> {
        if !self.expanded {
            return None;
        }
        let index = self.selected_card()?;
        if self.list_mode() {
            let row = self
                .rows
                .iter()
                .find(|row| row.card == Some(index) && row.height > 0)?;
            return Some(self.row_rect(layout, row, true));
        }
        Some(rect(
            MARGIN + 8,
            layout.panel_top + 4,
            layout.width - MARGIN - 8,
            layout.panel_bottom - 8,
        ))
    }

    /// "Back" at the day card's top start; an expanded row closes when its
    /// row is activated again.
    fn back_rect(&self, card: Option<Rect>) -> Option<Rect> {
        if self.list_mode() {
            return None;
        }
        card.map(|[left, top, _, _]| rect(left + 8, top + 10, left + 40, top + 42))
    }

    /// The "…" on a block or row, which opens its menu.
    fn more_rect(&self, layout: Layout, index: usize) -> Option<Rect> {
        let [left, top, right, bottom] = self.card_rect(layout, index)?;
        if self.list_mode() {
            let middle = (top + bottom) / 2;
            return Some(rect(right - 36, middle - 12, right - 8, middle + 12));
        }
        (right - left >= 64 && bottom - top >= 20)
            .then(|| rect(right - 28, top + 2, right - 4, top + 22))
    }

    pub(super) fn invalidate(&self) -> Result<(), Error> {
        Ok(redraw_all(self.parent, false)?)
    }
}

#[cfg(test)]
impl CalendarUi {
    pub(super) const fn hour_list(&self) -> &HourList {
        &self.hour_list
    }

    /// Opens `date` as a click on its date button would.
    pub(super) fn open_date(&mut self, date: Date) -> Result<(), Error> {
        self.anchor = week_start(date, self.first_weekday).ok_or(Error::Clock)?;
        self.update_week()?;
        let index = self
            .week
            .iter()
            .position(|day| day.date == date)
            .ok_or(Error::Window)?;
        self.select_day(WEEK_ID + index)
    }

    /// The selected event's subject.
    pub(super) fn selected_subject(&self) -> Option<&str> {
        self.selected().map(|(_, event)| event.subject.as_str())
    }
}
