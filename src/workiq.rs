//! Bounded Work IQ A2A v1 envelopes. No authentication or I/O.

use crate::json::{Reader, Seen, push_string};
use alloc::string::String;
use core::fmt::Write;

pub const RESOURCE: &str = "api://workiq.svc.cloud.microsoft";
pub const MAX_RESPONSE_BYTES: usize = 128 * 1024;
pub const MAX_ANSWER_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reply {
    pub text: String,
    pub context: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Progress {
    Working(String),
    Completed(Reply),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Service,
    Incomplete,
}

impl From<crate::json::Error> for Error {
    fn from(_: crate::json::Error) -> Self {
        Self::Invalid
    }
}

/// # Errors
/// Rejects empty/oversized questions and unusable conversation identifiers.
pub fn request(question: &str, context: Option<&str>, id: &str) -> Result<String, Error> {
    request_at(question, context, id, "UTC", 0)
}

/// # Errors
/// Also rejects invalid location metadata. Offset is local time minus UTC, in minutes.
pub fn request_at(
    question: &str,
    context: Option<&str>,
    id: &str,
    time_zone: &str,
    offset: i32,
) -> Result<String, Error> {
    if question.trim().is_empty() || question.len() > 4096 || crate::auth::guid(id).is_err() {
        return Err(Error::Invalid);
    }
    let mut body = String::new();
    let _ = write!(
        body,
        "{{\"jsonrpc\":\"2.0\",\"id\":\"{id}\",\"method\":\"SendMessage\",\"params\":\
         {{\"message\":{{\"role\":\"ROLE_USER\",\"messageId\":\"{id}\",\"parts\":[{{\"text\":"
    );
    push_string(&mut body, question);
    body.push_str("}]");
    if let Some(context) = context {
        if !valid_identifier(context) {
            return Err(Error::Invalid);
        }
        body.push_str(",\"contextId\":");
        push_string(&mut body, context);
    }
    if time_zone.is_empty()
        || time_zone.len() > 128
        || time_zone.chars().any(char::is_control)
        || !(-840..=840).contains(&offset)
    {
        return Err(Error::Invalid);
    }
    body.push_str(",\"metadata\":{\"Location\":{\"timeZone\":");
    push_string(&mut body, time_zone);
    let _ = write!(body, ",\"timeZoneOffset\":{offset}");
    body.push_str("}}},\"configuration\":{\"returnImmediately\":true,\"historyLength\":0}}}");
    Ok(body)
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 1024 && !value.chars().any(char::is_control)
}

/// # Errors
/// Rejects invalid task or JSON-RPC request identifiers.
pub fn task_request(task: &str, id: &str) -> Result<String, Error> {
    if !valid_identifier(task) || crate::auth::guid(id).is_err() {
        return Err(Error::Invalid);
    }
    let mut body = String::new();
    let _ = write!(
        body,
        "{{\"jsonrpc\":\"2.0\",\"id\":\"{id}\",\"method\":\"GetTask\",\"params\":{{\"id\":"
    );
    push_string(&mut body, task);
    body.push_str(",\"historyLength\":0}}");
    Ok(body)
}

/// # Errors
/// Accepts only a matching, completed task with bounded plain-text artifacts.
pub fn response(input: &[u8], id: &str) -> Result<Reply, Error> {
    match progress(input, id, None)? {
        Progress::Completed(reply) => Ok(reply),
        Progress::Working(_) => Err(Error::Incomplete),
    }
}

/// # Errors
/// Validates request identity and, for `GetTask`, the previously accepted task ID.
/// Only submitted or working tasks can remain pending.
pub fn progress(input: &[u8], id: &str, expected_task: Option<&str>) -> Result<Progress, Error> {
    if input.len() > MAX_RESPONSE_BYTES {
        return Err(Error::Invalid);
    }
    let mut reader = Reader::new(input)?;
    let mut seen = Seen::default();
    let mut version = false;
    let mut matching = false;
    let mut reply = None;
    let mut failed = false;
    reader.begin_object()?;
    while let Some(name) = reader.member()? {
        match name.as_str() {
            "jsonrpc" => {
                seen.mark(0)?;
                version = reader.string()? == "2.0";
            }
            "id" => {
                seen.mark(1)?;
                matching = reader.string()? == id;
            }
            "result" => {
                seen.mark(2)?;
                if expected_task.is_some() {
                    reply = Some(task(&mut reader, expected_task)?);
                    continue;
                }
                let mut result_seen = Seen::default();
                reader.begin_object()?;
                while let Some(name) = reader.member()? {
                    if name == "task" {
                        result_seen.mark(0)?;
                        reply = Some(task(&mut reader, None)?);
                    } else {
                        reader.skip()?;
                    }
                }
            }
            "error" => {
                seen.mark(3)?;
                failed = true;
                reader.skip()?;
            }
            _ => reader.skip()?,
        }
    }
    reader.finish()?;
    if failed {
        return Err(Error::Service);
    }
    if !version || !matching {
        return Err(Error::Invalid);
    }
    reply.ok_or(Error::Invalid)
}

fn task(reader: &mut Reader<'_>, expected: Option<&str>) -> Result<Progress, Error> {
    let mut seen = Seen::default();
    let mut state = String::new();
    let mut task_id = None;
    let mut reply = Reply {
        text: String::new(),
        context: None,
    };
    reader.begin_object()?;
    while let Some(name) = reader.member()? {
        match name.as_str() {
            "id" => {
                seen.mark(3)?;
                let id = reader.string()?;
                if !valid_identifier(&id) {
                    return Err(Error::Invalid);
                }
                task_id = Some(id);
            }
            "contextId" => {
                seen.mark(0)?;
                let context = reader.string()?;
                if !valid_identifier(&context) {
                    return Err(Error::Invalid);
                }
                reply.context = Some(context);
            }
            "status" => {
                seen.mark(1)?;
                let mut state_seen = Seen::default();
                reader.begin_object()?;
                while let Some(name) = reader.member()? {
                    if name == "state" {
                        state_seen.mark(0)?;
                        state = reader.string()?;
                    } else {
                        reader.skip()?;
                    }
                }
            }
            "artifacts" => {
                seen.mark(2)?;
                reader.begin_array()?;
                while reader.item()? {
                    artifact(reader, &mut reply.text)?;
                }
            }
            _ => reader.skip()?,
        }
    }
    if expected.is_some() && expected != task_id.as_deref() {
        return Err(Error::Invalid);
    }
    if matches!(
        state.as_str(),
        "TASK_STATE_SUBMITTED" | "TASK_STATE_WORKING"
    ) {
        return task_id.map(Progress::Working).ok_or(Error::Incomplete);
    }
    if state != "TASK_STATE_COMPLETED" {
        return Err(Error::Incomplete);
    }
    if reply.text.trim().is_empty() {
        return Err(Error::Invalid);
    }
    Ok(Progress::Completed(reply))
}

fn artifact(reader: &mut Reader<'_>, output: &mut String) -> Result<(), Error> {
    let mut seen = Seen::default();
    reader.begin_object()?;
    while let Some(name) = reader.member()? {
        if name != "parts" {
            reader.skip()?;
            continue;
        }
        seen.mark(0)?;
        reader.begin_array()?;
        while reader.item()? {
            let mut part_seen = Seen::default();
            reader.begin_object()?;
            while let Some(name) = reader.member()? {
                if name != "text" {
                    reader.skip()?;
                    continue;
                }
                part_seen.mark(0)?;
                let limit = MAX_ANSWER_BYTES
                    .checked_sub(output.len() + usize::from(!output.is_empty()))
                    .ok_or(Error::Invalid)?;
                let text = reader.string_bounded(limit)?;
                if text
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
                {
                    return Err(Error::Invalid);
                }
                if !output.is_empty() {
                    output.push('\n');
                }
                output.push_str(&text);
            }
        }
    }
    Ok(())
}
