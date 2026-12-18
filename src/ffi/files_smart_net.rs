use super::{files_workiq_auth, time, token, worker, workiq_http};
use alloc::{string::String, vec::Vec};
use companion::{
    auth::Owner,
    files_smart::{self, Candidate},
};
use core::sync::atomic::{AtomicU32, Ordering};

pub(super) const MESSAGE: u32 = super::files_app::SMART_MESSAGE;

pub(super) struct Outcome {
    pub generation: u32,
    pub owner: Owner,
    pub query: String,
    pub result: Result<(Vec<Candidate>, u64), Failure>,
}

#[derive(Clone, Copy)]
pub(super) enum Failure {
    Credential(files_workiq_auth::Error),
    Transport(workiq_http::Error),
    Schema,
    Input,
    Clock,
}

impl Failure {
    pub(super) const fn message(self) -> &'static str {
        match self {
            Self::Credential(error) => error.message(),
            Self::Transport(error) => error.message(),
            Self::Schema => "Work IQ returned invalid file results. No automatic retry",
            Self::Input => "The question is empty, too long or contains unsupported characters",
            Self::Clock => "Could not read the clock. Results were not cached",
        }
    }
}

pub(super) fn search(
    owner: Owner,
    query: String,
    generation: u32,
    latest: &AtomicU32,
    account: usize,
    gate: &worker::AccountGate,
) -> Outcome {
    let alive = || {
        gate.is_current(account)
            && latest.load(Ordering::Acquire) == generation
            && token::broker_identity()
                .and_then(|(object, tenant)| Owner::new(&tenant, &object).ok())
                .is_some_and(|current| current == owner)
    };
    let result = (|| {
        let question = files_smart::prefixed(&query).map_err(|_| Failure::Input)?;
        let (_, credential) =
            files_workiq_auth::acquire(owner, alive).map_err(Failure::Credential)?;
        let reply =
            workiq_http::send(&credential, &question, None, alive).map_err(Failure::Transport)?;
        if !alive() {
            return Err(Failure::Transport(workiq_http::Error::Cancelled));
        }
        let files = files_smart::app_candidates(&reply.text).map_err(|_| Failure::Schema)?;
        let now = time::utc_now().map_err(|_| Failure::Clock)?.seconds();
        let fetched = u64::try_from(now).map_err(|_| Failure::Clock)?;
        if fetched == 0 {
            return Err(Failure::Clock);
        }
        Ok((files, fetched))
    })();
    Outcome {
        generation,
        owner,
        query,
        result,
    }
}
