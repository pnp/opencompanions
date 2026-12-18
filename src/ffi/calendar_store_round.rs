use super::{
    Calendar, CalendarSync, Date, DateTime, DeltaPage, Error, PageLink, Round, Source, StoreFile,
    String, SyncLock, SyncState, read_calendar, read_sync, remove, vec, write_calendar, write_file,
    write_sync,
};

const SECTION: &str = "calgen";
const FILES: [StoreFile; 3] = [
    StoreFile::Calendar,
    StoreFile::Calendar0,
    StoreFile::Calendar1,
];
const INVITEE_FILES: [StoreFile; 3] = [
    StoreFile::Invitees,
    StoreFile::Invitees0,
    StoreFile::Invitees1,
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Generation {
    active: u8,
    stage: Option<u8>,
    revision: u64,
    repair: bool,
}

impl Generation {
    pub(crate) fn read(sync_state: &SyncState) -> Result<Self, Error> {
        let Some((_, bytes)) = sync_state.other.iter().find(|(name, _)| name == SECTION) else {
            return Ok(Self {
                repair: sync_state.calendar.link.is_some(),
                ..Self::default()
            });
        };
        let [version @ (1 | 2), active, stage, tail @ ..] = bytes.as_slice() else {
            return Err(Error::Corrupt);
        };
        let (repair, revision) = if *version == 2 {
            let [repair @ (0 | 1), revision @ ..] = tail else {
                return Err(Error::Corrupt);
            };
            (*repair == 1, revision)
        } else {
            (true, tail)
        };
        let revision = u64::from_le_bytes(revision.try_into().map_err(|_| Error::Corrupt)?);
        let stage = match stage {
            255 => None,
            0..=2 if stage != active => Some(*stage),
            _ => return Err(Error::Corrupt),
        };
        if *active > 2
            || (stage.is_some() && !matches!(sync_state.calendar.link, Some(PageLink::Next(_))))
        {
            return Err(Error::Corrupt);
        }
        Ok(Self {
            active: *active,
            stage,
            revision,
            repair,
        })
    }

    fn file(index: u8) -> StoreFile {
        FILES[usize::from(index)]
    }

    pub(crate) fn active(self) -> StoreFile {
        Self::file(self.active)
    }

    pub(crate) const fn needs_repair(self) -> bool {
        self.repair
    }

    pub(crate) fn retained(self) -> StoreFile {
        Self::file(self.stage.unwrap_or(self.active))
    }

    pub(crate) fn active_invitees(self) -> StoreFile {
        INVITEE_FILES[usize::from(self.active)]
    }

    fn free(self) -> u8 {
        (0..=2)
            .find(|index| *index != self.active && Some(*index) != self.stage)
            .expect("three generations have a free slot")
    }

    fn store(self, state: &mut SyncState) -> Result<(), Error> {
        let mut bytes = vec![
            2,
            self.active,
            self.stage.unwrap_or(255),
            u8::from(self.repair),
        ];
        bytes.extend_from_slice(&self.revision.to_le_bytes());
        state
            .set_section(SECTION, bytes)
            .then_some(())
            .ok_or(Error::Corrupt)
    }

    pub(crate) fn forget(state: &mut SyncState) {
        state.other.retain(|(name, _)| name != SECTION);
    }
}

type Snapshot = (
    (CalendarSync, Generation),
    Result<Option<Calendar>, Error>,
    bool,
);

#[derive(Debug)]
pub(crate) enum SnapshotError {
    OwnerChanged,
    Store,
}

impl From<Error> for SnapshotError {
    fn from(_: Error) -> Self {
        Self::Store
    }
}

/// Read the exact generation and dataset that a continuation will use.
pub(crate) fn round_snapshot(
    owned: Owned<'_>,
    time: &companion::calendar::TimeReader<'_>,
) -> Result<Snapshot, SnapshotError> {
    let lock = SyncLock::acquire()?;
    let state = read_sync(owned.directory, &lock)?;
    if !state.owned_by(owned.object) {
        return Err(SnapshotError::OwnerChanged);
    }
    let generation = Generation::read(&state)?;
    let staged = generation.stage.is_some();
    let file = Generation::file(generation.stage.unwrap_or(generation.active));
    let calendar = read_calendar(owned.directory, file, time, Source::Store);
    Ok(((state.calendar, generation), calendar, staged))
}

/// Why a stored round stopped.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Interrupt<E> {
    Fetch(E),
    Clock,
    /// Another process moved Calendar's position since this round read it,
    /// or another account confirmed the store. Its own round is
    /// authoritative; this one stores nothing more.
    Conflict,
}

/// A store directory and the account Graph confirmed for it in this
/// session ([`confirm`] succeeded for `object`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Owned<'a> {
    pub directory: &'a [u16],
    pub object: &'a str,
}

