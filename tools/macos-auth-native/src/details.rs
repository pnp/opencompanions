use crate::{Failure, http, native::Credential, now, snapshot};
use companion::{
    auth::Owner,
    files, graph,
    json::{self, Reader, Seen, push_string},
    people, persona, photos,
    token::Secret,
};
use std::ffi::{CStr, CString};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Organization,
    Files,
    Photo,
}

impl Section {
    pub fn name(self) -> &'static str {
        match self {
            Self::Organization => "organization",
            Self::Files => "files",
            Self::Photo => "photo",
        }
    }

    pub fn scopes(self) -> &'static CStr {
        match self {
            Self::Organization | Self::Photo => {
                c"https://graph.microsoft.com/User.Read https://graph.microsoft.com/User.Read.All"
            }
            Self::Files => {
                c"https://graph.microsoft.com/User.Read https://graph.microsoft.com/Sites.Read.All"
            }
        }
    }
}

pub struct Request {
    pub owner: Owner,
    person: String,
    address: String,
    directory_id: Option<String>,
}

impl Request {
    pub fn parse(bytes: &[u8]) -> Result<Self, json::Error> {
        if bytes.len() > 4096 {
            return Err(json::Error::ResponseTooLarge);
        }
        let mut reader = Reader::new(bytes)?;
        reader.begin_object()?;
        let mut seen = Seen::default();
        let mut directory_id = None;
        let mut values: [String; 4] = std::array::from_fn(|_| String::new());
        while let Some(name) = reader.member()? {
            if name == "directoryID" {
                seen.mark(4)?;
                directory_id = reader.optional_string()?;
                continue;
            }
            let index = match name.as_str() {
                "tenant" => 0,
                "owner" => 1,
                "personID" => 2,
                "address" => 3,
                _ => return Err(json::Error::Malformed),
            };
            seen.mark(u32::try_from(index).map_err(|_| json::Error::Malformed)?)?;
            values[index] = reader.string()?;
        }
        reader.finish()?;
        let [tenant, object, person, address] = values;
        if !people::stable_id(&person)
            || address.len() > 320
            || (directory_id.is_none() && persona::contact_query(&address).is_err())
        {
            return Err(json::Error::Malformed);
        }
        if let Some(id) = &directory_id {
            if id != &person || companion::auth::guid(id).is_err() {
                return Err(json::Error::Malformed);
            }
        }
        Ok(Self {
            owner: Owner::new(&tenant, &object).map_err(|_| json::Error::Malformed)?,
            person,
            address,
            directory_id,
        })
    }
}

fn status(error: Failure) -> &'static str {
    match (error.stage, error.code) {
        ("graph_http", 401) => "signInRequired",
        ("graph_http", 403) => "permissionRequired",
        ("graph_http", 404) => "notFound",
        ("graph_http", 429) => "throttled",
        _ => "failed",
    }
}

fn get(credential: &Credential, path: &str) -> Result<Secret, Failure> {
    credential.validate(now()?)?;
    let url = CString::new(format!("https://graph.microsoft.com{path}"))
        .map_err(|_| Failure::new("persona_path", 0))?;
    http::get(&url, &credential.token, 65_536)
}

fn malformed(_: json::Error) -> Failure {
    Failure::new("persona_response", 0)
}

fn directory_id(credential: &Credential, request: &Request) -> Result<String, Failure> {
    if let Some(id) = &request.directory_id {
        Ok(id.clone())
    } else {
        let path = persona::contact_query(&request.address).map_err(malformed)?;
        let body = get(credential, &path)?;
        Ok(persona::parse_contact_match(&body, &request.address)
            .map_err(malformed)?
            .ok_or(Failure::new("graph_http", 404))?
            .person
            .id)
    }
}

fn photo(credential: &Credential, request: &Request) -> Result<String, Failure> {
    let id = directory_id(credential, request)?;
    let path = photos::photo_path(&id)
        .ok_or(Failure::new("photo_identity", 0))?
        .replace("/48x48/", "/96x96/");
    credential.validate(now()?)?;
    let url = CString::new(format!("https://graph.microsoft.com{path}"))
        .map_err(|_| Failure::new("photo_path", 0))?;
    match http::get(&url, &credential.token, photos::MAX_PHOTO_BYTES) {
        Ok(bytes) => encode_photo(&bytes),
        Err(Failure {
            stage: "graph_http",
            code: 404,
            ..
        }) => Ok("{\"missing\":true}".into()),
        Err(error) => Err(error),
    }
}

