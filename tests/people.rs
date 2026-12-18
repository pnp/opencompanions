#![allow(unsafe_code)]
//! The People model: parsing with stable IDs, invitees, favorites (limit,
//! order, Undo, stored form), details and the plain-text contact. Synthetic
//! people only.

extern crate alloc;

#[allow(dead_code)]
#[path = r"..\src\ffi\utf.rs"]
mod utf;

#[path = r"..\src\com\mod.rs"]
mod com;
#[allow(dead_code)]
#[path = r"..\src\ffi\search.rs"]
mod search;

use companion::list::Leading;
use companion::people::{
    Favorites, MAX_FAVORITES, Person, Refused, Removed, parse_invitees, parse_people, stable_id,
};
use search::Locale;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join("people")
            .join(name),
    )
    .unwrap()
}

#[test]
fn top_people_keep_order_and_only_valid_unique_stable_ids() {
    let people = parse_people(&fixture("demo.json")).unwrap();
    assert_eq!(people.len(), 12);
    assert_eq!(people[0].name, "Avery Fernsby");
    assert_eq!(people[0].email, "avery@contoso.example");
    assert_eq!(people[6].surname, "\u{c5}sheim");

    let hostile = parse_people(&fixture("hostile.json")).unwrap();
    let ids: Vec<&str> = hostile.iter().map(|person| person.id.as_str()).collect();
    assert_eq!(
        ids,
        ["p-ok-1", "p-rlo", "p-digits", "p-empty", "p-nulls", "p-amp"],
        "duplicates, invalid and empty IDs are dropped"
    );
    assert_eq!(
        hostile[0].title, "Garden Coordinator",
        "the first entry wins"
    );
    let nulls = &hostile[4];
    assert!(nulls.title.is_empty() && nulls.email.is_empty());
    for id in ["a", "AAMkAD-_.=+/:!9", &"x".repeat(128)] {
        assert!(stable_id(id), "{id}");
    }
    for id in [
        "",
        "has space",
        "line\nbreak",
        "bidi\u{202e}",
        "x@y",
        &"x".repeat(129),
    ] {
        assert!(!stable_id(id), "{id:?}");
    }
}

#[test]
fn older_large_top_people_cache_is_limited_without_losing_its_order() {
    let people: Vec<Person> = (0..150)
        .map(|index| Person {
            id: format!("person-{index}"),
            ..Person::default()
        })
        .collect();
    let bytes = companion::people::encode_people(&people);
    assert_eq!(companion::people::decode_people(&bytes).unwrap().len(), 150);
    let top = companion::people::decode_top_people(&bytes).unwrap();
    assert_eq!(top, people[..100]);
    let mut invalid = bytes;
    invalid.push(0);
    assert!(companion::people::decode_top_people(&invalid).is_none());
}

#[test]
fn malformed_people_input_fails_closed() {
    for input in [
        &b"{\"value\":[{\"id\":\"a\",\"id\":\"b\"}]}"[..],
        b"{\"value\":[{\"id\":\"a\"",
        b"{\"value\":[{\"displayName\":\"\xff\"}",
        b"[1,2]",
    ] {
        assert!(parse_people(input).is_err(), "{input:?}");
    }
    let many = format!(
        "{{\"value\":[{}]}}",
        (0..101)
            .map(|index| format!("{{\"id\":\"p{index}\"}}"))
            .collect::<Vec<_>>()
            .join(",")
    );
    assert!(
        parse_people(many.as_bytes()).is_err(),
        "more than 100 people"
    );
}

