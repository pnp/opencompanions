#![forbid(unsafe_code)]
//! Store file names and the Calendar dataset format. Every file in
//! `%LOCALAPPDATA%\OpenCompanion\` is DPAPI-protected by the store module.

use alloc::string::String;
use alloc::vec::Vec;

use crate::calendar::{self, Calendar, DateTime, Source};
use crate::json::MAX_RESPONSE_BYTES;

/// Existing Calendar data plus the maximum JSON-escaped category names.
pub const MAX_CALENDAR_BYTES: usize = MAX_RESPONSE_BYTES
    + calendar::MAX_STORED_EVENTS
        * crate::calendar_categories::MAX_EVENT_CATEGORIES
        * (6 * crate::calendar_categories::MAX_CATEGORY_NAME_BYTES + 3);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    TooLarge,
}

/// The files of the shared store.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum File {
    /// Shared sync state: account, throttle, dataset positions.
    Sync,
    /// Calendar's events in the delta window.
    Calendar,
    /// Alternate Calendar generations selected by the shared sync state.
    Calendar0,
    Calendar1,
    /// Account-bound Outlook category names and colors.
    CalendarCategories,
    /// Account-bound category endpoint retry deadline.
    CalendarCategoryWait,
    /// Files' documents (written by the Files app when it exists).
    Files,
    /// Validated Work IQ candidates, separately bound to their tenant/account.
    FilesSmart,
    /// People's contacts (written by the People app when it exists).
    People,
    /// The synthetic fixture shown without an account; never mixed with
    /// account data.
    Fixture,
    /// People's favorites (stable IDs and order): account-bound, but kept
    /// while unused, since they are the user's own choices.
    Favorites,
    /// Profile photos shown in a list (`photos`): account-bound; entries
    /// unused beyond their freshness interval are deleted, and the file follows the seven-day
    /// rule like every dataset.
    Photos,
    /// Verified address-to-ID mappings for cached photos.
    PhotoKeys,
    /// The signed-in user's photo, bound to its broker tenant and account.
    SelfPhoto,
    /// Tenant-bound account profile fields used by Files.
    Profile,
    /// The meetings and invitees Calendar wrote for People's "Invited to
    /// this meeting" (`people::Meeting`), beside `calendar.bin`.
    Invitees,
    /// Alternate invitee generations paired with Calendar generations.
    Invitees0,
    Invitees1,
}

impl File {
    #[must_use]
    pub const fn plaintext_limit(self) -> usize {
        match self {
            Self::Calendar | Self::Calendar0 | Self::Calendar1 | Self::Fixture => {
                MAX_CALENDAR_BYTES
            }
            _ => MAX_RESPONSE_BYTES,
        }
    }

    /// Every dataset file: subject to the seven-day retention rule.
    pub const DATASETS: [Self; 10] = [
        Self::Calendar,
        Self::Files,
        Self::FilesSmart,
        Self::People,
        Self::Fixture,
        Self::Photos,
        Self::PhotoKeys,
        Self::SelfPhoto,
        Self::Profile,
        Self::Invitees,
    ];
    /// Datasets that belong to an account: deleted when the account changes.
    pub const ACCOUNT: [Self; 16] = [
        Self::Calendar,
        Self::Calendar0,
        Self::Calendar1,
        Self::CalendarCategories,
        Self::CalendarCategoryWait,
        Self::Files,
        Self::FilesSmart,
        Self::People,
        Self::Favorites,
        Self::Photos,
        Self::PhotoKeys,
        Self::SelfPhoto,
        Self::Profile,
        Self::Invitees,
        Self::Invitees0,
        Self::Invitees1,
    ];

    /// Every store file: the shared temporary-file writer serves them all.
    pub const ALL: [Self; 18] = [
        Self::Sync,
        Self::Calendar,
        Self::Calendar0,
        Self::Calendar1,
        Self::CalendarCategories,
        Self::CalendarCategoryWait,
        Self::Files,
        Self::FilesSmart,
        Self::People,
        Self::Fixture,
        Self::Favorites,
        Self::Photos,
        Self::PhotoKeys,
        Self::SelfPhoto,
        Self::Profile,
        Self::Invitees,
        Self::Invitees0,
        Self::Invitees1,
    ];

