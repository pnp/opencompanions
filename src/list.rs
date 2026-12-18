#![forbid(unsafe_code)]
//! The list core shared by Files and People (`docs/files-design.md`,
//! `docs/people-design.md`): rows with a leading glyph or initials and two
//! text lines, local filtering, selection, hover and keyboard movement, and
//! the rows' accessible names. It holds no window or drawing state; the UI
//! layer places one native proxy per visible row and draws from this model.

use alloc::string::String;
use alloc::vec::Vec;

use crate::files::Kind;
use crate::text::neutralize;

/// What a row starts with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Leading {
    /// A file type glyph, coloured by the kind from the real extension.
    File { kind: Kind, extension: String },
    /// A circle in one of [`AVATAR_COLORS`] colours with one or two
    /// letters, or a person glyph when no initials can be derived.
    Avatar { initials: Option<String>, color: u8 },
}

/// The number of avatar colours the UI provides.
pub const AVATAR_COLORS: u8 = 10;

/// A stable avatar colour for a person ID (FNV-1a over its bytes). The
/// display name is not used, so renaming does not change the colour and
/// two people with the same name usually differ.
#[must_use]
pub fn avatar_color(id: &str) -> u8 {
    let hash = id.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    #[expect(
        clippy::cast_possible_truncation,
        reason = "The remainder is below AVATAR_COLORS"
    )]
    let color = (hash % u32::from(AVATAR_COLORS)) as u8;
    color
}

/// A person's avatar: initials when they can be derived, the person glyph
/// otherwise, in the colour for `id`.
#[must_use]
pub fn avatar(text: &impl Text, id: &str, given: &str, surname: &str, display: &str) -> Leading {
    Leading::Avatar {
        initials: initials(text, given, surname, display),
        color: avatar_color(id),
    }
}

/// Locale-aware text operations the list needs. The app implements them
/// with the Windows NLS functions (NFC normalization, linguistic
/// case-insensitive matching, linguistic uppercasing); there are no case
/// tables here.
pub trait Text {
    /// Whether `word` occurs in `text`, ignoring case.
    fn contains(&self, text: &str, word: &str) -> bool;
    /// The first grapheme of `text` that starts with a letter, uppercased.
    fn initial(&self, text: &str) -> Option<String>;
}

/// Initials from the given name and surname, or else from the first and
/// last words of the display name. `None` without a usable letter (digits,
/// symbols, emoji or empty text).
#[must_use]
pub fn initials(text: &impl Text, given: &str, surname: &str, display: &str) -> Option<String> {
    let named = (text.initial(given), text.initial(surname));
    let (first, last) = if named.0.is_some() || named.1.is_some() {
        named
    } else {
        let mut words = display
            .split_whitespace()
            .filter_map(|word| text.initial(word));
        let first = words.next();
        (first, words.next_back())
    };
    let letters: String = [first, last].into_iter().flatten().collect();
    (!letters.is_empty()).then_some(letters)
}

/// Why a row's open actions are disabled. The NUL ends the literal in the
/// binary, so the next string cannot follow "here." and read as a hostname
/// in the privacy scan.
const UNAVAILABLE: &str = "This file's link can't be opened here.\0";

/// Why a row's open actions are disabled: its tooltip, accessible
/// description and status message.
#[must_use]
pub fn unavailable() -> &'static str {
    UNAVAILABLE.get(..UNAVAILABLE.len() - 1).unwrap_or_default()
}

/// One row. All text is plain, untrusted text: it is drawn and announced,
/// never interpreted.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    /// The entity ID, used to keep the selection across filtering and to
    /// deduplicate tiers.
    pub id: String,
    pub leading: Leading,
    pub primary: String,
    pub secondary: String,
    pub sensitivity: Option<crate::files::SensitivityLabel>,
    /// Whether the row has an action (an allowed link); otherwise its open
    /// actions are disabled and it says why.
    pub actionable: bool,
}

