use companion::photos::{
    self, MAX_PHOTO_BYTES, MAX_PHOTOS, Photo, decode, encode, mark_used, object_id, photo_path,
    prune, record, wanted,
};

const ID: &str = "0b1c2d3e-4f50-4a6b-8c7d-9e0f1a2b3c4d";
const OTHER: &str = "11111111-2222-4333-8444-555555555555";
const DAY: i64 = 24 * 60 * 60;
// 2026-11-08T10:00:00Z.
const NOW: i64 = 1_794_132_000;

#[test]
fn verified_photo_keys_are_tenant_bound_fresh_and_replaceable() {
    let mut keys = companion::photo_keys::PhotoKeys::new(OTHER).unwrap();
    assert!(keys.record("Person@example.test", ID, NOW));
    let encoded = keys.encode();
    let mut decoded = companion::photo_keys::PhotoKeys::decode(&encoded).unwrap();
    assert_eq!(
        decoded.find(OTHER, "person@example.test", NOW + DAY, 2 * DAY),
        Some(ID)
    );
    assert_eq!(decoded.find(ID, "person@example.test", NOW, DAY), None);
    assert_eq!(
        decoded.find(OTHER, "person@example.test", NOW - 1, DAY),
        None
    );
    assert_eq!(
        decoded.find(OTHER, "person@example.test", NOW + DAY, DAY),
        None
    );
    assert!(decoded.record("person@example.test", OTHER, NOW + 1));
    assert_eq!(
        decoded.find(OTHER, "PERSON@example.test", NOW + 1, DAY),
        Some(OTHER)
    );
    assert!(!decoded.record("bad@example.test", "invalid-id", NOW));
    assert!(!decoded.record("bad%40example.test", ID, NOW));
    assert!(companion::photo_keys::PhotoKeys::decode(&encoded[..encoded.len() - 1]).is_none());
}

#[test]
fn verified_photo_keys_are_bounded_and_pruned() {
    let mut keys = companion::photo_keys::PhotoKeys::new(OTHER).unwrap();
    for index in 0..=MAX_PHOTOS {
        assert!(keys.record(
            &format!("person{index}@example.test"),
            ID,
            NOW + i64::try_from(index).unwrap()
        ));
    }
    assert_eq!(
        keys.find(OTHER, "person0@example.test", NOW + 200, DAY),
        None
    );
    assert_eq!(
        keys.find(OTHER, "person200@example.test", NOW + 200, DAY),
        Some(ID)
    );
    keys.prune(NOW + 200 + DAY, DAY);
    assert_eq!(
        keys.find(OTHER, "person200@example.test", NOW + 200 + DAY, DAY),
        None
    );
}

#[test]
fn fresh_photo_matches_id_case_and_rejects_ambiguous_cache_entries() {
    let mut store = Vec::new();
    record(&mut store, ID, Some(vec![1]), NOW);
    assert!(photos::fresh(&store, &ID.to_ascii_uppercase(), NOW, DAY).is_some());
    assert!(photos::fresh(&store, ID, NOW + DAY, DAY).is_none());
    record(&mut store, &ID.to_ascii_uppercase(), Some(vec![2]), NOW);
    assert!(photos::fresh(&store, ID, NOW, DAY).is_none());
}

#[test]
fn only_a_canonical_guid_reaches_a_photo_path() {
    assert_eq!(
        photo_path(ID).as_deref(),
        Some("/v1.0/users/0b1c2d3e-4f50-4a6b-8c7d-9e0f1a2b3c4d/photos/48x48/$value")
    );
    for hostile in [
        "",
        "me",
        "../me/photo",
        "0b1c2d3e-4f50-4a6b-8c7d-9e0f1a2b3c4d/../../me",
        "0b1c2d3e-4f50-4a6b-8c7d-9e0f1a2b3c4dx",
        "0b1c2d3e_4f50-4a6b-8c7d-9e0f1a2b3c4d",
        "0b1c2d3e-4f50-4a6b-8c7d-9e0f1a2b3c4g",
        "someone@example.com",
        "0b1c2d3e-4f50-4a6b-8c7d-9e0f1a2b3c4\u{0}",
        "0b1c2d3e-4f50-4a6b-8c7d-9e0f1a2b3c\u{e9}",
    ] {
        assert!(!object_id(hostile), "{hostile:?}");
        assert_eq!(photo_path(hostile), None, "{hostile:?}");
    }
}

#[test]
fn photos_and_404s_use_a_rolling_freshness_interval() {
    let mut store = Vec::new();
    let ttl = 2 * DAY;
    assert!(wanted(&store, ID, NOW, ttl), "never asked");
    record(&mut store, ID, None, NOW);
    assert!(!wanted(&store, ID, NOW + 14 * 60 * 60, ttl), "midnight");
    assert!(!wanted(&store, ID, NOW + ttl - 1, ttl));
    assert!(wanted(&store, ID, NOW + ttl, ttl));
    record(&mut store, OTHER, Some(vec![1, 2, 3]), NOW);
    assert!(!wanted(&store, OTHER, NOW + DAY, ttl));
    assert!(wanted(&store, OTHER, NOW + 2 * DAY, ttl));
    assert!(wanted(&store, OTHER, NOW - 1, ttl), "clock moved back");
    assert!(!wanted(&store, "not-a-guid", NOW, ttl), "non-GUID");
}

