use super::{Availability, Calendar, DateTime, Event, Link, Response};
use crate::url::AllowedUrl;
use alloc::string::String;

pub(super) fn push_schema(output: &mut String, present: bool) {
    if present {
        output.push(',');
        super::push_member(output, "selfResponseSchema");
        output.push_str("true");
    }
}

pub(super) fn push_response(output: &mut String, response: Option<Response>) {
    if let Some(response) = response {
        output.push(',');
        super::push_member(output, "responseStatus");
        output.push('{');
        super::push_member(output, "response");
        crate::json::push_string(output, response.graph());
        output.push('}');
    }
}

/// A current or upcoming event in the calendar's stored window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MeetingSummary {
    pub index: usize,
    pub current: bool,
}

/// An action available for a summary event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SummaryAction {
    Join,
    Outlook,
}

impl SummaryAction {
    #[must_use]
    pub fn label(self, url: &AllowedUrl) -> &'static str {
        match self {
            Self::Join => url.meeting_destination(),
            Self::Outlook => "Open in Outlook on the web",
        }
    }
}

/// Prefer a validated meeting link, then a validated Outlook link.
/// The caller must also confirm the account and data freshness.
#[must_use]
pub fn summary_action(event: &Event, now: DateTime) -> Option<(SummaryAction, &AllowedUrl)> {
    if !eligible(event) || event.utc_end <= now {
        return None;
    }
    match (&event.join, &event.outlook) {
        (Some(Link::Allowed(url)), _) => Some((SummaryAction::Join, url)),
        (_, Some(Link::Allowed(url))) => Some((SummaryAction::Outlook, url)),
        _ => None,
    }
}

fn eligible(event: &Event) -> bool {
    !event.all_day
        && !event.cancelled
        && event.availability != Availability::Free
        && matches!(
            event.self_response,
            Some(Response::None | Response::Organizer | Response::Accepted | Response::Tentative)
        )
        && event.utc_start < event.utc_end
}

/// Selects the earliest-started current event, or the earliest upcoming event.
/// Unknown responses are excluded because they may be declined.
#[must_use]
pub fn meeting_summary(calendar: &Calendar, now: DateTime) -> Option<MeetingSummary> {
    calendar
        .events
        .iter()
        .enumerate()
        .filter(|(_, event)| eligible(event) && event.utc_end > now)
        .min_by_key(|(index, event)| (event.utc_start, *index))
        .map(|(index, event)| MeetingSummary {
            index,
            current: event.utc_start <= now,
        })
}

/// The next event boundary that can require a summary update.
#[must_use]
pub fn next_summary_change(calendar: &Calendar, now: DateTime) -> Option<DateTime> {
    calendar
        .events
        .iter()
        .filter(|event| eligible(event))
        .flat_map(|event| [event.utc_start, event.utc_end])
        .filter(|time| *time > now)
        .min()
}

impl Calendar {
    /// The event selected when a day opens: the meeting in progress, else the
    /// next upcoming one, chosen among `candidates`. All-day and cancelled
    /// events are never chosen, and past meetings are never selected by
    /// default. A meeting in progress starts no later than `now` (UTC), so
    /// the earliest-starting unfinished meeting is the right choice either
    /// way.
    #[must_use]
    pub fn default_event(&self, candidates: &[usize], now: DateTime) -> Option<usize> {
        candidates
            .iter()
            .filter_map(|&index| {
                let event = self.events.get(index)?;
                (!event.all_day && !event.cancelled && event.utc_end > now)
                    .then_some((event.utc_start, index))
            })
            .min()
            .map(|(_, index)| index)
    }
}
