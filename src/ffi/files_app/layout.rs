use super::{
    ACTION_ID, APP_MENU_ID, ActionKind, BACK_ID, BN_CLICKED, BN_KILLFOCUS, BN_SETFOCUS, CARD_TOP,
    CHIP_ID, CLEAR_SEARCH_ID, DETAIL_ACTIONS, EN_CHANGE, EN_KILLFOCUS, EN_SETFOCUS, Error, FilesUi,
    Font, GetCursorPos, HWND, MARGIN, Module, POINT, Rect, SEARCH_ID, SEARCH_TOP, SLOTS,
    ScreenToClient, SendMessageW, String, TITLE_ID, WM_SETFONT, place, point, ptr, redraw_all,
};

impl FilesUi {
    pub(super) fn position(&mut self) -> Result<(), Error> {
        let (width, _) = self.dips()?;
        let dpi = self.dpi;
        let right = width - MARGIN;
        let list = self.details.is_none();
        let picking = self.picker.is_some();
        let smart = self.smart_route();
        let [left, top, menu_right, bottom] = Self::app_menu_rect(right);
        place(self.app_menu.0, dpi, left, top, menu_right, bottom, true)?;
        place(
            self.back.0,
            dpi,
            MARGIN - 6,
            12,
            MARGIN + 22,
            40,
            !list || picking,
        )?;
        place(
            self.search_label.0,
            dpi,
            MARGIN,
            SEARCH_TOP,
            MARGIN + 36,
            SEARCH_TOP + 32,
            list,
        )?;
        self.position_search(dpi, right, list, smart)?;
        let (shown, _) = self.chip_layout(right);
        for (index, chip) in self.chips.iter().enumerate() {
            match shown.iter().find(|(slot, _)| *slot == index) {
                Some((_, [left, top, chip_right, bottom])) if list && !picking && !smart => {
                    place(chip.0, dpi, *left, *top, *chip_right, *bottom, true)?;
                }
                _ => place(chip.0, dpi, 0, 0, 1, 1, false)?,
            }
        }
        self.feed.set_shown(list && !picking)?;
        self.feed.layout(self.feed_area(width), dpi)?;
        self.picker_list.set_shown(picking)?;
        self.picker_list.layout(self.feed_area(width), dpi)?;
        let [_, title_top, title_right, title_bottom] = self.title_rect(right);
        place(
            self.title.0,
            dpi,
            MARGIN + 80,
            title_top,
            title_right,
            title_bottom,
            !list,
        )?;
        place(
            self.details_text.0,
            dpi,
            MARGIN + 80,
            CARD_TOP + 42,
            right - 16,
            CARD_TOP + 60,
            !list,
        )?;
        for (index, (action, control)) in DETAIL_ACTIONS.iter().zip(&self.actions).enumerate() {
            let [left, top, action_right, bottom] = Self::detail_action_rect(index);
            let show = !list && self.action_available(*action);
            place(control.0, dpi, left, top, action_right, bottom, show)?;
        }
        let status = self.status_top();
        place(
            self.status_control.0,
            dpi,
            MARGIN,
            status,
            right,
            status + 20,
            true,
        )?;
        Ok(())
    }

    /// The details card's title line (a link that opens the file).
    pub(super) fn title_rect(&self, right: i32) -> Rect {
        let _ = self;
        [MARGIN + 80, CARD_TOP + 16, right - 16, CARD_TOP + 40]
    }

