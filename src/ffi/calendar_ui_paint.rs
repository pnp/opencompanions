#[path = "calendar_category_paint.rs"]
mod category_paint;
use super::{
    Align, CARD_HEADER, CONTENT, CalendarUi, Canvas, Card, Color, DATE_TOP, EVENT_COLORS, Event,
    FOOTER, GRID_PAD, GUTTER, GetFocus, HOUR, HWND, ICON_AGENDA, ICON_BACK, ICON_CALENDAR,
    ICON_CARETS, ICON_CLOSE, ICON_DAY, ICON_DOWN, ICON_MORE, ICON_UP, ICON_VIDEO, IsWindowEnabled,
    Layout, ListRow, MARGIN, Palette, Rect, SEARCH_TOP, String, TextStyle, Theme, TodayControl,
    View, WEEK_TOP, chrome, grid_rules, inflate, motion, palette, push_decimal, rect, rgb,
    row_detail, search, time,
};

impl CalendarUi {
    /// A quick result (docs/visual-spec.md, Calendar search): the event's
    /// colour bar, a date tile, the title with the query in bold, the time,
    /// and the "…".
    fn paint_result_row(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        layout: Layout,
        (index, row): (usize, &ListRow),
        query: &str,
    ) {
        let (Some(card), Some(bounds)) = (self.cards.get(index), self.card_rect(layout, index))
        else {
            return;
        };
        let Some(event) = self.events().get(card.placement.event) else {
            return;
        };
        let [left, top, right, bottom] = bounds;
        if self.hover == card.window.0 || self.selected_event == Some(card.placement.event) {
            canvas.fill(bounds, 8.0, motion::subtle_fill(colors, card.window.0));
        }
        let [_, _, line] = EVENT_COLORS[card.placement.event % EVENT_COLORS.len()];
        let line = if theme.high_contrast {
            colors.text
        } else {
            line
        };
        canvas.fill(rect(left, top + 8, left + 4, bottom - 8), 2.0, &line);
        let tile = rect(left + 16, top + 8, left + 64, bottom - 8);
        canvas.fill(tile, 6.0, &colors.card);
        canvas.stroke(tile, 6.0, 1.0, &colors.border);
        canvas.text(
            &row.label,
            rect(tile[0], tile[1] + 4, tile[2], tile[1] + 24),
            TextStyle::Caption,
            Align::Center,
            &colors.text2,
        );
        canvas.text(
            &row.day,
            rect(tile[0], tile[1] + 22, tile[2], tile[3] - 4),
            TextStyle::BodyStrong,
            Align::Center,
            &colors.text,
        );
        let locale = search::Locale::default();
        canvas.text_marked(
            &event.subject,
            rect(left + 76, top + 12, right - 44, top + 32),
            TextStyle::Body,
            &colors.text,
            |text| locale.marks(text, query),
        );
        canvas.text(
            &card.time,
            rect(left + 76, top + 34, right - 44, top + 52),
            TextStyle::Caption,
            Align::Leading,
            &colors.text2,
        );
        if let Some(more) = self.more_rect(layout, index) {
            canvas.text(
                ICON_MORE,
                more,
                TextStyle::Icon,
                Align::Center,
                &colors.text2,
            );
        }
    }
    /// Draws the complete Calendar in one Direct2D pass. Native proxies only
    /// supply focus, input and UI Automation; they paint nothing.
    pub(in super::super) fn paint(&self, canvas: &mut Canvas<'_>, theme: Theme, mica: bool) {
        let Ok(layout) = self.layout_dips() else {
            return;
        };
        let colors = palette(theme);
        // SAFETY: GetFocus reads this thread's focus window without side effects.
        let focus = unsafe { GetFocus() };
        let width = layout.width;
        let right = width - MARGIN;
        if !mica {
            canvas.fill(
                rect(0, 0, width, layout.height.max(layout.panel_bottom + 16)),
                0.0,
                &colors.base,
            );
        }
        chrome::paint_header(
            canvas,
            theme,
            (self.app_icon.as_ref(), ICON_CALENDAR),
            "Calendar",
            right,
        );
        self.summary.paint(
            canvas,
            &colors,
            super::summary::Summary::rect(layout),
            focus == self.summary.button(),
            self.hover == self.summary.button(),
        );
        self.paint_header_end(canvas, (&colors, theme), layout, focus);
        chrome::paint_search(
            canvas,
            theme,
            rect(MARGIN, SEARCH_TOP, right, SEARCH_TOP + 32),
            focus == self.search.0,
        );
        if !self.filter.is_empty() {
            let clear = Self::clear_rect(layout);
            if self.hover == self.clear.0 {
                canvas.fill(clear, 4.0, motion::subtle_fill(&colors, self.clear.0));
            }
            canvas.text(
                ICON_CLOSE,
                clear,
                TextStyle::Glyph,
                Align::Center,
                &colors.text2,
            );
            if focus == self.clear.0 {
                canvas.stroke(inflate(clear, 1), 5.0, 2.0, &colors.text);
            }
        }
        let mut status = layout.status();
        if cfg!(debug_assertions) && !self.diagnostic.is_empty() {
            // Debug builds: the technical cause keeps the line's end.
            status[2] -= canvas.text_width(&self.diagnostic, TextStyle::Caption) + 8;
        }
        chrome::paint_status(canvas, self.drawn_status(), status, &colors.text3);
        let list = self.list_mode();
        if self.showing_results() {
            canvas.text(
                "Quick results",
                rect(MARGIN, DATE_TOP, right, DATE_TOP + 24),
                TextStyle::Title,
                Align::Leading,
                &colors.text,
            );
        } else {
            self.paint_date_row(canvas, (&colors, theme), layout, focus);
            self.paint_days(canvas, (&colors, theme), layout, focus);
        }
        if list {
            self.paint_list(canvas, (&colors, theme), layout, focus);
        } else {
            self.paint_day(canvas, (&colors, theme), layout, focus);
        }
        if let Some(bounds) = self.expanded_rect(layout) {
            if list {
                canvas.clip(rect(0, layout.grid_top, width, layout.grid_bottom));
            }
            self.paint_expanded(canvas, theme, &colors, bounds);
            if list {
                canvas.unclip();
            }
        }
        if !self.diagnostic.is_empty() {
            canvas.text(
                &self.diagnostic,
                layout.status(),
                TextStyle::Caption,
                Align::Trailing,
                &colors.text3,
            );
        }
        self.paint_actions(canvas, (&colors, theme), layout, focus);
    }

