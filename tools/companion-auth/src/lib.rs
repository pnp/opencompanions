#![no_std]

extern crate alloc;
mod notification;
#[cfg(test)]
mod proof;
#[cfg(test)]
extern crate std;

#[cfg(windows)]
pub mod windows;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum App {
    Calendar,
    Files,
    People,
    #[cfg(feature = "workiq-probe")]
    Ask,
}

impl App {
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "calendar" => Some(Self::Calendar),
            "files" => Some(Self::Files),
            "people" => Some(Self::People),
            #[cfg(feature = "workiq-probe")]
            "ask" => Some(Self::Ask),
            _ => None,
        }
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Calendar => "calendar",
            Self::Files => "files",
            Self::People => "people",
            #[cfg(feature = "workiq-probe")]
            Self::Ask => "ask",
        }
    }
}
