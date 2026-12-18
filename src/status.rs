//! Honest list states shared by Files and People (requirement R03): a
//! successful empty result, partial data, stale or offline text,
//! authentication required, access denied, busy and a general failure each
//! have their own text and recovery hint, and none is presented as another.
//! Useful rows are kept by the caller; the state only describes them.

use alloc::string::String;

use crate::graph::Cause;
use crate::text::{concat, push_decimal};

/// Between the parts of a status line, most important first.
const SEPARATOR: &str = " \u{b7} ";
const BUSY_UNTIL: &str = "Microsoft Graph is busy until ";

/// What the shown list represents.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum State {
    /// Synthetic sample rows (no account): clearly labelled.
    Sample { shown: usize },
    /// A complete or partial successful result.
    Ready { shown: usize, partial: bool },
    /// A successful, complete response with no items.
    Empty,
    /// Nothing stored yet; the first refresh runs.
    Loading,
    /// The stored dataset could not be read; a network load is needed.
    CacheUnavailable,
    /// A refresh stopped while the window was hidden.
    Paused,
    /// Stored rows from an earlier refresh while a refresh runs (shown only
    /// after the loading delay).
    Refreshing { updated: String },
    /// No network: stored rows (if any) are stale.
    Offline { updated: Option<String> },
    /// 401 after the silent retry: no prompt is opened automatically.
    SignIn,
    /// 403: this account has no access. Not a license diagnosis.
    NoAccess,
    /// 429/503/504, or a shared wait from an earlier response.
    Busy { until: Option<String> },
    /// Any other failure; stored rows (if any) are kept.
    Failed { kept: bool },
}

/// The noun of the app's items, singular and plural ("file", "files").
#[derive(Clone, Copy, Debug)]
pub struct Noun {
    pub one: &'static str,
    pub many: &'static str,
}

impl State {
    /// The state after a failed refresh or search. `kept` says whether
    /// earlier rows are still shown; `when` is the local "until" time of a
    /// shared wait, or when an offline list was last updated.
    #[must_use]
    pub fn after(failure: crate::graph::Failure, kept: bool, when: Option<String>) -> Self {
        use crate::graph::Failure;
        match failure {
            Failure::SignedOut => Self::SignIn,
            Failure::NoAccess => Self::NoAccess,
            Failure::Busy => Self::Busy { until: when },
            Failure::Offline => Self::Offline { updated: when },
            Failure::Failed => Self::Failed { kept },
        }
    }

    /// The status-line text (also announced politely). Built without
    /// `format!`, which would link the formatting machinery.
    #[must_use]
    pub fn text(&self, noun: Noun) -> String {
        let join = |parts: &[&str]| crate::text::concat(parts);
        let count = |shown: usize| {
            let mut text = String::new();
            push_decimal(&mut text, shown, 1);
            text.push(' ');
            text.push_str(if shown == 1 { noun.one } else { noun.many });
            text
        };
        match self {
            Self::Sample { shown } => join(&["Sample data, no account \u{b7} ", &count(*shown)]),
            Self::Ready { shown, partial } => {
                let mut text = count(*shown);
                if *partial {
                    text.push_str(" \u{b7} Partial");
                }
                text
            }
            Self::Empty => join(&["No ", noun.many, " found"]),
            Self::Loading => join(&["Loading ", noun.many, "..."]),
            Self::CacheUnavailable => String::from("Cache unavailable \u{b7} Loading..."),
            Self::Paused => String::from("Refresh paused \u{b7} reopen to continue"),
            Self::Refreshing { updated } if updated.is_empty() => String::from("Refreshing"),
            Self::Refreshing { updated } => join(&["Updated ", updated, " \u{b7} Refreshing"]),
            Self::Offline {
                updated: Some(updated),
            } => join(&["Offline \u{b7} Updated ", updated]),
            Self::Offline { updated: None } => String::from("You're offline"),
            Self::SignIn => String::from("Sign-in required"),
            Self::NoAccess => join(&["This account has no access to ", noun.many]),
            Self::Busy { until: Some(until) } => join(&[BUSY_UNTIL, until]),
            Self::Busy { until: None } => {
                String::from("Microsoft Graph is busy \u{b7} try again later")
            }
            Self::Failed { kept: true } => {
                String::from("Couldn't refresh \u{b7} showing earlier data")
            }
            Self::Failed { kept: false } => join(&["Couldn't load ", noun.many]),
        }
    }

