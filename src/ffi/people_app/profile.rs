//! People profile requests, actions and bounded navigation.

use super::{
    AllowedUrl, CARD_ACTIONS, CardAction, Cause, Contact, Data, Drill, Error, FILE_ICON_MESSAGE,
    FileIconResult, GetFocus, KillTimer, LPARAM, MEETING_TIMER, Notice, PEOPLE_MESSAGE, PeopleUi,
    Person, Section, SetFocus, ShellIconResult, Which, chrome, file_icons, link, persona,
    persona_net, persona_view, redraw_all, time, worker,
};

impl PeopleUi {
    pub(super) fn apply_persona_icon(&mut self, message: u32, lparam: LPARAM) -> Result<(), Error> {
        let changed = if message == FILE_ICON_MESSAGE {
            // SAFETY: This worker message owns exactly one FileIconResult.
            let result = unsafe { worker::take::<FileIconResult>(lparam) };
            let changed = result
                .bytes
                .as_deref()
                .is_some_and(|bytes| self.persona.list.apply_file_icon(&result.asset, bytes));
            if !changed {
                chrome::diagnostic(c"OpenCompanion: file icon load failed.".as_ptr().cast());
            }
            changed
        } else {
            // SAFETY: The other accepted message owns exactly one ShellIconResult.
            let result = unsafe { worker::take::<ShellIconResult>(lparam) };
            self.persona
                .list
                .apply_shell_icon(&result.extension, result.image)
        };
        self.request_persona_icons();
        if changed {
            redraw_all(self.parent, false)?;
        }
        Ok(())
    }

    pub(super) fn request_persona_icons(&mut self) {
        if self.live.is_some()
            && self.confirmed()
            && matches!(self.drill, Drill::Profile { .. })
            && self.persona.state.section == Section::Files
            && super::app::visible(self.parent)
        {
            file_icons::request(&mut self.persona.list, self.parent);
        }
    }

    pub(super) fn start_persona(&mut self) {
        if !matches!(self.drill, Drill::Profile { .. }) || !self.confirmed() {
            return;
        }
        let Some(person) = self.card_person().cloned() else {
            return;
        };
        let section = self.persona.state.section;
        if !self.persona.state.begin(section) {
            return;
        }
        let generation = self.persona.state.generation;
        #[cfg(test)]
        if self.live.is_some() {
            // Synthetic UI tests supply outcomes, never live profile requests.
            return;
        }
        let Some(live) = &self.live else {
            #[cfg(any(test, debug_assertions))]
            let data = persona_net::sample(section, &person);
            #[cfg(not(any(test, debug_assertions)))]
            let data = Data::failed(section, Cause::Token);
            let _ = self.persona.state.deliver(generation, data);
            return;
        };
        let directory = live.directory.clone();
        let address = person.email;
        let directory_id = match &self.persona.state.contact {
            persona::Load::Ready(contact) if companion::photos::object_id(&contact.person.id) => {
                Some(contact.person.id.clone())
            }
            _ => None,
        };
        if !worker::start(
            self.parent,
            PEOPLE_MESSAGE,
            self.account as usize,
            move || {
                persona_net::load(
                    directory.as_deref(),
                    generation,
                    section,
                    &address,
                    directory_id.as_deref(),
                )
            },
        ) {
            let _ = self
                .persona
                .state
                .deliver(generation, Data::failed(section, Cause::Local));
        }
    }

    pub(super) fn persona_notice(&mut self, notice: Notice) -> Result<(), Error> {
        match notice {
            Notice::Activate(position) => {
                if !self.may_act()? {
                    return Ok(());
                }
                match self.persona.action(position) {
                    persona_view::Action::Person(person) => self.open_person(person),
                    persona_view::Action::Open(url) => match link::open(self.parent, &url) {
                        Ok(()) => Ok(()),
                        Err(_) => self.say("Couldn't open the link"),
                    },
                    persona_view::Action::Copy(value) => match link::copy_text(self.parent, &value)
                    {
                        Ok(()) => self.say("Contact detail copied"),
                        Err(_) => self.say("Couldn't copy the contact detail"),
                    },
                    persona_view::Action::Organization(command) => {
                        self.organization_command(command)
                    }
                    persona_view::Action::Unavailable => {
                        self.say("No safe link is available for this item")
                    }
                }
            }
            Notice::ToSearch => {
                self.persona.focus_tab();
                Ok(())
            }
            Notice::Changed => {
                self.persona.sync_organization_buttons()?;
                Ok(redraw_all(self.parent, false)?)
            }
            _ => Ok(()),
        }
    }

