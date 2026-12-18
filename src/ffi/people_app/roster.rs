//! People rows, availability and meeting display data.

use super::{
    Availability, DateTime, Drill, Error, GetFocus, ICON_CALENDAR, ICON_CLOCK, Mark, Meeting, NOUN,
    PeopleUi, Person, Row, Schedule, State, String, Vec, Which, WorkingHours, availability,
    duration_text, time,
};

impl PeopleUi {
    /// The meeting's invitees as stored by Calendar.
    pub(super) fn raw_invitees(&self) -> impl Iterator<Item = &Person> {
        self.meeting
            .iter()
            .flat_map(|meeting| meeting.invitees.iter())
    }

    /// A person from any dataset, by stable ID.
    pub(super) fn person(&self, id: &str) -> Option<&Person> {
        self.people
            .iter()
            .chain(&self.saved)
            .chain(self.profile_person.iter())
            .chain(self.live.iter().flat_map(|live| live.server.iter()))
            .chain(self.raw_invitees())
            .find(|person| person.id == id)
            .or_else(|| {
                self.profile_person
                    .as_ref()
                    .filter(|person| person.id == id)
            })
    }

    /// An invitee as the directory knows them (same address), for their
    /// photo, title and favorite action; else as Calendar stored them.
    pub(super) fn resolve<'a>(&'a self, invitee: &'a Person) -> &'a Person {
        if invitee.email.is_empty() {
            return invitee;
        }
        self.people
            .iter()
            .chain(&self.saved)
            .chain(self.live.iter().flat_map(|live| live.server.iter()))
            .find(|person| person.email.eq_ignore_ascii_case(&invitee.email))
            .unwrap_or(invitee)
    }

    /// The invitees, resolved, with whether each organizes the meeting: in
    /// the meeting's order or A to Z.
    pub(super) fn invitees(&self) -> Vec<(&Person, bool)> {
        let Some(meeting) = &self.meeting else {
            return Vec::new();
        };
        let mut invitees: Vec<(&Person, bool)> = meeting
            .invitees
            .iter()
            .map(|invitee| (self.resolve(invitee), invitee.id == meeting.organizer))
            .collect();
        if self.alphabetical {
            // A stable insertion sort: at most 50 invitees are stored, and
            // the library's sorts cost kilobytes of code per call site.
            for index in 1..invitees.len() {
                let mut at = index;
                while at > 0 {
                    let (first, second) = (
                        invitees[at].0.display_name(),
                        invitees[at - 1].0.display_name(),
                    );
                    let order = self
                        .locale
                        .compare(first, second)
                        .unwrap_or_else(|_| first.cmp(second));
                    if order != core::cmp::Ordering::Less {
                        break;
                    }
                    invitees.swap(at, at - 1);
                    at -= 1;
                }
            }
        }
        invitees
    }

    /// Directory people can be favorites; invitees only Calendar knows
    /// cannot.
    pub(super) fn favoritable(&self, id: &str) -> bool {
        self.person(id).is_some() && !self.raw_invitees().any(|person| person.id == id)
    }

    /// A person's row: at rest the availability line ("Free until 15:00")
    /// or the name alone, since the badge shows presence; in search results
    /// the job title, so a role matches.
    pub(super) fn row(&self, person: &Person, search: bool) -> Row {
        let mut row = person.row(&self.locale);
        if !search {
            row.secondary = self.availability_text(person).unwrap_or_default();
        }
        row
    }

    pub(super) fn schedule(&self, person: &Person) -> Option<&Schedule> {
        let address = person.email.to_ascii_lowercase();
        self.schedules
            .iter()
            .find(|schedule| !address.is_empty() && schedule.address == address)
    }

