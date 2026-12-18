//! A shared projection for native and alternative organization renderers.

use super::{Cause, Command, Group, MAX_DEPTH, Organization, Person, Vec, same};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Ancestor,
    Manager,
    Focus,
    Peer,
    Report,
}

impl Role {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ancestor => "Management chain",
            Self::Manager => "Manager",
            Self::Focus => "Selected person",
            Self::Peer => "Peer",
            Self::Report => "Direct report",
        }
    }
}

#[derive(Debug)]
pub enum Entry<'a> {
    Ancestors {
        hidden: usize,
        expanded: bool,
    },
    Person {
        person: &'a Person,
        role: Role,
        depth: u8,
    },
    More {
        command: Command,
        label: &'static str,
        cause: Option<Cause>,
    },
}

impl Organization {
    /// One projection for rendering, keyboard activation and accessibility.
    #[must_use]
    pub fn entries<'a>(&'a self, focus: &'a Person) -> Vec<Entry<'a>> {
        let mut rows = Vec::new();
        let hidden = self.explorer.ancestors.len().saturating_sub(1);
        if hidden != 0 {
            rows.push(Entry::Ancestors {
                hidden,
                expanded: self.explorer.ancestors_expanded,
            });
        }
        let visible = if self.explorer.ancestors_expanded {
            self.explorer.ancestors.len()
        } else {
            1
        };
        for person in self.explorer.ancestors.iter().take(visible).rev() {
            add_person(
                &mut rows,
                person,
                Role::Ancestor,
                0,
                focus,
                &self.explorer.focus,
            );
        }
        if let Ok(Some(manager)) = &self.manager {
            add_person(
                &mut rows,
                manager,
                Role::Manager,
                0,
                focus,
                &self.explorer.focus,
            );
        }
        rows.push(Entry::Person {
            person: focus,
            role: Role::Focus,
            depth: 0,
        });
        for person in &self.explorer.peers.members.people {
            if self.reports.as_ref().is_ok_and(|members| {
                members
                    .people
                    .iter()
                    .any(|known| same(&known.id, &person.id))
            }) {
                continue;
            }
            add_person(
                &mut rows,
                person,
                Role::Peer,
                0,
                focus,
                &self.explorer.focus,
            );
        }
        if self.directory_id().is_some() {
            add_more(
                &mut rows,
                &self.explorer.peers,
                Command::Peers,
                "Load more peers",
            );
        }
        if let Ok(reports) = &self.reports {
            self.report_entries(&mut rows, &reports.people, 1, focus);
        }
        if self.directory_id().is_some()
            && (self.explorer.reports_next.is_some()
                || self.explorer.reports_error.is_some()
                || self.reports.is_err())
        {
            rows.push(Entry::More {
                command: Command::Reports,
                label: "Load more direct reports",
                cause: self
                    .explorer
                    .reports_error
                    .or_else(|| self.reports.as_ref().err().copied()),
            });
        }
        rows
    }

    fn report_entries<'a>(
        &'a self,
        rows: &mut Vec<Entry<'a>>,
        people: &'a [Person],
        depth: u8,
        focus: &'a Person,
    ) {
        for person in people {
            if !add_person(
                rows,
                person,
                Role::Report,
                depth,
                focus,
                &self.explorer.focus,
            ) {
                continue;
            }
            if let Some(team) = self
                .explorer
                .teams
                .iter()
                .find(|team| team.expanded && same(&team.owner, &person.id))
            {
                if depth < MAX_DEPTH {
                    self.report_entries(rows, &team.group.members.people, depth + 1, focus);
                    add_more(
                        rows,
                        &team.group,
                        Command::TeamPage(person.id.clone()),
                        "Load more team members",
                    );
                }
            }
        }
    }
}

fn add_person<'a>(
    rows: &mut Vec<Entry<'a>>,
    person: &'a Person,
    role: Role,
    depth: u8,
    focus: &Person,
    directory: &str,
) -> bool {
    if same(&person.id, &focus.id)
        || same(&person.id, directory)
        || rows.iter().any(
            |row| matches!(row, Entry::Person { person: known, .. } if same(&known.id, &person.id)),
        )
    {
        return false;
    }
    rows.push(Entry::Person {
        person,
        role,
        depth,
    });
    true
}

fn add_more(rows: &mut Vec<Entry<'_>>, group: &Group, command: Command, label: &'static str) {
    if group.next.is_some() || group.error.is_some() {
        rows.push(Entry::More {
            command,
            label,
            cause: group.error,
        });
    }
}
