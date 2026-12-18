use super::smart::smart_now;
use super::{Error, FilesUi, Ordering, cache, set_text};
#[cfg(feature = "native-auth")]
use companion::files_smart::CachedQuery;
use companion::{cache::File, files_smart::Cache};
use core::{ffi::c_void, ptr};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
    System::Registry::{
        HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW,
    },
};

const KEY: *const u16 = windows_sys::w!("Software\\OpenCompanion");
const VALUE: *const u16 = windows_sys::w!("FilesSmartSearch");

fn read_enabled() -> Result<bool, &'static str> {
    if cfg!(test) || super::super::window::fixture_capable() {
        return Ok(false);
    }
    let mut value = 0_u32;
    let mut size = 4;
    // SAFETY: Valid registry key, static terminated names and DWORD output.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            VALUE,
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            (&raw mut value).cast::<c_void>(),
            &raw mut size,
        )
    };
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(false);
    }
    if result != ERROR_SUCCESS || size != 4 || value > 1 {
        return Err("Couldn't read the Work IQ Ask setting");
    }
    Ok(value == 1)
}

fn save_enabled(enabled: bool) -> Result<(), &'static str> {
    if cfg!(test) || super::super::window::fixture_capable() {
        return Ok(());
    }
    let value = u32::from(enabled);
    // SAFETY: Valid registry key, static names and a DWORD read synchronously.
    let result = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            KEY,
            VALUE,
            REG_DWORD,
            (&raw const value).cast::<c_void>(),
            4,
        )
    };
    if result != ERROR_SUCCESS {
        return Err("Couldn't save the Work IQ Ask setting");
    }
    Ok(())
}

impl FilesUi {
    pub(super) fn initialize_smart(&mut self) -> Result<(), Error> {
        match read_enabled() {
            Ok(enabled) => self.smart.enabled = enabled,
            Err(text) => return self.say(text),
        }
        self.smart.restore_pending = self.smart.enabled;
        if self.restore_smart_query()? {
            self.apply_query()
        } else {
            self.smart_controls()
        }
    }

    pub(super) fn restore_smart_query(&mut self) -> Result<bool, Error> {
        if !self.smart.restore_pending {
            return Ok(false);
        }
        if !self.smart.enabled || !self.query.text.is_empty() {
            self.smart.restore_pending = false;
            return Ok(false);
        }
        if self.smart_owner().is_none() {
            return Ok(false);
        }
        self.smart.restore_pending = false;
        if let Err(text) = self.load_smart_cache() {
            self.say(text)?;
            return Ok(false);
        }
        let latest = self
            .smart
            .cache
            .as_ref()
            .and_then(|cache| cache.latest(smart_now()?))
            .cloned();
        if let Some(entry) = latest {
            self.query.text = entry.query;
            set_text(self.search.0, &self.query.text)?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn toggle_smart(&mut self) -> Result<(), Error> {
        let enabled = !self.smart.enabled;
        if let Err(text) = save_enabled(enabled) {
            return self.say(text);
        }
        self.smart.enabled = enabled;
        self.smart.restore_pending = false;
        if self.picker.is_some() {
            self.close_picker(None)?;
        }
        if self.details.is_some() {
            self.close_details()?;
        }
        self.smart_controls()?;
        self.apply_query()
    }

    pub(super) fn load_smart_cache(&mut self) -> Result<(), &'static str> {
        let owner = self
            .smart_owner()
            .ok_or("Confirm the Files account before using Work IQ")?;
        if self.smart.owner.as_ref() == Some(&owner) && self.smart.cache.is_some() {
            return Ok(());
        }
        self.smart.cache = None;
        self.smart.owner = Some(owner);
        #[cfg(test)]
        if self.smart.fixture_owner.is_some() {
            self.smart.cache = Some(Cache::new(owner));
            return Ok(());
        }
        let directory = self
            .live
            .as_ref()
            .and_then(|live| live.directory.as_deref())
            .ok_or("The account-bound Work IQ cache is unavailable")?;
        let bytes = cache::read_owned(directory, owner.object(), File::FilesSmart)
            .map_err(|_| "Couldn't read the Work IQ cache. Clear it before trying again")?;
        self.smart.cache = Some(match bytes {
            Some(bytes) => Cache::decode(
                &bytes, owner, smart_now().ok_or("Couldn't read the clock")?,
            ).map_err(|_| "The Work IQ cache is invalid or belongs to another account. Clear it before trying again")?,
            None => Cache::new(owner),
        });
        Ok(())
    }

    #[cfg(feature = "native-auth")]
    pub(super) fn save_smart_result(&mut self, fetched: u64) -> Result<(), &'static str> {
        let owner = self
            .smart_owner()
            .ok_or("The Files account changed. Results were not cached")?;
        if self.smart.owner.as_ref() != Some(&owner) {
            return Err("The Files account changed. Results were not cached");
        }
        let mut candidate = self
            .smart
            .cache
            .clone()
            .ok_or("The Work IQ cache is unavailable. Results were not cached")?;
        let now = smart_now().ok_or("Couldn't read the clock. Results were not cached")?;
        candidate
            .insert(
                CachedQuery {
                    query: self.query.text.clone(),
                    fetched,
                    files: self.smart.files.clone(),
                },
                now,
            )
            .map_err(|_| "Couldn't encode the Work IQ cache")?;
        let bytes = candidate
            .encode()
            .map_err(|_| "Couldn't encode the Work IQ cache")?;
        let directory = self
            .live
            .as_ref()
            .and_then(|live| live.directory.as_deref())
            .ok_or("The Work IQ cache is unavailable. Results were not cached")?;
        match cache::store_owned(
            directory,
            owner.object(),
            File::FilesSmart,
            bytes.as_bytes(),
        ) {
            Ok(true) => self.smart.cache = Some(candidate),
            Ok(false) => return Err("The cache account changed. Results were not cached"),
            Err(_) => return Err("Couldn't save the Work IQ cache"),
        }
        Ok(())
    }

    pub(super) fn clear_smart_cache(&mut self) -> Result<(), Error> {
        if self.smart_route() || self.smart.busy {
            self.query.generation = self.query.generation.wrapping_add(1);
            self.latest_search
                .store(self.query.generation, Ordering::Release);
        }
        self.smart.busy = false;
        self.smart.files.clear();
        self.smart.submitted = false;
        self.smart.cached = false;
        self.set_lists()?;
        self.smart_controls()?;
        let Some(owner) = self.smart_owner() else {
            return self.say("Confirm the Files account before clearing its Work IQ cache");
        };
        let empty = Cache::new(owner);
        #[cfg(test)]
        if self.smart.fixture_owner.is_some() {
            self.smart.cache = Some(empty);
            return self.say("Work IQ cache cleared");
        }
        let Some(directory) = self
            .live
            .as_ref()
            .and_then(|live| live.directory.as_deref())
        else {
            return self.say("Couldn't access the Work IQ cache");
        };
        let Ok(bytes) = empty.encode() else {
            return self.say("Couldn't encode the empty Work IQ cache");
        };
        match cache::store_owned(
            directory,
            owner.object(),
            File::FilesSmart,
            bytes.as_bytes(),
        ) {
            Ok(true) => {
                self.smart.cache = Some(empty);
                self.smart.owner = Some(owner);
                self.smart.message = None;
                self.say("Work IQ cache cleared")
            }
            Ok(false) => self.say("The cache account changed. The cache was not cleared"),
            Err(_) => self.say("Couldn't clear the Work IQ cache"),
        }
    }
}
