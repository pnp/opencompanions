use companion::ask::{Conversation, MAX_PROMPT_BYTES, Status};

#[test]
fn source_titles_use_honest_search_labels_without_changing_targets() {
    use companion::ask::sources::Source;
    let target = "https://example.com/search?q=Alex+%26+Ren%C3%A9&tracking=opaque#part";
    let mut source = Source {
        label: String::new(),
        target: target.into(),
    };
    assert_eq!(source.title(), "Search: Alex & Ren\u{e9}");
    assert_eq!(source.target, target);
    source.label = "example.com".into();
    assert_eq!(source.title(), "Search: Alex & Ren\u{e9}");
    source.label = "Project review".into();
    assert_eq!(source.title(), "Project review");
    for query in [
        "q=",
        "q=one&q=two",
        "%71=one&q=two",
        "q=%ff",
        "q=%E2%80%AEhidden",
        "q=%E2%80%A8line",
    ] {
        source.label.clear();
        source.target = format!("https://example.com/search?{query}");
        assert_eq!(source.title(), "Untitled source", "{query}");
    }
    source.target = format!("https://example.com/search?q={}", "a".repeat(161));
    assert_eq!(source.title(), "Untitled source");
    source.target = "https://example.com/item?q=not-a-title".into();
    assert_eq!(source.title(), "Untitled source");
    source.target = format!("https://example.com/search?q={}", "a".repeat(160));
    assert_eq!(source.title(), format!("Search: {}", "a".repeat(160)));
    let document = companion::ask::markdown::render(
        "[example.com](https://example.com/item) [Project review](https://example.com/item)",
        600,
    )
    .unwrap();
    assert_eq!(document.sources[0].title(), "Project review");
}

#[test]
fn markdown_answers_format_headings_tables_and_inert_sources() {
    let input = "# Today\nA **bold** and *short* answer.\n\n| Time | Meeting |\n| --- | --- |\n| 09:00 | [Design review](https://example.com/meet(1)) |\n- Bring `notes`";
    let parsed = companion::ask::markdown::render(input, 600).unwrap();
    let document = parsed.rtf;
    assert!(document.contains("\\b\\fs30 Today"));
    assert!(document.contains("{\\b bold}"));
    assert!(document.contains("{\\i short}"));
    assert!(document.contains("\\trowd"));
    assert!(document.contains("Design review [1]"));
    assert!(!document.contains("https://"));
    assert_eq!(parsed.sources[0].target, "https://example.com/meet(1)");
    assert!(document.contains("\\bullet\\tab Bring {\\f1 notes}"));
    assert!(!document.contains("\\field"));
    assert!(!document.contains("| --- |"));
}

#[test]
fn sources_deduplicate_exact_targets_and_keep_useful_labels() {
    let input = "[1](https://example.com/item?q=one#part) [Design review](https://example.com/item?q=one#part) [2](https://example.com/item?q=two#part)";
    let document = companion::ask::markdown::render(input, 600).unwrap();
    assert_eq!(document.sources.len(), 2);
    assert_eq!(document.sources[0].label, "Design review");
    assert_eq!(
        document.sources[0].target,
        "https://example.com/item?q=one#part"
    );
    assert_eq!(
        document.sources[1].target,
        "https://example.com/item?q=two#part"
    );
    assert!(document.rtf.contains("[1] Design review [1] [2]"));
    assert!(!document.rtf.contains("https://"));
    assert!(!document.rtf.contains("1 [1]"));
}