    /// The dataset's name in `sync.bin`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Sync => "sync",
            Self::Calendar => "calendar",
            Self::Calendar0 => "calendar0",
            Self::Calendar1 => "calendar1",
            Self::CalendarCategories => "calendarcategories",
            Self::CalendarCategoryWait => "calendarcategorywait",
            Self::Files => "files",
            Self::FilesSmart => "filessmart",
            Self::People => "people",
            Self::Fixture => "fixture",
            Self::Favorites => "favorites",
            Self::Photos => "photos",
            Self::PhotoKeys => "photokeys",
            Self::SelfPhoto => "selfphoto",
            Self::Profile => "profile",
            Self::Invitees => "invitees",
            Self::Invitees0 => "invitees0",
            Self::Invitees1 => "invitees1",
        }
    }

    #[must_use]
    pub fn name(self) -> String {
        let mut name = String::from(self.key());
        push_extension(&mut name);
        name
    }
}

/// The marker between a store file's name and a writer's IDs in a
/// temporary file name. Separators keep the compiler from folding it into
/// instruction bytes that the release binary's privacy scan would read as a
/// hostname.
#[must_use]
pub fn temporary_marker() -> &'static str {
    core::hint::black_box("\0.tmp-\0")
        .get(1..6)
        .unwrap_or_default()
}

/// The `FindFirstFileW` pattern for temporary files; each match is then
/// checked with `is_temporary`.
#[must_use]
pub fn temporary_pattern() -> String {
    let mut pattern = String::from("*");
    pattern.push_str(temporary_marker());
    pattern.push('*');
    pattern
}

/// Whether `name` is a temporary file of the store, `<file>.tmp-<digits and
/// dashes>`, left behind if a writer stopped before replacing its target.
#[must_use]
pub fn is_temporary(name: &str) -> bool {
    File::ALL.iter().any(|file| {
        let mut prefix = file.name();
        prefix.push_str(temporary_marker());
        name.strip_prefix(prefix.as_str()).is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte == b'-')
        })
    })
}

// Separators keep neighbouring literals from forming a false hostname in the
// release binary's privacy scan.
fn push_extension(name: &mut String) {
    name.push_str(
        core::hint::black_box("\0.bin\0")
            .get(1..5)
            .unwrap_or_default(),
    );
}

/// The `FindFirstFileW` pattern for Phase 3 cache files; each match is then
/// checked with `is_legacy`.
#[must_use]
pub fn legacy_pattern() -> String {
    let mut pattern = String::from("calendar-*");
    push_extension(&mut pattern);
    pattern
}

/// Whether `name` is a Phase 3 per-account cache file,
/// `calendar-<n>-<tenant>-<n>-<object>.bin`, or the old fixture cache. These
/// are deleted when the shared store is first written; nothing is converted.
#[must_use]
pub fn is_legacy(name: &str) -> bool {
    let mut extension = String::new();
    push_extension(&mut extension);
    let Some(body) = name
        .strip_prefix("calendar-")
        .and_then(|rest| rest.strip_suffix(extension.as_str()))
    else {
        return false;
    };
    component(body)
        .and_then(|rest| rest.strip_prefix('-'))
        .and_then(component)
        .is_some_and(str::is_empty)
}

/// Reads `<length>-<value>` and returns what follows it.
fn component(input: &str) -> Option<&str> {
    let dash = input.find('-')?;
    let digits = input.get(..dash)?;
    if digits.is_empty() || digits.len() > 2 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let length: usize = digits.parse().ok()?;
    let value = input.get(dash + 1..dash + 1 + length)?;
    let valid = length > 0
        && length <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    valid.then(|| input.get(dash + 1 + length..)).flatten()
}

/// Encodes the Calendar dataset in the Graph response format that `decode`
/// reads with the same streaming reader.
///
/// # Errors
///
/// Returns `TooLarge` when the dataset would exceed the Calendar store limit.
pub fn encode(calendar: &Calendar, refreshed: DateTime) -> Result<Vec<u8>, Error> {
    let text = calendar::encode(calendar, refreshed);
    if text.len() > MAX_CALENDAR_BYTES {
        return Err(Error::TooLarge);
    }
    Ok(text.into_bytes())
}

/// Decodes a dataset written by `encode`, showing its UTC times through
/// `time` ([`calendar::from_utc`]). `Source::Cache` drops links for the
/// first frame; `Source::Store` checks them again for the confirmed refresh.
///
/// # Errors
///
/// Returns `Invalid` for any malformed or foreign dataset, including one
/// written with local times before the store moved to UTC.
pub fn decode(
    bytes: &[u8],
    time: &calendar::TimeReader<'_>,
    source: Source,
) -> Result<Calendar, Error> {
    if source == Source::Graph {
        return Err(Error::Invalid);
    }
    calendar::parse(bytes, time, source).map_err(|_| Error::Invalid)
}