    /// "Free until 14:30", "In a meeting" or "Out of office until …", from
    /// a schedule fetched this session; `None` without one.
    pub(super) fn availability_text(&self, person: &Person) -> Option<String> {
        let schedule = self.schedule(person)?;
        let now = time::utc_now().ok()?;
        let local = |seconds: i64| {
            let utc = DateTime::from_seconds(seconds)?;
            let local = time::to_local(utc)?;
            let today = time::to_local(now)?.date;
            if local.date == today {
                time::time(local).ok()
            } else {
                time::month_day(local.date).ok()
            }
        };
        let mut text = String::new();
        match availability::availability(schedule, now.seconds())? {
            Availability::InMeeting => text.push_str("In a meeting"),
            Availability::FreeUntil(at) => {
                text.push_str("Free until ");
                text.push_str(&local(at)?);
            }
            Availability::OutOfOfficeUntil(at) => {
                text.push_str("Out of office until ");
                text.push_str(&local(at)?);
            }
        }
        Some(text)
    }

    /// The card's extended information (docs/visual-spec.md "Extended hero
    /// intent"): presence with the next availability, the work hours in
    /// this PC's time, and their local time with the zone difference.
    pub(super) fn card_lines(&self, person: &Person) -> Vec<(Mark, String)> {
        let mut lines = Vec::new();
        let presence = self.photos.presence(&person.id);
        let next = self.availability_text(person);
        match (presence, next) {
            (Some(presence), next) => {
                let mut line = String::from(presence.label());
                if let Some(next) = next {
                    line.push_str(" \u{b7} ");
                    line.push_str(&next);
                }
                lines.push((Mark::Badge(presence), line));
            }
            (None, Some(next)) => lines.push((Mark::Icon(ICON_CALENDAR), next)),
            (None, None) => {}
        }
        if let Some(hours) = self
            .schedule(person)
            .and_then(|schedule| schedule.hours.as_ref())
        {
            lines.extend(Self::hours_lines(hours));
        }
        lines
    }

    /// "Work hours 09:00 – 17:00" (converted to this PC's time when the
    /// person's zone is known here) and "05:30 – Your time zone is 9 hours
    /// ahead" when the zones differ.
    pub(super) fn hours_lines(hours: &WorkingHours) -> Vec<(Mark, String)> {
        let mut lines = Vec::new();
        let Ok(now) = time::utc_now() else {
            return lines;
        };
        let zone = time::named_zone(&hours.zone);
        let format = |minutes: u16, zone: Option<&time::Zone>| -> Option<String> {
            let hour = minutes / 60;
            let minute = minutes % 60;
            let Some(zone) = zone else {
                let today = time::to_local(now)?;
                return time::time(DateTime {
                    hour: hour.try_into().ok()?,
                    minute: minute.try_into().ok()?,
                    second: 0,
                    ..today
                })
                .ok();
            };
            let theirs = time::to_local_in(zone, now)?;
            let start = time::to_utc_in(
                zone,
                DateTime {
                    hour: hour.try_into().ok()?,
                    minute: minute.try_into().ok()?,
                    second: 0,
                    ..theirs
                },
            )
            .ok()?;
            time::time(time::to_local(start)?).ok()
        };
        if let (Some(start), Some(end)) = (
            format(hours.start, zone.as_ref()),
            format(hours.end, zone.as_ref()),
        ) {
            lines.push((
                Mark::Icon(ICON_CALENDAR),
                companion::text::concat(&["Work hours ", &start, " \u{2013} ", &end]),
            ));
        }
        let ours = time::current_zone().ok();
        let offsets = zone.as_ref().zip(ours.as_ref()).and_then(|(theirs, ours)| {
            Some((
                time::offset_minutes(theirs, now)?,
                time::offset_minutes(ours, now)?,
            ))
        });
        if let (Some((theirs, ours)), Some(zone)) = (offsets, zone.as_ref()) {
            let difference = ours - theirs;
            if difference != 0 {
                if let Some(local) = time::to_local_in(zone, now).and_then(|at| time::time(at).ok())
                {
                    let mut line = local;
                    line.push_str(" \u{2013} Your time zone is ");
                    line.push_str(&duration_text(difference.abs()));
                    line.push_str(if difference > 0 { " ahead" } else { " behind" });
                    lines.push((Mark::Icon(ICON_CLOCK), line));
                }
            }
        }
        lines
    }

