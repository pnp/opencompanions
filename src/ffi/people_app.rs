#![allow(unsafe_code)]
//! The People view (docs/people-design.md, docs/visual-spec.md section 3,
//! AGENTS.md 5.9 (1), (9), (12), (15), (16)). At rest: the "Invited to
//! this meeting" banner (from Calendar's `invitees.bin`), Favorites, then
//! Top people, each row with its photo, presence badge and availability
//! line; typing shows a Best match card and More results (local tier
//! first, then Graph's person search). Drill-ins: the meeting's invitees
//! (meeting order or A to Z) and a person's profile card (availability,
//! work hours and time-zone difference from `getSchedule`). Actions open
//! fixed Teams and Outlook on the web links or act locally (favorites with
//! Undo and reordering, plain-text Copy contact). Native persona sections
//! load stable directory details and related files on demand.
//! Live data comes from the account's `people.bin` and `favorites.bin`
//! plus Graph when a token is available, else from synthetic fixtures
//! (session-only favorites, sample presence and schedules). All text is
//! neutralized for display.

// Explicit paths also resolve in the native test adapters.
#[path = "people_app/account.rs"]
mod account;
#[path = "people_app/construction.rs"]
mod construction;
#[path = "people_app/favorites.rs"]
mod favorites;
#[path = "people_app/interaction.rs"]
mod interaction;
#[path = "people_app/layout.rs"]
mod layout;
#[path = "people_app/organization.rs"]
mod organization;
#[path = "people_app/painting.rs"]
mod painting;
#[path = "people_app/profile.rs"]
mod profile;
#[path = "people_app/requests.rs"]
mod requests;
#[path = "people_app/roster.rs"]
mod roster;
#[path = "people_app/searching.rs"]
mod searching;
#[path = "people_app/status.rs"]
mod status;
#[path = "people_app/store.rs"]
mod store;
#[cfg(test)]
#[path = "people_app/test_support.rs"]
mod test_support;

#[path = "people_app_menu.rs"]
mod menu;
#[path = "people_app_module.rs"]
mod module;

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::CStr;
use core::ptr;

use companion::availability::{self, Availability, Schedule, WorkingHours};
#[cfg(any(test, debug_assertions))]
use companion::availability::{Slot, Status};
use companion::cache::File as StoreFile;
use companion::calendar::DateTime;
use companion::graph::{self, Cause};
use companion::list::Row;
use companion::people::{
    self, Favorites, Meeting, Person, Refused, Removed, UNDO_MILLISECONDS, decode_meetings,
    decode_saved, encode_saved,
};
use companion::persona::{self, Data, Section};
use companion::photos::{self as photo_store, Photo};
use companion::presence::Presence;
use companion::status::{Check, Noun, State};
use companion::url::{AllowedUrl, Contact};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::HDC;
use windows_sys::Win32::UI::Controls::{EM_SETCUEBANNER, EM_SETLIMITTEXT, NMHDR};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, SetFocus, VK_DOWN, VK_UP,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, BN_KILLFOCUS, BN_SETFOCUS, EN_CHANGE, EN_KILLFOCUS, EN_SETFOCUS, GetCursorPos,
    GetWindowRect, GetWindowTextLengthW, GetWindowTextW, KillTimer, PostMessageW, SendMessageW,
    SetTimer, WM_CONTEXTMENU, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_NCDESTROY, WM_SETFONT, WM_TIMER,
};

use super::app::{self, Input, Module};
use super::chrome::{self, Child, Font, place, redraw_all, set_text, subclass};
use super::file_icons::{
    self, FILE_ICON_MESSAGE, FileIconResult, SHELL_ICON_MESSAGE, ShellIconResult,
};
use super::list_ui::{
    self, LIST_KEY_MESSAGE, LIST_MOVE_MESSAGE, ListUi, Notice, Photos, Style, point,
};
use super::palette::{Palette, palette};
use super::people_net::{self, Outcome, PEOPLE_MESSAGE};
use super::window::Theme;
use super::{
    cache, link, motion, net, persona_net, persona_view, search, settings, taskbar_pin, time,
    token, utf, worker,
};
use crate::com::{self, Align, Canvas, Image, Rect, TextStyle};

