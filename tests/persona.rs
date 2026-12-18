use companion::graph::Cause;
use companion::json::Error;
use companion::persona::{self, Contact, Data, Load, Members, Organization, Section, State};
use std::fmt::Write;

#[test]
fn organization_nodes_keep_focus_between_manager_and_unique_reports() {
    let focus = companion::people::Person {
        id: "preview-focus".into(),
        ..companion::people::Person::default()
    };
    let manager = persona::parse_contact(include_bytes!(r"..\fixtures\persona\manager.json"))
        .unwrap()
        .person;
    let report = persona::parse_members(include_bytes!(r"..\fixtures\persona\reports.json"))
        .unwrap()
        .people
        .remove(0);
    let organization = Organization {
        manager: Ok(Some(manager.clone())),
        reports: Ok(Members {
            people: vec![
                manager.clone(),
                focus.clone(),
                report.clone(),
                report.clone(),
            ],
            more: false,
        }),
        ..Organization::default()
    };
    let nodes = organization
        .nodes(&focus)
        .map(|(person, role)| (person.id.as_str(), role))
        .collect::<Vec<_>>();
    assert_eq!(
        nodes,
        [
            (manager.id.as_str(), "Manager"),
            (focus.id.as_str(), "Selected person"),
            (report.id.as_str(), "Direct report"),
        ]
    );
    let partial = Organization {
        manager: Err(Cause::Http(403)),
        reports: organization.reports,
        ..Organization::default()
    };
    assert_eq!(
        partial
            .nodes(&focus)
            .map(|(_, role)| role)
            .collect::<Vec<_>>(),
        ["Selected person", "Direct report", "Direct report"]
    );
}

#[test]
fn presence_identity_lookup_uses_only_basic_directory_fields() {
    let path = persona::contact_identity_query("person+tag@contoso.example").unwrap();
    assert!(path.contains("person%2Btag@contoso.example"));
    assert!(path.ends_with("&$select=id,mail,userPrincipalName"));
    assert!(persona::contact_identity_query("person%27@contoso.example").is_err());
    let contact = persona::parse_contact_match(
        br#"{"value":[{"id":"00000000-0000-4000-8000-000000000001","mail":"person+tag@contoso.example","userPrincipalName":"person@contoso.example"}]}"#,
        "person+tag@contoso.example",
    ).unwrap().unwrap();
    assert_eq!(contact.person.id, "00000000-0000-4000-8000-000000000001");
}

#[test]
fn stable_contact_fields_allow_missing_mobile_and_neutralize_display_text() {
    let contact =
        persona::parse_contact(include_bytes!(r"..\fixtures\persona\contact.json")).unwrap();
    assert_eq!(contact.business, "+1 202-555-0100");
    assert!(contact.mobile.is_empty());
    assert!(!contact.fields().any(|(label, _)| label == "Mobile"));
    let contact = persona::parse_contact(
        br#"{"id":"example","displayName":"Name\u202e","mail":null,"userPrincipalName":"person@example.com","businessPhones":["555\n0100"]}"#,
    ).unwrap();
    assert_eq!(contact.person.name, "Name\u{fffd}");
    assert_eq!(contact.person.email, "person@example.com");
    assert_eq!(contact.business, "555 0100");
}

#[test]
fn directory_parsers_reject_duplicate_fields_wrong_types_and_missing_identity() {
    for input in [
        br#"{"id":"a","id":"b"}"#.as_slice(),
        br#"{"id":"a","businessPhones":{}}"#,
        br#"{"id":"a","mail":42}"#,
        br#"{"id":"a\u202e"}"#,
        br"{}",
    ] {
        assert!(persona::parse_contact(input).is_err(), "{input:?}");
    }
    for input in [
        br"{}".as_slice(),
        br#"{"value":[],"value":[]}"#,
        br#"{"value":[{"id":"a","displayName":[]}]}"#,
    ] {
        assert!(persona::parse_members(input).is_err());
    }
}

