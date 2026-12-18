//! Native People settings and person menus.

use super::{
    AllowedUrl, Contact, Error, GetCursorPos, GetWindowRect, HWND, LPARAM, POINT, PeopleUi, Person,
    RECT, String, chrome, link,
};

impl PeopleUi {
    /// Where a menu opens: the pointer for a click, else below `anchor`
    /// (or the focused row for Shift+F10).
    pub(super) fn menu_point(&self, lparam: LPARAM, anchor: Option<HWND>) -> Option<POINT> {
        if lparam != -1 {
            let mut cursor = POINT { x: 0, y: 0 };
            // SAFETY: GetCursorPos writes the cursor position.
            return (unsafe { GetCursorPos(&raw mut cursor) } != 0).then_some(cursor);
        }
        if let Some(anchor) = anchor {
            let mut bounds = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            // SAFETY: GetWindowRect writes the live control's screen rectangle.
            if unsafe { GetWindowRect(anchor, &raw mut bounds) } != 0 {
                return Some(POINT {
                    x: bounds.left,
                    y: bounds.bottom,
                });
            }
        }
        self.lists[self.active as usize].menu_point()
    }

    /// The person "…" menu (docs/visual-spec.md, the reference order):
    /// audio and video call, e-mail, then the favorite toggle and Copy
    /// contact. Links need a plain address. "View shared files" is hidden.
    pub(super) fn person_menu(&mut self, person: &Person, at: POINT) -> Result<(), Error> {
        let acts = self.confirmed();
        let linked = acts && AllowedUrl::contact(Contact::Mail, &person.email).is_some();
        let favorite = self.favorites.contains(&person.id);
        let directory = self.favoritable(&person.id);
        let items = [
            (2, "Start a video call in Teams", linked),
            (4, "Compose an email", linked),
            (1, "Start an audio call in Teams", linked),
            (
                5,
                if favorite {
                    "Remove from Favorites"
                } else {
                    "Add to Favorites"
                },
                acts && self.favorites_ready()
                    && directory
                    && (favorite || !self.favorites.is_full()),
            ),
            (6, "Copy contact", acts),
        ];
        let card = self.card_person().is_some_and(|card| card.id == person.id);
        let chosen = chrome::popup(self.parent, &items[if card { 2 } else { 0 }..], at);
        match chosen {
            1 => self.contact(Contact::Call, person),
            2 => self.contact(Contact::Video, person),
            4 => self.contact(Contact::Mail, person),
            5 => self.toggle_favorite(&person.id),
            6 => self.copy_contact(person),
            _ => Ok(()),
        }
    }

    /// Shift+F10, the menu key or a right click: the person menu for the
    /// focused card or row.
    pub(super) fn context_menu(&mut self, lparam: LPARAM) -> Result<(), Error> {
        let Some(person) = self.focused().cloned() else {
            return Ok(());
        };
        let anchor = self.card_person().is_some().then_some(self.best.0);
        let Some(at) = self.menu_point(lparam, anchor) else {
            return Ok(());
        };
        self.person_menu(&person, at)
    }

    pub(super) fn settings_menu(&mut self) -> Result<(), Error> {
        let at = self
            .menu_point(-1, Some(self.settings.0))
            .ok_or(Error::Window)?;
        self.settings.queue(super::app::Popup {
            kind: super::app::PopupKind::App(&super::super::settings::PEOPLE),
            items: [
                (1, "Open People in Outlook on the web", true),
                (2, "Quit People", true),
                (3, "People cache settings", true),
                super::taskbar_pin::menu_item(4),
            ]
            .into_iter()
            .map(|(id, text, enabled)| (id, String::from(text), enabled))
            .collect(),
            at,
        });
        Ok(())
    }

    pub(super) fn settings_result(&mut self, chosen: u32, at: POINT) -> Result<(), Error> {
        if chosen == 2 {
            return chrome::quit(self.parent).map_err(Error::from);
        }
        if chosen == 4 {
            return match super::taskbar_pin::request(self.parent) {
                Ok(()) => Ok(()),
                Err(text) => self.say(text),
            };
        }
        if chosen == 3 {
            return match super::app::people_cache_menu(self.parent, at) {
                Ok(true) => {
                    let ttl = super::app::people_cache_ttl().map_err(|()| Error::Settings)?;
                    if let Some(live) = &mut self.live {
                        live.cache_ttl = ttl;
                    }
                    self.say("People cache setting saved")
                }
                Ok(false) => Ok(()),
                Err(()) => self.say("Couldn't read or save the people cache setting"),
            };
        }
        if chosen != 1 {
            return Ok(());
        }
        let opened =
            AllowedUrl::outlook_people().is_some_and(|url| link::open(self.parent, &url).is_ok());
        if opened {
            Ok(())
        } else {
            self.say("Couldn't open the link")
        }
    }
}
