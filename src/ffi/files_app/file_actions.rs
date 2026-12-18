#[cfg(feature = "broker-auth")]
use super::token;
use super::{
    ActionKind, DETAIL_ACTIONS, Error, File, FilesUi, GetCursorPos, GetWindowRect, Notice, Open,
    POINT, Popup, PopupKind, RECT, SHARE_FAILED, SHARE_MESSAGE, SetFocus, String, ToString, chrome,
    crumbs, files, link, redraw_all, save_open_in_desktop, set_text, share, worker,
};

impl FilesUi {
    /// The stored or server file with this stable ID: a local-tier row's
    /// record is a stored file, a server-tier row's is Graph's (AGENTS.md
    /// 5.8: a server row shows while a hidden stored file has its ID). One
    /// copy of the search for every caller.
    #[inline(never)]
    fn file(&self, id: &str, server: bool) -> Option<&File> {
        let files = if server {
            &self.live.as_ref()?.server
        } else {
            &self.files
        };
        files.iter().find(|file| file.id == id)
    }

    fn focused_file(&self) -> Option<&File> {
        self.file_at(self.focused_position()?)
    }

    pub(super) fn file_at(&self, position: usize) -> Option<&File> {
        if self.smart_route() {
            return None;
        }
        let list = self.feed.list();
        self.file(&list.row(position)?.id, list.from_server(position))
    }

    /// Opens a row, but only for the list generation it was shown in.
    pub(super) fn activate(&mut self, position: usize, generation: u32) -> Result<(), Error> {
        if generation != self.query.generation {
            return Ok(());
        }
        if self.smart_route() {
            return self.smart_activate(position, self.desktop);
        }
        // Stored rows behind a sign-in, access or failure state may belong to
        // an earlier session: their links are shown but not followed (R01),
        // nor before this session confirmed the account.
        if !self.state.actions_allowed() || !self.confirmed() {
            return self.say(self.state.recovery().unwrap_or("Link unavailable"));
        }
        let opened = match self.file_at(position).map(|file| file.open(self.desktop)) {
            Some(Some(Open::Browser(url))) => link::open(self.parent, &url).is_ok(),
            Some(Some(Open::Desktop(uri))) => link::open_office(self.parent, &uri).is_ok(),
            _ => return self.say(companion::list::unavailable()),
        };
        if opened {
            Ok(())
        } else {
            self.say("Couldn't open the file")
        }
    }

    pub(super) fn say(&mut self, text: &str) -> Result<(), Error> {
        if self.smart_route() {
            self.smart.message = Some(text.to_string());
        } else {
            self.notice = Some(text.to_string());
        }
        self.show_status()?;
        Ok(redraw_all(self.parent, false)?)
    }

    pub(super) fn focused_position(&self) -> Option<usize> {
        match self.feed.list().focus() {
            companion::list::Focus::Row(position) => Some(position),
            companion::list::Focus::Search => None,
        }
    }

    /// The file the actions apply to: the details view's file, else the
    /// focused feed row's.
    pub(super) fn target(&self) -> Option<&File> {
        match &self.details {
            Some((id, server)) => self.file(id, *server),
            None => self.focused_file(),
        }
    }

    /// Whether an action applies to the target: the details view's file,
    /// else the focused row.
    pub(super) fn action_available(&self, action: ActionKind) -> bool {
        if self.smart_route() {
            return self.smart_action_available(action);
        }
        if !self.state.actions_allowed() || !self.confirmed() {
            return false;
        }
        let file = self.target();
        match action {
            ActionKind::Open | ActionKind::Web | ActionKind::Copy => {
                file.is_some_and(|file| file.link.is_some())
            }
            ActionKind::Desktop => file
                .and_then(|file| file.open(true))
                .is_some_and(|open| matches!(open, Open::Desktop(_))),
            ActionKind::Location => file.and_then(File::folder_url).is_some(),
            ActionKind::Share => {
                file.is_some_and(companion::share::shareable) && self.onedrive_account().is_some()
            }
        }
    }

