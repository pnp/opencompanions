use companion::geometry::Size;

#[derive(Clone, Copy, Eq, PartialEq)]
#[allow(dead_code, reason = "Each binary constructs only its own app")]
pub enum App {
    Calendar,
    Files,
    People,
    Ask,
}

pub(in super::super) const fn class_name_for(app: App, development: bool) -> *const u16 {
    match (app, development) {
        (App::Calendar, false) => windows_sys::w!("OpenCompanionCalendarWindowV2"),
        (App::Files, false) => windows_sys::w!("OpenCompanionFilesWindowV2"),
        (App::People, false) => windows_sys::w!("OpenCompanionPeopleWindowV2"),
        (App::Ask, false) => windows_sys::w!("OpenCompanionAskWindowV2"),
        (App::Calendar, true) => windows_sys::w!("OpenCompanionCalendarDevWindowV2"),
        (App::Files, true) => windows_sys::w!("OpenCompanionFilesDevWindowV2"),
        (App::People, true) => windows_sys::w!("OpenCompanionPeopleDevWindowV2"),
        (App::Ask, true) => windows_sys::w!("OpenCompanionAskDevWindowV2"),
    }
}

impl App {
    pub(super) fn size(self) -> Size {
        match self {
            Self::Calendar | Self::People => Size {
                width: 450,
                height: 724,
            },
            Self::Files => Size {
                width: 550,
                height: 725,
            },
            Self::Ask => Size {
                width: 720,
                height: 480,
            },
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Calendar => "Calendar",
            Self::Files => "Files",
            Self::People => "People",
            Self::Ask => "Ask",
        }
    }

    pub(super) const fn window_title(self) -> *const u16 {
        if cfg!(feature = "native-preview") && matches!(self, Self::Files) {
            return windows_sys::w!("OpenCompanion Files (Preview)");
        }
        match self {
            Self::Calendar => windows_sys::w!("OpenCompanion Calendar"),
            Self::Files => windows_sys::w!("OpenCompanion Files"),
            Self::People => windows_sys::w!("OpenCompanion People"),
            Self::Ask => windows_sys::w!("OpenCompanion Ask"),
        }
    }
}
