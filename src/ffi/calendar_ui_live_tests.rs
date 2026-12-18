use super::*;
use alloc::vec;
use companion::calendar::{Attendee, Availability, Date, DateTime, Response};

fn event(addresses: &[&str]) -> Event {
    let at = DateTime {
        date: Date::new(2026, 1, 1).unwrap(),
        hour: 10,
        minute: 0,
        second: 0,
    };
    Event {
        id: String::new(),
        uid: String::new(),
        start: at,
        end: at,
        utc_start: at,
        utc_end: at,
        all_day: false,
        cancelled: false,
        self_response: None,
        subject: String::new(),
        location: None,
        categories: Vec::new(),
        availability: Availability::Busy,
        response: Response::None,
        join: None,
        outlook: None,
        attendees: addresses
            .iter()
            .map(|address| Attendee {
                id: String::new(),
                name: String::from("Synthetic"),
                address: String::from(*address),
                response: Response::None,
            })
            .collect(),
        more_attendees: 0,
        organizer: None,
        organizer_address: String::new(),
        recurring: false,
    }
}

fn person(id: &str, email: &str) -> companion::people::Person {
    companion::people::Person {
        id: String::from(id),
        email: String::from(email),
        ..Default::default()
    }
}

#[test]
fn participant_photo_requests_cover_cache_misses_and_reuse_fresh_photos() {
    let first = alloc::format!("00000000-0000-4000-8000-{:012}", 1);
    let mut photos = ParticipantPhotos {
        resolved: vec![(String::from("one@example.test"), first.clone(), 100)],
        ..Default::default()
    };
    companion::photos::record(&mut photos.photos, &first, Some(vec![1]), 100);
    let event = event(&[
        "ONE@example.test",
        "shared@example.test",
        "new@example.test",
    ]);

    assert_eq!(
        photos.missing(&event, 100, 50),
        [
            String::from("shared@example.test"),
            String::from("new@example.test"),
        ]
    );
    assert!(photos.missing(&event, 101, 50).is_empty());
    assert_eq!(photos.missing(&event, 151, 50).len(), 3);
}

#[test]
fn participant_with_unverified_guid_people_id_still_needs_resolution() {
    let id = alloc::format!("00000000-0000-4000-8000-{:012}", 1);
    let people = companion::people::encode_people(&[person(&id, "one@example.test")]);
    let mut cached = Vec::new();
    companion::photos::record(&mut cached, &id, Some(vec![1]), 100);
    let mut photos = ParticipantPhotos::read("", |file| match file {
        StoreFile::People => Ok(Some(people.clone())),
        StoreFile::Photos => Ok(Some(companion::photos::encode(&cached))),
        _ => Ok(None),
    })
    .unwrap();
    assert_eq!(
        photos.missing(&event(&["one@example.test"]), 100, 50),
        [String::from("one@example.test")]
    );
}

#[test]
fn participant_with_non_directory_people_id_still_needs_resolution() {
    let people =
        companion::people::encode_people(&[person("people-resource-id", "one@example.test")]);
    let mut photos = ParticipantPhotos::read("", |file| match file {
        StoreFile::People => Ok(Some(people.clone())),
        _ => Ok(None),
    })
    .unwrap();
    assert_eq!(
        photos.missing(&event(&["one@example.test"]), 100, 50),
        [String::from("one@example.test")]
    );
}

#[test]
fn expired_in_memory_identity_requires_resolution_even_with_a_fresh_photo() {
    let id = alloc::format!("00000000-0000-4000-8000-{:012}", 1);
    let mut photos = ParticipantPhotos {
        resolved: vec![(String::from("one@example.test"), id.clone(), 100)],
        ..Default::default()
    };
    companion::photos::record(&mut photos.photos, &id, Some(vec![1]), 140);
    assert_eq!(
        photos.missing(&event(&["one@example.test"]), 151, 50),
        [String::from("one@example.test")]
    );
}

#[test]
fn unsupported_address_does_not_block_other_participant_requests() {
    let mut photos = ParticipantPhotos::default();
    assert_eq!(
        photos.missing(
            &event(&["bad%name@example.test", "ok@example.test"]),
            100,
            50
        ),
        [String::from("ok@example.test")]
    );
}

#[test]
fn participant_photo_merge_stays_bounded() {
    let mut photos = ParticipantPhotos::default();
    for index in 0..=companion::photos::MAX_PHOTOS {
        let id = alloc::format!("00000000-0000-4000-8000-{index:012}");
        let address = alloc::format!("person{index}@example.test");
        photos.merge(
            vec![(
                address,
                companion::photos::Photo {
                    id,
                    bytes: None,
                    fetched: 100,
                    used: i64::try_from(index).unwrap(),
                },
            )],
            100,
        );
    }
    assert_eq!(photos.photos.len(), companion::photos::MAX_PHOTOS);
    assert!(!photos.photos.iter().any(|photo| photo.used == 0));
}

