//! People native canvas painting.

use super::{
    Align, CARD_ACTIONS, CARD_HEAD, CARD_LINE, CONTENT_TOP, Canvas, DRILL_TITLE, Drill, GetFocus,
    HWND, ICON_BACK, ICON_CLOSE, ICON_LIST, ICON_MORE, ICON_PEOPLE, ICON_SORT, MARGIN, Mark,
    Palette, PeopleUi, Person, Presence, Rect, SEARCH_TOP, SECTIONS, String, TextStyle, Theme, Vec,
    Which, chrome, list_ui, motion, palette,
};

impl PeopleUi {
    pub(super) fn paint_view(&self, canvas: &mut Canvas<'_>, theme: Theme, mica: bool) {
        let colors = palette(theme);
        let Ok((width, height)) = self.dips() else {
            return;
        };
        // SAFETY: GetFocus reads this thread's focus window.
        let focus = unsafe { GetFocus() };
        let right = width - MARGIN;
        if !mica {
            canvas.fill([0, 0, width, height], 0.0, &colors.base);
        }
        self.paint_header(canvas, (&colors, theme), right, focus);
        if self.drill == Drill::None {
            chrome::paint_search(
                canvas,
                theme,
                [MARGIN, SEARCH_TOP, right, SEARCH_TOP + 32],
                focus == self.search.0,
            );
            if !self.query.is_empty() {
                let clear = Self::clear_rect(right);
                self.paint_button(
                    canvas,
                    &colors,
                    (clear, ICON_CLOSE),
                    self.clear_search.0,
                    focus,
                );
            }
        }
        if self.banner_shown() {
            self.paint_banner(canvas, (&colors, theme), right, focus);
        }
        if self.drill == Drill::Meeting {
            self.paint_meeting_title(canvas, &colors, right, focus);
        }
        if let (Some(person), Some(card)) = (self.card_person(), self.card_rect(right)) {
            if self.drill == Drill::None {
                canvas.text(
                    "Best match",
                    [MARGIN, CONTENT_TOP, right, CONTENT_TOP + 22],
                    TextStyle::Title,
                    Align::Leading,
                    &colors.text,
                );
            }
            self.paint_card(canvas, (&colors, theme), person, card, focus);
        }
        self.paint_sections(canvas, theme, &colors, width, height);
        self.persona
            .paint(canvas, theme, &self.photos, self.hover, focus);
        self.paint_status(canvas, &colors, focus, right, height);
    }

    /// The app icon and name (after Back in a drill-in), "…" and the
    /// signed-in user's picture with their presence badge.
    pub(super) fn paint_header(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        right: i32,
        focus: HWND,
    ) {
        let mark = (self.app_icon.as_ref(), ICON_PEOPLE);
        if self.drill == Drill::None {
            chrome::paint_header(canvas, theme, mark, "People", right - 80);
        } else {
            self.paint_button(
                canvas,
                colors,
                (Self::back_rect(), ICON_BACK),
                self.back.0,
                focus,
            );
            chrome::paint_brand(canvas, theme, mark, "People", [MARGIN + 28, right - 80]);
        }
        self.paint_button(
            canvas,
            colors,
            ([right - 68, 12, right - 40, 40], ICON_MORE),
            self.settings.0,
            focus,
        );
        chrome::paint_account(
            canvas,
            theme,
            Self::account_rect(right),
            (self.me.as_ref(), self.monogram.as_ref()),
        );
        if let Some(presence) = self.my_presence() {
            list_ui::paint_badge(canvas, theme, presence, Self::account_rect(right), 12);
        }
    }

    /// The signed-in user's presence from Teams (issue #77), when known.
    pub(super) fn my_presence(&self) -> Option<Presence> {
        self.photos.presence(&self.live.as_ref()?.object)
    }

