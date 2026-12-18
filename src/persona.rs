#![forbid(unsafe_code)]
//! On-demand persona details. Nothing here is written to the shared cache.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use crate::files::Feed;
use crate::graph::Cause;
use crate::json::{self, Reader, Seen};
use crate::people::Person;
use crate::text::neutralize;

pub const MAX_MEMBERS: usize = 20;
pub const MAX_ACTIVITY: usize = 8;
const MAX_FIELD: usize = 512;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Section {
    #[default]
    Overview,
    Organization,
    Files,
}

impl Section {
    pub const ALL: [Self; 3] = [Self::Overview, Self::Organization, Self::Files];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Organization => "Organization",
            Self::Files => "Files",
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Contact {
    pub person: Person,
    pub company: String,
    pub business: String,
    pub mobile: String,
}

impl Contact {
    pub fn fields(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [
            ("Email", self.person.email.as_str()),
            ("Work phone", self.business.as_str()),
            ("Mobile", self.mobile.as_str()),
            ("Work location", self.person.office.as_str()),
            ("Company", self.company.as_str()),
            ("Department", self.person.department.as_str()),
            ("Job title", self.person.title.as_str()),
        ]
        .into_iter()
        .filter(|(_, value)| !value.trim().is_empty())
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Members {
    pub people: Vec<Person>,
    pub more: bool,
}

#[derive(Debug)]
pub struct Organization {
    pub manager: Result<Option<Person>, Cause>,
    pub reports: Result<Members, Cause>,
    pub explorer: Box<crate::organization::Explorer>,
}

impl Default for Organization {
    fn default() -> Self {
        Self {
            manager: Ok(None),
            reports: Ok(Members::default()),
            explorer: Box::default(),
        }
    }
}

impl Organization {
    /// Presentation order for a focused organization: manager, focus, reports.
    /// The focus is context, not a navigation target. Other nodes retain the
    /// deduplication and partial-result behavior of [`Self::people`].
    /// Native or alternate renderers can use this borrowed sequence without
    /// tokens, windows or network access. The host supplies the focus and
    /// relationship results; compare IDs to disable navigation to the focus.
    pub fn nodes<'a>(
        &'a self,
        focus: &'a Person,
    ) -> impl Iterator<Item = (&'a Person, &'static str)> {
        self.people()
            .filter(move |(person, role)| *role == "Manager" && person.id != focus.id)
            .chain(core::iter::once((focus, "Selected person")))
            .chain(
                self.people().filter(move |(person, role)| {
                    *role == "Direct report" && person.id != focus.id
                }),
            )
    }

    /// Unique people in display/navigation order, preferring the manager's role.
    pub fn people(&self) -> impl Iterator<Item = (&Person, &'static str)> {
        let manager = self.manager.as_ref().ok().and_then(Option::as_ref);
        let reports = self
            .reports
            .as_ref()
            .map_or(&[][..], |members| members.people.as_slice());
        manager.into_iter().map(|person| (person, "Manager")).chain(
            reports
                .iter()
                .enumerate()
                .filter(move |(index, person)| {
                    manager.is_none_or(|manager| manager.id != person.id)
                        && !reports[..*index].iter().any(|known| known.id == person.id)
                })
                .map(|(_, person)| (person, "Direct report")),
        )
    }
}

#[derive(Debug, Default)]
pub enum Load<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(Cause),
}

impl<T> Load<T> {
    fn begin(&mut self) -> bool {
        if !matches!(self, Self::Idle) {
            return false;
        }
        *self = Self::Loading;
        true
    }

    fn finish(&mut self, result: Result<T, Cause>) {
        *self = match result {
            Ok(value) => Self::Ready(value),
            Err(cause) => Self::Failed(cause),
        };
    }

    fn retry(&mut self) {
        if matches!(self, Self::Failed(_)) {
            *self = Self::Idle;
        }
    }

    fn interrupt(&mut self) {
        if matches!(self, Self::Loading) {
            *self = Self::Idle;
        }
    }
}

#[derive(Debug)]
pub enum Data {
    Contact(Result<Contact, Cause>),
    Organization(Result<Organization, Cause>),
    OrganizationUpdate(
        crate::organization::Request,
        Result<crate::organization::Response, Cause>,
    ),
    Files(Result<Feed, Cause>),
}

impl Data {
    #[must_use]
    pub const fn failed(section: Section, cause: Cause) -> Self {
        match section {
            Section::Overview => Self::Contact(Err(cause)),
            Section::Organization => Self::Organization(Err(cause)),
            Section::Files => Self::Files(Err(cause)),
        }
    }
}

#[derive(Debug, Default)]
pub struct State {
    pub section: Section,
    pub generation: u32,
    pub contact: Load<Contact>,
    pub organization: Load<Organization>,
    pub files: Load<Feed>,
}

impl State {
    pub fn reset(&mut self) {
        let generation = self.generation.wrapping_add(1);
        *self = Self {
            generation,
            ..Self::default()
        };
    }

