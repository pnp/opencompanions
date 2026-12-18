use super::{Error, FilesUi, Ordering, String, Vec, set_text};
use companion::{
    auth::Owner,
    files_smart::{self, Cache, Candidate, Route},
    list::{Leading, Row},
    url::HttpsUrl,
};

pub(super) const SUBMIT_ID: usize = 409;

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent saved setting, route, progress and cache/result flags"
)]
pub(super) struct SmartState {
    pub enabled: bool,
    pub active: bool,
    pub busy: bool,
    pub submitted: bool,
    pub cached: bool,
    pub restore_pending: bool,
    pub owner: Option<Owner>,
    pub cache: Option<Cache>,
    pub files: Vec<Candidate>,
    pub message: Option<String>,
    #[cfg(test)]
    pub intercepted: Option<Vec<String>>,
    #[cfg(test)]
    pub fixture_owner: Option<Owner>,
}

impl FilesUi {
    pub(super) fn smart_route(&self) -> bool {
        self.picker.is_none()
            && files_smart::route(&self.query.text, self.smart.enabled) == Route::WorkIq
    }

    #[allow(
        clippy::unused_self,
        reason = "The receiver is used in test and native-auth builds"
    )]
    pub(super) fn smart_owner(&self) -> Option<Owner> {
        #[cfg(test)]
        if let Some(owner) = &self.smart.fixture_owner {
            return Some(*owner);
        }
        #[cfg(feature = "native-auth")]
        {
            if !self.confirmed() {
                return None;
            }
            let (object, tenant) = super::super::token::broker_identity()?;
            if self.live.as_ref()?.owner != object {
                return None;
            }
            Owner::new(&tenant, &object).ok()
        }
        #[cfg(not(feature = "native-auth"))]
        None
    }

    pub(super) fn smart_changed(&mut self) -> Result<(), Error> {
        let active = self.smart_route();
        if !active && !self.smart.active {
            return self.smart_controls();
        }
        self.smart.active = active;
        if !active {
            self.feed.set_name("Files related to you");
        }
        self.smart.busy = false;
        self.smart.submitted = false;
        self.smart.cached = false;
        self.smart.files.clear();
        self.smart.message = None;
        self.feed
            .set_rows(Vec::new(), Vec::new(), "", &self.locale)?;
        if self.smart_route() {
            match self.load_smart_cache() {
                Ok(()) => {
                    if let Some(entry) = self
                        .smart
                        .cache
                        .as_ref()
                        .and_then(|cache| cache.get(&self.query.text, smart_now()?))
                    {
                        self.smart.files = entry.files.clone();
                        self.smart.submitted = true;
                        self.smart.cached = true;
                    }
                }
                Err(text) => self.smart.message = Some(String::from(text)),
            }
        }
        self.set_lists()?;
        self.smart_controls()
    }

    pub(super) fn smart_rows(&mut self) -> Result<(), Error> {
        let actionable = self.smart.owner.is_some() && self.smart.owner == self.smart_owner();
        let rows = self
            .smart
            .files
            .iter()
            .map(|file| {
                let (kind, extension) = file.icon_hint();
                let host = HttpsUrl::new(&file.url).map_or("", HttpsUrl::host);
                let secondary = companion::text::concat(&[
                    host,
                    " \u{b7} AI candidate \u{2014} ",
                    &file.reason,
                ]);
                Row::new(
                    file.id(),
                    Leading::File { kind, extension },
                    &file.title,
                    &secondary,
                    actionable,
                )
            })
            .collect();
        self.feed.set_rows(rows, Vec::new(), "", &self.locale)?;
        self.feed.set_name("Work IQ results");
        Ok(())
    }

    pub(super) fn smart_status(&self) -> String {
        if self.smart.busy {
            return String::from("Searching with Work IQ...");
        }
        if let Some(message) = &self.smart.message {
            return message.clone();
        }
        if self.smart.submitted {
            let count = super::count_text(self.smart.files.len(), super::NOUN);
            return companion::text::concat(&[
                &count,
                if self.smart.cached {
                    " \u{b7} Work IQ cache"
                } else {
                    " \u{b7} Work IQ"
                },
            ]);
        }
        String::from("Work IQ Ask: Enter to submit; may incur charges")
    }

    pub(super) fn smart_controls(&self) -> Result<(), Error> {
        set_text(
            self.smart_submit.0,
            if self.smart.busy { "Stop" } else { "Ask" },
        )?;
        let cue = if self.smart.enabled && self.picker.is_none() {
            windows_sys::w!("Search files or ask a Microsoft 365 question")
        } else {
            windows_sys::w!("Type a file name or words in content")
        };
        // SAFETY: Live edit and static terminated cue; both messages are synchronous.
        unsafe {
            super::SendMessageW(self.search.0, super::EM_SETCUEBANNER, 1, cue as isize);
            super::SendMessageW(
                self.search.0,
                super::EM_SETLIMITTEXT,
                if self.smart.enabled {
                    files_smart::MAX_QUERY_BYTES
                } else {
                    256
                },
                0,
            );
        }
        Ok(())
    }

    pub(super) fn smart_submit(&mut self) -> Result<(), Error> {
        if !self.smart_route() {
            return Ok(());
        }
        if self.smart.busy {
            self.query.generation = self.query.generation.wrapping_add(1);
            self.latest_search
                .store(self.query.generation, Ordering::Release);
            self.smart.busy = false;
            self.smart.message = Some(String::from(
                "Stopped locally. Work IQ may already have processed the request",
            ));
            self.smart_controls()?;
            return self.say("Stopped locally. Work IQ may already have processed the request");
        }
        if files_smart::prefixed(&self.query.text).is_err() {
            return self.say("The question is too long or contains unsupported characters");
        }
        if let Err(text) = self.load_smart_cache() {
            return self.say(text);
        }
        if let Some(entry) = self
            .smart
            .cache
            .as_ref()
            .and_then(|cache| cache.get(&self.query.text, smart_now()?))
        {
            self.smart.files = entry.files.clone();
            self.smart.submitted = true;
            self.smart.cached = true;
            self.smart.message = None;
            self.notice = None;
            self.set_lists()?;
            return self.show_status();
        }
        #[cfg(test)]
        if let Some(intercepted) = &mut self.smart.intercepted {
            intercepted.push(self.query.text.clone());
            self.smart.busy = true;
            self.smart.message = None;
            self.notice = None;
            self.smart_controls()?;
            return self.show_status();
        }
        #[cfg(feature = "native-auth")]
        {
            let Some(owner) = self.smart_owner() else {
                return self.say("Confirm the Files account before using Work IQ");
            };
            let query = self.query.text.clone();
            let generation = self.query.generation;
            let latest = self.latest_search.clone();
            let account = self.account as usize;
            let gate = self.account_gate.clone();
            self.smart.files.clear();
            self.smart.busy = true;
            self.smart.cached = false;
            self.smart.submitted = false;
            self.smart.message = None;
            self.notice = None;
            let started = super::worker::start(
                self.parent,
                super::super::files_smart_net::MESSAGE,
                account,
                move || {
                    super::super::files_smart_net::search(
                        owner, query, generation, &latest, account, &gate,
                    )
                },
            );
            if !started {
                self.smart.busy = false;
                return self.say("Couldn't start the Work IQ search worker");
            }
            self.hold_progress();
            self.set_lists()?;
            self.smart_controls()?;
            self.show_status()?;
            self.position()
        }
        #[cfg(not(feature = "native-auth"))]
        self.say("Work IQ requires native sign-in")
    }

    #[cfg(feature = "native-auth")]
    pub(super) fn smart_deliver(
        &mut self,
        account: usize,
        outcome: super::super::files_smart_net::Outcome,
    ) -> Result<(), Error> {
        if account != self.account as usize
            || !self.smart_route()
            || outcome.generation != self.query.generation
            || outcome.query != self.query.text
        {
            return Ok(());
        }
        if self.smart_owner().as_ref() != Some(&outcome.owner) {
            self.smart.busy = false;
            self.smart.files.clear();
            self.smart.owner = None;
            self.smart_controls()?;
            self.set_lists()?;
            return self.say("The Files account changed. Work IQ results were discarded");
        }
        self.smart.busy = false;
        self.smart.submitted = true;
        self.notice = None;
        match outcome.result {
            Ok((files, fetched)) => {
                self.smart.files = files;
                self.smart.message = self.save_smart_result(fetched).err().map(String::from);
            }

            Err(error) => self.smart.message = Some(String::from(error.message())),
        }
        self.smart_controls()?;
        self.set_lists()?;
        self.show_status()?;
        self.position()
    }
}