    /// The header's "…" and the signed-in user's picture.
    fn paint_header_end(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        layout: Layout,
        focus: HWND,
    ) {
        let menu = Self::app_menu_rect(layout);
        if self.hover == self.app_menu.0 {
            canvas.fill(menu, 4.0, motion::subtle_fill(colors, self.app_menu.0));
        }
        canvas.text(
            ICON_MORE,
            menu,
            TextStyle::Icon,
            Align::Center,
            &colors.text,
        );
        if focus == self.app_menu.0 {
            canvas.stroke(inflate(menu, 1), 5.0, 2.0, &colors.text);
        }
        chrome::paint_account(
            canvas,
            theme,
            Self::account_rect(layout),
            (self.photo.as_ref(), self.monogram.as_ref()),
        );
    }

    /// The date heading with its chevron, "Today" while another day is
    /// shown, and the view button.
    fn paint_date_row(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        layout: Layout,
        focus: HWND,
    ) {
        let [heading, today, view] = Self::header_rects(layout);
        let text_left = heading[0] + 4;
        let measured = canvas.text_width(&self.date_label, TextStyle::Title);
        let text_right = (text_left + measured).min(heading[2] - 24);
        let chip = rect(heading[0], heading[1], text_right + 24, heading[3]);
        if self.hover == self.date_button.0 {
            canvas.fill(chip, 4.0, motion::subtle_fill(colors, self.date_button.0));
        }
        canvas.text(
            &self.date_label,
            rect(text_left, heading[1], text_right + 1, heading[3]),
            TextStyle::Title,
            Align::Leading,
            &colors.text,
        );
        canvas.text(
            if self.month { ICON_UP } else { ICON_DOWN },
            rect(text_right + 4, heading[1], text_right + 20, heading[3]),
            TextStyle::Glyph,
            Align::Center,
            &colors.text2,
        );
        if focus == self.date_button.0 {
            canvas.stroke(inflate(chip, 1), 5.0, 2.0, &colors.text);
        }
        if self.today_control() == Some(TodayControl::Button) {
            outlined(
                canvas,
                (colors, theme),
                today,
                self.hover == self.today.0,
                12.0,
            );
            canvas.text(
                TodayControl::LABEL,
                today,
                TextStyle::CaptionStrong,
                Align::Center,
                &colors.text,
            );
            if focus == self.today.0 {
                canvas.stroke(inflate(today, 3), 15.0, 2.0, &colors.text);
            }
        }
        outlined(
            canvas,
            (colors, theme),
            view,
            self.hover == self.view_button.0,
            4.0,
        );
        let (icon, label) = match self.view {
            View::Day => (ICON_DAY, "Day"),
            View::Agenda => (ICON_AGENDA, "Agenda"),
        };
        let [left, top, right, bottom] = view;
        canvas.text(
            icon,
            rect(left + 8, top, left + 28, bottom),
            TextStyle::Icon,
            Align::Center,
            &colors.text,
        );
        canvas.text(
            label,
            rect(left + 34, top, right - 22, bottom),
            TextStyle::BodyStrong,
            Align::Leading,
            &colors.text,
        );
        canvas.text(
            ICON_DOWN,
            rect(right - 24, top, right - 8, bottom),
            TextStyle::Glyph,
            Align::Center,
            &colors.text2,
        );
        if focus == self.view_button.0 {
            canvas.stroke(inflate(view, 2), 6.0, 2.0, &colors.text);
        }
    }