fn encode_photo(bytes: &[u8]) -> Result<String, Failure> {
    if bytes.len() > photos::MAX_PHOTO_BYTES
        || !(bytes.starts_with(b"\xff\xd8\xff") || bytes.starts_with(b"\x89PNG\r\n\x1a\n"))
    {
        return Err(Failure::new("photo_response", 0));
    }
    let mut output = String::from("{\"missing\":false,\"hex\":\"");
    let digits = b"0123456789abcdef";
    for &byte in bytes {
        output.push(char::from(digits[usize::from(byte >> 4)]));
        output.push(char::from(digits[usize::from(byte & 15)]));
    }
    output.push_str("\"}");
    Ok(output)
}

fn organization(credential: &Credential, request: &Request) -> Result<String, Failure> {
    let id = directory_id(credential, request)?;
    let path = |suffix: &str, fields: &str| -> Result<String, Failure> {
        let mut path = persona::directory_path(&id, suffix).map_err(malformed)?;
        path.push_str(fields);
        Ok(path)
    };
    let manager = get(
        credential,
        &path(
            "/manager",
            "?$select=id,displayName,givenName,surname,jobTitle,mail,userPrincipalName",
        )?,
    );
    let manager = match manager {
        Ok(body) => persona::parse_contact(&body)
            .map(|c| Some(c.person))
            .map_err(malformed),
        Err(Failure {
            stage: "graph_http",
            code: 404,
            ..
        }) => Ok(None),
        Err(error) => Err(error),
    };
    let reports = get(
        credential,
        &path(
            "/directReports",
            "?$select=id,displayName,givenName,surname,jobTitle,mail,userPrincipalName&$top=20",
        )?,
    )
    .and_then(|body| persona::parse_members(&body).map_err(malformed));
    Ok(encode_organization(&manager, reports))
}

fn encode_organization(
    manager: &Result<Option<people::Person>, Failure>,
    reports: Result<persona::Members, Failure>,
) -> String {
    let mut output = String::from("{\"managerStatus\":");
    push_string(
        &mut output,
        manager
            .as_ref()
            .err()
            .map_or("ready", |error| status(*error)),
    );
    output.push_str(",\"manager\":");
    if let Ok(Some(person)) = &manager {
        snapshot::person(&mut output, person);
    } else {
        output.push_str("null");
    }
    snapshot::field(
        &mut output,
        "reportsStatus",
        reports
            .as_ref()
            .err()
            .map_or("ready", |error| status(*error)),
    );
    output.push_str(",\"reports\":[");
    if let Ok(reports) = &reports {
        for (index, person) in reports.people.iter().enumerate() {
            if index != 0 {
                output.push(',');
            }
            snapshot::person(&mut output, person);
        }
    }
    output.push_str("],\"more\":");
    output.push_str(if reports.is_ok_and(|value| value.more) {
        "true}"
    } else {
        "false}"
    });
    output
}

fn related_files(credential: &Credential, address: &str) -> Result<String, Failure> {
    let query = files::person_query(address).ok_or(Failure::new("persona_query", 0))?;
    let body = graph::files_search_body(&query, None, persona::MAX_ACTIVITY, false);
    credential.validate(now()?)?;
    let response = http::search(&credential.token, &body)?;
    let feed = files::parse_search(&response).map_err(malformed)?;
    Ok(encode_related_files(&feed))
}

fn encode_related_files(feed: &files::Feed) -> String {
    let mut output = String::from("{\"items\":[");
    for (index, file) in feed.files.iter().take(persona::MAX_ACTIVITY).enumerate() {
        if index != 0 {
            output.push(',');
        }
        output.push_str("{\"id\":");
        push_string(&mut output, &file.id);
        snapshot::field(&mut output, "name", &file.name);
        snapshot::field(
            &mut output,
            "iconAsset",
            files::icon_asset(&files::icon_extension(&file.name)),
        );
        snapshot::field(
            &mut output,
            "location",
            file.site.as_deref().unwrap_or_default(),
        );
        if let Some(link) = file.link.as_ref().filter(|link| link.is_sharepoint()) {
            snapshot::field(&mut output, "url", link.as_str());
        }
        output.push('}');
    }
    output.push_str("],\"more\":");
    output.push_str(
        if feed.partial || feed.files.len() > persona::MAX_ACTIVITY {
            "true}"
        } else {
            "false}"
        },
    );
    output
}