#[test]
fn a_source_footer_moves_outside_the_answer_without_hiding_prose_or_code() {
    let input = "Read [9] and [Report][4].\n\n## Sources\n[4]: https://example.com/report?a=1#one\n[9] https://example.com/report?a=1#two";
    let document = companion::ask::markdown::render(input, 600).unwrap();
    assert_eq!(document.sources.len(), 2);
    assert_eq!(document.sources[0].label, "Report");
    assert!(document.rtf.contains("Read [2] and Report [1]."));
    assert!(!document.rtf.contains("Sources"));
    assert!(!document.rtf.contains("https://"));
    let mixed = companion::ask::markdown::render(
        "Compare [9] with [New source](https://example.com/new).\nSources\n[9] https://example.com/original",
        600,
    ).unwrap();
    assert!(mixed.rtf.contains("Compare [1] with New source [2]."));
    assert_eq!(mixed.sources.len(), 2);
    let uppercase = companion::ask::markdown::render(
        "Read [1].\nSources\n[1] HTTPS://EXAMPLE.COM/report?q=one#part",
        600,
    )
    .unwrap();
    assert_eq!(
        uppercase.sources[0].target,
        "HTTPS://EXAMPLE.COM/report?q=one#part"
    );
    assert!(!uppercase.rtf.contains("HTTPS://"));
    for input in [
        "Sources\nThis is part of the answer.",
        "```\nSources\n[1] https://example.com\n```",
    ] {
        let document = companion::ask::markdown::render(input, 600).unwrap();
        assert!(document.sources.is_empty());
        assert!(document.rtf.contains("Sources"));
    }
}

#[test]
fn explicit_source_targets_use_strict_https_without_extending_graph_hosts() {
    use companion::url::{AllowedUrl, HttpsUrl};
    let target = "HTTPS://example.com:443/a%20b?q=one&next=two#section";
    let url = HttpsUrl::new(target).unwrap();
    assert_eq!(url.as_str(), target);
    assert_eq!(url.host(), "example.com");
    assert!(AllowedUrl::new(target).is_err());
    for invalid in [
        "http://example.com",
        "javascript:alert(1)",
        "file:///C:/test",
        "https://user:password@example.com",
        "https://example.com@evil.example",
        "https://example.com\\evil",
        "https://example.com/ bad",
        "https://example.com/\n",
        "https://example.com:0",
        "https://example.com:65536",
        "https://example.com:abc",
        "https://.example.com",
        "https://-bad.example.com",
        "https://999.1.1.1",
        "https://example.com/%00",
        "https://example.com/%0d",
        "https://example.com/%7F",
        "https://example.com/%zz",
        "https://example.com/%",
        "https://example.com/\u{202e}exe",
        "https://example.com/\u{200b}hidden",
    ] {
        assert!(HttpsUrl::new(invalid).is_err(), "{invalid:?}");
    }

    let document = companion::ask::markdown::render("[Blocked](javascript:alert(1))", 600).unwrap();
    assert!(document.sources[0].url().is_err());
    assert!(!document.rtf.contains("javascript"));
}

#[test]
fn source_limits_and_unsupported_footers_keep_the_answer_readable() {
    use core::fmt::Write;
    let mut input = String::new();
    for index in 0..=companion::ask::sources::MAX_SOURCES {
        write!(input, "[Source {index}](https://example.com/{index}) ").unwrap();
    }
    let document = companion::ask::markdown::render(&input, 600).unwrap();
    assert_eq!(document.sources.len(), companion::ask::sources::MAX_SOURCES);
    assert!(document.rtf.contains("Source 128"));
    for footer in [
        "Sources\n[1] https://example.com/a\n[1] https://example.com/b",
        "Sources\n[1] https://example.com/a\nDo not hide this factual claim.",
    ] {
        let document = companion::ask::markdown::render(footer, 600).unwrap();
        assert!(document.sources.is_empty());
        assert!(document.rtf.contains("Sources"));
        assert!(document.rtf.contains("https://example.com/a"));
    }
    let target = format!(
        "https://example.com/{}?a=one&b=two#part",
        "a".repeat(12_000)
    );
    let document =
        companion::ask::markdown::render(&format!("[Long source]({target})"), 600).unwrap();
    assert_eq!(document.sources[0].target, target);
    assert_eq!(document.sources[0].url().unwrap().as_str(), target);
    assert!(!document.rtf.contains("https://"));
}