#[test]
fn self_photo_cache_requires_the_same_tenant_and_account() {
    let entry = photos::SelfPhoto {
        tenant: OTHER.into(),
        photo: Photo {
            id: ID.into(),
            fetched: NOW,
            used: NOW,
            bytes: None,
        },
    };
    let encoded = photos::encode_self_photo(&entry);
    let decoded = photos::decode_self_photo(&encoded).unwrap();
    assert_eq!(decoded, entry);
    assert!(photos::fresh_self_photo(&decoded, OTHER, ID, NOW + DAY, 2 * DAY).is_some());
    assert!(photos::fresh_self_photo(&decoded, ID, ID, NOW + DAY, 2 * DAY).is_none());
    assert!(photos::fresh_self_photo(&decoded, OTHER, OTHER, NOW + DAY, 2 * DAY).is_none());
    assert!(photos::fresh_self_photo(&decoded, OTHER, ID, NOW + 2 * DAY, 2 * DAY).is_none());
    assert!(photos::decode_self_photo(&encoded[..encoded.len() - 1]).is_none());
}

#[test]
fn signed_in_photo_encoding_preserves_the_existing_cache_format() {
    for bytes in [None, Some(vec![0x5a; MAX_PHOTO_BYTES])] {
        let entry = photos::SelfPhoto {
            tenant: OTHER.into(),
            photo: Photo {
                id: ID.into(),
                fetched: NOW,
                used: NOW,
                bytes,
            },
        };
        let mut previous = u16::try_from(entry.tenant.len())
            .unwrap()
            .to_le_bytes()
            .to_vec();
        previous.extend_from_slice(entry.tenant.as_bytes());
        previous.extend_from_slice(&encode(core::slice::from_ref(&entry.photo)));
        let encoded = photos::encode_self_photo(&entry);
        assert_eq!(encoded, previous);
        assert_eq!(photos::decode_self_photo(&encoded).as_ref(), Some(&entry));
    }
}

#[test]
fn entries_are_kept_for_the_freshness_interval_and_while_used() {
    let mut store = Vec::new();
    let ttl = 2 * DAY;
    record(&mut store, ID, Some(vec![9; 10]), NOW);
    record(&mut store, OTHER, None, NOW);
    mark_used(&mut store, ID, NOW + DAY - 10);
    prune(&mut store, NOW + DAY, ttl);
    assert_eq!(store.len(), 2);
    prune(&mut store, NOW + ttl, ttl);
    assert_eq!(store.len(), 1, "unused beyond freshness: deleted");
    assert_eq!(store[0].id, ID);
    prune(&mut store, NOW + DAY - 10 + ttl, ttl);
    assert!(store.is_empty());
    // A use stamp from the future (the clock moved back) is not trusted.
    record(&mut store, ID, None, NOW + DAY);
    prune(&mut store, NOW, ttl);
    assert!(store.is_empty());
}

#[test]
fn oversized_or_empty_photos_are_stored_as_no_photo_and_the_cap_holds() {
    let mut store = Vec::new();
    record(&mut store, ID, Some(vec![0; MAX_PHOTO_BYTES + 1]), NOW);
    record(&mut store, OTHER, Some(Vec::new()), NOW);
    assert!(store.iter().all(|photo| photo.bytes.is_none()));
    let mut full = Vec::new();
    for index in 0..=MAX_PHOTOS {
        let id = format!("00000000-0000-4000-8000-{index:012}");
        record(&mut full, &id, None, NOW + i64::try_from(index).unwrap());
    }
    assert_eq!(full.len(), MAX_PHOTOS);
    assert!(
        !full.iter().any(|photo| photo.id.ends_with("-000000000000")),
        "the least recently shown entry made room"
    );
}

#[test]
fn the_store_round_trips_and_fails_closed() {
    let mut store = Vec::new();
    record(&mut store, ID, Some(vec![0xff, 0xd8, 0xff]), NOW);
    record(&mut store, OTHER, None, NOW + 5);
    let bytes = encode(&store);
    assert_eq!(decode(&bytes).unwrap(), store);
    assert_eq!(decode(&[]), None);
    assert_eq!(decode(&bytes[..bytes.len() - 1]), None, "truncated");
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert_eq!(decode(&trailing), None, "trailing bytes");
    let mut version = bytes.clone();
    version[0] = 9;
    assert_eq!(decode(&version), None);
    let duplicate = encode(&[store[0].clone(), store[0].clone()]);
    assert_eq!(decode(&duplicate), None, "repeated ID");
    let hostile = Photo {
        id: String::from("../me"),
        fetched: NOW,
        used: NOW,
        bytes: None,
    };
    assert_eq!(decode(&encode(&[hostile])), None, "non-GUID ID");
    let _ = photos::MAX_PHOTOS;
}
