use companion::graph::Cause;
use companion::organization::{
    Boundary, Command, Entry, MAX_MANAGERS, MAX_PAGES, Page, Relationship, Response, Role,
};
use companion::people::Person;
use companion::persona::{Data, Load, Organization, Section, State};

fn id(number: u32) -> String {
    format!("00000000-0000-4000-8000-{number:012x}")
}

fn person(number: u32) -> Person {
    Person {
        id: id(number),
        name: format!("Person {number}"),
        email: format!("person{number}@example.test"),
        ..Person::default()
    }
}

fn page(target: u32, people: &[u32], token: Option<&str>) -> Page {
    let members = people.iter().map(|number| {
        format!(r#"{{"id":"{}","displayName":"Person {number}","mail":"person{number}@example.test"}}"#, id(*number))
    }).collect::<Vec<_>>().join(",");
    let next = token.map_or_else(String::new, |token| {
        format!(r#","@odata.nextLink":"https://graph.microsoft.com/v1.0/users/{}/directReports?$skiptoken={token}""#, id(target))
    });
    Page::parse(
        format!(r#"{{"value":[{members}]{next}}}"#).as_bytes(),
        &id(target),
    )
    .unwrap()
}

fn rows(organization: &Organization, focus: &Person) -> Vec<(String, Role, u8)> {
    organization
        .entries(focus)
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Person {
                person,
                role,
                depth,
            } => Some((person.id.clone(), role, depth)),
            Entry::More { .. } | Entry::Ancestors { .. } => None,
        })
        .collect()
}

#[test]
fn fixture_source_uses_the_same_requests_and_projection_as_people() {
    let focus = person(10);
    let mut organization =
        Organization::start(&focus.id, Ok(Some(person(9))), Ok(page(10, &[11], None))).unwrap();
    for (target, manager) in [(9, Some(8)), (8, Some(7)), (7, None)] {
        let request = organization.automatic().unwrap();
        assert_eq!(request.relationship, Relationship::Ancestor);
        assert_eq!(request.target, id(target));
        assert!(organization.complete(&request, Ok(Response::Manager(manager.map(person)))));
    }
    assert_eq!(organization.explorer.boundary, Boundary::Root);
    let peers = organization.automatic().unwrap();
    assert_eq!(peers.relationship, Relationship::Peers);
    assert_eq!(peers.target, id(9));
    assert!(organization.complete(
        &peers,
        Ok(Response::People(page(9, &[10, 12, 12, 9, 11], None)))
    ));
    assert!(organization.automatic().is_none());
    assert!(
        organization
            .begin(Command::ToggleManagers)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        rows(&organization, &focus),
        [
            (id(7), Role::Ancestor, 0),
            (id(8), Role::Ancestor, 0),
            (id(9), Role::Manager, 0),
            (id(10), Role::Focus, 0),
            (id(12), Role::Peer, 0),
            (id(11), Role::Report, 1),
        ]
    );

    let team = organization.begin(Command::Team(id(11))).unwrap().unwrap();
    assert!(organization.complete(&team, Err(Cause::Http(403))));
    assert_eq!(
        organization.retry_command(),
        Some(Command::TeamPage(id(11)))
    );
    assert_eq!(rows(&organization, &focus).len(), 6);
    assert!(organization.entries(&focus).iter().any(|entry| matches!(
        entry,
        Entry::More {
            cause: Some(Cause::Http(403)),
            ..
        }
    )));
}

#[test]
fn higher_managers_are_grouped_without_hiding_nearest_levels() {
    let focus = person(10);
    let mut organization =
        Organization::start(&focus.id, Ok(Some(person(9))), Ok(page(10, &[11], None))).unwrap();
    assert!(
        !organization
            .entries(&focus)
            .iter()
            .any(|entry| matches!(entry, Entry::Ancestors { .. }))
    );
    assert_eq!(
        organization.begin(Command::ToggleManagers),
        Err(Cause::Malformed)
    );
    for manager in [Some(8), Some(7), Some(6), Some(5), Some(4), None] {
        let request = organization.automatic().unwrap();
        assert_eq!(
            organization.begin(Command::ToggleManagers),
            Err(Cause::Local)
        );
        assert_eq!(organization.pending_request(), Some(&request));
        assert!(organization.complete(&request, Ok(Response::Manager(manager.map(person)))));
        if manager == Some(8) {
            assert!(
                !organization
                    .entries(&focus)
                    .iter()
                    .any(|entry| matches!(entry, Entry::Ancestors { .. }))
            );
        }
    }
    assert!(matches!(
        organization.entries(&focus)[0],
        Entry::Ancestors {
            hidden: 4,
            expanded: false
        }
    ));
    assert_eq!(
        rows(&organization, &focus),
        [
            (id(8), Role::Ancestor, 0),
            (id(9), Role::Manager, 0),
            (id(10), Role::Focus, 0),
            (id(11), Role::Report, 1),
        ],
        "only the two nearest managers should be visible before expansion"
    );
    assert!(
        organization
            .begin(Command::ToggleManagers)
            .unwrap()
            .is_none()
    );
    assert!(!organization.pending());
    assert!(matches!(
        organization.entries(&focus)[0],
        Entry::Ancestors {
            hidden: 4,
            expanded: true
        }
    ));
    assert_eq!(
        rows(&organization, &focus)
            .into_iter()
            .map(|(id, _, _)| id)
            .collect::<Vec<_>>(),
        [id(4), id(5), id(6), id(7), id(8), id(9), id(10), id(11)]
    );
    assert!(
        organization
            .begin(Command::ToggleManagers)
            .unwrap()
            .is_none()
    );
    assert_eq!(rows(&organization, &focus).len(), 4);
    assert_eq!(organization.explorer.ancestors.len(), 5);
    let peers = organization.automatic().unwrap();
    assert_eq!(peers.relationship, Relationship::Peers);
}

#[test]
fn chain_cycles_and_depth_boundaries_are_not_reported_as_roots() {
    let mut organization =
        Organization::start(&id(1), Ok(Some(person(2))), Ok(page(1, &[], None))).unwrap();
    let request = organization.automatic().unwrap();
    assert!(organization.complete(&request, Ok(Response::Manager(Some(person(1))))));
    assert_eq!(organization.explorer.boundary, Boundary::Cycle);
    assert_eq!(rows(&organization, &person(1)).len(), 2);

    let mut self_manager =
        Organization::start(&id(1), Ok(Some(person(1))), Ok(page(1, &[], None))).unwrap();
    assert_eq!(self_manager.explorer.boundary, Boundary::Cycle);
    assert!(self_manager.automatic().is_none());

    let mut bounded =
        Organization::start(&id(1), Ok(Some(person(100))), Ok(page(1, &[], None))).unwrap();
    for offset in 1..MAX_MANAGERS {
        let request = bounded.automatic().unwrap();
        assert_eq!(request.relationship, Relationship::Ancestor);
        let number = u32::try_from(100 + offset).unwrap();
        assert!(bounded.complete(&request, Ok(Response::Manager(Some(person(number))))));
    }
    assert_eq!(bounded.explorer.boundary, Boundary::Limit);
    assert_eq!(bounded.explorer.ancestors.len() + 1, MAX_MANAGERS);
    assert_eq!(
        bounded.automatic().unwrap().relationship,
        Relationship::Peers
    );
}

#[test]
fn denied_ancestors_preserve_reports_and_do_not_hide_available_peers() {
    let mut organization =
        Organization::start(&id(1), Ok(Some(person(2))), Ok(page(1, &[3], None))).unwrap();
    let ancestor = organization.automatic().unwrap();
    assert!(organization.complete(&ancestor, Err(Cause::Http(403))));
    let peer = organization.automatic().unwrap();
    assert!(organization.complete(&peer, Ok(Response::People(page(2, &[1, 4], None)))));
    assert_eq!(
        organization.explorer.boundary,
        Boundary::Failed(Cause::Http(403))
    );
    assert!(
        rows(&organization, &person(1))
            .iter()
            .any(|(id, role, _)| id == &person(3).id && *role == Role::Report)
    );
    let retry = organization
        .begin(organization.retry_command().unwrap())
        .unwrap()
        .unwrap();
    assert!(organization.complete(&retry, Ok(Response::Manager(None))));
    assert_eq!(organization.explorer.boundary, Boundary::Root);
    assert!(organization.automatic().is_none());
}

#[test]
fn paging_preserves_earlier_results_and_rejects_repeated_cursors() {
    let mut organization =
        Organization::start(&id(1), Ok(None), Ok(page(1, &[2], Some("a")))).unwrap();
    let first = organization.begin(Command::Reports).unwrap().unwrap();
    assert!(organization.complete(&first, Err(Cause::Http(503))));
    assert_eq!(organization.reports.as_ref().unwrap().people.len(), 1);
    let retry = organization.begin(Command::Reports).unwrap().unwrap();
    assert_eq!(first.continuation, retry.continuation);
    assert!(organization.complete(&retry, Ok(Response::People(page(1, &[2, 3], Some("b"))))));
    assert_eq!(organization.reports.as_ref().unwrap().people.len(), 2);
    let next = organization.begin(Command::Reports).unwrap().unwrap();
    assert!(organization.complete(&next, Ok(Response::People(page(1, &[4], Some("a"))))));
    assert_eq!(organization.reports.as_ref().unwrap().people.len(), 2);
    assert_eq!(organization.retry_command(), Some(Command::Reports));
}

#[test]
fn continuations_cannot_change_host_relationship_or_target() {
    let target = id(1);
    for url in [
        format!("https://example.test/v1.0/users/{target}/directReports?$skiptoken=x"),
        format!(
            "https://graph.microsoft.com.evil.test/v1.0/users/{target}/directReports?$skiptoken=x"
        ),
        format!(
            "https://graph.microsoft.com/v1.0/users/{}/directReports?$skiptoken=x",
            id(2)
        ),
        format!("https://graph.microsoft.com/v1.0/users/{target}/manager?$skiptoken=x"),
        format!("https://graph.microsoft.com/v1.0/users/{target}/directReports/extra?$skiptoken=x"),
        format!(
            "https://graph.microsoft.com/v1.0/users/{target}/directReports?$skiptoken=x#fragment"
        ),
    ] {
        let body = format!(r#"{{"value":[],"@odata.nextLink":"{url}"}}"#);
        assert!(Page::parse(body.as_bytes(), &target).is_err(), "{url}");
    }
    let crossed = page(2, &[3], Some("x"));
    let organization = Organization::start(&id(1), Ok(None), Ok(crossed)).unwrap();
    assert!(matches!(organization.reports, Err(Cause::Malformed)));
}

#[test]
fn nested_teams_collapse_and_reopen_from_cached_results() {
    let focus = person(1);
    let mut organization =
        Organization::start(&focus.id, Ok(None), Ok(page(1, &[2], None))).unwrap();
    for (parent, child) in [(2, 3), (3, 4), (4, 5)] {
        let request = organization
            .begin(Command::Team(id(parent)))
            .unwrap()
            .unwrap();
        assert!(organization.begin(Command::Reports).is_err());
        assert!(organization.complete(
            &request,
            Ok(Response::People(page(parent, &[child, 1], None)))
        ));
    }
    assert_eq!(
        organization.begin(Command::Team(id(5))),
        Err(Cause::TooLarge)
    );
    assert_eq!(rows(&organization, &focus).len(), 5);
    assert!(organization.begin(Command::Team(id(2))).unwrap().is_none());
    assert_eq!(rows(&organization, &focus).len(), 2);
    assert!(organization.begin(Command::Team(id(2))).unwrap().is_none());
    assert_eq!(rows(&organization, &focus).len(), 5);
    assert!(!organization.pending());
}

#[test]
fn profile_resume_rejects_old_relationship_results_even_for_the_same_person() {
    let mut state = State {
        section: Section::Organization,
        generation: 4,
        ..State::default()
    };
    let organization = Organization::start(&id(1), Ok(None), Ok(page(1, &[2], Some("a")))).unwrap();
    assert!(state.deliver(4, Data::Organization(Ok(organization))));
    let Load::Ready(organization) = &mut state.organization else {
        panic!("ready")
    };
    let old_request = organization.begin(Command::Reports).unwrap().unwrap();
    assert!(!state.deliver(
        3,
        Data::OrganizationUpdate(
            old_request.clone(),
            Ok(Response::People(page(1, &[3], None)))
        )
    ));
    state.resume(5);
    let Load::Ready(organization) = &mut state.organization else {
        panic!("ready")
    };
    let current = organization.begin(Command::Reports).unwrap().unwrap();
    assert!(!state.deliver(
        5,
        Data::OrganizationUpdate(old_request, Ok(Response::People(page(1, &[3], None))))
    ));
    assert!(state.deliver(
        5,
        Data::OrganizationUpdate(current, Ok(Response::People(page(1, &[4], None))))
    ));
    let Load::Ready(organization) = &state.organization else {
        panic!("ready")
    };
    assert_eq!(
        organization
            .reports
            .as_ref()
            .unwrap()
            .people
            .iter()
            .map(|person| person.id.as_str())
            .collect::<Vec<_>>(),
        [id(2).as_str(), id(4).as_str()]
    );
}

#[test]
fn interrupted_first_peer_and_team_requests_can_reload_after_back() {
    let mut organization =
        Organization::start(&id(1), Ok(Some(person(9))), Ok(page(1, &[2], None))).unwrap();
    let ancestor = organization.automatic().unwrap();
    assert!(organization.complete(&ancestor, Ok(Response::Manager(None))));
    let peers = organization.automatic().unwrap();
    assert_eq!(peers.relationship, Relationship::Peers);
    organization.interrupt();
    let resumed_peers = organization.automatic().expect("reload interrupted peers");
    assert!(!organization.complete(&peers, Ok(Response::People(page(9, &[3], None)))));
    assert!(organization.complete(&resumed_peers, Ok(Response::People(page(9, &[3], None)))));
    let team = organization.begin(Command::Team(id(2))).unwrap().unwrap();
    organization.interrupt();
    let resumed_team = organization
        .begin(Command::Team(id(2)))
        .unwrap()
        .expect("reload interrupted team");
    assert!(!organization.complete(&team, Ok(Response::People(page(2, &[4], None)))));
    assert!(organization.complete(&resumed_team, Ok(Response::People(page(2, &[4], None)))));
    assert!(organization.expanded(&id(2)));
    assert!(
        rows(&organization, &person(1))
            .iter()
            .any(|row| row.0 == id(4))
    );
}

#[test]
fn empty_or_duplicate_pages_cannot_bypass_the_page_budget() {
    let mut organization =
        Organization::start(&id(1), Ok(None), Ok(page(1, &[], Some("0")))).unwrap();
    for number in 1..=MAX_PAGES {
        let request = organization.begin(Command::Reports).unwrap().unwrap();
        assert!(organization.complete(
            &request,
            Ok(Response::People(page(1, &[], Some(&number.to_string()))))
        ));
    }

    assert_eq!(organization.begin(Command::Reports), Err(Cause::TooLarge));
    assert_eq!(organization.retry_command(), None);
    assert!(
        organization
            .entries(&person(1))
            .iter()
            .any(|entry| matches!(
                entry,
                Entry::More {
                    cause: Some(Cause::TooLarge),
                    ..
                }
            ))
    );
}