    /// The week strip or the month grid: single-letter weekdays, the day
    /// numbers (the selected day filled, today in the accent colour, days
    /// outside the month dimmed) and the arrows inside the margins.
    fn paint_days(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        layout: Layout,
        focus: HWND,
    ) {
        let today = self.clock.now.date;
        let Some((_, count)) = self.first_shown() else {
            return;
        };
        for ((arrow, bounds), glyph) in self
            .arrows
            .iter()
            .zip(self.arrow_rects(layout))
            .zip(ICON_CARETS)
        {
            // SAFETY: IsWindowEnabled reads the state of this thread's control.
            let enabled = unsafe { IsWindowEnabled(arrow.0) } != 0;
            if enabled && self.hover == arrow.0 {
                canvas.fill(bounds, 4.0, motion::subtle_fill(colors, arrow.0));
            }
            canvas.text(
                glyph,
                bounds,
                TextStyle::Glyph,
                Align::Center,
                if enabled {
                    &colors.text2
                } else {
                    &colors.muted
                },
            );
            if focus == arrow.0 {
                canvas.stroke(inflate(bounds, 1), 6.0, 2.0, &colors.text);
            }
        }
        for (index, day) in self.week.iter().take(7).enumerate() {
            if let Ok([left, _, right, _]) = Self::day_rect(layout, index) {
                canvas.text(
                    &day.short_name,
                    rect(left - 8, WEEK_TOP, right + 8, WEEK_TOP + 16),
                    TextStyle::CaptionStrong,
                    Align::Center,
                    &colors.text,
                );
            }
        }
        for (index, day) in self.week.iter().take(count).enumerate() {
            let Ok(circle) = Self::day_rect(layout, index) else {
                continue;
            };
            let enabled = self.selectable(day.date);
            let outside = self.month && day.date.month != self.anchor.month;
            let hovered = enabled && self.hover == day.window.0;
            let selected = day.date == self.selected_date;
            if hovered && !selected {
                canvas.fill(circle, 16.0, motion::subtle_fill(colors, day.window.0));
                if theme.high_contrast {
                    canvas.stroke(circle, 16.0, 1.0, &colors.border_hover);
                }
            }
            let (style, color) = if selected {
                canvas.fill(
                    circle,
                    16.0,
                    if hovered {
                        &colors.fill_hover
                    } else {
                        &colors.fill
                    },
                );
                (TextStyle::BodyStrong, &colors.on_fill)
            } else if day.date == today {
                (TextStyle::BodyStrong, &colors.accent)
            } else if enabled && !outside {
                (TextStyle::Body, &colors.text)
            } else if enabled {
                (TextStyle::Body, &colors.text3)
            } else {
                (TextStyle::Body, &colors.muted)
            };
            canvas.text(&day.number, circle, style, Align::Center, color);
            if focus == day.window.0 {
                canvas.stroke(inflate(circle, 3), 19.0, 2.0, &colors.text);
            }
        }
    }