impl Row {
    /// A row whose text is neutralized for display (`text::neutralize`).
    #[must_use]
    pub fn new(
        id: String,
        leading: Leading,
        primary: &str,
        secondary: &str,
        actionable: bool,
    ) -> Self {
        Self {
            id,
            leading,
            primary: neutralize(primary),
            secondary: neutralize(secondary),
            sensitivity: None,
            actionable,
        }
    }

    /// The proxy's accessible name: both lines, and why a row can't be
    /// opened (a list item has no settable description, so the name carries
    /// it).
    #[must_use]
    pub fn accessible_name(&self) -> String {
        let mut name = self.primary.clone();
        // The kind stands in for the extension a row does not show.
        if let Leading::File { kind, .. } = &self.leading {
            if *kind != Kind::Other {
                name.push_str(", ");
                name.push_str(kind.label());
            }
        }
        if !self.secondary.is_empty() {
            name.push_str(", ");
            name.push_str(&self.secondary);
        }
        if let Some(label) = &self.sensitivity {
            name.push_str(". ");
            name.push_str(&label.accessible_name());
        }
        if !self.actionable {
            name.push_str(". ");
            name.push_str(unavailable());
        }
        name
    }

    /// Whether every word of the query occurs in either line, ignoring
    /// case, so "name location" matches across fields.
    fn matches(&self, text: &impl Text, words: &[&str]) -> bool {
        words
            .iter()
            .all(|word| text.contains(&self.primary, word) || text.contains(&self.secondary, word))
    }
}

/// Where keyboard focus is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Focus {
    Search,
    /// A position in the visible (filtered) rows.
    Row(usize),
}

/// A navigation key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

/// The strength a row's quick action is drawn with ([`List::action_ink`]).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ink {
    /// The hovered or focused row: the actions it offers, at full strength.
    Full,
    /// Every other row: available, but muted until the row is active.
    Rest,
    /// Not available for this row: fainter than [`Ink::Rest`].
    Disabled,
}

/// The list model: rows in the order given (the server's ranking is never
/// changed), the visible subset, focus, hover and scroll, in DIPs.
#[derive(Clone, Debug)]
pub struct List {
    rows: Vec<Row>,
    /// Rows from this index on are the server tier: shown as Graph ranked
    /// them, never filtered locally (Graph already matched them), except
    /// that a row whose ID is visible in the local tier is not repeated.
    server_from: usize,
    visible: Vec<usize>,
    focus: Focus,
    hover: Option<usize>,
    scroll: i32,
    row_height: i32,
    viewport: i32,
}

impl List {
    /// A list with rows of `row_height` DIPs shown in `viewport` DIPs.
    #[must_use]
    pub fn new(row_height: i32, viewport: i32) -> Self {
        Self {
            rows: Vec::new(),
            server_from: 0,
            visible: Vec::new(),
            focus: Focus::Search,
            hover: None,
            scroll: 0,
            row_height: row_height.max(1),
            viewport: viewport.max(0),
        }
    }

    /// Replaces the rows: the local tier first, then server rows appended in
    /// their own order (AGENTS.md 5.8). Repeats of a stable ID within one
    /// tier are skipped; across tiers, a server row is hidden only while the
    /// same ID is visible in the local tier (see [`List::set_filter`]). The
    /// filter is kept; the focused row keeps focus if it is still visible.
    pub fn set_rows(&mut self, local: Vec<Row>, server: Vec<Row>, query: &str, text: &impl Text) {
        let focused = self.focused_id();
        let mut rows: Vec<Row> = Vec::with_capacity(local.len() + server.len());
        let add = |rows: &mut Vec<Row>, from: usize, row: Row| {
            if !rows
                .get(from..)
                .is_some_and(|tier| tier.iter().any(|existing| existing.id == row.id))
            {
                rows.push(row);
            }
        };
        for row in local {
            add(&mut rows, 0, row);
        }
        self.server_from = rows.len();
        for row in server {
            add(&mut rows, self.server_from, row);
        }
        self.rows = rows;
        self.filter_by(query, text, focused.as_deref());
    }

