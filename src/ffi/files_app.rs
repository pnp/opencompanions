#![allow(unsafe_code)]
//! The Files view (docs/files-design.md, AGENTS.md 5.9): files from
//! the account's store or the synthetic fixture feed, local filtering from
//! the first character, the "Me", "Type", person and "Clear all filters"
//! chips, the any-person search, row quick actions and "…" menu, and the
//! details drill-in. All names are neutralized for display; the type,
//! glyph and open decision come from the real extension.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::ffi::CStr;
use core::sync::atomic::{AtomicU32, Ordering};

use companion::cache::File as StoreFile;
use companion::files::{self, Activity, Ago, Chip, File, Open, Verb, feed_row, passes};
use companion::graph::{self, Cause};
use companion::status::{Check, Noun, State};
use companion::sync::FILES_TTL_SECONDS;
use windows_sys::Win32::Foundation::{HWND, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{HDC, ScreenToClient};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::Controls::{
    EM_SETCUEBANNER, EM_SETLIMITTEXT, EM_SETSEL, LVN_KEYDOWN, NMLVKEYDOWN,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, SetFocus, VK_DOWN, VK_END, VK_NEXT,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, BN_KILLFOCUS, BN_SETFOCUS, EN_CHANGE, EN_KILLFOCUS, EN_SETFOCUS, GetCursorPos,
    GetWindowRect, GetWindowTextLengthW, GetWindowTextW, KillTimer, PostMessageW, SendMessageW,
    SetTimer, WM_CONTEXTMENU, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_NCDESTROY, WM_SETFONT, WM_TIMER,
};

use core::ptr;

use super::app::{Input, Module, Popup, PopupKind};
use super::chrome::{self, Child, Font, place, redraw_all, set_text, subclass};
use super::file_icons::{
    self, FILE_ICON_MESSAGE, FileIconResult, SHELL_ICON_MESSAGE, ShellIconResult,
};
use super::files_net::{self, FILES_MESSAGE, Outcome};
use super::list_ui::{self, LIST_KEY_MESSAGE, ListUi, Notice, Style, point};
use super::palette::{Palette, palette, rgb};
use super::window::Theme;
use super::{cache, link, motion, search, share, time, token, worker};
use crate::com::{Align, Canvas, Rect, TextStyle};

// Explicit paths also resolve when the native test adapters include this file.
#[path = "files_app/construction.rs"]
mod construction;
#[path = "files_app/details.rs"]
mod details;
#[path = "files_app/file_actions.rs"]
mod file_actions;
#[path = "files_app/layout.rs"]
mod layout;
#[path = "files_app/lifecycle.rs"]
mod lifecycle;
#[path = "files_app/painting.rs"]
mod painting;
#[path = "files_app/people_picker.rs"]
mod people_picker;
#[path = "files_app/requests.rs"]
mod requests;
#[path = "files_app/smart.rs"]
mod smart;
#[path = "files_app/smart_actions.rs"]
mod smart_actions;
#[path = "files_app/smart_store.rs"]
mod smart_store;
#[path = "files_app/status_filters.rs"]
mod status_filters;
#[path = "files_app/store.rs"]
mod store;
#[cfg(test)]
#[path = "files_app/test_support.rs"]
mod test_support;

pub(super) use lifecycle::open_in_desktop;
use lifecycle::save_open_in_desktop;
#[cfg(test)]
use store::load_store;
use store::{clock_time, crumbs, open_store, stored_people, when};
#[cfg(any(test, debug_assertions))]
use store::{sample_match, sample_people};

const SEARCH_LABEL_ID: usize = 401;
/// The header title, as the reference.
const TITLE: &str = if cfg!(feature = "native-preview") {
    "File Search (Preview)"
} else {
    "File Search"
};

pub(super) const SEARCH_ID: usize = 402;
pub(super) const STATUS_ID: usize = 403;
/// The header's "More options" button (the app menu).
pub(super) const APP_MENU_ID: usize = 404;
/// The search box's clear button (shown while there is text).
pub(super) const CLEAR_SEARCH_ID: usize = 405;
/// The details view's Back button and its title link.
pub(super) const BACK_ID: usize = 406;
pub(super) const TITLE_ID: usize = 407;
/// The details view's drawn text (breadcrumb, latest activity, preview
/// note) for UI Automation.
pub(super) const DETAILS_TEXT_ID: usize = 408;
/// The chips in [`SLOTS`] order (410 to 420).
pub(super) const CHIP_ID: usize = 410;
/// The file list (its label uses `FEED_ID + 1`).
pub(super) const FEED_ID: usize = 424;
/// The person search's list (its label uses `PICKER_ID + 1`).
pub(super) const PICKER_ID: usize = 426;
/// The details view's action buttons in [`DETAIL_ACTIONS`] order.
pub(super) const ACTION_ID: usize = 440;
/// Posted by `Module::start`: the first refresh, after the first frame.
const FILES_START_MESSAGE: u32 = 0x8022;
pub(super) const SMART_MESSAGE: u32 = 0x8027;
/// Posted by the Share worker with whether `OneDrive` opened its dialog.
const SHARE_MESSAGE: u32 = 0x8026;
const SHARE_FAILED: &str = "Couldn't open sharing in OneDrive";
/// The pause after typing before the server search (`docs/data-sync-design.md`).
pub(super) const SEARCH_TIMER: usize = 0x41;
const SEARCH_PAUSE_MS: u32 = 400;
/// Holds progress text back for its first 50 ms.
pub(super) const PROGRESS_TIMER: usize = 0x42;
/// The pause after typing before the person search's server search.
pub(super) const PICKER_TIMER: usize = 0x43;
const PROGRESS_DELAY_MS: u32 = 50;
/// Server search starts from this many characters (Enter overrides).
const SERVER_MIN_CHARS: usize = 1;

const MARGIN: i32 = 20;
const SEARCH_TOP: i32 = 56;
const CHIP_TOP: i32 = 100;
const CHIP_HEIGHT: i32 = 32;
const FEED_HEADING: i32 = 146;
const FEED_TOP: i32 = 174;
/// Files' row height (`list_ui::Style::Files`).
const ROW: i32 = 68;
/// The "+N" overflow chip.
const MORE_WIDTH: i32 = 48;
/// The details card's top and the preview's height.
const CARD_TOP: i32 = 56;
const PREVIEW_HEIGHT: i32 = 220;

/// Synthetic demo rows shown without an account; the hostile cases live in
/// `feed.json` and are exercised by the tests only.
#[cfg(all(
    not(any(feature = "tester-token", feature = "broker-auth")),
    any(test, debug_assertions)
))]
const FIXTURE: &[u8] = include_bytes!(r"..\..\fixtures\files\demo.json");
const NOUN: Noun = Noun {
    one: "file",
    many: "files",
};
/// The person search's rows.
const PEOPLE_NOUN: Noun = Noun {
    one: "person",
    many: "people",
};
const ICON_FILES: &str = "\u{e8a5}";
const ICON_MORE: &str = "\u{e712}";
const ICON_BACK: &str = "\u{e72b}";
const ICON_DOWN: &str = "\u{e70d}";
const ICON_CLOSE: &str = "\u{e711}";
const ICON_LINK: &str = "\u{e71b}";
const ICON_GLOBE: &str = "\u{e774}";
const ICON_FOLDER: &str = "\u{e838}";
const ICON_DESKTOP: &str = "\u{e7f4}";
const ICON_PERSON: &str = "\u{e77b}";
const ICON_SHARE: &str = "\u{e72d}";
/// The person search chip (the Segoe Fluent `AddFriend` glyph).
const ICON_FIND_PERSON: &str = "\u{e8fa}";