    /// The panel behind the day grid or the agenda: a quiet rounded card,
    /// outlined only in high contrast (where the card is the window colour).
    fn paint_panel(canvas: &mut Canvas<'_>, (colors, theme): (&Palette, Theme), layout: Layout) {
        let panel = rect(
            MARGIN,
            layout.panel_top,
            layout.width - MARGIN,
            layout.panel_bottom,
        );
        canvas.fill(panel, 8.0, &colors.card);
        if theme.high_contrast {
            canvas.stroke(panel, 8.0, 1.0, &colors.divider);
        }
    }

    /// The day panel: the all-day lane, the hour grid with its rules, the
    /// now line, the event blocks and the scroll indicator.
    fn paint_day(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        layout: Layout,
        focus: HWND,
    ) {
        let inner_left = Layout::inner_left();
        let inner_right = layout.inner_right();
        Self::paint_panel(canvas, (colors, theme), layout);
        if layout.lane {
            canvas.text(
                "All day",
                rect(
                    inner_left,
                    layout.panel_top,
                    inner_left + GUTTER - 10,
                    layout.panel_top + 38,
                ),
                TextStyle::Caption,
                Align::Trailing,
                &colors.text3,
            );
            for (index, _) in self
                .cards
                .iter()
                .enumerate()
                .filter(|(_, card)| card.placement.all_day)
            {
                self.draw_event(canvas, index, (colors, theme), layout, focus);
            }
            canvas.fill(
                rect(
                    inner_left,
                    layout.panel_top + 38,
                    inner_right,
                    layout.panel_top + 39,
                ),
                0.0,
                &colors.divider,
            );
        }
        canvas.clip(rect(
            inner_left,
            layout.grid_top,
            inner_right,
            layout.grid_bottom,
        ));
        self.paint_hours(canvas, (colors, theme), layout);
        for (index, card) in self.cards.iter().enumerate() {
            if card.placement.all_day {
                continue;
            }
            if let Some([_, top, _, bottom]) = self.card_rect(layout, index) {
                if bottom >= layout.grid_top && top <= layout.grid_bottom {
                    self.draw_event(canvas, index, (colors, theme), layout, focus);
                }
            }
        }
        if !self.grid_message.is_empty() {
            canvas.text(
                &self.grid_message,
                rect(
                    inner_left + GUTTER,
                    layout.grid_top,
                    inner_right,
                    layout.grid_bottom,
                ),
                TextStyle::Body,
                Align::Center,
                &colors.text3,
            );
        }
        paint_scrollbar(canvas, colors, layout, self.scroll, CONTENT);
        canvas.unclip();
    }

