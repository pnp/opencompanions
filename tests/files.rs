use companion::files::{Chip, Kind, passes};
use std::fmt::Write as _;

fn metadata_hit(label: &str) -> String {
    format!(
        r#"{{"value":[{{"hitsContainers":[{{"hits":[{{"hitId":"item-1",
        "sensitivityLabel":{label},
        "resource":{{"name":"Plan.docx",
        "parentReference":{{"id":"parent-not-item","sharepointIds":{{
            "listId":"list-1","listItemId":"42","listItemUniqueId":"item-guid",
            "siteId":"site-1","webId":"web-1",
            "siteUrl":"https://contoso.sharepoint.com/sites/garden"
        }}}}}}}}]}}]}}]}}"#
    )
}

#[test]
fn search_retains_hit_labels_and_nested_item_identifiers_through_the_cache() {
    use companion::files::{Verb, decode_files, encode_files, feed_row, parse_search};
    for encrypted in ["true", "false", "null"] {
        let body = metadata_hit(&format!(
            r##"{{"displayName":"Garden internal","tooltip":"Only share with the garden team.",
                "color":"#127Ac3","isEncrypted":{encrypted},"priority":3}}"##
        ));
        let files = parse_search(body.as_bytes()).unwrap().files;
        let file = &files[0];
        let ids = file.sharepoint_ids.as_ref().unwrap();
        assert_eq!(ids.list_id.as_deref(), Some("list-1"));
        assert_eq!(ids.list_item_id.as_deref(), Some("42"));
        assert_eq!(ids.list_item_unique_id.as_deref(), Some("item-guid"));
        assert_eq!(ids.site_id.as_deref(), Some("site-1"));
        assert_eq!(ids.web_id.as_deref(), Some("web-1"));
        assert_eq!(
            ids.site_url.as_ref().unwrap().as_str(),
            "https://contoso.sharepoint.com/sites/garden"
        );
        let label = file.sensitivity.as_ref().unwrap();
        assert_eq!(label.display_name, "Garden internal");
        assert_eq!(
            label.tooltip.as_deref(),
            Some("Only share with the garden team.")
        );
        assert_eq!(label.color, Some([0x12, 0x7a, 0xc3]));
        assert_eq!(
            label.is_encrypted,
            match encrypted {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            }
        );
        let row = feed_row(file, Verb::Modified, None, None);
        assert!(
            row.accessible_name()
                .contains("Sensitivity: Garden internal")
        );
        assert_eq!(
            row.accessible_name().contains("Encrypted"),
            encrypted == "true"
        );
        assert!(
            row.accessible_name()
                .contains("Only share with the garden team.")
        );
        let bytes = encode_files(&files);
        assert_eq!(decode_files(&bytes).unwrap(), files);
        for cut in 0..bytes.len() {
            assert!(decode_files(&bytes[..cut]).is_none(), "cut at {cut}");
        }
    }
}

