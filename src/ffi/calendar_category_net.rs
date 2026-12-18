//! Fetches Outlook category metadata without blocking Calendar refresh.

#[cfg(not(feature = "broker-auth"))]
use alloc::string::String;
use alloc::string::ToString;
use alloc::sync::Arc;
use companion::calendar;
use companion::calendar_categories::{self, FetchError, Snapshot};
#[cfg(not(feature = "broker-auth"))]
use companion::graph;
use companion::graph::{Cause, Endpoint};
use companion::sync;
use core::sync::atomic::{AtomicI64, Ordering};

use super::cache;
use super::net::{self, Session, store_diagnostic};
#[cfg(feature = "broker-auth")]
use super::token;
use super::{app, time, worker};

const SCOPES: [&str; 2] = ["MailboxSettings.Read", "User.Read"];

#[derive(Clone, Default)]
pub(super) struct AccountWait(Arc<AtomicI64>);

impl AccountWait {
    fn deadline(&self) -> Option<calendar::DateTime> {
        calendar::DateTime::from_seconds(self.0.load(Ordering::Acquire))
    }

    fn raise(&self, until: calendar::DateTime) {
        self.0.fetch_max(until.seconds(), Ordering::AcqRel);
    }
}

fn record_wait(
    local_wait: &AccountWait,
    until: calendar::DateTime,
    save: impl FnOnce() -> Result<(), ()>,
) -> Cause {
    local_wait.raise(until);
    if save().is_err() {
        store_diagnostic(c"OpenCompanion: category retry wait could not be saved.");
    }
    Cause::Deferred(until)
}

pub(super) enum Error {
    Cause(Cause),
    Paused,
}

pub(super) fn snapshot_is_current(snapshot: &Snapshot, owner: Option<&str>) -> bool {
    if owner.is_none_or(|owner| !snapshot.owner.eq_ignore_ascii_case(owner)) {
        return false;
    }
    #[cfg(feature = "broker-auth")]
    {
        same_broker(&snapshot.owner, &snapshot.tenant)
    }
    #[cfg(not(feature = "broker-auth"))]
    {
        snapshot.tenant.is_empty()
    }
}

fn visible_request<T>(window: usize, send: impl FnOnce() -> Result<T, Cause>) -> Result<T, Error> {
    app::visible_request(window, send)
        .ok_or(Error::Paused)?
        .map_err(Error::Cause)
}

fn fetch_category(
    session: &Session<'_>,
    directory: Option<&[u16]>,
    object: &str,
    path: &str,
    local_wait: &AccountWait,
) -> Result<alloc::vec::Vec<u8>, Cause> {
    let directory = directory.ok_or(Cause::Local)?;
    let now = time::utc_now().map_err(|_| Cause::Local)?;
    let shared = cache::category_wait(directory, object).map_err(|_| Cause::Local)?;
    if let Some(until) = shared
        .into_iter()
        .chain(local_wait.deadline())
        .filter(|until| *until > now)
        .max()
    {
        return Err(Cause::Deferred(until));
    }
    let response = session.attempt(path, None, None)?;
    if response.status == 429 {
        let now = time::utc_now_ceil().map_err(|_| Cause::Local)?;
        let wait = sync::throttle_with_server_date(
            now,
            response.status,
            response.retry_after.as_deref(),
            response.server_date.as_deref(),
        )
        .ok_or(Cause::Local)?;
        return Err(record_wait(local_wait, wait.not_before, || {
            cache::raise_category_wait(directory, object, wait.not_before).map_err(|_| ())
        }));
    }
    if response.status == 503 {
        if net::record_endpoint(
            Some(directory),
            Endpoint::Global,
            response.status,
            response.retry_after.as_deref(),
            response.server_date.as_deref(),
        )
        .is_err()
        {
            let now = time::utc_now_ceil().map_err(|_| Cause::Local)?;
            let wait = sync::throttle_with_server_date(
                now,
                response.status,
                response.retry_after.as_deref(),
                response.server_date.as_deref(),
            )
            .ok_or(Cause::Local)?;
            return Err(Cause::Deferred(wait.not_before));
        }
        return Err(net::throttle_cause(Some(directory), Endpoint::Global, 503));
    }
    if response.status == 200 {
        Ok(response.body)
    } else {
        Err(Cause::Http(response.status))
    }
}

