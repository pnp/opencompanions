//! People list notifications and view input routing.

use windows_sys::Win32::UI::Controls::{NM_CLICK, NM_DBLCLK, NMITEMACTIVATE};

use super::{
    BACK_ID, BANNER_ID, BEST_ID, BN_CLICKED, BN_KILLFOCUS, BN_SETFOCUS, CARD_ACTION_ID,
    CARD_ACTIONS, CLEAR_SEARCH_ID, Contact, Drill, EN_CHANGE, EN_KILLFOCUS, EN_SETFOCUS, Error,
    GetCursorPos, HWND, Module, NMHDR, Notice, POINT, PeopleUi, SEARCH_ID, SECTIONS, SETTINGS_ID,
    SORT_IDS, Section, SetFocus, UNDO_ID, Which, persona_view, ptr, redraw_all,
};

impl PeopleUi {
    /// # Safety
    /// `header` is Windows' live, synchronous `WM_NOTIFY` structure.
    pub(super) unsafe fn notify_lists(&mut self, header: *const NMHDR) -> Result<(), Error> {
        // SAFETY: Guaranteed by the caller.
        let mut notice = unsafe { self.persona.list.notify(header) };
        if self.persona.state.section == Section::Organization {
            // SAFETY: Guaranteed by the caller; a null header has no notification.
            if let Some(details) = unsafe { header.as_ref() }
                .filter(|details| details.hwndFrom == self.persona.list.view())
            {
                match details.code {
                    NM_CLICK => notice = self.persona.mouse_notice(notice),
                    NM_DBLCLK => {
                        // SAFETY: A list's NM_DBLCLK carries an NMITEMACTIVATE.
                        let item = unsafe { (*header.cast::<NMITEMACTIVATE>()).iItem };
                        notice = usize::try_from(item).map_or(Notice::None, Notice::Activate);
                    }
                    _ => {}
                }
            }
        }
        if notice != Notice::None {
            return self.persona_notice(notice);
        }
        for which in SECTIONS {
            // SAFETY: Guaranteed by the caller.
            let notice = unsafe { self.lists[which as usize].notify(header) };
            if notice != Notice::None {
                return self.notice_from(which, notice);
            }
        }
        Ok(())
    }

    pub(super) fn set_order(&mut self, alphabetical: bool) -> Result<(), Error> {
        if self.alphabetical == alphabetical {
            return Ok(());
        }
        self.alphabetical = alphabetical;
        self.rebuild()?;
        self.say(if alphabetical {
            "Sorted A to Z"
        } else {
            "In meeting order"
        })
    }

    /// A list's notice: activation opens the profile; quick actions open
    /// the profile, chat, the chat menu or the person menu.
    pub(super) fn notice_from(&mut self, which: Which, notice: Notice) -> Result<(), Error> {
        let person_at = |ui: &Self, position: usize| {
            ui.lists[which as usize]
                .list()
                .row(position)
                .and_then(|row| ui.person(&row.id))
                .cloned()
        };
        match notice {
            Notice::None => Ok(()),
            Notice::Changed => {
                self.active = which;
                self.notice = None;
                self.search_photos();
                self.refresh_view()
            }
            Notice::Activate(position) => {
                self.active = which;
                match person_at(self, position) {
                    Some(person) => self.open_profile(&person.id),
                    None => Ok(()),
                }
            }
            Notice::Quick(position, index) => {
                self.active = which;
                let Some(person) = person_at(self, position) else {
                    return Ok(());
                };
                if index == 0 {
                    self.contact(Contact::Chat, &person)
                } else {
                    let mut cursor = POINT { x: 0, y: 0 };
                    // SAFETY: GetCursorPos writes the cursor position.
                    if unsafe { GetCursorPos(&raw mut cursor) } == 0 {
                        return Ok(());
                    }
                    self.person_menu(&person, cursor)
                }
            }
            Notice::ToSearch => {
                let target = if self.drill == Drill::None {
                    self.search.0
                } else {
                    self.back.0
                };
                // SAFETY: The control is live on this thread.
                unsafe { SetFocus(target) };
                Ok(redraw_all(self.parent, false)?)
            }
        }
    }

    pub(super) fn hover(&mut self, hwnd: HWND, leave: bool) -> Result<(), Error> {
        // The proxies are click-through: the cursor decides, whichever
        // window reported it. Buttons report themselves (hover fills).
        let button = if leave { ptr::null_mut() } else { hwnd };
        let mut changed = button != self.hover;
        self.hover = button;
        for list in &mut self.lists {
            changed |= list.hover_cursor(leave);
        }
        changed |= self.persona.list.hover_cursor(leave);
        if changed {
            redraw_all(self.parent, false)?;
        }
        Ok(())
    }

    pub(super) fn scroll(&mut self, delta: i32) -> Result<(), Error> {
        if matches!(self.drill, Drill::Profile { .. }) {
            self.persona.list.wheel(delta)?;
        } else {
            self.lists[self.active as usize].wheel(delta)?;
            self.search_photos();
        }
        Ok(redraw_all(self.parent, false)?)
    }

    pub(super) fn command(&mut self, id: usize, notification: u32) -> Result<(), Error> {
        match (id, notification) {
            (id, BN_CLICKED)
                if (persona_view::TAB_ID..persona_view::TAB_ID + Section::ALL.len())
                    .contains(&id)
                    && matches!(self.drill, Drill::Profile { .. }) =>
            {
                self.persona.state.section = Section::ALL[id - persona_view::TAB_ID];
                self.refresh_view()
            }
            (persona_view::RETRY_ID, BN_CLICKED) if matches!(self.drill, Drill::Profile { .. }) => {
                self.retry_organization()
            }
            (persona_view::HOME_ID, BN_CLICKED) if matches!(self.drill, Drill::Profile { .. }) => {
                self.organization_home()
            }
            (persona_view::PROFILE_ID, BN_CLICKED)
                if matches!(self.drill, Drill::Profile { .. }) && self.may_act()? =>
            {
                self.persona.state.section = Section::Overview;
                self.refresh_view()
            }
            (persona_view::TEAM_ID, BN_CLICKED) if matches!(self.drill, Drill::Profile { .. }) => {
                if let Some(command) = self.persona.team_command() {
                    self.organization_command(command)
                } else {
                    self.say("Select a direct report to expand its team")
                }
            }
            (SEARCH_ID, EN_CHANGE) => self.search_changed(),
            (SEARCH_ID, BN_CLICKED) => self.enter(),
            (CLEAR_SEARCH_ID, BN_CLICKED) => self.clear_search().map(|_| ()),
            (SETTINGS_ID, BN_CLICKED) => self.settings_menu(),
            (BACK_ID, BN_CLICKED) => self.close_drill().map(|_| ()),
            (BANNER_ID, BN_CLICKED) => self.open_meeting(),
            (BEST_ID, BN_CLICKED) => match self.best_id.clone() {
                Some(id) => self.open_profile(&id),
                None => Ok(()),
            },
            (id, BN_CLICKED)
                if (CARD_ACTION_ID..CARD_ACTION_ID + CARD_ACTIONS.len()).contains(&id) =>
            {
                self.card_action(CARD_ACTIONS[id - CARD_ACTION_ID])
            }
            (id, BN_CLICKED) if SORT_IDS.contains(&id) => self.set_order(id == SORT_IDS[1]),
            (UNDO_ID, BN_CLICKED) => self.undo(),
            (_, BN_SETFOCUS | BN_KILLFOCUS | EN_SETFOCUS | EN_KILLFOCUS) => {
                Ok(redraw_all(self.parent, false)?)
            }
            _ => Ok(()),
        }
    }
}
