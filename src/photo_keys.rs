#![forbid(unsafe_code)]
//! Tenant-bound, verified address-to-directory-ID mappings for cached photos.

use alloc::string::String;
use alloc::vec::Vec;

use crate::codec::{Reader, Writer};

const VERSION: u8 = 1;

struct Entry {
    address: String,
    id: String,
    verified: i64,
}

pub struct PhotoKeys {
    tenant: String,
    entries: Vec<Entry>,
}

impl PhotoKeys {
    #[must_use]
    pub fn new(tenant: &str) -> Option<Self> {
        crate::photos::object_id(tenant).then(|| Self {
            tenant: String::from(tenant),
            entries: Vec::new(),
        })
    }

    #[must_use]
    pub fn belongs_to(&self, tenant: &str) -> bool {
        self.tenant.eq_ignore_ascii_case(tenant)
    }

    #[must_use]
    pub fn find(&self, tenant: &str, address: &str, now: i64, ttl: i64) -> Option<&str> {
        self.belongs_to(tenant).then_some(())?;
        self.entries
            .iter()
            .find(|entry| {
                entry.address.eq_ignore_ascii_case(address)
                    && now
                        .checked_sub(entry.verified)
                        .is_some_and(|age| (0..ttl).contains(&age))
            })
            .map(|entry| entry.id.as_str())
    }

    pub fn record(&mut self, address: &str, id: &str, now: i64) -> bool {
        if !crate::files::kql_address(address)
            || address.contains('%')
            || !crate::photos::object_id(id)
        {
            return false;
        }
        self.entries
            .retain(|entry| !entry.address.eq_ignore_ascii_case(address));
        if self.entries.len() >= crate::photos::MAX_PHOTOS {
            if let Some(oldest) = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, entry)| entry.verified)
                .map(|(index, _)| index)
            {
                self.entries.remove(oldest);
            }
        }
        self.entries.push(Entry {
            address: String::from(address),
            id: String::from(id),
            verified: now,
        });
        true
    }

    pub fn prune(&mut self, now: i64, ttl: i64) {
        self.entries.retain(|entry| {
            now.checked_sub(entry.verified)
                .is_some_and(|age| (0..ttl).contains(&age))
        });
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut writer = Writer::default();
        writer.u8(VERSION);
        writer.text(&self.tenant);
        writer.u16(u16::try_from(self.entries.len()).unwrap_or(0));
        for entry in &self.entries {
            writer.text(&entry.address);
            writer.text(&entry.id);
            writer.i64(entry.verified);
        }
        writer.0
    }

    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut reader = Reader(bytes);
        if reader.u8()? != VERSION {
            return None;
        }
        let tenant = reader.text()?;
        let mut keys = Self::new(&tenant)?;
        let count = usize::from(reader.u16()?);
        if count > crate::photos::MAX_PHOTOS {
            return None;
        }
        for _ in 0..count {
            let address = reader.text()?;
            let id = reader.text()?;
            let verified = reader.i64()?;
            if keys
                .entries
                .iter()
                .any(|entry| entry.address.eq_ignore_ascii_case(&address))
                || !keys.record(&address, &id, verified)
            {
                return None;
            }
        }
        reader.is_empty().then_some(keys)
    }
}
