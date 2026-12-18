use companion::{graph, graph_headers};

fn headers(path: &str, is_post: bool, language: Option<&str>) -> String {
    let mut units = Vec::new();
    graph_headers::append(&mut units, path, is_post, language);
    String::from_utf16(&units).unwrap()
}

#[test]
fn graph_headers_identify_the_product_once_and_localize_only_search_posts() {
    let product = format!("SdkVersion: companions/{}\r\n", env!("CARGO_PKG_VERSION"));
    let search = format!("{product}Accept-Language: nb\r\n");
    // A retry builds fresh headers, rather than appending another identifier.
    for _ in 0..2 {
        assert_eq!(headers(graph::SEARCH_PATH, true, Some("nb-NO")), search);
    }
    for (path, is_post) in [
        (graph::SEARCH_PATH, false),
        (graph::ME_PATH, false),
        ("/v1.0/$batch", true),
        ("/v1.0/search/query/other", true),
        ("/v1.0/search/query?private=query", true),
    ] {
        assert_eq!(headers(path, is_post, Some("nb-NO")), product);
    }
    for language in [None, Some("en-AU"), Some("nb\r\nPrivate: value")] {
        assert_eq!(headers(graph::SEARCH_PATH, true, language), product);
    }
}

#[test]
fn supported_language_fallbacks_do_not_guess_a_regional_preference() {
    for (input, expected) in [
        ("nb-NO", "nb"),
        ("NN-no", "nn"),
        ("en-US", "en-US"),
        ("fr-CA", "fr-CA"),
        ("fr-BE", "fr"),
        ("az-Latn-AZ", "az-Latn"),
        ("sr-Cyrl-BA", "sr-Cyrl-BA"),
        ("ca-ES-valencia", "ca-ES-valencia"),
        ("zh-Hans-CN", "zh-Hans"),
        ("zh-CN", "zh-Hans"),
        ("zh-SG", "zh-Hans"),
        ("zh-TW", "zh-Hant"),
        ("zh-HK", "zh-Hant"),
        ("zh-MO", "zh-Hant"),
    ] {
        assert_eq!(
            graph_headers::search_language(input),
            Some(expected),
            "{input}"
        );
    }
    for input in [
        "",
        "en",
        "en-AU",
        "pt",
        "sr",
        "zh",
        "zz-ZZ",
        "ar-EG",
        "nb_NO",
        " nb-NO",
        "nb-NO ",
        "nb--NO",
        "nb-NO-",
        "nb\nNO",
        "nb\0NO",
        "nb-NO,fr-FR",
        "nb;q=1",
        "fr-éé",
        "nb-x-private",
        "en-US-u-ca-gregory",
        "x-private",
    ] {
        assert_eq!(graph_headers::search_language(input), None, "{input:?}");
    }
    assert_eq!(graph_headers::search_language(&"nb-NO".repeat(30)), None);
}

#[test]
fn windows_language_input_uses_only_the_first_display_preference() {
    let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    for (input, expected) in [
        ("nb-NO\0en-US\0\0", Some("nb")),
        ("en-AU\0en-US\0\0", None),
        ("nb-x-private\0en-US\0\0", None),
        ("nb-NO\0", None),
        ("\0\0", None),
        ("", None),
    ] {
        assert_eq!(graph_headers::preferred_language(&units(input)), expected);
    }
    assert_eq!(graph_headers::preferred_language(&[0xd800, 0, 0]), None);
    assert_eq!(
        graph_headers::preferred_language(&units(&format!("{}\0\0", "n".repeat(86)))),
        None
    );
}
