use crate::{Failure, configured_client, native, now};
use companion::{
    json,
    workiq::{self, Progress},
};
use std::{
    io::{IsTerminal, Read},
    time::{Duration, Instant},
};

pub fn dispatch(started: Instant) -> Option<Result<(), Failure>> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    if arguments == ["--workiq-check"] {
        Some(check(started))
    } else if arguments == ["--workiq-files"] {
        Some(files(started, false))
    } else if arguments == ["--workiq-question"] {
        Some(files(started, true))
    } else {
        if arguments == ["--help"] {
            println!(
                "Work IQ probe: --workiq-check (authentication only), or --workiq-files \
                 (one billable fixed file-search question), or --workiq-question \
                 (one question on stdin). Both search modes require OPENCOMPANION_LIVE_WORKIQ=1."
            );
        }
        None
    }
}

fn acquire() -> Result<native::Credential, Failure> {
    let client = configured_client(std::env::var("OPENCOMPANION_AUTH_CLIENT_ID"))?;
    let credential = native::acquire(&client, c"api://workiq.svc.cloud.microsoft/.default")?;
    credential.validate(now()?)?;
    Ok(credential)
}

pub fn check(started: Instant) -> Result<(), Failure> {
    let _credential = acquire()?;
    println!(
        "{{\"stage\":\"workiq_native_credential\",\"elapsed_ms\":{},\"question_sent\":false}}",
        started.elapsed().as_millis()
    );
    Ok(())
}

#[cfg(test)]
use companion::files_smart::PREFIX;

fn question(custom: bool) -> Result<String, Failure> {
    if !custom {
        return prefixed("Find up to three documents I recently worked on.");
    }
    if std::io::stdin().is_terminal() {
        return Err(Failure::new("workiq_question_stdin_required", 0));
    }
    read_question(std::io::stdin())
}

fn read_question(input: impl Read) -> Result<String, Failure> {
    let mut text = String::new();
    input
        .take(4097)
        .read_to_string(&mut text)
        .map_err(|_| Failure::new("workiq_question_input", 0))?;
    if text.len() > 4096 {
        return Err(Failure::new("workiq_question_input", 0));
    }
    prefixed(text.trim_end_matches(['\r', '\n']))
}

pub fn prefixed(input: &str) -> Result<String, Failure> {
    companion::files_smart::prefixed(input).map_err(|_| Failure::new("workiq_question_input", 0))
}

fn exchange(
    credential: &native::Credential,
    body: &str,
    id: &str,
    task: Option<&str>,
    deadline: Instant,
) -> Result<Progress, Failure> {
    credential.validate(now()?)?;
    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .as_millis();
    if remaining == 0 {
        return Err(Failure::new("workiq_tracking_deadline", 0));
    }
    let timeout = i64::try_from(remaining.min(120_000))
        .map_err(|_| Failure::new("workiq_tracking_deadline", 0))?;
    let output = crate::http::workiq(&credential.token, body, timeout)?;
    credential.validate(now()?)?;
    workiq::progress(&output, id, task).map_err(|_| Failure::new("workiq_protocol", 0))
}

fn files(started: Instant, custom: bool) -> Result<(), Failure> {
    if std::env::var("OPENCOMPANION_LIVE_WORKIQ").as_deref() != Ok("1") {
        return Err(Failure::new("workiq_explicit_opt_in_required", 0));
    }
    let question = question(custom)?;
    let credential = acquire()?;
    println!(
        "{{\"stage\":\"workiq_native_credential\",\"elapsed_ms\":{},\"question_sent\":false}}",
        started.elapsed().as_millis()
    );
    let request_started = Instant::now();
    let progress = query(&credential, &question)?;
    println!(
        "{{\"stage\":\"workiq_answer_received\",\"elapsed_ms\":{},\"answer_bytes\":{}}}",
        request_started.elapsed().as_millis(),
        progress.text.len()
    );
    let files = candidates(&progress.text).map_err(|_| Failure::new("workiq_file_schema", 0))?;
    println!(
        "{{\"stage\":\"workiq_file_schema_valid\",\"candidate_count\":{},\"document_access_verified\":false}}",
        files.len()
    );
    Ok(())
}

pub fn query(credential: &native::Credential, question: &str) -> Result<workiq::Reply, Failure> {
    query_at(credential, question, "UTC", 0)
}

