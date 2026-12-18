use companion::presence::{
    Presence, graph_body, graph_family, office_family, parse_graph, parse_graph_one, same_account,
};

#[test]
fn labels_and_availability_follow_the_spec_table() {
    assert!(Presence::Busy.appends_availability());
    assert!(!Presence::Away.appends_availability());
    assert_eq!(Presence::DoNotDisturb.label(), "Do not disturb");
}

#[test]
fn office_availability_maps_by_range_and_hides_unknown_values() {
    for (value, expected) in [
        (0, None),
        (2999, None),
        (3500, Some(Presence::Available)),
        (5000, Some(Presence::Available)),
        (6500, Some(Presence::Busy)),
        (7500, Some(Presence::Busy)),
        (9500, Some(Presence::DoNotDisturb)),
        (12500, Some(Presence::Away)),
        (15500, Some(Presence::Away)),
        (18500, Some(Presence::Offline)),
        (21000, None),
        (-1, None),
    ] {
        assert_eq!(office_family(value), expected, "{value}");
    }
}

#[test]
fn the_im_account_must_match_the_confirmed_address() {
    let principal = Some("Ada@Example.com");
    assert!(same_account("ada@example.com", principal, None));
    assert!(same_account("SIP:ada@example.com", principal, None));
    assert!(same_account(
        "sip:alias@example.com",
        principal,
        Some("alias@example.com")
    ));
    assert!(!same_account("sip:other@example.com", principal, None));
    assert!(!same_account("sip:ada@example.com.evil", principal, None));
    assert!(!same_account("", principal, None));
    assert!(!same_account("sip:", Some(""), None));
    assert!(!same_account("ada@example.com", None, None));
    assert!(!same_account("é", principal, None));
}

const FIRST: &str = "00000000-0000-4000-8000-000000000001";
const SECOND: &str = "00000000-0000-4000-8000-000000000002";

#[test]
fn graph_requests_are_bounded_and_reject_invalid_or_duplicate_identities() {
    assert_eq!(
        graph_body(&[FIRST]),
        Some(format!(r#"{{"ids":["{FIRST}"]}}"#))
    );
    for ids in [
        vec![],
        vec![FIRST, FIRST],
        vec!["invalid"],
        vec![FIRST; 51],
        vec!["00000000-0000-0000-0000-000000000000"],
    ] {
        assert!(graph_body(&ids).is_none());
    }
}

#[test]
fn graph_presence_matches_requested_identities_and_ignores_missing_or_unknown_states() {
    let body = format!(
        r#"{{"value":[{{"id":"{FIRST}","availability":"Busy","activity":"InAMeeting"}}]}}"#
    );
    assert_eq!(
        parse_graph(body.as_bytes(), &[FIRST, SECOND]).unwrap(),
        [(FIRST.to_string(), Presence::Busy)]
    );
    let unknown = format!(
        r#"{{"value":[{{"id":"{FIRST}","availability":"PresenceUnknown","activity":"PresenceUnknown"}}]}}"#
    );
    assert!(
        parse_graph(unknown.as_bytes(), &[FIRST])
            .unwrap()
            .is_empty()
    );
    assert!(parse_graph(body.as_bytes(), &[SECOND]).is_err());
    assert_eq!(graph_family("AvailableIdle"), Some(Presence::Available));
    assert_eq!(graph_family("BusyIdle"), Some(Presence::Busy));
    assert_eq!(graph_family("BeRightBack"), Some(Presence::Away));
    assert_eq!(graph_family("Offline"), Some(Presence::Offline));
    assert_eq!(graph_family("FutureUnknownState"), None);
}

#[test]
fn ambiguous_or_incomplete_graph_presence_fails_closed() {
    for body in [
        format!(
            r#"{{"value":[{{"id":"{FIRST}","id":"{FIRST}","availability":"Busy","activity":"Busy"}}]}}"#
        ),
        format!(
            r#"{{"value":[{{"id":"{FIRST}","availability":"Busy","availability":"Away","activity":"Busy"}}]}}"#
        ),
        format!(r#"{{"value":[{{"id":"{FIRST}","availability":"Busy"}}]}}"#),
        format!(
            r#"{{"value":[{{"id":"{FIRST}","availability":"Busy","activity":"Busy"}},{{"id":"{FIRST}","availability":"Away","activity":"Away"}}]}}"#
        ),
        r#"{"value":[],"value":[]}"#.to_string(),
        "{}".to_string(),
    ] {
        assert!(parse_graph(body.as_bytes(), &[FIRST, SECOND]).is_err());
    }
}

#[test]
fn single_presence_requires_a_valid_matching_identity_and_unambiguous_fields() {
    let valid = format!(r#"{{"id":"{FIRST}","availability":"Busy","activity":"InAMeeting"}}"#);
    assert_eq!(
        parse_graph_one(valid.as_bytes(), FIRST).unwrap(),
        Some(Presence::Busy)
    );
    assert!(parse_graph_one(valid.as_bytes(), SECOND).is_err());
    assert!(parse_graph_one(valid.as_bytes(), "invalid").is_err());
    let duplicate =
        format!(r#"{{"id":"{FIRST}","id":"{FIRST}","availability":"Busy","activity":"Busy"}}"#);
    assert!(parse_graph_one(duplicate.as_bytes(), FIRST).is_err());
    let unknown =
        format!(r#"{{"id":"{FIRST}","availability":"PresenceUnknown","activity":"Unknown"}}"#);
    assert_eq!(parse_graph_one(unknown.as_bytes(), FIRST).unwrap(), None);
}