#[derive(Clone, Copy, Debug)]
pub(crate) enum Error {
    Window,
    RetryTimer,
    Draw,
    Data,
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

/// One chip control, in control-ID order. Which chips show depends on the
/// person filter (docs/visual-spec.md section 4): at rest "Me ∨", "Type ∨",
/// the person search and up to two suggested people; with a person
/// selected, that person (with ×), their activity chips and "Type ∨".
/// "Clear filters" follows while any filter is selected. Chips that do not
/// fit go behind "+N".
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Slot {
    Me,
    Type,
    /// A person by index into `FilesUi::people`: the two suggestions, then
    /// the person chosen in the person search.
    Person(usize),
    Activity(Activity),
    More,
    /// Opens the person search (any person, decisions log 2026-11-10).
    Find,
    /// Clears every filter and keeps the search text (AGENTS.md 5.9 (13)).
    Clear,
}

const SLOTS: [Slot; 11] = [
    Slot::Me,
    Slot::Type,
    Slot::Person(0),
    Slot::Person(1),
    Slot::Activity(Activity::Created),
    Slot::Activity(Activity::Edited),
    Slot::Activity(Activity::Shared),
    Slot::More,
    Slot::Person(SUGGESTED),
    Slot::Find,
    Slot::Clear,
];
/// The number of chip controls.
pub(super) const SLOT_COUNT: usize = SLOTS.len();
/// The slots of the chosen person, the person search and "Clear filters".
pub(super) const PICKED_SLOT: usize = 8;
pub(super) const FIND_SLOT: usize = 9;
pub(super) const CLEAR_SLOT: usize = 10;
/// Chip creation order, which is the tab order: left to right as drawn at
/// rest, then the activity chips, "+N" and "Clear filters".
const TAB_ORDER: [usize; SLOT_COUNT] = [0, 1, FIND_SLOT, 2, 3, PICKED_SLOT, 4, 5, 6, 7, CLEAR_SLOT];

/// The slot of a person index.
const fn person_slot(person: usize) -> usize {
    if person < SUGGESTED {
        2 + person
    } else {
        PICKED_SLOT
    }
}

const TYPES: [Chip; 4] = [Chip::Word, Chip::Excel, Chip::PowerPoint, Chip::Pdf];
const ACTIVITIES: [Activity; 3] = [Activity::Created, Activity::Edited, Activity::Shared];
/// Suggested people shown as chips.
const SUGGESTED: usize = 2;

fn activity_index(activity: Activity) -> u32 {
    match activity {
        Activity::Created => 0,
        Activity::Edited => 1,
        Activity::Shared => 2,
    }
}

const fn activity_label(activity: Activity) -> &'static str {
    match activity {
        Activity::Created => "Created",
        Activity::Edited => "Edited",
        Activity::Shared => "Shared with me",
    }
}

