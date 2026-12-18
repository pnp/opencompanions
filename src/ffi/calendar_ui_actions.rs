use super::{
    ACTION_ID, Align, AllowedUrl, CARD_HEADER, CalendarUi, Canvas, Child, Error, FOOTER,
    GetCursorPos, GetWindowRect, HWND, ICON_LINK, ICON_OPEN, ICON_VIDEO, Layout, Link, POINT,
    Palette, RECT, Rect, TODAY_ID, TextStyle, Theme, ToString, chrome, inflate, link, motion,
    outlined, place, rect, set_text,
};
use companion::url::Contact;

#[derive(Clone, Copy)]
pub(super) enum ActionKind {
    Join,
    /// Copies the meeting link; offered only when Join is.
    Copy,
    Outlook,
}

impl ActionKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Join => "Join",
            Self::Copy => "Copy link",
            Self::Outlook => "Open",
        }
    }

    /// The accessible name names the destination (R07); the visible label
    /// stays short.
    pub(super) const fn destination(self) -> &'static str {
        match self {
            Self::Join => "Join in Teams",
            Self::Copy => "Copy meeting link",
            Self::Outlook => "Open in Outlook on the web",
        }
    }

    pub(super) const fn width(self) -> i32 {
        match self {
            Self::Join => 84,
            // An icon button at the action row's end.
            Self::Copy => 32,
            Self::Outlook => 88,
        }
    }

    /// Control IDs keep their earlier values; Copy is new.
    pub(super) const fn id(self) -> usize {
        match self {
            Self::Join => ACTION_ID,
            Self::Outlook => ACTION_ID + 1,
            Self::Copy => ACTION_ID + 2,
        }
    }
}

pub(super) struct Action {
    pub(super) kind: ActionKind,
    pub(super) window: Child,
}

impl CalendarUi {
    /// The one rule for offering an action (AGENTS.md 5.3; decisions log
    /// 2026-11-10 "Account-confirmation failures"): only after this
    /// session's account check, and not while the last refresh failed.
    /// Every event shown (stored, fetched for another day, a search result
    /// with details matched by identity) passes through it.
    pub(super) const fn actions_ready(&self) -> bool {
        self.confirmed && !self.failed
    }

    pub(super) fn selected_link(&self, kind: ActionKind) -> Option<&AllowedUrl> {
        if !self.actions_ready() {
            return None;
        }
        let (_, event) = self.selected()?;
        let link = match kind {
            ActionKind::Join | ActionKind::Copy => &event.join,
            ActionKind::Outlook => &event.outlook,
        };
        match link {
            Some(Link::Allowed(url)) => Some(url),
            _ => None,
        }
    }

    pub(in super::super) fn selected_email(&self) -> Option<AllowedUrl> {
        if !self.actions_ready() {
            return None;
        }
        let (_, event) = self.selected()?;
        AllowedUrl::contact(Contact::Mail, &event.organizer_address)
    }

    pub(super) fn update_action_names(&self) -> Result<(), Error> {
        let event = self.selected().map(|(_, event)| event);
        for action in &self.buttons {
            let destination = if matches!(action.kind, ActionKind::Join) {
                self.selected_link(ActionKind::Join)
                    .map_or(action.kind.destination(), AllowedUrl::meeting_destination)
            } else {
                action.kind.destination()
            };
            let mut accessible = destination.to_string();
            if let Some(event) = event {
                accessible.push_str(": ");
                accessible.push_str(&event.subject);
            }
            set_text(action.window.0, &accessible)?;
        }
        Ok(())
    }

    /// Queue the app menu after the shell restores the view for native dispatch.
    pub(in super::super) fn app_menu(&mut self) -> Result<(), Error> {
        let mut bounds = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: GetWindowRect writes the live button's screen rectangle.
        if unsafe { GetWindowRect(self.app_menu.0, &raw mut bounds) } == 0 {
            return Err(Error::Window);
        }
        let today = self.clock.now.date;
        self.app_menu.queue(super::super::app::Popup {
            kind: super::super::app::PopupKind::App(&super::super::settings::CALENDAR),
            items: [
                (1, "Open Outlook calendar", true),
                (6, "New event", true),
                (2, "Go to today", self.selected_date != today || self.month),
                (3, "Quit Calendar", true),
                (4, "People cache settings", true),
                super::super::taskbar_pin::menu_item(5),
            ]
            .into_iter()
            .map(|(id, text, enabled)| (id, text.to_string(), enabled))
            .collect(),
            at: POINT {
                x: bounds.left,
                y: bounds.bottom,
            },
        });
        Ok(())
    }

    pub(in super::super) fn take_settings_popup(&mut self) -> Option<super::super::app::Popup> {
        self.app_menu.take_popup()
    }