    pub fn begin(&mut self, section: Section) -> bool {
        match section {
            Section::Overview => self.contact.begin(),
            Section::Organization => self.organization.begin(),
            Section::Files => self.files.begin(),
        }
    }

    pub fn retry(&mut self) {
        match self.section {
            Section::Overview => self.contact.retry(),
            Section::Organization => {
                if matches!(&self.organization, Load::Ready(value) if value.manager.is_err() || value.reports.is_err())
                {
                    self.organization = Load::Idle;
                } else {
                    self.organization.retry();
                }
            }
            Section::Files => self.files.retry(),
        }
    }

    pub fn resume(&mut self, generation: u32) {
        self.generation = generation;
        self.contact.interrupt();
        self.organization.interrupt();
        if let Load::Ready(organization) = &mut self.organization {
            organization.interrupt();
        }
        self.files.interrupt();
    }

    #[must_use]
    pub fn failed(&self) -> bool {
        match self.section {
            Section::Overview => matches!(self.contact, Load::Failed(_)),
            Section::Organization => {
                matches!(self.organization, Load::Failed(_))
                    || matches!(&self.organization, Load::Ready(value) if value.manager.is_err() || value.reports.is_err())
                    || matches!(&self.organization, Load::Ready(value) if value.retry_command().is_some())
            }
            Section::Files => matches!(self.files, Load::Failed(_)),
        }
    }