    /// Hour rules (a quiet hairline), fainter half-hour rules (none in high
    /// contrast, where rules are the text colour), hour labels in the
    /// secondary colour and the now line on today.
    fn paint_hours(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        layout: Layout,
    ) {
        let inner_left = Layout::inner_left();
        let inner_right = layout.inner_right();
        let origin = layout.grid_top + GRID_PAD - self.scroll;
        let (hour_rule, half_rule) = grid_rules(colors, theme);
        for (hour, label) in (0..).zip(&self.hours) {
            let y = origin + hour * HOUR;
            if y < layout.grid_top - 10 || y > layout.grid_bottom + 10 {
                continue;
            }
            canvas.fill(
                rect(inner_left + GUTTER - 4, y, inner_right, y + 1),
                0.0,
                &hour_rule,
            );
            if !theme.high_contrast {
                let half = y + HOUR / 2;
                canvas.fill(
                    rect(inner_left + GUTTER - 4, half, inner_right, half + 1),
                    0.0,
                    &half_rule,
                );
            }
            canvas.text(
                label,
                rect(inner_left, y + 2, inner_left + GUTTER - 10, y + 18),
                TextStyle::Caption,
                Align::Trailing,
                &colors.text3,
            );
        }
        if self.selected_date == self.clock.now.date {
            let now = self.clock.now;
            let y = origin + (i32::from(now.hour) * 60 + i32::from(now.minute)) * HOUR / 60;
            // The now line: 2 DIPs in the danger colour after the hour
            // column; a 16 Background1 marker around a 12 danger circle.
            let danger = if theme.high_contrast {
                colors.fill
            } else {
                rgb(0xd1, 0x34, 0x38)
            };
            let x = inner_left + GUTTER - 4;
            canvas.fill(rect(x, y - 1, inner_right, y + 1), 0.0, &danger);
            canvas.fill(rect(x - 8, y - 8, x + 8, y + 8), 8.0, &colors.card);
            canvas.fill(rect(x - 6, y - 6, x + 6, y + 6), 6.0, &danger);
        }
    }

    /// The agenda (on the panel) or the quick results (on the window),
    /// with "See all results" below the quick results.
    fn paint_list(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        layout: Layout,
        focus: HWND,
    ) {
        let results = self.showing_results();
        if !results {
            Self::paint_panel(canvas, (colors, theme), layout);
        }
        canvas.clip(rect(0, layout.grid_top, layout.width, layout.grid_bottom));
        let expanded = self
            .expanded_rect(layout)
            .and_then(|_| self.selected_card());
        let query = String::from_utf16_lossy(&self.filter);
        for row in &self.rows {
            if row.height == 0 {
                continue;
            }
            let bounds = self.row_rect(layout, row, false);
            if bounds[3] < layout.grid_top || bounds[1] > layout.grid_bottom {
                continue;
            }
            let [left, top, right, bottom] = bounds;
            match row.card {
                None if row.heading => canvas.text(
                    &row.label,
                    rect(left + 12, top + 12, right - 12, bottom - 4),
                    TextStyle::BodyStrong,
                    Align::Leading,
                    &colors.text,
                ),
                None => canvas.text(
                    &row.label,
                    rect(left + 12, top, right - 12, bottom),
                    TextStyle::Body,
                    Align::Leading,
                    &colors.text3,
                ),
                Some(index) if Some(index) == expanded => {}
                Some(index) if results => {
                    self.paint_result_row(canvas, (colors, theme), layout, (index, row), &query);
                }
                Some(index) => self.paint_agenda_row(canvas, (colors, theme), layout, (index, row)),
            }
            if let Some(card) = row.card.and_then(|index| self.cards.get(index)) {
                if focus == card.window.0 {
                    canvas.stroke(inflate(bounds, -1), 7.0, 2.0, &colors.text);
                }
            }
        }
        if let Some(button) = self.see_all_rect(layout) {
            let hovered = self.hover == self.see_all_button.0;
            canvas.fill(
                button,
                4.0,
                if hovered {
                    &colors.fill_hover
                } else {
                    &colors.fill
                },
            );
            canvas.text(
                "See all results",
                button,
                TextStyle::BodyStrong,
                Align::Center,
                &colors.on_fill,
            );
            if focus == self.see_all_button.0 {
                canvas.stroke(inflate(button, 2), 6.0, 2.0, &colors.text);
            }
        }
        if self.rows.is_empty() && !self.grid_message.is_empty() {
            canvas.text(
                &self.grid_message,
                rect(
                    MARGIN,
                    layout.grid_top,
                    layout.width - MARGIN,
                    layout.grid_top + 64,
                ),
                TextStyle::Body,
                Align::Center,
                &colors.text3,
            );
        }
        paint_scrollbar(canvas, colors, layout, self.scroll, self.content);
        canvas.unclip();
    }

