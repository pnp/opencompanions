#![forbid(unsafe_code)]
//! The People model (`docs/people-design.md`, AGENTS.md 5.9 (1), (2), (15)
//! and (16)): Top people from a `/me/people` response, meeting invitees,
//! favorites with their limit, order and Undo, the details lines and the
//! plain-text contact. Every field is untrusted plain text; display goes
//! through `list::Row::new`, which neutralizes bidi and zero-width
//! characters.

use alloc::string::String;
use alloc::vec::Vec;

use crate::json::{self, Reader, Seen};
use crate::list::{Leading, Row, Text, avatar};
use crate::text::neutralize;

#[path = "people_meetings.rs"]
mod meetings;
pub use meetings::{
    MAX_MEETINGS, MEETINGS_VERSION, Meeting, decode_meetings, encode_meetings, invited,
};

/// People read from one response.
pub const MAX_PEOPLE: usize = 100;
/// Maximum Top people retained for the current feed.
pub const MAX_TOP_PEOPLE: usize = 100;
/// Maximum people accepted in older stored records.
pub const MAX_STORED_PEOPLE: usize = 500;
/// Favorites v1 holds at most this many people (AGENTS.md 5.9 (15)).
pub const MAX_FAVORITES: usize = 10;
/// How long a removed favorite can be restored.
pub const UNDO_MILLISECONDS: u32 = 5_000;
/// The longest stable ID kept (AGENTS.md 5.9 (2), `data-sync-design.md`).
pub const MAX_ID: usize = 128;

const SEPARATOR: &str = " \u{b7} ";
const UNKNOWN: &str = "Unknown person";

/// Whether `value` is a usable stable ID: 1 to [`MAX_ID`] bytes of ASCII
/// letters, digits and `-_.=+/:!`. Graph IDs fit; hostile IDs cannot carry
/// control, bidi or separator characters into keys, files or logs.
#[must_use]
pub fn stable_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_ID
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.=+/:!".contains(&byte))
}

/// One person: only the fields People displays, plus the stable ID (never
/// displayed) for dedupe, avatar colour, favorites and focus.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub given: String,
    pub surname: String,
    pub title: String,
    pub department: String,
    pub office: String,
    pub email: String,
}

impl Person {
    /// The display name, or a neutral label when it is missing.
    #[must_use]
    pub fn display_name(&self) -> &str {
        if self.name.trim().is_empty() {
            UNKNOWN
        } else {
            &self.name
        }
    }

    /// A list row: the avatar (colour from the stable ID), the name and the
    /// job title.
    #[must_use]
    pub fn row(&self, text: &impl Text) -> Row {
        let leading: Leading = avatar(text, &self.id, &self.given, &self.surname, &self.name);
        Row::new(
            self.id.clone(),
            leading,
            self.display_name(),
            &self.title,
            true,
        )
    }

    /// The fields a local search matches at word starts (AGENTS.md 3a,
    /// `ffi/search.rs`): given name, surname, display name, email and job
    /// title.
    #[must_use]
    pub fn search_fields(&self) -> [&str; 5] {
        [
            &self.given,
            &self.surname,
            &self.name,
            &self.email,
            &self.title,
        ]
    }

    /// The details strip: the name, then "title · department", then
    /// "office · email"; empty lines are omitted. Neutralized for display.
    #[must_use]
    pub fn details(&self) -> Vec<String> {
        let join = |parts: [&str; 2]| {
            let mut line = String::new();
            for part in parts.into_iter().filter(|part| !part.trim().is_empty()) {
                if !line.is_empty() {
                    line.push_str(SEPARATOR);
                }
                line.push_str(part);
            }
            neutralize(&line)
        };
        let mut lines = alloc::vec![neutralize(self.display_name())];
        for line in [
            join([&self.title, &self.department]),
            join([&self.office, &self.email]),
        ] {
            if !line.is_empty() {
                lines.push(line);
            }
        }
        lines
    }

    /// The plain-text contact copied to the clipboard (AGENTS.md 5.9 (16)):
    /// name, title and email on separate lines, absent fields omitted. No
    /// markup or rich format. Neutralized like the display.
    #[must_use]
    pub fn contact(&self) -> String {
        let mut text = String::new();
        for part in [self.display_name(), &self.title, &self.email] {
            if part.trim().is_empty() {
                continue;
            }
            if !text.is_empty() {
                text.push_str("\r\n");
            }
            text.push_str(&neutralize(part));
        }
        text
    }
}