    fn focused_id(&self) -> Option<String> {
        match self.focus {
            Focus::Row(position) => self.row(position).map(|row| row.id.clone()),
            Focus::Search => None,
        }
    }

    /// Filters locally by every word of `query`. A query change resets the
    /// selection to none (AGENTS.md 5.9 (9)); `set_rows` (a refresh) keeps
    /// focus on a surviving row instead.
    pub fn set_filter(&mut self, query: &str, text: &impl Text) {
        self.filter_by(query, text, None);
        self.scroll = 0;
    }

    fn filter_by(&mut self, query: &str, text: &impl Text, focused: Option<&str>) {
        let words: Vec<&str> = query.split_whitespace().collect();
        let (local, server) = self.rows.split_at(self.server_from.min(self.rows.len()));
        let mut visible: Vec<usize> = local
            .iter()
            .enumerate()
            .filter(|(_, row)| row.matches(text, &words))
            .map(|(index, _)| index)
            .collect();
        // Only local indices resolve in `local`, so this asks whether the ID
        // is visible in the local tier.
        for (offset, row) in server.iter().enumerate() {
            let shown_locally = visible
                .iter()
                .any(|&index| local.get(index).is_some_and(|other| other.id == row.id));
            if !shown_locally {
                visible.push(local.len() + offset);
            }
        }
        self.visible = visible;
        self.hover = None;
        self.focus = focused
            .and_then(|id| {
                self.visible
                    .iter()
                    .position(|&index| self.rows.get(index).is_some_and(|row| row.id == id))
            })
            .map_or(Focus::Search, Focus::Row);
        self.clamp_scroll();
        if let Focus::Row(position) = self.focus {
            self.reveal(position);
        }
    }

    /// The visible rows, in order.
    pub fn visible(&self) -> impl Iterator<Item = &Row> {
        self.visible
            .iter()
            .filter_map(|&index| self.rows.get(index))
    }

    /// The visible row at `position`.
    #[must_use]
    pub fn row(&self, position: usize) -> Option<&Row> {
        self.rows.get(*self.visible.get(position)?)
    }

    /// Whether the visible row at `position` is in the server tier. A
    /// server row can share its ID with a hidden local row, so a caller
    /// resolves the row's record from this tier's source.
    #[must_use]
    pub fn from_server(&self, position: usize) -> bool {
        self.visible
            .get(position)
            .is_some_and(|&index| index >= self.server_from)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.visible.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.visible.is_empty()
    }

    #[must_use]
    pub const fn focus(&self) -> Focus {
        self.focus
    }

    #[must_use]
    pub const fn hover(&self) -> Option<usize> {
        self.hover
    }

    /// How a quick action on the row at `position` is drawn: full strength
    /// on the hovered or focused row, muted at rest, and disabled (on any
    /// row) when it cannot run, so a disabled action never looks merely
    /// resting.
    #[must_use]
    pub fn action_ink(&self, position: usize, enabled: bool) -> Ink {
        if !enabled {
            Ink::Disabled
        } else if self.hover == Some(position) || self.focus == Focus::Row(position) {
            Ink::Full
        } else {
            Ink::Rest
        }
    }

    #[must_use]
    pub const fn scroll(&self) -> i32 {
        self.scroll
    }

    #[must_use]
    pub fn viewport_rows(&self) -> core::ops::Range<usize> {
        let first = usize::try_from(self.scroll / self.row_height).unwrap_or(0);
        if self.viewport == 0 {
            return first..first;
        }
        let end = (i64::from(self.scroll) + i64::from(self.viewport) + i64::from(self.row_height)
            - 1)
            / i64::from(self.row_height);
        first
            ..usize::try_from(end)
                .unwrap_or(first)
                .min(self.visible.len())
    }