    /// The expanded meeting card (docs/visual-spec.md "Search: expanded
    /// result", shared by the day, the agenda and the results): Background1,
    /// radius 6, a soft shadow; "Back" on the day (a row closes when
    /// activated again) or the date tile; title, time and place; the action
    /// row; blocked links; the organizer; then the attendees.
    fn paint_expanded(
        &self,
        canvas: &mut Canvas<'_>,
        theme: Theme,
        colors: &Palette,
        bounds: Rect,
    ) {
        let Some((card, event)) = self.selected() else {
            return;
        };
        let [left, top, right, bottom] = bounds;
        let mut shade = Color {
            red: 0.0,
            green: 0.0,
            blue: 0.0,
            alpha: if theme.dark { 0.28 } else { 0.14 },
        };
        canvas.fill([left, top + 1, right, bottom + 2], 7.0, &shade);
        shade.alpha /= 2.0;
        canvas.fill([left - 1, top - 1, right + 1, bottom + 1], 7.0, &shade);
        canvas.fill(bounds, 6.0, &colors.card);
        if theme.high_contrast {
            canvas.stroke(bounds, 6.0, 1.0, &colors.text);
        }
        let (inner_left, inner_right) = (left + 16, right - 16);
        let title_left = if let Some(back) = self.back_rect(Some(bounds)) {
            // SAFETY: GetFocus reads this thread's focus window.
            let focus = unsafe { GetFocus() };
            if self.hover == self.close.0 {
                canvas.fill(back, 4.0, motion::subtle_fill(colors, self.close.0));
            }
            canvas.text(
                ICON_BACK,
                back,
                TextStyle::Icon,
                Align::Center,
                &colors.text,
            );
            if focus == self.close.0 {
                canvas.stroke(inflate(back, 1), 5.0, 2.0, &colors.text);
            }
            left + 48
        } else {
            let [_, _, line] = EVENT_COLORS[card.placement.event % EVENT_COLORS.len()];
            let line = if theme.high_contrast {
                colors.text
            } else {
                line
            };
            canvas.fill(rect(left + 12, top + 12, left + 16, top + 68), 2.0, &line);
            let tile = rect(left + 24, top + 12, left + 80, top + 68);
            canvas.fill(tile, 6.0, &colors.card);
            canvas.stroke(tile, 6.0, 1.0, &colors.border);
            if let Ok(month) = time::month_abbreviation(event.start.date) {
                canvas.text(
                    &month,
                    rect(tile[0], tile[1] + 6, tile[2], tile[1] + 26),
                    TextStyle::Body,
                    Align::Center,
                    &colors.text2,
                );
            }
            let mut day = String::new();
            push_decimal(&mut day, usize::from(event.start.date.day), 2);
            canvas.text(
                &day,
                rect(tile[0], tile[1] + 24, tile[2], tile[3] - 4),
                TextStyle::Title,
                Align::Center,
                &colors.text,
            );
            left + 92
        };
        canvas.text(
            &event.subject,
            rect(title_left, top + 12, inner_right, top + 34),
            TextStyle::Title,
            Align::Leading,
            &colors.text,
        );
        canvas.text(
            &card.time,
            rect(title_left, top + 36, inner_right, top + 52),
            TextStyle::Caption,
            Align::Leading,
            &colors.text2,
        );
        canvas.text(
            &row_detail(event),
            rect(title_left, top + 52, inner_right, top + 68),
            TextStyle::Caption,
            Align::Leading,
            &colors.text2,
        );
        let mut y = top + CARD_HEADER + FOOTER + 12;
        if !card.blocked.is_empty() {
            canvas.text(
                &card.blocked,
                rect(inner_left, y, inner_right, y + 16),
                TextStyle::Caption,
                Align::Leading,
                &colors.text3,
            );
            y += 24;
        }
        self.paint_scrolled_people(canvas, (colors, theme), event, rect(left, y, right, bottom));
    }
}

