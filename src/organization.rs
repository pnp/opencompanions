#![forbid(unsafe_code)]
//! Bounded organization presentation and request state. The host owns authentication.

use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::graph::Cause;
use crate::people::Person;
use crate::persona::{Members, Organization};

mod view;

pub use view::{Entry, Role};

pub const MAX_MANAGERS: usize = 16;
pub const MAX_GROUP: usize = 100;
pub const MAX_PEOPLE: usize = 256;
pub const MAX_TEAMS: usize = 8;
pub const MAX_DEPTH: u8 = 4;
pub const MAX_PAGES: usize = 8;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Continuation(String);

impl Continuation {
    #[must_use]
    pub fn path(&self, target: &str) -> Option<&str> {
        let endpoint = crate::persona::directory_path(target, "/directReports").ok()?;
        (self.0.starts_with(&endpoint) && self.0.as_bytes().get(endpoint.len()) == Some(&b'?'))
            .then_some(self.0.as_str())
    }

    fn parse(target: &str, url: &str) -> Option<Self> {
        let endpoint = crate::persona::directory_path(target, "/directReports").ok()?;
        let path = url.strip_prefix(crate::graph::resource())?;
        if !path.starts_with(&endpoint)
            || path.as_bytes().get(endpoint.len()) != Some(&b'?')
            || path.len() <= endpoint.len() + 1
            || url.len() > crate::graph::MAX_LINK_BYTES
            || !url
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && !b"\"<>\\^`{|}#".contains(&byte))
        {
            return None;
        }
        Some(Self(path.to_string()))
    }
}

#[derive(Debug)]
pub struct Page {
    pub members: Members,
    pub next: Option<Continuation>,
}