/// A delta round backed by the store. `save` takes the store mutex, checks
/// that the store still belongs to the confirmed account and that
/// Calendar's position is still the one this round started from, and
/// writes an unreferenced generation. `promote` commits its selector and
/// link together in `sync.bin`, then releases the mutex.
pub(crate) struct StoreRound<'a, F, C> {
    pub store: Option<Owned<'a>>,
    pub expected: CalendarSync,
    generation: Generation,
    pending: Option<u8>,
    pub window: Date,
    pub zone: &'a str,
    /// Local round-start time used in the dataset header.
    pub refreshed: DateTime,
    /// UTC round-start time used for invitees.
    pub now: DateTime,
    clock: fn() -> Option<DateTime>,
    completed: Option<DateTime>,
    /// Full rounds keep their partial pages separate from the visible data.
    new_round: bool,
    pub fetch: F,
    reconcile: C,
    repair: bool,
    lock: Option<SyncLock>,
}

impl<'a, F, C> StoreRound<'a, F, C> {
    pub(crate) fn new(
        store: Option<Owned<'a>>,
        snapshot: (CalendarSync, Generation),
        window: Date,
        zone: &'a str,
        started: (DateTime, DateTime),
        clock: fn() -> Option<DateTime>,
        requests: (F, C),
    ) -> Self {
        Self {
            store,
            expected: snapshot.0,
            generation: snapshot.1,
            pending: None,
            window,
            zone,
            refreshed: started.0,
            now: started.1,
            clock,
            completed: None,
            new_round: false,
            fetch: requests.0,
            reconcile: requests.1,
            repair: snapshot.1.repair,
            lock: None,
        }
    }

    /// Marks pages as a full round, including a resumed staged round.
    pub(crate) const fn begin_new_round(&mut self) {
        self.new_round = true;
    }

    /// Whether every page so far was stored.
    pub(crate) const fn stored(&self) -> bool {
        self.store.is_some()
    }

    pub(crate) const fn completed(&self) -> Option<DateTime> {
        self.completed
    }
}

impl<F, C, E> Round for StoreRound<'_, F, C>
where
    F: FnMut(&str) -> Result<DeltaPage, E>,
    C: FnMut(&Calendar) -> Result<Calendar, E>,
{
    type Error = Interrupt<E>;

    fn fetch(&mut self, path: &str) -> Result<DeltaPage, Self::Error> {
        let mut page = (self.fetch)(path).map_err(Interrupt::Fetch)?;
        self.repair |= page.reconcile;
        if self.repair {
            // The final full view replaces these staged changes.
            page.changes.clear();
        }
        Ok(page)
    }

    fn complete(&mut self, dataset: &mut Calendar) -> Result<(), Self::Error> {
        if self.repair {
            *dataset = (self.reconcile)(dataset).map_err(Interrupt::Fetch)?;
            self.repair = false;
        }
        Ok(())
    }

    fn save(&mut self, dataset: &Calendar) -> Result<(), Self::Error> {
        let Some(Owned { directory, object }) = self.store else {
            return Ok(());
        };
        let Ok(lock) = SyncLock::acquire() else {
            self.store = None;
            return Ok(());
        };
        let state = read_sync(directory, &lock).map_err(|_| Interrupt::Conflict)?;
        if !state.owned_by(object)
            || state.calendar != self.expected
            || Generation::read(&state).map_err(|_| Interrupt::Conflict)? != self.generation
        {
            return Err(Interrupt::Conflict);
        }
        let slot = self.generation.free();
        if write_calendar(directory, Generation::file(slot), dataset, self.refreshed).is_err() {
            self.store = None;
            return Ok(());
        }
        let invitees = dataset.invitee_record(self.now);
        let invitee_file = INVITEE_FILES[usize::from(slot)];
        if write_file(directory, invitee_file, &invitees).is_err()
            && remove(directory, invitee_file).is_err()
        {
            self.store = None;
            return Ok(());
        }
        self.pending = Some(slot);
        self.lock = Some(lock);
        Ok(())
    }

    fn promote(&mut self, link: &PageLink) -> Result<(), Self::Error> {
        if matches!(link, PageLink::Delta(_)) {
            self.completed = Some((self.clock)().ok_or(Interrupt::Clock)?);
        }
        // Without a lock from a successful `save`, nothing is stored.
        let (Some(Owned { directory, .. }), Some(lock)) = (self.store, self.lock.take()) else {
            return Ok(());
        };
        let slot = self.pending.take().ok_or(Interrupt::Conflict)?;
        // `save` checked the owner and position under this same hold of the
        // mutex, so neither has changed.
        let mut state = read_sync(directory, &lock).map_err(|_| Interrupt::Conflict)?;
        state.calendar = CalendarSync {
            window: Some(self.window),
            zone: String::from(self.zone),
            link: Some(link.clone()),
            synced: match link {
                PageLink::Delta(_) => self.completed,
                PageLink::Next(_) => self.expected.synced,
            },
        };
        let mut generation = self.generation;
        generation.repair = self.repair;
        generation.revision = generation
            .revision
            .checked_add(1)
            .ok_or(Interrupt::Conflict)?;
        let visible = (!self.new_round && !self.repair) || matches!(link, PageLink::Delta(_));
        if visible {
            generation.active = slot;
            generation.stage = None;
        } else {
            generation.stage = Some(slot);
        }
        generation
            .store(&mut state)
            .map_err(|_| Interrupt::Conflict)?;
        if write_sync(directory, &state, &lock).is_err() {
            self.store = None;
            return Ok(());
        }
        self.generation = generation;
        self.expected = state.calendar;
        Ok(())
    }
}