pub fn query_at(
    credential: &native::Credential,
    question: &str,
    time_zone: &str,
    offset: i32,
) -> Result<workiq::Reply, Failure> {
    let deadline = Instant::now() + Duration::from_secs(300);
    query_once(
        |task| {
            let id = native::correlation();
            let id = id
                .to_str()
                .map_err(|_| Failure::new("workiq_identifier", 0))?;
            let body = if let Some(task) = task {
                workiq::task_request(task, id)
            } else {
                workiq::request_at(question, None, id, time_zone, offset)
            }
            .map_err(|_| Failure::new("workiq_request", 0))?;
            exchange(credential, &body, id, task, deadline)
        },
        |delay| {
            if deadline.saturating_duration_since(Instant::now()) <= delay {
                return Err(Failure::new("workiq_tracking_deadline", 0));
            }
            std::thread::sleep(delay);
            Ok(())
        },
    )
}

fn query_once(
    mut send: impl FnMut(Option<&str>) -> Result<Progress, Failure>,
    mut wait: impl FnMut(Duration) -> Result<(), Failure>,
) -> Result<workiq::Reply, Failure> {
    let task = match send(None)? {
        Progress::Completed(reply) => return Ok(reply),
        Progress::Working(task) => task,
    };
    let mut seconds = 1;
    loop {
        wait(Duration::from_secs(seconds))?;
        match send(Some(&task))? {
            Progress::Completed(reply) => return Ok(reply),
            Progress::Working(next) if next == task => {}
            Progress::Working(_) => return Err(Failure::new("workiq_task_mismatch", 0)),
        }
        seconds = (seconds * 2).min(15);
    }
}

pub use companion::files_smart::Candidate;

fn candidates(text: &str) -> Result<Vec<Candidate>, json::Error> {
    companion::files_smart::candidates(text)
}

#[cfg(feature = "files-app")]
pub fn app_candidates(text: &str) -> Result<Vec<Candidate>, json::Error> {
    companion::files_smart::app_candidates(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"{"title":"Synthetic plan","url":"https://example.sharepoint.com/docs/plan.docx","reason":"Synthetic match"}"#;

    #[test]
    fn custom_question_is_bounded_before_authentication() {
        for input in ["", "  ", "bad\0input", "bad\rinput"] {
            assert!(prefixed(input).is_err());
        }
        let maximum = "x".repeat(4096 - PREFIX.len());
        assert_eq!(prefixed(&maximum).unwrap().len(), 4096);
        assert!(prefixed(&(maximum + "x")).is_err());
        assert!(prefixed("Which document did a colleague mention?").is_ok());
    }

    #[test]
    fn stdin_limit_cannot_hide_a_truncated_constraint() {
        let padded = format!("x{}Do not omit this constraint", "\n".repeat(4096));
        assert!(read_question(padded.as_bytes()).is_err());
        assert_eq!(
            read_question(&b"Find a document\r\n"[..]).unwrap(),
            prefixed("Find a document").unwrap()
        );
    }

    #[test]
    fn schema_requires_bounded_complete_documents_and_safe_links() {
        assert_eq!(candidates(r#"{"files":[]}"#).unwrap().len(), 0);
        let response = format!("{{\"files\":[{FILE},{FILE}]}}");
        assert_eq!(candidates(&response).unwrap().len(), 1);
        for invalid in [
            "{}".to_owned(),
            r#"{"files":[],"files":[]}"#.to_owned(),
            format!("{{\"files\":[{}]}}", [FILE; 9].join(",")),
            response.replace(
                "https://example.sharepoint.com/docs/plan.docx",
                "file:///tmp/plan.docx",
            ),
            response.replace(
                "example.sharepoint.com",
                "example.sharepoint.com.evil.example",
            ),
            response.replace("\"reason\":", "\"unexpected\":"),
            response.replace("Synthetic match", "bad\\ncontrol"),
            response.replace("Synthetic plan", &"x".repeat(513)),
            format!("```json\n{response}\n```"),
        ] {
            assert!(candidates(&invalid).is_err());
        }
    }

    #[test]
    fn tracking_never_replays_submission_after_failure() {
        let mut requests = Vec::new();
        let result = query_once(
            |task| {
                requests.push(task.map(str::to_owned));
                if task.is_none() {
                    Ok(Progress::Working("synthetic-task".into()))
                } else {
                    Err(Failure::new("workiq_http", 429))
                }
            },
            |_| Ok(()),
        );
        assert!(result.is_err());
        assert_eq!(requests, [None, Some("synthetic-task".into())]);
    }

    #[test]
    fn tracking_accepts_completion_and_rejects_changed_task() {
        let mut calls = 0;
        let reply = query_once(
            |task| {
                calls += 1;
                Ok(if task.is_none() {
                    Progress::Working("one".into())
                } else {
                    Progress::Completed(workiq::Reply {
                        text: "{}".into(),
                        context: None,
                    })
                })
            },
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(reply.text, "{}");
        assert!(
            query_once(
                |task| Ok(Progress::Working(
                    if task.is_none() { "one" } else { "two" }.into()
                )),
                |_| Ok(()),
            )
            .is_err()
        );
    }
}
