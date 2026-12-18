//! People-specific organization controls and account-tagged worker ownership.

use companion::organization::{Command, Request};
use companion::persona::{Contact, Load};

use super::{
    Cause, Data, Drill, Error, PEOPLE_MESSAGE, PeopleUi, Section, persona, persona_net, redraw_all,
    worker,
};

impl PeopleUi {
    pub(super) fn start_organization(&mut self) {
        if self.persona.state.section != Section::Organization
            || !matches!(self.drill, Drill::Profile { .. })
            || !self.confirmed()
        {
            return;
        }
        let Load::Ready(organization) = &mut self.persona.state.organization else {
            return;
        };
        if let Some(request) = organization.automatic() {
            self.organization_worker(request);
        }
    }

    fn organization_worker(&mut self, request: Request) {
        let generation = self.persona.state.generation;
        #[cfg(test)]
        if self.live.is_some() {
            // Fixture tests deliver the same typed outcome without using Graph.
            return;
        }
        let Some(live) = &self.live else {
            let _ = self.persona.state.deliver(
                generation,
                Data::OrganizationUpdate(request, Err(Cause::Token)),
            );
            return;
        };
        let directory = live.directory.clone();
        let failed = request.clone();
        if !worker::start(
            self.parent,
            PEOPLE_MESSAGE,
            self.account as usize,
            move || persona_net::organization::load(directory.as_deref(), generation, request),
        ) {
            let _ = self.persona.state.deliver(
                generation,
                Data::OrganizationUpdate(failed, Err(Cause::Local)),
            );
        }
    }

    pub(super) fn organization_command(&mut self, command: Command) -> Result<(), Error> {
        if !self.may_act()?
            || !matches!(self.drill, Drill::Profile { .. })
            || self.persona.state.section != Section::Organization
        {
            return Ok(());
        }
        let Load::Ready(organization) = &mut self.persona.state.organization else {
            return self.say("Organization details are not loaded");
        };
        if organization.pending() {
            return self.say("Organization details are loading");
        }
        match organization.begin(command) {
            Ok(Some(request)) => self.organization_worker(request),
            Ok(None) => {}
            Err(cause) => {
                self.refresh_view()?;
                return self.say(if cause == Cause::TooLarge {
                    "Organization display limit reached"
                } else {
                    persona::failure(cause)
                });
            }
        }
        self.refresh_view()?;
        redraw_all(self.parent, false)?;
        Ok(())
    }

    pub(super) fn retry_organization(&mut self) -> Result<(), Error> {
        if self.persona.state.section == Section::Organization {
            if let Load::Ready(organization) = &self.persona.state.organization {
                if let Some(command) = organization
                    .retry_command()
                    .filter(|_| organization.directory_id().is_some())
                {
                    return self.organization_command(command);
                }
            }
        }
        self.persona.state.retry();
        self.refresh_view()
    }

    pub(super) fn organization_home(&mut self) -> Result<(), Error> {
        if !self.may_act()? || self.persona.state.section != Section::Organization {
            return Ok(());
        }
        let generation = self.persona.state.generation;
        if self.persona.home_pending == Some(generation) {
            return self.say("Loading your organization");
        }
        let Some(live) = &self.live else {
            return self.say("Confirm your account to open your organization");
        };
        if matches!(&self.persona.state.contact, Load::Ready(contact) if contact.person.id.eq_ignore_ascii_case(&live.object))
        {
            return Ok(());
        }
        let object = live.object.clone();
        let directory = live.directory.clone();
        self.persona.home_pending = Some(generation);
        #[cfg(test)]
        {
            let _ = (object, directory);
            self.persona.sync_organization_buttons()
        }
        #[cfg(not(test))]
        if !worker::start(
            self.parent,
            PEOPLE_MESSAGE,
            self.account as usize,
            move || persona_net::organization::home(directory.as_deref(), generation, &object),
        ) {
            self.persona.home_pending = None;
            return self.say(persona::failure(Cause::Local));
        }
        #[cfg(not(test))]
        self.persona.sync_organization_buttons()
    }

    pub(super) fn receive_organization_home(
        &mut self,
        generation: u32,
        result: Result<Contact, Cause>,
    ) -> Result<(), Error> {
        if self.persona.home_pending != Some(generation) {
            return Ok(());
        }
        self.persona.home_pending = None;
        self.persona.sync_organization_buttons()?;
        if generation != self.persona.state.generation {
            return Ok(());
        }
        match result {
            Ok(contact)
                if self
                    .live
                    .as_ref()
                    .is_some_and(|live| contact.person.id.eq_ignore_ascii_case(&live.object))
                    && self.confirmed() =>
            {
                if self.profile_history.len() == 8 {
                    self.profile_history.remove(0);
                }
                self.open_person_details(contact.person.clone(), Some(contact))
            }
            Ok(_) => self.say(persona::failure(Cause::Malformed)),
            Err(cause) => {
                self.persona.sync_organization_buttons()?;
                self.say(persona::failure(cause))
            }
        }
    }
}
