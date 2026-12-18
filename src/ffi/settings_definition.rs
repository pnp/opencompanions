//! App-specific composition of the shared native settings controls.

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "Each app composes only its own native controls")]
pub(super) enum Component {
    Text,
    Toggle,
    Pin,
    Radio,
    RadioNext,
    Link,
    Action,
    Maintenance,
    Quit,
}

impl Component {
    pub(super) const fn choice(self) -> bool {
        matches!(
            self,
            Self::Toggle | Self::Pin | Self::Radio | Self::RadioNext
        )
    }

    pub(super) const fn body(self) -> bool {
        self.choice() || matches!(self, Self::Action)
    }

    pub(super) const fn width_group(self) -> Option<usize> {
        match self {
            Self::Action | Self::Maintenance => Some(0),
            _ => None,
        }
    }
}

pub(super) struct Row {
    pub command: u32,
    pub component: Component,
    pub section: bool,
    pub notice: Option<&'static str>,
}

impl Row {
    const fn new(command: u32, component: Component, section: bool) -> Self {
        Self {
            command,
            component,
            section,
            notice: None,
        }
    }
}

pub(in super::super) struct Definition {
    pub(super) title: &'static str,
    pub(super) rows: &'static [Row],
}

#[cfg(any(feature = "files", test))]
pub(in super::super) const FILES: Definition = Definition {
    title: "Files settings",
    rows: &[
        Row {
            // Keep a native text boundary when release literals share storage.
            notice: Some(
                "Work IQ Ask may not be available in your tenant. Submitted questions may incur charges using Copilot Credits. Enabling this setting does not verify access.\0",
            ),
            ..Row::new(6, Component::Toggle, false)
        },
        Row::new(7, Component::Link, false),
        Row::new(1, Component::Radio, true),
        Row::new(2, Component::RadioNext, false),
        Row::new(5, Component::Pin, true),
        Row::new(4, Component::Maintenance, true),
        Row::new(8, Component::Maintenance, false),
        Row::new(3, Component::Quit, true),
    ],
};

#[cfg(any(feature = "calendar", test))]
pub(in super::super) const CALENDAR: Definition = Definition {
    title: "Calendar settings",
    rows: &[
        Row::new(1, Component::Action, false),
        Row::new(6, Component::Action, false),
        Row::new(2, Component::Action, false),
        Row::new(5, Component::Pin, true),
        Row::new(4, Component::Maintenance, true),
        Row::new(3, Component::Quit, true),
    ],
};

#[cfg(any(feature = "people", test))]
pub(in super::super) const PEOPLE: Definition = Definition {
    title: "People settings",
    rows: &[
        Row::new(1, Component::Action, false),
        Row::new(4, Component::Pin, true),
        Row::new(3, Component::Maintenance, true),
        Row::new(2, Component::Quit, true),
    ],
};
