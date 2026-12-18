#![allow(unsafe_code)]

extern crate alloc;

#[allow(dead_code)]
#[path = r"..\src\ffi\utf.rs"]
mod utf;

#[path = r"..\src\com\mod.rs"]
mod com;
#[allow(dead_code)]
#[path = r"..\src\ffi\search.rs"]
mod search;

use companion::files::Kind;
use companion::list::{
    AVATAR_COLORS, Focus, Key, Leading, List, Row, avatar, avatar_color, initials,
};
use search::Locale;

fn english() -> Locale {
    Locale::named("en-US")
}

/// Synthetic people only: no real names or addresses.
fn person(id: &str, given: &str, surname: &str, title: &str, actionable: bool) -> Row {
    let display = format!("{given} {surname}");
    Row::new(
        id.to_string(),
        avatar(&english(), id, given, surname, &display),
        &display,
        title,
        actionable,
    )
}

fn fixture() -> Vec<Row> {
    vec![
        person(
            "p1",
            "Avery",
            "Fernsby",
            "Seed librarian - North hall",
            true,
        ),
        person("p2", "Briar", "Quillon", "Compost lead - Garden room", true),
        person("p3", "Cedar", "Ollowell", "Beekeeper - North hall", false),
        person("p4", "Dune", "Marrick", "Greenhouse - South annex", true),
        person("p5", "Ember", "Taliore", "Volunteer - Garden room", true),
    ]
}

fn list() -> List {
    let mut list = List::new(64, 192);
    list.set_rows(fixture(), Vec::new(), "", &english());
    list
}

#[test]
fn viewport_rows_include_partial_rows_and_exclude_hidden_rows() {
    let mut list = list();
    assert_eq!(list.viewport_rows(), 0..3);
    list.scroll_by(1);
    assert_eq!(list.viewport_rows(), 0..4);
    list.scroll_by(64);
    assert_eq!(list.viewport_rows(), 1..5);
    list.set_viewport(0);
    assert!(list.viewport_rows().is_empty());
}

#[test]
fn initials_follow_the_people_design_and_fall_back_to_a_glyph() {
    let initials_of = |locale: &Locale, given: &str, surname: &str, display: &str| {
        initials(locale, given, surname, display).expect("expected initials")
    };
    let en = english();
    assert_eq!(initials_of(&en, "avery", "fernsby", ""), "AF");
    assert_eq!(initials_of(&en, "", "", "briar de la quillon"), "BQ");
    assert_eq!(initials_of(&en, "", "", "(Cedar)"), "C");
    assert_eq!(initials_of(&en, "1Dune", "", "x"), "D");
    // NFD input gives the same composed initial as NFC input.
    assert_eq!(initials_of(&en, "e\u{301}lan", "o\u{308}rsted", ""), "ÉÖ");
    assert_eq!(initials_of(&en, "élan", "örsted", ""), "ÉÖ");
    // A letter without a composed form keeps its combining mark.
    assert_eq!(initials_of(&en, "q\u{307}uill", "", ""), "Q\u{307}");
    // A following precomposed letter is not a mark ("SØ" was wrong).
    assert_eq!(initials_of(&Locale::named("nb-NO"), "søren", "", ""), "S");
    // Linguistic casing follows the locale: Turkish dotted capital I.
    assert_eq!(
        initials_of(&Locale::named("tr-TR"), "ismail", "ılgaz", ""),
        "İI"
    );
    assert_eq!(initials_of(&en, "ismail", "", ""), "I");
    // Hostile and empty names: digits only, symbols only, emoji only,
    // empty, whitespace, bidi and zero-width controls only.
    for display in [
        "123 - !!",
        "",
        "   ",
        "\u{1f600}\u{1f33f}",
        "#$%&*",
        "\u{202e}\u{200b}\u{feff}",
        "\u{fffd}",
    ] {
        assert_eq!(initials(&en, "", "", display), None, "{display:?}");
        assert_eq!(
            avatar(&en, "id-1", "", "", display),
            Leading::Avatar {
                initials: None,
                color: avatar_color("id-1")
            }
        );
    }
}

#[test]
fn avatar_colours_follow_the_id_not_the_name() {
    let en = english();
    let first = avatar(
        &en,
        "00000000-0000-0000-0000-000000000001",
        "Avery",
        "Fernsby",
        "",
    );
    let renamed = avatar(
        &en,
        "00000000-0000-0000-0000-000000000001",
        "Avery",
        "Quillon",
        "",
    );
    let Leading::Avatar { color, .. } = first else {
        panic!("expected an avatar");
    };
    assert!(matches!(renamed, Leading::Avatar { color: same, .. } if same == color));
    // Stable across runs and builds: FNV-1a, not a seeded hasher.
    assert_eq!(avatar_color(""), (0x811c_9dc5_u32 % 10) as u8);
    let mut seen = [false; AVATAR_COLORS as usize];
    for index in 0..200 {
        let color = avatar_color(&format!("person-{index}"));
        assert!(color < AVATAR_COLORS);
        seen[usize::from(color)] = true;
    }
    assert!(seen.iter().all(|&used| used), "every colour is reachable");
}

