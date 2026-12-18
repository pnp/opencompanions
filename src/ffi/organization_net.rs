//! Graph adapter for bounded organization requests from the safe component.

use companion::organization::{Page, Relationship, Request, Response};
use companion::persona::{self, Data};

use super::{Box, Cause, DIRECTORY_SCOPES, Outcome, Session};

const FIELDS: &str = "?$select=id,displayName,givenName,surname,jobTitle,mail,userPrincipalName";

pub(in super::super) fn load(
    directory: Option<&[u16]>,
    generation: u32,
    request: Request,
) -> Outcome {
    let result =
        Session::open(directory, &DIRECTORY_SCOPES).and_then(|session| fetch(&session, &request));
    Outcome::Persona(
        generation,
        Box::new(Data::OrganizationUpdate(request, result)),
    )
}

fn fetch(session: &Session<'_>, request: &Request) -> Result<Response, Cause> {
    if matches!(
        request.relationship,
        Relationship::Manager | Relationship::Ancestor
    ) {
        let mut path =
            persona::directory_path(&request.target, "/manager").map_err(|_| Cause::Malformed)?;
        path.push_str(FIELDS);
        return match session.fetch(&path, None, None) {
            Ok(body) => persona::parse_contact(&body)
                .map(|contact| Response::Manager(Some(contact.person)))
                .map_err(|_| Cause::Malformed),
            Err(Cause::Http(404)) => Ok(Response::Manager(None)),
            Err(cause) => Err(cause),
        };
    }
    let mut path =
        persona::directory_path(&request.target, "/directReports").map_err(|_| Cause::Malformed)?;
    let path = if let Some(next) = &request.continuation {
        next.path(&request.target).ok_or(Cause::Malformed)?
    } else {
        path.push_str(FIELDS);
        path.push_str("&$top=20");
        &path
    };
    let body = session.fetch(path, None, None)?;
    Page::parse(&body, &request.target)
        .map(Response::People)
        .map_err(|_| Cause::Malformed)
}

pub(in super::super) fn home_path(object: &str) -> Result<alloc::string::String, Cause> {
    let mut path = persona::directory_path(object, "").map_err(|_| Cause::Malformed)?;
    path.push_str("?$select=");
    path.push_str(persona::CONTACT_FIELDS);
    Ok(path)
}

pub(in super::super) fn home(directory: Option<&[u16]>, generation: u32, object: &str) -> Outcome {
    let result = home_path(object).and_then(|path| {
        let session = Session::open(directory, &DIRECTORY_SCOPES)?;
        let body = session.fetch(&path, None, None)?;
        let contact = persona::parse_contact(&body).map_err(|_| Cause::Malformed)?;
        if !contact.person.id.eq_ignore_ascii_case(object) {
            return Err(Cause::Malformed);
        }
        Ok(contact)
    });
    Outcome::OrganizationHome(generation, Box::new(result))
}