/// The "Me" menu's entries: the user's own activity.
const fn my_activity_label(activity: Activity) -> &'static str {
    match activity {
        Activity::Created => "Created by me",
        Activity::Edited => "Edited by me",
        Activity::Shared => "Shared with me",
    }
}

/// A width estimate for chip text at 14 DIPs (Segoe UI averages under 7.5
/// DIPs a character); the text is centred, so a generous estimate only
/// adds padding.
fn text_estimate(text: &str) -> i32 {
    i32::try_from(text.chars().count().min(40)).unwrap_or(40) * 15 / 2
}

/// A person chip: a top person from People's store (a read-only cross-app
/// read, AGENTS.md 5.8) with a plain address, a person chosen in the
/// person search, or a synthetic sample in fixture mode. The photo comes
/// from People's photo store.
struct Suggested {
    /// The stable ID (identity only, never displayed).
    id: String,
    /// Neutralized for display (`text::neutralize`); never the identity.
    name: String,
    /// Lower case; used only in the query (`files::kql_address` checked).
    address: String,
    initials: Option<String>,
    color: u8,
    photo: Option<crate::com::Image>,
}

impl Suggested {
    /// The chip for `person`: display text neutralized once, here, before
    /// it is measured, drawn or named; the address stays the identity.
    fn new(
        locale: &search::Locale,
        person: &companion::people::Person,
        photo: Option<Vec<u8>>,
    ) -> Self {
        Self {
            id: person.id.clone(),
            name: companion::text::neutralize(person.display_name()),
            address: person.email.to_ascii_lowercase(),
            initials: companion::list::initials(
                locale,
                &person.given,
                &person.surname,
                &person.name,
            ),
            color: companion::list::avatar_color(&person.id),
            photo: photo.and_then(|bytes| crate::com::decode(&bytes).ok()),
        }
    }
}

/// The person search (any person, decisions log 2026-11-10): People's
/// stored people as the local tier, Search `person` appended as the server
/// tier. It borrows the search field; the file search text comes back
/// when it closes.
#[derive(Default)]
struct Picker {
    /// The file search text, restored when the picker closes.
    saved: String,
    text: String,
    /// A fresh `FilesUi::picker_generation` on opening and on every text
    /// change; a server answer counts only for it.
    generation: u32,
    server: Vec<companion::people::Person>,
    server_generation: Option<u32>,
    searching: bool,
    /// A failed server search, until the next change.
    notice: Option<String>,
}