#[cfg(test)]
pub(super) use store::cached_start_for_test;
use store::{current_meeting, duration_text, failure_state, open_store, read_saved, refresh_due};
#[cfg(any(test, debug_assertions))]
use store::{sample_presence, sample_schedules};

const SEARCH_LABEL_ID: usize = 501;
pub(super) const SEARCH_ID: usize = 502;
pub(super) const STATUS_ID: usize = 503;
pub(super) const SETTINGS_ID: usize = 504;
/// The header's "…" (People in Outlook on the web).
/// The × in the search box.
pub(super) const CLEAR_SEARCH_ID: usize = 505;
/// Back from a drill-in (the meeting's invitees or a profile).
pub(super) const BACK_ID: usize = 506;
/// The "Invited to this meeting" banner; opens the invitees.
pub(super) const BANNER_ID: usize = 507;
/// The Best match card; opens the profile.
pub(super) const BEST_ID: usize = 508;
/// The card's text for screen readers (the canvas draws it).
const CARD_TEXT_ID: usize = 509;
/// List control IDs in section order; each naming label uses the next ID.
pub(super) const LIST_IDS: [usize; 3] = [510, 520, 530];
/// The invitee order toggle: meeting order, then A to Z.
pub(super) const SORT_IDS: [usize; 2] = [540, 541];
pub(super) const UNDO_ID: usize = 552;
/// The card's action buttons, in [`CARD_ACTIONS`] order.
pub(super) const CARD_ACTION_ID: usize = 560;
/// The meeting drill-in's subject, as text for screen readers.
pub(super) const MEETING_TITLE_ID: usize = 545;
/// The Undo timer on the parent window.
pub(super) const UNDO_TIMER: usize = 0x50;
/// The pause after typing before the server search (`docs/data-sync-design.md`).
pub(super) const SEARCH_TIMER: usize = 0x51;
const SEARCH_PAUSE_MS: u32 = 400;
const PRESENCE_TTL_SECONDS: i64 = 5 * 60;
const PRESENCE_TIMER: usize = 0x53;
/// Holds progress text back for its first 50 ms.
pub(super) const PROGRESS_TIMER: usize = 0x52;
const PROGRESS_DELAY_MS: u32 = 50;
/// Checks only the clock, not Graph or the cache, while a meeting is shown.
pub(super) const MEETING_TIMER: usize = 0x54;
/// Posted by `Module::start`: the first preload, after the first frame.
const PEOPLE_START_MESSAGE: u32 = 0x8023;

const MARGIN: i32 = 20;
const SEARCH_TOP: i32 = 56;
const CONTENT_TOP: i32 = 100;
const HEADING: i32 = 30;
/// `list_ui`'s People row height.
const ROW: i32 = 68;
/// The meeting banner: padding 12 around a 48-DIP avatar stack.
const BANNER_HEIGHT: i32 = 72;
/// Favorites shown before their list scrolls.
const FAVORITE_ROWS: usize = 3;
/// The card's top part (avatar, name, details, actions) and one line of
/// its extended information.
const CARD_HEAD: i32 = 136;
const CARD_LINE: i32 = 28;
/// The drill-in's title row and the invitee heading.
const DRILL_TITLE: i32 = 56;
const DRILL_HEADING: i32 = 96;