    /// Adds data freshness without confusing it with a throttle deadline.
    /// `updated` is the last successful fetch, never an attempted refresh.
    #[must_use]
    pub fn with_fetch(&self, mut text: String, updated: Option<&str>, cached: bool) -> String {
        if cached {
            if !text.is_empty() {
                text.push_str(SEPARATOR);
            }
            text.push_str("Cached");
        }
        if !matches!(
            self,
            Self::Refreshing { .. } | Self::Offline { updated: Some(_) }
        ) {
            if let Some(updated) = updated {
                if !text.is_empty() {
                    text.push_str(SEPARATOR);
                }
                text.push_str("Updated ");
                text.push_str(updated);
            }
        }
        text
    }

    /// What the user can do, when something meaningful exists. No state
    /// offers a retry loop or an automatic sign-in prompt.
    #[must_use]
    pub const fn recovery(&self) -> Option<&'static str> {
        match self {
            Self::Offline { .. } => Some("Reopen when you're connected"),
            Self::Busy { .. } => Some("Reopen later; no request is sent before then"),
            Self::Failed { .. } => Some("Reopen to try again"),
            Self::Paused => Some("Reopen to continue"),
            Self::SignIn => Some("Sign in to Windows with your work or school account"),
            Self::NoAccess => Some("Ask your administrator about access"),
            Self::Sample { .. }
            | Self::Ready { .. }
            | Self::Empty
            | Self::Loading
            | Self::CacheUnavailable
            | Self::Refreshing { .. } => None,
        }
    }

    /// Whether row actions (open, copy) may be offered: only for rows that
    /// a confirmed refresh produced, or for sample rows.
    #[must_use]
    pub const fn actions_allowed(&self) -> bool {
        matches!(self, Self::Sample { .. } | Self::Ready { .. })
    }
}

/// Why this session's account check has not confirmed the account yet
/// (AGENTS.md 5.3): stored rows offer no actions until it does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Check {
    /// Not sent: only the shared wait held it back (AGENTS.md 5.4 "not
    /// before"). Nothing failed, so nothing says so.
    Waiting,
    /// The check ran and failed, or could not be prepared.
    Failed,
}

impl Check {
    /// The check after `cause` kept it from confirming the account.
    #[must_use]
    pub const fn after(cause: Cause) -> Self {
        if matches!(cause, Cause::Deferred(_)) {
            Self::Waiting
        } else {
            Self::Failed
        }
    }

    /// The status line around the list's own `line`.
    #[must_use]
    pub fn line(self, line: &str) -> String {
        match self {
            Self::Failed if line.starts_with("Microsoft Graph is busy") => {
                concat(&[line, SEPARATOR, "account not confirmed"])
            }
            Self::Failed => concat(&["Couldn't confirm your account", SEPARATOR, line]),
            Self::Waiting if line.starts_with("Microsoft Graph is busy") => {
                concat(&[line, SEPARATOR, "actions return after it answers"])
            }
            Self::Waiting => concat(&[
                line,
                SEPARATOR,
                "actions return once Microsoft Graph answers",
            ]),
        }
    }
}

/// The status line as drawn where `fits` says how much room there is:
/// whole trailing parts are dropped first (a line leads with what matters
/// most), then whole trailing words of the first part, marked with an
/// ellipsis. A word is never cut. The status control keeps the whole text
/// for screen readers.
#[must_use]
pub fn fit(text: &str, mut fits: impl FnMut(&str) -> bool) -> String {
    // Character searches only: a substring search would link a large
    // searcher into every binary.
    let mut end = text.len();
    loop {
        let line = &text[..end];
        if fits(line) {
            return String::from(line);
        }
        match line.rfind('\u{b7}') {
            Some(dot) if line[..dot].ends_with(' ') => end = dot - 1,
            _ => break,
        }
    }
    let first = &text[..end];
    let mut words = first.len();
    while let Some(space) = first[..words].rfind(' ') {
        let stem = first[..space].trim_end();
        let shown = concat(&[stem, "\u{2026}"]);
        if fits(&shown) || !stem.contains(' ') {
            return shown;
        }
        words = space;
    }
    String::from(first)
}