    pub(in super::super) fn app_menu_result(
        &mut self,
        chosen: u32,
        at: POINT,
    ) -> Result<(), Error> {
        match chosen {
            1 => {
                let result = AllowedUrl::outlook_calendar()
                    .ok_or(link::Error)
                    .and_then(|url| link::open(self.parent, &url));
                self.open_result(result, "Couldn't open the link")
            }
            2 => self.select_day(TODAY_ID),
            3 => chrome::quit(self.parent).map_err(Error::from),
            5 => match super::super::taskbar_pin::request(self.parent) {
                Ok(()) => Ok(()),
                Err(text) => {
                    self.notice = Some(text.to_string());
                    self.show_status()
                }
            },
            4 => {
                let result = super::super::app::people_cache_menu(self.parent, at);
                match result {
                    Ok(false) => Ok(()),
                    Ok(true) => {
                        self.notice = Some("People cache setting saved".to_string());
                        self.show_status()
                    }
                    Err(()) => {
                        self.notice =
                            Some("Couldn't read or save the people cache setting".to_string());
                        self.show_status()
                    }
                }
            }
            6 => {
                let result = AllowedUrl::outlook_new_event()
                    .ok_or(link::Error)
                    .and_then(|url| link::open(self.parent, &url));
                self.open_result(result, "Couldn't open the new event")
            }
            _ => Ok(()),
        }
    }

    /// Places the action controls where `action_rects` puts them.
    pub(super) fn place_actions(&self, layout: Layout) -> Result<(), Error> {
        let dpi = self.dpi;
        let back = self.back_rect(self.expanded_rect(layout));
        let [left, top, back_right, bottom] = back.unwrap_or_default();
        place(
            self.close.0,
            dpi,
            left,
            top,
            back_right,
            bottom,
            back.is_some(),
        )?;
        for (action, bounds) in self.buttons.iter().zip(self.action_rects(layout)) {
            let [left, top, action_right, bottom] = bounds.unwrap_or_default();
            place(
                action.window.0,
                dpi,
                left,
                top,
                action_right,
                bottom,
                bounds.is_some(),
            )?;
        }
        Ok(())
    }

    /// The selected block's menu (docs/visual-spec.md "Calendar menu"
    /// order, eligible items only enabled): Join, Copy meeting link, Open in
    /// Outlook on the web, Email organizer, Open details. `keyboard` opens
    /// it at the block (Shift+F10, the menu key), else at the pointer.
    pub(in super::super) fn menu(&mut self, keyboard: bool) -> Result<(), Error> {
        // A search result gets its links first when the store has them.
        if let Some(event) = self.selected_event.filter(|_| self.showing_results()) {
            self.enrich_result(event)?;
        }
        let Some((card, _)) = self.selected() else {
            return Ok(());
        };
        let email_available = self.selected_email().is_some();
        let mut at = POINT { x: 0, y: 0 };
        let mut bounds = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: Both calls write into locals; the block is a live control.
        let placed = unsafe {
            if keyboard {
                let placed = GetWindowRect(card.window.0, &raw mut bounds) != 0;
                at = POINT {
                    x: bounds.left + 8,
                    y: bounds.bottom,
                };
                placed
            } else {
                GetCursorPos(&raw mut at) != 0
            }
        };
        if !placed {
            return Ok(());
        }
        let available = |kind| self.selected_link(kind).is_some();
        let chosen = chrome::popup(
            self.parent,
            &[
                (
                    1,
                    self.selected_link(ActionKind::Join)
                        .map_or("Join in Teams", AllowedUrl::meeting_destination),
                    available(ActionKind::Join),
                ),
                (2, "Copy meeting link", available(ActionKind::Copy)),
                (
                    3,
                    "Open in Outlook on the web",
                    available(ActionKind::Outlook),
                ),
                (5, "Email organizer", email_available),
                (4, "Open details", true),
            ],
            at,
        );
        match chosen {
            1 => self.activate(ActionKind::Join.id()),
            2 => self.activate(ActionKind::Copy.id()),
            3 => self.activate(ActionKind::Outlook.id()),
            4 => {
                self.expanded = true;
                self.position_controls()?;
                if let Some(index) = self.selected_card() {
                    self.reveal(index)?;
                }
                self.invalidate()
            }
            5 => {
                let result = self
                    .selected_email()
                    .ok_or(link::Error)
                    .and_then(|url| link::open(self.parent, &url));
                self.open_result(result, "Couldn't open the email draft")
            }
            _ => Ok(()),
        }
    }

    /// The Join pill on a block or agenda row while the Join timing rule
    /// holds (the selected one is backed by the Join control).
    pub(super) fn join_rect(&self, layout: Layout, index: usize) -> Option<Rect> {
        let card = self.cards.get(index)?;
        if !self.actions_ready()
            || self.showing_results()
            || (card.placement.all_day && !self.list_mode())
        {
            return None;
        }
        let now = self.now_utc()?;
        let joinable = self
            .day_calendar()
            .is_some_and(|calendar| calendar.joinable(card.placement.event, now));
        let [left, top, right, bottom] = self.card_rect(layout, index)?;
        // On a block, beside its "…" at the top; on a row, centered.
        let (end, top) = if self.list_mode() {
            (right - 40, (top + bottom) / 2 - 10)
        } else {
            (right - 30, top + 3)
        };
        let visible = joinable && top >= layout.grid_top && top + 20 <= layout.grid_bottom;
        let width = if right - left >= 160 { 60 } else { 24 };
        visible.then(|| rect(end - width, top, end, top + 20))
    }

