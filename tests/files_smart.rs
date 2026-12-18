use companion::{
    auth::Owner,
    files_smart::{self, Cache, CacheError, CachedQuery, Candidate, TTL_SECONDS},
};

const TENANT: &str = "11111111-1111-1111-1111-111111111111";
const OBJECT: &str = "22222222-2222-2222-2222-222222222222";
const URL: &str = "https://example.sharepoint.com/sites/test/Review.docx";

fn owner() -> Owner {
    Owner::new(TENANT, OBJECT).unwrap()
}

fn candidate() -> Candidate {
    Candidate {
        title: "Review.docx".into(),
        url: URL.into(),
        reason: "The accessible document matches the request.".into(),
    }
}

fn answer(files: &[Candidate]) -> String {
    let records: Vec<_> = files
        .iter()
        .map(|file| {
            format!(
                "{{\"title\":\"{}\",\"url\":\"{}\",\"reason\":\"{}\"}}",
                file.title, file.url, file.reason
            )
        })
        .collect();
    format!("{{\"files\":[{}]}}", records.join(","))
}

#[test]
fn icons_use_direct_viewer_and_typed_document_urls() {
    use companion::files::Kind;

    for (url, kind, extension) in [
        (URL, Kind::Word, "docx"),
        (
            "https://example.sharepoint.com/:w:/r/sites/test/Budget.xlsm",
            Kind::Excel,
            "xlsm",
        ),
        (
            "https://example.sharepoint.com/sites/test/Review%2EDOCX?download=1#chapter.pdf",
            Kind::Word,
            "docx",
        ),
        (
            "https://example.sharepoint.com/sites/test/_layouts/15/Doc.aspx?sourcedoc=synthetic&file=Budget%20review%2Exlsx",
            Kind::Excel,
            "xlsx",
        ),
        (
            "https://example.sharepoint.com/:w:/s/test/opaque?e=synthetic",
            Kind::Word,
            "docx",
        ),
        (
            "https://example.sharepoint.com/%3Aw%3A/s/test/opaque?e=synthetic",
            Kind::Word,
            "docx",
        ),
        (
            "https://example.sharepoint.com/:p:/s/test/opaque",
            Kind::PowerPoint,
            "pptx",
        ),
        (
            "https://example.sharepoint.com/:b:/s/test/opaque",
            Kind::Pdf,
            "pdf",
        ),
    ] {
        let mut file = candidate();
        file.title = "Review".into();
        file.url = url.into();
        assert_eq!(file.icon_hint(), (kind, extension.into()), "{url}");
    }
}

#[test]
fn unknown_or_ambiguous_urls_do_not_infer_a_type_from_display_text() {
    use companion::files::Kind;

    for url in [
        "https://example.sharepoint.com/sites/test/opaque?file=Review.docx#Budget.xlsx",
        "https://example.sharepoint.com?file=/Review.docx",
        "https://example.sharepoint.com/sites/test/_layouts/15/Doc.aspx?sourcedoc=synthetic",
        "https://example.sharepoint.com/sites/test/_layouts/15/Doc.aspx?file=Review.docx&%66ile=Budget.xlsx",
        "https://example.sharepoint.com/sites/test/_layouts/15/Doc.aspx?file=opaque",
        "https://example.sharepoint.com/sites/test/Review%252Edocx",
        "https://example.sharepoint.com/:u:/s/test/opaque",
        "https://example.com/:w:/s/test/opaque",
    ] {
        let mut file = candidate();
        file.url = url.into();
        assert_eq!(file.icon_hint(), (Kind::Other, String::new()), "{url}");
    }

    let mut file = candidate();
    file.url = "https://example.sharepoint.com/sites/test/Review.unknown".into();
    assert_eq!(file.icon_hint(), (Kind::Other, "unknown".into()));
}

#[test]
fn protected_question_preserves_input_and_bounds_the_complete_request() {
    let query = " What document was shared\nlast week? ";
    assert_eq!(
        files_smart::prefixed(query).unwrap(),
        format!("{}{query}", files_smart::PREFIX)
    );
    let accepted = "x".repeat(files_smart::MAX_QUERY_BYTES);
    assert_eq!(files_smart::prefixed(&accepted).unwrap().len(), 4096);
    assert!(files_smart::prefixed(&(accepted + "x")).is_err());
    assert!(files_smart::prefixed(" \n ").is_err());
    assert!(files_smart::prefixed("what\twas shared").is_err());
}

