mod aadsts;
#[cfg(feature = "calendar-app")]
mod calendar_app;
#[cfg(feature = "calendar-app")]
mod calendar_request;
#[cfg(feature = "calendar-app")]
mod calendar_wire;
mod details;
#[cfg(feature = "files-app")]
mod files_app;
#[cfg(feature = "files-app")]
mod files_people;
#[cfg(feature = "files-app")]
mod files_types;
mod http;
mod native;
mod people_verify;
mod snapshot;
#[cfg(feature = "workiq-probe")]
mod workiq_probe;

use companion::{auth, people};
use std::{
    env::VarError,
    ffi::CString,
    process::ExitCode,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const MAC_CLIENT_ID: &str = "7acd1687-fdfb-43f1-814d-f3e8bb8d604a";

#[derive(Clone, Copy, Debug)]
struct Failure {
    stage: &'static str,
    code: i64,
    aadsts: Option<u32>,
}

impl Failure {
    const fn new(stage: &'static str, code: i64) -> Self {
        Self {
            stage,
            code,
            aadsts: None,
        }
    }
}

fn now() -> Result<u64, Failure> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_secs())
        .map_err(|_| Failure::new("clock", 0))
}

fn configured_client(value: Result<String, VarError>) -> Result<CString, Failure> {
    let client = match value {
        Ok(value) => value,
        Err(VarError::NotPresent) => MAC_CLIENT_ID.to_owned(),
        Err(VarError::NotUnicode(_)) => {
            return Err(Failure::new("invalid_client_configuration", 0));
        }
    };
    auth::guid(&client).map_err(|_| Failure::new("invalid_client_configuration", 0))?;
    CString::new(client).map_err(|_| Failure::new("invalid_client_configuration", 0))
}

fn run(started: Instant) -> Result<(), Failure> {
    #[cfg(feature = "calendar-app")]
    if let Some(result) = calendar_app::dispatch() {
        return result;
    }
    #[cfg(feature = "files-app")]
    if let Some(result) = files_people::dispatch() {
        return result;
    }
    #[cfg(feature = "files-app")]
    if let Some(result) = files_app::dispatch() {
        return result;
    }
    #[cfg(feature = "workiq-probe")]
    if let Some(result) = workiq_probe::dispatch(started) {
        return result;
    }
    run_people(started)
}

fn run_people(started: Instant) -> Result<(), Failure> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let verify_only = people_verify::selected(&arguments)?;
    let mut read_people = false;
    let mut people_scopes = false;
    let mut snapshot_mode = false;
    let mut accounts_mode = false;
    let mut token_stdin = false;
    let mut detail_section = None;
    for argument in &arguments {
        match argument.as_str() {
            "--people-verify" | "--verify-owner" => snapshot_mode = true,
            "--people" => read_people = true,
            "--people-scopes" => {
                people_scopes = true;
                read_people = true;
            }
            "--snapshot" => {
                snapshot_mode = true;
                people_scopes = true;
                read_people = true;
            }
            "--accounts" => {
                if accounts_mode {
                    return Err(Failure::new("arguments", 0));
                }
                accounts_mode = true;
            }
            "--token-stdin" => {
                if token_stdin {
                    return Err(Failure::new("arguments", 0));
                }
                token_stdin = true;
            }
            "--organization" | "--files" | "--photo" => {
                if detail_section.is_some() {
                    return Err(Failure::new("arguments", 0));
                }
                detail_section = Some(match argument.as_str() {
                    "--organization" => details::Section::Organization,
                    "--files" => details::Section::Files,
                    _ => details::Section::Photo,
                });
            }
            "--help" => {
                println!(
                    "Usage: companion-auth-macos [--people|--people-scopes|--snapshot|--people-verify|--verify-owner|--accounts|--organization|--files|--photo] [--token-stdin]\n\
                     Uses the built-in Mac client; OPENCOMPANION_AUTH_CLIENT_ID overrides it.\n\
                     Default is the silent Company Portal broker; --token-stdin reads a host-supplied token over private pipes.\n\
                     Snapshot, account-discovery and detail modes require the host's private pipes."
                );
                return Ok(());
            }
            _ => return Err(Failure::new("arguments", 0)),
        }
    }
    if !valid_arguments(&arguments) {
        return Err(Failure::new("arguments", 0));
    }
    if accounts_mode {
        snapshot::begin()?;
        let client = configured_client(std::env::var("OPENCOMPANION_AUTH_CLIENT_ID"))?;
        let accounts = native::discover_accounts(&client)?;
        return snapshot::send_accounts(&accounts);
    }
    let (supplied, detail_request) = if detail_section.is_some() {
        let (supplied, bytes) = snapshot::begin_with_options(token_stdin, true)?;
        let request =
            details::Request::parse(&bytes).map_err(|_| Failure::new("persona_request", 0))?;
        (supplied, Some(request))
    } else if snapshot_mode {
        let (supplied, _) = snapshot::begin_with_options(token_stdin, false)?;
        (supplied, None)
    } else {
        (None, None)
    };
    let credential = if let Some((token, expires)) = supplied {
        native::Credential::from_token(token, now()?, expires)?
    } else {
        let client = configured_client(std::env::var("OPENCOMPANION_AUTH_CLIENT_ID"))?;
        let scopes = if verify_only {
            c"https://graph.microsoft.com/User.Read"
        } else if let Some(section) = detail_section {
            section.scopes()
        } else if people_scopes {
            c"https://graph.microsoft.com/User.Read https://graph.microsoft.com/People.Read"
        } else {
            c"https://graph.microsoft.com/.default"
        };
        native::acquire(&client, scopes)?
    };
    read_people_data(
        &credential,
        detail_request.zip(detail_section),
        snapshot_mode,
        read_people,
        verify_only,
        started,
    )
}