#[cfg(all(
    not(any(feature = "tester-token", feature = "broker-auth")),
    any(test, debug_assertions)
))]
const PEOPLE: &[u8] = include_bytes!(r"..\..\fixtures\people\demo.json");
#[cfg(all(
    not(any(feature = "tester-token", feature = "broker-auth")),
    any(test, debug_assertions)
))]
const MEETING: &[u8] = include_bytes!(r"..\..\fixtures\people\meeting.json");
/// Demo favorites (synthetic IDs from the demo fixture).
#[cfg(all(
    not(any(feature = "tester-token", feature = "broker-auth")),
    any(test, debug_assertions)
))]
const DEMO_FAVORITES: [&str; 2] = ["p-4d5e6f-briar", "p-0d1e2f-dune"];
const NOUN: Noun = Noun {
    one: "person",
    many: "people",
};
const ICON_PEOPLE: &str = "\u{e716}";
const ICON_MORE: &str = "\u{e712}";
const ICON_BACK: &str = "\u{e72b}";
const ICON_CLOSE: &str = "\u{e711}";
const ICON_VIDEO: &str = "\u{e714}";
const ICON_CHAT: &str = "\u{e8bd}";
const ICON_MAIL: &str = "\u{e715}";
const ICON_CALENDAR: &str = "\u{e787}";
const ICON_CLOCK: &str = "\u{e823}";
const ICON_LIST: &str = "\u{e8fd}";
const ICON_SORT: &str = "\u{e8cb}";
const UNCONFIRMED: &str = "Actions are available once your account is confirmed";
const FULL_HELP: &str = "Favorites holds up to 10 people. Remove one to add another";
const NOT_SAVED: &str = " \u{b7} Sample data, not saved";
/// A favorites change the store did not take (live mode).
const NOT_STORED: &str = " \u{b7} Not saved on this PC: only for this session";
/// Why actions stay off after a failed account check.
const CHECK_FAILED_HELP: &str = "Actions are unavailable: your account couldn't be confirmed";
const FAVORITES_UNAVAILABLE: &str = "Saved favorites couldn't be read; changes are disabled";

#[derive(Clone, Copy, Debug)]
pub(crate) enum Error {
    Window,
    RetryTimer,
    Draw,
    Data,
    Settings,
}

impl From<chrome::Error> for Error {
    fn from(error: chrome::Error) -> Self {
        match error {
            chrome::Error::Window => Self::Window,
            chrome::Error::Draw => Self::Draw,
        }
    }
}

impl From<list_ui::Error> for Error {
    fn from(_: list_ui::Error) -> Self {
        Self::Window
    }
}

/// The lists, in display order. Top people also hold the search results
/// ("More results"); the invitees show in the meeting drill-in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Which {
    Favorites = 0,
    Top = 1,
    Invited = 2,
}

const SECTIONS: [Which; 3] = [Which::Favorites, Which::Top, Which::Invited];

impl Which {
    const fn title(self) -> &'static str {
        match self {
            Self::Favorites => "Favorites",
            Self::Top => "Top people",
            // Invitation is all the data shows; never "in this meeting".
            Self::Invited => "Invited to this meeting",
        }
    }
}

/// The card's actions (Best match and the profile).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CardAction {
    Video,
    Chat,
    Mail,
    More,
}

pub(super) const CARD_ACTIONS: [CardAction; 4] = [
    CardAction::Video,
    CardAction::Chat,
    CardAction::Mail,
    CardAction::More,
];

impl CardAction {
    const fn glyph(self) -> &'static str {
        match self {
            Self::Video => ICON_VIDEO,
            Self::Chat => ICON_CHAT,
            Self::Mail => ICON_MAIL,
            Self::More => ICON_MORE,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Video => "Start a video call in Teams",
            Self::Chat => "Chat in Teams",
            Self::Mail => "Compose an email",
            Self::More => "More options",
        }
    }
}

/// Down in the search field moves to the first row.
unsafe extern "system" fn search_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: isize,
    id: usize,
    parent: usize,
) -> LRESULT {
    if message == WM_KEYDOWN && wparam == usize::from(VK_DOWN) {
        // SAFETY: The parent is the live People window; the message is scalar.
        unsafe { PostMessageW(parent as HWND, LIST_KEY_MESSAGE, wparam, 0) };
        return 0;
    }
    // SAFETY: Windows supplies the callback arguments for this subclass.
    let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    if message == WM_NCDESTROY {
        // SAFETY: The same subclass identifier installed on this HWND.
        unsafe { RemoveWindowSubclass(hwnd, Some(search_proc), id) };
    }
    result
}