    /// Where each action shows: in the expanded card's action row (every
    /// action the event allows; Copy link as an icon at the row's end),
    /// else only Join, on the selected block or row while the Join timing
    /// rule holds; `None` hides it.
    pub(super) fn action_rects(&self, layout: Layout) -> [Option<Rect>; 3] {
        let mut rects = [None; 3];
        if let Some([left, top, right, _]) = self.expanded_rect(layout) {
            let y = top + CARD_HEADER;
            let mut x = left + 16;
            for (slot, action) in rects.iter_mut().zip(&self.buttons) {
                if self.selected_link(action.kind).is_none() {
                    continue;
                }
                let width = action.kind.width();
                let bounds = if matches!(action.kind, ActionKind::Copy) {
                    rect(right - 16 - width, y, right - 16, y + FOOTER)
                } else {
                    let bounds = rect(x, y, x + width, y + FOOTER);
                    x += width + 8;
                    bounds
                };
                // An action scrolled out of the list hides.
                let inside = !self.list_mode()
                    || (bounds[1] >= layout.grid_top && bounds[3] <= layout.grid_bottom);
                *slot = inside.then_some(bounds);
            }
            return rects;
        }
        rects[0] = self
            .selected_card()
            .and_then(|index| self.join_rect(layout, index));
        rects
    }

    /// Runs an action for the selected event. Success of a copy is announced
    /// only after the clipboard took the link; a failed copy or open is
    /// reported in the status line and never closes the app (R07).
    pub(in super::super) fn activate(&mut self, id: usize) -> Result<(), Error> {
        if id == super::SUMMARY_ID {
            return self.activate_summary();
        }
        let kind = self
            .buttons
            .iter()
            .find(|action| action.kind.id() == id)
            .ok_or(Error::Window)?
            .kind;
        let Some(url) = self.selected_link(kind) else {
            return Ok(());
        };
        let text = match kind {
            ActionKind::Copy => match link::copy(self.parent, url) {
                Ok(()) => "Link copied",
                Err(_) => "Couldn't copy the link",
            },
            ActionKind::Join | ActionKind::Outlook => {
                return self.open_result(link::open(self.parent, url), "Couldn't open the link");
            }
        };
        self.notice = Some(text.to_string());
        self.show_status()
    }

    pub(in super::super) fn open_result(
        &mut self,
        result: Result<(), link::Error>,
        failure: &'static str,
    ) -> Result<(), Error> {
        if result.is_ok() {
            return Ok(());
        }
        self.notice = Some(failure.to_string());
        self.show_status()
    }

    /// The action controls' drawings: in the expanded card, Join filled,
    /// Open outlined and Copy link as an icon; the inline Join is the
    /// block's pill, so only its focus ring is drawn here.
    pub(super) fn paint_actions(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        layout: Layout,
        focus: HWND,
    ) {
        let expanded = self.expanded_rect(layout).is_some();
        for (action, bounds) in self.buttons.iter().zip(self.action_rects(layout)) {
            let Some(button) = bounds else {
                continue;
            };
            if expanded {
                let [x, top, button_right, bottom] = button;
                let hovered = self.hover == action.window.0;
                match action.kind {
                    ActionKind::Join => {
                        canvas.fill(
                            button,
                            4.0,
                            if hovered && motion::pressed(action.window.0) {
                                &colors.fill_pressed
                            } else if hovered {
                                &colors.fill_hover
                            } else {
                                &colors.fill
                            },
                        );
                        if theme.high_contrast {
                            canvas.stroke(button, 4.0, 1.0, &colors.on_fill);
                        }
                        canvas.text(
                            ICON_VIDEO,
                            rect(x + 8, top, x + 28, bottom),
                            TextStyle::Icon,
                            Align::Center,
                            &colors.on_fill,
                        );
                        canvas.text(
                            action.kind.label(),
                            rect(x + 32, top, button_right - 8, bottom),
                            TextStyle::BodyStrong,
                            Align::Leading,
                            &colors.on_fill,
                        );
                    }
                    ActionKind::Outlook => {
                        outlined(canvas, (colors, theme), button, hovered, 4.0);
                        canvas.text(
                            ICON_OPEN,
                            rect(x + 8, top, x + 28, bottom),
                            TextStyle::Icon,
                            Align::Center,
                            &colors.text,
                        );
                        canvas.text(
                            action.kind.label(),
                            rect(x + 34, top, button_right - 8, bottom),
                            TextStyle::BodyStrong,
                            Align::Leading,
                            &colors.text,
                        );
                    }
                    ActionKind::Copy => {
                        if hovered {
                            canvas.fill(button, 4.0, motion::subtle_fill(colors, action.window.0));
                        }
                        canvas.text(
                            ICON_LINK,
                            button,
                            TextStyle::Icon,
                            Align::Center,
                            &colors.text,
                        );
                    }
                }
            }
            if focus == action.window.0 {
                canvas.stroke(inflate(button, 2), 6.0, 2.0, &colors.text);
            }
        }
    }
}
