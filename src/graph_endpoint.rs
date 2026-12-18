use super::{BATCH_PATH, SCHEDULE_PATH, SEARCH_PATH};

/// Privacy-safe request families for sharing throttling deadlines between apps.
/// Unknown requests use the global scope rather than an unbounded path key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Endpoint {
    Global,
    Account,
    Drive,
    People,
    OwnPhoto,
    UserPhoto,
    CalendarView,
    CalendarDelta,
    Search,
    Presence,
    Schedule,
    Batch,
}

impl Endpoint {
    pub const COUNT: usize = 12;

    #[must_use]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Global),
            1 => Some(Self::Account),
            2 => Some(Self::Drive),
            3 => Some(Self::People),
            4 => Some(Self::OwnPhoto),
            5 => Some(Self::UserPhoto),
            6 => Some(Self::CalendarView),
            7 => Some(Self::CalendarDelta),
            8 => Some(Self::Search),
            9 => Some(Self::Presence),
            10 => Some(Self::Schedule),
            11 => Some(Self::Batch),
            _ => None,
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// Groups variants of the same request without retaining query text or IDs.
#[must_use]
pub fn endpoint(path: &str, post: bool) -> Endpoint {
    let path = path.split('?').next().unwrap_or(path);
    if post {
        return match path {
            SEARCH_PATH => Endpoint::Search,
            SCHEDULE_PATH => Endpoint::Schedule,
            BATCH_PATH => Endpoint::Batch,
            crate::presence::GRAPH_PATH => Endpoint::Presence,
            _ => Endpoint::Global,
        };
    }
    match path {
        "/v1.0/me" => Endpoint::Account,
        "/v1.0/me/drive" => Endpoint::Drive,
        "/v1.0/me/people" => Endpoint::People,
        "/v1.0/me/photos/48x48/$value" => Endpoint::OwnPhoto,
        "/v1.0/me/calendarView" => Endpoint::CalendarView,
        "/v1.0/me/calendarView/delta" => Endpoint::CalendarDelta,
        _ => {
            let Some(user) = path.strip_prefix("/v1.0/users/") else {
                return Endpoint::Global;
            };
            if crate::photos::object_id(user) {
                Endpoint::Account
            } else if user
                .strip_suffix("/photos/48x48/$value")
                .is_some_and(crate::photos::object_id)
            {
                Endpoint::UserPhoto
            } else if user
                .strip_suffix("/presence")
                .is_some_and(crate::photos::object_id)
            {
                Endpoint::Presence
            } else {
                Endpoint::Global
            }
        }
    }
}