    /// The `OneDrive` account that matches the verified tenant, read once
    /// per account generation. Builds without a verified broker identity
    /// (fixtures and tester tokens) never offer Share.
    pub(super) fn onedrive_account(&self) -> Option<&str> {
        if let Some(account) = self.onedrive.get() {
            return account.as_deref();
        }
        // Cached feeds can show before sign-in ends; decide only once the
        // verified identity exists, so an early check does not hide Share.
        #[cfg(feature = "broker-auth")]
        {
            let (_, tenant) = token::broker_identity()?;
            self.onedrive
                .get_or_init(|| share::account(&tenant))
                .as_deref()
        }
        #[cfg(not(feature = "broker-auth"))]
        {
            None
        }
    }

    /// Asks `OneDrive` to open its Share dialog for the target on a worker
    /// thread. The result comes back as `SHARE_MESSAGE`.
    fn share(&mut self) -> Result<(), Error> {
        // Check the unique account match again just before the request, so
        // a stale snapshot never names a removed or changed account.
        let cached = self.onedrive_account().map(String::from);
        self.onedrive = core::cell::OnceCell::new();
        let account = self
            .onedrive_account()
            .filter(|now| cached.as_deref() == Some(*now));
        let request = self
            .target()
            .zip(account)
            .and_then(|(file, account)| companion::share::request(file, account));
        self.position()?;
        let Some(request) = request else {
            return self.say(SHARE_FAILED);
        };
        if worker::start(
            self.parent,
            SHARE_MESSAGE,
            self.account as usize,
            move || share::open(&request),
        ) {
            Ok(())
        } else {
            self.say(SHARE_FAILED)
        }
    }

    pub(super) fn act(&mut self, action: ActionKind) -> Result<(), Error> {
        if self.smart_route() {
            return self.smart_act(action);
        }
        if !self.action_available(action) {
            return Ok(());
        }
        match action {
            ActionKind::Open | ActionKind::Web | ActionKind::Desktop => {
                let desktop = match action {
                    ActionKind::Web => false,
                    ActionKind::Desktop => true,
                    _ => self.desktop,
                };
                let opened = match self.target().and_then(|file| file.open(desktop)) {
                    Some(Open::Browser(url)) => link::open(self.parent, &url).is_ok(),
                    Some(Open::Desktop(uri)) => link::open_office(self.parent, &uri).is_ok(),
                    None => return self.say(companion::list::unavailable()),
                };
                if opened {
                    Ok(())
                } else {
                    self.say("Couldn't open the file")
                }
            }
            ActionKind::Location => {
                let url = self.target().and_then(File::folder_url);
                match url.map(|url| link::open(self.parent, &url)) {
                    Some(Ok(())) => Ok(()),
                    _ => self.say("Couldn't open the location"),
                }
            }
            ActionKind::Copy => {
                let url = self.target().and_then(|file| file.link.clone());
                // Announce success only after the clipboard took the text,
                // with who the link works for (AGENTS.md 5.9 (14)).
                match url.map(|url| link::copy(self.parent, &url)) {
                    Some(Ok(())) => {
                        self.say("Link copied. It works for people who already have access")
                    }
                    _ => self.say("Couldn't copy the link"),
                }
            }
            ActionKind::Share => self.share(),
        }
    }

    /// Names the details view's controls for its file: the destination
    /// and, for Copy link, who the link works for (AGENTS.md 5.9 (14)).
    pub(super) fn name_actions(&self) -> Result<(), Error> {
        let name = self
            .target()
            .map(|file| companion::text::neutralize(files::display_name(&file.name)))
            .unwrap_or_default();
        set_text(self.title.0, &companion::text::concat(&["Open ", &name]))?;
        // What the details view draws as text, for screen readers: the
        // breadcrumb, the row's activity line and the preview note.
        let mut text = String::new();
        if let Some(file) = self.target() {
            text = crumbs(file);
            if let Some(row) = self.feed.list().visible().find(|row| row.id == file.id) {
                text.push_str(". ");
                text.push_str(&row.secondary);
            }
            text.push_str(". ");
            if file.link.is_none() {
                text.push_str(companion::list::unavailable());
                text.push(' ');
            }
            text.push_str("Preview isn't available here");
            if let Some(label) = &file.sensitivity {
                text.push_str(". ");
                text.push_str(&label.accessible_name());
            }
        }
        set_text(self.details_text.0, &text)?;
        for (action, control) in DETAIL_ACTIONS.iter().zip(&self.actions) {
            let text = match action {
                ActionKind::Copy => companion::text::concat(&["Copy link to ", &name]),
                ActionKind::Open | ActionKind::Web => {
                    companion::text::concat(&["Open ", &name, " in the browser"])
                }
                ActionKind::Location => {
                    companion::text::concat(&["Open the folder of ", &name, " in the browser"])
                }
                ActionKind::Desktop => {
                    companion::text::concat(&["Open ", &name, " in the desktop app"])
                }
                ActionKind::Share => companion::text::concat(&["Share ", &name]),
            };
            set_text(control.0, &text)?;
        }
        Ok(())
    }

