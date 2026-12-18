use super::{
    Agenda, Calendar, Generation, Note, Source, String, Vec, Window, cache, store_diagnostic, sync,
    time, token,
};
use companion::calendar::{self, Date};
use companion::sync::{CalendarSync, Plan};

pub(super) const fn empty() -> Calendar {
    Calendar {
        events: Vec::new(),
        first_page_only: false,
        cached_at: None,
        response_schema: true,
        categories_complete: true,
    }
}

/// Reuse only a complete store with no pending repair.
pub(super) fn recent(
    directory: Option<&[u16]>,
    _token: &companion::token::AccessToken,
    window: &Window,
    zone: &str,
    times: &calendar::TimeReader<'_>,
) -> Option<Agenda> {
    let directory = directory?;
    let owner = token::verified_object()?;
    let now = time::utc_now().ok()?;
    let state = cache::peek_sync(directory);
    if !sync::fresh(&state, &owner, now, window.monday, zone)
        || Generation::read(&state).ok()?.needs_repair()
    {
        return None;
    }
    let (mut calendar, position) =
        cache::read_calendar_owned_position(directory, &owner, times, Source::Store).ok()??;
    if position != state.calendar || !calendar.response_schema || !calendar.categories_complete {
        return None;
    }
    calendar.cached_at = position.synced.and_then(time::to_local);
    store_diagnostic(c"OpenCompanion: refresh skipped; the last one is under a minute old.");
    Some(Agenda {
        calendar,
        cached: true,
        note: Note::Stored,
        object: owner,
    })
}

/// Predict the continuation only from a matching account's current snapshot.
pub(super) fn predict(
    directory: Option<&[u16]>,
    window: &Window,
    zone: &str,
    times: &calendar::TimeReader<'_>,
) -> Option<String> {
    let owner = token::verified_object()?;
    let store = cache::Owned {
        directory: directory?,
        object: &owner,
    };
    let ((position, _), saved, _) = cache::round_snapshot(store, times).ok()?;
    continuation(&position, window.monday, zone, &saved.ok()??)
}

pub(super) fn continuation(
    position: &CalendarSync,
    monday: Date,
    zone: &str,
    calendar: &Calendar,
) -> Option<String> {
    if !calendar.response_schema || !calendar.categories_complete {
        return None;
    }
    match sync::plan(position, monday, zone) {
        Plan::Continue(path) => Some(path),
        Plan::Start => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use companion::calendar::PageLink;

    #[test]
    fn legacy_response_schema_restarts_once_and_current_schema_resumes() {
        let monday = Date::new(2028, 2, 28).unwrap();
        let position = CalendarSync {
            window: Some(monday),
            zone: String::from("UTC"),
            link: Some(PageLink::Delta(String::from("delta"))),
            synced: None,
        };
        let mut calendar = empty();
        calendar.response_schema = false;
        assert_eq!(continuation(&position, monday, "UTC", &calendar), None);
        calendar.response_schema = true;
        calendar.categories_complete = false;
        assert_eq!(continuation(&position, monday, "UTC", &calendar), None);
        calendar.categories_complete = true;
        assert_eq!(
            continuation(&position, monday, "UTC", &calendar).as_deref(),
            Some("delta")
        );
        assert_eq!(continuation(&position, monday, "other", &calendar), None);
        let staged = CalendarSync {
            link: Some(PageLink::Next(String::from("next"))),
            ..position
        };
        assert_eq!(
            continuation(&staged, monday, "UTC", &calendar).as_deref(),
            Some("next")
        );
        calendar.response_schema = false;
        assert_eq!(continuation(&staged, monday, "UTC", &calendar), None);
        calendar.response_schema = true;
        calendar.categories_complete = false;
        assert_eq!(continuation(&staged, monday, "UTC", &calendar), None);
    }
}