/// The current query and filters with a generation: results shown are
/// current only when produced for this generation (AGENTS.md 5.9 (12)).
#[derive(Clone, Debug, Default)]
struct Query {
    text: String,
    kind: Option<Chip>,
    activity: Option<Activity>,
    /// A person chip (index into `FilesUi::people`).
    person: Option<usize>,
    generation: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ActionKind {
    /// Open the way the app menu's setting says.
    Open,
    Web,
    Desktop,
    Location,
    Copy,
    /// Opens `OneDrive`'s Share dialog (issue #5).
    Share,
}

/// The details view's action icons, in control-ID order. Share is last,
/// so the other icons keep their places when it is hidden.
const DETAIL_ACTIONS: [ActionKind; 5] = [
    ActionKind::Copy,
    ActionKind::Web,
    ActionKind::Location,
    ActionKind::Desktop,
    ActionKind::Share,
];

impl ActionKind {
    const fn glyph(self) -> &'static str {
        match self {
            Self::Copy => ICON_LINK,
            Self::Open | Self::Web => ICON_GLOBE,
            Self::Location => ICON_FOLDER,
            Self::Desktop => ICON_DESKTOP,
            Self::Share => ICON_SHARE,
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
        // SAFETY: The parent is the live Files window; the message is scalar.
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
/// sign-in exists). Rows come from the account's `files.bin` and Graph.
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent flags: refresh due, refresh running, account confirmed or not, partial results"
)]
struct Live {
    _source: token::Source,
    directory: Option<Vec<u16>>,
    /// The account the view's stored rows and people were read for (the
    /// token's object ID at launch; empty when none was read). Graph's
    /// confirmed account is compared with it.
    owner: String,
    /// The feed needs a refresh (nothing fresh stored for this account).
    due: bool,
    refreshed: Option<companion::calendar::DateTime>,
    cached: bool,
    cache_unsaved: bool,
    refreshing: bool,
    /// Fresh rows have broker ownership proof, or this session confirmed
    /// the account; otherwise stored rows offer no actions.
    confirmed: bool,
    /// The store's account check failed: actions stay off and the status
    /// line says so (decisions log 2026-11-10).
    unconfirmed: bool,
    /// The cached or fetched initial page has more results.
    feed_partial: bool,
    /// The user's address for "My activity", from `/me` (memory only).
    address: Option<String>,
    /// The server tier and the query generation it was found for.
    server: Vec<File>,
    server_generation: Option<u32>,
    server_partial: bool,
    /// Graph offset after the last successfully received page (raw hits,
    /// including duplicates and entries that could not be displayed).
    server_next: usize,
    /// Top people from People's store with their stored photos, read once
    /// when the store belongs to this account.
    suggestions: Vec<(companion::people::Person, Option<Vec<u8>>)>,
    /// Every person in People's store (the person search's local tier),
    /// read with the suggestions.
    known: Vec<companion::people::Person>,
    /// The token's claims, taken at launch for the account button's
    /// initials.
    claims: Option<companion::token::Claims>,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent view flags: Office open setting, photo asked, search running, progress due"
)]
pub(crate) struct FilesUi {
    parent: HWND,
    retries: super::app::Retries,
    retry_page: usize,
    width: i32,
    height: i32,
    dpi: u32,
    /// The header's "More options" button.
    app_menu: super::settings::Menu,
    popup: Option<Popup>,
    menu_target: Option<(String, bool, u32, u32)>,
    search_label: Child,
    search: Child,
    clear_search: Child,
    smart_submit: Child,
    smart: smart::SmartState,
    status_control: Child,
    /// One button per [`SLOTS`] entry; hidden when not in view.
    chips: Vec<Child>,
    feed: ListUi,
    /// The details view: Back, the title link and the action icons.
    back: Child,
    title: Child,
    details_text: Child,
    actions: Vec<Child>,
    files: Vec<File>,
    people: Vec<Suggested>,
    /// People's stored people (fixture mode: the samples), the person
    /// search's local tier.
    known: Vec<companion::people::Person>,
    /// The person search, while it is open, and its list.
    picker: Option<Picker>,
    /// The last person search generation handed out. It survives closing
    /// the person search, so an answer started in an earlier opening never
    /// matches a later one's text.
    picker_generation: u32,
    picker_list: ListUi,
    query: Query,
    state: State,
    /// A one-off result ("Link copied") shown until the next change.
    notice: Option<String>,
    /// The file whose details are shown: its stable ID and whether it came
    /// from the server tier.
    details: Option<(String, bool)>,
    /// The button under the pointer (hover fills).
    hover: HWND,
    /// Why a hovered row's link can't be opened.
    tip: chrome::Tip,
    /// Open Office files in the desktop app instead of the browser.
    desktop: bool,
    locale: search::Locale,
    live: Option<Live>,
    /// The account generation: every job carries it, and an account change
    /// bumps it so results started for the previous account are dropped.
    account: u32,
    account_gate: worker::AccountGate,
    /// The signed-in user's photo (live mode, memory only).
    photo: Option<crate::com::Image>,
    /// The signed-in user's initials (token claims) while no photo shows.
    monogram: Option<chrome::Monogram>,
    /// The app's own icon (resource 1) for the header; the glyph without it.
    app_icon: Option<crate::com::Image>,
    /// The self-photo cache was checked since this window last reopened.
    photo_asked: bool,
    /// A self-photo cache check or request is still in flight.
    photo_in_flight: bool,
    /// A server search is running for the current query.
    searching: bool,
    /// Offset of the in-flight search.
    search_offset: usize,
    /// Deadline of the current query's debounce timer, if scheduled.
    search_deadline: Option<u64>,
    /// The current query generation, shared with search workers so a
    /// superseded search does not send its request.
    latest_search: alloc::sync::Arc<AtomicU32>,
    #[cfg(test)]
    intercepted_searches: Option<Vec<usize>>,
    /// Progress text may show (its 50 ms delay passed).
    progress_due: bool,
    /// The `OneDrive` account for Share, read once per account generation
    /// (layout and paint ask often). `None` hides Share.
    onedrive: core::cell::OnceCell<Option<String>>,
    /// Declared last: the controls using it are destroyed first.
    font: Font,
}
fn fit_search_notice(notice: &str, mut fits: impl FnMut(&str) -> bool) -> String {
    let progress = "Searching all files...";
    let join = |text: &str| companion::text::concat(&[progress, " \u{b7} ", text]);
    let fitted = companion::status::fit(notice, |part| fits(&join(part)));
    let combined = join(&fitted);
    if fits(&combined) {
        combined
    } else {
        String::from(progress)
    }
}

