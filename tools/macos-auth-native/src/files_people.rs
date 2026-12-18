use crate::{Failure, configured_client, http, native, now, snapshot};
use companion::{
    auth::{self, Owner},
    files, graph,
    json::{self, Reader, Seen, push_string},
    people,
    text::{is_display_control, neutralize},
    token::Secret,
};

const SCOPES: &std::ffi::CStr =
    c"https://graph.microsoft.com/User.Read https://graph.microsoft.com/People.Read";

fn selected(arguments: &[String]) -> Result<bool, Failure> {
    let selected = arguments
        .iter()
        .any(|argument| argument == "--files-people");
    if selected && arguments.len() != 1 {
        return Err(Failure::new("arguments", 0));
    }
    Ok(selected)
}

pub fn dispatch() -> Option<Result<(), Failure>> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    match selected(&arguments) {
        Ok(true) => Some(run()),
        Ok(false) => None,
        Err(error) => Some(Err(error)),
    }
}

struct Request {
    query: String,
    owner: Owner,
}

impl Request {
    fn parse(bytes: &[u8]) -> Result<Self, json::Error> {
        if bytes.len() > 4096 {
            return Err(json::Error::ResponseTooLarge);
        }
        std::str::from_utf8(bytes).map_err(|_| json::Error::Malformed)?;
        let mut reader = Reader::new(bytes)?;
        let mut seen = Seen::default();
        let (mut query, mut tenant, mut owner) = (None, None, None);
        reader.begin_object()?;
        while let Some(name) = reader.member()? {
            let (index, field, limit) = match name.as_str() {
                "query" => (0, &mut query, 256),
                "tenant" => (1, &mut tenant, 36),
                "owner" => (2, &mut owner, 36),
                _ => return Err(json::Error::Malformed),
            };
            seen.mark(index)?;
            *field = Some(reader.string_bounded(limit)?);
        }
        reader.finish()?;
        let (Some(query), Some(tenant), Some(owner)) = (query, tenant, owner) else {
            return Err(json::Error::Malformed);
        };
        if query.trim().chars().count() < 2 || query.chars().any(is_display_control) {
            return Err(json::Error::Malformed);
        }
        let owner = Owner::new(&tenant, &owner).map_err(|_| json::Error::Malformed)?;
        Ok(Self { query, owner })
    }

    fn check_owner(&self, owner: Owner) -> Result<(), Failure> {
        if self.owner != owner {
            return Err(Failure::new("files_owner_mismatch", 0));
        }
        Ok(())
    }

    fn check_account(&self, body: &[u8]) -> Result<(), Failure> {
        let object =
            auth::graph_object(body).map_err(|_| Failure::new("files_people_response", 0))?;
        if object != self.owner.object() {
            return Err(Failure::new("files_owner_mismatch", 0));
        }
        Ok(())
    }
}

fn run() -> Result<(), Failure> {
    let input = snapshot::begin_input(true)?;
    let request = Request::parse(&input).map_err(|_| Failure::new("files_people_request", 0))?;
    let client = configured_client(std::env::var("OPENCOMPANION_AUTH_CLIENT_ID"))?;
    let credential = native::acquire(&client, SCOPES)?;
    credential.validate(now()?)?;
    request.check_owner(credential.owner)?;
    let account = http::get(
        c"https://graph.microsoft.com/v1.0/me?$select=id",
        &credential.token,
        4096,
    )?;
    request.check_account(&account)?;
    credential.validate(now()?)?;
    let body = graph::person_search_body(&request.query);
    let response = http::search(&credential.token, &body)?;
    credential.validate(now()?)?;
    snapshot::send_body(&encode(&request, &response)?)
}

fn encode(request: &Request, response: &[u8]) -> Result<Secret, Failure> {
    let people = people::parse_person_search(response)
        .map_err(|_| Failure::new("files_people_response", 0))?;
    if people.len() > snapshot::MAX_PEOPLE {
        return Err(Failure::new("files_people_response", 0));
    }
    let mut output = String::from("{\"version\":1,\"tenant\":");
    push_string(&mut output, request.owner.tenant());
    snapshot::field(&mut output, "owner", request.owner.object());
    output.push_str(",\"query\":");
    push_string(&mut output, &request.query);
    output.push_str(",\"people\":[");
    let mut first = true;
    for person in people {
        let name = neutralize(person.display_name());
        if name.len() > 1024 || !files::kql_address(&person.email) {
            continue;
        }
        if !first {
            output.push(',');
        }
        first = false;
        output.push_str("{\"id\":");
        push_string(&mut output, &person.id);
        snapshot::field(&mut output, "name", &name);
        snapshot::field(&mut output, "email", &person.email);
        output.push('}');
    }
    output.push_str("]}");
    if output.len() > 262_144 {
        return Err(Failure::new("files_people_response", 0));
    }
    Ok(Secret(output.into_bytes()))
}

#[cfg(test)]
#[path = "files_people_tests.rs"]
mod tests;
