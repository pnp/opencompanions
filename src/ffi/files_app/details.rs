use super::{
    Align, CARD_TOP, Canvas, DETAIL_ACTIONS, FilesUi, HWND, ICON_FILES, MARGIN, PREVIEW_HEIGHT,
    Palette, ROW, Rect, SERVER_MIN_CHARS, State, String, Suggested, TextStyle, Theme, Vec, crumbs,
    files, motion, when,
};

impl FilesUi {
    pub(super) fn empty_matches(&self) -> bool {
        if self.in_progress()
            || !self.confirmed()
            || self
                .notice
                .as_deref()
                .is_some_and(|text| !text.starts_with("Showing results for "))
        {
            return false;
        }
        let wanted = self.query.text.trim().chars().count() >= SERVER_MIN_CHARS
            || self.query.kind.is_some()
            || self.query.activity.is_some()
            || self.query.person.is_some();
        if wanted {
            if let Some(live) = &self.live {
                return live.server_generation == Some(self.query.generation)
                    && !live.server_partial;
            }
        }
        matches!(
            self.state,
            State::Sample { .. } | State::Ready { .. } | State::Empty
        )
    }

    pub(super) fn paint_result_progress(
        &self,
        canvas: &mut Canvas<'_>,
        theme: Theme,
        colors: &Palette,
        width: i32,
    ) {
        let Some(empty) = self.result_progress() else {
            return;
        };
        let [left, top, right, bottom] = self.feed_area(width);
        if right <= left {
            return;
        }
        let mut base = colors.text3;
        base.alpha = if theme.high_contrast { 0.55 } else { 0.18 };
        if empty {
            canvas.clip([left, top, right, bottom]);
        }
        let mut bar = |rect: Rect, radius: f32| {
            if rect[2] <= rect[0] || rect[3] <= rect[1] {
                return;
            }
            canvas.fill(rect, radius, &base);
        };
        if empty {
            for index in 0..5 {
                let y = top + index * ROW;
                if y >= bottom {
                    break;
                }
                bar([left + 10, y + 10, (left + 58).min(right), y + 58], 6.0);
                let text_left = left + 68;
                bar(
                    [text_left, y + 18, (text_left + 200).min(right - 10), y + 28],
                    5.0,
                );
                bar(
                    [text_left, y + 39, (text_left + 130).min(right - 10), y + 47],
                    4.0,
                );
            }
        } else {
            bar([left, top - 4, right, top - 2], 1.0);
        }
        if empty {
            canvas.unclip();
        }
    }