fn failure_state(cause: Cause, kept: bool) -> State {
    let when = match cause {
        Cause::Deferred(utc) => clock_time(Some(utc)),
        _ => None,
    };
    State::after(graph::failure(cause), kept, when)
}

/// "1 file", "7 files" (or people).
fn count_text(shown: usize, noun: Noun) -> String {
    let mut text = String::new();
    companion::text::push_decimal(&mut text, shown, 1);
    text.push(' ');
    text.push_str(if shown == 1 { noun.one } else { noun.many });
    text
}

/// The person search's status line: progress, a failed server search, or
/// the number of people shown.
fn picker_status(picker: &Picker, shown: usize) -> String {
    if picker.searching {
        return String::from("Searching for people...");
    }
    let count = count_text(shown, PEOPLE_NOUN);
    match &picker.notice {
        Some(notice) => companion::text::concat(&[&count, " \u{b7} ", notice]),
        None => count,
    }
}

/// People's stored people as Files reads them: the suggested chips with
/// their stored photos, and every addressable person (the person search's
/// local tier).
type StoredPeople = (
    Vec<(companion::people::Person, Option<Vec<u8>>)>,
    Vec<companion::people::Person>,
);

#[cfg(test)]
pub(super) fn cached_start_for_test(object: &str) -> (State, bool, usize) {
    let (live, files, state) = load_store(token::source().unwrap(), String::from(object), None);
    (state, live.unwrap().due, files.len())
}

/// The stored files and People's stored people for `object`, the account
/// the view draws for. Each dataset is read under the store mutex only
/// while the store still belongs to `object` (AGENTS.md 5.3), so another
/// app confirming another account after the retention sweep never puts
/// that account's files, people or photos on screen.
#[cfg(test)]
pub(super) fn stored(directory: &[u16], object: &str) -> (files::Feed, StoredPeople) {
    let files = cache::read_files_dataset(directory, object)
        .ok()
        .flatten()
        .unwrap_or_default();
    (files, stored_people(directory, object))
}

/// The account `use_live` says the view's rows were read for.
#[cfg(test)]
pub(super) const TEST_ACCOUNT: &str = "test-account";

#[cfg(test)]
mod search_status_tests {
    use super::fit_search_notice;

    #[test]
    fn search_progress_survives_notice_truncation() {
        let notice = "Details: An exceptionally long file name that cannot fit";
        let fit = |limit| move |text: &str| text.chars().count() <= limit;
        assert_eq!(
            fit_search_notice(notice, fit(100)),
            "Searching all files... \u{b7} Details: An exceptionally long file name that cannot fit"
        );
        let truncated = fit_search_notice(notice, fit(42));
        assert!(truncated.starts_with("Searching all files... \u{b7} Details:"));
        assert!(truncated.chars().count() <= 42);
        assert_eq!(fit_search_notice(notice, fit(23)), "Searching all files...");
        assert_eq!(
            fit_search_notice("extraordinarilylongunbrokenfilename", fit(37)),
            "Searching all files..."
        );
    }
}