impl Page {
    /// # Errors
    /// Rejects invalid identities, oversized pages and cross-endpoint continuations.
    pub fn parse(input: &[u8], target: &str) -> Result<Self, crate::json::Error> {
        let (members, next) = crate::persona::parse_member_fields(input)?;
        let next = next
            .filter(|value| !value.is_empty())
            .map(|value| Continuation::parse(target, &value).ok_or(crate::json::Error::Malformed))
            .transpose()?;
        if members.more != next.is_some()
            || members
                .people
                .iter()
                .any(|person| !crate::photos::object_id(&person.id))
        {
            return Err(crate::json::Error::Malformed);
        }
        Ok(Self { members, next })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Relationship {
    Manager,
    Ancestor,
    Peers,
    Reports,
    Team,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    Managers,
    ToggleManagers,
    Peers,
    Reports,
    Team(String),
    TeamPage(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    pub relationship: Relationship,
    pub target: String,
    pub continuation: Option<Continuation>,
    ticket: u64,
}

#[derive(Debug)]
pub enum Response {
    Manager(Option<Person>),
    People(Page),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Boundary {
    #[default]
    Unloaded,
    More,
    Root,
    Limit,
    Cycle,
    Failed(Cause),
}

#[derive(Debug, Default)]
struct Group {
    members: Members,
    next: Option<Continuation>,
    error: Option<Cause>,
    seen: Vec<Continuation>,
}

#[derive(Debug)]
struct Team {
    owner: String,
    expanded: bool,
    group: Group,
}

#[derive(Debug, Default)]
pub struct Explorer {
    focus: String,
    pub ancestors: Vec<Person>,
    pub boundary: Boundary,
    ancestors_expanded: bool,
    peers: Group,
    peers_started: bool,
    reports_next: Option<Continuation>,
    reports_error: Option<Cause>,
    reports_seen: Vec<Continuation>,
    teams: Vec<Team>,
    pending: Option<Request>,
    ticket: u64,
}

impl Organization {
    /// Start a view with the first two independent relationship results.
    ///
    /// # Errors
    /// Requires the host's verified directory identity, not a People resource ID.
    pub fn start(
        focus: &str,
        manager: Result<Option<Person>, Cause>,
        reports: Result<Page, Cause>,
    ) -> Result<Self, Cause> {
        if !crate::photos::object_id(focus) {
            return Err(Cause::Malformed);
        }
        let manager = manager.and_then(|person| match person {
            Some(person) if !crate::photos::object_id(&person.id) => Err(Cause::Malformed),
            other => Ok(other),
        });
        let mut result = Self {
            manager,
            reports: Ok(Members::default()),
            explorer: Box::new(Explorer {
                focus: focus.to_string(),
                ..Explorer::default()
            }),
        };
        result.explorer.boundary = match &result.manager {
            Ok(Some(person)) if same(&person.id, focus) => Boundary::Cycle,
            Ok(Some(_)) => Boundary::More,
            Ok(None) => Boundary::Root,
            Err(_) => Boundary::Unloaded,
        };
        match reports {
            Ok(page) if valid_page(&page, focus) => {
                result.explorer.reports_next = page.next;
                result.reports = Ok(page.members);
            }
            Ok(_) => result.reports = Err(Cause::Malformed),
            Err(cause) => result.reports = Err(cause),
        }
        Ok(result)
    }

    #[must_use]
    pub fn pending(&self) -> bool {
        self.explorer.pending.is_some()
    }

    #[must_use]
    pub fn pending_request(&self) -> Option<&Request> {
        self.explorer.pending.as_ref()
    }

    #[must_use]
    pub fn directory_id(&self) -> Option<&str> {
        (!self.explorer.focus.is_empty()).then_some(self.explorer.focus.as_str())
    }

    /// Cancel window-local work when restoring a profile. Its old result cannot apply.
    pub fn interrupt(&mut self) {
        if let Some(request) = self.explorer.pending.take() {
            if request.continuation.is_none() {
                match request.relationship {
                    Relationship::Peers => self.explorer.peers_started = false,
                    Relationship::Team => self
                        .explorer
                        .teams
                        .retain(|team| !same(&team.owner, &request.target)),
                    _ => {}
                }
            }
        }
        self.explorer.ticket = self.explorer.ticket.wrapping_add(1);
    }

    /// Schedule only the bounded initial chain and first peer page.
    pub fn automatic(&mut self) -> Option<Request> {
        if self.pending() || self.explorer.focus.is_empty() {
            return None;
        }
        let command = if self.explorer.boundary == Boundary::More {
            Command::Managers
        } else if self
            .manager
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .is_some_and(|person| !same(&person.id, &self.explorer.focus))
            && !self.explorer.peers_started
            && !matches!(
                self.explorer.boundary,
                Boundary::Failed(Cause::Deferred(_) | Cause::Http(429 | 503 | 504))
            )
        {
            Command::Peers
        } else {
            return None;
        };
        match self.begin(command.clone()) {
            Ok(request) => request,
            Err(cause) => {
                if command == Command::Peers {
                    self.explorer.peers.error = Some(cause);
                } else {
                    self.explorer.boundary = Boundary::Failed(cause);
                }
                None
            }
        }
    }

    /// # Errors
    /// Rejects concurrent requests, invalid targets and explicit resource limits.
    pub fn begin(&mut self, command: Command) -> Result<Option<Request>, Cause> {
        if self.pending() {
            return Err(Cause::Local);
        }
        let (relationship, target, continuation) = match command {
            Command::ToggleManagers => return self.toggle_managers().map(|()| None),
            Command::Managers if self.manager.is_err() => {
                (Relationship::Manager, self.explorer.focus.clone(), None)
            }
            Command::Managers => {
                let person = self
                    .explorer
                    .ancestors
                    .last()
                    .or_else(|| self.manager.as_ref().ok().and_then(Option::as_ref))
                    .ok_or(Cause::Malformed)?;
                if !matches!(self.explorer.boundary, Boundary::More | Boundary::Failed(_)) {
                    return Err(Cause::Malformed);
                }
                (Relationship::Ancestor, person.id.clone(), None)
            }
            Command::Peers => {
                let manager = self
                    .manager
                    .as_ref()
                    .ok()
                    .and_then(Option::as_ref)
                    .ok_or(Cause::Malformed)?;
                if same(&manager.id, &self.explorer.focus) {
                    return Err(Cause::Malformed);
                }
                if self.explorer.peers.members.people.len() >= MAX_GROUP
                    || self.explorer.peers.seen.len() >= MAX_PAGES
                    || self.total() >= MAX_PEOPLE
                {
                    self.explorer.peers.error = Some(Cause::TooLarge);
                    return Err(Cause::TooLarge);
                }
                if self.explorer.peers_started
                    && self.explorer.peers.next.is_none()
                    && self.explorer.peers.error.is_none()
                {
                    return Err(Cause::Malformed);
                }
                self.explorer.peers_started = true;
                (
                    Relationship::Peers,
                    manager.id.clone(),
                    self.explorer.peers.next.clone(),
                )
            }
            Command::Reports => {
                if self
                    .reports
                    .as_ref()
                    .is_ok_and(|members| members.people.len() >= MAX_GROUP)
                    || self.explorer.reports_seen.len() >= MAX_PAGES
                    || self.total() >= MAX_PEOPLE
                {
                    self.explorer.reports_error = Some(Cause::TooLarge);
                    return Err(Cause::TooLarge);
                }
                if self.reports.is_ok()
                    && self.explorer.reports_next.is_none()
                    && self.explorer.reports_error.is_none()
                {
                    return Err(Cause::Malformed);
                }
                (
                    Relationship::Reports,
                    self.explorer.focus.clone(),
                    self.explorer.reports_next.clone(),
                )
            }
            Command::Team(id) => {
                if !self.toggle_team(&id)? {
                    return Ok(None);
                }
                (Relationship::Team, id, None)
            }
            Command::TeamPage(id) => {
                let cursor = self.team_page(&id)?;
                (Relationship::Team, id, cursor)
            }
        };
        if !crate::photos::object_id(&target) {
            return Err(Cause::Malformed);
        }
        self.explorer.ticket = self.explorer.ticket.wrapping_add(1);
        let request = Request {
            relationship,
            target,
            continuation,
            ticket: self.explorer.ticket,
        };
        self.explorer.pending = Some(request.clone());
        Ok(Some(request))
    }

    fn toggle_managers(&mut self) -> Result<(), Cause> {
        if self.explorer.ancestors.len() < 2 {
            return Err(Cause::Malformed);
        }
        self.explorer.ancestors_expanded = !self.explorer.ancestors_expanded;
        Ok(())
    }

    fn toggle_team(&mut self, id: &str) -> Result<bool, Cause> {
        if !crate::photos::object_id(id) {
            return Err(Cause::Malformed);
        }
        if let Some(team) = self
            .explorer
            .teams
            .iter_mut()
            .find(|team| same(&team.owner, id))
        {
            team.expanded = !team.expanded;
            return Ok(false);
        }
        let depth = self.report_depth(id).ok_or(Cause::Malformed)?;
        if depth >= MAX_DEPTH
            || self.explorer.teams.len() >= MAX_TEAMS
            || self.total() >= MAX_PEOPLE
        {
            return Err(Cause::TooLarge);
        }
        self.explorer.teams.push(Team {
            owner: id.to_string(),
            expanded: true,
            group: Group::default(),
        });
        Ok(true)
    }

    fn team_page(&mut self, id: &str) -> Result<Option<Continuation>, Cause> {
        let total = self.total();
        let team = self
            .explorer
            .teams
            .iter_mut()
            .find(|team| same(&team.owner, id))
            .ok_or(Cause::Malformed)?;
        if team.group.members.people.len() >= MAX_GROUP
            || team.group.seen.len() >= MAX_PAGES
            || total >= MAX_PEOPLE
        {
            team.group.error = Some(Cause::TooLarge);
            return Err(Cause::TooLarge);
        }
        if !team.expanded || (team.group.next.is_none() && team.group.error.is_none()) {
            return Err(Cause::Malformed);
        }
        Ok(team.group.next.clone())
    }

    /// Apply only the outstanding request. The host also checks account/profile generations.
    #[must_use]
    pub fn complete(&mut self, request: &Request, result: Result<Response, Cause>) -> bool {
        if self.explorer.pending.as_ref() != Some(request) {
            return false;
        }
        self.explorer.pending = None;
        match request.relationship {
            Relationship::Manager | Relationship::Ancestor => {
                self.complete_manager(request.relationship, result);
            }
            Relationship::Reports | Relationship::Peers | Relationship::Team => {
                let available = MAX_PEOPLE.saturating_sub(self.total());
                let result = result.and_then(|response| match response {
                    Response::People(page) if valid_page(&page, &request.target) => Ok(page),
                    _ => Err(Cause::Malformed),
                });
                match request.relationship {
                    Relationship::Reports => {
                        if let Ok(members) = &mut self.reports {
                            merge(
                                members,
                                &mut self.explorer.reports_next,
                                &mut self.explorer.reports_error,
                                &mut self.explorer.reports_seen,
                                request,
                                result,
                                available,
                            );
                        } else {
                            let mut members = Members::default();
                            merge(
                                &mut members,
                                &mut self.explorer.reports_next,
                                &mut self.explorer.reports_error,
                                &mut self.explorer.reports_seen,
                                request,
                                result,
                                available,
                            );
                            self.reports = match self.explorer.reports_error {
                                Some(cause) => Err(cause),
                                None => Ok(members),
                            };
                        }
                    }
                    Relationship::Peers => {
                        let group = &mut self.explorer.peers;
                        merge(
                            &mut group.members,
                            &mut group.next,
                            &mut group.error,
                            &mut group.seen,
                            request,
                            result,
                            available,
                        );
                    }
                    Relationship::Team => {
                        if let Some(team) = self
                            .explorer
                            .teams
                            .iter_mut()
                            .find(|team| same(&team.owner, &request.target))
                        {
                            let group = &mut team.group;
                            merge(
                                &mut group.members,
                                &mut group.next,
                                &mut group.error,
                                &mut group.seen,
                                request,
                                result,
                                available,
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
        true
    }

    fn complete_manager(&mut self, relationship: Relationship, result: Result<Response, Cause>) {
        let result = result.and_then(|response| match response {
            Response::Manager(person)
                if person
                    .as_ref()
                    .is_none_or(|person| crate::photos::object_id(&person.id)) =>
            {
                Ok(person)
            }
            _ => Err(Cause::Malformed),
        });
        if relationship == Relationship::Manager {
            self.manager = result;
            self.explorer.boundary = match &self.manager {
                Ok(Some(person)) if same(&person.id, &self.explorer.focus) => Boundary::Cycle,
                Ok(Some(_)) => Boundary::More,
                Ok(None) => Boundary::Root,
                Err(_) => Boundary::Unloaded,
            };
            return;
        }
        self.explorer.boundary = match result {
            Ok(None) => Boundary::Root,
            Ok(Some(person)) => {
                if same(&person.id, &self.explorer.focus)
                    || self
                        .manager
                        .as_ref()
                        .ok()
                        .and_then(Option::as_ref)
                        .is_some_and(|manager| same(&manager.id, &person.id))
                    || self
                        .explorer
                        .ancestors
                        .iter()
                        .any(|known| same(&known.id, &person.id))
                {
                    Boundary::Cycle
                } else if self.total() >= MAX_PEOPLE {
                    Boundary::Limit
                } else {
                    self.explorer.ancestors.push(person);
                    if self.explorer.ancestors.len() + 1 >= MAX_MANAGERS {
                        Boundary::Limit
                    } else {
                        Boundary::More
                    }
                }
            }
            Err(cause) => Boundary::Failed(cause),
        };
    }

    #[must_use]
    pub fn retry_command(&self) -> Option<Command> {
        let retryable = |cause: &Cause| *cause != Cause::TooLarge;
        if self.manager.as_ref().err().is_some_and(retryable)
            || matches!(self.explorer.boundary, Boundary::Failed(cause) if retryable(&cause))
        {
            Some(Command::Managers)
        } else if self.reports.as_ref().err().is_some_and(retryable)
            || self.explorer.reports_error.as_ref().is_some_and(retryable)
        {
            Some(Command::Reports)
        } else if self.explorer.peers.error.as_ref().is_some_and(retryable) {
            Some(Command::Peers)
        } else {
            self.explorer
                .teams
                .iter()
                .find(|team| team.expanded && team.group.error.as_ref().is_some_and(retryable))
                .map(|team| Command::TeamPage(team.owner.clone()))
        }
    }

    #[must_use]
    pub fn expanded(&self, id: &str) -> bool {
        self.explorer
            .teams
            .iter()
            .any(|team| same(&team.owner, id) && team.expanded)
    }

    #[must_use]
    pub fn report_depth(&self, id: &str) -> Option<u8> {
        if same(id, &self.explorer.focus)
            || self
                .manager
                .as_ref()
                .ok()
                .and_then(Option::as_ref)
                .is_some_and(|person| same(id, &person.id))
            || self
                .explorer
                .ancestors
                .iter()
                .any(|person| same(id, &person.id))
        {
            return None;
        }
        self.report_level(self.reports.as_ref().ok()?.people.as_slice(), id, 1)
    }

    fn report_level(&self, people: &[Person], id: &str, depth: u8) -> Option<u8> {
        for person in people {
            if same(&person.id, &self.explorer.focus) {
                continue;
            }
            if same(&person.id, id) {
                return Some(depth);
            }
            if depth < MAX_DEPTH {
                if let Some(team) = self
                    .explorer
                    .teams
                    .iter()
                    .find(|team| team.expanded && same(&team.owner, &person.id))
                {
                    if let Some(found) =
                        self.report_level(&team.group.members.people, id, depth + 1)
                    {
                        return Some(found);
                    }
                }
            }
        }
        None
    }

    fn total(&self) -> usize {
        self.explorer.ancestors.len()
            + usize::from(matches!(self.manager, Ok(Some(_))))
            + 1
            + self
                .reports
                .as_ref()
                .map_or(0, |members| members.people.len())
            + self.explorer.peers.members.people.len()
            + self
                .explorer
                .teams
                .iter()
                .map(|team| team.group.members.people.len())
                .sum::<usize>()
    }
}

fn same(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

fn valid_page(page: &Page, target: &str) -> bool {
    page.members.people.len() <= crate::persona::MAX_MEMBERS
        && page.members.more == page.next.is_some()
        && page
            .members
            .people
            .iter()
            .all(|person| crate::photos::object_id(&person.id))
        && page
            .next
            .as_ref()
            .is_none_or(|next| next.path(target).is_some())
}

fn merge(
    members: &mut Members,
    next: &mut Option<Continuation>,
    error: &mut Option<Cause>,
    seen: &mut Vec<Continuation>,
    request: &Request,
    result: Result<Page, Cause>,
    available: usize,
) {
    let result =
        result.and_then(|page| {
            if page.next.as_ref().is_some_and(|next| {
                Some(next) == request.continuation.as_ref() || seen.contains(next)
            }) {
                return Err(Cause::Malformed);
            }
            let additional = page
                .members
                .people
                .iter()
                .filter(|person| {
                    !members
                        .people
                        .iter()
                        .any(|known| same(&known.id, &person.id))
                })
                .count();
            if additional > available || members.people.len() + additional > MAX_GROUP {
                return Err(Cause::TooLarge);
            }
            Ok(page)
        });
    match result {
        Ok(page) => {
            if let Some(cursor) = &request.continuation {
                seen.push(cursor.clone());
            }
            for person in page.members.people {
                if !members
                    .people
                    .iter()
                    .any(|known| same(&known.id, &person.id))
                {
                    members.people.push(person);
                }
            }
            members.more = page.next.is_some();
            *next = page.next;
            *error = None;
        }
        Err(cause) => *error = Some(cause),
    }
}