/// Parses a `/me/people` response (`value[]`), keeping the API's order.
/// People without a valid stable ID are skipped; a repeated ID keeps its
/// first entry. Unknown fields are skipped; malformed input fails closed.
///
/// # Errors
///
/// Returns the scanner error for malformed or oversized input, or
/// `ResponseTooLarge` past [`MAX_PEOPLE`] people.
pub fn parse_people(input: &[u8]) -> Result<Vec<Person>, json::Error> {
    parse_people_page(input).map(|(people, _)| people)
}

/// Parses one `/me/people` page and its validated next link
/// (`graph::people_link`). People other than (Person or Other) and
/// (`OrganizationUser` or `Guest`) are skipped (`docs/data-sync-design.md`).
///
/// # Errors
///
/// As [`parse_people`]; an unusable next link is malformed input.
pub fn parse_people_page(input: &[u8]) -> Result<(Vec<Person>, Option<String>), json::Error> {
    let mut people: Vec<Person> = Vec::new();
    let mut next = None;
    let mut reader = Reader::new(input)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    while let Some(name) = reader.member()? {
        if name == "@odata.nextLink" {
            seen.mark(1)?;
            let link = reader.string()?;
            next = Some(crate::graph::people_link(&link).ok_or(json::Error::Malformed)?);
            continue;
        }
        if name != "value" {
            reader.skip()?;
            continue;
        }
        seen.mark(0)?;
        reader.begin_array()?;
        while reader.item()? {
            if people.len() == MAX_PEOPLE {
                return Err(json::Error::ResponseTooLarge);
            }
            let (person, eligible) = read_person(&mut reader)?;
            if eligible
                && stable_id(&person.id)
                && !people.iter().any(|known| known.id == person.id)
            {
                people.push(person);
            }
        }
    }
    reader.finish()?;
    Ok((people, next))
}

/// Parses a Search API `person` response (`value[].hitsContainers[].hits[]
/// .resource`), in Graph's order, with the same filter and stable IDs: the
/// directory object ID, which is the hit ID before `@` (`<object>@<tenant>`)
/// and equals the `/me/people` ID, so a person found by both tiers is one
/// row; else the resource ID, else the whole hit ID. `userPrincipalName`
/// stands in for a missing address.
///
/// # Errors
///
/// Returns the scanner error for malformed or oversized input.
pub fn parse_person_search(input: &[u8]) -> Result<Vec<Person>, json::Error> {
    parse_person_results(input).map(|found| found.people)
}

/// A person search's people and whether Graph has more
/// (`moreResultsAvailable`; only the first page is read, AGENTS.md 5.4).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Found {
    pub people: Vec<Person>,
    pub partial: bool,
}

/// As [`parse_person_search`], keeping `moreResultsAvailable`.
///
/// # Errors
///
/// Returns the scanner error for malformed or oversized input.
pub fn parse_person_results(input: &[u8]) -> Result<Found, json::Error> {
    let mut found = Found::default();
    let mut reader = Reader::new(input)?;
    reader.begin_object()?;
    while let Some(name) = reader.member()? {
        if name != "value" {
            reader.skip()?;
            continue;
        }
        reader.begin_array()?;
        while reader.item()? {
            reader.begin_object()?;
            while let Some(name) = reader.member()? {
                if name != "hitsContainers" {
                    reader.skip()?;
                    continue;
                }
                reader.begin_array()?;
                while reader.item()? {
                    read_person_container(&mut reader, &mut found)?;
                }
            }
        }
    }
    reader.finish()?;
    Ok(found)
}

fn read_person_container(reader: &mut Reader<'_>, found: &mut Found) -> Result<(), json::Error> {
    let people = &mut found.people;
    reader.begin_object()?;
    while let Some(name) = reader.member()? {
        if name == "moreResultsAvailable" {
            found.partial |= reader.boolean()?;
            continue;
        }
        if name != "hits" || reader.null()? {
            if name != "hits" {
                reader.skip()?;
            }
            continue;
        }
        reader.begin_array()?;
        while reader.item()? {
            if people.len() == MAX_PEOPLE {
                return Err(json::Error::ResponseTooLarge);
            }
            reader.begin_object()?;
            let mut seen = Seen::default();
            let (mut hit, mut found) = (None, None);
            while let Some(member) = reader.member()? {
                match member.as_str() {
                    "hitId" => {
                        seen.mark(0)?;
                        hit = reader.optional_string()?;
                    }
                    "resource" => {
                        seen.mark(1)?;
                        found = Some(read_person(reader)?);
                    }
                    _ => reader.skip()?,
                }
            }
            if let Some((mut person, eligible)) = found {
                let object = hit
                    .as_deref()
                    .and_then(|hit| hit.split_once('@'))
                    .map(|(object, _)| object)
                    .filter(|object| stable_id(object));
                if let Some(object) = object {
                    person.id = String::from(object);
                } else if person.id.is_empty() {
                    person.id = hit.unwrap_or_default();
                }

                if eligible
                    && stable_id(&person.id)
                    && !people.iter().any(|known| known.id == person.id)
                {
                    people.push(person);
                }
            }
        }
    }
    Ok(())
}

