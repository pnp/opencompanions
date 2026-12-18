//! Native profile sections; all details belong to this window's memory.

#[path = "persona_organization.rs"]
mod organization;

use alloc::string::String;
use alloc::vec::Vec;

use companion::files::{self, Verb};
use companion::list::{Leading, Row};
use companion::organization::{Boundary, Command, Entry, Role};
use companion::people::Person;
use companion::persona::{self, Load, Section};
use companion::url::AllowedUrl;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetDoubleClickTime, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXDOUBLECLK, SM_CYDOUBLECLK,
};

use super::chrome::{Child, place, set_text};
use super::list_ui::{ListUi, Notice, Photos, Style};
use super::palette::{Palette, palette};
use super::people_app::Error;
use super::search::Locale;
use super::window::Theme;
use crate::com::{Align, Canvas, Rect, TextStyle};

pub(super) const TAB_ID: usize = 580;
pub(super) const RETRY_ID: usize = 585;
pub(super) const TEXT_ID: usize = 586;
pub(super) const LIST_ID: usize = 588;
pub(super) const HOME_ID: usize = 589;
pub(super) const PROFILE_ID: usize = 590;
pub(super) const TEAM_ID: usize = 591;

pub(super) enum Action {
    Person(Person),
    Open(AllowedUrl),
    Copy(String),
    Organization(Command),
    Unavailable,
}

pub(super) struct View {
    pub state: persona::State,
    pub current: Option<Person>,
    pub home_pending: Option<u32>,
    tabs: Vec<Child>,
    retry: Child,
    text: Child,
    organization_buttons: [Child; 3],
    organization_roles: Vec<Option<(Role, u8)>>,
    last_click: Option<(u64, usize, i32, i32)>,
    pub list: ListUi,
    area: Rect,
    shown: bool,
    confirmed: bool,
    grid: bool,
}

fn command_id(command: &Command) -> String {
    match command {
        Command::Managers => String::from("org:managers"),
        Command::ToggleManagers => String::from("org:ancestors"),
        Command::Peers => String::from("org:peers"),
        Command::Reports => String::from("org:reports"),
        Command::Team(id) | Command::TeamPage(id) => companion::text::concat(&["org:team:", id]),
    }
}

fn ancestor_row(hidden: usize, expanded: bool, pending: bool) -> Row {
    let mut count = String::new();
    companion::text::push_decimal(&mut count, hidden, 1);
    Row::new(
        command_id(&Command::ToggleManagers),
        Leading::Avatar {
            initials: Some(if expanded {
                String::from("-")
            } else {
                companion::text::concat(&["+", &count])
            }),
            color: 0,
        },
        &if expanded {
            String::from("Show fewer managers")
        } else {
            companion::text::concat(&["Show ", &count, " more"])
        },
        "Higher managers already loaded",
        !pending,
    )
}

impl View {
    pub fn new(parent: HWND, dpi: u32) -> Result<Self, Error> {
        let mut tabs = Vec::with_capacity(Section::ALL.len());
        for (index, section) in Section::ALL.iter().enumerate() {
            tabs.push(Child::button(parent, section.label(), 0, TAB_ID + index)?);
        }
        Ok(Self {
            state: persona::State::default(),
            current: None,
            home_pending: None,
            tabs,
            retry: Child::button(parent, "Retry loading profile details", 0, RETRY_ID)?,
            text: Child::label(parent, "", TEXT_ID, 0)?,
            organization_buttons: [
                Child::button(parent, "My organization", 0, HOME_ID)?,
                Child::button(parent, "View profile", 0, PROFILE_ID)?,
                Child::button(parent, "Expand team", 0, TEAM_ID)?,
            ],
            organization_roles: Vec::new(),
            last_click: None,
            list: ListUi::new(
                parent,
                Style::Picker,
                [0; 4],
                dpi,
                LIST_ID,
                "Profile details",
            )?,
            area: [0; 4],
            shown: false,
            confirmed: false,
            grid: false,
        })
    }

    fn fields(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let contact = match &self.state.contact {
            Load::Ready(contact) => Some(contact),
            _ => None,
        };
        contact.into_iter().flat_map(persona::Contact::fields)
    }