    /// The details drill-in (docs/visual-spec.md section 4 "Details view"):
    /// the type tile, the title as a link, "location · library › folder",
    /// the action icons, the type picture where a preview would be (the
    /// preview is a gap) and the latest activity from the data.
    #[expect(
        clippy::too_many_lines,
        reason = "One card: tile, title, breadcrumb, actions, preview, activity"
    )]
    pub(super) fn paint_details(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        right: i32,
        focus: HWND,
    ) {
        let Some(file) = self.target() else {
            return;
        };
        let bottom = self.status_top() - 8;
        let card = [MARGIN, CARD_TOP, right, bottom];
        canvas.fill(card, 8.0, &colors.card);
        canvas.stroke(card, 8.0, 1.0, &colors.border);
        let kind = files::Kind::from_name(&file.name);
        let small = [MARGIN + 16, CARD_TOP + 16, MARGIN + 64, CARD_TOP + 64];
        self.paint_tile(
            canvas,
            colors,
            kind,
            &files::icon_extension(&file.name),
            small,
            32,
        );
        let title = self.title_rect(right);
        let name = companion::text::neutralize(files::display_name(&file.name));
        canvas.text(
            &name,
            title,
            TextStyle::Title,
            Align::Leading,
            &colors.accent,
        );
        if focus == self.title.0 || self.hover == self.title.0 {
            canvas.stroke(
                [title[0] - 4, title[1] - 2, title[2] + 2, title[3] + 2],
                4.0,
                if focus == self.title.0 { 2.0 } else { 1.0 },
                &colors.text,
            );
        }
        canvas.text(
            &companion::text::neutralize(&crumbs(file)),
            [MARGIN + 80, CARD_TOP + 42, right - 16, CARD_TOP + 60],
            TextStyle::Caption,
            Align::Leading,
            &colors.text3,
        );
        for (index, (action, control)) in DETAIL_ACTIONS.iter().zip(&self.actions).enumerate() {
            if !self.action_available(*action) {
                continue;
            }
            let bounds = Self::detail_action_rect(index);
            if self.hover == control.0 {
                canvas.fill(bounds, 4.0, motion::subtle_fill(colors, control.0));
            }
            canvas.text(
                action.glyph(),
                bounds,
                TextStyle::Icon,
                Align::Center,
                &colors.text,
            );
            if focus == control.0 {
                canvas.stroke(bounds, 5.0, 2.0, &colors.text);
            }
        }
        // Where the preview would be: the type picture on a soft panel.
        let preview_top = CARD_TOP + 120;
        let preview = [
            MARGIN + 12,
            preview_top,
            right - 12,
            preview_top + PREVIEW_HEIGHT,
        ];
        canvas.fill(preview, 6.0, &colors.soft);
        if let Some(label) = &file.sensitivity {
            super::super::list_ui::paint_sensitivity_shield(
                canvas,
                &label.for_display(),
                theme,
                Self::detail_label_rect(),
                (&colors.text, &colors.soft),
            );
        }
        let middle = (preview[0] + preview[2]) / 2;
        let center = preview_top + PREVIEW_HEIGHT / 2 - 10;
        let big = [middle - 44, center - 44, middle + 44, center + 44];
        canvas.fill(big, 8.0, &colors.card);
        canvas.stroke(big, 8.0, 1.0, &colors.border);
        self.paint_tile(
            canvas,
            colors,
            kind,
            &files::icon_extension(&file.name),
            [middle - 32, center - 32, middle + 32, center + 32],
            64,
        );
        canvas.text(
            "Preview isn't available here",
            [preview[0], center + 52, preview[2], center + 72],
            TextStyle::Caption,
            Align::Center,
            &colors.text3,
        );
        let activity_top = preview[3] + 16;
        canvas.text(
            "Latest activity",
            [MARGIN + 16, activity_top, right - 16, activity_top + 22],
            TextStyle::Title,
            Align::Leading,
            &colors.text,
        );
        let me = self
            .live
            .as_ref()
            .and_then(|live| live.address.as_deref())
            .map(str::to_ascii_lowercase);
        let mut y = activity_top + 30;
        // The user's own last use ("Recent files") comes first; without a
        // named person a modification time alone is not repeated as
        // "Someone modified this".
        let own_use = file.own_use();
        let mut lines = Vec::new();
        if let Some((verb, time)) = own_use {
            lines.push((true, None, verb, Some(time)));
        }
        for (who, mail, verb, time) in [
            (
                file.modifier.as_deref(),
                file.modifier_mail.as_deref(),
                "modified",
                file.modified,
            ),
            (
                file.creator.as_deref(),
                file.creator_mail.as_deref(),
                "created",
                file.created,
            ),
        ] {
            if who.is_none() && (time.is_none() || own_use.is_some()) {
                continue;
            }
            lines.push((me.is_some() && mail == me.as_deref(), who, verb, time));
        }
        for (own, who, verb, time) in lines {
            if y + 28 > bottom {
                break;
            }
            let avatar = [MARGIN + 16, y, MARGIN + 44, y + 28];
            if own {
                self.paint_me(canvas, theme, avatar);
            } else {
                let name = who.unwrap_or_default();
                let person = Suggested {
                    id: String::new(),
                    name: String::new(),
                    address: String::new(),
                    initials: companion::list::initials(&self.locale, "", "", name),
                    color: companion::list::avatar_color(name),
                    photo: None,
                };
                self.paint_person(canvas, theme, &person, avatar);
            }
            let mut sentence = String::new();
            sentence.push_str(if own { "You" } else { who.unwrap_or("Someone") });
            sentence.push(' ');
            sentence.push_str(verb);
            sentence.push_str(" this");
            if let Some(when) = when(time) {
                sentence.push(' ');
                sentence.push_str(&when);
            }
            canvas.text(
                &companion::text::neutralize(&sentence),
                [MARGIN + 54, y, right - 16, y + 28],
                TextStyle::Body,
                Align::Leading,
                &colors.text,
            );
            y += 36;
        }
    }

    /// A file-type tile: Fluent artwork, then the shell icon, else its glyph.
    fn paint_tile(
        &self,
        canvas: &mut Canvas<'_>,
        colors: &Palette,
        kind: files::Kind,
        extension: &str,
        bounds: Rect,
        size: i32,
    ) {
        let [left, top, right, bottom] = bounds;
        if size <= 32 {
            canvas.fill(bounds, 6.0, &colors.soft);
            canvas.stroke(bounds, 6.0, 1.0, &colors.border);
        }
        let (x, y) = ((left + right) / 2, (top + bottom) / 2);
        let half = size / 2;
        let inner = [x - half, y - half, x + half, y + half];
        match self.feed.file_icon(extension, kind) {
            Some(icon) => canvas.image(icon, inner, false),
            None => canvas.text(
                ICON_FILES,
                inner,
                TextStyle::IconLarge,
                Align::Center,
                &colors.accent,
            ),
        }
    }
}