fn read_people_data(
    credential: &native::Credential,
    detail: Option<(details::Request, details::Section)>,
    snapshot_mode: bool,
    read_people: bool,
    verify_only: bool,
    started: Instant,
) -> Result<(), Failure> {
    if !snapshot_mode && detail.is_none() {
        println!(
            "{{\"stage\":\"native_token_acquired\",\"elapsed_ms\":{}}}",
            started.elapsed().as_millis()
        );
    }
    credential.validate(now()?)?;
    if detail
        .as_ref()
        .is_some_and(|(request, _)| request.owner != credential.owner)
    {
        return Err(Failure::new("persona_owner_mismatch", 0));
    }
    let body = http::get(
        c"https://graph.microsoft.com/v1.0/me?$select=id",
        &credential.token,
        4096,
    )?;
    people_verify::check_graph_owner(credential.owner, &body)?;
    if verify_only {
        credential.validate(now()?)?;
        return snapshot::send(credential.owner, now()?, &[]);
    }
    if let Some((request, section)) = detail {
        return details::send(credential, &request, section);
    }
    if !snapshot_mode {
        println!(
            "{{\"stage\":\"graph_owner_verified\",\"elapsed_ms\":{}}}",
            started.elapsed().as_millis()
        );
    }
    if read_people {
        fetch_people(credential, snapshot_mode, started)?;
    }
    Ok(())
}

fn valid_arguments(arguments: &[String]) -> bool {
    let has = |flag| arguments.iter().any(|value| value == flag);
    let accounts_mode = has("--accounts");
    let token_stdin = has("--token-stdin");
    let snapshot_mode = has("--snapshot") || has("--people-verify") || has("--verify-owner");
    let read_people = has("--people") || has("--people-scopes") || has("--snapshot");
    let has_detail = has("--organization") || has("--files") || has("--photo");
    if accounts_mode {
        return !token_stdin && !snapshot_mode && !read_people && !has_detail;
    }
    if has_detail && read_people {
        return false;
    }
    if token_stdin && !snapshot_mode && !has_detail {
        return false;
    }
    true
}

