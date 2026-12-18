use companion::text::{concat, join, neutralize, push_decimal};
use companion::url::OfficeApp;

#[test]
fn formats_unsigned_values_and_zero_padding() {
    let mut output = String::new();
    push_decimal(&mut output, 0, 2);
    output.push('-');
    push_decimal(&mut output, usize::MAX, 1);
    assert_eq!(output, format!("00-{}", usize::MAX));
}

#[test]
fn bidi_and_zero_width_characters_are_shown_not_obeyed() {
    // A right-to-left override would make this read "invoiceexe.pdf".
    assert_eq!(
        neutralize("invoice\u{202e}fdp.exe"),
        "invoice\u{fffd}fdp.exe"
    );
    for hidden in [
        '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}',
        '\u{2068}', '\u{2069}', '\u{200e}', '\u{200f}', '\u{061c}', '\u{200b}', '\u{200c}',
        '\u{200d}', '\u{feff}', '\u{7}', '\u{9b}',
    ] {
        assert_eq!(
            neutralize(&format!("Ad{hidden}min")),
            "Ad\u{fffd}min",
            "{hidden:?}"
        );
    }
    assert_eq!(neutralize("line\r\nbreak\ttab"), "line  break tab");
    // Ordinary text, right-to-left scripts and emoji are unchanged.
    assert_eq!(neutralize("Åse Øvrebø שלום 🚀"), "Åse Øvrebø שלום 🚀");
}

#[test]
fn the_open_decision_uses_the_real_extension_not_the_displayed_one() {
    // Displayed, the override makes the name end in ".docx"; the data ends
    // in ".exe", so no Office app is chosen.
    assert_eq!(OfficeApp::from_name("invoice\u{202e}xcod.exe"), None);
    assert_eq!(
        OfficeApp::from_name("report\u{200b}.docx"),
        Some(OfficeApp::Word)
    );
    assert_eq!(OfficeApp::from_name("report.docx\u{200b}"), None);
}

#[test]
fn join_and_concat_match_the_library() {
    let parts = ["Garden club", "Avery Fernsby modified this"];
    assert_eq!(join(&parts, " \u{b7} "), parts.join(" \u{b7} "));
    let owned = vec![String::from("a"), String::new(), String::from("c")];
    assert_eq!(join(&owned, ", "), owned.join(", "));
    assert_eq!(join::<&str>(&[], ", "), "");
    assert_eq!(join(&["only"], ", "), "only");
    assert_eq!(
        concat(&["Open ", "Plan", " in the browser"]),
        "Open Plan in the browser"
    );
}
