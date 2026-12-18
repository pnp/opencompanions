extern crate alloc;

#[allow(dead_code)]
#[path = r"..\src\ffi\utf.rs"]
mod utf;

#[path = r"..\src\com\mod.rs"]
mod com;
#[path = r"..\src\ffi\search.rs"]
mod search;

#[test]
fn finds_localized_text_without_case_sensitivity() {
    let query: Vec<u16> = "åNG".encode_utf16().collect();
    assert!(search::contains("An Ångström meeting", &query).unwrap());
    let query: Vec<u16> = "garden".encode_utf16().collect();
    assert!(search::contains("Community GARDEN", &query).unwrap());
    assert!(!search::contains("Reading room", &query).unwrap());
}

#[test]
fn empty_search_and_empty_subject_are_handled_without_calling_nls() {
    assert!(search::contains("", &[]).unwrap());
    assert!(!search::contains("", &[u16::from(b'x')]).unwrap());
}

#[test]
fn malformed_utf16_queries_are_replaced_without_damaging_valid_pairs() {
    for mut query in [
        vec![0xd800, u16::from(b'a'), 0xdc00],
        vec![0xd83d, 0xde80, 0xd800, 0xd83d, 0xde80],
        vec![0xdc00, 0xd800],
    ] {
        let expected: Vec<u16> = String::from_utf16_lossy(&query).encode_utf16().collect();
        search::replace_unpaired_surrogates(&mut query);
        assert_eq!(query, expected);
    }
}

#[test]
fn query_words_are_marked_where_they_occur_in_the_displayed_name() {
    let locale = search::Locale::named("en-US");
    let name: Vec<u16> = "Garden plan for the GARDEN club".encode_utf16().collect();
    // Each word marks its first occurrence, ignoring case.
    assert_eq!(locale.marks(&name, "garden CLUB"), [(0, 6), (27, 4)]);
    assert!(locale.marks(&name, "orchard").is_empty());
    assert!(locale.marks(&name, "   ").is_empty());
    assert!(locale.marks(&[], "garden").is_empty());
    // Ranges are UTF-16 units: a surrogate pair before the match counts two.
    let emoji: Vec<u16> = "\u{1f331} Seed list".encode_utf16().collect();
    assert_eq!(locale.marks(&emoji, "seed"), [(3, 4)]);
}

#[test]
fn people_match_word_starts_in_any_field_for_every_query_word() {
    let locale = search::Locale::named("en-US");
    let fields = [
        "Garnet",
        "\u{c5}sheim",
        "Garnet \u{c5}sheim",
        "garnet.a@contoso.example",
        "Orchard Planner",
    ];
    for query in [
        "gar", "\u{e5}SH", "plan", "contoso", "a", "orch gar", "GARNET.A",
    ] {
        assert!(locale.matches_words(&fields, query), "{query}");
    }
    // Inside a word, accents ignored, or one word unmatched: no match.
    for query in ["sheim", "arnet", "ash", "lanner", "gar seed", "orch@"] {
        assert!(!locale.matches_words(&fields, query), "{query}");
    }
    // An empty query matches; empty fields never do.
    assert!(locale.matches_words(&fields, "  "));
    assert!(!locale.matches_words(&["", ""], "a"));
    // Decomposed input matches its composed form (NFC).
    assert!(locale.matches_words(&fields, "a\u{30a}sh"));
    // Turkish dotless I is not dotted i in a Turkish locale.
    let turkish = search::Locale::named("tr-TR");
    assert!(!turkish.matches_words(&["Irmak"], "irm"));
    assert!(turkish.matches_words(&["Irmak"], "\u{131}rm"));
}
