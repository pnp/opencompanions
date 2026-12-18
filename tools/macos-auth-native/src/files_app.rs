use crate::{
    Failure, configured_client, files_types::Filter, http, native, now, snapshot, workiq_probe,
};
use companion::{
    auth::Owner,
    files, graph,
    json::{self, Reader, Seen, push_string},
    people,
    text::is_display_control,
    token::Secret,
    url::{AllowedUrl, HttpsUrl, OfficeApp, OfficeUri},
};
use std::ffi::CStr;

const PAGE_SIZE: usize = 25;
const MAX_OFFSET: u32 = 2000;
const MAX_BYTES: usize = 262_144;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Search,
    Smart,
    Verify,
}

impl Mode {
    fn scopes(self) -> &'static CStr {
        match self {
            Self::Search => {
                c"https://graph.microsoft.com/User.Read https://graph.microsoft.com/Sites.Read.All"
            }
            Self::Smart => c"api://workiq.svc.cloud.microsoft/.default",
            Self::Verify => c"https://graph.microsoft.com/User.Read",
        }
    }

    fn source(self) -> &'static str {
        match self {
            Self::Search | Self::Verify => "graph",
            Self::Smart => "workiq",
        }
    }

    fn limit(self) -> usize {
        match self {
            Self::Search => PAGE_SIZE,
            Self::Smart => 8,
            Self::Verify => 0,
        }
    }
}

fn mode(arguments: &[String]) -> Result<Option<Mode>, Failure> {
    let selected = arguments
        .iter()
        .find_map(|argument| match argument.as_str() {
            "--files-search" => Some(Mode::Search),
            "--files-smart" => Some(Mode::Smart),
            "--files-verify" => Some(Mode::Verify),
            _ => None,
        });
    if selected.is_some() && arguments.len() != 1 {
        return Err(Failure::new("arguments", 0));
    }
    Ok(selected)
}

pub fn dispatch() -> Option<Result<(), Failure>> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    match mode(&arguments) {
        Ok(Some(mode)) => Some(run(mode)),
        Err(error) => Some(Err(error)),
        Ok(None) => {
            if arguments == ["--help"] {
                println!(
                    "Files app: --files-search, --files-people, --files-verify, or --files-smart \
                     (one explicitly submitted billable question). All modes require the host's \
                     private framed pipes."
                );
            }
            None
        }
    }
}

struct Request {
    query: String,
    kind: String,
    activity: String,
    people: Vec<String>,
    types: Filter,
    offset: u32,
    expected_owner: Option<Owner>,
    time_zone: String,
    utc_offset_minutes: i32,
}

impl Request {
    fn parse(bytes: &[u8], mode: Mode) -> Result<Self, json::Error> {
        if bytes.len() > 4096 {
            return Err(json::Error::ResponseTooLarge);
        }
        std::str::from_utf8(bytes).map_err(|_| json::Error::Malformed)?;
        let mut reader = Reader::new(bytes)?;
        let mut seen = Seen::default();
        let (mut query, mut kind, mut offset) = (None, None, None);
        let (mut tenant, mut owner) = (None, None);
        let (mut time_zone, mut utc_offset_minutes) = (None, None);
        let (mut types, mut show_all) = (None, None);
        let mut activity = String::from("related");
        let mut people = Vec::new();
        let mut identity_fields = 0;
        reader.begin_object()?;
        while let Some(name) = reader.member()? {
            let index = match name.as_str() {
                "query" => 0,
                "kind" => 1,
                "offset" => 2,
                "tenant" => 3,
                "owner" => 4,
                "timeZone" => 5,
                "utcOffsetMinutes" => 6,
                "activity" => 7,
                "people" => 8,
                "types" => 9,
                "showAll" => 10,
                _ => return Err(json::Error::Malformed),
            };
            seen.mark(index)?;
            match index {
                0 => query = Some(reader.string_bounded(2048)?),
                1 => kind = Some(reader.string_bounded(10)?),
                2 => offset = Some(reader.unsigned(MAX_OFFSET)?),
                3 => {
                    identity_fields += 1;
                    tenant = reader.optional_string()?;
                }
                4 => {
                    identity_fields += 1;
                    owner = reader.optional_string()?;
                }
                5 => time_zone = Some(reader.string_bounded(128)?),
                6 => {
                    utc_offset_minutes = Some(
                        std::str::from_utf8(reader.raw()?)
                            .map_err(|_| json::Error::Malformed)?
                            .parse::<i32>()
                            .map_err(|_| json::Error::Malformed)?,
                    );
                }
                7 => {
                    activity = reader.string_bounded(7)?;
                    if !matches!(
                        activity.as_str(),
                        "related" | "created" | "edited" | "shared" | "all"
                    ) {
                        return Err(json::Error::Malformed);
                    }
                }
                8 => people = parse_people(&mut reader)?,
                9 => types = Some(Filter::parse_types(&mut reader)?),
                _ => show_all = Some(reader.boolean()?),
            }
        }
        reader.finish()?;
        let (Some(query), Some(kind), Some(offset)) = (query, kind, offset) else {
            return Err(json::Error::Malformed);
        };
        if !matches!(identity_fields, 0 | 2) || query.chars().any(is_display_control) {
            return Err(json::Error::Malformed);
        }
        let (time_zone, utc_offset_minutes) = Self::parse_time_zone(time_zone, utc_offset_minutes)?;
        let types = Filter::new(&kind, types, show_all)?;
        let expected_owner = match (tenant, owner) {
            (None, None) => None,
            (Some(tenant), Some(owner)) => {
                Some(Owner::new(&tenant, &owner).map_err(|_| json::Error::Malformed)?)
            }
            _ => return Err(json::Error::Malformed),
        };
        let request = Self {
            query,
            kind,
            activity,
            people,
            types,
            offset,
            expected_owner,
            time_zone,
            utc_offset_minutes,
        };
        request.validate_mode(mode)?;
        Ok(request)
    }