pub(super) fn smart_now() -> Option<u64> {
    u64::try_from(super::time::utc_now().ok()?.seconds())
        .ok()
        .filter(|now| *now > 0)
}

#[cfg(test)]
impl FilesUi {
    pub(in super::super) fn configure_smart_for_test(&mut self, owner: Owner) {
        self.smart.fixture_owner = Some(owner);
        self.smart.intercepted = Some(Vec::new());
    }

    pub(in super::super) fn smart_requests_for_test(&self) -> usize {
        self.smart.intercepted.as_ref().map_or(0, Vec::len)
    }

    pub(in super::super) fn kind_for_test(&self) -> Option<super::Chip> {
        self.query.kind
    }

    pub(in super::super) fn smart_has_graph_file_for_test(&self) -> bool {
        self.file_at(0).is_some()
    }

    pub(in super::super) fn defer_smart_restore_for_test(&mut self) -> Result<(), Error> {
        self.smart.fixture_owner = None;
        self.query.text.clear();
        set_text(self.search.0, "")?;
        self.apply_query()?;
        self.smart.restore_pending = true;
        assert!(!self.restore_smart_query()?);
        Ok(())
    }

    pub(in super::super) fn confirm_smart_restore_for_test(
        &mut self,
        owner: Owner,
    ) -> Result<bool, Error> {
        self.smart.fixture_owner = Some(owner);
        let restored = self.restore_smart_query()?;
        if restored {
            self.apply_query()?;
        }
        Ok(restored)
    }

    pub(in super::super) fn smart_result_for_test(
        &mut self,
        generation: u32,
        files: Vec<Candidate>,
    ) -> Result<bool, Error> {
        if generation != self.query.generation || !self.smart_route() || !self.smart.busy {
            return Ok(false);
        }
        let fetched = smart_now().unwrap();
        self.smart
            .cache
            .as_mut()
            .unwrap()
            .insert(
                files_smart::CachedQuery {
                    query: self.query.text.clone(),
                    fetched,
                    files: files.clone(),
                },
                fetched,
            )
            .unwrap();
        self.smart.files = files;
        self.smart.busy = false;
        self.smart.submitted = true;
        self.smart_controls()?;
        self.set_lists()?;
        self.show_status()?;
        Ok(true)
    }
}