#[test]
fn rows_neutralize_spoofing_and_avatars_fall_back_to_the_glyph() {
    let locale = Locale::named("en-US");
    let hostile = parse_people(&fixture("hostile.json")).unwrap();
    let rlo = hostile[1].row(&locale);
    assert!(!rlo.primary.contains('\u{202e}'), "{:?}", rlo.primary);
    assert!(!rlo.secondary.contains('\u{200b}') && !rlo.secondary.contains('\u{2066}'));
    assert_eq!(
        hostile[2].row(&locale).leading,
        Leading::Avatar {
            initials: None,
            color: companion::list::avatar_color("p-digits")
        },
        "digits only: the person glyph in the same circle"
    );
    let empty = hostile[3].row(&locale);
    assert_eq!(empty.primary, "Unknown person");
    assert_eq!(
        hostile[5].row(&locale).primary,
        "R&D Team <b>bold</b>",
        "markup is text"
    );
    let avery = parse_people(&fixture("demo.json")).unwrap()[0].row(&locale);
    assert_eq!(avery.accessible_name(), "Avery Fernsby, Garden Coordinator");
    assert!(
        matches!(avery.leading, Leading::Avatar { initials: Some(ref letters), .. } if letters == "AF")
    );
}

#[test]
fn invitees_are_deduplicated_by_address_and_resources_without_address_skipped() {
    let invitees = parse_invitees(&fixture("meeting.json")).unwrap();
    let names: Vec<&str> = invitees.iter().map(|person| person.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Avery Fernsby",
            "Ivo Brannick",
            "Juniper Kell",
            "Briar Quillon",
            "Hollis Zephran",
            "Kestrel Ambry",
            "Linden Sorrell"
        ]
    );
    assert!(invitees.iter().all(|person| stable_id(&person.id)));
    assert!(invitees[0].id.starts_with("invitee:"));
    assert_ne!(invitees[0].id, invitees[1].id);
    assert!(parse_invitees(b"{\"attendees\":[],\"attendees\":[]}").is_err());
}

#[test]
fn details_and_contact_are_plain_text_with_absent_fields_omitted() {
    let people = parse_people(&fixture("demo.json")).unwrap();
    assert_eq!(
        people[1].details(),
        [
            "Briar Quillon",
            "Seed Librarian \u{b7} Library",
            "Hall B \u{b7} briar@contoso.example"
        ]
    );
    assert_eq!(
        people[1].contact(),
        "Briar Quillon\r\nSeed Librarian\r\nbriar@contoso.example"
    );
    let bare = Person {
        id: "p".into(),
        name: "Only Name".into(),
        ..Person::default()
    };
    assert_eq!(bare.details(), ["Only Name"]);
    assert_eq!(bare.contact(), "Only Name");
    let hostile = parse_people(&fixture("hostile.json")).unwrap();
    assert!(!hostile[1].contact().contains('\u{202e}'));
}

#[test]
fn favorites_cap_order_undo_and_stored_form() {
    let mut favorites = Favorites::default();
    for index in 0..MAX_FAVORITES {
        favorites.add(&format!("p{index}")).unwrap();
    }
    assert!(favorites.is_full());
    assert_eq!(favorites.add("p99"), Err(Refused::Full));
    assert_eq!(favorites.add("p3"), Err(Refused::Duplicate));
    assert_eq!(Favorites::default().add("bad id"), Err(Refused::Invalid));

    // Reorder with Alt+Up/Alt+Down; the ends do not wrap.
    assert_eq!(favorites.move_by("p0", true), None);
    assert_eq!(favorites.move_by("p9", false), None);
    assert_eq!(favorites.move_by("p2", true), Some(1));
    assert_eq!(&favorites.ids()[..3], ["p0", "p2", "p1"]);
    assert_eq!(favorites.move_by("p2", false), Some(2));
    assert_eq!(favorites.move_by("missing", true), None);

    // Undo restores the original position.
    let removed = favorites.remove("p4").unwrap();
    assert_eq!(
        removed,
        Removed {
            id: "p4".into(),
            index: 4
        }
    );
    assert!(!favorites.contains("p4"));
    assert!(favorites.undo(removed.clone()));
    assert_eq!(favorites.ids()[4], "p4");
    // Not when the person was added again meanwhile, or the list is full.
    let removed = favorites.remove("p4").unwrap();
    favorites.add("p4").unwrap();
    assert!(!favorites.undo(removed));
    let removed = favorites.remove("p5").unwrap();
    favorites.add("p10").unwrap();
    assert!(!favorites.undo(removed));

    let stored = favorites.encode();
    assert_eq!(Favorites::decode(&stored), Some(favorites.clone()));
    let mut wrong_version = stored.clone();
    wrong_version[0] = 2;
    let mut trailing = stored.clone();
    trailing.push(0);
    let duplicate = [1, 2, 1, b'a', 1, b'a'];
    let invalid = [1, 1, 3, b'a', b' ', b'b'];
    let too_many = [1, 11];
    for bytes in [
        &wrong_version[..],
        &trailing,
        &stored[..stored.len() - 1],
        &duplicate,
        &invalid,
        &too_many,
        &[],
    ] {
        assert_eq!(Favorites::decode(bytes), None, "{bytes:?}");
    }
}