/// The caller supplies the account confirmed by Calendar's refresh.
/// A separate worker runs this after the first calendar frame is available.
pub(super) fn load(
    directory: Option<&[u16]>,
    object: &str,
    gate: &worker::AccountGate,
    tag: usize,
    window: usize,
    local_wait: &AccountWait,
) -> Result<Snapshot, Error> {
    if !gate.is_current(tag) {
        return Err(Error::Cause(Cause::Local));
    }
    let session = Session::open(directory, &SCOPES).map_err(Error::Cause)?;

    #[cfg(feature = "broker-auth")]
    let tenant = {
        let (verified, tenant) = token::broker_identity().ok_or(Error::Cause(Cause::Token))?;
        if !verified.eq_ignore_ascii_case(object) {
            return Err(Error::Cause(Cause::Local));
        }
        tenant
    };
    #[cfg(not(feature = "broker-auth"))]
    let tenant = {
        let me = visible_request(window, || session.fetch(graph::ME_PATH, None, None))?;
        let verified =
            calendar::parse_object_id(&me).map_err(|_| Error::Cause(Cause::Malformed))?;
        if !verified.eq_ignore_ascii_case(object) {
            return Err(Error::Cause(Cause::Local));
        }
        String::new()
    };
    let now = time::utc_now()
        .map_err(|_| Error::Cause(Cause::Local))?
        .seconds();
    if let Some(directory) = directory {
        match cache::read_owned(
            directory,
            object,
            companion::cache::File::CalendarCategories,
        ) {
            Ok(Some(bytes)) => match Snapshot::decode(&bytes) {
                Some(snapshot) if snapshot.belongs_to(object, &tenant) && snapshot.fresh(now) => {
                    if !gate.is_current(tag) {
                        return Err(Error::Cause(Cause::Local));
                    }
                    #[cfg(feature = "broker-auth")]
                    if !same_broker(object, &tenant) {
                        return Err(Error::Cause(Cause::Token));
                    }
                    return Ok(snapshot);
                }
                Some(_) => {}
                None => store_diagnostic(c"OpenCompanion: category cache is malformed."),
            },
            Ok(None) => {}
            Err(_) => store_diagnostic(c"OpenCompanion: category cache unavailable."),
        }
    }
    let categories = calendar_categories::fetch_all(|path| {
        if !gate.is_current(tag) {
            return Err(Error::Cause(Cause::Local));
        }
        visible_request(window, || {
            fetch_category(&session, directory, object, path, local_wait)
        })
    })
    .map_err(|error| match error {
        FetchError::Request(error) => error,
        FetchError::Invalid => Error::Cause(Cause::Malformed),
    })?;
    if !gate.is_current(tag) {
        return Err(Error::Cause(Cause::Local));
    }
    #[cfg(feature = "broker-auth")]
    if !same_broker(object, &tenant) {
        return Err(Error::Cause(Cause::Token));
    }
    let snapshot = Snapshot {
        owner: object.to_string(),
        tenant,
        fetched: time::utc_now()
            .map_err(|_| Error::Cause(Cause::Local))?
            .seconds(),
        categories,
    };
    if let Some(directory) = directory {
        let encoded = snapshot.encode().ok_or(Error::Cause(Cause::Malformed))?;
        match cache::store_owned(
            directory,
            object,
            companion::cache::File::CalendarCategories,
            &encoded,
        ) {
            Ok(true) => {}
            Ok(false) => return Err(Error::Cause(Cause::Local)),
            Err(_) => store_diagnostic(c"OpenCompanion: category cache could not be saved."),
        }
    }
    Ok(snapshot)
}

#[cfg(feature = "broker-auth")]
fn same_broker(object: &str, tenant: &str) -> bool {
    token::broker_identity().is_some_and(|(current, current_tenant)| {
        current.eq_ignore_ascii_case(object) && current_tenant.eq_ignore_ascii_case(tenant)
    })
}

#[cfg(all(test, not(feature = "broker-auth")))]
mod tests {
    use super::{AccountWait, Cause, Snapshot, record_wait, snapshot_is_current};

    #[test]
    fn local_retry_wait_is_shared_only_with_its_account_generation() {
        let old_account = AccountWait::default();
        let old_worker = old_account.clone();
        let new_account = AccountWait::default();
        let until = companion::calendar::DateTime::from_seconds(1_000).unwrap();
        old_worker.raise(until);
        assert_eq!(old_account.deadline(), Some(until));
        assert_ne!(new_account.deadline(), Some(until));
    }

    #[test]
    fn failed_wait_persistence_still_defers_the_current_account() {
        let local = AccountWait::default();
        let until = companion::calendar::DateTime::from_seconds(1_000).unwrap();
        assert_eq!(
            record_wait(&local, until, || Err(())),
            Cause::Deferred(until)
        );
        assert_eq!(local.deadline(), Some(until));
    }

    #[test]
    fn a_result_is_applied_only_to_its_confirmed_account() {
        let snapshot = Snapshot {
            owner: "owner".into(),
            tenant: String::new(),
            fetched: 100,
            categories: alloc::vec::Vec::new(),
        };
        assert!(snapshot_is_current(&snapshot, Some("OWNER")));
        assert!(!snapshot_is_current(&snapshot, Some("other")));
        assert!(!snapshot_is_current(&snapshot, None));
        let mut wrong_tenant = snapshot;
        wrong_tenant.tenant = "other-tenant".into();
        assert!(!snapshot_is_current(&wrong_tenant, Some("owner")));
    }
}
