//! People view geometry and native control placement.

use super::{
    AllowedUrl, BANNER_HEIGHT, CARD_ACTIONS, CARD_HEAD, CARD_LINE, CONTENT_TOP, CardAction,
    Contact, DRILL_HEADING, DRILL_TITLE, Drill, EnableWindow, Error, FAVORITE_ROWS, Font, HEADING,
    MARGIN, PeopleUi, Person, ROW, Rect, SEARCH_TOP, SendMessageW, String, WM_SETFONT, Which,
    place, time,
};

impl PeopleUi {
    pub(super) fn dips(&self) -> Result<(i32, i32), Error> {
        let dip = |value: i32| {
            i32::try_from(i64::from(value) * 96 / i64::from(self.dpi.max(1)))
                .map_err(|_| Error::Window)
        };
        Ok((dip(self.width)?, dip(self.height)?))
    }

    /// The status line (with Undo at its end).
    pub(super) const fn status_top(height: i32) -> i32 {
        height - 30
    }

    /// Typing shows the Best match and More results.
    pub(super) fn searching_mode(&self) -> bool {
        self.drill == Drill::None && !self.query.trim().is_empty()
    }

    pub(super) fn banner_shown(&self) -> bool {
        self.drill == Drill::None
            && self.query.trim().is_empty()
            && self.meeting.as_ref().is_some_and(|meeting| {
                !meeting.invitees.is_empty()
                    && time::utc_now().is_ok_and(|now| meeting.in_progress(now.seconds()))
            })
    }

    /// The person the card shows: the profile, else the Best match.
    pub(super) fn card_person(&self) -> Option<&Person> {
        match &self.drill {
            Drill::Profile { id, .. } => self.person(id),
            Drill::None if self.searching_mode() => {
                self.best_id.as_deref().and_then(|id| self.person(id))
            }
            _ => None,
        }
    }

    pub(super) fn card_top(&self) -> i32 {
        if matches!(self.drill, Drill::Profile { .. }) {
            DRILL_TITLE
        } else {
            CONTENT_TOP + HEADING
        }
    }

    pub(super) fn card_height(&self, person: &Person) -> i32 {
        let lines = i32::try_from(self.card_lines(person).len()).unwrap_or(0);
        if lines == 0 {
            CARD_HEAD
        } else {
            CARD_HEAD + 12 + lines * CARD_LINE
        }
    }

    pub(super) fn card_rect(&self, right: i32) -> Option<Rect> {
        let person = self.card_person()?;
        let top = self.card_top();
        Some([MARGIN, top, right, top + self.card_height(person)])
    }

    /// Each list's heading top and area; `None` when hidden.
    pub(super) fn sections(&self, width: i32, height: i32) -> [Option<(i32, Rect)>; 3] {
        let right = width - MARGIN;
        let bottom = Self::status_top(height) - 6;
        let rows = |which: Which| self.lists[which as usize].list().len();
        let fill = |top: i32| {
            [
                MARGIN,
                top + HEADING,
                right,
                bottom.max(top + HEADING + ROW),
            ]
        };
        let mut result = [None; 3];
        match &self.drill {
            Drill::Profile { .. } => {}
            Drill::Meeting => result[2] = Some((DRILL_HEADING, fill(DRILL_HEADING))),
            Drill::None if self.searching_mode() => {
                let mut top = CONTENT_TOP;
                if let Some(card) = self.card_rect(right) {
                    top = card[3] + 12;
                }
                if rows(Which::Top) > 0 || self.best_id.is_none() {
                    result[1] = Some((top, fill(top)));
                }
            }
            Drill::None => {
                let mut top = CONTENT_TOP;
                if self.banner_shown() {
                    top += BANNER_HEIGHT + 12;
                }
                let favorites = rows(Which::Favorites);
                if favorites > 0 {
                    let shown = i32::try_from(favorites.min(FAVORITE_ROWS)).unwrap_or(0);
                    let area = [MARGIN, top + HEADING, right, top + HEADING + shown * ROW];
                    result[0] = Some((top, area));
                    top = area[3] + 8;
                }
                result[1] = Some((top, fill(top)));
            }
        }
        result
    }

    /// A list's heading (also its accessible name).
    pub(super) fn heading(&self, which: Which) -> String {
        match which {
            Which::Top if self.searching_mode() => String::from(if self.best_id.is_some() {
                "More results"
            } else {
                "Results"
            }),
            Which::Invited => {
                let mut text = String::from(which.title());
                text.push_str(" (");
                companion::text::push_decimal(&mut text, self.invited_count(), 1);
                text.push(')');
                text
            }
            _ => String::from(which.title()),
        }
    }

    /// Everyone invited, including those Calendar did not keep.
    pub(super) fn invited_count(&self) -> usize {
        self.meeting.as_ref().map_or(0, |meeting| {
            meeting.invitees.len() + usize::try_from(meeting.more).unwrap_or(0)
        })
    }

    pub(super) const fn account_rect(right: i32) -> Rect {
        [right - 28, 12, right, 40]
    }

    pub(super) const fn clear_rect(right: i32) -> Rect {
        [right - 32, SEARCH_TOP + 4, right - 8, SEARCH_TOP + 28]
    }

    pub(super) const fn back_rect() -> Rect {
        [MARGIN - 6, 12, MARGIN + 22, 40]
    }

    pub(super) const fn banner_rect(right: i32) -> Rect {
        [MARGIN, CONTENT_TOP, right, CONTENT_TOP + BANNER_HEIGHT]
    }

    /// The invitee order toggle's two halves, right of the meeting title.
    pub(super) const fn sort_rect(index: usize, right: i32) -> Rect {
        let left = right - if index == 0 { 80 } else { 40 };
        [left, DRILL_TITLE - 2, left + 40, DRILL_TITLE + 30]
    }