#[test]
fn validates_rows_without_reranking_or_normalizing_the_original_url() {
    let first = candidate();
    let mut second = candidate();
    second.url.push_str("?source=review");
    second.title = "Different title".into();
    let parsed =
        files_smart::app_candidates(&answer(&[first.clone(), second.clone(), first.clone()]))
            .unwrap();
    assert_eq!(parsed, [first, second]);
    assert!(
        files_smart::app_candidates("{\"files\":[]}")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn rejects_ambiguous_contracts_and_non_string_or_control_fields() {
    for text in [
        "{}",
        "{\"files\":[],\"extra\":true}",
        "{\"files\":[],\"files\":[]}",
        "{\"files\":[]} trailing",
        "{\"files\":[{\"title\":\"x\",\"url\":\"x\"}]}",
        "{\"files\":[{\"title\":\"x\",\"title\":\"y\",\"url\":\"x\",\"reason\":\"z\"}]}",
        "{\"files\":[{\"title\":\"x\",\"url\":\"x\",\"reason\":1}]}",
        "{\"files\":[{\"title\":\"x\",\"url\":\"x\",\"reason\":\" \\n \"}]}",
        "{\"files\":[{\"title\":\"x\",\"url\":\"x\",\"reason\":\"line\\nline\"}]}",
    ] {
        assert!(files_smart::app_candidates(text).is_err(), "{text}");
    }
    let mut file = candidate();
    file.title = "x".repeat(files_smart::MAX_TITLE_BYTES + 1);
    assert!(files_smart::app_candidates(&answer(&[file])).is_err());
}

#[test]
fn filters_unsafe_links_but_counts_them_before_deduplication_or_filtering() {
    let mut unsafe_link = candidate();
    unsafe_link.url = "https://example.sharepoint.com.evil.test/Review.docx".into();
    assert_eq!(
        files_smart::app_candidates(&answer(&[unsafe_link.clone(), candidate()])).unwrap(),
        [candidate()]
    );
    assert!(files_smart::candidates(&answer(&[unsafe_link.clone()])).is_err());
    assert!(files_smart::app_candidates(&answer(&vec![unsafe_link; 9])).is_err());
    assert!(files_smart::app_candidates(&answer(&vec![candidate(); 9])).is_err());
}

#[test]
fn cache_round_trip_preserves_the_original_age_and_exact_query() {
    let mut cache = Cache::new(owner());
    let query = "What documents were shared last week?";
    cache
        .insert(
            CachedQuery {
                query: query.into(),
                fetched: 100,
                files: vec![candidate()],
            },
            100,
        )
        .unwrap();
    let encoded = cache.encode().unwrap();
    let restored = Cache::decode(encoded.as_bytes(), owner(), 101).unwrap();
    assert_eq!(restored.get(query, 101).unwrap().fetched, 100);
    assert!(restored.get(&query.to_lowercase(), 101).is_none());
    assert!(restored.get(query, 100 + TTL_SECONDS).is_some());
    assert!(restored.get(query, 101 + TTL_SECONDS).is_none());
    assert!(restored.get(query, 99).is_some());
}

#[test]
fn cache_is_bound_to_tenant_and_object_and_rejects_unknown_sources() {
    let mut cache = Cache::new(owner());
    cache
        .insert(
            CachedQuery {
                query: "What was shared?".into(),
                fetched: 100,
                files: vec![],
            },
            100,
        )
        .unwrap();
    let encoded = cache.encode().unwrap();
    let other = "33333333-3333-3333-3333-333333333333";
    for wrong in [
        Owner::new(other, OBJECT).unwrap(),
        Owner::new(TENANT, other).unwrap(),
    ] {
        assert!(matches!(
            Cache::decode(encoded.as_bytes(), wrong, 101),
            Err(CacheError::ChangedOwner)
        ));
    }
    assert!(Cache::decode(encoded.replace("workiq", "graph").as_bytes(), owner(), 101).is_err());
}

#[test]
fn cache_keeps_six_questions_and_rejects_an_invalid_insert_without_mutation() {
    let mut cache = Cache::new(owner());
    for number in 0..7 {
        cache
            .insert(
                CachedQuery {
                    query: format!("What was shared {number}?"),
                    fetched: 100 + number,
                    files: vec![],
                },
                100 + number,
            )
            .unwrap();
    }
    assert!(cache.get("What was shared 0?", 110).is_none());
    assert_eq!(cache.latest(110).unwrap().query, "What was shared 6?");
    let before = cache.encode().unwrap();
    let mut invalid = candidate();
    invalid.url = "https://evil.test/Review.docx".into();
    assert!(
        cache
            .insert(
                CachedQuery {
                    query: "What was shared 8?".into(),
                    fetched: 110,
                    files: vec![invalid],
                },
                110,
            )
            .is_err()
    );
    assert_eq!(cache.encode().unwrap(), before);
}

#[test]
fn expired_or_future_cache_entries_do_not_restore_after_process_restart() {
    let mut cache = Cache::new(owner());
    cache
        .insert(
            CachedQuery {
                query: "What was shared?".into(),
                fetched: 1000,
                files: vec![],
            },
            1000,
        )
        .unwrap();
    let bytes = cache.encode().unwrap();
    assert!(Cache::decode(bytes.as_bytes(), owner(), 699).is_err());
    let restored = Cache::decode(bytes.as_bytes(), owner(), 1001 + TTL_SECONDS).unwrap();
    assert!(restored.latest(1001 + TTL_SECONDS).is_none());
}

#[test]
fn secondary_credentials_require_the_verified_files_owner_and_an_exact_frame() {
    use companion::auth::{self, Header};
    let token = b"synthetic-token-not-a-credential";
    let header = Header::new(owner(), 1, 1000, 1000, token.len(), 100).unwrap();
    let mut frame = auth::MAGIC.to_vec();
    frame.extend_from_slice(&header.encode());
    frame.extend_from_slice(token);
    assert_eq!(
        auth::secondary_frame(&frame, owner(), 100)
            .unwrap()
            .1
            .bytes(),
        token
    );
    let wrong = Owner::new(TENANT, "33333333-3333-3333-3333-333333333333").unwrap();
    assert!(matches!(
        auth::secondary_frame(&frame, wrong, 100),
        Err(auth::Error::ChangedOwner)
    ));
    assert!(matches!(
        auth::secondary_frame(&frame, owner(), 1000),
        Err(auth::Error::Expired)
    ));
    assert!(auth::secondary_frame(&frame[..frame.len() - 1], owner(), 100).is_err());
    frame.push(b'x');
    assert!(auth::secondary_frame(&frame, owner(), 100).is_err());
    frame[0] = b'x';
    assert!(auth::secondary_frame(&frame, owner(), 100).is_err());
}

#[test]
fn mac_route_keeps_keywords_and_filenames_normal_and_questions_explicit() {
    use files_smart::{Route, route};
    for query in [
        "",
        "budget",
        "What document",
        "find documents shared yesterday",
        "what document is report.DOCX?!",
        "three ordinary search words",
        "find me files $shared$ now",
        "\"what document was shared",
        "finn dokumentet som ble delt",
    ] {
        assert_eq!(route(query, true), Route::Graph, "{query}");
    }
    for query in [
        "What document was shared last week?",
        "Who shared the document?",
        "find the documents shared yesterday",
        "find me files \u{201c}shared\u{201d} now",
        "Hvilket dokument ble delt?",
        "finn dokumentet som vi delte",
        "  WHAT   document was shared?  ",
    ] {
        assert_eq!(route(query, true), Route::WorkIq, "{query}");
        assert_eq!(route(query, false), Route::Graph, "{query}");
    }
}

#[test]
fn cache_bounds_the_raw_entry_before_normalizing_whitespace() {
    let mut cache = Cache::new(owner());
    cache
        .insert(
            CachedQuery {
                query: "What document was shared?".into(),
                fetched: 1,
                files: vec![candidate()],
            },
            1,
        )
        .unwrap();
    let encoded = cache.encode().unwrap();
    assert!(Cache::decode(encoded.as_bytes(), owner(), 1).is_ok());
    let oversized = encoded.replace(
        "\"query\"",
        &format!("{}\"query\"", " ".repeat(files_smart::MAX_ENTRY_BYTES)),
    );
    assert!(matches!(
        Cache::decode(oversized.as_bytes(), owner(), 1),
        Err(CacheError::TooLarge),
    ));
}
