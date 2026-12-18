use super::{ActionKind, Error, FilesUi, POINT, Popup, PopupKind, String, link};
use companion::{
    files_smart::Candidate,
    url::{AllowedUrl, OfficeUri},
};

impl FilesUi {
    fn smart_file(&self, position: usize) -> Option<&Candidate> {
        let id = &self.feed.list().row(position)?.id;
        self.smart.files.iter().find(|file| file.id() == *id)
    }

    pub(super) fn smart_action_available(&self, action: ActionKind) -> bool {
        if self.smart.owner.is_none() || self.smart.owner != self.smart_owner() {
            return false;
        }
        let Some(file) = self
            .focused_position()
            .and_then(|position| self.smart_file(position))
        else {
            return false;
        };
        let Ok(url) = AllowedUrl::new(&file.url) else {
            return false;
        };
        if !url.is_sharepoint() {
            return false;
        }
        match action {
            ActionKind::Open | ActionKind::Web | ActionKind::Copy => true,
            ActionKind::Desktop => OfficeUri::new(&url, &file.title).is_ok(),
            ActionKind::Location | ActionKind::Share => false,
        }
    }

    pub(super) fn smart_activate(&mut self, position: usize, desktop: bool) -> Result<(), Error> {
        if self.smart.owner.is_none() || self.smart.owner != self.smart_owner() {
            return self.say("The Files account changed. This result cannot be opened");
        }
        let Some(file) = self.smart_file(position) else {
            return self.say("The Work IQ result is no longer available");
        };
        let Ok(url) = AllowedUrl::new(&file.url) else {
            return self.say("The source link cannot be opened");
        };
        if !url.is_sharepoint() {
            return self.say("The source link cannot be opened");
        }
        let result = if desktop {
            match OfficeUri::new(&url, &file.title) {
                Ok(uri) => link::open_office(self.parent, &uri),
                Err(_) => link::open(self.parent, &url),
            }
        } else {
            link::open(self.parent, &url)
        };
        if result.is_err() {
            return self.say("Couldn't open the source document");
        }
        Ok(())
    }

    pub(super) fn smart_act(&mut self, action: ActionKind) -> Result<(), Error> {
        if !self.smart_action_available(action) {
            return self.say("This action is unavailable for the Work IQ result");
        }
        let Some(position) = self.focused_position() else {
            return Ok(());
        };
        if action == ActionKind::Copy {
            let Some(file) = self.smart_file(position) else {
                return Ok(());
            };
            let Ok(url) = AllowedUrl::new(&file.url) else {
                return self.say("The source link cannot be copied");
            };
            return match link::copy(self.parent, &url) {
                Ok(()) => self.say("Link copied. It works for people who already have access"),
                Err(_) => self.say("Couldn't copy the source link"),
            };
        }
        let desktop = match action {
            ActionKind::Web => false,
            ActionKind::Desktop => true,
            _ => self.desktop,
        };
        self.smart_activate(position, desktop)
    }

    pub(super) fn smart_menu(&mut self, at: POINT) {
        self.menu_target = self
            .focused_position()
            .and_then(|position| self.smart_file(position))
            .map(|file| (file.id(), false, self.query.generation, self.account));
        self.popup = Some(Popup {
            kind: PopupKind::Row,
            items: [
                (1, "Open in web", ActionKind::Web),
                (2, "Open in desktop app", ActionKind::Desktop),
                (4, "Copy link", ActionKind::Copy),
            ]
            .into_iter()
            .map(|(id, text, action)| (id, String::from(text), self.smart_action_available(action)))
            .collect(),
            at,
        });
    }

    pub(super) fn smart_menu_result(&mut self, chosen: u32) -> Result<(), Error> {
        let current = self
            .focused_position()
            .and_then(|position| self.smart_file(position))
            .map(|file| (file.id(), false, self.query.generation, self.account));
        if self.menu_target.take() != current || current.is_none() {
            return Ok(());
        }
        match chosen {
            1 => self.smart_act(ActionKind::Web),
            2 => self.smart_act(ActionKind::Desktop),
            4 => self.smart_act(ActionKind::Copy),
            _ => Ok(()),
        }
    }
}