fn synthetic(id: &str, name: &str) -> Person {
    Person {
        id: id.into(),
        name: name.into(),
        given: "Given".into(),
        surname: "Surname".into(),
        title: "Synthetic title".into(),
        department: String::new(),
        office: "Building 0".into(),
        email: "someone@contoso.example".into(),
    }
}

#[test]
fn a_people_page_keeps_eligible_people_and_validates_the_next_link() {
    let page = br#"{"value":[
        {"id":"p-1","displayName":"Ada Synthetic","scoredEmailAddresses":[{"address":"ada@contoso.example","relevanceScore":9}],"personType":{"class":"Person","subclass":"OrganizationUser"}},
        {"id":"p-2","displayName":"A Group","personType":{"class":"Group","subclass":"UnifiedGroup"}},
        {"id":"p-3","displayName":"A Room","personType":{"class":"Other","subclass":"Room"}},
        {"id":"p-4","displayName":"Guest Synthetic","personType":{"class":"Person","subclass":"Guest"}},
        {"id":"p-1","displayName":"Ada Again"},
        {"id":"bad id","displayName":"Unstable"}],
        "@odata.nextLink":"https://graph.microsoft.com/v1.0/me/people?$top=100&$skip=100"}"#;
    let (people, next) = companion::people::parse_people_page(page).unwrap();
    let ids: Vec<&str> = people.iter().map(|person| person.id.as_str()).collect();
    assert_eq!(ids, ["p-1", "p-4"]);
    assert_eq!(people[0].email, "ada@contoso.example");
    assert_eq!(next.as_deref(), Some("/v1.0/me/people?$top=100&$skip=100"));

    for hostile in [
        "https://evil.example/v1.0/me/people?$skip=100",
        "https://graph.microsoft.com.evil.example/v1.0/me/people?$skip=100",
        "https://graph.microsoft.com/v1.0/me/messages?$skip=100",
        "https://graph.microsoft.com/v1.0/me/people?$skip=1 00",
        "http://graph.microsoft.com/v1.0/me/people?$skip=100",
    ] {
        let page = ["{\"value\":[],\"@odata.nextLink\":\"", hostile, "\"}"].concat();
        assert!(
            companion::people::parse_people_page(page.as_bytes()).is_err(),
            "{hostile}"
        );
    }
    let (_, last) = companion::people::parse_people_page(br#"{"value":[]}"#).unwrap();
    assert_eq!(last, None);
}

#[test]
fn a_person_search_uses_the_resource_id_else_the_hit_id_in_graph_order() {
    let response = br##"{"value":[{"searchTerms":["an"],"hitsContainers":[{"hits":[
        {"hitId":"hit-1","rank":1,"resource":{"@odata.type":"#microsoft.graph.person","id":"p-9","displayName":"Second Person","emailAddresses":[{"address":"second@contoso.example"}]}},
        {"hitId":"hit-2","rank":2,"resource":{"displayName":"No Resource Id"}},
        {"hitId":"hit-3","rank":3,"resource":{"id":"p-8","displayName":"A Group","personType":{"class":"Group","subclass":"UnifiedGroup"}}},
        {"hitId":"hit-4","rank":4,"resource":{"id":"p-9","displayName":"Repeated"}}],
        "total":4,"moreResultsAvailable":false}]}]}"##;
    let people = companion::people::parse_person_search(response).unwrap();
    let ids: Vec<&str> = people.iter().map(|person| person.id.as_str()).collect();
    assert_eq!(ids, ["p-9", "hit-2"]);
    assert_eq!(people[0].email, "second@contoso.example");
    assert!(
        companion::people::parse_person_search(
            br#"{"value":[{"hitsContainers":[{"hits":null}]}]}"#
        )
        .unwrap()
        .is_empty()
    );
    assert!(
        companion::people::parse_person_search(br#"{"value":[{"hitsContainers":[{"hits":[{"#)
            .is_err()
    );
}

