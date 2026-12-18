use super::{Candidate, MAX_QUERY_BYTES, prefixed, read_candidates, write_candidates};
use crate::{
    auth::Owner,
    json::{Reader, Seen, push_string},
};
use alloc::{string::String, vec::Vec};
use core::fmt::Write;

pub const TTL_SECONDS: u64 = 48 * 60 * 60;
pub const MAX_QUERIES: usize = 6;
pub const MAX_ENTRY_BYTES: usize = 262_144;
pub const MAX_RECORD_BYTES: usize = 1_048_576;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    ChangedOwner,
    TooLarge,
}

impl From<crate::json::Error> for Error {
    fn from(_: crate::json::Error) -> Self {
        Self::Invalid
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CachedQuery {
    pub query: String,
    pub fetched: u64,
    pub files: Vec<Candidate>,
}

impl CachedQuery {
    fn fresh(&self, now: u64) -> bool {
        self.fetched > 0
            && self.fetched <= now.saturating_add(300)
            && now.saturating_sub(self.fetched) <= TTL_SECONDS
    }

    fn encode(&self) -> Result<String, Error> {
        if self.fetched == 0 {
            return Err(Error::Invalid);
        }
        prefixed(&self.query).map_err(|_| Error::Invalid)?;
        let mut output = String::from("{\"query\":");
        push_string(&mut output, &self.query);
        let _ = write!(output, ",\"fetched\":{},\"files\":", self.fetched);
        write_candidates(&mut output, &self.files)?;
        output.push('}');
        if output.len() > MAX_ENTRY_BYTES {
            return Err(Error::TooLarge);
        }
        Ok(output)
    }
}

#[derive(Clone)]
pub struct Cache {
    owner: Owner,
    entries: Vec<CachedQuery>,
}

impl Cache {
    #[must_use]
    pub fn new(owner: Owner) -> Self {
        Self {
            owner,
            entries: Vec::new(),
        }
    }

    #[must_use]
    pub fn get(&self, query: &str, now: u64) -> Option<&CachedQuery> {
        self.entries
            .iter()
            .find(|entry| entry.query == query && entry.fresh(now))
    }

    #[must_use]
    pub fn latest(&self, now: u64) -> Option<&CachedQuery> {
        self.entries.iter().rev().find(|entry| entry.fresh(now))
    }

    /// # Errors
    /// Rejects invalid questions, candidates or records. Does not mutate the cache on failure.
    pub fn insert(&mut self, entry: CachedQuery, now: u64) -> Result<(), Error> {
        if !entry.fresh(now) {
            return Err(Error::Invalid);
        }
        entry.encode()?;
        let mut updated = self.clone();
        updated
            .entries
            .retain(|old| old.query != entry.query && old.fresh(now));
        updated.entries.push(entry);
        while updated.entries.len() > MAX_QUERIES {
            updated.entries.remove(0);
        }
        loop {
            match updated.encode() {
                Ok(_) => break,
                Err(Error::TooLarge) if updated.entries.len() > 1 => {
                    updated.entries.remove(0);
                }
                Err(error) => return Err(error),
            }
        }
        *self = updated;
        Ok(())
    }

    /// # Errors
    /// Rejects invalid candidates or an oversized encrypted-store payload.
    pub fn encode(&self) -> Result<String, Error> {
        if self.entries.len() > MAX_QUERIES {
            return Err(Error::TooLarge);
        }
        let mut output = String::from("{\"source\":\"workiq\",\"tenant\":");
        push_string(&mut output, self.owner.tenant());
        output.push_str(",\"object\":");
        push_string(&mut output, self.owner.object());
        output.push_str(",\"entries\":[");
        for (index, entry) in self.entries.iter().enumerate() {
            if index != 0 {
                output.push(',');
            }
            output.push_str(&entry.encode()?);
            if output.len() > MAX_RECORD_BYTES - 2 {
                return Err(Error::TooLarge);
            }
        }
        output.push_str("]}");
        Ok(output)
    }

    /// # Errors
    /// Rejects malformed data, source/owner mismatches and oversized records.
    pub fn decode(bytes: &[u8], owner: Owner, now: u64) -> Result<Self, Error> {
        if bytes.len() > MAX_RECORD_BYTES {
            return Err(Error::TooLarge);
        }
        let mut reader = Reader::new(bytes)?;
        reader.begin_object()?;
        let mut seen = Seen::default();
        let (mut tenant, mut object, mut entries) = (None, None, None);
        let mut source = false;
        while let Some(key) = reader.member()? {
            match key.as_str() {
                "source" => {
                    seen.mark(0)?;
                    source = reader.string_bounded(6)? == "workiq";
                }
                "tenant" => {
                    seen.mark(1)?;
                    tenant = Some(reader.string_bounded(36)?);
                }
                "object" => {
                    seen.mark(2)?;
                    object = Some(reader.string_bounded(36)?);
                }
                "entries" => {
                    seen.mark(3)?;
                    entries = Some(read_entries(&mut reader)?);
                }
                _ => return Err(Error::Invalid),
            }
        }
        reader.finish()?;
        let stored = Owner::new(
            tenant.as_deref().ok_or(Error::Invalid)?,
            object.as_deref().ok_or(Error::Invalid)?,
        )
        .map_err(|_| Error::Invalid)?;
        if !source {
            return Err(Error::Invalid);
        }
        if stored != owner {
            return Err(Error::ChangedOwner);
        }
        let mut entries = entries.ok_or(Error::Invalid)?;
        if entries
            .iter()
            .any(|entry| entry.fetched > now.saturating_add(300))
        {
            return Err(Error::Invalid);
        }
        entries.retain(|entry| entry.fresh(now));
        Ok(Self { owner, entries })
    }
}

fn read_entries(reader: &mut Reader<'_>) -> Result<Vec<CachedQuery>, Error> {
    reader.begin_array()?;
    let mut entries: Vec<CachedQuery> = Vec::new();
    while reader.item()? {
        if entries.len() == MAX_QUERIES {
            return Err(Error::TooLarge);
        }
        let raw = reader.raw()?;
        if raw.len() > MAX_ENTRY_BYTES {
            return Err(Error::TooLarge);
        }
        let entry = read_entry(raw)?;
        if entries.iter().any(|old| old.query == entry.query) {
            return Err(Error::Invalid);
        }
        entries.push(entry);
    }
    Ok(entries)
}

fn read_entry(raw: &[u8]) -> Result<CachedQuery, Error> {
    let mut reader = Reader::new(raw)?;
    reader.begin_object()?;
    let mut seen = Seen::default();
    let (mut query, mut fetched, mut files) = (None, None, None);
    while let Some(key) = reader.member()? {
        match key.as_str() {
            "query" => {
                seen.mark(0)?;
                query = Some(reader.string_bounded(MAX_QUERY_BYTES)?);
            }
            "fetched" => {
                seen.mark(1)?;
                fetched = Some(
                    core::str::from_utf8(reader.raw()?)
                        .map_err(|_| Error::Invalid)?
                        .parse::<u64>()
                        .map_err(|_| Error::Invalid)?,
                );
            }
            "files" => {
                seen.mark(2)?;
                files = Some(read_candidates(&mut reader, false)?);
            }
            _ => return Err(Error::Invalid),
        }
    }
    let entry = CachedQuery {
        query: query.ok_or(Error::Invalid)?,
        fetched: fetched.ok_or(Error::Invalid)?,
        files: files.ok_or(Error::Invalid)?,
    };
    reader.finish()?;
    entry.encode()?;
    Ok(entry)
}