#[test]
fn participant_worker_start_and_generation_are_tracked() {
    let candidate = String::from("one@example.test");
    let mut photos = ParticipantPhotos {
        pending: true,
        generation: 4,
        in_flight: vec![candidate.clone()],
        ..Default::default()
    };
    assert!(photos.worker_started(true));
    assert!(photos.accepts_job(4, core::slice::from_ref(&candidate)));
    assert!(!photos.accepts_job(5, core::slice::from_ref(&candidate)));
    assert!(!photos.accepts_job(4, &[]));
    assert!(!photos.worker_started(false));
    assert!(!photos.pending);
    assert!(photos.in_flight.is_empty());
}

#[test]
fn retrying_failed_participant_request_releases_its_suppression_marker() {
    let address = String::from("one@example.test");
    let candidate = address.clone();
    let mut photos = ParticipantPhotos {
        requested: vec![(address.clone(), 100)],
        ..Default::default()
    };
    photos.forget_requests(core::slice::from_ref(&candidate));
    assert_eq!(
        photos.missing(&event(&["one@example.test"]), 101, 50),
        [candidate]
    );
}

#[test]
fn participant_retry_waits_for_deadline_and_preserves_other_candidates() {
    let failed = String::from("failed@example.test");
    let mut photos = ParticipantPhotos::default();
    let first = event(&["failed@example.test"]);
    assert_eq!(
        photos.missing(&first, 100, 50),
        core::slice::from_ref(&failed)
    );
    photos.defer_requests(core::slice::from_ref(&failed));
    assert_eq!(
        photos.missing(
            &event(&["FAILED@example.test", "other@example.test"]),
            200,
            50
        ),
        [String::from("other@example.test")]
    );
    photos.retry_due();
    assert_eq!(photos.missing(&first, 201, 50), [failed]);
}

#[test]
fn refreshed_photo_or_missing_photo_invalidates_decoded_image() {
    let id = alloc::format!("00000000-0000-4000-8000-{:012}", 1);
    let address = String::from("one@example.test");
    let mut photos = ParticipantPhotos {
        decoded: vec![(address.clone(), None)],
        ..Default::default()
    };
    photos.merge(
        vec![(
            address,
            companion::photos::Photo {
                id,
                bytes: None,
                fetched: 100,
                used: 100,
            },
        )],
        100,
    );
    assert!(photos.decoded.is_empty());
}

#[test]
fn preparing_another_meeting_releases_unrelated_decoded_slots() {
    let mut photos = ParticipantPhotos {
        decoded: vec![(String::from("old@example.test"), None)],
        ..Default::default()
    };
    photos.prepare(&event(&["new@example.test"]), 100, 50);
    assert!(photos.decoded.is_empty());
}

#[test]
fn reopening_reuses_only_unchanged_owned_photo_decodes() {
    let id = alloc::format!("00000000-0000-4000-8000-{:012}", 1);
    let other = alloc::format!("00000000-0000-4000-8000-{:012}", 2);
    let tenant = alloc::format!("00000000-0000-4000-8000-{:012}", 3);
    let address = "one@example.test";
    let photo = companion::photos::Photo {
        id: id.clone(),
        bytes: Some(vec![1, 2]),
        fetched: 100,
        used: 100,
    };
    let prior = || ParticipantPhotos {
        tenant: tenant.clone(),
        resolved: vec![(String::from(address), id.clone(), 100)],
        photos: vec![photo.clone()],
        decoded: vec![(
            String::from(address),
            Some(crate::com::Image {
                width: 1,
                height: 1,
                pixels: vec![1, 2, 3, 4],
            }),
        )],
        ..Default::default()
    };
    let mut same = ParticipantPhotos {
        tenant: tenant.clone(),
        photos: vec![photo.clone()],
        ..Default::default()
    };
    same.reuse_decoded(prior(), 100, 50);
    assert!(same.get(address).is_some());

    let mut changed = ParticipantPhotos {
        tenant: tenant.clone(),
        photos: vec![companion::photos::Photo {
            bytes: Some(vec![3]),
            ..photo.clone()
        }],
        ..Default::default()
    };
    changed.reuse_decoded(prior(), 100, 50);
    assert!(changed.get(address).is_none());

    let mut keys = companion::photo_keys::PhotoKeys::new(&tenant).unwrap();
    assert!(keys.record(address, &other, 100));
    let mut reassigned = ParticipantPhotos {
        tenant: tenant.clone(),
        keys: Some(keys),
        photos: vec![photo.clone()],
        ..Default::default()
    };
    reassigned.reuse_decoded(prior(), 100, 50);
    assert!(reassigned.get(address).is_none());
}