/// One person and whether its type passes the filter (absent type: yes).
fn read_person(reader: &mut Reader<'_>) -> Result<(Person, bool), json::Error> {
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut person = Person::default();
    let mut principal = String::new();
    let mut eligible = true;
    while let Some(member) = reader.member()? {
        let (index, field) = match member.as_str() {
            "id" => (0, &mut person.id),
            "displayName" => (1, &mut person.name),
            "givenName" => (2, &mut person.given),
            "surname" => (3, &mut person.surname),
            "jobTitle" => (4, &mut person.title),
            "department" => (5, &mut person.department),
            "officeLocation" => (6, &mut person.office),
            "userPrincipalName" => (9, &mut principal),
            "scoredEmailAddresses" | "emailAddresses" => {
                seen.mark(7)?;
                person.email = first_address(reader)?.unwrap_or_default();
                continue;
            }
            "personType" => {
                seen.mark(8)?;
                eligible = read_type(reader)?;
                continue;
            }
            _ => {
                reader.skip()?;
                continue;
            }
        };
        seen.mark(index)?;
        *field = reader.optional_string()?.unwrap_or_default();
    }
    if person.email.is_empty() {
        person.email = principal;
    }
    Ok((person, eligible))
}

/// `personType`: (Person or Other) and (`OrganizationUser` or `Guest`).
fn read_type(reader: &mut Reader<'_>) -> Result<bool, json::Error> {
    if reader.null()? {
        return Ok(true);
    }
    reader.begin_object()?;
    let mut seen = Seen::default();
    let (mut class, mut subclass) = (None, None);
    while let Some(member) = reader.member()? {
        match member.as_str() {
            "class" => {
                seen.mark(0)?;
                class = reader.optional_string()?;
            }
            "subclass" => {
                seen.mark(1)?;
                subclass = reader.optional_string()?;
            }
            _ => reader.skip()?,
        }
    }
    Ok(matches!(class.as_deref(), Some("Person" | "Other"))
        && matches!(subclass.as_deref(), Some("OrganizationUser" | "Guest")))
}

const PEOPLE_VERSION: u8 = 1;

/// The stored form of `people.bin`: the displayed fields and stable IDs in
/// Graph's order (at most [`MAX_STORED_PEOPLE`]).
#[must_use]
pub fn encode_people(people: &[Person]) -> Vec<u8> {
    let mut writer = crate::codec::Writer::default();
    writer.u8(PEOPLE_VERSION);
    let count = people.len().min(MAX_STORED_PEOPLE);
    writer.u16(u16::try_from(count).unwrap_or(0));
    for person in people.iter().take(count) {
        for field in [
            &person.id,
            &person.name,
            &person.given,
            &person.surname,
            &person.title,
            &person.department,
            &person.office,
            &person.email,
        ] {
            writer.text(field);
        }
    }
    writer.0
}

/// Reads `people.bin`. Fails closed on a version, count, ID or field error.
#[must_use]
pub fn decode_people(bytes: &[u8]) -> Option<Vec<Person>> {
    let mut reader = crate::codec::Reader(bytes);
    if reader.u8()? != PEOPLE_VERSION {
        return None;
    }
    let count = usize::from(reader.u16()?);
    if count > MAX_STORED_PEOPLE {
        return None;
    }
    let mut people: Vec<Person> = Vec::with_capacity(count);
    for _ in 0..count {
        let person = Person {
            id: reader.text()?,
            name: reader.text()?,
            given: reader.text()?,
            surname: reader.text()?,
            title: reader.text()?,
            department: reader.text()?,
            office: reader.text()?,
            email: reader.text()?,
        };
        if !stable_id(&person.id) || people.iter().any(|known| known.id == person.id) {
            return None;
        }
        people.push(person);
    }
    reader.is_empty().then_some(people)
}

/// Reads older Top people stores while limiting the current feed.
#[must_use]
pub fn decode_top_people(bytes: &[u8]) -> Option<Vec<Person>> {
    let mut people = decode_people(bytes)?;
    people.truncate(MAX_TOP_PEOPLE);
    Some(people)
}

