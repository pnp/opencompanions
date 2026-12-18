use super::*;

const TENANT: &str = "00000000-0000-4000-8000-000000000001";
const OBJECT: &str = "00000000-0000-4000-8000-000000000002";
const REQUEST: &str = r#"{"query":"","kind":"all","offset":0,"tenant":null,"owner":null}"#;
const URL: &str = "https://example.sharepoint.com/docs/plan.docx?value=a%2Bb%25&x=%7B1%7D";

fn owner() -> Owner {
    Owner::new(TENANT, OBJECT).unwrap()
}

fn request(query: &str, mode: Mode) -> Request {
    let mut body = String::from("{\"query\":");
    push_string(&mut body, query);
    body.push_str(r#","kind":"all","offset":0,"tenant":null,"owner":null}"#);
    Request::parse(body.as_bytes(), mode).unwrap()
}

#[test]
fn filters_accept_defaults_and_echo_exact_identity() {
    let input = REQUEST.replace(
        "\"offset\":0",
        r#""offset":25,"activity":"edited","people":["Person@Example.invalid","other@example.invalid"]"#,
    );
    let request = Request::parse(input.as_bytes(), Mode::Search).unwrap();
    let response = encode(&request, Mode::Search, owner(), 1234, &[], true).unwrap();
    assert!(text(&response).contains(
        r#""activity":"edited","people":["Person@Example.invalid","other@example.invalid"]"#
    ));
    let default = Request::parse(REQUEST.as_bytes(), Mode::Search).unwrap();
    let response = encode(&default, Mode::Search, owner(), 1234, &[], false).unwrap();
    assert!(text(&response).contains(r#""activity":"related","people":[]"#));
}

#[test]
fn filters_reject_invalid_addresses_duplicates_and_nondefault_smart_verify() {
    for fields in [
        r#""activity":"other""#,
        r#""activity":null"#,
        r#""activity":"related","activity":"related""#,
        r#""people":[],"people":[]"#,
        r#""people":null"#,
        r#""people":["a@example.invalid","A@example.invalid"]"#,
        r#""people":["a@example.invalid OR *"]"#,
        r#""people":["a@example.invalid\n"]"#,
        r#""people":["a@example.invalid\u202e"]"#,
        r#""people":["a@example.invalid\""]"#,
        r#""people":["bad"]"#,
        r#""people":[null]"#,
        r#""people":["a@example.invalid","b@example.invalid","c@example.invalid","d@example.invalid","e@example.invalid","f@example.invalid"]"#,
    ] {
        let body = REQUEST.replace("\"offset\":0", &format!("\"offset\":0,{fields}"));
        assert!(
            Request::parse(body.as_bytes(), Mode::Search).is_err(),
            "{fields}"
        );
    }
    let verify = REQUEST
        .replace("\"tenant\":null", &format!("\"tenant\":\"{TENANT}\""))
        .replace("\"owner\":null", &format!("\"owner\":\"{OBJECT}\""));
    let smart = REQUEST.replace("\"query\":\"\"", "\"query\":\"find plans\"");
    for (body, mode) in [(verify, Mode::Verify), (smart, Mode::Smart)] {
        for fields in [
            r#""activity":"created""#,
            r#""activity":"edited""#,
            r#""activity":"shared""#,
            r#""activity":"all""#,
            r#""people":["a@example.invalid"]"#,
        ] {
            let input = body.replace("\"offset\":0", &format!("\"offset\":0,{fields}"));
            assert!(Request::parse(input.as_bytes(), mode).is_err());
        }
        let input = body.replace(
            "\"offset\":0",
            r#""offset":0,"activity":"related","people":[]"#,
        );
        assert!(Request::parse(input.as_bytes(), mode).is_ok());
    }
}

fn document() -> Document {
    Document {
        id: "synthetic-file".into(),
        name: "plan.docx".into(),
        location: "Synthetic site".into(),
        web: URL.into(),
        reason: "Search result".into(),
        modified: None,
        modified_by: None,
    }
}

fn text(encoded: &Secret) -> &str {
    std::str::from_utf8(encoded).unwrap()
}

#[test]
fn modes_are_exact_and_exclusive_and_resources_stay_separate() {
    for (argument, expected) in [
        ("--files-search", Mode::Search),
        ("--files-smart", Mode::Smart),
        ("--files-verify", Mode::Verify),
    ] {
        assert_eq!(mode(&[argument.into()]).unwrap(), Some(expected));
        for extra in [
            "--help",
            "--snapshot",
            "--files-smart",
            "--files-verify",
            argument,
        ] {
            assert!(mode(&[argument.into(), extra.into()]).is_err());
        }
    }
    assert_eq!(mode(&["--files".into()]).unwrap(), None);
    assert_eq!(mode(&["--files-search-extra".into()]).unwrap(), None);
    assert_eq!(
        Mode::Search.scopes().to_str().unwrap(),
        "https://graph.microsoft.com/User.Read https://graph.microsoft.com/Sites.Read.All"
    );
    assert_eq!(
        Mode::Smart.scopes().to_str().unwrap(),
        "api://workiq.svc.cloud.microsoft/.default"
    );
}

#[test]
fn requests_reject_unknown_duplicate_missing_and_wrongly_typed_fields() {
    assert!(Request::parse(REQUEST.as_bytes(), Mode::Search).is_ok());
    assert!(Request::parse(br#"{"query":"","kind":"all","offset":0}"#, Mode::Search).is_ok());
    for bad in [
        REQUEST.replace("\"offset\":0", "\"offset\":0,\"offset\":0"),
        REQUEST.replace("\"tenant\":null", "\"unknown\":null"),
        REQUEST.replace(",\"owner\":null", ""),
        REQUEST.replace("\"query\":\"\"", "\"query\":null"),
        REQUEST.replace("\"all\"", "\"other\""),
        REQUEST.replace("\"offset\":0", "\"offset\":-1"),
        REQUEST.replace("\"offset\":0", "\"offset\":1.0"),
        REQUEST.replace("\"offset\":0", "\"offset\":1e2"),
        REQUEST.replace("\"offset\":0", "\"offset\":2001"),
        REQUEST.replace("\"offset\":0", "\"offset\":true"),
        REQUEST.replace("\"offset\":0", "\"offset\":\"0\""),
        format!("{REQUEST}{{}}"),
    ] {
        assert!(
            Request::parse(bad.as_bytes(), Mode::Search).is_err(),
            "{bad}"
        );
    }
    assert!(Request::parse(&[0xff], Mode::Search).is_err());
    assert!(Request::parse(&vec![b' '; 4097], Mode::Search).is_err());
    let last = REQUEST.replace("\"offset\":0", "\"offset\":2000");
    assert_eq!(
        Request::parse(last.as_bytes(), Mode::Search)
            .unwrap()
            .offset,
        2000
    );
}

#[test]
fn verify_requires_cached_identity_and_never_accepts_search_or_smart_input() {
    let bound = REQUEST
        .replace("\"tenant\":null", &format!("\"tenant\":\"{TENANT}\""))
        .replace("\"owner\":null", &format!("\"owner\":\"{OBJECT}\""));
    let request = Request::parse(bound.as_bytes(), Mode::Verify).unwrap();
    assert!(request.check_owner(owner()).is_ok());
    for bad in [
        REQUEST.to_owned(),
        r#"{"query":"","kind":"all","offset":0}"#.to_owned(),
        bound.replace("\"query\":\"\"", "\"query\":\"find plans\""),
        bound.replace("\"all\"", "\"word\""),
        bound.replace("\"offset\":0", "\"offset\":25"),
    ] {
        assert!(Request::parse(bad.as_bytes(), Mode::Verify).is_err());
    }
    assert_eq!(
        Mode::Verify.scopes().to_str().unwrap(),
        "https://graph.microsoft.com/User.Read"
    );
    let response = encode(&request, Mode::Verify, owner(), 1234, &[], false).unwrap();
    assert!(text(&response).contains(r#""source":"graph","more":false,"files":[]"#));
    assert!(encode(&request, Mode::Verify, owner(), 1, &[document()], false).is_err());
}

#[test]
fn request_identity_is_complete_valid_and_checked_before_service_calls() {
    let bound = REQUEST
        .replace("\"tenant\":null", &format!("\"tenant\":\"{TENANT}\""))
        .replace("\"owner\":null", &format!("\"owner\":\"{OBJECT}\""));
    let bound = Request::parse(bound.as_bytes(), Mode::Search).unwrap();
    assert!(bound.expected_owner == Some(owner()));
    assert!(bound.check_owner(owner()).is_ok());
    for invalid in [
        REQUEST.replace("\"tenant\":null", &format!("\"tenant\":\"{TENANT}\"")),
        REQUEST.replace("\"owner\":null", &format!("\"owner\":\"{OBJECT}\"")),
        REQUEST.replace(
            "\"tenant\":null,\"owner\":null",
            r#""tenant":"invalid","owner":"00000000-0000-4000-8000-000000000002""#,
        ),
        REQUEST.replace(
            "\"tenant\":null,\"owner\":null",
            r#""tenant":"00000000-0000-4000-8000-000000000001","owner":"00000000-0000-0000-0000-000000000000""#,
        ),
    ] {
        assert!(Request::parse(invalid.as_bytes(), Mode::Search).is_err());
    }
    let mut network_calls = 0;
    for other in [
        Owner::new(OBJECT, OBJECT).unwrap(),
        Owner::new(TENANT, TENANT).unwrap(),
    ] {
        let error = bound
            .check_owner(other)
            .map(|()| network_calls += 1)
            .unwrap_err();
        assert_eq!(error.stage, "files_owner_mismatch");
    }
    assert_eq!(network_calls, 0);
    assert!(
        Request::parse(REQUEST.as_bytes(), Mode::Search)
            .unwrap()
            .check_owner(owner())
            .is_ok()
    );
}

#[test]
fn query_limits_are_utf8_bytes_and_smart_has_no_filter_or_paging() {
    assert_eq!(request(&"é".repeat(1024), Mode::Search).query.len(), 2048);
    let maximum = request(&"é".repeat(1024), Mode::Smart);
    assert!(workiq_probe::prefixed(&maximum.query).unwrap().len() <= 4096);
    for query in ["é".repeat(1025), "a\nb".into(), "x\u{202e}y".into()] {
        let mut body = String::from("{\"query\":");
        push_string(&mut body, &query);
        body.push_str(r#","kind":"all","offset":0,"tenant":null,"owner":null}"#);
        for mode in [Mode::Search, Mode::Smart] {
            assert!(Request::parse(body.as_bytes(), mode).is_err());
        }
    }
    for invalid in [
        REQUEST.to_owned(),
        REQUEST.replace("\"query\":\"\"", "\"query\":\"   \""),
        REQUEST
            .replace("\"query\":\"\"", "\"query\":\"plan\"")
            .replace("\"all\"", "\"word\""),
        REQUEST
            .replace("\"query\":\"\"", "\"query\":\"plan\"")
            .replace("\"offset\":0", "\"offset\":25"),
    ] {
        assert!(Request::parse(invalid.as_bytes(), Mode::Smart).is_err());
    }
}

#[test]
fn local_time_metadata_is_bounded_paired_and_preserved_for_workiq() {
    let base = r#"{"query":"files from yesterday","kind":"all","offset":0"#;
    for offset in [-840, -60, 0, 60, 840] {
        let body = format!(r#"{base},"timeZone":"Europe/Oslo","utcOffsetMinutes":{offset}}}"#);
        for mode in [Mode::Search, Mode::Smart] {
            let request = Request::parse(body.as_bytes(), mode).unwrap();
            assert_eq!(request.time_zone, "Europe/Oslo");
            assert_eq!(request.utc_offset_minutes, offset);
            let outgoing = companion::workiq::request_at(
                &workiq_probe::prefixed(&request.query).unwrap(),
                None,
                OBJECT,
                &request.time_zone,
                request.utc_offset_minutes,
            )
            .unwrap();
            assert!(outgoing.contains(r#""timeZone":"Europe/Oslo""#));
            assert!(outgoing.contains(&format!("\"timeZoneOffset\":{offset}")));
        }
    }
    for metadata in [
        r#""timeZone":"Europe/Oslo""#.to_owned(),
        r#""utcOffsetMinutes":60"#.to_owned(),
        r#""timeZone":"","utcOffsetMinutes":0"#.to_owned(),
        r#""timeZone":"bad\nzone","utcOffsetMinutes":0"#.to_owned(),
        r#""timeZone":"UTC","utcOffsetMinutes":841"#.to_owned(),
        r#""timeZone":"UTC","utcOffsetMinutes":-841"#.to_owned(),
        r#""timeZone":"UTC","utcOffsetMinutes":0.0"#.to_owned(),
        r#""timeZone":"UTC","utcOffsetMinutes":"0""#.to_owned(),
        r#""timeZone":"UTC","utcOffsetMinutes":0,"utcOffsetMinutes":0"#.to_owned(),
        format!(r#""timeZone":"{}","utcOffsetMinutes":0"#, "x".repeat(129)),
    ] {
        let body = format!("{base},{metadata}}}");
        assert!(Request::parse(body.as_bytes(), Mode::Smart).is_err());
    }
    assert_eq!(request("plan", Mode::Smart).time_zone, "UTC");
}

#[test]
fn graph_verifies_me_and_preserves_owner_scope_without_address() {
    let account =
        format!(r#"{{"id":"{OBJECT}","mail":"fixture@example.invalid","userPrincipalName":null}}"#);
    let address = account_address(account.as_bytes(), owner()).unwrap();
    assert_eq!(address.as_deref(), Some("fixture@example.invalid"));
    assert_eq!(
        account_address(format!(r#"{{"id":"{TENANT}"}}"#).as_bytes(), owner())
            .unwrap_err()
            .stage,
        "files_owner_mismatch"
    );
    assert_eq!(
        account_address(
            format!(r#"{{"id":"{OBJECT}","mail":"bad\" OR *"}}"#).as_bytes(),
            owner()
        )
        .unwrap(),
        None
    );
    let request = request("", Mode::Search);
    let (personal, is_personal) = graph_query(&request, owner(), address.as_deref()).unwrap();
    assert!(is_personal);
    assert!(personal.contains("ModifierAADIDs:"));
    assert!(personal.contains("fixture@example.invalid"));
    assert!(personal.contains("\"size\":25"));
    let (fallback, is_personal) = graph_query(&request, owner(), None).unwrap();
    assert!(is_personal);
    assert!(fallback.contains(&format!("ModifierAADIDs:{OBJECT}")));
    assert!(!fallback.contains("OWSUSER"));
    assert!(fallback.contains("\"size\":25"));
}

#[test]
fn graph_search_uses_literal_text_and_shared_type_restrictions() {
    let request_json = REQUEST
        .replace("\"query\":\"\"", "\"query\":\"plan OR author:someone\"")
        .replace("\"all\"", "\"pdf\"")
        .replace("\"offset\":0", "\"offset\":25");
    let request = Request::parse(request_json.as_bytes(), Mode::Search).unwrap();
    let (body, personal) = graph_query(&request, owner(), Some("fixture@example.invalid")).unwrap();
    assert!(personal);
    assert!(body.contains(r#""queryString":"\"plan OR author:someone\"""#));
    assert!(body.contains("filetype:pdf"));
    assert!(body.contains("\"from\":25"));
    assert!(body.contains("OWSUSER"));
    assert!(body.contains(&format!("ModifierAADIDs:{OBJECT}")));
    assert!(!body.contains("sortProperties"));
    for query in ["plan\\\" OR *", "plan\\\\anything"] {
        let input = REQUEST.replace("\"query\":\"\"", &format!("\"query\":\"{query}\""));
        assert!(Request::parse(input.as_bytes(), Mode::Search).is_err());
    }
}

#[test]
fn activity_and_people_scopes_do_not_silently_broaden_without_own_address() {
    let me = "me@example.invalid";
    for (activity, property) in [
        ("created", "AuthorOWSUSER"),
        ("edited", "EditorOWSUSER"),
        ("shared", "SharedWithUsersOWSUSER"),
    ] {
        let body = REQUEST.replace(
            "\"offset\":0",
            &format!(r#""offset":0,"activity":"{activity}""#),
        );
        let request = Request::parse(body.as_bytes(), Mode::Search).unwrap();
        let scope = scope_query(&request, owner(), Some(me)).unwrap().unwrap();
        assert_eq!(scope, format!("{property}:\"{me}\""));
        for unavailable in [None, Some("bad\" OR *")] {
            assert_eq!(
                graph_query(&request, owner(), unavailable)
                    .unwrap_err()
                    .stage,
                "files_account_address"
            );
        }
        let body = body.replace(
            "\"offset\":0",
            r#""offset":0,"people":["Person@Example.invalid","other@example.invalid"]"#,
        );
        let request = Request::parse(body.as_bytes(), Mode::Search).unwrap();
        let scope = scope_query(&request, owner(), Some(me)).unwrap().unwrap();
        let person_property = if activity == "edited" {
            "EditorOWSUSER"
        } else {
            "AuthorOWSUSER"
        };
        assert!(scope.contains(&format!("{person_property}:\"Person@Example.invalid\"")));
        assert!(scope.contains(&format!("{person_property}:\"other@example.invalid\"")));
        assert!(scope.contains(") OR ("));
        assert!(!scope.contains("ModifierAADIDs"));
        if activity == "shared" {
            assert_eq!(
                scope
                    .matches(&format!("AND SharedWithUsersOWSUSER:\"{me}\""))
                    .count(),
                2
            );
            assert!(graph_query(&request, owner(), None).is_err());
            assert!(graph_query(&request, owner(), Some("bad\" OR *")).is_err());
        } else {
            assert!(graph_query(&request, owner(), None).is_ok());
            assert!(!scope.contains(me));
        }
    }
    for activity in ["related", "all"] {
        let body = REQUEST.replace(
            "\"offset\":0",
            &format!(r#""offset":0,"activity":"{activity}""#),
        );
        let request = Request::parse(body.as_bytes(), Mode::Search).unwrap();
        let (body_without_people, personal) = graph_query(&request, owner(), None).unwrap();
        assert_eq!(personal, activity == "related");
        assert_eq!(
            body_without_people.contains("ModifierAADIDs"),
            activity == "related"
        );
        let body = body.replace(
            "\"offset\":0",
            r#""offset":0,"people":["Person@Example.invalid"]"#,
        );
        let request = Request::parse(body.as_bytes(), Mode::Search).unwrap();
        assert_eq!(
            scope_query(&request, owner(), None).unwrap().unwrap(),
            r#"(AuthorOWSUSER:"Person@Example.invalid" OR EditorOWSUSER:"Person@Example.invalid")"#
        );
        let (body, personal) = graph_query(&request, owner(), None).unwrap();
        assert!(!personal);
        assert!(!body.contains("ModifierAADIDs"));
    }
}

#[test]
fn people_limit_accepts_five_and_rejects_oversized_addresses() {
    let five = r#""people":["a@example.invalid","b@example.invalid","c@example.invalid","d@example.invalid","e@example.invalid"]"#;
    let input = REQUEST.replace("\"offset\":0", &format!("\"offset\":0,{five}"));
    assert_eq!(
        Request::parse(input.as_bytes(), Mode::Search)
            .unwrap()
            .people
            .len(),
        5
    );
    let input = REQUEST.replace(
        "\"offset\":0",
        &format!(
            r#""offset":0,"people":["{}@example.invalid"]"#,
            "a".repeat(255)
        ),
    );
    assert!(Request::parse(input.as_bytes(), Mode::Search).is_err());
}

fn search_response(hits: &[String], more: bool) -> String {
    format!(
        r#"{{"value":[{{"hitsContainers":[{{"moreResultsAvailable":{more},"hits":[{}]}}]}}]}}"#,
        hits.join(",")
    )
}

fn hit(id: usize, url: &str) -> String {
    format!(r#"{{"hitId":"file-{id}","resource":{{"name":"plan.docx","webUrl":"{url}"}}}}"#)
}

#[test]
fn graph_drops_unsafe_links_preserves_more_and_bounds_actual_hits() {
    let response = search_response(
        &[
            hit(1, URL),
            hit(2, "https://evil.example/plan.docx"),
            hit(3, "https://example.sharepoint.com/plan.docx?bad=%0a"),
        ],
        true,
    );
    let (documents, more) = graph_documents(response.as_bytes(), false, 0).unwrap();
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0].id, "file-1");
    assert_eq!(documents[0].web, URL);
    assert_eq!(documents[0].reason, "Search result");
    assert!(more);
    assert!(!graph_documents(response.as_bytes(), false, 2000).unwrap().1);
    let response = search_response(&(0..26).map(|i| hit(i, URL)).collect::<Vec<_>>(), true);
    assert!(graph_documents(response.as_bytes(), false, 0).is_err());
}

#[test]
fn smart_candidates_are_not_verified_and_bad_links_are_omitted() {
    let response = format!(
        r#"{{"files":[{{"title":"plan.docx","url":"{URL}","reason":"Relevant plan"}},
        {{"title":"bad.docx","url":"https://evil.example/bad.docx","reason":"Untrusted"}},
        {{"title":"bad.docx","url":"https://example.sharepoint.com/bad%0a.docx","reason":"Unsafe"}}]}}"#
    );
    let files = smart_documents(&response).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].web, URL);
    assert_eq!(files[0].reason, "AI candidate — Relevant plan");
    assert_eq!(files[0].location, "example.sharepoint.com");
    assert_eq!(files[0].id, stable_id(URL));
    assert_eq!(
        smart_documents(&response.replace("Relevant plan", "Different reason")).unwrap()[0].id,
        files[0].id
    );
    assert_ne!(stable_id(URL), stable_id(&(URL.to_owned() + "2")));
}

#[test]
fn graph_metadata_is_optional_and_smart_never_invents_it() {
    let returned = hit(1, URL).replace(
        "\"name\":\"plan.docx\"",
        r#""name":"plan.docx","lastModifiedDateTime":"2026-12-01T10:20:30Z","lastModifiedBy":{"user":{"displayName":"Synthetic editor","email":"unused@example.invalid"}}"#,
    );
    let body = search_response(&[returned, hit(2, URL)], false);
    let (documents, _) = graph_documents(body.as_bytes(), false, 0).unwrap();
    assert_eq!(
        documents[0].modified.as_deref(),
        Some("2026-12-01T10:20:30Z")
    );
    assert_eq!(
        documents[0].modified_by.as_deref(),
        Some("Synthetic editor")
    );
    assert!(documents[1].modified.is_none());
    assert!(documents[1].modified_by.is_none());
    let request = request("", Mode::Search);
    let encoded = encode(&request, Mode::Search, owner(), 1, &documents, false).unwrap();
    assert_eq!(
        text(&encoded)
            .matches(r#""modified":"2026-12-01T10:20:30Z""#)
            .count(),
        1
    );
    assert_eq!(
        text(&encoded)
            .matches(r#""modifiedBy":"Synthetic editor""#)
            .count(),
        1
    );
    assert!(!text(&encoded).contains("unused@example.invalid"));
    let documents = smart_documents(&format!(
        r#"{{"files":[{{"title":"plan.docx","url":"{URL}","reason":"Relevant plan"}}]}}"#
    ))
    .unwrap();
    let encoded = encode(&request, Mode::Smart, owner(), 1, &documents, false).unwrap();
    assert!(!text(&encoded).contains(r#""modified"#));
}

#[test]
fn graph_and_workiq_share_approved_icon_assets() {
    for (name, asset) in [
        ("plan.DOCX", "docx"),
        ("template.dotx", "dotx"),
        ("budget.xlsm", "xlsx"),
        ("slides.pptx", "pptx"),
        ("readme.MD", "md"),
        ("data.csv", "csv"),
        ("report.pdf", "pdf"),
        ("unknown.arbitrary", "genericfile"),
    ] {
        let body = search_response(&[hit(1, URL).replace("plan.docx", name)], false);
        let (graph, _) = graph_documents(body.as_bytes(), false, 0).unwrap();
        let smart = smart_documents(&format!(
            r#"{{"files":[{{"title":"{name}","url":"{URL}","reason":"Relevant file"}}]}}"#
        ))
        .unwrap();
        for (mode, documents) in [(Mode::Search, graph), (Mode::Smart, smart)] {
            let encoded =
                encode(&request("plan", mode), mode, owner(), 1, &documents, false).unwrap();
            assert!(
                text(&encoded).contains(&format!(r#""iconAsset":"{asset}""#)),
                "{name}"
            );
        }
    }
}

#[test]
fn envelope_preserves_query_and_urls_and_validates_office_actions() {
    let request = request("  plan & notes  ", Mode::Search);
    let result = encode(&request, Mode::Search, owner(), 1234, &[document()], true).unwrap();
    json::validate(&result).unwrap();
    let encoded = text(&result);
    assert!(encoded.contains(
        r#""query":"  plan & notes  ","kind":"all","types":[],"showAll":true,"activity":"related","people":[],"offset":0"#
    ));
    assert!(encoded.contains(r#""source":"graph","more":true"#));
    assert!(encoded.contains(&format!("\"webURL\":\"{URL}\"")));
    assert!(encoded.contains(&format!("\"officeURL\":\"ms-word:ofe|u|{URL}\"")));
    assert!(encoded.contains(r#""officeApp":"word""#));
    let mut file = document();
    file.web = "https://example.sharepoint.com/docs/redirect.aspx?target=plan.docx".into();
    let result = encode(&request, Mode::Smart, owner(), 1, &[file], false).unwrap();
    assert!(text(&result).contains(r#""officeURL":null,"officeApp":null"#));
    assert!(text(&result).contains(r#""source":"workiq","more":false"#));
}

#[test]
fn envelope_bounds_rows_and_bytes_and_neutralizes_only_display_text() {
    let request = request("", Mode::Search);
    assert!(
        encode(
            &request,
            Mode::Search,
            owner(),
            1,
            &vec![document(); 25],
            false
        )
        .is_ok()
    );
    assert!(
        encode(
            &request,
            Mode::Search,
            owner(),
            1,
            &vec![document(); 26],
            false
        )
        .is_err()
    );
    assert!(
        encode(
            &request,
            Mode::Smart,
            owner(),
            1,
            &vec![document(); 8],
            false
        )
        .is_ok()
    );
    assert!(
        encode(
            &request,
            Mode::Smart,
            owner(),
            1,
            &vec![document(); 9],
            false
        )
        .is_err()
    );
    let mut file = document();
    file.name = "spoof\u{202e}.docx".into();
    file.location = "site\nfolder".into();
    let result = encode(&request, Mode::Search, owner(), 1, &[file.clone()], false).unwrap();
    assert!(text(&result).contains("spoof\u{fffd}.docx"));
    assert!(text(&result).contains("site folder"));
    file.reason = "x".repeat(MAX_BYTES);
    assert!(encode(&request, Mode::Search, owner(), 1, &[file], false).is_err());
}

#[test]
fn envelope_omits_names_exceeding_the_host_limit_after_neutralization() {
    let request = request("", Mode::Search);
    let mut file = document();
    file.name = "x".repeat(4096);
    let response = encode(&request, Mode::Search, owner(), 1, &[file.clone()], false).unwrap();
    assert!(text(&response).contains("\"id\":\"synthetic-file\""));
    for name in ["x".repeat(4097), "\u{7f}".repeat(2048)] {
        file.name = name;
        let response = encode(&request, Mode::Search, owner(), 1, &[file.clone()], false).unwrap();
        assert!(text(&response).contains("\"files\":[]"));
    }
}