    pub(super) fn notice_from(&mut self, notice: Notice) -> Result<(), Error> {
        match notice {
            Notice::None => Ok(()),
            Notice::Changed => {
                if !self.searching {
                    self.notice = None;
                }
                if self
                    .focused_position()
                    .is_some_and(|position| Some(position) == self.feed.list().len().checked_sub(1))
                {
                    self.load_more()?;
                }
                Ok(redraw_all(self.parent, false)?)
            }
            Notice::Activate(position) => {
                let generation = self.query.generation;
                self.activate(position, generation)
            }
            Notice::ToSearch => {
                // SAFETY: The search control is live on this thread.
                unsafe { SetFocus(self.search.0) };
                Ok(redraw_all(self.parent, false)?)
            }
            Notice::Quick(_, action) => {
                if action == 0 {
                    self.act(ActionKind::Copy)
                } else {
                    let mut cursor = POINT { x: 0, y: 0 };
                    // SAFETY: GetCursorPos writes the cursor position.
                    unsafe { GetCursorPos(&raw mut cursor) };
                    self.menu(cursor);
                    Ok(())
                }
            }
        }
    }

    /// The Graph row's keyboard/right-click context menu: File details,
    /// Open in web, Open location, Open in desktop app, Share and Copy
    /// link. Unavailable entries are shown disabled, not hidden, so the
    /// menu's shape stays predictable. Share is the exception: it shows
    /// only with a matching `OneDrive` account (issue #5). Preview is a gap.
    pub(super) fn menu(&mut self, at: POINT) {
        if self.smart_route() {
            self.smart_menu(at);
            return;
        }
        self.menu_target = self.focused_position().and_then(|position| {
            self.file_at(position).map(|file| {
                (
                    file.id.clone(),
                    self.feed.list().from_server(position),
                    self.query.generation,
                    self.account,
                )
            })
        });
        let available = |action| self.action_available(action);
        let share = available(ActionKind::Share);
        self.popup = Some(Popup {
            kind: PopupKind::Row,
            items: [
                (5, "File details", self.focused_file().is_some()),
                (1, "Open in web", available(ActionKind::Web)),
                (3, "Open location", available(ActionKind::Location)),
                (2, "Open in desktop app", available(ActionKind::Desktop)),
                (6, "Share", share),
                (4, "Copy link", available(ActionKind::Copy)),
            ]
            .into_iter()
            .filter(|(id, _, enabled)| *id != 6 || *enabled)
            .map(|(id, text, enabled)| (id, String::from(text), enabled))
            .collect(),
            at,
        });
    }

    pub(super) fn menu_result(&mut self, chosen: u32) -> Result<(), Error> {
        if self.smart_route() {
            return self.smart_menu_result(chosen);
        }
        let target = self.menu_target.take();
        let current = self.focused_position().and_then(|position| {
            self.file_at(position).map(|file| {
                (
                    file.id.as_str(),
                    self.feed.list().from_server(position),
                    self.query.generation,
                    self.account,
                )
            })
        });
        if target
            .as_ref()
            .map(|(id, server, generation, account)| (id.as_str(), *server, *generation, *account))
            != current
        {
            return Ok(());
        }
        match chosen {
            1 => self.act(ActionKind::Web),
            2 => self.act(ActionKind::Desktop),
            3 => self.act(ActionKind::Location),
            4 => self.act(ActionKind::Copy),
            5 => self.open_details(),
            6 => self.act(ActionKind::Share),
            _ => Ok(()),
        }
    }