#[test]
fn organization_members_and_contact_fields_are_bounded_without_breaking_utf8() {
    let mut input = String::from(r#"{"value":["#);
    for index in 0..25 {
        if index != 0 {
            input.push(',');
        }
        write!(input, r#"{{"id":"person-{index}"}}"#).unwrap();
    }
    input.push_str("]}");
    let members = persona::parse_members(input.as_bytes()).unwrap();
    assert_eq!(members.people.len(), persona::MAX_MEMBERS);
    assert!(members.more);
    let input = format!(r#"{{"id":"example","displayName":"{}"}}"#, "é".repeat(300));
    let contact = persona::parse_contact(input.as_bytes()).unwrap();
    assert_eq!(contact.person.name.chars().count(), 256);
    assert!(
        persona::parse_members(br#"{"value":[],"@odata.nextLink":"next"}"#)
            .unwrap()
            .more
    );
}

#[test]
fn directory_paths_cannot_be_injected() {
    assert_eq!(
        persona::directory_path("11111111-2222-3333-4444-555555555555", "/manager").unwrap(),
        "/v1.0/users/11111111-2222-3333-4444-555555555555/manager"
    );
    for address in [
        "a%2fb@example.com",
        "a\" OR * @example.com",
        "../example",
        "a@example.com?x=1",
    ] {
        assert_eq!(persona::directory_path(address, ""), Err(Error::Malformed));
    }
    assert!(persona::directory_path("person@example.com", "/messages").is_err());
    let query = persona::contact_query("first+tag@example.com").unwrap();
    assert!(query.contains("mail%20eq%20%27first%2Btag@example.com%27&$top=2&"));
    for address in [
        "a%2fb@example.com",
        "a'@example.com",
        "a@example.com&$filter=x",
    ] {
        assert!(persona::contact_query(address).is_err());
    }
}

#[test]
fn directory_lookup_requires_a_unique_unpaged_mail_match_not_a_people_id_or_upn() {
    let contact = r#"{"id":"11111111-2222-3333-4444-555555555555","mail":"alice@example.com","userPrincipalName":"alice@tenant.onmicrosoft.com"}"#;
    let response = format!(r#"{{"value":[{contact}]}}"#);
    let resolved = persona::parse_contact_match(response.as_bytes(), "ALICE@example.com")
        .unwrap()
        .unwrap();
    assert_eq!(resolved.person.id, "11111111-2222-3333-4444-555555555555");
    assert_eq!(resolved.person.email, "alice@example.com");
    assert!(
        persona::parse_contact_match(br#"{"value":[]}"#, "alice@example.com")
            .unwrap()
            .is_none()
    );
    for response in [
        format!(r#"{{"value":[{contact},{contact}]}}"#),
        format!(r#"{{"value":[{contact}],"@odata.nextLink":"next"}}"#),
        format!(r#"{{"value":[{contact}]}}"#).replace("alice@example.com", "other@example.com"),
        format!(r#"{{"value":[{contact}]}}"#)
            .replace("11111111-2222-3333-4444-555555555555", "people-resource-id"),
        String::from(r#"{"value":[],"value":[]}"#),
        String::from(
            r#"{"value":[{"id":"11111111-2222-3333-4444-555555555555","mail":null,"userPrincipalName":"alice@example.com"}]}"#,
        ),
        String::from(
            r#"{"value":[{"id":"11111111-2222-3333-4444-555555555555","mail":"","userPrincipalName":"alice@example.com"}]}"#,
        ),
        String::from(
            r#"{"value":[{"id":"11111111-2222-3333-4444-555555555555","userPrincipalName":"alice@example.com"}]}"#,
        ),
        String::from(r"{}"),
    ] {
        assert!(
            persona::parse_contact_match(response.as_bytes(), "alice@example.com").is_err(),
            "{response}"
        );
    }
}

#[test]
fn changing_people_drops_details_and_rejects_the_old_persons_results() {
    let mut state = State::default();
    state.reset();
    let old = state.generation;
    assert!(state.begin(Section::Overview));
    assert!(
        !state.begin(Section::Overview),
        "Overview must not duplicate an in-flight request"
    );
    state.reset();
    assert!(!state.deliver(old, Data::Contact(Ok(Contact::default()))));
    assert!(matches!(state.contact, Load::Idle));
    assert!(state.deliver(
        state.generation,
        Data::failed(Section::Overview, Cause::Http(403))
    ));
    assert!(matches!(state.contact, Load::Failed(Cause::Http(403))));
}

#[test]
fn partial_organization_results_remain_readable_and_can_be_retried() {
    let mut state = State {
        section: Section::Organization,
        ..State::default()
    };
    assert!(state.begin(Section::Organization));
    assert!(state.deliver(
        state.generation,
        Data::Organization(Ok(Organization {
            manager: Err(Cause::Http(403)),
            reports: Ok(Members::default()),
            ..Organization::default()
        }))
    ));
    assert!(state.failed());
    assert!(matches!(&state.organization, Load::Ready(value) if value.reports.is_ok()));
    state.retry();
    assert!(state.begin(Section::Organization));
}

#[test]
fn returning_to_a_profile_preserves_ready_data_but_restarts_interrupted_requests() {
    let mut state = State::default();
    assert!(state.deliver(0, Data::Contact(Ok(Contact::default()))));
    assert!(state.begin(Section::Files));
    state.resume(9);
    assert!(matches!(state.contact, Load::Ready(_)));
    assert!(matches!(state.files, Load::Idle));
    assert!(!state.deliver(0, Data::failed(Section::Files, Cause::Local)));
    assert!(state.begin(Section::Files));
}