/// Live shape (2026-11-08): a person hit's ID is `<object>@<tenant>`, its
/// `resource.id` is a different value, and there is no address list, only
/// `userPrincipalName`. The object ID is what `/me/people` uses, so the
/// local and server tiers name a person the same way (no duplicate rows).
#[test]
fn a_person_search_hit_uses_the_directory_object_id_from_the_hit_id() {
    let response = br#"{"value":[{"hitsContainers":[{"hits":[
        {"hitId":"7c1d2e3f-0000-4000-8000-00000000000a@5a6b7c8d-0000-4000-8000-0000000000ff","resource":{"id":"resource-1","displayName":"Ivo Brannick","userPrincipalName":"ivo@contoso.example"}},
        {"hitId":"7c1d2e3f-0000-4000-8000-00000000000a@5a6b7c8d-0000-4000-8000-0000000000ff","resource":{"id":"resource-2","displayName":"Ivo again"}},
        {"hitId":"bad id@tenant","resource":{"id":"resource-3","displayName":"Fallback","scoredEmailAddresses":[{"address":"fallback@contoso.example"}],"userPrincipalName":"other@contoso.example"}}],
        "moreResultsAvailable":false}]}]}"#;
    let people = companion::people::parse_person_search(response).unwrap();
    let ids: Vec<&str> = people.iter().map(|person| person.id.as_str()).collect();
    assert_eq!(ids, ["7c1d2e3f-0000-4000-8000-00000000000a", "resource-3"]);
    assert_eq!(people[0].email, "ivo@contoso.example", "UPN stands in");
    assert_eq!(
        people[1].email, "fallback@contoso.example",
        "an address wins"
    );
}

#[test]
fn a_person_search_keeps_more_results_available() {
    use companion::people::parse_person_results;
    let hit = r#"{"hitId":"h-1","resource":{"id":"p-1","displayName":"Ada Synthetic"}}"#;
    let response = |more: &str| {
        format!(
            r#"{{"value":[{{"hitsContainers":[{{"hits":[{hit}],"moreResultsAvailable":{more}}}]}}]}}"#
        )
    };
    let found = parse_person_results(response("true").as_bytes()).unwrap();
    assert_eq!((found.people.len(), found.partial), (1, true));
    let found = parse_person_results(response("false").as_bytes()).unwrap();
    assert_eq!((found.people.len(), found.partial), (1, false));
    assert!(parse_person_results(response("\"yes\"").as_bytes()).is_err());
}

