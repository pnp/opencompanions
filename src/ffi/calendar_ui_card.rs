use super::{
    Availability, Card, Child, Error, Event, HWND, Link, Placement, SEPARATOR, String, ToString,
    event_proc, subclass, time,
};
use companion::calendar::Response;

pub(super) fn row_detail(event: &Event) -> String {
    let location = event.location.as_deref().filter(|value| !value.is_empty());
    // Search hits carry no show-as value; an unknown one is not shown.
    let availability = Some(event.availability)
        .filter(|value| *value != Availability::Unknown)
        .map(Availability::label);
    let cancelled = event.cancelled.then_some("Cancelled");
    let declined = (event.response == Response::Declined).then_some("Declined");
    let categories = companion::calendar_categories::display_names(&event.categories);
    let mut detail = String::new();
    for part in [
        cancelled,
        declined,
        Some(categories.as_str()).filter(|s| !s.is_empty()),
        location,
        availability,
    ]
    .into_iter()
    .flatten()
    {
        if !detail.is_empty() {
            detail.push_str(SEPARATOR);
        }
        detail.push_str(part);
    }
    detail
}

/// Counts the invitees and their answers for the block's accessible name
/// (the card's badges are drawn, not separate controls).
fn invited_summary(event: &Event) -> String {
    let total = event.attendees.len() + usize::try_from(event.more_attendees).unwrap_or(0);
    if total == 0 {
        return String::new();
    }
    let mut summary = String::new();
    companion::text::push_decimal(&mut summary, total, 1);
    summary.push_str(" invited");
    for response in [Response::Accepted, Response::Tentative, Response::Declined] {
        let count = event
            .attendees
            .iter()
            .filter(|attendee| attendee.response == response)
            .count();
        if count > 0 {
            summary.push_str(", ");
            companion::text::push_decimal(&mut summary, count, 1);
            summary.push(' ');
            summary.push_str(response.label());
        }
    }
    summary
}

/// Describes links that were displayed but refused by the allowlist.
fn blocked_links(event: &Event) -> String {
    let mut blocked = String::new();
    for link in [&event.join, &event.outlook] {
        if let Some(Link::Unavailable(value)) = link {
            if !blocked.is_empty() {
                blocked.push_str(". ");
            }
            blocked.push_str("Unavailable link: ");
            blocked.push_str(value);
        }
    }
    blocked
}

fn row_time(event: &Event) -> Result<String, Error> {
    if event.all_day {
        Ok("All day".to_string())
    } else {
        let mut result = time::time(event.start).map_err(|_| Error::Clock)?;
        result.push_str(" - ");
        result.push_str(&time::time(event.end).map_err(|_| Error::Clock)?);
        Ok(result)
    }
}

/// Rebuilds the original accessible name without optional presence text.
pub(super) fn accessible_name(event: &Event, dated: bool) -> Result<String, Error> {
    let mut time = row_time(event)?;
    if dated {
        let mut date = time::date(event.start.date).map_err(|_| Error::Clock)?;
        date.push_str(SEPARATOR);
        date.push_str(&time);
        time = date;
    }
    Ok(accessible(
        event,
        &time,
        &row_detail(event),
        &blocked_links(event),
    ))
}

fn accessible(event: &Event, time: &str, detail: &str, blocked: &str) -> String {
    let mut accessible = String::from(time);
    let invited = invited_summary(event);
    let mut organizer = String::new();
    if let Some(name) = &event.organizer {
        organizer.push_str("Organizer: ");
        organizer.push_str(name);
    }
    let recurring = if event.recurring { "Recurring" } else { "" };
    for part in [
        event.subject.as_str(),
        detail,
        recurring,
        &organizer,
        &invited,
        blocked,
    ] {
        if !part.is_empty() {
            accessible.push_str(". ");
            accessible.push_str(part);
        }
    }
    accessible
}

/// Creates the focusable proxy and display text for one event.
pub(super) fn card(
    parent: HWND,
    container: HWND,
    id: usize,
    placement: Placement,
    event: &Event,
    date: Option<String>,
) -> Result<Card, Error> {
    let detail = row_detail(event);
    let blocked = blocked_links(event);
    let mut time = row_time(event)?;
    let plain_time = time.clone();
    let dated = date.is_some();
    if let Some(mut date) = date {
        date.push_str(SEPARATOR);
        date.push_str(&time);
        time = date;
    }
    let accessible = accessible(event, &time, &detail, &blocked);
    let mut meta = time;
    if !detail.is_empty() {
        meta.push_str(SEPARATOR);
        meta.push_str(&detail);
    }
    // A result row is not placed by time, so its block shows date and time.
    let detail = if dated { meta } else { detail };
    let window = Child::button(container, &accessible, 0, id)?;
    subclass(window.0, event_proc, id, parent)?;
    Ok(Card {
        placement,
        time: plain_time,
        detail,
        blocked,
        window,
    })
}

#[cfg(test)]
mod tests {
    use super::row_detail;
    use companion::calendar::{self, Source};

    #[test]
    fn event_detail_includes_category_and_declined_status_as_plain_text() {
        let body = br#"{"value":[{"start":{"dateTime":"2028-02-28T09:00:00","timeZone":"UTC"},"end":{"dateTime":"2028-02-28T10:00:00","timeZone":"UTC"},"isAllDay":false,"subject":"Synthetic","location":{"displayName":"Room"},"showAs":"free","responseStatus":{"response":"declined"},"categories":["Blue","x\u202ey"]}]}"#;
        let calendar = calendar::parse(body, &calendar::from_utc(Some), Source::Graph).unwrap();
        let detail = row_detail(&calendar.events[0]);
        assert!(detail.contains("Declined"));
        assert!(detail.contains("Room"));
        assert!(detail.contains("Free"));
        assert!(detail.find("Categories:").unwrap() < detail.find("Room").unwrap());
        assert!(detail.contains("Categories: Blue, x\u{fffd}y"));
    }
}
