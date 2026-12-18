use companion::token::{self, AccessToken, Error, MAX_TOKEN_BYTES};

fn base64url(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut output = String::new();
    for chunk in input.chunks(3) {
        let mut bits = 0_u32;
        for (index, byte) in chunk.iter().enumerate() {
            bits |= u32::from(*byte) << (16 - 8 * index);
        }
        for index in 0..=chunk.len() {
            output.push(char::from(
                ALPHABET[(bits >> (18 - 6 * index) & 63) as usize],
            ));
        }
    }
    output
}

/// A synthetic, unsigned JWT; claims are never verified locally.
fn jwt(payload: &str) -> AccessToken {
    let text = format!(
        "eyJhbGciOiJub25lIn0.{}.c2lnbmF0dXJl",
        base64url(payload.as_bytes())
    );
    AccessToken::new(text.into_bytes()).unwrap()
}

#[test]
fn claims_select_the_account_from_the_payload() {
    for payload in [
        r#"{"tid":"synthetic-tenant","oid":"synthetic-object","name":"x"}"#,
        r#"{"oid":"synthetic-object","nested":{"tid":"wrong"},"tid":"synthetic-tenant"}"#,
        r#"{"tid":"synthetic-tenant","oid":"synthetic-object","pad":"🚀"}"#,
    ] {
        let claims = token::claims(&jwt(payload)).unwrap();
        assert_eq!(claims.tenant, "synthetic-tenant");
        assert_eq!(claims.object, "synthetic-object");
    }
}

#[test]
fn name_claims_are_read_for_initials_and_never_select_the_account() {
    let claims = token::claims(&jwt(
        r#"{"tid":"t","given_name":"Åse","family_name":"Østby","name":"Åse Østby","oid":"o"}"#,
    ))
    .unwrap();
    assert_eq!(
        (claims.given.as_str(), claims.family.as_str()),
        ("Åse", "Østby")
    );
    assert_eq!(claims.name, "Åse Østby");
    // Wrongly typed or repeated names are dropped; the account still loads.
    for payload in [
        r#"{"tid":"t","oid":"o","name":7,"given_name":{"a":"b"},"family_name":null}"#,
        r#"{"tid":"t","oid":"o","name":"A B","name":"C D"}"#,
        r#"{"tid":"t","oid":"o"}"#,
    ] {
        let claims = token::claims(&jwt(payload)).unwrap();
        assert_eq!(claims.object, "o", "{payload}");
        assert!(
            claims.given.is_empty() && claims.family.is_empty() && claims.name.is_empty(),
            "{payload}"
        );
    }
}

#[test]
fn malformed_tokens_and_claims_are_rejected() {
    for text in [
        &b""[..],
        b"a b.c.d",
        b"a.b.c\r\nX-Injected: 1",
        b"a.b+/.c",
        b"a.b.c=",
    ] {
        assert_eq!(AccessToken::new(text.to_vec()).err(), Some(Error::Invalid));
    }
    assert!(AccessToken::new(vec![b'a'; MAX_TOKEN_BYTES + 1]).is_err());
    for payload in [
        r#"{"tid":"t"}"#,
        r#"{"tid":"t","oid":"o","oid":"p"}"#,
        r#"{"tid":1,"oid":"o"}"#,
        r#"["tid","oid"]"#,
        "not json",
    ] {
        assert_eq!(token::claims(&jwt(payload)), Err(Error::Invalid));
    }
    for text in ["only.two", "a.b.c.d", "a.@@@@.c", "a.A.c"] {
        let Ok(token) = AccessToken::new(text.as_bytes().to_vec()) else {
            continue;
        };
        assert_eq!(token::claims(&token), Err(Error::Invalid), "{text}");
    }
}

#[test]
fn wipe_clears_secret_buffers() {
    let mut secret = *b"secret";
    token::wipe(&mut secret);
    assert_eq!(secret, [0; 6]);
}

#[test]
fn tester_files_accept_a_current_token_and_surrounding_whitespace() {
    let token = jwt(r#"{"tid":"t","oid":"o","exp":2000}"#);
    let mut file = b" \r\n".to_vec();
    file.extend_from_slice(token.bytes());
    file.extend_from_slice(b"\r\n\t");
    let loaded = token::from_file(file, 1000).unwrap();
    assert_eq!(loaded.bytes(), token.bytes());
    assert_eq!(token::claims(&loaded).unwrap().object, "o");
}

#[test]
fn tester_files_reject_bad_expiry_identity_and_jwt_structure() {
    for payload in [
        r#"{"tid":"t","oid":"o","exp":1000}"#,
        r#"{"tid":"t","oid":"o","exp":999}"#,
        r#"{"tid":"t","oid":"o"}"#,
        r#"{"tid":"t","oid":"o","exp":"2000"}"#,
        r#"{"tid":"t","oid":"o","exp":2000,"exp":3000}"#,
        r#"{"tid":"t","oid":"o","exp":-1}"#,
        r#"{"tid":"t","oid":"o","exp":4294967296}"#,
        r#"{"tid":"t","exp":2000}"#,
    ] {
        assert_eq!(
            token::from_file(jwt(payload).bytes().to_vec(), 1000).err(),
            Some(Error::Invalid)
        );
    }
    let good = jwt(r#"{"tid":"t","oid":"o","exp":2000}"#);
    let text = std::str::from_utf8(good.bytes()).unwrap();
    let parts: Vec<_> = text.split('.').collect();
    for file in [
        Vec::new(),
        b" \r\n".to_vec(),
        b"not a token".to_vec(),
        vec![b'a'; MAX_TOKEN_BYTES + 9],
        format!(".{}.sig", parts[1]).into_bytes(),
        format!("header.{}.", parts[1]).into_bytes(),
        format!("{text}.extra").into_bytes(),
        format!("{text}\r\nInjected: value").into_bytes(),
    ] {
        assert_eq!(token::from_file(file, 1000).err(), Some(Error::Invalid));
    }
}
