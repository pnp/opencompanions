#![forbid(unsafe_code)]

use crate::calendar::{Link, Source};
use crate::text::neutralize;
use crate::url::AllowedUrl;

/// A direct Graph join URL takes precedence. Text fields are checked in
/// location, then preview order; a field with multiple URLs is ambiguous.
pub(crate) fn join(
    direct: Option<&str>,
    provider: Option<&str>,
    location: Option<&str>,
    preview: Option<&str>,
    source: Source,
) -> Option<Link> {
    if let Some(value) = direct {
        let url = if provider == Some("teamsForBusiness") {
            AllowedUrl::new(value).ok().filter(AllowedUrl::is_teams)
        } else if source == Source::Store && provider != Some("other") {
            None
        } else {
            AllowedUrl::meeting(value).ok()
        };
        return Some(url.map_or_else(|| Link::Unavailable(neutralize(value)), Link::Allowed));
    }
    for text in [location, preview].into_iter().flatten() {
        match text_link(text) {
            Candidate::None => {}
            Candidate::Ambiguous => return None,
            Candidate::Url(url) => return Some(Link::Allowed(url)),
        }
    }
    None
}

enum Candidate {
    None,
    Ambiguous,
    Url(AllowedUrl),
}

fn text_link(text: &str) -> Candidate {
    let mut found = None;
    for token in text.split_whitespace() {
        let token = token.trim_start_matches(['(', '[', '<']);
        let trimmed = token.trim_end_matches([')', ']', '>', '.', ',', ';', '!']);
        if crate::url::has_https_scheme(trimmed) {
            if found.is_some() || (token.contains('?') && token.len() != trimmed.len()) {
                return Candidate::Ambiguous;
            }
            found = Some(trimmed);
        }
    }
    match found.and_then(|value| AllowedUrl::meeting(value).ok()) {
        Some(url) => Candidate::Url(url),
        None if found.is_some() => Candidate::Ambiguous,
        None => Candidate::None,
    }
}
