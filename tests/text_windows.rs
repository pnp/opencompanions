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

use core::cmp::Ordering;
use search::Locale;

#[test]
fn boundary_conversion_uses_one_reused_buffer() {
    let mut buffer = Vec::new();
    assert!(com::wide_into("Å\u{1f600} garden", &mut buffer));
    assert_eq!(
        buffer,
        "Å\u{1f600} garden".encode_utf16().collect::<Vec<_>>()
    );
    let capacity = buffer.capacity();
    assert!(com::wide_into("ab", &mut buffer));
    assert_eq!(buffer, [u16::from(b'a'), u16::from(b'b')]);
    assert_eq!(buffer.capacity(), capacity, "the buffer is reused");
    assert!(com::wide_into("", &mut buffer));
    assert!(buffer.is_empty());
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[test]
fn nfd_and_nfc_forms_match_each_other() {
    assert_eq!(search::normalize(&wide("e\u{301}")).unwrap(), wide("é"));
    assert_eq!(search::normalize(&wide("é")).unwrap(), wide("é"));
    assert!(search::normalize(&[]).unwrap().is_empty());
    let en = Locale::named("en-US");
    assert!(en.contains("Café opening", &wide("cafe\u{301}")).unwrap());
    assert!(en.contains("Cafe\u{301} opening", &wide("CAFÉ")).unwrap());
    // Accent-sensitive by design: "e" does not match "é".
    assert!(!en.contains("Café", &wide("cafe ")).unwrap());
    assert!(!en.contains("Café", &wide("cafe")).unwrap());
    assert!(en.contains("anything", &[]).unwrap());
    assert!(!en.contains("", &wide("a")).unwrap());
    // The user's locale is the default.
    assert!(search::contains("Garden ROOM", &wide("room")).unwrap());
}

#[test]
fn turkish_dotted_and_dotless_i_follow_the_locale() {
    let tr = Locale::named("tr-TR");
    let en = Locale::named("en-US");
    assert!(en.contains("ISTANBUL", &wide("istanbul")).unwrap());
    assert!(!tr.contains("ISTANBUL", &wide("istanbul")).unwrap());
    assert!(tr.contains("ISTANBUL", &wide("ıstanbul")).unwrap());
    assert!(tr.contains("İSTANBUL", &wide("istanbul")).unwrap());
}

#[test]
fn norwegian_sorting_puts_aa_ring_after_z() {
    let nb = Locale::named("nb-NO");
    let en = Locale::named("en-US");
    assert_eq!(nb.compare("Åsheim", "Zeta").unwrap(), Ordering::Greater);
    assert_eq!(nb.compare("Øvre", "Zeta").unwrap(), Ordering::Greater);
    assert_eq!(nb.compare("Æble", "Øvre").unwrap(), Ordering::Less);
    assert_eq!(en.compare("Åsheim", "Zeta").unwrap(), Ordering::Less);
    // Case is ignored and digits compare as numbers.
    assert_eq!(nb.compare("report 9", "Report 10").unwrap(), Ordering::Less);
    assert_eq!(nb.compare("a", "A").unwrap(), Ordering::Equal);
    // NFD and NFC sort as the same name.
    assert_eq!(nb.compare("A\u{30a}s", "Ås").unwrap(), Ordering::Equal);
}

#[test]
fn lone_surrogates_from_an_edit_control_become_u_fffd() {
    let mut text = vec![0x61, 0xd800, 0x62, 0xdc00, 0xd83d, 0xde80, 0xd83d];
    search::replace_unpaired_surrogates(&mut text);
    assert_eq!(text, [0x61, 0xfffd, 0x62, 0xfffd, 0xd83d, 0xde80, 0xfffd]);
    assert_eq!(
        String::from_utf16(&text).unwrap(),
        "a\u{fffd}b\u{fffd}🚀\u{fffd}"
    );
}

#[test]
fn utf16_becomes_utf8_once_at_the_boundary() {
    let text = "\u{c6}rlig \u{d8}stre \u{c5}lesund \u{1f680} \u{202e}fdp.exe";
    let units: Vec<u16> = text.encode_utf16().collect();
    assert_eq!(utf::utf8(&units, true).as_deref(), Some(text));
    let lone = [0x61, 0xD800, 0x62];
    assert_eq!(
        utf::utf8(&lone, true),
        None,
        "strict rejects a lone surrogate"
    );
    assert_eq!(
        utf::utf8(&lone, false).as_deref(),
        Some("a\u{fffd}b"),
        "lossy replaces it"
    );
    assert_eq!(utf::utf8(&[], true).as_deref(), Some(""));
}