    fn validate_mode(&self, mode: Mode) -> Result<(), json::Error> {
        if mode != Mode::Search
            && (self.activity != "related" || !self.people.is_empty() || !self.types.unrestricted())
        {
            return Err(json::Error::Malformed);
        }
        let invalid = match mode {
            Mode::Verify => {
                !self.query.is_empty()
                    || self.kind != "all"
                    || self.offset != 0
                    || self.expected_owner.is_none()
            }
            Mode::Smart => {
                self.offset != 0
                    || self.kind != "all"
                    || workiq_probe::prefixed(&self.query).is_err()
            }
            // Graph text is one literal phrase, never user-supplied KQL syntax.
            Mode::Search => self.query.contains(['"', '\\']),
        };
        if invalid {
            Err(json::Error::Malformed)
        } else {
            Ok(())
        }
    }

    fn parse_time_zone(
        time_zone: Option<String>,
        utc_offset_minutes: Option<i32>,
    ) -> Result<(String, i32), json::Error> {
        match (time_zone, utc_offset_minutes) {
            (None, None) => Ok(("UTC".into(), 0)),
            (Some(zone), Some(offset))
                if !zone.is_empty()
                    && !zone.chars().any(is_display_control)
                    && (-840..=840).contains(&offset) =>
            {
                Ok((zone, offset))
            }
            _ => Err(json::Error::Malformed),
        }
    }

    fn check_owner(&self, owner: Owner) -> Result<(), Failure> {
        if self
            .expected_owner
            .is_some_and(|expected| expected != owner)
        {
            Err(Failure::new("files_owner_mismatch", 0))
        } else {
            Ok(())
        }
    }
}

fn parse_people(reader: &mut Reader<'_>) -> Result<Vec<String>, json::Error> {
    let mut people: Vec<String> = Vec::new();
    reader.begin_array()?;
    while reader.item()? {
        if people.len() == 5 {
            return Err(json::Error::Malformed);
        }
        let person = reader.string_bounded(254)?;
        if !files::kql_address(&person)
            || people
                .iter()
                .any(|other| other.eq_ignore_ascii_case(&person))
        {
            return Err(json::Error::Malformed);
        }
        people.push(person);
    }
    Ok(people)
}

fn run(mode: Mode) -> Result<(), Failure> {
    let input = snapshot::begin_input(true)?;
    let request = Request::parse(&input, mode).map_err(|_| Failure::new("files_request", 0))?;
    let client = configured_client(std::env::var("OPENCOMPANION_AUTH_CLIENT_ID"))?;
    let credential = native::acquire(&client, mode.scopes())?;
    credential.validate(now()?)?;
    request.check_owner(credential.owner)?;
    let (documents, has_more) = match mode {
        Mode::Search => search(&credential, &request)?,
        Mode::Verify => {
            verified_address(&credential)?;
            (Vec::new(), false)
        }
        Mode::Smart => {
            let question = workiq_probe::prefixed(&request.query)?;
            let reply = workiq_probe::query_at(
                &credential,
                &question,
                &request.time_zone,
                request.utc_offset_minutes,
            )?;
            (smart_documents(&reply.text)?, false)
        }
    };
    credential.validate(now()?)?;
    let body = encode(
        &request,
        mode,
        credential.owner,
        now()?,
        &documents,
        has_more,
    )?;
    snapshot::send_body(&body)
}

