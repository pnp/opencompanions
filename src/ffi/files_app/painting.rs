use super::{
    Align, Canvas, FEED_HEADING, FilesUi, GetFocus, HWND, ICON_BACK, ICON_CLOSE, ICON_DOWN,
    ICON_FILES, ICON_FIND_PERSON, ICON_MORE, ICON_PERSON, MARGIN, Palette, Rect, SEARCH_TOP, SLOTS,
    Slot, Suggested, TITLE, TextStyle, Theme, chrome, fit_search_notice, list_ui, motion, palette,
    rgb,
};

impl FilesUi {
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
        if self.details.is_some() {
            self.paint_details(canvas, (&colors, theme), right, focus);
        } else {
            chrome::paint_search_busy(
                canvas,
                theme,
                [MARGIN, SEARCH_TOP, right, SEARCH_TOP + 32],
                focus == self.search.0,
                self.spinning().then(motion::now),
            );
            if !self.field_text().is_empty() {
                let mut clear = Self::clear_rect(right);
                if self.smart_route() {
                    clear[0] -= 44;
                    clear[2] -= 44;
                }
                if self.hover == self.clear_search.0 {
                    canvas.fill(
                        clear,
                        4.0,
                        motion::subtle_fill(&colors, self.clear_search.0),
                    );
                }
                canvas.text(
                    ICON_CLOSE,
                    clear,
                    TextStyle::Glyph,
                    Align::Center,
                    &colors.text2,
                );
                if focus == self.clear_search.0 {
                    canvas.stroke(clear, 4.0, 2.0, &colors.text);
                }
            }
            if self.picker.is_some() {
                self.paint_picker(canvas, theme, &colors, width, right);
            } else {
                if self.smart_route() {
                    self.paint_smart_submit(canvas, &colors, right, focus);
                } else {
                    self.paint_chips(canvas, (&colors, theme), right, focus);
                }
                self.paint_lists(canvas, theme, &colors, width, right);
            }
        }
        let bounds = [MARGIN + 4, self.status_top(), right, self.status_top() + 16];
        if let Some(notice) = self
            .notice
            .as_deref()
            .filter(|notice| self.file_search_pending() && *notice != "Searching all files...")
        {
            let shown = fit_search_notice(notice, |line| {
                canvas.text_width(line, TextStyle::Caption) <= bounds[2] - bounds[0]
            });
            canvas.text(
                &shown,
                bounds,
                TextStyle::Caption,
                Align::Leading,
                &colors.text3,
            );
        } else {
            chrome::paint_status(canvas, &self.status_text(), bounds, &colors.text3);
        }
    }

    fn paint_smart_submit(
        &self,
        canvas: &mut Canvas<'_>,
        colors: &Palette,
        right: i32,
        focus: HWND,
    ) {
        let button = [right - 48, SEARCH_TOP + 3, right - 4, SEARCH_TOP + 29];
        if self.hover == self.smart_submit.0 {
            canvas.fill(
                button,
                4.0,
                motion::subtle_fill(colors, self.smart_submit.0),
            );
        }
        canvas.text(
            if self.smart.busy { "Stop" } else { "Ask" },
            button,
            TextStyle::Caption,
            Align::Center,
            &colors.text,
        );
        if focus == self.smart_submit.0 {
            canvas.stroke(button, 4.0, 2.0, &colors.text);
        }
    }

    /// The app icon and name (after Back in the details view), "…" and the
    /// signed-in user's picture.
    fn paint_header(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        right: i32,
        focus: HWND,
    ) {
        if self.details.is_some() || self.picker.is_some() {
            let back = [MARGIN - 6, 12, MARGIN + 22, 40];
            if self.hover == self.back.0 {
                canvas.fill(back, 4.0, motion::subtle_fill(colors, self.back.0));
            }
            canvas.text(
                ICON_BACK,
                back,
                TextStyle::Icon,
                Align::Center,
                &colors.text,
            );
            if focus == self.back.0 {
                canvas.stroke(back, 5.0, 2.0, &colors.text);
            }
            chrome::paint_brand(
                canvas,
                theme,
                (self.app_icon.as_ref(), ICON_FILES),
                TITLE,
                [MARGIN + 28, right - 80],
            );
        } else {
            // The reference header: the app's icon and "File Search".
            chrome::paint_header(
                canvas,
                theme,
                (self.app_icon.as_ref(), ICON_FILES),
                TITLE,
                right - 80,
            );
        }
        let menu = Self::app_menu_rect(right);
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
            canvas.stroke(menu, 5.0, 2.0, &colors.text);
        }
        self.paint_me(canvas, theme, Self::account_rect(right));
    }

    /// The user's picture: the photo, else initials, else the person glyph.
    pub(super) fn paint_me(&self, canvas: &mut Canvas<'_>, theme: Theme, bounds: Rect) {
        chrome::paint_account(
            canvas,
            theme,
            bounds,
            (self.photo.as_ref(), self.monogram.as_ref()),
        );
    }

    /// A suggested person's picture: the stored photo, else initials in
    /// the person's avatar colour.
    pub(super) fn paint_person(
        &self,
        canvas: &mut Canvas<'_>,
        theme: Theme,
        person: &Suggested,
        bounds: Rect,
    ) {
        let _ = self;
        let (fill, ink) = list_ui::avatar_colors(person.color, theme);
        canvas.fill(bounds, 12.0, &fill);
        match &person.initials {
            Some(initials) => {
                canvas.text(
                    initials,
                    bounds,
                    TextStyle::CaptionStrong,
                    Align::Center,
                    &ink,
                );
            }
            None => canvas.text(ICON_PERSON, bounds, TextStyle::Glyph, Align::Center, &ink),
        }
        if let Some(photo) = &person.photo {
            canvas.image(photo, bounds, true);
        }
    }

    /// A chip's picture or icon; returns where its label goes. The person
    /// search and "Clear filters" are icon-only round chips.
    fn paint_chip_start(
        &self,
        canvas: &mut Canvas<'_>,
        (_, theme): (&Palette, Theme),
        (slot, selected): (Slot, bool),
        bounds: Rect,
        ink: &crate::com::Color,
    ) -> (i32, i32) {
        let [left, top, chip_right, bottom] = bounds;
        let middle = (top + bottom) / 2;
        let picture = [left + 4, middle - 12, left + 28, middle + 12];
        match slot {
            Slot::Me => {
                self.paint_me(canvas, theme, picture);
                (left + 36, chip_right - 26)
            }
            Slot::Type => {
                canvas.text(
                    ICON_FILES,
                    [left + 10, middle - 9, left + 28, middle + 9],
                    TextStyle::Icon,
                    Align::Center,
                    ink,
                );
                (left + 34, chip_right - 26)
            }
            Slot::Person(person) => {
                if let Some(person) = self.people.get(person) {
                    self.paint_person(canvas, theme, person, picture);
                }
                let end = if selected {
                    chip_right - 30
                } else {
                    chip_right - 12
                };
                (left + 36, end)
            }
            Slot::Activity(_) | Slot::More => (left + 8, chip_right - 8),
            Slot::Find => {
                canvas.text(
                    ICON_FIND_PERSON,
                    bounds,
                    TextStyle::Icon,
                    Align::Center,
                    ink,
                );
                (left, left)
            }
            Slot::Clear => {
                canvas.text(ICON_CLOSE, bounds, TextStyle::Glyph, Align::Center, ink);
                (left, left)
            }
        }
    }

    /// Pill chips (docs/visual-spec.md section 4): Alpha2 with a Stroke
    /// border at rest; selected chips use the brand fill with
    /// `ForegroundOnBrand` (`Highlight`/`HighlightText` in high contrast).
    fn paint_chips(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        right: i32,
        focus: HWND,
    ) {
        let (rest, border) = chrome::field_colors(theme, false);
        let brand = if theme.high_contrast {
            colors.fill
        } else {
            rgb(0x0f, 0x6c, 0xbd)
        };
        let (shown, _) = self.chip_layout(right);
        for (index, bounds) in shown {
            let slot = SLOTS[index];
            let selected = self.chip_selected(slot);
            let hwnd = self.chips[index].0;
            if selected {
                canvas.fill(bounds, 16.0, &brand);
            } else {
                canvas.fill(
                    bounds,
                    16.0,
                    if self.hover == hwnd {
                        motion::subtle_fill(colors, hwnd)
                    } else {
                        &rest
                    },
                );
                canvas.stroke(bounds, 16.0, 1.0, &border);
            }
            let ink = if selected {
                &colors.on_fill
            } else {
                &colors.text
            };
            let [left, top, chip_right, bottom] = bounds;
            let middle = (top + bottom) / 2;
            let label = self.chip_label(slot);
            let (text_left, text_right) =
                self.paint_chip_start(canvas, (colors, theme), (slot, selected), bounds, ink);
            let align = match slot {
                Slot::Activity(_) | Slot::More => Align::Center,
                _ => Align::Leading,
            };
            if !label.is_empty() {
                canvas.text(
                    &label,
                    [text_left, top, text_right, bottom],
                    TextStyle::Body,
                    align,
                    ink,
                );
            }
            match slot {
                Slot::Me | Slot::Type => canvas.text(
                    ICON_DOWN,
                    [chip_right - 26, middle - 8, chip_right - 10, middle + 8],
                    TextStyle::Glyph,
                    Align::Center,
                    ink,
                ),
                Slot::Person(_) if selected => canvas.text(
                    ICON_CLOSE,
                    [chip_right - 28, middle - 8, chip_right - 12, middle + 8],
                    TextStyle::Glyph,
                    Align::Center,
                    ink,
                ),
                _ => {}
            }
            if focus == hwnd {
                canvas.stroke(
                    [left - 3, top - 3, chip_right + 3, bottom + 3],
                    18.0,
                    2.0,
                    &colors.text,
                );
            }
        }
    }

    /// The person search's heading and list, in the file list's place.
    fn paint_picker(
        &self,
        canvas: &mut Canvas<'_>,
        theme: Theme,
        colors: &Palette,
        width: i32,
        right: i32,
    ) {
        canvas.text(
            "People",
            [MARGIN, FEED_HEADING, right, FEED_HEADING + 22],
            TextStyle::Title,
            Align::Leading,
            &colors.text,
        );
        self.picker_list
            .paint(canvas, theme, &list_ui::Photos::default());
        self.paint_result_progress(canvas, theme, colors, width);
        if self.picker_list.list().is_empty() && !self.in_progress() {
            let area = self.feed_area(width);
            canvas.text(
                "No people match",
                [area[0], area[1], area[2], area[1] + 40],
                TextStyle::Body,
                Align::Center,
                &colors.text3,
            );
        }
    }

    fn paint_lists(
        &self,
        canvas: &mut Canvas<'_>,
        theme: Theme,
        colors: &Palette,
        width: i32,
        right: i32,
    ) {
        // A truthful heading: the feed at rest, "Results" for a query or filter.
        let resting = self.query.text.trim().is_empty()
            && self.query.kind.is_none()
            && self.query.activity.is_none()
            && self.query.person.is_none();
        canvas.text(
            if self.smart_route() {
                "Work IQ results"
            } else if resting {
                "Files related to you"
            } else {
                "Results"
            },
            [MARGIN, FEED_HEADING, right, FEED_HEADING + 22],
            TextStyle::Title,
            Align::Leading,
            &colors.text,
        );
        self.feed.paint(canvas, theme, &list_ui::Photos::default());
        self.paint_result_progress(canvas, theme, colors, width);
        if self.feed.list().is_empty() && (self.empty_matches() || self.smart_route()) {
            let area = self.feed_area(width);
            canvas.text(
                if self.smart_route() {
                    if self.smart.busy {
                        ""
                    } else if self.smart.submitted && self.smart.message.is_none() {
                        "Work IQ found no documents"
                    } else {
                        "Ask a question about your documents"
                    }
                } else {
                    "No files match"
                },
                [area[0], area[1], area[2], area[1] + 40],
                TextStyle::Body,
                Align::Center,
                &colors.text3,
            );
        }
    }
}