/// The first `address` of an array of address objects.
fn first_address(reader: &mut Reader<'_>) -> Result<Option<String>, json::Error> {
    if reader.null()? {
        return Ok(None);
    }
    let mut first = None;
    reader.begin_array()?;
    while reader.item()? {
        reader.begin_object()?;
        let mut seen = Seen::default();
        while let Some(member) = reader.member()? {
            if member == "address" {
                seen.mark(0)?;
                let address = reader.optional_string()?;
                if first.is_none() {
                    first = address;
                }
            } else {
                reader.skip()?;
            }
        }
    }
    Ok(first)
}

/// Parses the invitees of one meeting (a Graph `event` with `attendees[]`
/// of `emailAddress { name, address }`). An invitee has no directory ID in
/// the event, so the stable ID is derived from the lowercased address
/// (`invitee:` and an FNV-1a hash); invitees without an address are
/// skipped and repeated addresses keep their first entry.
///
/// # Errors
///
/// Returns the scanner error for malformed or oversized input, or
/// `ResponseTooLarge` past [`MAX_PEOPLE`] invitees.
pub fn parse_invitees(input: &[u8]) -> Result<Vec<Person>, json::Error> {
    let mut people: Vec<Person> = Vec::new();
    let mut reader = Reader::new(input)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    while let Some(name) = reader.member()? {
        if name != "attendees" {
            reader.skip()?;
            continue;
        }
        seen.mark(0)?;
        reader.begin_array()?;
        while reader.item()? {
            if people.len() == MAX_PEOPLE {
                return Err(json::Error::ResponseTooLarge);
            }
            if let Some((person, _)) = read_attendee(&mut reader)? {
                if !people.iter().any(|known| known.id == person.id) {
                    people.push(person);
                }
            }
        }
    }
    reader.finish()?;
    Ok(people)
}

pub(crate) fn read_attendee(
    reader: &mut Reader<'_>,
) -> Result<Option<(Person, crate::calendar::Response)>, json::Error> {
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut person = None;
    #[cfg_attr(
        not(feature = "calendar"),
        expect(unused_mut, reason = "Only Calendar reads answers")
    )]
    let mut response = crate::calendar::Response::None;
    while let Some(member) = reader.member()? {
        // Only Calendar shows answers; People skips them.
        #[cfg(feature = "calendar")]
        if member == "status" {
            seen.mark(1)?;
            reader.begin_object()?;
            while let Some(field) = reader.member()? {
                if field == "response" {
                    response = crate::calendar::Response::from_graph(
                        &reader.optional_string()?.unwrap_or_default(),
                    );
                } else {
                    reader.skip()?;
                }
            }
            continue;
        }
        if member != "emailAddress" {
            reader.skip()?;
            continue;
        }
        seen.mark(0)?;
        reader.begin_object()?;
        let mut fields = Seen::default();
        let (mut name, mut address) = (String::new(), String::new());
        while let Some(field) = reader.member()? {
            match field.as_str() {
                "name" => {
                    fields.mark(0)?;
                    name = reader.optional_string()?.unwrap_or_default();
                }
                "address" => {
                    fields.mark(1)?;
                    address = reader.optional_string()?.unwrap_or_default();
                }
                _ => reader.skip()?,
            }
        }
        let address = address.trim();
        if !address.is_empty() {
            person = Some(Person {
                id: invitee_id(address),
                name,
                email: String::from(address),
                ..Person::default()
            });
        }
    }
    Ok(person.map(|person| (person, response)))
}

/// A stable ID for an invitee address (ASCII-lowercased, so case variants
/// of one address are one person).
fn invitee_id(address: &str) -> String {
    let hash = address
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte.to_ascii_lowercase())).wrapping_mul(0x0100_0000_01b3)
        });
    let mut id = String::from("invitee:");
    for shift in (0..16).rev() {
        let digit = u32::try_from((hash >> (shift * 4)) & 0xf).unwrap_or(0);
        id.push(char::from_digit(digit, 16).unwrap_or('0'));
    }
    id
}

/// Why a favorite could not be added.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refused {
    /// [`MAX_FAVORITES`] are already favorites.
    Full,
    /// The person is already a favorite.
    Duplicate,
    /// The ID is not a stable ID.
    Invalid,
}

/// A removed favorite, with the position it had, for Undo.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Removed {
    pub id: String,
    pub index: usize,
}

/// The ordered favorites (stable IDs only, never names): at most
/// [`MAX_FAVORITES`], no duplicates.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Favorites(Vec<String>);

/// The current favorites file format.
const FAVORITES_VERSION: u8 = 1;

impl Favorites {
    #[must_use]
    pub fn ids(&self) -> &[String] {
        &self.0
    }

