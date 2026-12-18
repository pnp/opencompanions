use super::{AuthResult, Failure, Stage, invalid, now, workiq_credential};

#[path = r"..\..\..\..\src\ffi\workiq_http.rs"]
mod http;

pub(super) fn manager() -> AuthResult<alloc::string::String> {
    query("Who is my manager?")
}

pub(super) fn query(question: &str) -> AuthResult<alloc::string::String> {
    if question.trim().is_empty() || question.len() > 4096 {
        return Err(Failure::at(Stage::Configuration, invalid()));
    }
    let credential = workiq_credential()?;
    http::send(&credential.token, question, None, || {
        now().is_ok_and(|current| credential.expires > current.saturating_add(5))
    })
    .map(|reply| reply.text)
    .map_err(|error| {
        let _ = error.message();
        if let http::Error::Http(status) = error {
            Failure::workiq_http(status)
        } else {
            Failure::at(Stage::WorkIqTransport, invalid())
        }
    })
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    #[test]
    #[ignore = "Billable live check: explicit opt-in and a question on stdin required"]
    fn authorized_question_once() {
        assert_eq!(
            std::env::var("OPENCOMPANION_LIVE_WORKIQ").as_deref(),
            Ok("1")
        );
        let question = std::io::read_to_string(std::io::stdin().take(4097)).unwrap();
        let question = question.trim_end_matches(['\r', '\n']);
        assert!(!question.is_empty() && question.len() <= 4096);
        let credential = super::workiq_credential().unwrap_or_else(|error| {
            std::eprintln!("{error}");
            panic!("Native Work IQ authentication failed before submission");
        });
        let started = std::time::Instant::now();
        let result = super::http::send(&credential.token, question, None, || {
            super::now().is_ok_and(|current| credential.expires > current.saturating_add(5))
        });
        std::println!("task_elapsed_ms={}", started.elapsed().as_millis());
        match result {
            Ok(reply) => std::println!("completed_answer_bytes={}", reply.text.len()),
            Err(error) => panic!("request_failed={error:?}"),
        }
    }
}