fn fetch_people(
    credential: &native::Credential,
    snapshot_mode: bool,
    started: Instant,
) -> Result<(), Failure> {
    credential.validate(now()?)?;
    let path = if snapshot_mode {
        c"https://graph.microsoft.com/v1.0/me/people?$top=25&$select=id,displayName,givenName,surname,jobTitle,department,officeLocation,scoredEmailAddresses,personType"
    } else {
        c"https://graph.microsoft.com/v1.0/me/people?$top=3&$select=id,displayName,givenName,surname,jobTitle,department,officeLocation,scoredEmailAddresses,personType"
    };
    let body = http::get(path, &credential.token, 65_536)?;
    let (people, _) =
        people::parse_people_page(&body).map_err(|_| Failure::new("people_response", 0))?;
    if people.len()
        > if snapshot_mode {
            snapshot::MAX_PEOPLE
        } else {
            3
        }
    {
        return Err(Failure::new("people_response", 0));
    }
    if snapshot_mode {
        snapshot::send(credential.owner, now()?, &people)?;
    } else {
        println!(
            "{{\"stage\":\"graph_people_read\",\"count\":{},\"elapsed_ms\":{}}}",
            people.len(),
            started.elapsed().as_millis()
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    let started = Instant::now();
    let deadline_seconds = 90;
    #[cfg(feature = "files-app")]
    let deadline_seconds = if std::env::args().skip(1).eq(["--files-smart"]) {
        360
    } else {
        deadline_seconds
    };
    #[cfg(feature = "workiq-probe")]
    let deadline_seconds = if std::env::args().skip(1).eq(["--workiq-files"])
        || std::env::args().skip(1).eq(["--workiq-question"])
    {
        360
    } else {
        deadline_seconds
    };
    let (finished, receiver) = std::sync::mpsc::channel();
    let watchdog = std::thread::Builder::new()
        .name("auth-deadline".into())
        .spawn(move || {
            if receiver
                .recv_timeout(std::time::Duration::from_secs(deadline_seconds))
                .is_err()
            {
                native::terminate(124);
            }
        });
    let Ok(watchdog) = watchdog else {
        eprintln!("{{\"stage\":\"watchdog_unavailable\"}}");
        return ExitCode::from(2);
    };
    let result = run(started);
    let _ = finished.send(());
    let _ = watchdog.join();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            let aadsts = failure
                .aadsts
                .map(|code| format!(",\"aadsts\":{code}"))
                .unwrap_or_default();
            eprintln!(
                "{{\"stage\":\"{}\",\"code\":{},\"elapsed_ms\":{}{aadsts}}}",
                failure.stage,
                failure.code,
                started.elapsed().as_millis()
            );
            ExitCode::from(
                if failure.stage.starts_with("graph")
                    || failure.stage.starts_with("http")
                    || failure.stage.starts_with("people")
                {
                    3
                } else {
                    2
                },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};

    #[test]
    fn client_defaults_only_when_the_override_is_absent() {
        assert_eq!(
            configured_client(Err(VarError::NotPresent))
                .unwrap()
                .to_bytes(),
            MAC_CLIENT_ID.as_bytes()
        );
        let other = "00000000-0000-4000-8000-000000000001";
        assert_eq!(
            configured_client(Ok(other.into())).unwrap().to_bytes(),
            other.as_bytes()
        );
    }

    #[test]
    fn malformed_overrides_do_not_fall_back_to_the_default() {
        for value in ["", "invalid", "00000000-0000-0000-0000-000000000000"] {
            assert!(configured_client(Ok(value.into())).is_err());
        }
        assert!(
            configured_client(Err(VarError::NotUnicode(OsString::from_vec(vec![0xff])))).is_err()
        );
    }

    #[test]
    fn argument_combinations_enforce_private_pipe_modes() {
        for flags in [
            vec!["--accounts"],
            vec!["--snapshot", "--token-stdin"],
            vec!["--photo", "--token-stdin"],
            vec!["--people-verify", "--token-stdin"],
        ] {
            assert!(valid_arguments(
                &flags.into_iter().map(str::to_owned).collect::<Vec<_>>()
            ));
        }
        for flags in [
            vec!["--accounts", "--token-stdin"],
            vec!["--accounts", "--snapshot"],
            vec!["--accounts", "--photo"],
            vec!["--token-stdin"],
            vec!["--people", "--token-stdin"],
            vec!["--snapshot", "--photo"],
            vec!["--people", "--photo"],
        ] {
            assert!(!valid_arguments(
                &flags.into_iter().map(str::to_owned).collect::<Vec<_>>()
            ));
        }
    }
}