fn account_address(body: &[u8], owner: Owner) -> Result<Option<String>, Failure> {
    let (object, address) =
        graph::parse_account(body).map_err(|_| Failure::new("files_account_response", 0))?;
    if Owner::new(owner.tenant(), &object).ok() != Some(owner) {
        return Err(Failure::new("files_owner_mismatch", 0));
    }
    Ok(address)
}

fn scope_query(
    request: &Request,
    owner: Owner,
    address: Option<&str>,
) -> Result<Option<String>, Failure> {
    let me = address.unwrap_or_default();
    let activity = match request.activity.as_str() {
        "created" => Some(files::Activity::Created),
        "edited" => Some(files::Activity::Edited),
        "shared" => Some(files::Activity::Shared),
        _ => None,
    };
    if request.people.is_empty() {
        return match activity {
            Some(activity) => files::my_activity_query(activity, me)
                .map(Some)
                .ok_or_else(|| Failure::new("files_account_address", 0)),
            None if request.activity == "all" => Ok(None),
            None => files::user_query(owner.object(), me)
                .map(Some)
                .ok_or_else(|| Failure::new("files_owner_mismatch", 0)),
        };
    }
    let mut clauses = Vec::with_capacity(request.people.len());
    for person in &request.people {
        let clause = match activity {
            Some(activity) => files::activity_query(activity, person, me),
            None => files::person_query(person),
        }
        .ok_or_else(|| Failure::new("files_account_address", 0))?;
        clauses.push(format!("({clause})"));
    }
    Ok(Some(clauses.join(" OR ")))
}

fn graph_query(
    request: &Request,
    owner: Owner,
    address: Option<&str>,
) -> Result<(String, bool), Failure> {
    let initial = request.query.trim().is_empty();
    let scope = scope_query(request, owner, address)?;
    let personal = scope.is_some() && request.people.is_empty();
    let query = if initial {
        "IsDocument:1".to_owned()
    } else {
        format!("\"{}\"", request.query.trim())
    };
    // The shared feed builder uses this template with a larger page. Keep its
    // identity restriction, but use the app's fixed 25-hit page and offset.
    let mut template = files::search_template("", scope.as_deref(), None, "");
    template.push_str(&request.types.clause());
    Ok((
        graph::files_search_page_body(
            &query,
            Some(&template),
            request.offset as usize,
            PAGE_SIZE,
            initial,
        ),
        personal,
    ))
}

fn verified_address(credential: &native::Credential) -> Result<Option<String>, Failure> {
    let account = http::get(
        c"https://graph.microsoft.com/v1.0/me?$select=id,mail,userPrincipalName",
        &credential.token,
        4096,
    )?;
    account_address(&account, credential.owner)
}

fn search(
    credential: &native::Credential,
    request: &Request,
) -> Result<(Vec<Document>, bool), Failure> {
    let address = verified_address(credential)?;
    search_page(request, credential.owner, address.as_deref(), |body| {
        credential.validate(now()?)?;
        http::files_search(&credential.token, body)
    })
}

fn search_page(
    request: &Request,
    owner: Owner,
    address: Option<&str>,
    fetch: impl FnOnce(&str) -> Result<Secret, Failure>,
) -> Result<(Vec<Document>, bool), Failure> {
    if request.types.empty() {
        return Ok((Vec::new(), false));
    }
    let (body, personal) = graph_query(request, owner, address)?;
    let response = fetch(&body)?;
    graph_documents(&response, personal, request.offset)
}

#[derive(Clone)]
struct Document {
    id: String,
    name: String,
    location: String,
    web: String,
    reason: String,
    modified: Option<String>,
    modified_by: Option<String>,
}

fn graph_documents(
    body: &[u8],
    personal: bool,
    offset: u32,
) -> Result<(Vec<Document>, bool), Failure> {
    let feed = files::parse_search(body).map_err(|_| Failure::new("files_response", 0))?;
    if feed.hit_count > PAGE_SIZE {
        return Err(Failure::new("files_response", 0));
    }
    let documents = feed
        .files
        .iter()
        .filter_map(|file| {
            let web = file.link.as_ref()?.as_str();
            safe_link(web)?;
            Some(Document {
                id: if people::stable_id(&file.id) {
                    file.id.clone()
                } else {
                    stable_id(web)
                },
                name: file.name.clone(),
                location: file.location().unwrap_or_default().into(),
                web: web.into(),
                reason: if personal {
                    "Related to your account"
                } else {
                    "Search result"
                }
                .into(),
                modified: file.modified.map(|modified| format!("{}Z", modified.iso())),
                modified_by: file.modifier.clone(),
            })
        })
        .collect();
    Ok((documents, feed.partial && offset < MAX_OFFSET))
}

