use super::*;

const TENANT: &str = "00000000-0000-4000-8000-000000000001";
const OBJECT: &str = "00000000-0000-4000-8000-000000000002";

fn input(query: &str) -> String {
    let mut input = String::from("{\"query\":");
    push_string(&mut input, query);
    snapshot::field(&mut input, "tenant", TENANT);
    snapshot::field(&mut input, "owner", OBJECT);
    input.push('}');
    input
}

fn hits(rows: &[String]) -> String {
    format!(
        r#"{{"value":[{{"hitsContainers":[{{"hits":[{}]}}]}}]}}"#,
        rows.join(",")
    )
}

fn row(id: &str, name: &str, email: &str) -> String {
    let mut row = String::from("{\"resource\":{\"id\":");
    push_string(&mut row, id);
    snapshot::field(&mut row, "displayName", name);
    snapshot::field(&mut row, "userPrincipalName", email);
    row.push_str("}}");
    row
}

#[test]
fn mode_is_exclusive_and_does_not_intercept_people_snapshot() {
    assert!(selected(&["--files-people".into()]).unwrap());
    for argument in ["--snapshot", "--help", "--files-search", "--files-people"] {
        assert!(selected(&[argument.into(), "--files-people".into()]).is_err());
    }
    assert!(!selected(&["--snapshot".into()]).unwrap());
    assert!(!selected(&["--files-people-extra".into()]).unwrap());
}

#[test]
fn request_requires_owner_and_bounded_control_free_query() {
    for valid in [
        "an".into(),
        "é".repeat(128),
        "x".repeat(256),
        "a\"b\\c".into(),
    ] {
        assert!(Request::parse(input(&valid).as_bytes()).is_ok());
    }
    for invalid in [
        String::new(),
        "a".into(),
        " a ".into(),
        "  ".into(),
        "é".repeat(129),
        "x".repeat(257),
        "a\nb".into(),
        "a\u{202e}b".into(),
    ] {
        assert!(Request::parse(input(&invalid).as_bytes()).is_err());
    }
    let valid = input("an");
    for invalid in [
        valid.replace("\"an\"", "null"),
        valid.replace("\"an\"", "25"),
        valid.replace("\"query\":", "\"query\":\"an\",\"query\":"),
        valid.replace("\"query\":", "\"extra\":0,\"query\":"),
        valid.replace(&format!(",\"tenant\":\"{TENANT}\""), ""),
        valid.replace(&format!("\"{OBJECT}\""), "null"),
        valid.replace(TENANT, "invalid"),
        format!("{valid}{{}}"),
    ] {
        assert!(Request::parse(invalid.as_bytes()).is_err(), "{invalid}");
    }
    assert!(Request::parse(&vec![b' '; 4097]).is_err());
    assert!(Request::parse(&[0xff]).is_err());
}

#[test]
fn both_native_and_graph_owners_gate_person_search() {
    let request = Request::parse(input("an").as_bytes()).unwrap();
    assert!(
        request
            .check_owner(Owner::new(TENANT, OBJECT).unwrap())
            .is_ok()
    );
    for other in [
        Owner::new(OBJECT, OBJECT).unwrap(),
        Owner::new(TENANT, TENANT).unwrap(),
    ] {
        assert_eq!(
            request.check_owner(other).unwrap_err().stage,
            "files_owner_mismatch"
        );
    }
    assert!(
        request
            .check_account(format!(r#"{{"id":"{OBJECT}"}}"#).as_bytes())
            .is_ok()
    );
    assert_eq!(
        request
            .check_account(format!(r#"{{"id":"{TENANT}"}}"#).as_bytes())
            .unwrap_err()
            .stage,
        "files_owner_mismatch"
    );
    for body in ["{}", "invalid"] {
        assert_eq!(
            request.check_account(body.as_bytes()).unwrap_err().stage,
            "files_people_response"
        );
    }
}

#[test]
fn response_echoes_query_identity_and_only_selectable_safe_people() {
    let query = "a\"b\\c";
    let request = Request::parse(input(query).as_bytes()).unwrap();
    let mut unsupported = row("group", "Group", "group@example.invalid");
    unsupported = unsupported.replace(
        "\"id\":\"group\"",
        r#""id":"group","personType":{"class":"Group","subclass":"OrganizationUser"}"#,
    );
    let response = hits(&[
        row("person", "Example \"Person\"", "person@example.invalid"),
        row("missing", "No address", ""),
        row("unsafe", "Unsafe", "bad@example.invalid OR *"),
        row("oversized", &"x".repeat(1025), "big@example.invalid"),
        row("bad|id", "Bad ID", "bad@example.invalid"),
        unsupported,
    ]);
    let encoded = encode(&request, response.as_bytes()).unwrap();
    let encoded = std::str::from_utf8(&encoded).unwrap();
    assert!(encoded.contains(&format!("\"tenant\":\"{TENANT}\",\"owner\":\"{OBJECT}\"")));
    assert!(encoded.contains(r#""query":"a\"b\\c""#));
    assert!(encoded.contains(r#""name":"Example \"Person\"","email":"person@example.invalid""#));
    assert_eq!(encoded.matches("\"id\":").count(), 1);
    let request = Request::parse(input("a\u{2028}b").as_bytes()).unwrap();
    let encoded = encode(&request, response.as_bytes()).unwrap();
    assert!(
        std::str::from_utf8(&encoded)
            .unwrap()
            .contains("\"query\":\"a\u{2028}b\"")
    );
}

#[test]
fn response_rejects_malformed_and_oversized_result_sets() {
    let request = Request::parse(input("an").as_bytes()).unwrap();
    assert_eq!(
        encode(&request, b"{").err().unwrap().stage,
        "files_people_response"
    );
    let rows: Vec<_> = (0..26)
        .map(|index| {
            row(
                &format!("person-{index}"),
                "Example",
                "person@example.invalid",
            )
        })
        .collect();
    assert!(encode(&request, hits(&rows).as_bytes()).is_err());
    assert!(encode(&request, hits(&rows[..25]).as_bytes()).is_ok());
}