/// Live mode: a token is available (debug builds' developer token until
/// sign-in exists).
#[expect(clippy::struct_excessive_bools, reason = "Independent job states")]
struct Live {
    _source: token::Source,
    directory: Option<Vec<u16>>,
    /// The account the shown data was read for and favorites are written
    /// for; `cache::store_owned` writes only while the store belongs to it.
    object: String,
    /// Top people need a preload (nothing fresh stored for this account).
    due: bool,
    refreshed: Option<DateTime>,
    cached: bool,
    incomplete: bool,
    cache_ttl: i64,
    loading: bool,
    /// The server tier and the query generation it was found for.
    server: Vec<Person>,
    server_generation: Option<u32>,
    /// The server tier answered `server_generation`'s query successfully,
    /// and whether Graph has more results than its first page (`Partial`).
    server_partial: Option<bool>,
    /// `photos.bin`'s entries (encoded photos and 404 answers).
    photos: Vec<Photo>,
    /// The group enrichment job is still running.
    enriching: bool,
    enriched_at: Option<DateTime>,
    group_profile: Option<String>,
    group_presence: bool,
    group_photos: Vec<String>,
    /// The enrichment job (presence, schedules, photos) ran or runs: once
    /// per open.
    enriched: bool,
    enrich_running: u32,
    enrich_failed: bool,
    /// People whose profiles have requested enrichment within the freshness window.
    profiled: Vec<(String, DateTime)>,
    /// Profile enrichment jobs still running, deduplicated by person ID.
    profiles_in_flight: Vec<String>,
    /// The signed-in user's photo was asked for.
    me_asked: bool,
    /// A signed-in-user photo check is still running.
    me_in_flight: bool,
    /// Saved favorites and their captured people were read for this account.
    favorites_ready: bool,
    /// This session's account check succeeded (`GET /me` matched the
    /// store's account). Until then cached people offer no actions
    /// (AGENTS.md 5.3).
    confirmed: bool,
    /// This session's account check did not confirm the account: why
    /// (only the shared wait, or a real failure). Actions stay off and the
    /// status line says so.
    check: Option<Check>,
}

impl Live {
    /// Records this session's confirmed account. Returns whether the shown
    /// data belongs to another account: the check found the store another
    /// account's (`changed`), or the data was read for an account other
    /// than the confirmed one (another process may have switched the
    /// store already).
    fn confirm(&mut self, object: String, changed: bool) -> bool {
        let other = changed || self.object != object;
        self.confirmed = true;
        self.check = None;
        self.object = object;
        other
    }
}

struct Opened {
    live: Option<Live>,
    people: Vec<Person>,
    meeting: Option<Meeting>,
    favorites: Favorites,
    saved: Vec<Person>,
    state: State,
    /// The token's claims, for the account button's initials.
    claims: Option<companion::token::Claims>,
}

/// One account's stored data.
pub(super) struct Stored {
    pub people: Vec<Person>,
    people_cached: bool,
    cache_error: bool,
    pub favorites: Favorites,
    pub saved: Vec<Person>,
    pub photos: Vec<Photo>,
    pub meeting: Option<Meeting>,
}

/// What the view shows.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum Drill {
    /// Home (Favorites and Top people) or, with a query, the search.
    #[default]
    None,
    /// The meeting's invitees.
    Meeting,
    /// A person's profile card, by stable ID; `from_meeting` returns there.
    Profile { id: String, from_meeting: bool },
}