    fn rows(&mut self, locale: &Locale) -> Vec<Row> {
        self.last_click = None;
        self.organization_roles.clear();
        match self.state.section {
            Section::Overview => self
                .fields()
                .map(|(label, value)| {
                    Row::new(
                        String::from(label),
                        Leading::Avatar {
                            initials: None,
                            color: 0,
                        },
                        &companion::text::concat(&["Copy ", label]),
                        value,
                        true,
                    )
                })
                .collect(),
            Section::Organization => {
                let Load::Ready(organization) = &self.state.organization else {
                    return Vec::new();
                };
                let Some(current) = &self.current else {
                    return Vec::new();
                };
                let entries = organization.entries(current);
                self.organization_roles
                    .extend(entries.iter().map(|entry| match entry {
                        Entry::Person { role, depth, .. } => Some((*role, *depth)),
                        Entry::More { .. } | Entry::Ancestors { .. } => None,
                    }));
                entries
                    .into_iter()
                    .map(|entry| match entry {
                        Entry::Person {
                            person,
                            role,
                            depth,
                        } => {
                            let mut row = person.row(locale);
                            row.actionable = role != Role::Focus;
                            row.secondary = companion::text::concat(&[
                                if depth > 1 {
                                    "Team member"
                                } else {
                                    role.label()
                                },
                                if person.title.is_empty() { "" } else { " - " },
                                &person.title,
                            ]);
                            row
                        }
                        Entry::Ancestors { hidden, expanded } => {
                            ancestor_row(hidden, expanded, organization.pending())
                        }
                        Entry::More {
                            command,
                            label,
                            cause,
                        } => Row::new(
                            command_id(&command),
                            Leading::Avatar {
                                initials: Some(String::from(if cause.is_some() {
                                    "!"
                                } else {
                                    "+"
                                })),
                                color: 0,
                            },
                            if cause == Some(companion::graph::Cause::TooLarge) {
                                "Organization display limit"
                            } else {
                                label
                            },
                            if cause == Some(companion::graph::Cause::TooLarge) {
                                label
                            } else {
                                cause.map_or("Load the next page", persona::failure)
                            },
                            !organization.pending()
                                && cause != Some(companion::graph::Cause::TooLarge),
                        ),
                    })
                    .collect()
            }
            Section::Files => match &self.state.files {
                Load::Ready(feed) => feed
                    .files
                    .iter()
                    .map(|file| files::feed_row(file, Verb::Modified, None, None))
                    .collect(),
                _ => Vec::new(),
            },
        }
    }

