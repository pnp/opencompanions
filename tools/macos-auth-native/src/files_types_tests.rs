use super::*;

const REQUEST: &str = r#"{"query":"","kind":"all","offset":0}"#;
const TENANT: &str = "00000000-0000-4000-8000-000000000001";
const OBJECT: &str = "00000000-0000-4000-8000-000000000002";

fn request(fields: &str, mode: Mode) -> Request {
    Request::parse(input(fields).as_bytes(), mode).unwrap()
}

fn input(fields: &str) -> String {
    REQUEST.replace("\"offset\":0", &format!("\"offset\":0,{fields}"))
}

fn owner() -> Owner {
    Owner::new(TENANT, OBJECT).unwrap()
}

fn response(request: &Request) -> String {
    String::from_utf8(
        encode(request, Mode::Search, owner(), 1234, &[], false)
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

#[test]
fn office_pdf_default_and_selected_union_keep_activity_and_person_scope() {
    let selected = request(
        r#""types":["word","excel","powerpoint","pdf"],"showAll":false"#,
        Mode::Search,
    );
    let (body, personal) = graph_query(&selected, owner(), None).unwrap();
    assert!(personal);
    assert!(body.contains(&format!("ModifierAADIDs:{OBJECT}")));
    for chip in companion::files::Chip::ALL {
        assert!(body.contains(files::type_clause(Some(chip)).trim()));
    }
    assert!(body.contains(") OR (filetype:"));
    let selected = request(
        r#""types":["word","pdf"],"showAll":false,"activity":"edited","people":["someone@example.invalid"]"#,
        Mode::Search,
    );
    let (body, personal) = graph_query(&selected, owner(), None).unwrap();
    assert!(!personal);
    assert!(body.contains("EditorOWSUSER:"));
    assert!(body.contains("someone@example.invalid"));
    assert!(body.contains("filetype:docx"));
    assert!(body.contains("filetype:pdf"));
    assert!(!body.contains("filetype:xlsx"));
    let encoded = response(&selected);
    assert!(encoded.contains(r#""types":["word","pdf"],"showAll":false"#));
    assert!(encoded.contains(r#""activity":"edited","people":["someone@example.invalid"]"#));
}

#[test]
fn show_all_preserves_checkbox_selection_but_does_not_filter() {
    let request = request(r#""types":["word","pdf"],"showAll":true"#, Mode::Search);
    let (body, _) = graph_query(&request, owner(), None).unwrap();
    assert!(!body.to_ascii_lowercase().contains("filetype:"));
    assert!(response(&request).contains(r#""types":["word","pdf"],"showAll":true"#));
}

#[test]
fn empty_query_searches_documents_with_only_the_selected_type_restrictions() {
    for fields in [
        r#""types":[],"showAll":true"#,
        r#""types":["word"],"showAll":false"#,
        r#""types":["word","excel","powerpoint","pdf"],"showAll":false"#,
    ] {
        let selected = request(fields, Mode::Search);
        let (body, _) = graph_query(&selected, owner(), None).unwrap();
        assert!(body.contains(r#""queryString":"IsDocument:1""#));
        assert_eq!(
            body.to_ascii_lowercase().matches("filetype:").count(),
            selected.types.clause().matches("filetype:").count()
        );
    }
}

#[test]
fn no_selected_types_returns_no_files_without_searching() {
    let request = request(r#""types":[],"showAll":false"#, Mode::Search);
    let (files, more) = search_page(&request, owner(), None, |_| {
        panic!("an empty selection must not reach Graph Search")
    })
    .unwrap();
    assert!(files.is_empty());
    assert!(!more);
    assert!(response(&request).contains(r#""types":[],"showAll":false"#));
}

#[test]
fn legacy_kinds_keep_their_queries_and_echo_effective_filters() {
    for kind in ["all", "word", "excel", "powerpoint", "pdf"] {
        let input = REQUEST.replace("\"all\"", &format!("\"{kind}\""));
        let request = Request::parse(input.as_bytes(), Mode::Search).unwrap();
        let encoded = response(&request);
        if kind == "all" {
            assert!(encoded.contains(r#""types":[],"showAll":true"#));
        } else {
            assert!(encoded.contains(&format!("\"types\":[\"{kind}\"],\"showAll\":false")));
            let (body, _) = graph_query(&request, owner(), None).unwrap();
            assert!(body.contains(request.types.clause().trim()));
        }
    }
}

#[test]
fn invalid_or_incomplete_type_pairs_fail_closed() {
    for fields in [
        r#""types":[]"#,
        r#""showAll":true"#,
        r#""types":null,"showAll":true"#,
        r#""types":"word","showAll":true"#,
        r#""types":[null],"showAll":true"#,
        r#""types":["all"],"showAll":true"#,
        r#""types":["Word"],"showAll":true"#,
        r#""types":["word","word"],"showAll":true"#,
        r#""types":["word","excel","powerpoint","pdf","word"],"showAll":true"#,
        r#""types":[],"types":[],"showAll":true"#,
        r#""types":[],"showAll":true,"showAll":true"#,
        r#""types":[],"showAll":"true""#,
        r#""types":[],"showAll":null"#,
        r#""types":[],"showAll":1"#,
    ] {
        assert!(
            Request::parse(input(fields).as_bytes(), Mode::Search).is_err(),
            "{fields}"
        );
    }
    let input = input(r#""types":["word"],"showAll":false"#).replace("\"all\"", "\"word\"");
    assert!(Request::parse(input.as_bytes(), Mode::Search).is_err());
}

#[test]
fn smart_and_verify_only_accept_unrestricted_canonical_or_legacy_filters() {
    for mode in [Mode::Smart, Mode::Verify] {
        let base = match mode {
            Mode::Smart => REQUEST.replace("\"query\":\"\"", "\"query\":\"find plans\""),
            _ => REQUEST.replace(
                "\"offset\":0",
                &format!("\"offset\":0,\"tenant\":\"{TENANT}\",\"owner\":\"{OBJECT}\""),
            ),
        };
        assert!(Request::parse(base.as_bytes(), mode).is_ok());
        for (fields, valid) in [
            (r#""types":[],"showAll":true"#, true),
            (r#""types":[],"showAll":false"#, false),
            (r#""types":["word"],"showAll":true"#, false),
            (r#""types":["word"],"showAll":false"#, false),
        ] {
            let input = base.replace("\"offset\":0", &format!("\"offset\":0,{fields}"));
            assert_eq!(Request::parse(input.as_bytes(), mode).is_ok(), valid);
        }
    }
}

#[test]
fn document_filter_types_use_shared_office_classification_for_both_sources() {
    for (name, kind) in [
        ("report.DOCX", "word"),
        ("template.dotx", "word"),
        ("template.dotm", "all"),
        ("budget.xlsb", "excel"),
        ("presentation.ppsx", "powerpoint"),
        ("report.pdf", "pdf"),
        ("notes.txt", "all"),
        ("report.docx.exe", "all"),
    ] {
        let document = Document {
            id: "fixture".into(),
            name: name.into(),
            location: String::new(),
            web: format!("https://example.sharepoint.com/docs/{name}"),
            reason: String::new(),
            modified: None,
            modified_by: None,
        };
        let request = Request::parse(REQUEST.as_bytes(), Mode::Search).unwrap();
        for mode in [Mode::Search, Mode::Smart] {
            let body = encode(
                &request,
                mode,
                owner(),
                1,
                std::slice::from_ref(&document),
                false,
            )
            .unwrap();
            assert!(
                std::str::from_utf8(&body)
                    .unwrap()
                    .contains(&format!("\"filterType\":\"{kind}\"")),
                "{name}"
            );
        }
    }
}