#[test]
fn row_text_is_neutralized_and_matched_linguistically() {
    let row = Row::new(
        "z".to_string(),
        Leading::File {
            kind: Kind::Other,
            extension: String::new(),
        },
        "Ad\u{200b}min",
        "invoice\u{202e}fdp.exe",
        true,
    );
    assert_eq!(row.primary, "Ad\u{fffd}min");
    assert_eq!(row.secondary, "invoice\u{fffd}fdp.exe");
    let mut list = List::new(64, 192);
    let rows = vec![
        Row::new(
            "1".to_string(),
            Leading::File {
                kind: Kind::Other,
                extension: String::new(),
            },
            "Jose\u{301} Ruiz",
            "",
            true,
        ),
        Row::new(
            "2".to_string(),
            Leading::File {
                kind: Kind::Other,
                extension: String::new(),
            },
            "ISTANBUL office",
            "",
            true,
        ),
        Row::new(
            "3".to_string(),
            Leading::File {
                kind: Kind::Other,
                extension: String::new(),
            },
            "İzmir office",
            "",
            true,
        ),
    ];
    list.set_rows(rows, Vec::new(), "josé", &english());
    assert_eq!(list.len(), 1, "NFD text matches an NFC query");
    list.set_filter("istanbul", &english());
    assert_eq!(list.row(0).map(|row| row.id.as_str()), Some("2"));
    // Turkish: dotless I does not match a dotted i; dotted İ does.
    list.set_filter("istanbul", &Locale::named("tr-TR"));
    assert!(list.is_empty());
    list.set_filter("izmir", &Locale::named("tr-TR"));
    assert_eq!(list.row(0).map(|row| row.id.as_str()), Some("3"));
}

#[test]
fn rows_announce_both_lines_and_a_missing_action() {
    let rows = fixture();
    assert_eq!(
        rows[0].accessible_name(),
        "Avery Fernsby, Seed librarian - North hall"
    );
    assert_eq!(
        rows[2].accessible_name(),
        "Cedar Ollowell, Beekeeper - North hall. This file's link can't be opened here."
    );
}

#[test]
fn local_tier_comes_first_and_server_rows_keep_their_order_without_duplicates() {
    let mut list = List::new(64, 192);
    let server = vec![
        person("s1", "Fennel", "Ashgrove", "Server first", true),
        person("p2", "Briar", "Quillon", "Duplicate of a local row", true),
        person("s2", "Gale", "Brindle", "Server second", true),
    ];
    list.set_rows(fixture(), server, "", &english());
    let ids: Vec<&str> = list.visible().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, ["p1", "p2", "p3", "p4", "p5", "s1", "s2"]);
    assert_eq!(list.row(1).unwrap().secondary, "Compost lead - Garden room");
    // Server rows were matched by Graph (possibly on content), so the
    // local filter never hides them; once the local `p2` is filtered out,
    // the server's `p2` shows in Graph's position (AGENTS.md 5.8).
    list.set_filter("ashgrove", &english());
    let ids: Vec<&str> = list.visible().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, ["s1", "p2", "s2"]);
    assert_eq!(list.row(1).unwrap().secondary, "Duplicate of a local row");
}

fn file(id: &str, name: &str, line: &str) -> Row {
    Row::new(
        id.to_string(),
        Leading::File {
            kind: Kind::Word,
            extension: String::new(),
        },
        name,
        line,
        true,
    )
}

/// Files: a cached file whose name does not match the query, but whose
/// content Graph matched, appears once, as a server hit.
#[test]
fn a_server_hit_for_a_cached_file_that_does_not_match_locally_is_shown() {
    let mut list = List::new(64, 192);
    let feed = vec![
        file("f1", "Quarterly plan", "You opened this"),
        file("f2", "Garden rota", "You modified this"),
    ];
    let server = vec![file("f1", "Quarterly plan", "Matched on content")];
    list.set_rows(feed, server, "compost", &english());
    let ids: Vec<&str> = list.visible().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, ["f1"]);
    assert_eq!(list.row(0).unwrap().secondary, "Matched on content");
}

/// People: a cached person who does not match locally (the server matched
/// another field) appears once, as a server hit.
#[test]
fn a_server_hit_for_a_cached_person_that_does_not_match_locally_is_shown() {
    let mut list = List::new(64, 192);
    let server = vec![person("p4", "Dune", "Marrick", "Matched by Graph", true)];
    list.set_rows(fixture(), server, "orchard", &english());
    assert_eq!(list.len(), 1);
    assert_eq!(list.row(0).unwrap().id, "p4");
    assert_eq!(list.row(0).unwrap().secondary, "Matched by Graph");
}