    #[must_use]
    pub fn contains(&self, id: &str) -> bool {
        self.0.iter().any(|known| known == id)
    }

    #[must_use]
    pub fn is_full(&self) -> bool {
        self.0.len() >= MAX_FAVORITES
    }

    /// Adds a person at the end.
    ///
    /// # Errors
    ///
    /// [`Refused`] says why nothing changed.
    pub fn add(&mut self, id: &str) -> Result<(), Refused> {
        if !stable_id(id) {
            return Err(Refused::Invalid);
        }
        if self.contains(id) {
            return Err(Refused::Duplicate);
        }
        if self.is_full() {
            return Err(Refused::Full);
        }
        self.0.push(String::from(id));
        Ok(())
    }

    /// Removes a person; the result restores it with [`Self::undo`].
    pub fn remove(&mut self, id: &str) -> Option<Removed> {
        let index = self.0.iter().position(|known| known == id)?;
        let id = self.0.remove(index);
        Some(Removed { id, index })
    }

    /// Restores a removed favorite at its original position (or the end, if
    /// the list became shorter). Returns `false` when the person was added
    /// again meanwhile or the list is full.
    pub fn undo(&mut self, removed: Removed) -> bool {
        if self.contains(&removed.id) || self.is_full() {
            return false;
        }
        let index = removed.index.min(self.0.len());
        self.0.insert(index, removed.id);
        true
    }

    /// Moves a favorite one place up or down (Alt+Up, Alt+Down). Returns
    /// the new position, or `None` at an end or for an unknown ID.
    pub fn move_by(&mut self, id: &str, up: bool) -> Option<usize> {
        let index = self.0.iter().position(|known| known == id)?;
        let target = if up {
            index.checked_sub(1)?
        } else {
            Some(index + 1).filter(|target| *target < self.0.len())?
        };
        self.0.swap(index, target);
        Some(target)
    }

    /// The stored form: a version byte, a count, then each ID as a length
    /// byte and its bytes.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = alloc::vec![FAVORITES_VERSION];
        bytes.push(u8::try_from(self.0.len()).unwrap_or(0));
        for id in &self.0 {
            bytes.push(u8::try_from(id.len()).unwrap_or(0));
            bytes.extend_from_slice(id.as_bytes());
        }
        bytes
    }

    /// Reads the stored form. Fails closed (`None`) on an unknown version,
    /// truncation, trailing bytes, an invalid or repeated ID, or more than
    /// [`MAX_FAVORITES`] entries.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (&version, rest) = bytes.split_first()?;
        let (&count, mut rest) = rest.split_first()?;
        if version != FAVORITES_VERSION || usize::from(count) > MAX_FAVORITES {
            return None;
        }
        let mut favorites = Self::default();
        for _ in 0..count {
            let (&length, tail) = rest.split_first()?;
            let (id, tail) = tail.split_at_checked(usize::from(length))?;
            favorites.add(core::str::from_utf8(id).ok()?).ok()?;
            rest = tail;
        }
        rest.is_empty().then_some(favorites)
    }
}

/// The stored form of `favorites.bin`: the favorites' order, then each
/// favorite's displayed fields as captured when added, so a favorite found
/// only by a server search survives a Top people refresh.
#[must_use]
pub fn encode_saved(favorites: &Favorites, people: &[Person]) -> Vec<u8> {
    let order = favorites.encode();
    let mut writer = crate::codec::Writer::default();
    writer.u16(u16::try_from(order.len()).unwrap_or(0));
    writer.0.extend_from_slice(&order);
    let saved: Vec<Person> = favorites
        .ids()
        .iter()
        .filter_map(|id| people.iter().find(|person| &person.id == id))
        .cloned()
        .collect();
    writer.0.extend_from_slice(&encode_people(&saved));
    writer.0
}

/// Reads `favorites.bin`. Fails closed on any malformed part; a favorite
/// without its captured fields is dropped.
#[must_use]
pub fn decode_saved(bytes: &[u8]) -> Option<(Favorites, Vec<Person>)> {
    let mut reader = crate::codec::Reader(bytes);
    let length = usize::from(reader.u16()?);
    let (order, rest) = reader.0.split_at_checked(length)?;
    let favorites = Favorites::decode(order)?;
    let people = decode_people(rest)?;
    let mut kept = Favorites::default();
    for id in favorites.ids() {
        if people.iter().any(|person| &person.id == id) {
            kept.add(id).ok()?;
        }
    }
    let people = people
        .into_iter()
        .filter(|person| kept.contains(&person.id))
        .collect();
    Some((kept, people))
}