    pub(super) fn rows(&self, which: Which) -> Vec<Row> {
        let search = self.searching_mode();
        match which {
            Which::Favorites if search => Vec::new(),
            Which::Favorites => self
                .favorites
                .ids()
                .iter()
                .filter_map(|id| self.person(id))
                .map(|person| self.row(person, false))
                .collect(),
            // Search: the local tier, everyone known locally whose name,
            // email or job title has a word starting with each query word
            // (`search::Locale::matches_words`), favorites first, once each,
            // without the Best match.
            Which::Top if search => {
                let mut seen: Vec<&str> = Vec::new();
                let mut rows = Vec::new();
                let favorites = self.favorites.ids().iter().filter_map(|id| self.person(id));
                let invitees = self.raw_invitees().map(|invitee| self.resolve(invitee));
                for person in favorites.chain(&self.people).chain(invitees) {
                    if seen.contains(&person.id.as_str())
                        || self.best_id.as_deref() == Some(person.id.as_str())
                        || !self
                            .locale
                            .matches_words(&person.search_fields(), &self.query)
                    {
                        continue;
                    }
                    seen.push(&person.id);
                    rows.push(self.row(person, true));
                }
                rows
            }
            // One row per person: favorites are not repeated here.
            Which::Top => self
                .people
                .iter()
                .filter(|person| !self.favorites.contains(&person.id))
                .map(|person| self.row(person, false))
                .collect(),
            Which::Invited => self
                .invitees()
                .into_iter()
                .map(|(person, organizer)| {
                    let mut row = self.row(person, false);
                    if organizer {
                        row.secondary = String::from("Organizer");
                    }
                    row
                })
                .collect(),
        }
    }

    /// The server tier for the current query, without the Best match (the
    /// list removes people already shown locally).
    pub(super) fn server_rows(&self) -> Vec<Row> {
        self.live
            .iter()
            .filter(|live| live.server_generation == Some(self.generation))
            .flat_map(|live| live.server.iter())
            .filter(|person| self.best_id.as_deref() != Some(person.id.as_str()))
            .map(|person| self.row(person, true))
            .collect()
    }

    /// Replaces the rows of every list; focus stays on a surviving person
    /// (AGENTS.md 5.9 (9)). While searching, the first result becomes the
    /// Best match and More results follow without it.
    pub(super) fn rebuild(&mut self) -> Result<(), Error> {
        self.fill(false)
    }

    /// Fills every list with rows already matched for the query (the list
    /// does not filter them again). `reset` (a query change) clears the
    /// selection instead of keeping a surviving person (AGENTS.md 5.9 (9)).
    pub(super) fn fill(&mut self, reset: bool) -> Result<(), Error> {
        self.best_id = None;
        if self.searching_mode() {
            let (rows, server) = (self.rows(Which::Top), self.server_rows());
            let list = &mut self.lists[Which::Top as usize];
            list.set_matched(rows, server, &self.query, &self.locale, reset)?;
            let first = list.list().visible().next().map(|row| row.id.clone());
            if first.is_some() {
                self.best_id = first;
                let (rows, server) = (self.rows(Which::Top), self.server_rows());
                self.lists[Which::Top as usize].set_matched(
                    rows,
                    server,
                    &self.query,
                    &self.locale,
                    reset,
                )?;
            }
        } else {
            let rows = self.rows(Which::Top);
            self.lists[Which::Top as usize].set_matched(
                rows,
                Vec::new(),
                "",
                &self.locale,
                reset,
            )?;
        }
        for which in [Which::Favorites, Which::Invited] {
            let rows = self.rows(which);
            self.lists[which as usize].set_matched(rows, Vec::new(), "", &self.locale, reset)?;
        }
        self.recount();
        self.refresh_view()?;
        self.search_photos();
        Ok(())
    }