    fn page(&self) -> usize {
        usize::try_from(self.viewport / self.row_height)
            .unwrap_or(0)
            .max(1)
    }

    /// Moves focus for a key, from the search field or a row, and scrolls
    /// the focused row into view. Down from search reaches the first row; Up
    /// from the first row returns to search. Returns the new focus.
    pub fn key(&mut self, key: Key) -> Focus {
        let Some(last) = self.visible.len().checked_sub(1) else {
            self.focus = Focus::Search;
            return self.focus;
        };
        let page = self.page();
        self.focus = match (self.focus, key) {
            (Focus::Search, Key::Down | Key::PageDown) | (_, Key::Home) => Focus::Row(0),
            (Focus::Search | Focus::Row(0), Key::Up) | (Focus::Search, Key::PageUp) => {
                Focus::Search
            }
            (_, Key::End) => Focus::Row(last),
            (Focus::Row(at), Key::Up) => Focus::Row(at - 1),
            (Focus::Row(at), Key::Down) => Focus::Row((at + 1).min(last)),
            (Focus::Row(at), Key::PageUp) => Focus::Row(at.saturating_sub(page)),
            (Focus::Row(at), Key::PageDown) => Focus::Row((at + page).min(last)),
        };
        if let Focus::Row(position) = self.focus {
            self.reveal(position);
        }
        self.focus
    }

    /// Focuses a row directly (a click, or a proxy receiving focus).
    pub fn select(&mut self, position: usize) -> bool {
        if position >= self.visible.len() {
            return false;
        }
        self.focus = Focus::Row(position);
        self.reveal(position);
        true
    }

    /// The row under `y` (DIPs from the list top), for hover; `None` leaves
    /// hover. Returns whether hover changed.
    pub fn hover_at(&mut self, y: Option<i32>) -> bool {
        let next = y
            .filter(|y| (0..self.viewport).contains(y))
            .and_then(|y| usize::try_from((y + self.scroll) / self.row_height).ok())
            .filter(|position| *position < self.visible.len());
        let changed = next != self.hover;
        self.hover = next;
        changed
    }

    /// Changes the viewport height (a layout change), keeping focus visible.
    pub fn set_viewport(&mut self, viewport: i32) {
        self.viewport = viewport.max(0);
        self.clamp_scroll();
        if let Focus::Row(position) = self.focus {
            self.reveal(position);
        }
    }

    /// Scrolls by `delta` DIPs within the content.
    pub fn scroll_by(&mut self, delta: i32) {
        self.scroll = self.scroll.saturating_add(delta);
        self.clamp_scroll();
    }

    /// The top and bottom of the visible row at `position`, in DIPs from the
    /// list top after scrolling; it may lie outside the viewport.
    #[must_use]
    pub fn row_span(&self, position: usize) -> Option<(i32, i32)> {
        let index = i32::try_from(position)
            .ok()
            .filter(|_| position < self.visible.len())?;
        let top = index.checked_mul(self.row_height)? - self.scroll;
        Some((top, top + self.row_height))
    }

    fn content(&self) -> i32 {
        i32::try_from(self.visible.len())
            .unwrap_or(i32::MAX)
            .saturating_mul(self.row_height)
    }

    /// The largest scroll position: the rows' height beyond the viewport.
    #[must_use]
    pub fn max_scroll(&self) -> i32 {
        (self.content() - self.viewport).max(0)
    }

    fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.clamp(0, self.max_scroll());
    }

    fn reveal(&mut self, position: usize) {
        let Some((top, bottom)) = self.row_span(position) else {
            return;
        };
        if top < 0 {
            self.scroll += top;
        } else if bottom > self.viewport {
            self.scroll += bottom - self.viewport;
        }
        self.clamp_scroll();
    }
}