    /// A glyph button: hover fill, focus ring.
    pub(super) fn paint_button(
        &self,
        canvas: &mut Canvas<'_>,
        colors: &Palette,
        (bounds, glyph): (Rect, &str),
        control: HWND,
        focus: HWND,
    ) {
        if self.hover == control {
            canvas.fill(bounds, 4.0, motion::subtle_fill(colors, control));
        }
        let style = if bounds[2] - bounds[0] < 24 {
            TextStyle::Glyph
        } else {
            TextStyle::Icon
        };
        canvas.text(glyph, bounds, style, Align::Center, &colors.text);
        if focus == control {
            canvas.stroke(bounds, 4.0, 2.0, &colors.text);
        }
    }

    /// The meeting banner (docs/visual-spec.md "Meeting banner"): padding
    /// 12, radius 12, an avatar stack of up to three with "+N", the title
    /// and up to two lines of names.
    #[expect(
        clippy::too_many_lines,
        reason = "The banner: stack, title and two wrapped lines"
    )]
    pub(super) fn paint_banner(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        right: i32,
        focus: HWND,
    ) {
        let Some(meeting) = &self.meeting else {
            return;
        };
        let bounds = Self::banner_rect(right);
        let fill = if self.hover == self.banner.0 {
            &colors.card_hover
        } else {
            &colors.card
        };
        canvas.fill(bounds, 12.0, fill);
        canvas.stroke(bounds, 12.0, 1.0, &colors.border);
        let top = bounds[1] + 12;
        let mut left = bounds[0] + 12;
        let invitees = self.invitees_in_meeting_order(meeting);
        let shown = invitees.len().min(3);
        for (person, _) in invitees.iter().take(shown) {
            let square = [left, top, left + 48, top + 48];
            canvas.fill([left - 2, top - 2, left + 50, top + 50], 26.0, fill);
            let leading = person.row(&self.locale).leading;
            if let companion::list::Leading::Avatar { initials, color } = &leading {
                list_ui::paint_avatar(
                    canvas,
                    theme,
                    (initials.as_deref(), *color),
                    self.photos.get(&person.id),
                    None,
                    (square, 16),
                );
            }
            left += 32;
        }
        let others = self.invited_count().saturating_sub(shown);
        if others > 0 {
            let square = [left, top, left + 48, top + 48];
            canvas.fill([left - 2, top - 2, left + 50, top + 50], 26.0, fill);
            canvas.fill(square, 24.0, &colors.card);
            canvas.stroke(square, 24.0, 1.0, &colors.border);
            let mut text = String::from("+");
            companion::text::push_decimal(&mut text, others, 1);
            canvas.text(
                &text,
                square,
                TextStyle::BodyStrong,
                Align::Center,
                &colors.text,
            );
            left += 32;
        }
        let text_left = left + 16 + 12;
        canvas.text(
            Which::Invited.title(),
            [text_left, top, bounds[2] - 12, top + 20],
            TextStyle::BodyStrong,
            Align::Leading,
            &colors.text,
        );
        // The names fill the first line; the rest go on the second.
        let mut parts: Vec<String> = self.banner_names(meeting);
        let more = self.invited_count().saturating_sub(parts.len());
        if more > 0 {
            let mut tail = String::from("plus ");
            companion::text::push_decimal(&mut tail, more, 1);
            tail.push_str(if more == 1 { " other" } else { " others" });
            parts.push(tail);
        }
        let available = bounds[2] - 12 - text_left;
        let mut first = String::new();
        let mut split = parts.len();
        for (index, part) in parts.iter().enumerate() {
            let mut candidate = first.clone();
            if !candidate.is_empty() {
                candidate.push_str(", ");
            }
            candidate.push_str(part);
            if index > 0 {
                candidate.push(',');
            }
            if index > 0 && canvas.text_width(&candidate, TextStyle::Caption) > available {
                split = index;
                break;
            }
            if !first.is_empty() {
                first.push_str(", ");
            }
            first.push_str(part);
        }
        if split < parts.len() {
            first.push(',');
        }
        let second = companion::text::join(&parts[split..], ", ");
        for (index, line) in [first, second].iter().enumerate() {
            let line_top = top + 22 + 16 * i32::try_from(index).unwrap_or(0);
            canvas.text(
                line,
                [text_left, line_top, bounds[2] - 12, line_top + 16],
                TextStyle::Caption,
                Align::Leading,
                &colors.text2,
            );
        }
        if focus == self.banner.0 {
            canvas.stroke(
                [bounds[0] - 3, bounds[1] - 3, bounds[2] + 3, bounds[3] + 3],
                14.0,
                2.0,
                &colors.text,
            );
        }
    }

    /// The meeting drill-in's title: the neutralized subject, else
    /// "Meeting".
    pub(super) fn meeting_subject(&self) -> String {
        self.meeting
            .as_ref()
            .map(|meeting| companion::text::neutralize(meeting.subject.trim()))
            .filter(|subject| !subject.is_empty())
            .unwrap_or_else(|| String::from("Meeting"))
    }

    pub(super) const fn meeting_title_rect(right: i32) -> Rect {
        [MARGIN, DRILL_TITLE + 2, right - 92, DRILL_TITLE + 26]
    }

    /// The meeting drill-in's title (the subject) and the order toggle.
    pub(super) fn paint_meeting_title(
        &self,
        canvas: &mut Canvas<'_>,
        colors: &Palette,
        right: i32,
        focus: HWND,
    ) {
        canvas.text(
            &self.meeting_subject(),
            Self::meeting_title_rect(right),
            TextStyle::Title,
            Align::Leading,
            &colors.text,
        );
        let whole = [right - 80, DRILL_TITLE - 2, right, DRILL_TITLE + 30];
        canvas.fill(whole, 6.0, &colors.soft);
        for (index, (child, glyph)) in self.sort.iter().zip([ICON_LIST, ICON_SORT]).enumerate() {
            let bounds = Self::sort_rect(index, right);
            if self.alphabetical == (index == 1) {
                canvas.fill(bounds, 6.0, &colors.card);
                canvas.stroke(bounds, 6.0, 1.0, &colors.border);
                canvas.fill(
                    [bounds[0] + 12, bounds[3] - 4, bounds[2] - 12, bounds[3] - 2],
                    1.0,
                    &colors.accent,
                );
            } else if self.hover == child.0 {
                canvas.fill(bounds, 6.0, motion::subtle_fill(colors, child.0));
            }
            canvas.text(glyph, bounds, TextStyle::Icon, Align::Center, &colors.text);
            if focus == child.0 {
                canvas.stroke(bounds, 6.0, 2.0, &colors.text);
            }
        }
    }

    /// The person card (docs/visual-spec.md "Best match card"): avatar 72
    /// with a large badge, name 16/22 semibold, details, the action row,
    /// then the extended information under a divider.
    pub(super) fn paint_card(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        person: &Person,
        card: Rect,
        focus: HWND,
    ) {
        let [left, top, right, _] = card;
        let best = self.drill == Drill::None;
        let fill = if best && self.hover == self.best.0 {
            &colors.card_hover
        } else {
            &colors.card
        };
        canvas.fill(card, 6.0, fill);
        canvas.stroke(card, 6.0, 1.0, &colors.border);
        if best && focus == self.best.0 {
            canvas.fill([left, top + 16, left + 4, top + 88], 2.0, &colors.accent);
        }
        let row = person.row(&self.locale);
        if let companion::list::Leading::Avatar { initials, color } = &row.leading {
            list_ui::paint_avatar(
                canvas,
                theme,
                (initials.as_deref(), *color),
                self.photos.get(&person.id),
                self.photos.presence(&person.id),
                ([left + 16, top + 16, left + 88, top + 88], 16),
            );
        }
        let text_left = left + 104;
        canvas.text(
            &row.primary,
            [text_left, top + 18, right - 16, top + 40],
            TextStyle::Title,
            Align::Leading,
            &colors.text,
        );
        for (index, line) in person.details().iter().skip(1).take(2).enumerate() {
            let line_top = top + 44 + 18 * i32::try_from(index).unwrap_or(0);
            canvas.text(
                line,
                [text_left, line_top, right - 16, line_top + 16],
                TextStyle::Caption,
                Align::Leading,
                if index == 0 {
                    &colors.text2
                } else {
                    &colors.text3
                },
            );
        }
        for (index, action) in CARD_ACTIONS.iter().enumerate() {
            let Some(bounds) = Self::card_action_rect(index, card) else {
                continue;
            };
            let control = self.card_actions[index].0;
            if self.hover == control {
                canvas.fill(bounds, 4.0, motion::subtle_fill(colors, control));
            }
            let ink = if self.card_action_enabled(*action, person) {
                &colors.text
            } else {
                &colors.text3
            };
            canvas.text(action.glyph(), bounds, TextStyle::Icon, Align::Center, ink);
            if focus == control {
                canvas.stroke(bounds, 4.0, 2.0, &colors.text);
            }
        }
        let lines = self.card_lines(person);
        if lines.is_empty() {
            return;
        }
        canvas.fill(
            [left + 1, top + CARD_HEAD, right - 1, top + CARD_HEAD + 1],
            0.0,
            &colors.divider,
        );
        let mut line_top = top + CARD_HEAD + 8;
        for (mark, text) in &lines {
            match mark {
                Mark::Badge(presence) => list_ui::paint_badge(
                    canvas,
                    theme,
                    *presence,
                    [left + 16, line_top + 4, left + 32, line_top + 20],
                    16,
                ),
                Mark::Icon(glyph) => canvas.text(
                    glyph,
                    [left + 14, line_top + 2, left + 34, line_top + 22],
                    TextStyle::Icon,
                    Align::Center,
                    &colors.text2,
                ),
            }
            canvas.text(
                text,
                [left + 44, line_top + 2, right - 16, line_top + 22],
                TextStyle::Body,
                Align::Leading,
                &colors.text,
            );
            line_top += CARD_LINE;
        }
    }

    pub(super) fn paint_sections(
        &self,
        canvas: &mut Canvas<'_>,
        theme: Theme,
        colors: &Palette,
        width: i32,
        height: i32,
    ) {
        let right = width - MARGIN;
        for (which, section) in SECTIONS.into_iter().zip(self.sections(width, height)) {
            let Some((heading, area)) = section else {
                continue;
            };
            canvas.text(
                &self.heading(which),
                [MARGIN, heading, right, heading + 22],
                TextStyle::Title,
                Align::Leading,
                &colors.text,
            );
            let list = &self.lists[which as usize];
            list.paint(canvas, theme, &self.photos);
            if list.list().is_empty() {
                let text = match which {
                    Which::Top if self.searching_mode() => "No people found",
                    Which::Invited => "No invitees to show",
                    _ => "No people to show",
                };
                canvas.text(
                    text,
                    [area[0], area[1], area[2], area[1] + 40],
                    TextStyle::Body,
                    Align::Center,
                    &colors.text3,
                );
            }
        }
    }

    pub(super) fn paint_status(
        &self,
        canvas: &mut Canvas<'_>,
        colors: &Palette,
        focus: HWND,
        right: i32,
        height: i32,
    ) {
        let status = Self::status_top(height);
        // Undo, when offered, keeps the line's end.
        let end = if self.removed.is_some() {
            right - 64
        } else {
            right
        };
        chrome::paint_status(
            canvas,
            &self.status_text(),
            [MARGIN + 4, status, end, status + 16],
            &colors.text3,
        );
        if self.removed.is_some() {
            let bounds = [right - 56, status - 6, right, status + 22];
            canvas.text(
                "Undo",
                bounds,
                TextStyle::Caption,
                Align::Center,
                &colors.accent,
            );
            if focus == self.undo.0 {
                canvas.stroke(bounds, 6.0, 2.0, &colors.text);
            }
        }
    }
}