    /// A result belongs to the selected person, not just the account.
    #[must_use]
    pub fn deliver(&mut self, generation: u32, data: Data) -> bool {
        if generation != self.generation {
            return false;
        }
        match data {
            Data::Contact(result) => self.contact.finish(result),
            Data::Organization(result) => self.organization.finish(result),
            Data::OrganizationUpdate(request, result) => {
                return match &mut self.organization {
                    Load::Ready(organization) => organization.complete(&request, result),
                    _ => false,
                };
            }
            Data::Files(result) => self.files.finish(result),
        }
        true
    }
}

fn field(reader: &mut Reader<'_>) -> Result<String, json::Error> {
    let mut value = neutralize(&reader.optional_string()?.unwrap_or_default());
    let mut end = value.len().min(MAX_FIELD);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value.truncate(end);
    Ok(value)
}

/// Stable directory fields only; no beta profile data.
///
/// # Errors
/// Rejects malformed fields, duplicate keys and an invalid directory ID.
pub fn parse_contact(input: &[u8]) -> Result<Contact, json::Error> {
    let mut reader = Reader::new(input)?;
    let contact = read_contact(&mut reader, true)?;
    reader.finish()?;
    Ok(contact)
}

fn read_contact(reader: &mut Reader<'_>, principal_fallback: bool) -> Result<Contact, json::Error> {
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut result = Contact::default();
    let mut principal = String::new();
    while let Some(name) = reader.member()? {
        if name == "id" {
            seen.mark(0)?;
            result.person.id = reader.optional_string()?.unwrap_or_default();
            continue;
        }
        let (index, target) = match name.as_str() {
            "displayName" => (1, &mut result.person.name),
            "givenName" => (2, &mut result.person.given),
            "surname" => (3, &mut result.person.surname),
            "jobTitle" => (4, &mut result.person.title),
            "department" => (5, &mut result.person.department),
            "officeLocation" => (6, &mut result.person.office),
            "mail" => (7, &mut result.person.email),
            "userPrincipalName" => (8, &mut principal),
            "companyName" => (9, &mut result.company),
            "mobilePhone" => (10, &mut result.mobile),
            "businessPhones" => {
                seen.mark(11)?;
                if reader.null()? {
                    continue;
                }
                reader.begin_array()?;
                let mut count = 0;
                while reader.item()? {
                    let number = field(reader)?;
                    if count < 4 && !number.trim().is_empty() {
                        if count != 0 {
                            result.business.push_str(", ");
                        }
                        result.business.push_str(&number);
                        count += 1;
                    }
                }
                continue;
            }
            _ => {
                reader.skip()?;
                continue;
            }
        };
        seen.mark(index)?;
        *target = field(reader)?;
    }
    if principal_fallback && result.person.email.is_empty() {
        result.person.email = principal;
    }
    if !crate::people::stable_id(&result.person.id) {
        return Err(json::Error::Malformed);
    }
    Ok(result)
}

/// # Errors
/// Rejects malformed/duplicate members or missing collection data.
pub fn parse_members(input: &[u8]) -> Result<Members, json::Error> {
    parse_member_fields(input).map(|(members, _)| members)
}

pub(crate) fn parse_member_fields(input: &[u8]) -> Result<(Members, Option<String>), json::Error> {
    let mut reader = Reader::new(input)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut found = false;
    let mut result = Members::default();
    let mut next = None;
    while let Some(name) = reader.member()? {
        match name.as_str() {
            "value" => {
                seen.mark(0)?;
                found = true;
                reader.begin_array()?;
                while reader.item()? {
                    let person = read_contact(&mut reader, true)?.person;
                    if result.people.len() == MAX_MEMBERS {
                        result.more = true;
                    } else if !result.people.iter().any(|known| known.id == person.id) {
                        result.people.push(person);
                    }
                }
            }
            "@odata.nextLink" => {
                seen.mark(1)?;
                next = reader.optional_string()?;
                result.more |= next.as_ref().is_some_and(|link| !link.is_empty());
            }
            _ => reader.skip()?,
        }
    }
    reader.finish()?;
    if !found {
        return Err(json::Error::Malformed);
    }
    Ok((result, next))
}

/// # Errors
/// Rejects unvalidated directory IDs and unsupported directory operations.
pub fn directory_path(id: &str, suffix: &str) -> Result<String, json::Error> {
    if !crate::photos::object_id(id) || !matches!(suffix, "" | "/manager" | "/directReports") {
        return Err(json::Error::Malformed);
    }
    let mut path = String::from("/v1.0/users/");
    path.push_str(id);
    path.push_str(suffix);
    Ok(path)
}

/// Directory fields needed for a complete Overview.
pub const CONTACT_FIELDS: &str = "id,displayName,givenName,surname,jobTitle,department,officeLocation,companyName,businessPhones,mobilePhone,mail,userPrincipalName";

/// # Errors
/// Rejects addresses that could alter the fixed mail-equality filter.
pub fn contact_query(address: &str) -> Result<String, json::Error> {
    contact_query_fields(address, CONTACT_FIELDS)
}

/// Resolves only identity fields available with basic directory reads.
///
/// # Errors
/// Rejects addresses that could alter the fixed mail-equality filter.
pub fn contact_identity_query(address: &str) -> Result<String, json::Error> {
    contact_query_fields(address, "id,mail,userPrincipalName")
}

fn contact_query_fields(address: &str, fields: &str) -> Result<String, json::Error> {
    if !crate::files::kql_address(address) || address.contains('%') {
        return Err(json::Error::Malformed);
    }
    let mut path = String::from("/v1.0/users?$filter=mail%20eq%20%27");
    for byte in address.bytes() {
        if byte == b'+' {
            path.push_str("%2B");
        } else {
            path.push(char::from(byte));
        }
    }
    path.push_str("%27&$top=2&$select=");
    path.push_str(fields);
    Ok(path)
}

/// # Errors
/// Requires a unique, unpaged directory match with the requested mail and a
/// directory object ID. A People resource ID is not a directory identity.
pub fn parse_contact_match(input: &[u8], address: &str) -> Result<Option<Contact>, json::Error> {
    let mut reader = Reader::new(input)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    let mut found = false;
    let mut result = None;
    while let Some(name) = reader.member()? {
        match name.as_str() {
            "value" => {
                seen.mark(0)?;
                found = true;
                reader.begin_array()?;
                while reader.item()? {
                    if result.is_some() {
                        return Err(json::Error::Malformed);
                    }
                    let contact = read_contact(&mut reader, false)?;
                    if !crate::photos::object_id(&contact.person.id)
                        || !contact.person.email.eq_ignore_ascii_case(address)
                    {
                        return Err(json::Error::Malformed);
                    }
                    result = Some(contact);
                }
            }
            "@odata.nextLink" => {
                seen.mark(1)?;
                if reader
                    .optional_string()?
                    .is_some_and(|link| !link.is_empty())
                {
                    return Err(json::Error::Malformed);
                }
            }
            _ => reader.skip()?,
        }
    }
    reader.finish()?;
    if !found {
        return Err(json::Error::Malformed);
    }
    Ok(result)
}

#[must_use]
pub fn failure(cause: Cause) -> &'static str {
    match cause {
        Cause::Http(401) | Cause::Token => "Sign in to load these details",
        Cause::Http(403) => "Permission required for these details",
        Cause::Http(404) => "No directory profile was found",
        Cause::Http(429 | 503 | 504) | Cause::Deferred(_) => "Graph is busy. Try again later",
        Cause::Malformed => "Graph returned invalid details. Try again",
        Cause::TooLarge => "Graph returned too much data",
        Cause::Local => "Couldn't start the request. Try again",
        Cause::Transport(..) => "Graph couldn't be reached. Try again",
        Cause::Http(_) => "Couldn't load these details. Try again",
    }
}