/// Local matches keep their stored order, server rows follow in Graph's
/// order; only IDs visible in the local tier are dropped, and nothing is
/// sorted or interleaved.
#[test]
fn tiers_keep_their_order_and_drop_only_server_rows_visible_locally() {
    let mut list = List::new(64, 640);
    let server = vec![
        person("s9", "Fennel", "Ashgrove", "Server first", true),
        person("p5", "Ember", "Taliore", "Visible locally", true),
        person("p3", "Cedar", "Ollowell", "Not visible locally", true),
        person("s1", "Gale", "Brindle", "Server last", true),
        person(
            "s9",
            "Fennel",
            "Ashgrove",
            "Repeat within the server tier",
            true,
        ),
    ];
    list.set_rows(fixture(), server, "garden", &english());
    let ids: Vec<&str> = list.visible().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, ["p2", "p5", "s9", "p3", "s1"]);
    assert_eq!(list.row(1).unwrap().secondary, "Volunteer - Garden room");
    assert_eq!(list.row(3).unwrap().secondary, "Not visible locally");
    // A filter change re-evaluates which local rows are visible.
    list.set_filter("ember", &english());
    let ids: Vec<&str> = list.visible().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, ["p5", "s9", "p3", "s1"]);
}

#[test]
fn filtering_matches_every_word_and_a_query_change_resets_the_selection() {
    let mut list = list();
    list.set_filter("north", &english());
    let ids: Vec<&str> = list.visible().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, ["p1", "p3"]);
    list.set_filter("GARDEN ember", &english());
    assert_eq!(list.len(), 1);
    assert_eq!(list.row(0).unwrap().id, "p5");
    list.set_filter("", &english());
    assert!(list.select(4));
    // A query change resets the selection to none (AGENTS.md 5.9 (9)),
    // even when the focused row still matches.
    list.set_filter("garden", &english());
    assert_eq!(list.focus(), Focus::Search);
    // A refresh keeps focus on the surviving identity at its new position.
    assert!(list.select(1));
    let mut rows = fixture();
    rows.reverse();
    list.set_rows(rows, Vec::new(), "garden", &english());
    assert_eq!(list.row(0).unwrap().id, "p5");
    assert_eq!(list.focus(), Focus::Row(0));
    // A refresh that drops it returns focus to the search field.
    list.set_rows(
        fixture().into_iter().filter(|row| row.id != "p5").collect(),
        Vec::new(),
        "garden",
        &english(),
    );
    assert_eq!(list.focus(), Focus::Search);
    list.set_filter("no such text", &english());
    assert!(list.is_empty());
    assert_eq!(list.key(Key::Down), Focus::Search);
}

#[test]
fn keyboard_moves_between_search_and_rows_and_keeps_the_row_in_view() {
    let mut list = list();
    // Three 64-DIP rows fit in the 192-DIP viewport.
    assert_eq!(list.key(Key::Up), Focus::Search);
    assert_eq!(list.key(Key::Down), Focus::Row(0));
    assert_eq!(list.key(Key::Up), Focus::Search);
    assert_eq!(list.key(Key::End), Focus::Row(4));
    assert_eq!(list.scroll(), 2 * 64);
    assert_eq!(list.key(Key::Down), Focus::Row(4));
    assert_eq!(list.key(Key::PageUp), Focus::Row(1));
    assert_eq!(list.scroll(), 64);
    assert_eq!(list.key(Key::Home), Focus::Row(0));
    assert_eq!(list.scroll(), 0);
    assert_eq!(list.key(Key::PageDown), Focus::Row(3));
    assert_eq!(list.row_span(3), Some((128, 192)));
    assert!(!list.select(5));
}

#[test]
fn hover_and_scrolling_stay_inside_the_rows() {
    let mut list = list();
    assert!(list.hover_at(Some(70)));
    assert_eq!(list.hover(), Some(1));
    assert!(!list.hover_at(Some(100)));
    list.scroll_by(1_000);
    assert_eq!(list.scroll(), 5 * 64 - 192);
    assert!(list.hover_at(Some(0)));
    assert_eq!(list.hover(), Some(2));
    assert!(list.hover_at(Some(192)));
    assert_eq!(list.hover(), None);
    assert!(!list.hover_at(Some(-1)));
    list.scroll_by(i32::MIN);
    assert_eq!(list.scroll(), 0);
    assert_eq!(list.row_span(9), None);
}

#[test]
fn quick_actions_are_muted_at_rest_and_disabled_ones_stay_distinct() {
    use companion::list::Ink;
    let mut list = list();
    // At rest every row's available actions are muted, never full.
    assert_eq!(list.action_ink(0, true), Ink::Rest);
    assert_eq!(list.action_ink(0, false), Ink::Disabled);
    // The hovered row shows its actions at full strength.
    assert!(list.hover_at(Some(70)));
    assert_eq!(list.action_ink(1, true), Ink::Full);
    assert_eq!(list.action_ink(0, true), Ink::Rest);
    // The keyboard-focused row too, while a disabled action stays disabled
    // there, so focus shows which actions the row offers.
    assert!(list.select(3));
    assert_eq!(list.action_ink(3, true), Ink::Full);
    assert_eq!(list.action_ink(3, false), Ink::Disabled);
    assert_eq!(list.action_ink(1, true), Ink::Full);
    list.hover_at(None);
    assert_eq!(list.action_ink(1, true), Ink::Rest);
    assert_eq!(list.key(Key::Home), Focus::Row(0));
    assert_eq!(list.action_ink(0, true), Ink::Full);
    assert_eq!(list.action_ink(3, true), Ink::Rest);
}
