use crate::{
    Failure,
    calendar_request::{Mode, Request},
    calendar_wire, configured_client, http, native, now, people_verify, snapshot,
};
use companion::{
    calendar::{self, Calendar},
    graph,
    token::Secret,
};
use std::ffi::CString;

// Large meetings need the parser's full bounded page budget.
const PAGE_BYTES: usize = companion::json::MAX_RESPONSE_BYTES;
const INITIAL_PAGE_SIZE: usize = 25;
const MAX_REQUESTS: usize = 200;
// This fixed grant is explicitly approved; Calendar requests remain GET-only.
const SCOPES: &std::ffi::CStr =
    c"https://graph.microsoft.com/User.Read https://graph.microsoft.com/Calendars.ReadWrite";

pub fn dispatch() -> Option<Result<(), Failure>> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    match Mode::select(&arguments) {
        Ok(Some(Mode::Window)) => Some(run()),
        Err(error) => Some(Err(error)),
        Ok(None) => {
            if arguments == ["--help"] {
                println!(
                    "Calendar app: --calendar-window. \
                     Requires private framed pipes; --verify-owner verifies ownership only."
                );
            }
            None
        }
    }
}

fn run() -> Result<(), Failure> {
    let input = snapshot::begin_input(true)?;
    let request = Request::parse(&input).map_err(|_| Failure::new("calendar_request", 0))?;
    let client = configured_client(std::env::var("OPENCOMPANION_AUTH_CLIENT_ID"))?;
    let credential = native::acquire(&client, SCOPES)?;
    credential.validate(now()?)?;
    request.check_owner(credential.owner)?;
    let owner = http::get(
        c"https://graph.microsoft.com/v1.0/me?$select=id",
        &credential.token,
        4096,
    )?;
    people_verify::check_graph_owner(credential.owner, &owner)?;
    let calendar = window(&request, |path| {
        credential.validate(now()?)?;
        let url = CString::new(format!("{}{path}", graph::resource()))
            .map_err(|_| Failure::new("calendar_next_link", 0))?;
        http::calendar_view(&url, &credential.token, PAGE_BYTES)
    })?;
    credential.validate(now()?)?;
    let body = calendar_wire::encode(&request, credential.owner, now()?, &calendar)?;
    snapshot::send_bounded_body(&body, calendar_wire::MAX_BYTES)
}

fn empty() -> Calendar {
    Calendar {
        events: Vec::new(),
        first_page_only: false,
        cached_at: None,
        response_schema: false,
        categories_complete: false,
    }
}

fn window(
    request: &Request,
    mut fetch: impl FnMut(&str) -> Result<Secret, Failure>,
) -> Result<Calendar, Failure> {
    let mut size = INITIAL_PAGE_SIZE;
    // Include the successful Graph /me verification in the request budget.
    let mut requests = 1;
    'restart: loop {
        // A smaller page restarts the full range. No incomplete generation escapes.
        let mut calendar = empty();
        let mut path = graph::calendar_view_path(request.start_utc, request.end_utc, size);
        loop {
            if requests == MAX_REQUESTS {
                return Err(Failure::new("calendar_page_limit", 0));
            }
            requests += 1;
            let body = match fetch(&path).and_then(|body| {
                if body.len() > PAGE_BYTES {
                    Err(Failure::new("http_response_too_large", 0))
                } else {
                    Ok(body)
                }
            }) {
                Ok(body) => body,
                Err(error) if error.stage == "http_response_too_large" => {
                    if let Some(smaller) = graph::smaller_page_size(size) {
                        size = smaller;
                        continue 'restart;
                    }
                    return Err(error);
                }
                Err(error) => return Err(error),
            };
            let (page, next) = calendar::parse_view_page(&body, &calendar::from_utc(Some))
                .map_err(|_| Failure::new("calendar_response", 0))?;
            calendar
                .append_page(page)
                .map_err(|_| Failure::new("calendar_event_limit", 0))?;
            let Some(next) = next else {
                return Ok(calendar);
            };
            // The core parser already validated the absolute next link. Validate again
            // at the adapter boundary before the fixed-origin transport receives a path.
            path = graph::calendar_view_link(&format!("{}{next}", graph::resource()))
                .ok_or(Failure::new("calendar_next_link", 0))?;
        }
    }
}

#[cfg(test)]
#[path = "calendar_app_tests.rs"]
mod tests;
