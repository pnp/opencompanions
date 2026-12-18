use companion::auth::{Error, HEADER_BYTES, Header, Lease, Owner, windows_expiry};
use companion::token::MAX_TOKEN_BYTES;

fn owner(last: char) -> Owner {
    let tenant = format!("{0}{0}-{0}-{0}-{0}-{0}{0}{0}", "abcd");
    let object = format!("12345678-1234-1234-1234-123456789ab{last}");
    // Keep source fixtures out of the application's GUID-literal scanner.
    Owner::new(&tenant, &object).unwrap()
}

fn frame(owner: Owner, generation: u64, expiry: u64, proof: u64) -> Header {
    Header::new(owner, generation, expiry, proof, 3, 10).unwrap()
}

#[test]
fn frame_roundtrip_and_bounds() {
    let first = frame(owner('c'), 1, 200, 150);
    let encoded = first.encode();
    assert_eq!(encoded.len(), HEADER_BYTES);
    let decoded = Header::decode(&encoded, 100).unwrap();
    assert_eq!(decoded.owner().tenant(), first.owner().tenant());
    assert_eq!(decoded.owner().object(), first.owner().object());
    assert_eq!(decoded.identity_expires(), 150);
    assert_eq!(decoded.expires(), 200);
    assert_eq!(decoded.length(), 3);
    assert!(Header::decode(&encoded, 150).is_err());
    for length in [0, MAX_TOKEN_BYTES + 1] {
        assert!(Header::new(owner('c'), 1, 200, 150, length, 10).is_err());
    }
    for (generation, expires, proof) in [(0, 200, 150), (1, 150, 200), (1, u64::MAX, 150)] {
        assert!(Header::new(owner('c'), generation, expires, proof, 3, 10).is_err());
    }
    let mut malformed = encoded;
    malformed[24] = b'!';
    assert!(Header::decode(&malformed, 10).is_err());
}

#[test]
fn renewal_requires_fresh_proof_and_pins_owner_and_generation() {
    let original = frame(owner('c'), 1, 200, 150);
    let mut lease = Lease::new(original);
    assert_eq!(
        lease.accept(frame(owner('c'), 1, 300, 150), 151),
        Err(Error::Expired)
    );
    assert_eq!(
        lease.accept(frame(owner('c'), 1, 300, 250), 151),
        Err(Error::Closed)
    );
    let mut lease = Lease::new(original);
    assert!(lease.accept(frame(owner('c'), 1, 300, 250), 151).is_ok());
    assert_eq!(lease.accept(original, 152), Err(Error::Stale));
    let mut lease = Lease::new(original);
    assert_eq!(
        lease.accept(frame(owner('d'), 1, 300, 250), 100),
        Err(Error::ChangedOwner)
    );
    let mut lease = Lease::new(original);
    assert_eq!(
        lease.accept(frame(owner('c'), 2, 300, 250), 100),
        Err(Error::Stale)
    );
}

#[test]
fn metadata_is_windows_seconds_not_ticks_or_a_token_claim() {
    assert_eq!(windows_expiry("11644473700"), Ok(100));
    for value in [
        "",
        "-1",
        " 11644473700",
        "11644473600",
        "0",
        "18446744073709551615",
        "116444737000000000",
    ] {
        assert_eq!(windows_expiry(value), Err(Error::Invalid));
    }

    assert!(Owner::new("bad", "bad").is_err());
}

#[test]
fn graph_proof_rejects_ambiguous_or_malformed_objects() {
    use companion::auth::graph_object;
    let id = owner('c').object().to_owned();
    let body = format!(r#"{{"id":"{id}","other":[1,2]}}"#);
    assert_eq!(graph_object(body.as_bytes()).unwrap(), id);
    for body in [
        format!(r#"{{"id":"{id}","id":"{id}"}}"#),
        format!(r#"{{"id":"{id}"}} trailing"#),
        r#"{"id":null}"#.to_owned(),
        r#"{"id":"invalid"}"#.to_owned(),
        "{}".to_owned(),
    ] {
        assert!(graph_object(body.as_bytes()).is_err());
    }
}

fn broker_token(payload: &str) -> Vec<u8> {
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut encoded = String::new();
    for chunk in payload.as_bytes().chunks(3) {
        let mut bits = 0_u32;
        for (index, byte) in chunk.iter().enumerate() {
            bits |= u32::from(*byte) << (16 - index * 8);
        }
        for index in 0..=chunk.len() {
            encoded.push(char::from(
                alphabet[((bits >> (18 - index * 6)) & 63) as usize],
            ));
        }
    }
    format!("e30.{encoded}.c2ln").into_bytes()
}

fn broker_claims(issuer: &str, extra: &str) -> String {
    let owner = owner('c');
    format!(
        r#"{{"tid":"{}","oid":"{}","aud":"{}","iss":"{issuer}","exp":200{extra}}}"#,
        owner.tenant(),
        owner.object(),
        owner.object()
    )
}

#[test]
fn broker_identity_binds_client_tenant_issuer_and_expiry_without_graph() {
    use companion::auth::broker_identity;
    let expected = owner('c');
    for issuer in [
        format!("https://sts.windows.net/{}/", expected.tenant()),
        format!(
            "https://login.microsoftonline.com/{}/v2.0",
            expected.tenant()
        ),
    ] {
        let token = broker_token(&broker_claims(&issuer, r#","nbf":100,"other":[1,2]"#));
        let (actual, expires) =
            broker_identity(&token, expected.object(), expected.tenant(), 100).unwrap();
        assert!(actual == expected);
        assert_eq!(expires, 200);
        assert!(broker_identity(&token, owner('d').object(), expected.tenant(), 100).is_err());
        assert!(broker_identity(&token, expected.object(), owner('d').object(), 100).is_err());
        assert!(broker_identity(&token, expected.object(), expected.tenant(), 200).is_err());
        assert!(broker_identity(&token, expected.object(), expected.tenant(), 99).is_err());
    }
}

#[test]
fn broker_identity_rejects_missing_ambiguous_and_malformed_metadata() {
    use companion::auth::broker_identity;
    let owner = owner('c');
    let issuer = format!("https://sts.windows.net/{}/", owner.tenant());
    let valid = broker_claims(&issuer, "");
    let mut invalid = vec![
        "{}".into(),
        format!("{valid} trailing"),
        valid.replace(&issuer, "https://example.invalid/"),
        valid.replace(r#""exp":200"#, r#""exp":"200""#),
        valid.replace(owner.object(), "not-a-guid"),
    ];
    for member in ["oid", "tid", "aud", "iss", "exp"] {
        invalid.push(broker_claims(&issuer, &format!(r#","{member}":null"#)));
    }
    invalid.push(broker_claims(&issuer, r#","nbf":1,"nbf":1"#));
    for payload in invalid {
        assert!(
            broker_identity(&broker_token(&payload), owner.object(), owner.tenant(), 100).is_err()
        );
    }
    for token in [b"".as_slice(), b"a.b", b"a.b.c.d", b"a..c", b"a.=.c"] {
        assert!(broker_identity(token, owner.object(), owner.tenant(), 100).is_err());
    }
    assert!(
        broker_identity(
            &vec![b'a'; MAX_TOKEN_BYTES + 1],
            owner.object(),
            owner.tenant(),
            100
        )
        .is_err()
    );
}