    /// An action button's place on the card's action row.
    pub(super) fn card_action_rect(index: usize, card: Rect) -> Option<Rect> {
        let action = *CARD_ACTIONS.get(index)?;
        let top = card[1] + 96;
        if action == CardAction::More {
            return Some([card[2] - 44, top, card[2] - 12, top + 32]);
        }
        let left = card[0] + 12 + i32::try_from(index).ok()? * 36;
        Some([left, top, left + 32, top + 32])
    }

    pub(super) fn card_action_enabled(&self, action: CardAction, person: &Person) -> bool {
        match action {
            CardAction::More => true,
            _ if !self.confirmed() => false,
            _ => AllowedUrl::contact(Contact::Mail, &person.email).is_some(),
        }
    }

    #[expect(clippy::too_many_lines, reason = "Places every control of every view")]
    pub(super) fn position(&mut self) -> Result<(), Error> {
        let (width, height) = self.dips()?;
        let dpi = self.dpi;
        let right = width - MARGIN;
        let home = self.drill == Drill::None;
        let [left, top, back_right, bottom] = Self::back_rect();
        place(self.back.0, dpi, left, top, back_right, bottom, !home)?;
        place(self.settings.0, dpi, right - 68, 12, right - 40, 40, true)?;
        place(
            self.search_label.0,
            dpi,
            MARGIN,
            SEARCH_TOP,
            MARGIN + 36,
            SEARCH_TOP + 32,
            home,
        )?;
        let typed = !self.query.is_empty();
        place(
            self.search.0,
            dpi,
            MARGIN + 40,
            SEARCH_TOP + 6,
            right - if typed { 40 } else { 16 },
            SEARCH_TOP + 26,
            home,
        )?;
        let [left, top, clear_right, bottom] = Self::clear_rect(right);
        place(
            self.clear_search.0,
            dpi,
            left,
            top,
            clear_right,
            bottom,
            home && typed,
        )?;
        let [left, top, banner_right, bottom] = Self::banner_rect(right);
        place(
            self.banner.0,
            dpi,
            left,
            top,
            banner_right,
            bottom,
            self.banner_shown(),
        )?;
        let card = self.card_rect(right);
        let best = card.filter(|_| home);
        match best {
            Some([left, top, card_right, _]) => {
                place(self.best.0, dpi, left, top, card_right, top + 92, true)?;
            }
            None => place(self.best.0, dpi, 0, 0, 1, 1, false)?,
        }
        let profile = card.filter(|_| !home);
        match profile {
            Some([left, top, card_right, bottom]) => {
                place(self.card_text.0, dpi, left, top, card_right, bottom, true)?;
            }
            None => place(self.card_text.0, dpi, 0, 0, 1, 1, false)?,
        }
        let person = self.card_person();
        for (index, (action, child)) in CARD_ACTIONS.iter().zip(&self.card_actions).enumerate() {
            let control = child.0;
            match card.and_then(|card| Self::card_action_rect(index, card)) {
                Some([left, top, action_right, bottom]) => {
                    place(control, dpi, left, top, action_right, bottom, true)?;
                }
                None => place(control, dpi, 0, 0, 1, 1, false)?,
            }
            // A dimmed action is disabled for UI Automation and the
            // keyboard too, not only drawn that way.
            let enabled = person.is_some_and(|person| self.card_action_enabled(*action, person));
            // SAFETY: The control is a live child of this thread's window.
            unsafe { EnableWindow(control, i32::from(enabled)) };
        }
        let meeting = self.drill == Drill::Meeting;
        let [left, top, title_right, bottom] = Self::meeting_title_rect(right);
        place(
            self.meeting_title.0,
            dpi,
            left,
            top,
            title_right,
            bottom,
            meeting,
        )?;
        for (index, child) in self.sort.iter().enumerate() {
            let [left, top, sort_right, bottom] = Self::sort_rect(index, right);
            place(child.0, dpi, left, top, sort_right, bottom, meeting)?;
        }
        let sections = self.sections(width, height);
        for (list, section) in self.lists.iter_mut().zip(sections) {
            list.set_shown(section.is_some())?;
            // A hidden list collapses to an empty area at the content top.
            let area = section.map_or([MARGIN, CONTENT_TOP, right, CONTENT_TOP], |(_, area)| area);
            list.layout(area, dpi)?;
        }
        let status = Self::status_top(height);
        self.persona.position(
            [
                MARGIN,
                profile.map_or(CONTENT_TOP, |card| card[3] + 8),
                right,
                status - 8,
            ],
            dpi,
            matches!(self.drill, Drill::Profile { .. }),
        )?;
        place(
            self.undo.0,
            dpi,
            right - 56,
            status - 6,
            right,
            status + 22,
            self.removed.is_some(),
        )?;
        place(
            self.status_control.0,
            dpi,
            MARGIN,
            status,
            right - 64,
            status + 16,
            true,
        )?;
        Ok(())
    }

    pub(super) fn layout(&mut self, width: u32, height: u32, dpi: u32) -> Result<(), Error> {
        if dpi != self.dpi {
            let font = Font::new(dpi)?;
            // SAFETY: The edit is live; the new font is kept before the old
            // one is released by the assignment.
            unsafe { SendMessageW(self.search.0, WM_SETFONT, font.0 as usize, 0) };
            self.font = font;
        }
        self.width = i32::try_from(width).map_err(|_| Error::Window)?;
        self.height = i32::try_from(height).map_err(|_| Error::Window)?;
        self.dpi = dpi;
        self.position()?;
        self.search_photos();
        Ok(())
    }
}