pub fn send(credential: &Credential, request: &Request, section: Section) -> Result<(), Failure> {
    if credential.owner != request.owner {
        return Err(Failure::new("persona_owner_mismatch", 0));
    }
    let result = match section {
        Section::Organization => organization(credential, request),
        Section::Files => related_files(credential, &request.address),
        Section::Photo => photo(credential, request),
    };
    let mut output = String::from("{\"version\":1,\"tenant\":");
    push_string(&mut output, credential.owner.tenant());
    snapshot::field(&mut output, "owner", credential.owner.object());
    snapshot::field(&mut output, "personID", &request.person);
    snapshot::field(&mut output, "address", &request.address);
    snapshot::field(&mut output, "section", section.name());
    output.push_str(",\"refreshed\":");
    output.push_str(&now()?.to_string());
    snapshot::field(
        &mut output,
        "status",
        result
            .as_ref()
            .err()
            .map_or("ready", |error| status(*error)),
    );
    if let Ok(data) = result {
        output.push(',');
        push_string(&mut output, section.name());
        output.push(':');
        output.push_str(&data);
    }
    output.push('}');
    snapshot::send_body(&Secret(output.into_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(address: &str) -> String {
        format!(
            r#"{{"tenant":"00000000-0000-4000-8000-000000000001","owner":"00000000-0000-4000-8000-000000000002","personID":"person-1","address":"{address}"}}"#
        )
    }

    #[test]
    fn requests_reject_missing_duplicate_or_query_injecting_fields() {
        assert!(Request::parse(request("alex@example.invalid").as_bytes()).is_ok());
        for input in [
            request("alex@example.invalid' OR 1=1"),
            request("alex%40example.invalid"),
            request("alex@example.invalid")
                .replace("\"personID\":", "\"owner\":\"duplicate\",\"personID\":"),
            request("alex@example.invalid").replace("person-1", ""),
            request("alex@example.invalid")
                .replace("00000000-0000-4000-8000-000000000001", "invalid"),
        ] {
            assert!(Request::parse(input.as_bytes()).is_err());
        }
    }

    #[test]
    fn directory_navigation_does_not_require_a_mailbox() {
        let id = "00000000-0000-4000-8000-000000000011";
        let value = request("").replace("person-1", id).replace(
            "\"address\":",
            &format!("\"directoryID\":\"{id}\",\"address\":"),
        );
        let parsed = Request::parse(value.as_bytes()).unwrap();
        assert_eq!(parsed.directory_id.as_deref(), Some(id));
        assert!(
            persona::directory_path(parsed.directory_id.as_deref().unwrap(), "/manager").is_ok()
        );
        assert!(Request::parse(value.replace(id, "invalid").as_bytes()).is_err());
        let mismatch = value.replacen(id, "00000000-0000-4000-8000-000000000099", 1);
        assert!(Request::parse(mismatch.as_bytes()).is_err());
    }

    #[test]
    fn photo_transport_is_bounded_and_only_encodes_image_signatures() {
        assert_eq!(
            encode_photo(b"\xff\xd8\xff\0").unwrap(),
            "{\"missing\":false,\"hex\":\"ffd8ff00\"}"
        );
        assert!(encode_photo(b"<html>not a photo</html>").is_err());
        let mut oversized = vec![0; photos::MAX_PHOTO_BYTES + 1];
        oversized[..3].copy_from_slice(b"\xff\xd8\xff");
        assert!(encode_photo(&oversized).is_err());
    }

    #[test]
    fn related_files_use_shared_artwork_mapping() {
        let fixture = include_str!("../../../fixtures/persona/files.json");
        for (name, asset) in [
            ("Project brief.DOCX", "docx"),
            ("Project brief.docm", "docx"),
            ("Project brief.unknown", "genericfile"),
            ("Project brief", "genericfile"),
        ] {
            let input = fixture.replace("Project brief.docx", name);
            let feed = files::parse_search(input.as_bytes()).unwrap();
            let output = encode_related_files(&feed);
            assert!(output.contains(&format!("\"iconAsset\":\"{asset}\"")));
            assert!(output.contains("\"url\":\"https://example.sharepoint.com/"));
            assert!(output.ends_with("],\"more\":false}"));
        }
    }

    #[test]
    fn organization_keeps_partial_results_and_distinguishes_empty_from_failure() {
        let reports =
            persona::parse_members(include_bytes!("../../../fixtures/persona/reports.json"))
                .unwrap();
        let output = encode_organization(&Err(Failure::new("graph_http", 403)), Ok(reports));
        assert!(output.contains("\"managerStatus\":\"permissionRequired\""));
        assert!(output.contains("\"reportsStatus\":\"ready\""));
        assert!(!output.contains("\"reports\":[]"));
        let empty = encode_organization(&Ok(None), Ok(persona::Members::default()));
        assert!(empty.contains("\"manager\":null"));
        assert!(empty.contains("\"managerStatus\":\"ready\""));
        assert!(empty.contains("\"reports\":[]"));
    }
}