    /// Shows the focused file's details (a drill-in; Back or Esc return).
    pub(in super::super) fn open_details(&mut self) -> Result<(), Error> {
        if self.smart_route() {
            return self.say("Work IQ results contain only a source title, link and AI relevance");
        }
        let Some(position) = self.focused_position() else {
            return Ok(());
        };
        let Some(id) = self.file_at(position).map(|file| file.id.clone()) else {
            return Ok(());
        };
        self.details = Some((id, self.feed.list().from_server(position)));
        self.notice = None;
        self.name_actions()?;
        self.feed.set_shown(false)?;
        self.position()?;
        // SAFETY: The Back button is live on this thread.
        unsafe { SetFocus(self.back.0) };
        self.say_details()
    }

    /// Announces the details view by its file's name.
    fn say_details(&mut self) -> Result<(), Error> {
        let mut text = String::from("Details: ");
        if let Some(file) = self.target() {
            text.push_str(&companion::text::neutralize(files::display_name(
                &file.name,
            )));
        }
        self.say(&text)
    }

    /// Back from the details view to the list, focus on the same row.
    pub(in super::super) fn close_details(&mut self) -> Result<bool, Error> {
        if self.details.take().is_none() {
            return Ok(false);
        }
        self.notice = None;
        self.feed.set_shown(true)?;
        self.position()?;
        self.show_status()?;
        // SAFETY: The list view is live on this thread.
        unsafe { SetFocus(self.feed.view()) };
        redraw_all(self.parent, false)?;
        Ok(true)
    }

    /// The app menu (docs/visual-spec.md, header "…"): where Office files
    /// open. The choice is kept in the user's registry (one DWORD, no
    /// account data) and names the Open action at once.
    pub(super) fn app_menu(&mut self) {
        let mut bounds = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: GetWindowRect writes the live button's screen rectangle.
        if unsafe { GetWindowRect(self.app_menu.0, &raw mut bounds) } == 0 {
            return;
        }
        let checked = |on: bool| if on { chrome::CHECKED } else { 0 };
        self.popup = Some(Popup {
            kind: PopupKind::App(&super::super::settings::FILES),
            items: [
                (
                    1 | checked(!self.desktop),
                    "Open files in the browser",
                    true,
                ),
                (
                    2 | checked(self.desktop),
                    "Open files in the desktop app",
                    true,
                ),
                (3, "Quit Files", true),
                (4, "People cache settings", true),
                super::super::taskbar_pin::menu_item(5),
                (6 | checked(self.smart.enabled), "Enable Work IQ Ask", true),
                (7, "Learn about Work IQ", true),
                (8, "Clear Work IQ cache", true),
            ]
            .into_iter()
            .map(|(id, text, enabled)| (id, String::from(text), enabled))
            .collect(),
            at: POINT {
                x: bounds.left,
                y: bounds.bottom,
            },
        });
    }

    pub(super) fn app_menu_result(&mut self, chosen: u32, at: POINT) -> Result<(), Error> {
        if chosen == 0 {
            return Ok(());
        }
        if chosen == 3 {
            return chrome::quit(self.parent).map_err(Error::from);
        }
        if chosen == 5 {
            return match super::super::taskbar_pin::request(self.parent) {
                Ok(()) => Ok(()),
                Err(text) => self.say(text),
            };
        }
        if chosen == 6 {
            return self.toggle_smart();
        }
        if chosen == 8 {
            return self.clear_smart_cache();
        }
        if chosen == 7 {
            return match link::open_work_iq_help(self.parent) {
                Ok(()) => Ok(()),
                Err(_) => self.say("Couldn't open Work IQ documentation"),
            };
        }
        if chosen == 4 {
            return match super::super::app::people_cache_items() {
                Ok(items) => {
                    self.popup = Some(Popup {
                        kind: PopupKind::PeopleCache,
                        items,
                        at,
                    });
                    Ok(())
                }
                Err(()) => self.say("Couldn't read or save the people cache setting"),
            };
        }
        self.choose_open_in(chosen == 2)
    }

    /// Applies and keeps an app-menu choice.
    pub(in super::super) fn choose_open_in(&mut self, desktop: bool) -> Result<(), Error> {
        self.desktop = desktop;
        let saved = save_open_in_desktop(desktop);
        self.name_actions()?;
        self.say(match (desktop, saved) {
            (true, true) => "Files open in the desktop app",
            (false, true) => "Files open in the browser",
            (_, false) => "Couldn't save the setting; it applies until Files closes",
        })
    }
}
