//! Local state for the Work IQ frontend. No I/O.

use alloc::string::String;

pub mod markdown;
pub mod sources;

/// A local UI limit, not a claim about the Work IQ service limit.
pub const MAX_PROMPT_BYTES: usize = 4_096;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Status {
    #[default]
    NotConnected,
    Empty,
    TooLong,
    Ready,
    Busy,
    Answer,
    Failed,
}

impl Status {
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::NotConnected => "Work IQ is not connected",
            Self::Empty => "Enter a question first",
            Self::TooLong => "Question is too long (maximum 4096 UTF-8 bytes)",
            Self::Ready => "Ready for Work IQ",
            Self::Busy => "Asking Work IQ...",
            Self::Answer => "Work IQ answered",
            Self::Failed => "Work IQ could not answer. No automatic retry",
        }
    }
}

#[derive(Default)]
pub struct Conversation {
    prompt: String,
    status: Status,
    connected: bool,
    answer: String,
    context: Option<String>,
}

impl Conversation {
    /// Validates local input. A valid prompt stays local; it is never sent.
    pub fn submit(&mut self, input: &str) -> Status {
        if self.status == Status::Busy {
            return self.status;
        }
        self.status = if input.len() > MAX_PROMPT_BYTES {
            Status::TooLong
        } else if input.trim().is_empty() {
            Status::Empty
        } else {
            self.prompt.clear();
            self.prompt.push_str(input.trim());
            if self.connected {
                Status::Ready
            } else {
                Status::NotConnected
            }
        };
        self.status
    }

    pub fn reset(&mut self) {
        if self.status == Status::Busy {
            return;
        }
        self.prompt.clear();
        self.answer.clear();
        self.context = None;
        self.status = if self.connected {
            Status::Ready
        } else {
            Status::NotConnected
        };
    }

    pub fn connect(&mut self) {
        self.connected = true;
        self.status = Status::Ready;
    }

    pub fn begin(&mut self) -> bool {
        if self.status != Status::Ready || self.prompt.is_empty() {
            return false;
        }
        self.status = Status::Busy;
        true
    }

    pub fn complete(&mut self, result: Result<crate::workiq::Reply, &'static str>) -> bool {
        if self.status != Status::Busy {
            return false;
        }
        match result {
            Ok(reply) => {
                self.answer = reply.text;
                self.context = reply.context;
                self.status = Status::Answer;
            }
            Err(message) => {
                self.answer = String::from(message);
                self.status = Status::Failed;
            }
        }
        true
    }

    #[must_use]
    pub fn answer(&self) -> &str {
        &self.answer
    }

    #[must_use]
    pub fn context(&self) -> Option<&str> {
        self.context.as_deref()
    }

    #[must_use]
    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    #[must_use]
    pub const fn status(&self) -> Status {
        self.status
    }
}
