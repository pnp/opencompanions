#![forbid(unsafe_code)]
//! Presence for the badge on an avatar and the presence part of a row's
//! secondary line. Native apps share the state mapping and bounded Graph
//! contract. Nothing is stored.

use crate::json::{self, Reader, Seen};
use alloc::string::String;
use alloc::vec::Vec;

/// At most this many people per Graph presence query.
pub const MAX_IDS: usize = 50;
pub const GRAPH_PATH: &str = "/v1.0/communications/getPresencesByUserId";

/// The presence families of docs/visual-spec.md "Presence colors".
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Presence {
    Available,
    Busy,
    DoNotDisturb,
    Away,
    OutOfOffice,
    Offline,
    Unknown,
}

impl Presence {
    /// The name read with the row (the badge is never colour alone).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Available => "Available",
            Self::Busy => "Busy",
            Self::DoNotDisturb => "Do not disturb",
            Self::Away => "Away",
            Self::OutOfOffice => "Out of office",
            Self::Offline => "Offline",
            Self::Unknown => "Status unknown",
        }
    }

    /// Whether the line appends the next availability (docs/visual-spec.md
    /// "Combined display priority"): yes for available and busy families.
    #[must_use]
    pub const fn appends_availability(self) -> bool {
        matches!(self, Self::Available | Self::Busy | Self::DoNotDisturb)
    }
}

/// Maps Office IM provider availability to a presence family.
#[must_use]
pub const fn office_family(availability: i32) -> Option<Presence> {
    match availability {
        3000..=5999 => Some(Presence::Available),
        6000..=8999 => Some(Presence::Busy),
        9000..=11999 => Some(Presence::DoNotDisturb),
        12000..=17999 => Some(Presence::Away),
        18000..=20999 => Some(Presence::Offline),
        _ => None,
    }
}

/// Checks the Teams URI against the confirmed account's addresses.
#[must_use]
pub fn same_account(uri: &str, principal: Option<&str>, mail: Option<&str>) -> bool {
    let address = match uri.get(..4) {
        Some(prefix) if prefix.eq_ignore_ascii_case("sip:") => &uri[4..],
        _ => uri,
    };
    !address.is_empty()
        && [principal, mail]
            .into_iter()
            .flatten()
            .any(|known| known.eq_ignore_ascii_case(address))
}

/// Builds a bounded read-only batch. Invalid, zero or repeated IDs fail closed.
#[must_use]
pub fn graph_body(ids: &[&str]) -> Option<String> {
    if ids.is_empty() || ids.len() > MAX_IDS {
        return None;
    }
    let mut body = String::from("{\"ids\":[");
    let mut seen = Vec::new();
    for id in ids {
        let normalized = crate::auth::guid(id).ok()?;
        if seen.contains(&normalized) {
            return None;
        }
        if !seen.is_empty() {
            body.push(',');
        }
        body.push('"');
        body.push_str(core::str::from_utf8(&normalized).ok()?);
        body.push('"');
        seen.push(normalized);
    }
    body.push_str("]}");
    Some(body)
}

/// Maps only documented availability families; no data is not Offline.
#[must_use]
pub fn graph_family(availability: &str) -> Option<Presence> {
    match availability {
        "Available" | "AvailableIdle" => Some(Presence::Available),
        "Busy" | "BusyIdle" => Some(Presence::Busy),
        "DoNotDisturb" => Some(Presence::DoNotDisturb),
        "Away" | "BeRightBack" => Some(Presence::Away),
        "Offline" => Some(Presence::Offline),
        _ => None,
    }
}

fn read_graph_presence(reader: &mut Reader<'_>) -> Result<(String, Option<Presence>), json::Error> {
    reader.begin_object()?;
    let mut fields = Seen::default();
    let (mut id, mut availability, mut activity) = (None, None, None);
    while let Some(member) = reader.member()? {
        let (index, field) = match member.as_str() {
            "id" => (0, &mut id),
            "availability" => (1, &mut availability),
            "activity" => (2, &mut activity),
            _ => {
                reader.skip()?;
                continue;
            }
        };
        fields.mark(index)?;
        *field = Some(reader.string()?);
    }
    let id = id.ok_or(json::Error::Malformed)?;
    let availability = availability.ok_or(json::Error::Malformed)?;
    if activity.as_deref().is_none_or(str::is_empty) {
        return Err(json::Error::Malformed);
    }
    Ok((id, graph_family(&availability)))
}

/// Reads one GET response for the requested directory identity.
///
/// # Errors
///
/// Rejects invalid identities, malformed data, and a mismatched response.
pub fn parse_graph_one(input: &[u8], id: &str) -> Result<Option<Presence>, json::Error> {
    crate::auth::guid(id).map_err(|_| json::Error::Malformed)?;
    let mut reader = Reader::bounded(input, 64 * 1024)?;
    let (returned, state) = read_graph_presence(&mut reader)?;
    reader.finish()?;
    if !returned.eq_ignore_ascii_case(id) {
        return Err(json::Error::Malformed);
    }
    Ok(state)
}

/// Reads only requested identities. Missing and unknown states have no badge.
///
/// # Errors
///
/// Rejects malformed, oversized, duplicate or unrequested identity responses.
pub fn parse_graph(input: &[u8], ids: &[&str]) -> Result<Vec<(String, Presence)>, json::Error> {
    if graph_body(ids).is_none() {
        return Err(json::Error::Malformed);
    }
    let mut reader = Reader::bounded(input, 64 * 1024)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut identities = Vec::new();
    let mut found = Vec::new();
    let mut has_values = false;
    while let Some(member) = reader.member()? {
        if member != "value" {
            reader.skip()?;
            continue;
        }
        seen.mark(0)?;
        has_values = true;
        reader.begin_array()?;
        while reader.item()? {
            if identities.len() == ids.len() {
                return Err(json::Error::Malformed);
            }
            let (id, state) = read_graph_presence(&mut reader)?;
            let expected = ids
                .iter()
                .find(|expected| expected.eq_ignore_ascii_case(&id))
                .ok_or(json::Error::Malformed)?;
            if identities.contains(expected) {
                return Err(json::Error::Malformed);
            }
            if let Some(state) = state {
                found.push((String::from(*expected), state));
            }
            identities.push(*expected);
        }
    }
    reader.finish()?;
    if !has_values {
        return Err(json::Error::Malformed);
    }
    Ok(found)
}