    /// The details view's action icons, left to right below the title.
    pub(super) const fn detail_action_rect(index: usize) -> Rect {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_possible_wrap,
            reason = "Five actions"
        )]
        let left = MARGIN + 12 + index as i32 * 48;
        [left, CARD_TOP + 76, left + 40, CARD_TOP + 108]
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
        self.position()
    }

    pub(super) fn hover(&mut self, hwnd: HWND, leave: bool) -> Result<(), Error> {
        // The proxies are click-through: the cursor decides, whichever
        // window reported it. Buttons report themselves (hover fills).
        let button = if leave { ptr::null_mut() } else { hwnd };
        let moved = button != self.hover;
        self.hover = button;
        let rows = self.feed.hover_cursor(leave) | self.picker_list.hover_cursor(leave);
        if rows || moved {
            redraw_all(self.parent, false)?;
        }
        if self.details.is_some() {
            let tip = (!leave).then(|| self.detail_label_tip()).flatten();
            self.tip.show(
                tip.as_ref()
                    .map(|(title, text)| (title.as_str(), text.as_str())),
            );
        } else {
            self.tip.show(self.feed.hover_tip());
        }
        Ok(())
    }

    /// The details view's sensitivity shield, at the preview's top left.
    pub(super) const fn detail_label_rect() -> Rect {
        super::super::list_ui::shield_rect(MARGIN + 20, CARD_TOP + 130)
    }

    /// The details shield's tooltip under the pointer: the label's path
    /// and its description.
    fn detail_label_tip(&self) -> Option<(String, String)> {
        let label = self.target()?.sensitivity.as_ref()?;
        let mut point = POINT { x: 0, y: 0 };
        // SAFETY: A local out-pointer and this view's live parent window.
        if unsafe {
            GetCursorPos(&raw mut point) == 0 || ScreenToClient(self.parent, &raw mut point) == 0
        } {
            return None;
        }
        let dip = |value| i32::try_from(i64::from(value) * 96 / i64::from(self.dpi.max(1))).ok();
        let [left, top, right, bottom] = Self::detail_label_rect();
        if !(left - 2..right + 2).contains(&dip(point.x)?)
            || !(top..bottom).contains(&dip(point.y)?)
        {
            return None;
        }
        Some((
            companion::text::neutralize(&label.display_name),
            label
                .tooltip
                .as_deref()
                .map(companion::text::neutralize)
                .unwrap_or_default(),
        ))
    }

    pub(super) fn scroll(&mut self, delta: i32) -> Result<(), Error> {
        self.tip.show(None);
        if self.picker.is_some() {
            self.picker_list.wheel(delta)?;
        } else {
            self.feed.wheel(delta)?;
            if delta > 0 {
                self.load_more()?;
            }
        }
        Ok(redraw_all(self.parent, false)?)
    }

    /// The primary button went down: a quick action under it shows
    /// pressed.
    pub(super) fn press(&mut self, lparam: isize) -> Result<(), Error> {
        let (x, y) = point(lparam);
        if self.picker_list.press(x, y) | self.feed.press(x, y) {
            redraw_all(self.parent, false)?;
        }
        Ok(())
    }

    fn position_search(&self, dpi: u32, right: i32, list: bool, smart: bool) -> Result<(), Error> {
        let typed = !self.field_text().is_empty();
        place(
            self.search.0,
            dpi,
            MARGIN + 40,
            SEARCH_TOP + 6,
            right
                - if smart {
                    84
                } else if typed {
                    40
                } else {
                    16
                },
            SEARCH_TOP + 26,
            list,
        )?;
        place(
            self.smart_submit.0,
            dpi,
            right - 48,
            SEARCH_TOP + 3,
            right - 4,
            SEARCH_TOP + 29,
            list && smart,
        )?;
        let [left, top, clear_right, bottom] = Self::clear_rect(right);
        place(
            self.clear_search.0,
            dpi,
            left - if smart { 44 } else { 0 },
            top,
            clear_right - if smart { 44 } else { 0 },
            bottom,
            list && typed,
        )?;
        Ok(())
    }

    pub(super) fn command(&mut self, id: usize, notification: u32) -> Result<(), Error> {
        match (id, notification) {
            (SEARCH_ID, EN_CHANGE) => self.search_changed(),
            (SEARCH_ID, BN_CLICKED) => self.enter(),
            (super::smart::SUBMIT_ID, BN_CLICKED) => self.smart_submit(),
            (CLEAR_SEARCH_ID, BN_CLICKED) => self.clear_search().map(|_| ()),
            (APP_MENU_ID, BN_CLICKED) => {
                self.app_menu();
                Ok(())
            }
            (BACK_ID, BN_CLICKED) if self.picker.is_some() => self.close_picker(None),
            (BACK_ID, BN_CLICKED) => self.close_details().map(|_| ()),
            (TITLE_ID, BN_CLICKED) => self.act(ActionKind::Open),
            (id, BN_CLICKED) if (CHIP_ID..CHIP_ID + SLOTS.len()).contains(&id) => {
                self.chip(id - CHIP_ID)
            }
            (id, BN_CLICKED) if (ACTION_ID..ACTION_ID + DETAIL_ACTIONS.len()).contains(&id) => {
                self.act(DETAIL_ACTIONS[id - ACTION_ID])
            }
            (_, BN_SETFOCUS | BN_KILLFOCUS | EN_SETFOCUS | EN_KILLFOCUS) => {
                Ok(redraw_all(self.parent, false)?)
            }
            _ => Ok(()),
        }
    }
}