    /// Copy contact: success is announced only after the clipboard took the
    /// text (AGENTS.md 5.9 (16)).
    pub(super) fn copy_contact(&mut self, person: &Person) -> Result<(), Error> {
        if !self.may_act()? {
            return Ok(());
        }
        match link::copy_text(self.parent, &person.contact()) {
            Ok(()) => self.say("Contact copied"),
            Err(_) => self.say("Couldn't copy the contact"),
        }
    }

    /// Opens a fixed Teams or Outlook on the web link for the person's
    /// plain address.
    pub(super) fn contact(&mut self, kind: Contact, person: &Person) -> Result<(), Error> {
        if !self.may_act()? {
            return Ok(());
        }
        let opened = AllowedUrl::contact(kind, &person.email)
            .is_some_and(|url| link::open(self.parent, &url).is_ok());
        if opened {
            Ok(())
        } else {
            self.say("Couldn't open the link")
        }
    }

    /// A card action for the card's person.
    pub(super) fn card_action(&mut self, action: CardAction) -> Result<(), Error> {
        let Some(person) = self.card_person().cloned() else {
            return Ok(());
        };
        // A disabled action is refused even if a message names it.
        if !self.card_action_enabled(action, &person) {
            return Ok(());
        }
        let index = CARD_ACTIONS
            .iter()
            .position(|known| *known == action)
            .unwrap_or(0);
        let anchor = self.card_actions.get(index).map(|child| child.0);
        match action {
            CardAction::Video => self.contact(Contact::Video, &person),
            CardAction::Chat => self.contact(Contact::Chat, &person),
            CardAction::Mail => self.contact(Contact::Mail, &person),
            CardAction::More => match self.menu_point(-1, anchor) {
                Some(at) => self.person_menu(&person, at),
                None => Ok(()),
            },
        }
    }

    /// Opens a person's profile card (from a row, the Best match or an
    /// invitee).
    pub(super) fn open_profile(&mut self, id: &str) -> Result<(), Error> {
        let Some(person) = self.person(id).cloned() else {
            return Ok(());
        };
        self.open_person(person)
    }

    pub(super) fn open_person(&mut self, person: Person) -> Result<(), Error> {
        self.open_person_details(person, None)
    }

    pub(super) fn open_person_details(
        &mut self,
        person: Person,
        contact: Option<persona::Contact>,
    ) -> Result<(), Error> {
        let organization = matches!(self.drill, Drill::Profile { .. })
            && self.persona.state.section == Section::Organization;
        let id = person.id.clone();
        let from_meeting = matches!(
            self.drill,
            Drill::Meeting
                | Drill::Profile {
                    from_meeting: true,
                    ..
                }
        );
        if let Some(previous) = self
            .profile_person
            .take()
            .filter(|_| matches!(self.drill, Drill::Profile { .. }))
        {
            if self.profile_history.len() == 8 {
                self.profile_person = Some(previous);
                return self.say("Go back before opening another organization member");
            }
            let generation = self.persona.state.generation;
            self.profile_history
                .push((previous, core::mem::take(&mut self.persona.state)));
            self.persona.state.generation = generation;
        } else {
            self.profile_history.clear();
        }
        self.profile_person = Some(person);
        self.persona.state.reset();
        if let Some(contact) = contact {
            self.persona.state.contact = persona::Load::Ready(contact);
        }
        if organization {
            self.persona.state.section = Section::Organization;
        }
        self.drill = Drill::Profile {
            id: id.clone(),
            from_meeting,
        };
        if self.search_photo_ids.take().is_some() {
            self.account_gate.advance_search();
            if let Some(live) = &mut self.live {
                live.group_photos.clear();
            }
        }
        self.notice = None;
        self.start_profile(&id);
        self.rebuild()?;
        // SAFETY: The Back button is live on this thread.
        unsafe { SetFocus(self.back.0) };
        self.show_status()
    }

