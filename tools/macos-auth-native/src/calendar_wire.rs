use crate::{Failure, calendar_request::Request};
use companion::{
    auth::Owner,
    calendar::{Calendar, Event, Link},
    json::push_string,
    token::Secret,
};
use std::collections::BTreeSet;

pub const MAX_BYTES: usize = 2 * 1024 * 1024;

pub fn encode(
    request: &Request,
    owner: Owner,
    refreshed: u64,
    calendar: &Calendar,
) -> Result<Secret, Failure> {
    let mut output = String::from("{\"version\":1");
    field(&mut output, "tenant", owner.tenant());
    field(&mut output, "owner", owner.object());
    number(&mut output, "refreshed", refreshed);
    field(&mut output, "start", &request.start);
    field(&mut output, "end", &request.end);
    field(&mut output, "timeZone", &request.time_zone);
    field(&mut output, "query", &request.query);
    output.push_str(",\"events\":[");
    let mut identities = BTreeSet::new();
    let mut partial = calendar.first_page_only;
    let mut first = true;
    for event in &calendar.events {
        let id = identity(event);
        if id.is_empty() || !identities.insert(id) {
            partial = true;
            continue;
        }
        if !first {
            output.push(',');
        }
        first = false;
        event_json(&mut output, calendar, event, id);
        if output.len() > MAX_BYTES {
            return Err(Failure::new("calendar_reply_limit", 0));
        }
    }
    output.push(']');
    boolean(&mut output, "partial", partial);
    output.push('}');
    let body = Secret(output.into_bytes());
    if body.len() > MAX_BYTES {
        return Err(Failure::new("calendar_reply_limit", 0));
    }
    Ok(body)
}

fn identity(event: &Event) -> &str {
    if event.id.is_empty() {
        &event.uid
    } else {
        &event.id
    }
}

fn event_json(output: &mut String, calendar: &Calendar, event: &Event, id: &str) {
    output.push_str("{\"id\":");
    push_string(output, id);
    field(output, "uid", &event.uid);
    field(output, "subject", &event.subject);
    field(output, "start", &format!("{}Z", event.utc_start.iso()));
    field(output, "end", &format!("{}Z", event.utc_end.iso()));
    boolean(output, "allDay", event.all_day);
    boolean(output, "cancelled", event.cancelled);
    boolean(output, "recurring", event.recurring);
    field(
        output,
        "location",
        event.location.as_deref().unwrap_or_default(),
    );
    field(output, "availability", event.availability.graph());
    field(
        output,
        "organizer",
        event.organizer.as_deref().unwrap_or_default(),
    );
    field(output, "organizerAddress", &event.organizer_address);
    output.push_str(",\"attendees\":[");
    for (index, attendee) in event.attendees.iter().enumerate() {
        if index != 0 {
            output.push(',');
        }
        output.push_str("{\"id\":");
        push_string(output, &attendee.id);
        field(output, "name", &attendee.name);
        field(output, "address", &attendee.address);
        field(output, "response", attendee.response.graph());
        output.push('}');
    }
    output.push(']');
    number(output, "moreAttendees", u64::from(event.more_attendees));
    link(output, "joinURL", event.join.as_ref(), true);
    link(output, "webURL", event.outlook.as_ref(), false);
    output.push_str(",\"joinAvailableFrom\":");
    if let Some(threshold) = join_available_from(calendar, event) {
        output.push_str(&threshold.to_string());
    } else {
        output.push_str("null");
    }
    output.push('}');
}

fn join_available_from(calendar: &Calendar, event: &Event) -> Option<i64> {
    if event.all_day
        || event.cancelled
        || !matches!(&event.join, Some(Link::Allowed(url)) if url.is_teams())
    {
        return None;
    }
    let start = event.utc_start.seconds();
    // Core joinable accepts the 15-minute approach OR strictly after the last
    // preceding timed event. No preceding event means any instant before end.
    calendar
        .events
        .iter()
        .filter(|other| !other.all_day && !other.cancelled && other.utc_end.seconds() <= start)
        .map(|other| other.utc_end.seconds())
        .max()
        .map(|end| (end + 1).min(start - 900))
}

fn link(output: &mut String, name: &str, value: Option<&Link>, teams: bool) {
    output.push(',');
    push_string(output, name);
    output.push(':');
    match value {
        Some(Link::Allowed(url))
            if if teams {
                url.is_teams()
            } else {
                !url.is_teams() && !url.is_sharepoint()
            } =>
        {
            push_string(output, url.as_str());
        }
        _ => output.push_str("null"),
    }
}

fn field(output: &mut String, name: &str, value: &str) {
    output.push(',');
    push_string(output, name);
    output.push(':');
    push_string(output, value);
}

fn boolean(output: &mut String, name: &str, value: bool) {
    output.push(',');
    push_string(output, name);
    output.push_str(if value { ":true" } else { ":false" });
}

fn number(output: &mut String, name: &str, value: u64) {
    output.push(',');
    push_string(output, name);
    output.push(':');
    output.push_str(&value.to_string());
}

#[cfg(test)]
#[path = "calendar_wire_tests.rs"]
mod tests;
