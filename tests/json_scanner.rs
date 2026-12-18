use companion::json::{self, Error, Kind, Reader, Seen};

/// Reads `{"value":[{"subject": ...}]}` the way the Calendar parser does.
fn subjects(input: &[u8]) -> Result<Vec<String>, Error> {
    let mut reader = Reader::new(input)?;
    let mut found = Vec::new();
    reader.begin_object()?;
    let mut seen = Seen::default();
    while let Some(name) = reader.member()? {
        if name != "value" {
            reader.skip()?;
            continue;
        }
        seen.mark(0)?;
        reader.begin_array()?;
        while reader.item()? {
            reader.begin_object()?;
            while let Some(name) = reader.member()? {
                if name == "subject" {
                    found.push(reader.string()?);
                } else {
                    reader.skip()?;
                }
            }
        }
    }
    reader.finish()?;
    Ok(found)
}

#[test]
fn reads_wanted_values_skips_the_rest_and_decodes_valid_escapes() {
    let input = br#"{"@odata.context":"x","value":[{"id":{"a":[1,-2.5e3,null,true,{}]},"subject":"A \"quoted\" \uD83D\uDE80","ok":true}]}"#;
    assert_eq!(subjects(input).unwrap(), ["A \"quoted\" 🚀"]);
}

#[test]
fn rejects_malformed_truncated_and_ambiguous_documents() {
    for input in [
        &b""[..],
        br#"{"value":["#,
        br#"{"a":1,}"#,
        br"[1,]",
        br"[1 2]",
        br#"{"a" 1}"#,
        br#"{"a":01}"#,
        br#"{"a":1e}"#,
        br#""\u0000""#,
        br#""\q""#,
        // Invalid UTF-8 outside a string value, or in a member name.
        b"[1,\xff]",
        b"\xef\xbb\xbf{}",
        b"{\"a\xff\":1}",
        b"\"unterminated",
        b"true false",
        b"[}",
        b"{]",
    ] {
        assert!(json::validate(input).is_err(), "accepted {input:?}");
    }
    assert_eq!(
        subjects(br#"{"value":[],"value":[]}"#),
        Err(Error::DuplicateKey)
    );
    assert_eq!(subjects(br#"{"value":{}}"#), Err(Error::WrongType));
    // Unread members are skipped even when malformed values are inside.
    assert!(subjects(br#"{"x":[1,],"value":[]}"#).is_err());
}

#[test]
fn enforces_input_string_and_depth_limits() {
    assert_eq!(
        json::validate(&vec![b' '; json::MAX_RESPONSE_BYTES + 1]).unwrap_err(),
        Error::ResponseTooLarge
    );
    // Kept strings (values and member names) are limited; a skipped string
    // allocates nothing and is bounded only by the response size, as Graph
    // event bodies can be far longer than any displayed field.
    let read = |input: &str| json::Reader::new(input.as_bytes()).unwrap().string();
    let too_long = format!("\"{}\"", "x".repeat(json::MAX_STRING_BYTES + 1));
    assert_eq!(read(&too_long).unwrap_err(), Error::StringTooLong);
    let escaped = format!("\"{}\"", "\\n".repeat(json::MAX_STRING_BYTES + 1));
    assert_eq!(read(&escaped).unwrap_err(), Error::StringTooLong);
    let at_limit = format!("\"{}\"", "x".repeat(json::MAX_STRING_BYTES));
    assert_eq!(read(&at_limit).unwrap().len(), json::MAX_STRING_BYTES);
    let long_name = format!("{{{too_long}:0}}");
    assert_eq!(
        json::validate(long_name.as_bytes()).unwrap_err(),
        Error::StringTooLong
    );
    let body = format!(
        "{{\"body\":{},\"subject\":\"kept\"}}",
        "\"".to_string() + &"<p>x</p>".repeat(json::MAX_STRING_BYTES) + "\""
    );
    assert!(json::validate(body.as_bytes()).is_ok());
    let invalid = format!("\"{}\\u0000\"", "x".repeat(json::MAX_STRING_BYTES * 2));
    assert!(
        json::validate(invalid.as_bytes()).is_err(),
        "still validated"
    );
    for (open, close) in [("[", "]"), ("{\"a\":", "}")] {
        let too_deep = format!(
            "{}0{}",
            open.repeat(json::MAX_DEPTH + 1),
            close.repeat(json::MAX_DEPTH + 1)
        );
        assert_eq!(
            json::validate(too_deep.as_bytes()).unwrap_err(),
            Error::TooDeep
        );
        let at_limit = format!(
            "{}0{}",
            open.repeat(json::MAX_DEPTH),
            close.repeat(json::MAX_DEPTH)
        );
        assert!(json::validate(at_limit.as_bytes()).is_ok());
    }
}

#[test]
fn many_skipped_values_need_no_memory_per_value() {
    // The old DOM capped values at 8192; the reader skips any number.
    let many = format!(
        "{{\"x\":[{}0],\"value\":[]}}",
        "{\"y\":[0]},".repeat(50_000)
    );
    assert!(many.len() < json::MAX_RESPONSE_BYTES);
    assert_eq!(subjects(many.as_bytes()).unwrap(), Vec::<String>::new());
}

#[test]
fn rejects_every_truncated_prefix_of_a_nested_document() {
    let input = br#"{"value":[{"subject":"hello \uD83D\uDE80","x":[true,null,-1.25e+3]}]}"#;
    for prefix in 0..input.len() {
        assert!(json::validate(&input[..prefix]).is_err(), "prefix {prefix}");
        assert!(subjects(&input[..prefix]).is_err(), "prefix {prefix}");
    }
    assert!(json::validate(input).is_ok());
}

#[test]
fn kinds_and_string_writer_round_trip() {
    let mut reader = Reader::new(br#" [ "a", 1, true, null, {}, [] ]"#).unwrap();
    reader.begin_array().unwrap();
    let mut kinds = Vec::new();
    while reader.item().unwrap() {
        kinds.push(reader.kind().unwrap());
        reader.skip().unwrap();
    }
    reader.finish().unwrap();
    assert_eq!(
        kinds,
        [
            Kind::String,
            Kind::Number,
            Kind::Bool,
            Kind::Null,
            Kind::Object,
            Kind::Array
        ]
    );
    let text = "quote \" back \\ tab \t bell \u{7} 🚀";
    let mut encoded = String::new();
    json::push_string(&mut encoded, text);
    assert_eq!(
        Reader::new(encoded.as_bytes()).unwrap().string().unwrap(),
        text
    );
}

#[test]
fn raw_values_and_unsigned_integers_are_bounded() {
    let input = br#"{"body": {"a":[1,"x\"y"]} ,"status":204,"big":1000,"neg":-1,"frac":2.5,"exp":1e2,"text":"1"}"#;
    let mut reader = Reader::new(input).unwrap();
    reader.begin_object().unwrap();
    assert_eq!(reader.member().unwrap().as_deref(), Some("body"));
    assert_eq!(reader.raw().unwrap(), br#"{"a":[1,"x\"y"]}"#);
    assert_eq!(reader.member().unwrap().as_deref(), Some("status"));
    assert_eq!(reader.unsigned(599), Ok(204));
    for (name, error) in [
        ("big", Error::WrongType),
        ("neg", Error::WrongType),
        ("frac", Error::WrongType),
        ("exp", Error::WrongType),
        ("text", Error::WrongType),
    ] {
        assert_eq!(reader.member().unwrap().as_deref(), Some(name));
        assert_eq!(reader.unsigned(599), Err(error), "{name}");
        // A rejected number is consumed; a rejected string is not.
        if name == "text" {
            reader.skip().unwrap();
        }
    }
    assert_eq!(reader.member().unwrap(), None);
    reader.finish().unwrap();

    let mut truncated = Reader::new(br#"{"body":{"a":[1,"#).unwrap();
    truncated.begin_object().unwrap();
    truncated.member().unwrap();
    assert!(truncated.raw().is_err());
}

/// Reads one string value.
fn value(input: &[u8]) -> Result<String, Error> {
    let mut reader = Reader::new(input)?;
    let text = reader.string()?;
    reader.finish()?;
    Ok(text)
}

#[test]
fn string_values_replace_invalid_text_with_u_fffd() {
    // Lone surrogates, in either position, never produce invalid UTF-16.
    assert_eq!(value(br#""\uD800""#).unwrap(), "\u{fffd}");
    assert_eq!(value(br#""\uDC00x""#).unwrap(), "\u{fffd}x");
    assert_eq!(value(br#""\uD800\u0041""#).unwrap(), "\u{fffd}A");
    assert_eq!(
        value(br#""\uD800\uD800\uDC00""#).unwrap(),
        "\u{fffd}\u{10000}"
    );
    assert_eq!(value(br#""\uDBFF\uDFFF""#).unwrap(), "\u{10ffff}");
    assert_eq!(value(br#""\uD83D\"x""#).unwrap(), "\u{fffd}\"x");
    // Invalid UTF-8 sequences: overlong, surrogate code point, truncated,
    // stray continuation, and a valid neighbour kept intact.
    assert_eq!(value(b"\"a\xff\"").unwrap(), "a\u{fffd}");
    assert_eq!(value(b"\"\xc0\xaf\"").unwrap(), "\u{fffd}\u{fffd}");
    assert_eq!(
        value(b"\"\xed\xa0\x80\"").unwrap(),
        "\u{fffd}\u{fffd}\u{fffd}"
    );
    assert_eq!(value(b"\"\xe2\x82\"").unwrap(), "\u{fffd}");
    assert_eq!(value(b"\"\x80\xc3\xa5\"").unwrap(), "\u{fffd}\u{e5}");
    // A replaced string is still one value: structure is unaffected.
    assert!(json::validate(b"{\"a\":\"\xff\",\"b\":[1]}").is_ok());
    // NUL stays rejected, escaped or not.
    assert!(value(br#""\u0000""#).is_err());
}