    fn progress<T>(load: &Load<T>) -> Option<&'static str> {
        match load {
            Load::Idle => Some("Open this section to load details"),
            Load::Loading => Some("Loading details..."),
            Load::Failed(cause) => Some(persona::failure(*cause)),
            Load::Ready(_) => None,
        }
    }

    fn information(&self) -> String {
        if !self.confirmed {
            return String::from("Details are available once your account is confirmed");
        }
        let progress = match self.state.section {
            Section::Overview => Self::progress(&self.state.contact),
            Section::Organization => Self::progress(&self.state.organization),
            Section::Files => Self::progress(&self.state.files),
        };
        if let Some(progress) = progress {
            return String::from(progress);
        }
        match self.state.section {
            Section::Overview => {
                if self.fields().next().is_none() {
                    String::from("No contact information is available")
                } else {
                    String::from("Contact information")
                }
            }
            Section::Organization => {
                let Load::Ready(value) = &self.state.organization else {
                    return String::new();
                };
                let mut text = String::new();
                match &value.manager {
                    Ok(None) => text.push_str("No manager listed. "),
                    Err(cause) => text.push_str(&companion::text::concat(&[
                        "Manager: ",
                        persona::failure(*cause),
                        " ",
                    ])),
                    Ok(Some(_)) => {}
                }
                match &value.reports {
                    Ok(members) if members.people.is_empty() => {
                        text.push_str("No direct reports listed. ");
                    }
                    Ok(members) if members.more => {
                        text.push_str("More direct reports available. ");
                    }
                    Err(cause) => text.push_str(&companion::text::concat(&[
                        "Direct reports: ",
                        persona::failure(*cause),
                    ])),
                    _ => {}
                }
                let boundary = match value.explorer.boundary {
                    Boundary::More => "Loading management chain. ",
                    Boundary::Root => "Top of management chain reached. ",
                    Boundary::Limit => "Higher managers not loaded: display limit. ",
                    Boundary::Cycle => "Management chain stopped: cycle detected. ",
                    Boundary::Failed(cause) => {
                        text.push_str("Higher managers: ");
                        text.push_str(persona::failure(cause));
                        " "
                    }
                    Boundary::Unloaded => "",
                };
                text.push_str(boundary);
                if value.pending() {
                    text.push_str("Loading organization details...");
                } else if text.is_empty() {
                    text.push_str("Management chain, peers and direct reports");
                }
                text
            }
            Section::Files => match &self.state.files {
                Load::Ready(feed) if feed.files.is_empty() => {
                    String::from("No related files found")
                }
                _ => String::from("Files created or edited by this person"),
            },
        }
    }

    pub fn sync(&mut self, locale: &Locale, confirmed: bool) -> Result<(), Error> {
        self.confirmed = confirmed;
        for (section, child) in Section::ALL.iter().zip(&self.tabs) {
            set_text(
                child.0,
                &companion::text::concat(&[
                    section.label(),
                    if *section == self.state.section {
                        ", selected"
                    } else {
                        ""
                    },
                ]),
            )?;
        }
        self.list.set_name(self.state.section.label());
        let rows = self.rows(locale);
        self.list.set_matched(rows, Vec::new(), "", locale, false)?;
        let mut description = self.information();
        if self.state.section == Section::Overview {
            for (label, value) in self.fields() {
                description.push_str(&companion::text::concat(&[". ", label, ": ", value]));
            }
        }
        set_text(self.text.0, &description)?;
        set_text(
            self.retry.0,
            &companion::text::concat(&["Retry loading ", self.state.section.label()]),
        )?;
        self.sync_organization_buttons()?;
        Ok(())
    }

    fn team_label(&self) -> &'static str {
        match (&self.state.organization, self.list.focused()) {
            (Load::Ready(value), Some(row)) if value.expanded(&row.id) => "Collapse team",
            (Load::Ready(value), Some(row))
                if value
                    .report_depth(&row.id)
                    .is_some_and(|depth| depth >= companion::organization::MAX_DEPTH) =>
            {
                "Depth limit"
            }
            _ => "Expand team",
        }
    }

    pub fn team_command(&self) -> Option<Command> {
        let Load::Ready(value) = &self.state.organization else {
            return None;
        };
        let row = self.list.focused()?;
        value
            .report_depth(&row.id)
            .filter(|depth| *depth < companion::organization::MAX_DEPTH)
            .map(|_| Command::Team(row.id.clone()))
    }

    pub fn sync_organization_buttons(&self) -> Result<(), Error> {
        set_text(self.organization_buttons[2].0, self.team_label())?;
        for (button, enabled) in self
            .organization_buttons
            .iter()
            .zip(self.organization_button_states())
        {
            // SAFETY: These child buttons are owned by this UI thread.
            unsafe { EnableWindow(button.0, i32::from(enabled)) };
        }
        Ok(())
    }

    fn organization_button_states(&self) -> [bool; 3] {
        let loading = matches!(&self.state.organization, Load::Ready(value) if value.pending());
        [
            self.confirmed && self.home_pending != Some(self.state.generation),
            self.confirmed,
            self.confirmed && !loading && self.team_command().is_some(),
        ]
    }

    fn organization_button_rect(&self, index: usize) -> Rect {
        let [left, top, right, _] = self.panel();
        let width = (right - left - 24).max(0);
        let weights = [0, 1, 3, 5];
        [
            left + 12 + width * weights[index] / 5,
            top + 60,
            left + 8 + width * weights[index + 1] / 5,
            top + 90,
        ]
    }

    fn list_top(&self) -> i32 {
        self.panel()[1]
            + if self.state.section == Section::Organization {
                98
            } else {
                68
            }
    }

    fn tab_rect(&self, index: usize) -> Rect {
        let weights = [85, 112, 60];
        let total: i32 = weights.iter().sum();
        let before: i32 = weights[..index].iter().sum();
        let width = (self.area[2] - self.area[0]).max(0);
        let left = self.area[0] + width * before / total;
        let right = self.area[0] + width * (before + weights[index]) / total;
        [left, self.area[1], right, self.area[1] + 36]
    }

    fn panel(&self) -> Rect {
        [self.area[0], self.area[1] + 44, self.area[2], self.area[3]]
    }

    pub fn position(&mut self, area: Rect, dpi: u32, shown: bool) -> Result<(), Error> {
        self.area = area;
        self.shown = shown;
        for (index, child) in self.tabs.iter().enumerate() {
            let [left, top, right, bottom] = self.tab_rect(index);
            place(child.0, dpi, left, top, right, bottom, shown)?;
        }
        let [left, top, right, bottom] = self.panel();
        for (index, button) in self.organization_buttons.iter().enumerate() {
            let [x1, y1, x2, y2] = self.organization_button_rect(index);
            place(
                button.0,
                dpi,
                x1,
                y1,
                x2,
                y2,
                shown && self.state.section == Section::Organization,
            )?;
        }
        let fields = i32::try_from(self.fields().count().div_ceil(2)).map_err(|_| Error::Window)?;
        self.grid = self.state.section == Section::Overview
            && right - left >= 360
            && bottom - top >= 76 + fields * 52;
        let retry = shown && self.confirmed && self.state.failed();
        place(
            self.retry.0,
            dpi,
            right - 64,
            top + 8,
            right - 8,
            top + 36,
            retry,
        )?;
        place(
            self.text.0,
            dpi,
            left + 12,
            top + 10,
            right - if retry { 76 } else { 12 },
            if self.grid { bottom - 12 } else { top + 60 },
            shown,
        )?;
        let inset = if self.state.section == Section::Organization {
            24
        } else {
            1
        };
        self.list
            .layout([left + inset, self.list_top(), right - 1, bottom - 1], dpi)?;
        self.list
            .set_shown(shown && !self.grid && bottom > self.list_top())?;
        Ok(())
    }

    pub fn mouse_notice(&self, notice: Notice) -> Notice {
        match notice {
            Notice::Activate(position)
                if self.state.section == Section::Organization
                    && self
                        .organization_roles
                        .get(position)
                        .is_some_and(Option::is_some) =>
            {
                Notice::Changed
            }
            _ => notice,
        }
    }

    pub fn click_at(&mut self, x: i32, y: i32) -> Notice {
        let notice = self.list.click_at(x, y);
        let selection = self.mouse_notice(notice);
        let Notice::Activate(position) = notice else {
            self.last_click = None;
            return selection;
        };
        if selection != Notice::Changed {
            self.last_click = None;
            return selection;
        }
        // The parent canvas receives two releases, not native double-click notifications.
        // SAFETY: These APIs read the monotonic clock and system click settings.
        let (now, interval, width, height) = unsafe {
            (
                GetTickCount64(),
                GetDoubleClickTime(),
                GetSystemMetrics(SM_CXDOUBLECLK),
                GetSystemMetrics(SM_CYDOUBLECLK),
            )
        };
        let double = self.last_click.take().is_some_and(|(tick, row, px, py)| {
            row == position
                && now.saturating_sub(tick) <= u64::from(interval)
                && (i64::from(x) - i64::from(px)).abs() <= i64::from(width) / 2
                && (i64::from(y) - i64::from(py)).abs() <= i64::from(height) / 2
        });
        if double {
            notice
        } else {
            self.last_click = Some((now, position, x, y));
            selection
        }
    }

    pub fn focus_tab(&self) {
        let index = Section::ALL
            .iter()
            .position(|section| *section == self.state.section)
            .unwrap_or(0);
        // SAFETY: These are this thread's live child controls.
        unsafe { SetFocus(self.tabs[index].0) };
    }

    pub fn action(&self, position: usize) -> Action {
        match self.state.section {
            Section::Overview => self
                .fields()
                .nth(position)
                .map_or(Action::Unavailable, |(_, value)| {
                    Action::Copy(String::from(value))
                }),
            Section::Organization => {
                let Load::Ready(value) = &self.state.organization else {
                    return Action::Unavailable;
                };
                let Some(current) = &self.current else {
                    return Action::Unavailable;
                };
                value.entries(current).into_iter().nth(position).map_or(
                    Action::Unavailable,
                    |entry| match entry {
                        Entry::Person { person, role, .. } if role != Role::Focus => {
                            Action::Person(person.clone())
                        }
                        Entry::More { command, .. } => Action::Organization(command),
                        Entry::Ancestors { .. } => Action::Organization(Command::ToggleManagers),
                        Entry::Person { .. } => Action::Unavailable,
                    },
                )
            }
            Section::Files => match &self.state.files {
                Load::Ready(feed) => feed
                    .files
                    .get(position)
                    .and_then(|file| file.link.as_ref())
                    .map_or(Action::Unavailable, |link| Action::Open(link.clone())),
                _ => Action::Unavailable,
            },
        }
    }

    fn paint_organization_buttons(
        &self,
        canvas: &mut Canvas<'_>,
        colors: &Palette,
        hover: HWND,
        focus: HWND,
    ) {
        let states = self.organization_button_states();
        for (index, (button, label)) in self
            .organization_buttons
            .iter()
            .zip(["Home", "View profile", self.team_label()])
            .enumerate()
        {
            let rect = self.organization_button_rect(index);
            if hover == button.0 {
                canvas.fill(rect, 4.0, &colors.card_hover);
            }
            canvas.text(
                label,
                rect,
                TextStyle::Caption,
                Align::Center,
                if states[index] {
                    &colors.accent
                } else {
                    &colors.text3
                },
            );
            if focus == button.0 {
                canvas.stroke(rect, 4.0, 1.0, &colors.accent);
            }
        }
    }

    pub fn paint(
        &self,
        canvas: &mut Canvas<'_>,
        theme: Theme,
        photos: &Photos,
        hover: HWND,
        focus: HWND,
    ) {
        if !self.shown {
            return;
        }
        let colors = palette(theme);
        for (index, section) in Section::ALL.iter().enumerate() {
            let rect = self.tab_rect(index);
            if hover == self.tabs[index].0 {
                canvas.fill(rect, 4.0, &colors.card_hover);
            }
            canvas.text(
                section.label(),
                rect,
                TextStyle::Caption,
                Align::Center,
                if *section == self.state.section {
                    &colors.accent
                } else {
                    &colors.text2
                },
            );
            if *section == self.state.section {
                canvas.fill(
                    [rect[0] + 8, rect[3] - 3, rect[2] - 8, rect[3]],
                    1.0,
                    &colors.accent,
                );
            }
            if focus == self.tabs[index].0 {
                canvas.stroke(rect, 4.0, 1.0, &colors.accent);
            }
        }
        let [left, top, right, bottom] = self.panel();
        if bottom <= top {
            return;
        }
        canvas.fill(self.panel(), 6.0, &colors.card);
        canvas.stroke(self.panel(), 6.0, 1.0, &colors.border);
        canvas.text(
            &self.information(),
            [
                left + 12,
                top + 10,
                right - if self.state.failed() { 76 } else { 12 },
                (top + 60).min(bottom),
            ],
            TextStyle::Caption,
            Align::Leading,
            &colors.text2,
        );
        if self.confirmed && self.state.failed() {
            let rect = [right - 64, top + 8, right - 8, top + 36];
            canvas.text(
                "Retry",
                rect,
                TextStyle::Caption,
                Align::Center,
                &colors.accent,
            );
            if focus == self.retry.0 {
                canvas.stroke(rect, 4.0, 1.0, &colors.accent);
            }
        }
        if self.state.section == Section::Organization {
            self.paint_organization_buttons(canvas, &colors, hover, focus);
        }
        if self.grid {
            let width = (right - left - 24) / 2;
            for (index, (label, value)) in self.fields().enumerate() {
                let x = left + 12 + i32::try_from(index % 2).unwrap_or(0) * width;
                let y = top + 68 + i32::try_from(index / 2).unwrap_or(0) * 52;
                canvas.text(
                    label,
                    [x, y, x + width - 12, y + 16],
                    TextStyle::Caption,
                    Align::Leading,
                    &colors.text3,
                );
                canvas.text(
                    value,
                    [x, y + 18, x + width - 12, y + 40],
                    TextStyle::Body,
                    Align::Leading,
                    &colors.text,
                );
            }
        } else {
            if self.state.section == Section::Organization {
                if let Some(current) = &self.current {
                    organization::paint(
                        canvas,
                        &colors,
                        self.list.list(),
                        [left + 24, self.list_top(), right - 1, bottom - 1],
                        &current.id,
                        &self.organization_roles,
                    );
                }
            }
            self.list.paint(canvas, theme, photos);
        }
    }
}
