use companion::workiq::{self, Error};

const ID: &str = "12345678-1234-4234-8234-123456789abc";

fn envelope(task: &str) -> String {
    format!(r#"{{"jsonrpc":"2.0","id":"{ID}","result":{{"task":{task}}}}}"#)
}

#[test]
fn completed_artifacts_are_bound_to_the_request_not_history() {
    let body = envelope(
        r#"{
        "contextId":"synthetic-context",
        "status":{"state":"TASK_STATE_COMPLETED"},
        "history":[{"parts":[{"text":"This must not become the answer."}]}],
        "artifacts":[{"parts":[{"text":"Synthetic answer."},{"text":"Source: https://example.com"}]}]
    }"#,
    );
    let reply = workiq::response(body.as_bytes(), ID).unwrap();
    assert_eq!(reply.text, "Synthetic answer.\nSource: https://example.com");
    assert_eq!(reply.context.as_deref(), Some("synthetic-context"));
    assert_eq!(
        workiq::response(body.as_bytes(), "another-request"),
        Err(Error::Invalid)
    );
}

#[test]
fn request_escapes_prompt_and_conversation_as_data() {
    let body = workiq::request(
        "Quotes \" and newline\n\u{1f331}",
        Some("opaque-context"),
        ID,
    )
    .unwrap();
    assert!(body.contains(r#""method":"SendMessage""#));
    assert!(body.contains(r#""configuration":{"returnImmediately":true,"historyLength":0}"#));
    assert!(body.contains(r#""text":"Quotes \" and newline\u000a"#));
    assert!(body.contains(r#""contextId":"opaque-context""#));
    let mut reader = companion::json::Reader::new(body.as_bytes()).unwrap();
    reader.skip().unwrap();
    reader.finish().unwrap();
    assert!(workiq::request("", None, ID).is_err());
    assert!(workiq::request(&"a".repeat(4097), None, ID).is_err());
    assert!(workiq::request("Question", Some("bad\ncontext"), ID).is_err());
}

#[test]
fn incomplete_failed_duplicate_and_oversized_answers_are_not_displayed() {
    let completed = r#"{"status":{"state":"TASK_STATE_COMPLETED"},"artifacts":[{"parts":[{"text":"Answer"}]}]}"#;
    for state in [
        "TASK_STATE_WORKING",
        "TASK_STATE_FAILED",
        "TASK_STATE_INPUT_REQUIRED",
    ] {
        let body = envelope(&completed.replace("TASK_STATE_COMPLETED", state));
        assert_eq!(
            workiq::response(body.as_bytes(), ID),
            Err(Error::Incomplete)
        );
    }

    for invalid in [
        completed.replace(r#""text":"Answer""#, r#""text":"Answer","text":"Other""#),
        completed.replace(r#""text":"Answer""#, r#""text":"Bad\u0000answer""#),
        completed.replace("Answer", &"a".repeat(workiq::MAX_ANSWER_BYTES + 1)),
    ] {
        assert_eq!(
            workiq::response(envelope(&invalid).as_bytes(), ID),
            Err(Error::Invalid)
        );
    }
    let error = format!(
        r#"{{"jsonrpc":"2.0","id":"{ID}","error":{{"code":-32000,"message":"Private diagnostic"}}}}"#
    );
    assert_eq!(workiq::response(error.as_bytes(), ID), Err(Error::Service));
    let mut trailing = envelope(completed);
    trailing.push_str(" {}");
    assert_eq!(
        workiq::response(trailing.as_bytes(), ID),
        Err(Error::Invalid)
    );
}

#[test]
fn long_text_parts_fit_the_decoded_answer_limit() {
    let task = r#"{"status":{"state":"TASK_STATE_COMPLETED"},"artifacts":[{"parts":[{"text":"Answer"}]}]}"#;
    for text in [
        "a".repeat(20 * 1024),
        "a".repeat(workiq::MAX_ANSWER_BYTES),
        "\u{e9}".repeat(workiq::MAX_ANSWER_BYTES / 2),
    ] {
        let body = envelope(&task.replace("Answer", &text));
        assert_eq!(workiq::response(body.as_bytes(), ID).unwrap().text, text);
    }
    let body = envelope(&task.replace("Answer", &"\\u0061".repeat(20 * 1024)));
    assert_eq!(
        workiq::response(body.as_bytes(), ID).unwrap().text,
        "a".repeat(20 * 1024)
    );
}

#[test]
fn combined_text_parts_include_separators_in_the_answer_limit() {
    let task = r#"{"status":{"state":"TASK_STATE_COMPLETED"},"artifacts":[{"parts":[{"text":"First"},{"text":"Second"}]}]}"#;
    let first = "a".repeat(workiq::MAX_ANSWER_BYTES / 2);
    for extra in [false, true] {
        let second = "b".repeat(workiq::MAX_ANSWER_BYTES / 2 - usize::from(!extra));
        let body = envelope(&task.replace("First", &first).replace("Second", &second));
        let result = workiq::response(body.as_bytes(), ID);
        if extra {
            assert_eq!(result, Err(Error::Invalid));
        } else {
            assert_eq!(result.unwrap().text, format!("{first}\n{second}"));
        }
    }
    let body = envelope(
        &task
            .replace("First", &"a".repeat(workiq::MAX_ANSWER_BYTES))
            .replace("Second", ""),
    );
    assert_eq!(workiq::response(body.as_bytes(), ID), Err(Error::Invalid));
}

#[test]
fn pending_tasks_are_tracked_without_displaying_partial_artifacts() {
    for state in ["TASK_STATE_SUBMITTED", "TASK_STATE_WORKING"] {
        let task = format!(
            r#"{{"id":"synthetic-task","status":{{"state":"{state}"}},"artifacts":[{{"parts":[{{"text":"Partial answer"}}]}}]}}"#
        );
        assert_eq!(
            workiq::progress(envelope(&task).as_bytes(), ID, None),
            Ok(workiq::Progress::Working("synthetic-task".into()))
        );
        for invalid in [
            task.replace(r#""id":"synthetic-task","#, ""),
            task.replace("synthetic-task", ""),
            task.replace("synthetic-task", r"bad\ntask"),
            task.replace(r#""id":"synthetic-task""#, r#""id":"one","id":"two""#),
        ] {
            assert!(workiq::progress(envelope(&invalid).as_bytes(), ID, None).is_err());
        }
    }
}

#[test]
fn task_queries_are_read_only_and_encode_the_opaque_identifier_as_data() {
    let body = workiq::task_request("opaque/\"task", ID).unwrap();
    assert!(body.contains(r#""method":"GetTask""#));
    assert!(body.contains(r#""params":{"id":"opaque/\"task","historyLength":0}"#));
    assert!(!body.contains("SendMessage") && !body.contains("message"));
    let mut reader = companion::json::Reader::new(body.as_bytes()).unwrap();
    reader.skip().unwrap();
    reader.finish().unwrap();
    for task in ["", "bad\nid", &"a".repeat(1025)] {
        assert_eq!(workiq::task_request(task, ID), Err(Error::Invalid));
    }
    assert_eq!(
        workiq::task_request("synthetic-task", "invalid-rpc-id"),
        Err(Error::Invalid)
    );
}

#[test]
fn polled_tasks_must_match_both_request_and_accepted_task() {
    let task = r#"{"id":"synthetic-task","contextId":"synthetic-context","status":{"state":"TASK_STATE_COMPLETED"},"artifacts":[{"parts":[{"text":"Final answer"}]}]}"#;
    let body = format!(r#"{{"jsonrpc":"2.0","id":"{ID}","result":{task}}}"#);
    assert_eq!(
        workiq::progress(body.as_bytes(), ID, Some("synthetic-task")),
        Ok(workiq::Progress::Completed(workiq::Reply {
            text: "Final answer".into(),
            context: Some("synthetic-context".into()),
        }))
    );
    assert_eq!(
        workiq::progress(body.as_bytes(), ID, Some("another-task")),
        Err(Error::Invalid)
    );
    assert_eq!(
        workiq::progress(body.as_bytes(), "another-request", Some("synthetic-task")),
        Err(Error::Invalid)
    );
    assert_eq!(
        workiq::progress(envelope(task).as_bytes(), ID, Some("synthetic-task")),
        Err(Error::Invalid)
    );
    for state in [
        "TASK_STATE_FAILED",
        "TASK_STATE_CANCELED",
        "TASK_STATE_REJECTED",
        "TASK_STATE_INPUT_REQUIRED",
        "TASK_STATE_AUTH_REQUIRED",
        "unknown",
    ] {
        assert_eq!(
            workiq::progress(
                body.replace("TASK_STATE_COMPLETED", state).as_bytes(),
                ID,
                Some("synthetic-task"),
            ),
            Err(Error::Incomplete)
        );
    }
}