#[test]
fn cache_keeps_labels_with_oversized_leading_whitespace() {
    use companion::files::{decode_files, encode_files, parse_search};
    for spaces in [" ".repeat(4096), "\u{2003}".repeat(1500)] {
        let body = metadata_hit(&format!(r#"{{"displayName":"{spaces}Internal"}}"#));
        let files = parse_search(body.as_bytes()).unwrap().files;
        let decoded = decode_files(&encode_files(&files)).unwrap();
        assert_eq!(decoded.len(), 1);
        assert_eq!(
            decoded[0].sensitivity.as_ref().unwrap().display_name,
            "Internal"
        );
    }
}

#[test]
fn labels_are_optional_plain_text_with_a_strict_optional_color() {
    use companion::files::{Verb, feed_row, parse_search};
    for label in [
        "null",
        "{}",
        r#"{"displayName":"  ","sensitivityLabelId":"no-name"}"#,
    ] {
        let files = parse_search(metadata_hit(label).as_bytes()).unwrap().files;
        assert!(files[0].sensitivity.is_none());
    }
    for color in [
        "red",
        "#fff",
        "#00000000",
        "#12zz45",
        "url(https://evil.example)",
        "",
    ] {
        let body = metadata_hit(&format!(
            r#"{{"displayName":"Private\u202e","tooltip":"Team\nonly","color":"{color}"}}"#
        ));
        let files = parse_search(body.as_bytes()).unwrap().files;
        let row = feed_row(&files[0], Verb::Modified, None, None);
        let label = row.sensitivity.as_ref().unwrap();
        assert_eq!(label.display_name, "Private\u{fffd}");
        assert_eq!(label.tooltip.as_deref(), Some("Team only"));
        assert_eq!(label.color, None);
        assert_eq!(label.is_encrypted, None);
    }
    let body = metadata_hit(r#"{"displayName":"Internal","color":null}"#).replace(
        "https://contoso.sharepoint.com/sites/garden",
        "https://evil.example",
    );
    let file = parse_search(body.as_bytes()).unwrap().files.remove(0);
    assert!(file.sharepoint_ids.unwrap().site_url.is_none());
}

#[test]
fn ambiguous_or_wrongly_typed_metadata_fails_closed() {
    use companion::files::parse_search;
    for label in [
        r#"{"displayName":"A","displayName":"B"}"#,
        r#"{"displayName":"A","isEncrypted":false,"isEncrypted":true}"#,
        r#"{"displayName":"A","isEncrypted":"false"}"#,
        r#"{"displayName":"A","tooltip":[]}"#,
    ] {
        assert!(parse_search(metadata_hit(label).as_bytes()).is_err());
    }
    for (before, after) in [
        (
            r#""listId":"list-1""#,
            r#""listId":"list-1","listId":"list-2""#,
        ),
        (r#""listItemId":"42""#, r#""listItemId":42"#),
        (
            r#""sensitivityLabel":null"#,
            r#""sensitivityLabel":null,"sensitivityLabel":null"#,
        ),
    ] {
        assert!(parse_search(metadata_hit("null").replace(before, after).as_bytes()).is_err());
    }
}

#[test]
fn kind_comes_from_the_real_extension() {
    assert_eq!(Kind::from_name("Garden plan.DOCX"), Kind::Word);
    assert_eq!(Kind::from_name("budget.xlsm"), Kind::Excel);
    assert_eq!(Kind::from_name("talk.pptx"), Kind::PowerPoint);
    assert_eq!(Kind::from_name("seeds.pdf"), Kind::Pdf);
    // Right-to-left override: displays as "invoiceexe.pdf", really ".exe".
    assert_eq!(Kind::from_name("invoice\u{202e}fdp.exe"), Kind::Other);
    assert_eq!(Kind::from_name("report.pdf.exe"), Kind::Other);
    assert_eq!(Kind::from_name("report.pdf."), Kind::Other);
    assert_eq!(Kind::from_name("report.pdf "), Kind::Other);
    assert_eq!(Kind::from_name(".pdf"), Kind::Other);
    assert_eq!(Kind::from_name("pdf"), Kind::Other);
    assert_eq!(Kind::from_name("report.p\u{200b}df"), Kind::Other);
}

#[test]
fn file_icon_assets_cover_common_extensions_and_reject_unsafe_names() {
    use companion::files::{icon_asset, icon_extension};

    for (name, extension, asset) in [
        ("Notes.HTML", "html", "html"),
        ("Notes.htm", "htm", "html"),
        ("Notes.xhtml", "xhtml", "html"),
        ("Notes.xml", "xml", "xml"),
        ("plan.md", "md", "md"),
        ("archive.zip", "zip", "archive"),
        ("source.rs", "rs", "code"),
        ("photo.png", "png", "photo"),
        ("unknown.xyz", "xyz", "genericfile"),
    ] {
        assert_eq!(icon_extension(name), extension);
        assert_eq!(icon_asset(extension), asset);
    }
    assert_eq!(icon_extension(".html"), "");
    assert_eq!(icon_extension("unsafe.bad/name"), "");
    assert_eq!(icon_asset(""), "genericfile");
    assert_eq!(icon_asset("ht"), "genericfile");
    assert_eq!(icon_asset("htm html"), "genericfile");
}

#[test]
fn chips_filter_by_kind() {
    assert!(passes(None, "anything.zip"));
    assert!(passes(Some(Chip::Word), "a.docx"));
    assert!(!passes(Some(Chip::Word), "a.xlsx"));
    assert!(passes(Some(Chip::Pdf), "a.PDF"));
    assert!(!passes(Some(Chip::Pdf), "a\u{202e}fdp.exe"));
    let labels: Vec<_> = Chip::ALL.iter().map(|chip| chip.label()).collect();
    assert_eq!(labels, ["Word", "Excel", "PowerPoint", "PDF"]);
}

#[test]
fn the_fixture_feed_keeps_api_order_and_refuses_hostile_links() {
    use companion::files::{Open, parse_search};
    let feed = parse_search(include_bytes!(r"..\fixtures\files\feed.json")).unwrap();
    assert!(feed.partial);
    let ids: Vec<&str> = feed.files.iter().map(|file| file.id.as_str()).collect();
    assert_eq!(ids, ["f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9"]);
    let by_id = |id: &str| feed.files.iter().find(|file| file.id == id).unwrap();
    assert_eq!(by_id("f1").modifier.as_deref(), Some("Avery Fernsby"));
    assert_eq!(by_id("f3").modifier, None);
    // Location, folders and the creator; addresses are identity only, in
    // lower case, and anything that is not a plain address is dropped.
    let first = by_id("f1");
    assert_eq!(first.location(), Some("Garden club"));
    assert_eq!(first.folders(), ["Shared Documents", "Plans", "2027"]);
    assert_eq!(first.creator.as_deref(), Some("Briar Quillon"));
    assert!(first.created.is_some());
    assert_eq!(first.modifier_mail.as_deref(), Some("avery@example.com"));
    assert_eq!(first.creator_mail.as_deref(), Some("briar@example.com"));
    assert_eq!(by_id("f2").location(), Some("OneDrive"));
    // A parent outside the site (a longer site name) gives no folders.
    let third = by_id("f3");
    assert!(third.folders().is_empty());
    assert_eq!(
        (third.creator.as_deref(), third.creator_mail.as_deref()),
        (None, None)
    );
    assert_eq!(by_id("f4").location(), None);
    assert!(by_id("f2").modified.is_some());
    assert_eq!(by_id("f7").modified, None);
    // Userinfo trick and javascript: are displayed but never opened.
    assert_eq!(by_id("f6").open(false), None);
    assert_eq!(by_id("f7").open(true), None);
    // Desktop open only for Word/Excel/PowerPoint whose URL ends in the
    // same extension; everything else opens in the browser.
    assert!(
        matches!(by_id("f1").open(true), Some(Open::Desktop(uri)) if uri.as_str().starts_with("ms-word:ofe|u|https://"))
    );
    assert!(matches!(by_id("f1").open(false), Some(Open::Browser(_))));
    assert!(
        matches!(by_id("f8").open(true), Some(Open::Browser(_))),
        "macro-enabled"
    );
    assert!(
        matches!(by_id("f9").open(true), Some(Open::Browser(_))),
        "URL extension differs"
    );
    // The spoofed name's kind comes from its real extension.
    assert_eq!(Kind::from_name(&by_id("f5").name), Kind::Other);
}

#[test]
fn hostile_feeds_fail_closed() {
    use companion::files::parse_search;
    let feed = include_bytes!(r"..\fixtures\files\feed.json");
    for cut in [1, 40, feed.len() / 2, feed.len() - 1] {
        assert!(parse_search(&feed[..cut]).is_err(), "truncated at {cut}");
    }
    assert!(parse_search(&[b'['; 64]).is_err());
    assert!(
        parse_search(
            b"{\"value\":[{\"hitsContainers\":[{\"hits\":[{\"hitId\":\"a\",\"hitId\":\"b\"}]}]}]}"
        )
        .is_err()
    );
    let mut many = String::from("{\"value\":[{\"hitsContainers\":[{\"hits\":[");
    for index in 0..201 {
        if index > 0 {
            many.push(',');
        }
        let _ = write!(
            many,
            "{{\"hitId\":\"h{index}\",\"resource\":{{\"name\":\"a.pdf\"}}}}"
        );
    }
    many.push_str("]}]}]}");
    assert!(parse_search(many.as_bytes()).is_err());
    let invalid = parse_search(b"{\"value\":[{\"hitsContainers\":[{\"hits\":[{\"hitId\":\"a\",\"resource\":{\"name\":\"\xff.pdf\"}}]}]}]}").unwrap();
    assert_eq!(invalid.files[0].name, "\u{fffd}.pdf");
}

#[test]
fn activity_queries_use_addresses_only() {
    use companion::files::{Activity, activity_query};
    let (person, me) = ("avery@example.com", "me@example.com");
    assert_eq!(
        activity_query(Activity::Created, person, me).unwrap(),
        "AuthorOWSUSER:\"avery@example.com\""
    );
    assert_eq!(
        activity_query(Activity::Edited, person, me).unwrap(),
        "EditorOWSUSER:\"avery@example.com\""
    );
    assert_eq!(
        activity_query(Activity::Shared, person, me).unwrap(),
        "AuthorOWSUSER:\"avery@example.com\" AND SharedWithUsersOWSUSER:\"me@example.com\""
    );
    for hostile in [
        "",
        "Avery Fernsby",
        "a\"@example.com",
        "a@example.com\" OR *",
        "a@@example.com",
        "a@example",
        "a@.example.com",
        "a@example.com.",
        "a b@example.com",
        "ä@example.com",
        "a@example.com\u{202e}",
        "@example.com",
    ] {
        assert_eq!(
            activity_query(Activity::Created, hostile, me),
            None,
            "{hostile:?}"
        );
        assert_eq!(
            activity_query(Activity::Shared, person, hostile),
            None,
            "{hostile:?}"
        );
    }
    assert!(
        activity_query(
            Activity::Created,
            &format!("{}@example.com", "a".repeat(250)),
            me
        )
        .is_none()
    );
}

#[test]
fn rows_show_location_activity_and_refused_links() {
    use companion::files::{Verb, feed_row, parse_search};
    use companion::list::Leading;
    let feed = parse_search(include_bytes!(r"..\fixtures\files\feed.json")).unwrap();
    let first = feed_row(&feed.files[0], Verb::Modified, Some("yesterday"), None);
    assert_eq!(
        first.secondary,
        "Garden club \u{2022} Avery Fernsby modified this yesterday"
    );
    assert_eq!(
        first.leading,
        Leading::File {
            kind: Kind::Word,
            extension: "docx".to_string()
        }
    );
    assert_eq!(
        first.primary, "Garden plan",
        "a document's extension is not shown"
    );
    assert!(
        first
            .accessible_name()
            .starts_with("Garden plan, Word document, ")
    );
    // The user's own activity reads "You"; Created results use the creator.
    let own = feed_row(
        &feed.files[0],
        Verb::Modified,
        Some("3 h ago"),
        Some("avery@example.com"),
    );
    assert_eq!(
        own.secondary,
        "Garden club \u{2022} You modified this 3 h ago"
    );
    let created = feed_row(&feed.files[0], Verb::Created, Some("Oct 1"), None);
    assert_eq!(
        created.secondary,
        "Garden club \u{2022} Briar Quillon created this Oct 1"
    );
    let shared = feed_row(&feed.files[0], Verb::Shared, Some("3 h ago"), None);
    assert_eq!(
        shared.secondary,
        "Garden club \u{2022} Shared with you \u{2022} Avery Fernsby modified this 3 h ago"
    );
    // No modifier: the verb alone; nothing known: no sentence at all.
    let personal = feed_row(&feed.files[2], Verb::Modified, Some("Monday"), None);
    assert_eq!(personal.secondary, "Garden club \u{2022} Modified Monday");
    assert_eq!(
        feed_row(&feed.files[3], Verb::Modified, None, None).secondary,
        ""
    );
    let spoof = feed_row(&feed.files[4], Verb::Modified, None, None);
    assert_eq!(
        spoof.primary, "invoice\u{fffd}fdp.exe",
        "other names keep their extension"
    );
    let refused = feed_row(&feed.files[5], Verb::Modified, Some("01.11.2026"), None);
    // A link that can't be opened keeps the row's metadata; only the open
    // actions are disabled, and the row says why.
    assert_eq!(refused.secondary, "Modified 01.11.2026");
    assert!(!refused.actionable);
    assert_eq!(
        refused.accessible_name(),
        "Login, Word document, Modified 01.11.2026. This file's link can't be opened here."
    );
}

#[test]
fn server_queries_combine_text_and_activity_without_a_default_type_filter() {
    use companion::files::{Activity, my_activity_query, server_query, type_clause};
    assert_eq!(type_clause(None), "");
    assert_eq!(server_query("  ", None, None), "*");
    assert_eq!(server_query(" plan ", None, None), "(plan)");
    let created = my_activity_query(Activity::Created, "me@contoso.example").unwrap();
    assert_eq!(
        server_query("", Some(&created), None),
        ["(", &created, ")"].concat()
    );
    assert_eq!(
        server_query("plan", Some(&created), None),
        ["(plan) AND (", &created, ")"].concat()
    );
    assert_eq!(
        my_activity_query(Activity::Shared, "me@contoso.example").as_deref(),
        Some("SharedWithUsersOWSUSER:\"me@contoso.example\"")
    );
    for hostile in [
        "",
        "me",
        "me@contoso.example\" OR *",
        "me @contoso.example",
        "a@b@c.example",
    ] {
        for activity in [Activity::Created, Activity::Edited, Activity::Shared] {
            assert_eq!(my_activity_query(activity, hostile), None, "{hostile}");
        }
    }
}

#[test]
fn stored_files_round_trip_recheck_links_and_fail_closed() {
    use companion::files::{decode_files, encode_files, parse_search};
    let files = parse_search(include_bytes!(r"..\fixtures\files\feed.json"))
        .unwrap()
        .files;
    assert!(!files.is_empty());
    let bytes = encode_files(&files);
    assert_eq!(decode_files(&bytes), Some(files.clone()));
    for cut in 0..bytes.len() {
        assert_eq!(decode_files(&bytes[..cut]), None, "cut at {cut}");
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert_eq!(decode_files(&trailing), None);
    // A link that fails the allowlist when read back is dropped, not opened.
    let record = |version: u8| {
        let mut writer = companion::codec::Writer::default();
        writer.u8(version);
        writer.u8(0);
        writer.u16(1);
        for text in ["id-1", "Plan.docx", "https://evil.example/Plan.docx"] {
            writer.text(text);
        }
        writer.i64(i64::MIN);
        for _ in 0..2 {
            writer.text("");
        }
        writer.i64(i64::MIN);
        for _ in 0..4 {
            writer.text("");
        }
        writer.i64(i64::MIN);
        writer.text("https://evil.example/Folder");
        writer.0
    };
    let read = decode_files(&record(6)).unwrap();
    assert_eq!(read[0].link, None);
    assert_eq!(read[0].container, None);
    assert_eq!(read[0].modified, None);
    // Older feeds are not read: the Search feed is fetched again.
    assert_eq!(decode_files(&record(5)), None);
    assert_eq!(decode_files(&record(4)), None);
    assert_eq!(decode_files(&record(3)), None);
    assert_eq!(decode_files(&record(2)), None);
    assert_eq!(decode_files(&record(1)), None);
}

/// Live shape (2026-11-08): the Search API returned 200 hits for 197
/// distinct items. Repeats are dropped at parse and at decode, so neither
/// the feed nor `files.bin` holds a stable ID twice.
#[test]
fn repeated_search_hits_and_stored_repeats_are_kept_once() {
    use companion::files::{decode_files, encode_files, parse_search};
    let hit = |id: &str, name: &str| {
        format!(
            r#"{{"hitId":"{id}","resource":{{"id":"{id}","name":"{name}","webUrl":"https://contoso.sharepoint.com/sites/Team/Shared Documents/{name}"}}}}"#
        )
    };
    let body = format!(
        r#"{{"value":[{{"hitsContainers":[{{"hits":[{},{},{},{},{{"resource":{{}}}}],"moreResultsAvailable":true}}]}}]}}"#,
        hit("a", "One.docx"),
        hit("b", "Two.docx"),
        hit("a", "One again.docx"),
        hit("c", "Three.docx"),
    );
    let feed = parse_search(body.as_bytes()).unwrap();
    assert_eq!(
        feed.hit_count, 5,
        "offset counts raw hits, including duplicates and invalid entries"
    );
    let ids: Vec<&str> = feed.files.iter().map(|file| file.id.as_str()).collect();
    assert_eq!(ids, ["a", "b", "c"]);
    assert_eq!(
        feed.files[0].name, "One.docx",
        "the best-ranked hit is kept"
    );
    assert!(
        feed.files.iter().all(|file| file.link.is_some()),
        "links with spaces open"
    );
    let mut stored = feed.files.clone();
    stored.push(stored[0].clone());
    let read = decode_files(&encode_files(&stored)).unwrap();
    let ids: Vec<&str> = read.iter().map(|file| file.id.as_str()).collect();
    assert_eq!(ids, ["a", "b", "c"]);
}

#[test]
fn relative_times_follow_the_spec_rules() {
    use companion::files::{Ago, ago, display_name};
    const NOW: i64 = 1_794_132_000;
    const TODAY: i32 = 20_765;
    let at = |seconds: i64, day: i32| ago(NOW - seconds, NOW, day, TODAY, true);
    assert_eq!(at(0, TODAY), Some(Ago::JustNow));
    assert_eq!(at(59, TODAY), Some(Ago::JustNow));
    assert_eq!(at(60, TODAY), Some(Ago::Minutes(1)));
    assert_eq!(at(61, TODAY), Some(Ago::Minutes(2)), "rounded up");
    assert_eq!(at(3599, TODAY), Some(Ago::Minutes(60)));
    assert_eq!(at(3600, TODAY), Some(Ago::Hours(1)));
    assert_eq!(
        at(3601, TODAY - 1),
        Some(Ago::Hours(2)),
        "under 23 hours: hours"
    );
    assert_eq!(at(23 * 3600, TODAY - 1), Some(Ago::Yesterday));
    assert_eq!(at(47 * 3600, TODAY - 2), Some(Ago::Weekday));
    assert_eq!(at(6 * 86_400, TODAY - 6), Some(Ago::Weekday));
    assert_eq!(at(7 * 86_400, TODAY - 7), Some(Ago::ThisYear));
    assert_eq!(
        ago(NOW - 400 * 86_400, NOW, TODAY - 400, TODAY, false),
        Some(Ago::Older)
    );
    assert_eq!(at(-30, TODAY), Some(Ago::JustNow), "small clock skew");
    assert_eq!(at(-3600, TODAY), None, "the future is invalid");
    assert_eq!(display_name("Plan.v2.docx"), "Plan.v2");
    assert_eq!(display_name("setup.exe"), "setup.exe");
    assert_eq!(display_name(".docx"), ".docx");
    assert_eq!(display_name("README"), "README");
}

/// "Recent files" reads `/me/insights/used`, filtered on the server to the
/// four chip types (a demo exception to AGENTS.md 5.8, decisions log
/// 2026-11-10): the API's order, one row per item, the kind from Graph's
/// type, hostile links refused, and the user's own last use as the line.
#[test]
fn the_recent_feed_keeps_the_api_order_and_reads_the_users_own_use() {
    use companion::files::{Kind, Verb, display_name, feed_row, parse_used};
    let feed = parse_used(include_bytes!(r"..\fixtures\files\used.json")).unwrap();
    let names: Vec<&str> = feed.files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Seed swap flyer.docx",
            "Planting schedule.xlsx",
            "Harvest talk.pptx",
            "Soil\u{202e}fdp.exe.pdf"
        ],
        "no other type, no duplicate ID, no item without an ID or title"
    );
    assert_eq!(feed.files[0].id, "01A", "the item ID, as Search's hitId");
    assert_eq!(feed.files[0].location(), Some("OneDrive"));
    assert_eq!(feed.files[1].location(), Some("Garden club"));
    assert!(feed.files[2].link.is_none(), "userinfo trick refused");
    assert!(
        feed.files[2].container.is_none(),
        "hostile container refused"
    );
    assert!(feed.files[0].container.is_some());
    assert_eq!(
        Kind::from_name(&feed.files[3].name),
        Kind::Pdf,
        "the kind comes from Graph's type, not the title's text"
    );
    assert_eq!(display_name(&feed.files[3].name), "Soil\u{202e}fdp.exe");
    assert_eq!(
        feed_row(&feed.files[0], Verb::Modified, Some("3 min ago"), None).secondary,
        "OneDrive \u{2022} You opened this 3 min ago"
    );
    assert_eq!(
        feed_row(&feed.files[1], Verb::Modified, Some("yesterday"), None).secondary,
        "Garden club \u{2022} You modified this yesterday"
    );
    assert_eq!(
        feed.files[0].time(Verb::Modified),
        feed.files[0].opened,
        "the later of open and edit"
    );
    for hostile in [
        &b"{\"value\":[{\"lastUsed\":{},\"lastUsed\":{}}]}"[..],
        b"{\"value\":[{\"resourceVisualization\":{\"title\":\"a\",\"title\":\"b\"}}]}",
        b"{\"value\":[{\"resourceReference\":{\"id\":1}}]}",
        b"{\"value\":[{\"lastUsed\":[]}]}",
        b"{\"value\":[",
        b"{\"value\":{}}",
    ] {
        assert!(parse_used(hostile).is_err(), "{hostile:?}");
    }
}

/// AGENTS.md 5.9 (13): a selected type chip is sent to Graph, so the
/// server tier holds only that type (not a first page filtered locally).
#[test]
fn a_type_chip_restricts_the_server_query_to_its_extensions() {
    use companion::files::{Chip, server_query, type_clause};
    assert_eq!(type_clause(Some(Chip::Pdf)), " (filetype:pdf)");
    let word = server_query("plan", None, Some(Chip::Word));
    assert_eq!(
        word,
        "(plan) (filetype:doc OR filetype:docx OR filetype:docm OR filetype:dotx)"
    );
    for (chip, other) in [
        (Chip::Excel, "filetype:docx"),
        (Chip::PowerPoint, "filetype:xlsx"),
        (Chip::Pdf, "filetype:pptx"),
    ] {
        let query = server_query("", None, Some(chip));
        assert!(query.starts_with("* ("), "{query}");
        assert!(!query.contains(other), "{query}");
    }
    assert_eq!(type_clause(None), "");
}

/// Open location without a container: the parent of the URL's path only;
/// a query or fragment never moves the cut (review 2026-11-10).
#[test]
fn the_parent_folder_comes_from_the_url_path_only() {
    use companion::files::File;
    use companion::url::AllowedUrl;
    let folder = |link: &str| {
        File {
            link: AllowedUrl::new(link).ok(),
            ..File::default()
        }
        .folder_url()
        .map(|url| String::from(url.as_str()))
    };
    let base = "https://contoso.sharepoint.com/sites/garden/Shared%20Documents";
    assert_eq!(folder(&format!("{base}/Plan.docx")).as_deref(), Some(base));
    assert_eq!(
        folder(&format!("{base}/Plan.docx?web=1&path=/a/b")).as_deref(),
        Some(base),
        "a slash in the query"
    );
    assert_eq!(
        folder(&format!("{base}/Plan.docx#x/y")).as_deref(),
        Some(base),
        "a slash in the fragment"
    );
    assert_eq!(folder("https://contoso.sharepoint.com?x=/a/b"), None);
    let container = File {
        link: AllowedUrl::new(&format!("{base}/Plan.docx")).ok(),
        container: AllowedUrl::new("https://contoso.sharepoint.com/sites/garden").ok(),
        ..File::default()
    };
    assert_eq!(
        container
            .folder_url()
            .map(|url| String::from(url.as_str()))
            .as_deref(),
        Some("https://contoso.sharepoint.com/sites/garden")
    );
}

/// `{"user": null}` is valid JSON for an identity without a user.
#[test]
fn an_identity_with_a_null_user_has_no_person() {
    use companion::files::parse_search;
    let feed = parse_search(
        b"{\"value\":[{\"hitsContainers\":[{\"hits\":[{\"hitId\":\"a1\",\"resource\":{\"name\":\"a.pdf\",\"lastModifiedBy\":{\"user\":null},\"createdBy\":{\"user\":null,\"application\":{\"displayName\":\"Sync\"}},\"listItem\":{\"fields\":null}}}]}]}]}",
    )
    .unwrap();
    assert_eq!(feed.files.len(), 1);
    assert_eq!(feed.files[0].modifier, None);
    assert_eq!(feed.files[0].creator, None);
}

#[test]
fn search_reports_only_applied_spelling_corrections() {
    let response = |kind: &str| {
        format!(
            r#"{{"value":[{{"hitsContainers":[],"queryAlterationResponse":{{"queryAlterationType":"{kind}","queryAlteration":{{"alteredQueryString":"account"}}}}}}]}}"#
        )
    };
    let modified = companion::files::parse_search(response("Modification").as_bytes()).unwrap();
    assert_eq!(modified.correction.as_deref(), Some("account"));
    let suggested = companion::files::parse_search(response("Suggestion").as_bytes()).unwrap();
    assert_eq!(suggested.correction, None);
    assert!(companion::files::parse_search(br#"{"error":{}}"#).is_err());
    assert!(companion::files::parse_search(br#"{"value":[],"value":[]}"#).is_err());
}

#[test]
fn cached_search_feed_preserves_partial_status() {
    let stored = companion::files::encode_feed(&[], true);
    let read = companion::files::decode_feed(&stored).unwrap();
    assert!(read.partial);
    assert!(read.files.is_empty());
}

#[test]
fn user_search_clause_and_prefix_template_preserve_filters() {
    use companion::files::{Chip, search_template, user_query};
    let id = "00112233-4455-6677-8899-aabbccddeeff";
    let user = user_query(id, "me@example.com").unwrap();
    for property in [
        "ModifierAADIDs:00112233-4455-6677-8899-aabbccddeeff",
        "EditorOWSUSER:\"me@example.com\"",
        "AuthorOWSUSER:\"me@example.com\"",
        "SharedWithUsersOWSUSER:\"me@example.com\"",
    ] {
        assert!(user.contains(property));
    }
    assert!(user_query("invalid", "me@example.com").is_none());
    let guid_only = "(ModifierAADIDs:00112233-4455-6677-8899-aabbccddeeff)";
    assert_eq!(user_query(id, "").as_deref(), Some(guid_only));
    assert_eq!(user_query(id, "x\" OR *").as_deref(), Some(guid_only));
    let fallback_user = user_query(id, "").unwrap();
    assert!(search_template("report", None, None, &fallback_user).contains(guid_only));
    assert!(companion::graph::files_feed_body(&fallback_user).contains(guid_only));
    let template = search_template(
        "a",
        Some("AuthorOWSUSER:\"other@example.com\""),
        Some(Chip::Pdf),
        &user,
    );
    assert_eq!(
        template,
        format!(
            "((((({{searchTerms}}) OR ({{searchTerms}}*)) \
             AND (AuthorOWSUSER:\"other@example.com\") (filetype:pdf)) \
             XRANK(nb=3) (Title:a* OR Filename:a*)) \
             XRANK(nb=2) {user}) XRANK(nb=1) IsDocument:1"
        )
    );
    let unfiltered = search_template("a", None, None, &user);
    for kql in [&template, &unfiltered] {
        let mut depth = 0i32;
        for c in kql.chars() {
            depth += match c {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            assert!(depth >= 0, "unbalanced KQL: {kql}");
        }
        assert_eq!(depth, 0, "unbalanced KQL: {kql}");
    }
    assert!(unfiltered.ends_with(") XRANK(nb=1) IsDocument:1"));
    assert!(!unfiltered.contains("AND IsDocument:1"));
    assert!(!unfiltered.contains("filetype:"));
    let wildcard = search_template("*", None, None, &user);
    assert!(!wildcard.contains("{searchTerms}*"));
    assert!(!wildcard.contains("XRANK"));
    assert!(!wildcard.contains("IsDocument"));
}

#[test]
fn kql_templates_only_boost_positive_free_text() {
    use companion::files::search_template;
    let user = "(AuthorOWSUSER:\"me@example.com\")";
    let cases = [
        ("FileType:loop", vec![]),
        ("report AND FileType:loop", vec!["report"]),
        (
            "(budget OR report) AND FileType:pdf",
            vec!["budget", "report"],
        ),
        ("report NOT confidential", vec!["report"]),
        ("report -(secret OR draft)", vec!["report"]),
        (
            "report NOT (draft OR (confidential AND internal))",
            vec!["report"],
        ),
        ("+report -author:\"John Smith\"", vec!["report"]),
        ("report AND author:\"John Smith\"", vec!["report"]),
        (
            "report AND title:((budget OR finance) NOT \"old plan\")",
            vec!["report"],
        ),
        ("modified>=2024-01-01 AND report", vec!["report*"]),
        (
            "\"garden plan\" OR notes*",
            vec!["\"garden plan\"", "notes*"],
        ),
        ("report OR \"   \"", vec!["report"]),
        ("report OR \" garden \"", vec!["report"]),
        ("report* OR draft", vec!["report*", "draft*"]),
        ("(budget OR report)", vec!["budget", "report"]),
        ("\"garden plan\" report", vec!["\"garden plan\"", "report*"]),
        ("report \"garden plan\"", vec!["report", "\"garden plan\""]),
        ("(someting good -bad OR like:red)", vec!["someting", "good"]),
        ("report_ OR draft_", vec!["report_", "draft_"]),
        ("report NOT OR draft", vec![]),
        ("report title: (budget OR finance)", vec![]),
        ("report title:abc(budget OR finance)", vec!["report"]),
        ("report NEAR(n=4) draft", vec![]),
        ("report XRANK(nb=3) draft", vec![]),
        ("report AND (draft", vec![]),
        ("report author:\"unfinished", vec![]),
    ];
    for (query, expected) in cases {
        let template = search_template(query, None, None, user);
        let mut depth = 0i32;
        for c in template.chars() {
            depth += match c {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            assert!(depth >= 0, "{query}: {template}");
        }
        assert_eq!(depth, 0, "{query}: {template}");
        assert!(template.contains("{searchTerms}"), "{query}");
        assert!(!template.contains("{searchTerms}*"), "{query}");
        let expected_boost = expected
            .iter()
            .map(|term| format!("Title:{term} OR Filename:{term}"))
            .collect::<Vec<_>>()
            .join(" OR ");
        if expected.is_empty() {
            assert!(!template.contains("XRANK(nb=3)"), "{query}: {template}");
        } else {
            assert!(
                template.contains(&format!("XRANK(nb=3) ({expected_boost})")),
                "{query}: {template}"
            );
        }
        assert!(template.contains("XRANK(nb=2)"), "{query}");
        assert!(template.contains("XRANK(nb=1) IsDocument:1"), "{query}");
    }

    let plain = search_template("garden plan", None, None, user);
    assert!(plain.contains("({searchTerms}*)"));
    assert!(plain.contains(
        "XRANK(nb=3) (Title:garden OR Filename:garden OR Title:plan* OR Filename:plan*)"
    ));
    let trailing_space = search_template("garden plan ", None, None, user);
    assert_eq!(trailing_space, plain);
    let many = (0..100)
        .map(|index| format!("term{index}"))
        .collect::<Vec<_>>()
        .join(" ");
    let bounded = search_template(&many, None, None, user);
    assert!(bounded.contains("Title:term15 OR Filename:term15"));
    assert!(!bounded.contains("Title:term16"));
}

/// Stable IDs follow docs/data-sync-design.md: at most 128 bytes of ASCII
/// letters, digits and `-_.=+/:!`. Hits, used items and stored records
/// with another ID are left out.
#[test]
fn hostile_ids_are_left_out_at_parse_and_decode() {
    use companion::files::{File, decode_files, encode_files, parse_search, parse_used};
    let long = "a".repeat(129);
    let hostile = [
        long.as_str(),
        "a b",
        "a\u{202e}b",
        "a\\\"b",
        "a\\nb",
        "a,b",
        "\u{e5}",
    ];
    let mut search = String::from("{\"value\":[{\"hitsContainers\":[{\"hits\":[");
    for (index, id) in hostile.iter().enumerate() {
        let _ = write!(
            search,
            "{{\"hitId\":\"{id}\",\"resource\":{{\"name\":\"bad{index}.pdf\"}}}},"
        );
    }
    let fit = "b".repeat(128);
    let _ = write!(
        search,
        "{{\"hitId\":\"{fit}\",\"resource\":{{\"name\":\"long.pdf\"}}}},"
    );
    search.push_str("{\"hitId\":\"01A-_.=+/:!\",\"resource\":{\"name\":\"good.pdf\"}}]}]}]}");
    let feed = parse_search(search.as_bytes()).unwrap();
    let names: Vec<&str> = feed.files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["long.pdf", "good.pdf"]);
    let used = |id: &str| {
        format!(
            "{{\"value\":[{{\"resourceVisualization\":{{\"title\":\"Plan\",\"type\":\"Word\"}},\"resourceReference\":{{\"id\":\"drives/b!a/items/{id}\"}}}}]}}"
        )
    };
    assert_eq!(parse_used(used("01A").as_bytes()).unwrap().files.len(), 1);
    for id in ["a b", "a,b", long.as_str()] {
        assert!(
            parse_used(used(id).as_bytes()).unwrap().files.is_empty(),
            "{id}"
        );
    }
    // A stored record with an invalid ID is dropped; the others are read.
    let file = |id: &str, name: &str| File {
        id: String::from(id),
        name: String::from(name),
        ..File::default()
    };
    let stored = encode_files(&[file("a b", "bad.pdf"), file("01B", "good.pdf")]);
    let read = decode_files(&stored).unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].id, "01B");
}