/// A line of the card's extended information and its icon.
enum Mark {
    Badge(Presence),
    Icon(&'static str),
}

pub(crate) struct PeopleUi {
    parent: HWND,
    retries: super::app::Retries,
    retry_enrichment: u8,
    #[cfg(test)]
    intercepted_enrichments: Option<usize>,
    width: i32,
    height: i32,
    dpi: u32,
    back: Child,
    settings: super::settings::Menu,
    search_label: Child,
    search: Child,
    clear_search: Child,
    banner: Child,
    best: Child,
    card_actions: Vec<Child>,
    card_text: Child,
    /// The meeting drill-in's subject (drawn on the canvas; this label
    /// carries it for screen readers).
    meeting_title: Child,
    sort: [Child; 2],
    lists: [ListUi; 3],
    persona: persona_view::View,
    profile_history: Vec<(Person, persona::State)>,
    undo: Child,
    status_control: Child,
    people: Vec<Person>,
    meeting: Option<Meeting>,
    favorites: Favorites,
    /// The favorites' fields as captured when added (live mode).
    saved: Vec<Person>,
    /// The last removed favorite while its Undo is offered.
    /// With the person's fields, so Undo restores a favorite that only
    /// its captured fields describe.
    removed: Option<(Removed, Person)>,
    query: String,
    /// Bumped on every query change; Enter acts only on a current list.
    generation: u32,
    search_photo_ids: Option<Vec<String>>,
    state: State,
    /// A one-off result ("Contact copied") shown until the next change.
    notice: Option<String>,
    active: Which,
    drill: Drill,
    /// The open profile remains actionable when a new query clears results.
    profile_person: Option<Person>,
    /// The Best match while searching (stable ID); More results omit it.
    best_id: Option<String>,
    /// The invitees in A to Z order rather than the meeting's.
    alphabetical: bool,
    /// The button under the pointer (hover fill).
    hover: HWND,
    locale: search::Locale,
    live: Option<Live>,
    /// Schedules for availability lines and work hours, in memory only.
    schedules: Vec<Schedule>,
    /// A server search is running for the current query.
    searching: bool,
    /// Progress text may show (its 50 ms delay passed).
    progress_due: bool,
    /// Keeps the status line's live-region annotation.
    _annotations: Option<chrome::Annotations>,
    /// Decoded photos shown as avatars (every list shares them).
    photos: Photos,
    /// The signed-in user's photo in the header.
    me: Option<Image>,
    /// The signed-in user's initials (token claims) while no photo shows.
    monogram: Option<chrome::Monogram>,
    /// The app's own icon (resource 1) for the header; the glyph without it.
    app_icon: Option<Image>,
    /// The account generation every job carries; an account change bumps
    /// it, so results started for the earlier account are dropped.
    account: u32,
    account_gate: worker::AccountGate,
    /// Declared last: the controls using it are destroyed first.
    font: Font,
}

/// Top people whose photos are fetched (with every favorite and invitee).
const PHOTO_ROWS: usize = 40;

/// Reads `object`'s stored data (nothing without a directory): People's
/// datasets and Calendar's invitees. Each file is read under the store
/// mutex, and only while the store still belongs to `object`: another
/// process may switch the account after the launch's ownership check.
pub(super) fn read_account(directory: Option<&[u16]>, object: &str) -> Stored {
    let read = |file| cache::read_owned(directory?, object, file).ok().flatten();
    let (favorites, saved) = read(StoreFile::Favorites)
        .and_then(|bytes| decode_saved(&bytes))
        .unwrap_or_default();
    let people = directory.map_or(Ok(None), |directory| {
        cache::read_dataset(
            directory,
            object,
            StoreFile::People,
            people::decode_top_people,
        )
    });
    let cache_error = people.is_err();
    let people = people.ok().flatten();
    Stored {
        people_cached: people.is_some(),
        cache_error,
        people: people.unwrap_or_default(),
        favorites,
        saved,
        photos: read(StoreFile::Photos)
            .and_then(|bytes| photo_store::decode(&bytes))
            .unwrap_or_default(),
        meeting: read(StoreFile::Invitees).and_then(|bytes| current_meeting(&bytes)),
    }
}
