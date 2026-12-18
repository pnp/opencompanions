use alloc::boxed::Box;
use alloc::string::String;

use companion::files;
use companion::graph::{self, Cause};
use companion::persona::{self, Data, Organization, Section};

use super::net::Session;
use super::people_net::Outcome;

#[path = "organization_net.rs"]
pub(super) mod organization;

const DIRECTORY_SCOPES: [&str; 1] = ["User.Read.All"];

pub(super) fn load(
    directory: Option<&[u16]>,
    generation: u32,
    section: Section,
    address: &str,
    directory_id: Option<&str>,
) -> Outcome {
    let scopes = match section {
        Section::Overview | Section::Organization => &DIRECTORY_SCOPES[..],
        Section::Files => &graph::FILES_SCOPES,
    };
    let session = if directory_id.is_some_and(companion::photos::object_id)
        || (files::kql_address(address) && !address.contains('%'))
    {
        Session::open(directory, scopes)
    } else {
        Err(Cause::Malformed)
    };
    let data = match session {
        Ok(session) => match section {
            Section::Overview => Data::Contact(contact(&session, address)),
            Section::Organization => Data::Organization(
                directory_id
                    .map(String::from)
                    .map_or_else(
                        || contact(&session, address).map(|contact| contact.person.id),
                        Ok,
                    )
                    .and_then(|id| organization(&session, &id)),
            ),
            Section::Files => Data::Files(related_files(&session, address)),
        },
        Err(cause) => Data::failed(section, cause),
    };
    Outcome::Persona(generation, Box::new(data))
}

fn path(address: &str, suffix: &str, fields: &str) -> Result<String, Cause> {
    let mut path = persona::directory_path(address, suffix).map_err(|_| Cause::Malformed)?;
    path.push_str(fields);
    Ok(path)
}

fn contact(session: &Session<'_>, address: &str) -> Result<persona::Contact, Cause> {
    let path = persona::contact_query(address).map_err(|_| Cause::Malformed)?;
    let response = session.fetch(&path, None, None)?;
    persona::parse_contact_match(&response, address)
        .map_err(|_| Cause::Malformed)?
        .ok_or(Cause::Http(404))
}

fn organization(session: &Session<'_>, address: &str) -> Result<Organization, Cause> {
    let manager = path(
        address,
        "/manager",
        "?$select=id,displayName,givenName,surname,jobTitle,mail,userPrincipalName",
    )?;
    let reports = path(
        address,
        "/directReports",
        "?$select=id,displayName,givenName,surname,jobTitle,mail,userPrincipalName&$top=20",
    )?;
    let manager = match session.fetch(&manager, None, None) {
        Ok(response) => persona::parse_contact(&response)
            .map(|contact| Some(contact.person))
            .map_err(|_| Cause::Malformed),
        Err(Cause::Http(404)) => Ok(None),
        Err(cause) => Err(cause),
    };
    let reports = session.fetch(&reports, None, None).and_then(|response| {
        companion::organization::Page::parse(&response, address).map_err(|_| Cause::Malformed)
    });
    Organization::start(address, manager, reports)
}

fn related_files(session: &Session<'_>, address: &str) -> Result<files::Feed, Cause> {
    let query = files::person_query(address).ok_or(Cause::Malformed)?;
    let body = graph::files_search_body(&query, None, persona::MAX_ACTIVITY, false);
    let response = session.fetch(graph::SEARCH_PATH, None, Some(body.as_bytes()))?;
    let mut feed = files::parse_search(&response).map_err(|_| Cause::Malformed)?;
    feed.files.truncate(persona::MAX_ACTIVITY);
    Ok(feed)
}

#[cfg(any(test, debug_assertions))]
pub(super) fn sample(section: Section, person: &companion::people::Person) -> Data {
    match section {
        Section::Overview => Data::Contact(
            persona::parse_contact(include_bytes!(r"..\..\fixtures\persona\contact.json"))
                .map(|mut contact| {
                    contact.person = person.clone();
                    contact
                })
                .map_err(|_| Cause::Malformed),
        ),
        Section::Organization => Data::Organization(Ok(Organization {
            manager: persona::parse_contact(include_bytes!(r"..\..\fixtures\persona\manager.json"))
                .map(|contact| Some(contact.person))
                .map_err(|_| Cause::Malformed),
            reports: persona::parse_members(include_bytes!(r"..\..\fixtures\persona\reports.json"))
                .map_err(|_| Cause::Malformed),
            ..Organization::default()
        })),
        Section::Files => Data::Files(
            files::parse_search(include_bytes!(r"..\..\fixtures\persona\files.json"))
                .map_err(|_| Cause::Malformed),
        ),
    }
}