    /// Opens the meeting's invitees.
    pub(super) fn open_meeting(&mut self) -> Result<(), Error> {
        if !self.banner_shown() {
            return self.expire_meeting();
        }
        self.drill = Drill::Meeting;
        self.notice = None;
        self.rebuild()?;
        if !self.lists[Which::Invited as usize].focus_first() {
            // SAFETY: The Back button is live on this thread.
            unsafe { SetFocus(self.back.0) };
        }
        self.active = Which::Invited;
        self.show_status()
    }

    pub(super) fn expire_meeting(&mut self) -> Result<(), Error> {
        let Some(meeting) = &self.meeting else {
            return Ok(());
        };
        let now = time::utc_now().map_err(|_| Error::Window)?;
        if meeting.in_progress(now.seconds()) {
            return Ok(());
        }
        let meeting_view = self.drill == Drill::Meeting;
        // SAFETY: Reads only this thread's current focus.
        let focus_search = meeting_view || unsafe { GetFocus() } == self.banner.0;
        self.meeting = None;
        // SAFETY: This thread owns the parent window and its timer.
        unsafe { KillTimer(self.parent, MEETING_TIMER) };
        match &mut self.drill {
            Drill::Meeting => self.drill = Drill::None,
            Drill::Profile { from_meeting, .. } => *from_meeting = false,
            Drill::None => {}
        }
        self.rebuild()?;
        if focus_search {
            // SAFETY: The search control is live and is visible on the home view.
            unsafe { SetFocus(self.search.0) };
        }
        self.show_status()
    }

    /// Back (or Esc) from a drill-in: a profile returns to where it was
    /// opened. Returns whether a drill-in was open.
    pub(super) fn close_drill(&mut self) -> Result<bool, Error> {
        if let Drill::Profile { from_meeting, .. } = self.drill {
            if let Some((person, mut state)) = self.profile_history.pop() {
                state.resume(self.persona.state.generation.wrapping_add(1));
                self.persona.state = state;
                self.drill = Drill::Profile {
                    id: person.id.clone(),
                    from_meeting,
                };
                self.profile_person = Some(person);
                self.notice = None;
                self.rebuild()?;
                self.persona.focus_tab();
                return Ok(true);
            }
        }
        let (next, focus) = match &self.drill {
            Drill::None => return Ok(false),
            Drill::Profile {
                id,
                from_meeting: true,
            } => (Drill::Meeting, Some((Which::Invited, id.clone()))),
            Drill::Profile { id, .. } => (Drill::None, Some((Which::Top, id.clone()))),
            Drill::Meeting => (Drill::None, None),
        };
        self.drill = next;
        self.profile_person = None;
        self.profile_history.clear();
        self.persona.state.reset();
        self.notice = None;
        self.rebuild()?;
        let banner = self.banner_shown();
        match focus {
            Some((which, id)) if self.drill == Drill::Meeting => self.focus_person(which, &id),
            Some((_, id)) if self.searching_mode() && self.best_id.as_deref() == Some(&id) => {
                // SAFETY: The card button is live on this thread.
                unsafe { SetFocus(self.best.0) };
            }
            Some((_, id)) => {
                self.focus_person(Which::Favorites, &id);
                self.focus_person(Which::Top, &id);
            }
            None if banner => {
                // SAFETY: The banner is live on this thread.
                unsafe { SetFocus(self.banner.0) };
            }
            None => {
                // SAFETY: The search control is live on this thread.
                unsafe { SetFocus(self.search.0) };
            }
        }
        self.show_status()?;
        Ok(true)
    }
}