    /// The server tier's successful answer to the current query: whether
    /// Graph has more results than its first page. Search results have
    /// their own state, whatever the preload's.
    pub(super) fn search_found(&self) -> Option<bool> {
        self.live
            .as_ref()
            .filter(|live| self.searching_mode() && live.server_generation == Some(self.generation))
            .and_then(|live| live.server_partial)
    }

    /// The number of people the view shows.
    pub(super) fn shown(&self) -> usize {
        let len = |which: Which| self.lists[which as usize].list().len();
        if self.searching_mode() {
            len(Which::Top) + usize::from(self.best_id.is_some())
        } else if self.drill == Drill::Meeting {
            self.invited_count()
        } else {
            len(Which::Favorites) + len(Which::Top)
        }
    }

    /// The status line's list state: a successful search's own count and
    /// Partial, else the preload's state (the resting view's).
    pub(super) fn state_text(&self) -> String {
        if self.drill == Drill::None && self.searching_mode() {
            if let Some(partial) = self.search_found() {
                let shown = self.shown();
                return State::Ready { shown, partial }.text(NOUN);
            }
            return self.state.text(NOUN);
        }
        match self.state {
            State::Ready { partial: false, .. } => String::new(),
            State::Ready { partial: true, .. } => String::from("Partial results"),
            State::Sample { .. } => String::from("Sample data, no account"),
            _ => self.state.text(NOUN),
        }
    }

    pub(super) fn recount(&mut self) {
        let shown = self.shown();
        self.state = match self.state {
            State::Sample { .. } => State::Sample { shown },
            State::Ready { .. } => State::Ready {
                shown,
                partial: false,
            },
            ref other => other.clone(),
        };
    }

    /// The person actions apply to: the profile, the focused card, else the
    /// focused row in the active list.
    pub(super) fn focused(&self) -> Option<&Person> {
        if let Drill::Profile { id, .. } = &self.drill {
            return self.person(id);
        }
        // SAFETY: GetFocus reads this thread's focus window.
        let focus = unsafe { GetFocus() };
        if !focus.is_null()
            && (focus == self.best.0 || self.card_actions.iter().any(|child| child.0 == focus))
        {
            return self.card_person();
        }
        let row = self.lists[self.active as usize].focused()?;
        self.person(&row.id)
    }

    /// "Name (Organizer), Name, Name, plus N others".
    pub(super) fn banner_text(&self, meeting: &Meeting) -> String {
        let names = self.banner_names(meeting);
        let mut text = companion::text::join(&names, ", ");
        let others = self.invited_count().saturating_sub(names.len());
        if others > 0 {
            text.push_str(", plus ");
            companion::text::push_decimal(&mut text, others, 1);
            text.push_str(if others == 1 { " other" } else { " others" });
        }
        text
    }

    /// The first invitees' names, the organizer first and marked.
    pub(super) fn banner_names(&self, meeting: &Meeting) -> Vec<String> {
        let mut invitees = self.invitees_in_meeting_order(meeting);
        invitees.truncate(3);
        invitees
            .into_iter()
            .map(|(person, organizer)| {
                let mut name = companion::text::neutralize(person.display_name());
                if organizer {
                    name.push_str(" (Organizer)");
                }
                name
            })
            .collect()
    }

    /// The invitees with the organizer first (the banner's order).
    pub(super) fn invitees_in_meeting_order<'a>(
        &'a self,
        meeting: &'a Meeting,
    ) -> Vec<(&'a Person, bool)> {
        // The organizer first, the others in the meeting's order.
        let resolved =
            |invitee: &'a Person| (self.resolve(invitee), invitee.id == meeting.organizer);
        let mut invitees: Vec<(&Person, bool)> = meeting
            .invitees
            .iter()
            .map(resolved)
            .filter(|(_, organizer)| *organizer)
            .collect();
        invitees.extend(
            meeting
                .invitees
                .iter()
                .map(resolved)
                .filter(|(_, organizer)| !*organizer),
        );
        invitees
    }
}