/// The light Join pill on a block or agenda row: Teams' video icon and
/// "Join" when it is wide enough.
fn paint_join_pill(
    canvas: &mut Canvas<'_>,
    (colors, theme): (&Palette, Theme),
    pill: Rect,
    hovered: bool,
) {
    outlined(canvas, (colors, theme), pill, hovered, 4.0);
    let [left, top, right, bottom] = pill;
    let purple = if theme.high_contrast {
        colors.text
    } else if theme.dark {
        rgb(0x9e, 0xa2, 0xff)
    } else {
        rgb(0x5b, 0x5f, 0xc7)
    };
    if right - left >= 48 {
        canvas.text(
            ICON_VIDEO,
            rect(left + 4, top, left + 22, bottom),
            TextStyle::Glyph,
            Align::Center,
            &purple,
        );
        canvas.text(
            "Join",
            rect(left + 24, top, right - 4, bottom),
            TextStyle::CaptionStrong,
            Align::Leading,
            &colors.text,
        );
    } else {
        canvas.text(ICON_VIDEO, pill, TextStyle::Glyph, Align::Center, &purple);
    }
}

/// The block's lines: title, then place and organizer when the block is
/// tall enough (docs/visual-spec.md: three lines).
fn block_text(
    canvas: &mut Canvas<'_>,
    event: &Event,
    card: &Card,
    bounds: Rect,
    (text, secondary): (&Color, &Color),
) {
    let [left, top, right, bottom] = bounds;
    let left = left + 10;
    if bottom - top < 36 {
        canvas.text(
            &event.subject,
            [left, top, right, bottom],
            TextStyle::BodyStrong,
            Align::Leading,
            text,
        );
        return;
    }
    canvas.text(
        &event.subject,
        [left, top + 3, right, top + 21],
        TextStyle::BodyStrong,
        Align::Leading,
        text,
    );
    canvas.text(
        &card.detail,
        [left, top + 21, right, top + 39],
        TextStyle::Body,
        Align::Leading,
        secondary,
    );
    if let Some(organizer) = event.organizer.as_ref().filter(|_| bottom - top >= 58) {
        canvas.text(
            organizer,
            [left, top + 39, right, top + 57],
            TextStyle::Body,
            Align::Leading,
            secondary,
        );
    }
}
/// A light outlined control: Background1 (hover Background1 hover) with a
/// Stroke1 border.
pub(super) fn outlined(
    canvas: &mut Canvas<'_>,
    (colors, theme): (&Palette, Theme),
    bounds: Rect,
    hovered: bool,
    radius: f32,
) {
    canvas.fill(
        bounds,
        radius,
        if hovered {
            &colors.card_hover
        } else {
            &colors.card
        },
    );
    canvas.stroke(
        bounds,
        radius,
        1.0,
        if hovered || theme.high_contrast {
            &colors.border_hover
        } else {
            &colors.border
        },
    );
}

/// The thin scroll indicator at the list's or grid's end.
pub(super) fn paint_scrollbar(
    canvas: &mut Canvas<'_>,
    colors: &Palette,
    layout: Layout,
    scroll: i32,
    content: i32,
) {
    let viewport = layout.viewport();
    if content <= viewport {
        return;
    }
    let thumb = (viewport * viewport / content).max(24);
    let top = layout.grid_top + scroll * (viewport - thumb) / (content - viewport);
    let mut color = colors.text3;
    color.alpha = 0.5;
    let right = layout.inner_right() - 2;
    canvas.fill(
        rect(right - 3, top + 2, right, top + thumb - 2),
        1.5,
        &color,
    );
}