#[test]
fn markdown_never_treats_returned_rtf_or_unicode_as_control_sequences() {
    let input = "{\\object\\objdata 1234} **safe** \u{1f331} \u{00e5}";
    let document = companion::ask::markdown::document(input, 600).unwrap();
    assert!(document.contains("\\{\\\\object\\\\objdata 1234\\}"));
    assert!(document.contains("\\u-10180?\\u-8399?"));
    assert!(document.contains("\\u229?"));
    assert!(companion::ask::markdown::document("invalid\0text", 600).is_err());
    assert!(
        companion::ask::markdown::document(
            &"x".repeat(companion::workiq::MAX_ANSWER_BYTES + 1),
            600
        )
        .is_err()
    );
    assert!(companion::ask::markdown::document("text", 0).is_err());
}

#[test]
fn malformed_markdown_is_bounded_and_remains_readable() {
    let input = "[".repeat(companion::workiq::MAX_ANSWER_BYTES - 3) + "](";
    let document = companion::ask::markdown::document(&input, 600).unwrap();
    assert!(document.contains(&input));
    assert!(document.len() < 1024 * 1024);
    let code = companion::ask::markdown::document("```\n**literal**\n```", 600).unwrap();
    assert!(code.contains("**literal**"));
}

#[test]
fn questions_remain_local_until_a_service_is_connected() {
    let mut conversation = Conversation::default();
    assert_eq!(
        conversation.submit("  What should I prepare for tomorrow?  "),
        Status::NotConnected
    );
    assert_eq!(conversation.prompt(), "What should I prepare for tomorrow?");
    conversation.reset();
    assert_eq!(conversation.prompt(), "");
    assert_eq!(conversation.status(), Status::NotConnected);
}

#[test]
fn invalid_input_does_not_replace_the_previous_question() {
    let mut conversation = Conversation::default();
    conversation.submit("Previous question");
    for input in ["", " \t\r\n", "\u{2003}"] {
        assert_eq!(conversation.submit(input), Status::Empty);
        assert_eq!(conversation.prompt(), "Previous question");
    }
    assert_eq!(
        conversation.submit(&"a".repeat(MAX_PROMPT_BYTES + 1)),
        Status::TooLong
    );
    assert_eq!(conversation.prompt(), "Previous question");
}

#[test]
fn prompt_bound_is_utf8_bytes_not_characters() {
    let mut conversation = Conversation::default();
    assert_eq!(
        conversation.submit(&"a".repeat(MAX_PROMPT_BYTES)),
        Status::NotConnected
    );
    let multibyte = "\u{1f331}".repeat(MAX_PROMPT_BYTES / 4);
    assert_eq!(conversation.submit(&multibyte), Status::NotConnected);
    assert_eq!(conversation.submit(&(multibyte + "a")), Status::TooLong);
}

#[test]
fn connected_turns_cannot_replay_while_busy_and_reset_drops_context() {
    let mut conversation = Conversation::default();
    conversation.connect();
    assert_eq!(conversation.submit("First question"), Status::Ready);
    assert!(conversation.begin());
    assert!(!conversation.begin());
    assert_eq!(conversation.submit("Double click"), Status::Busy);
    conversation.reset();
    assert_eq!(conversation.status(), Status::Busy);
    assert_eq!(conversation.prompt(), "First question");
    assert!(conversation.complete(Ok(companion::workiq::Reply {
        text: "Synthetic answer".into(),
        context: Some("synthetic-context".into()),
    })));
    assert!(!conversation.complete(Err("Duplicate completion")));
    assert_eq!(conversation.status(), Status::Answer);
    assert_eq!(conversation.answer(), "Synthetic answer");
    assert_eq!(conversation.context(), Some("synthetic-context"));
    conversation.submit("Follow-up");
    assert!(conversation.begin());
    assert!(conversation.complete(Err("Synthetic service failure")));
    assert!(!conversation.complete(Err("Duplicate failure")));
    assert_eq!(conversation.status(), Status::Failed);
    assert_eq!(conversation.context(), Some("synthetic-context"));
    conversation.reset();
    assert_eq!(conversation.status(), Status::Ready);
    assert_eq!(conversation.context(), None);
    assert_eq!(conversation.answer(), "");
}