#[test]
fn stored_people_round_trip_and_fail_closed() {
    use companion::people::{decode_people, encode_people};
    let people = vec![
        synthetic("p-1", "Ada Synthetic"),
        synthetic("p-2", "Grace \u{202e}Synthetic"),
    ];
    let bytes = encode_people(&people);
    assert_eq!(decode_people(&bytes), Some(people.clone()));
    for cut in 0..bytes.len() {
        assert_eq!(decode_people(&bytes[..cut]), None, "cut at {cut}");
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert_eq!(decode_people(&trailing), None);
    let mut version = bytes.clone();
    version[0] = 9;
    assert_eq!(decode_people(&version), None);
    let twice = encode_people(&[synthetic("p-1", "A"), synthetic("p-1", "B")]);
    assert_eq!(decode_people(&twice), None, "a repeated ID");
    let unstable = encode_people(&[synthetic("bad id", "A")]);
    assert_eq!(decode_people(&unstable), None, "an invalid ID");
}

#[test]
fn stored_favorites_keep_their_order_and_captured_fields() {
    use companion::people::{decode_saved, encode_saved};
    let mut favorites = Favorites::default();
    for id in ["p-2", "p-1", "p-missing"] {
        favorites.add(id).unwrap();
    }
    let known = [
        synthetic("p-1", "Ada"),
        synthetic("p-2", "Grace"),
        synthetic("p-3", "Other"),
    ];
    let bytes = encode_saved(&favorites, &known);
    let (order, saved) = decode_saved(&bytes).unwrap();
    // A favorite without captured fields is dropped.
    assert_eq!(order.ids(), ["p-2", "p-1"]);
    let names: Vec<&str> = saved.iter().map(|person| person.name.as_str()).collect();
    assert_eq!(names, ["Grace", "Ada"]);
    for cut in 0..bytes.len() {
        assert_eq!(decode_saved(&bytes[..cut]), None, "cut at {cut}");
    }
    assert_eq!(decode_saved(&[]), None);
}

#[test]
fn invitees_are_shown_only_during_a_meeting_and_use_utc_boundaries() {
    use companion::people::{Meeting, invited};
    let meeting = |start, end, day| Meeting {
        start,
        end,
        day,
        invitees: vec![Person {
            id: "example".into(),
            ..Person::default()
        }],
        ..Meeting::default()
    };
    let meetings = vec![
        meeting(300, 400, 7),
        meeting(150, 250, 7),
        meeting(100, 200, 6), // Starts on the prior local date.
        meeting(0, 100, 6),
    ];
    for (now, expected) in [
        (100, Some(100)),
        (199, Some(100)),
        (200, Some(150)),
        (250, None),
        (299, None),
        (300, Some(300)),
        (400, None),
        (500, None),
    ] {
        assert_eq!(
            invited(&meetings, now).map(|meeting| meeting.start),
            expected,
            "now={now}"
        );
    }
    let invalid = vec![
        Meeting {
            start: 100,
            end: 200,
            ..Meeting::default()
        },
        meeting(200, 100, 7),
        meeting(150, 150, 7),
    ];
    assert_eq!(invited(&invalid, 150), None);
}

#[test]
fn the_invitee_record_round_trips_and_fails_closed() {
    use companion::people::{Meeting, decode_meetings, encode_meetings, invited};
    let person = |id: &str| Person {
        id: String::from(id),
        name: String::from("Ada Example"),
        email: String::from("ada@example.com"),
        ..Person::default()
    };
    let meetings = vec![
        Meeting {
            start: 100,
            end: 200,
            day: 7,
            subject: String::from("Planning"),
            invitees: vec![person("a-1"), person("bad id with spaces")],
            organizer: String::from("a-1"),
            more: 3,
        },
        Meeting {
            start: 300,
            end: 400,
            day: 7,
            invitees: vec![person("b-2")],
            ..Meeting::default()
        },
    ];
    let bytes = encode_meetings(&meetings);
    let read = decode_meetings(&bytes).unwrap();
    assert_eq!(read[0].invitees.len(), 1, "an unsafe ID is never written");
    assert_eq!(
        (
            read[0].subject.as_str(),
            read[0].organizer.as_str(),
            read[0].more
        ),
        ("Planning", "a-1", 3)
    );
    // Older records cannot establish whether the user declined.
    let mut first = vec![1u8, 1, 0];
    for value in [100i64, 200, 7] {
        first.extend_from_slice(&value.to_le_bytes());
    }
    first.extend_from_slice(&0u16.to_le_bytes());
    assert_eq!(decode_meetings(&first), None, "version 1 needs a refresh");
    let mut second = bytes.clone();
    second[0] = 2;
    assert_eq!(decode_meetings(&second), None, "version 2 needs a refresh");
    assert_eq!(invited(&read, 150).map(|meeting| meeting.start), Some(100));
    assert_eq!(invited(&read, 250), None, "no fallback to a future meeting");
    assert_eq!(invited(&read, 400), None, "ended");
    assert_eq!(decode_meetings(&bytes[..bytes.len() - 1]), None);
    let mut trailing = bytes.clone();
    trailing.push(1);
    assert_eq!(decode_meetings(&trailing), None);
    assert_eq!(decode_meetings(&[9, 0, 0]), None, "version");
    assert_eq!(
        decode_meetings(&[companion::people::MEETINGS_VERSION, 0xff, 0xff]),
        None,
        "count"
    );
}