fn smart_documents(text: &str) -> Result<Vec<Document>, Failure> {
    let candidates =
        workiq_probe::app_candidates(text).map_err(|_| Failure::new("workiq_file_schema", 0))?;
    Ok(candidates
        .into_iter()
        .filter_map(|candidate| {
            safe_link(&candidate.url)?;
            let location = HttpsUrl::new(&candidate.url).ok()?.host().to_owned();
            Some(Document {
                id: candidate.id(),
                name: candidate.title,
                location,
                web: candidate.url,
                reason: format!("AI candidate — {}", candidate.reason),
                modified: None,
                modified_by: None,
            })
        })
        .collect())
}

fn safe_link(web: &str) -> Option<AllowedUrl> {
    HttpsUrl::new(web).ok()?;
    let allowed = AllowedUrl::new(web).ok()?;
    allowed.is_sharepoint().then_some(allowed)
}

fn stable_id(web: &str) -> String {
    companion::files_smart::url_id(web)
}

fn exact_field(output: &mut String, name: &str, value: &str) {
    output.push(',');
    push_string(output, name);
    output.push(':');
    push_string(output, value);
}

fn encode(
    request: &Request,
    mode: Mode,
    owner: Owner,
    refreshed: u64,
    documents: &[Document],
    has_more: bool,
) -> Result<Secret, Failure> {
    if documents.len() > mode.limit() {
        return Err(Failure::new("files_response_limit", 0));
    }
    let mut output = String::from("{\"version\":1,\"tenant\":");
    push_string(&mut output, owner.tenant());
    exact_field(&mut output, "owner", owner.object());
    output.push_str(",\"refreshed\":");
    output.push_str(&refreshed.to_string());
    exact_field(&mut output, "query", &request.query);
    exact_field(&mut output, "kind", &request.kind);
    request.types.encode(&mut output);
    exact_field(&mut output, "activity", &request.activity);
    output.push_str(",\"people\":[");
    for (index, person) in request.people.iter().enumerate() {
        if index != 0 {
            output.push(',');
        }
        push_string(&mut output, person);
    }
    output.push(']');
    output.push_str(",\"offset\":");
    output.push_str(&request.offset.to_string());
    exact_field(&mut output, "source", mode.source());
    output.push_str(if has_more {
        ",\"more\":true,\"files\":["
    } else {
        ",\"more\":false,\"files\":["
    });
    let mut first = true;
    for document in documents {
        let name = companion::text::neutralize(&document.name);
        if name.len() > 4096 {
            continue;
        }
        let Some(link) = safe_link(&document.web) else {
            continue;
        };
        if !first {
            output.push(',');
        }
        first = false;
        output.push_str("{\"id\":");
        push_string(&mut output, &document.id);
        exact_field(&mut output, "name", &name);
        exact_field(
            &mut output,
            "filterType",
            crate::files_types::document_type(&document.name),
        );
        exact_field(
            &mut output,
            "iconAsset",
            files::icon_asset(&files::icon_extension(&document.name)),
        );
        if let Some(modified) = &document.modified {
            exact_field(&mut output, "modified", modified);
        }
        if let Some(modified_by) = &document.modified_by {
            snapshot::field(&mut output, "modifiedBy", modified_by);
        }
        snapshot::field(&mut output, "location", &document.location);
        exact_field(&mut output, "webURL", &document.web);
        let office = OfficeUri::new(&link, &document.name)
            .ok()
            .filter(|_| link.as_str() == document.web);
        output.push_str(",\"officeURL\":");
        if let Some(office) = &office {
            push_string(&mut output, office.as_str());
        } else {
            output.push_str("null");
        }
        output.push_str(",\"officeApp\":");
        if let Some(office) = office {
            push_string(
                &mut output,
                match office.app() {
                    OfficeApp::Word => "word",
                    OfficeApp::Excel => "excel",
                    OfficeApp::PowerPoint => "powerpoint",
                },
            );
        } else {
            output.push_str("null");
        }
        snapshot::field(&mut output, "reason", &document.reason);
        output.push('}');
        if output.len() > MAX_BYTES - 2 {
            return Err(Failure::new("files_response_limit", 0));
        }
    }
    output.push_str("]}");
    Ok(Secret(output.into_bytes()))
}

#[cfg(test)]
#[path = "files_app_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "files_types_tests.rs"]
mod type_tests;
