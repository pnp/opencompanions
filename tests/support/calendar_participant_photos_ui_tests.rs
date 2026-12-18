fn calendar_photo_store(
    owner: &str,
) -> (
    TestStore,
    companion::people::Person,
    companion::people::Person,
) {
    use companion::people::Person;
    let store = TestStore::new(&format!("calendar-shared-photos-{owner}"));
    let directory = store.wide();
    cache::confirm(&directory, owner, || true).unwrap().unwrap();
    let person = |id: &str, email: &str| Person {
        id: String::from(id),
        name: String::from("Same display name"),
        email: String::from(email),
        ..Person::default()
    };
    let host = person(
        "11111111-2222-3333-4444-555555555555",
        "host@contoso.example",
    );
    let guest = person(
        "22222222-2222-3333-4444-555555555555",
        "guest@contoso.example",
    );
    let ambiguous = person(
        "33333333-2222-3333-4444-555555555555",
        "shared@contoso.example",
    );
    let duplicate = person(
        "44444444-2222-3333-4444-555555555555",
        "shared@contoso.example",
    );
    let now = time::utc_now().unwrap().seconds();
    let tenant = format!("66666666-7777-4888-8999-{:012}", 1);
    let mut keys = companion::photo_keys::PhotoKeys::new(&tenant).unwrap();
    assert!(keys.record(&host.email, &host.id, now));
    assert!(keys.record(&guest.email, &guest.id, now));
    let mut favorites = companion::people::Favorites::default();
    favorites.add(&guest.id).unwrap();
    let photos: Vec<_> = [&host, &guest, &ambiguous]
        .into_iter()
        .map(|person| companion::photos::Photo {
            id: person.id.clone(),
            fetched: now,
            used: now,
            bytes: Some(include_bytes!(r"..\..\fixtures\images\avatar-48.jpg").to_vec()),
        })
        .collect();
    for (file, bytes) in [
        (
            companion::cache::File::People,
            companion::people::encode_people(&[host.clone(), ambiguous, duplicate]),
        ),
        (
            companion::cache::File::Favorites,
            companion::people::encode_saved(&favorites, core::slice::from_ref(&guest)),
        ),
        (
            companion::cache::File::Photos,
            companion::photos::encode(&photos),
        ),
        (companion::cache::File::PhotoKeys, keys.encode()),
    ] {
        assert!(cache::store_owned(&directory, owner, file, &bytes).unwrap());
    }
    (store, host, guest)
}

#[test]
fn shared_rendering_calendar_uses_owned_photos_by_address_in_both_views() {
    use companion::calendar::{Attendee, Response};
    let _lock = ui_lock();
    // SAFETY: Initializes this test thread's COM apartment, balanced below.
    let initialized = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    } >= 0;
    let (store, host, guest) = calendar_photo_store(calendar_ui::CalendarUi::TEST_ACCOUNT);
    let directory = store.wide();
    let owner = calendar_ui::CalendarUi::TEST_ACCOUNT;
    let (window, mut ui) = live_calendar(1100);
    ui.use_photo_store_for_test(directory.clone(), owner);
    let date = time::clock().unwrap().now.date;
    let mut calendar = wall_calendar(&[wall_event("photos", "Synthetic meeting", date, (9, 10))]);
    calendar.events[0].organizer = Some(host.name.clone());
    calendar.events[0].organizer_address = host.email.clone();
    calendar.events[0].attendees = [
        &guest.email,
        "unknown@contoso.example",
        "shared@contoso.example",
    ]
    .into_iter()
    .map(|address| Attendee {
        id: String::from(address),
        name: host.name.clone(),
        address: String::from(address),
        response: Response::Accepted,
    })
    .collect();
    ui.deliver(refreshed(calendar.clone(), live::Note::Stored))
        .unwrap();
    assert!(
        ui.participant_photo_for_test(&host.email).is_none(),
        "decode lazily"
    );
    for view in [calendar_ui::View::Day, calendar_ui::View::Agenda] {
        ui.set_view(view).unwrap();
        let grid = child(window.0, calendar_ui::GRID_ID);
        ui.select_event(
            calendar_ui::EVENT_ID,
            child(grid, calendar_ui::EVENT_ID),
            false,
        )
        .unwrap();
        assert!(ui.participant_photo_for_test(&host.email).is_some());
        assert!(
            ui.participant_photo_for_test("GUEST@contoso.example")
                .is_some()
        );
        assert!(
            ui.participant_photo_for_test("unknown@contoso.example")
                .is_none()
        );
        assert!(
            ui.participant_photo_for_test("shared@contoso.example")
                .is_none()
        );
        for high_contrast in [false, true] {
            let _ = com::take_drawn();
            let _ = paint_module(&ui, window.0, theme(false, high_contrast), (450, 1100));
            let drawn = com::take_drawn();
            assert_eq!(
                drawn
                    .iter()
                    .filter(|text| text.as_str() == "\u{e77b}")
                    .count(),
                3,
                "unknown and ambiguous identities plus the header fallback"
            );
            assert!(drawn.iter().any(|text| text == Response::Accepted.label()));
        }
    }
    ui.deliver(live::Outcome::RefreshFailure(
        companion::graph::Cause::Http(503),
        String::from("another-account"),
        live::Note::AccountChanged,
    ))
    .unwrap();
    assert!(ui.participant_photo_for_test(&host.email).is_none());
    if initialized {
        // SAFETY: Balances the successful COM initialization above.
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    }
}

#[test]
#[cfg(not(feature = "tester-token"))]
fn shared_rendering_calendar_refreshes_participant_cache_on_reopen() {
    let _lock = ui_lock();
    // SAFETY: Initializes this test thread's COM apartment, balanced below.
    let initialized = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    } >= 0;
    let owner = calendar_ui::CalendarUi::TEST_ACCOUNT;
    let (store, host, _) = calendar_photo_store(owner);
    let directory = store.wide();
    let people = companion::people::encode_people(core::slice::from_ref(&host));
    let now = time::utc_now().unwrap().seconds();
    let mut photos = Vec::new();
    companion::photos::record(
        &mut photos,
        &host.id,
        Some(include_bytes!(r"..\..\fixtures\images\avatar-48.jpg").to_vec()),
        now,
    );
    for (file, bytes) in [
        (companion::cache::File::People, companion::people::encode_people(&[])),
        (companion::cache::File::Photos, companion::photos::encode(&[])),
    ] {
        assert!(cache::store_owned(&directory, owner, file, &bytes).unwrap());
    }
    let (window, mut ui) = live_calendar(1100);
    ui.use_photo_store_for_test(directory.clone(), owner);
    let date = time::clock().unwrap().now.date;
    let mut calendar = wall_calendar(&[wall_event("photos", "Synthetic meeting", date, (9, 10))]);
    calendar.events[0].organizer_address = host.email.clone();
    ui.deliver(refreshed(calendar, live::Note::Stored)).unwrap();
    let grid = child(window.0, calendar_ui::GRID_ID);
    ui.select_event(
        calendar_ui::EVENT_ID,
        child(grid, calendar_ui::EVENT_ID),
        false,
    )
    .unwrap();
    assert!(ui.participant_photo_for_test(&host.email).is_none());
    ui.fail_participant_photo_for_test(&host.email);
    assert!(ui.participant_photo_retry_for_test(&host.email));
    for (file, bytes) in [
        (companion::cache::File::People, people),
        (companion::cache::File::Photos, companion::photos::encode(&photos)),
    ] {
        assert!(cache::store_owned(&directory, owner, file, &bytes).unwrap());
    }
    ui.reopen_live().unwrap();
    assert!(ui.participant_photo_for_test(&host.email).is_some());
    assert!(ui.participant_photo_retry_for_test(&host.email));
    ui.make_participant_retry_due_for_test();
    ui.retry_timer().unwrap();
    assert!(!ui.participant_photo_retry_for_test(&host.email));

    assert!(
        cache::store_owned(
            &directory,
            owner,
            companion::cache::File::Photos,
            &companion::photos::encode(&[])
        )
        .unwrap()
    );
    ui.reopen_live().unwrap();
    assert!(ui.participant_photo_for_test(&host.email).is_none());
    cache::confirm(&directory, "another-account", || true)
        .unwrap()
        .unwrap();
    assert!(
        cache::store_owned(
            &directory,
            "another-account",
            companion::cache::File::Photos,
            &companion::photos::encode(&photos)
        )
        .unwrap()
    );
    ui.reopen_live().unwrap();
    assert!(ui.participant_photo_for_test(&host.email).is_none());
    if initialized {
        // SAFETY: Balances the successful COM initialization above.
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    }
}

#[test]
#[cfg(not(feature = "tester-token"))]
fn shared_rendering_calendar_cached_participant_before_refresh_finishes() {
    let _lock = ui_lock();
    let initialized = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    } >= 0;
    let owner = calendar_ui::CalendarUi::TEST_ACCOUNT;
    let (store, host, _) = calendar_photo_store(owner);
    let (window, mut ui) = live_calendar(1100);
    ui.use_photo_store_for_test(store.wide(), owner);
    let date = time::clock().unwrap().now.date;
    let mut calendar = wall_calendar(&[wall_event("photos", "Synthetic meeting", date, (9, 10))]);
    calendar.events[0].organizer = Some(host.name.clone());
    calendar.events[0].organizer_address = host.email.clone();
    ui.deliver(refreshed(calendar, live::Note::Stored)).unwrap();
    ui.simulate_initial_refresh_for_test();
    let grid = child(window.0, calendar_ui::GRID_ID);
    ui.select_event(calendar_ui::EVENT_ID, child(grid, calendar_ui::EVENT_ID), false)
        .unwrap();
    assert!(ui.participant_photo_for_test(&host.email).is_some());
    assert!(!ui.actions_ready_for_test());
    let _ = com::take_drawn();
    let _ = paint_module(&ui, window.0, theme(false, false), (450, 1100));
    assert_eq!(
        com::take_drawn().iter().filter(|text| text.as_str() == "\u{e77b}").count(),
        1,
        "only the header uses the fallback"
    );
    if initialized {
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    }
}

#[test]
#[cfg(not(feature = "tester-token"))]
fn shared_rendering_calendar_photo_keys_require_owned_store_and_current_job() {
    let owner = calendar_ui::CalendarUi::TEST_ACCOUNT;
    let (store, host, _) = calendar_photo_store(owner);
    let directory = store.wide();
    let tenant = format!("66666666-7777-4888-8999-{:012}", 1);
    let other_tenant = format!("66666666-7777-4888-8999-{:012}", 2);
    let resolved = vec![(host.email.clone(), host.id.clone())];
    let now = time::utc_now().unwrap().seconds();
    assert!(cache::photo_keys::merge(&directory, owner, &tenant, &resolved, now, 60, || true).unwrap());
    let bytes = cache::read_owned(&directory, owner, companion::cache::File::PhotoKeys)
        .unwrap()
        .unwrap();
    let keys = companion::photo_keys::PhotoKeys::decode(&bytes).unwrap();
    assert_eq!(keys.find(&tenant, &host.email, now, 60), Some(host.id.as_str()));
    assert_eq!(keys.find(&other_tenant, &host.email, now, 60), None);
    assert!(!cache::photo_keys::merge(&directory, "other-account", &tenant, &resolved, now, 60, || true).unwrap());
    assert!(!cache::photo_keys::merge(&directory, owner, &other_tenant, &resolved, now, 60, || false).unwrap());
    assert_eq!(
        cache::read_owned(&directory, owner, companion::cache::File::PhotoKeys).unwrap(),
        Some(bytes)
    );
    cache::confirm(&directory, "other-account", || true).unwrap().unwrap();
    assert!(
        cache::read_owned(&directory, "other-account", companion::cache::File::PhotoKeys)
            .unwrap()
            .is_none()
    );
}

#[test]
#[cfg(not(feature = "tester-token"))]
fn shared_rendering_calendar_uses_verified_photo_key_after_restart() {
    let _lock = ui_lock();
    let initialized = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    } >= 0;
    let owner = calendar_ui::CalendarUi::TEST_ACCOUNT;
    let (store, host, _) = calendar_photo_store(owner);
    let directory = store.wide();
    let tenant = format!("66666666-7777-4888-8999-{:012}", 1);
    let now = time::utc_now().unwrap().seconds();
    let mut keys = companion::photo_keys::PhotoKeys::new(&tenant).unwrap();
    assert!(keys.record(&host.email, &host.id, now));
    for (file, bytes) in [
        (companion::cache::File::People, companion::people::encode_people(&[])),
        (companion::cache::File::PhotoKeys, keys.encode()),
    ] {
        assert!(cache::store_owned(&directory, owner, file, &bytes).unwrap());
    }
    let (window, mut ui) = live_calendar(1100);
    ui.use_photo_store_for_test(directory, owner);
    let date = time::clock().unwrap().now.date;
    let mut calendar = wall_calendar(&[wall_event("photos", "Synthetic meeting", date, (9, 10))]);
    calendar.events[0].organizer_address = host.email.clone();
    ui.deliver(refreshed(calendar, live::Note::Stored)).unwrap();
    ui.simulate_initial_refresh_for_test();
    let grid = child(window.0, calendar_ui::GRID_ID);
    ui.select_event(calendar_ui::EVENT_ID, child(grid, calendar_ui::EVENT_ID), false)
        .unwrap();
    assert!(ui.participant_photo_for_test(&host.email).is_some());
    assert!(!ui.participant_job_pending_for_test());
    assert!(!ui.actions_ready_for_test());
    if initialized {
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    }
}

#[test]
#[cfg(not(feature = "tester-token"))]
fn shared_rendering_calendar_retries_after_photo_retry_budget_expires() {
    let _lock = ui_lock();
    let (_window, mut ui) = live_calendar(1100);
    for _ in 0..4 {
        ui.fail_participant_photo_for_test("host@contoso.example");
        ui.make_participant_retry_due_for_test();
        ui.retry_timer().unwrap();
    }
    let now = time::utc_now().unwrap().seconds();
    ui.fail_participant_photo_for_test("host@contoso.example");
    assert!(ui.participant_photo_retry_for_test("host@contoso.example"));
    assert!(ui.participant_retry_deadline_for_test().unwrap() >= now + 300);
}

#[test]
#[cfg(not(feature = "tester-token"))]
fn shared_rendering_calendar_switches_jobs_when_selected_attendees_change() {
    let _lock = ui_lock();
    let owner = calendar_ui::CalendarUi::TEST_ACCOUNT;
    let (store, host, guest) = calendar_photo_store(owner);
    let directory = store.wide();
    assert!(
        cache::store_owned(
            &directory,
            owner,
            companion::cache::File::Photos,
            &companion::photos::encode(&[])
        )
        .unwrap()
    );
    let (window, mut ui) = live_calendar(1100);
    ui.use_photo_store_for_test(directory, owner);
    let date = time::clock().unwrap().now.date;
    let mut calendar = wall_calendar(&[wall_event("photos", "Synthetic meeting", date, (9, 10))]);
    calendar.events[0].organizer_address = host.email.clone();
    ui.deliver(refreshed(calendar.clone(), live::Note::Stored))
        .unwrap();
    let grid = child(window.0, calendar_ui::GRID_ID);
    ui.select_event(calendar_ui::EVENT_ID, child(grid, calendar_ui::EVENT_ID), false)
        .unwrap();
    assert_eq!(ui.participant_in_flight_for_test(), [host.email]);
    calendar.events[0].organizer_address = guest.email.clone();
    ui.deliver(refreshed(calendar, live::Note::Stored)).unwrap();
    assert_eq!(ui.participant_in_flight_for_test(), [guest.email]);
}

#[test]
#[cfg(not(feature = "tester-token"))]
fn shared_rendering_calendar_keeps_photo_account_ready_after_delta_failure() {
    let _lock = ui_lock();
    let owner = calendar_ui::CalendarUi::TEST_ACCOUNT;
    let (store, host, _) = calendar_photo_store(owner);
    let directory = store.wide();
    assert!(
        cache::store_owned(
            &directory,
            owner,
            companion::cache::File::Photos,
            &companion::photos::encode(&[])
        )
        .unwrap()
    );
    let (window, mut ui) = live_calendar(1100);
    ui.use_photo_store_for_test(directory, owner);
    let date = time::clock().unwrap().now.date;
    let mut calendar = wall_calendar(&[wall_event("photos", "Synthetic meeting", date, (9, 10))]);
    calendar.events[0].organizer_address = host.email;
    ui.deliver(refreshed(calendar, live::Note::Stored)).unwrap();
    ui.simulate_initial_refresh_for_test();
    ui.deliver(live::Outcome::ParticipantAccountReady(String::from(owner)))
        .unwrap();
    ui.deliver(live::Outcome::RefreshFailure(
        companion::graph::Cause::Http(503),
        String::from(owner),
        live::Note::Stored,
    ))
    .unwrap();
    let grid = child(window.0, calendar_ui::GRID_ID);
    ui.select_event(calendar_ui::EVENT_ID, child(grid, calendar_ui::EVENT_ID), false)
        .unwrap();
    assert!(ui.participant_job_pending_for_test());
}

#[test]
#[cfg(not(feature = "tester-token"))]
fn shared_rendering_calendar_cancels_participant_job_when_store_owner_changes() {
    let _lock = ui_lock();
    let owner = calendar_ui::CalendarUi::TEST_ACCOUNT;
    let (store, host, _) = calendar_photo_store(owner);
    let directory = store.wide();
    assert!(
        cache::store_owned(
            &directory,
            owner,
            companion::cache::File::Photos,
            &companion::photos::encode(&[])
        )
        .unwrap()
    );
    let (window, mut ui) = live_calendar(1100);
    ui.use_photo_store_for_test(directory.clone(), owner);
    let date = time::clock().unwrap().now.date;
    let mut calendar = wall_calendar(&[wall_event("photos", "Synthetic meeting", date, (9, 10))]);
    calendar.events[0].organizer_address = host.email;
    ui.deliver(refreshed(calendar, live::Note::Stored)).unwrap();
    let grid = child(window.0, calendar_ui::GRID_ID);
    ui.select_event(calendar_ui::EVENT_ID, child(grid, calendar_ui::EVENT_ID), false)
        .unwrap();
    assert!(ui.participant_job_pending_for_test());
    let generation = ui.participant_generation_for_test();
    cache::confirm(&directory, "other-account", || true)
        .unwrap()
        .unwrap();
    ui.select_event(calendar_ui::EVENT_ID, child(grid, calendar_ui::EVENT_ID), false)
        .unwrap();
    assert_ne!(ui.participant_generation_for_test(), generation);
    assert!(!ui.participant_job_pending_for_test());
}

#[test]
#[cfg(not(feature = "tester-token"))]
fn shared_rendering_calendar_switches_participant_jobs_with_selection() {
    let _lock = ui_lock();
    let owner = calendar_ui::CalendarUi::TEST_ACCOUNT;
    let (store, host, guest) = calendar_photo_store(owner);
    let directory = store.wide();
    assert!(
        cache::store_owned(
            &directory,
            owner,
            companion::cache::File::Photos,
            &companion::photos::encode(&[])
        )
        .unwrap()
    );
    let (window, mut ui) = live_calendar(1100);
    ui.use_photo_store_for_test(directory, owner);
    let date = time::clock().unwrap().now.date;
    let mut calendar = wall_calendar(&[
        wall_event("first", "First meeting", date, (9, 10)),
        wall_event("second", "Second meeting", date, (11, 12)),
    ]);
    calendar.events[0].organizer_address = host.email.clone();
    calendar.events[1].organizer_address = guest.email.clone();
    ui.deliver(refreshed(calendar, live::Note::Stored)).unwrap();
    let grid = child(window.0, calendar_ui::GRID_ID);
    ui.select_event(calendar_ui::EVENT_ID, child(grid, calendar_ui::EVENT_ID), false)
        .unwrap();
    assert_eq!(ui.participant_in_flight_for_test(), [host.email]);
    ui.select_event(
        calendar_ui::EVENT_ID + 1,
        child(grid, calendar_ui::EVENT_ID + 1),
        false,
    )
    .unwrap();
    assert_eq!(ui.participant_in_flight_for_test(), [guest.email]);
    assert!(ui.close_card().unwrap());
    assert!(!ui.participant_job_pending_for_test());
}

#[test]
#[cfg(not(feature = "tester-token"))]
fn shared_rendering_calendar_waits_for_account_check_after_reopen() {
    let _lock = ui_lock();
    let owner = calendar_ui::CalendarUi::TEST_ACCOUNT;
    let (store, host, _) = calendar_photo_store(owner);
    let directory = store.wide();
    let (window, mut ui) = live_calendar(1100);
    ui.use_photo_store_for_test(directory.clone(), owner);
    let date = time::clock().unwrap().now.date;
    let mut calendar = wall_calendar(&[wall_event("photos", "Synthetic meeting", date, (9, 10))]);
    calendar.events[0].organizer_address = host.email.clone();
    ui.deliver(refreshed(calendar, live::Note::Stored)).unwrap();
    let grid = child(window.0, calendar_ui::GRID_ID);
    ui.select_event(calendar_ui::EVENT_ID, child(grid, calendar_ui::EVENT_ID), false)
        .unwrap();
    assert!(!ui.participant_job_pending_for_test());
    assert!(
        cache::store_owned(
            &directory,
            owner,
            companion::cache::File::Photos,
            &companion::photos::encode(&[])
        )
        .unwrap()
    );
    ui.reopen_live().unwrap();
    assert!(!ui.participant_job_pending_for_test());
    ui.simulate_initial_refresh_for_test();
    ui.deliver(live::Outcome::ParticipantAccountReady(String::from(owner)))
        .unwrap();
    assert!(ui.participant_job_pending_for_test());
}

#[test]
#[cfg(not(feature = "tester-token"))]
fn shared_rendering_calendar_starts_participant_photos_after_account_check() {
    let _lock = ui_lock();
    let owner = calendar_ui::CalendarUi::TEST_ACCOUNT;
    let (store, host, _) = calendar_photo_store(owner);
    let directory = store.wide();
    assert!(
        cache::store_owned(
            &directory,
            owner,
            companion::cache::File::Photos,
            &companion::photos::encode(&[])
        )
        .unwrap()
    );
    let (window, mut ui) = live_calendar(1100);
    ui.use_photo_store_for_test(directory.clone(), owner);
    let date = time::clock().unwrap().now.date;
    let mut calendar = wall_calendar(&[wall_event("photos", "Synthetic meeting", date, (9, 10))]);
    calendar.events[0].organizer_address = host.email.clone();
    ui.deliver(refreshed(calendar, live::Note::Stored)).unwrap();
    ui.simulate_initial_refresh_for_test();
    let grid = child(window.0, calendar_ui::GRID_ID);
    ui.select_event(calendar_ui::EVENT_ID, child(grid, calendar_ui::EVENT_ID), false)
        .unwrap();
    assert!(!ui.participant_job_pending_for_test());
    ui.receive_for_test(1, live::Outcome::ParticipantAccountReady(String::from(owner)));
    assert!(!ui.participant_job_pending_for_test());
    ui.deliver(live::Outcome::ParticipantAccountReady(String::from("other-account")))
        .unwrap();
    assert!(!ui.participant_job_pending_for_test());
    ui.deliver(live::Outcome::ParticipantAccountReady(String::from(owner)))
        .unwrap();
    assert!(ui.participant_job_pending_for_test());
    assert!(!ui.actions_ready_for_test());
}

#[test]
#[cfg(not(feature = "tester-token"))]
fn shared_rendering_calendar_rejects_participant_work_for_another_store_owner() {
    let _lock = ui_lock();
    let owner = calendar_ui::CalendarUi::TEST_ACCOUNT;
    let (store, host, _) = calendar_photo_store("other-account");
    let (window, mut ui) = live_calendar(1100);
    ui.use_photo_store_for_test(store.wide(), owner);
    let date = time::clock().unwrap().now.date;
    let mut calendar = wall_calendar(&[wall_event("photos", "Synthetic meeting", date, (9, 10))]);
    calendar.events[0].organizer_address = host.email.clone();
    ui.deliver(refreshed(calendar, live::Note::Stored)).unwrap();
    ui.simulate_initial_refresh_for_test();
    let grid = child(window.0, calendar_ui::GRID_ID);
    ui.select_event(calendar_ui::EVENT_ID, child(grid, calendar_ui::EVENT_ID), false)
        .unwrap();
    ui.deliver(live::Outcome::ParticipantAccountReady(String::from(owner)))
        .unwrap();
    assert!(!ui.participant_job_pending_for_test());
    assert!(ui.participant_photo_for_test(&host.email).is_none());
}

#[test]
fn shared_rendering_calendar_keeps_participant_photos_behind_the_account_gate() {
    let _lock = ui_lock();
    // SAFETY: Initializes this test thread's COM apartment, balanced below.
    let initialized = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    } >= 0;
    for (owner, confirmed) in [
        ("another-account", true),
        (calendar_ui::CalendarUi::TEST_ACCOUNT, false),
    ] {
        let (store, host, _) = calendar_photo_store(owner);
        let (window, mut ui) = live_calendar(1100);
        ui.use_photo_store_for_test(store.wide(), calendar_ui::CalendarUi::TEST_ACCOUNT);
        let date = time::clock().unwrap().now.date;
        let mut calendar =
            wall_calendar(&[wall_event("photos", "Synthetic meeting", date, (9, 10))]);
        calendar.events[0].organizer = Some(host.name.clone());
        calendar.events[0].organizer_address = host.email.clone();
        ui.deliver(refreshed(
            calendar,
            if confirmed {
                live::Note::Stored
            } else {
                live::Note::StoreUnavailable
            },
        ))
        .unwrap();
        let grid = child(window.0, calendar_ui::GRID_ID);
        ui.select_event(
            calendar_ui::EVENT_ID,
            child(grid, calendar_ui::EVENT_ID),
            false,
        )
        .unwrap();
        assert!(ui.participant_photo_for_test(&host.email).is_none());
    }
    if initialized {
        // SAFETY: Balances the successful COM initialization above.
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    }
}

#[test]
fn shared_rendering_calendar_restores_header_only_after_same_account_confirmation() {
    let _lock = ui_lock();
    // SAFETY: Initializes this test thread's COM apartment, balanced below.
    let initialized = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    } >= 0;
    let object = "11111111-2222-3333-4444-555555555555";
    let tenant = "22222222-2222-3333-4444-555555555555";
    let store = TestStore::new("calendar-header-photos");
    let directory = store.wide();
    cache::confirm(&directory, object, || true)
        .unwrap()
        .unwrap();
    let now = time::utc_now().unwrap().seconds();
    let entry = companion::photos::SelfPhoto {
        tenant: String::from(tenant),
        photo: companion::photos::Photo {
            id: String::from(object),
            fetched: now,
            used: now,
            bytes: Some(include_bytes!(r"..\..\fixtures\images\avatar-48.jpg").to_vec()),
        },
    };
    assert!(
        cache::store_owned(
            &directory,
            object,
            companion::cache::File::SelfPhoto,
            &companion::photos::encode_self_photo(&entry)
        )
        .unwrap()
    );
    let (_window, mut ui) = live_calendar(724);
    ui.use_photo_store_for_test(directory.clone(), object);
    ui.require_confirmation_for_test();
    assert!(!ui.restore_header_for_test(object, tenant));
    ui.deliver(live::Outcome::RefreshFailure(
        companion::graph::Cause::Http(503),
        String::from(object),
        live::Note::Stored,
    ))
    .unwrap();
    assert!(
        !ui.restore_header_for_test(object, object),
        "tenant mismatch"
    );
    assert!(
        ui.restore_header_for_test(object, tenant),
        "offline same-account restore"
    );
    assert!(
        net::cached_self_photo(&directory, object, tenant, now + 100, 1)
            .unwrap()
            .is_none()
    );
    ui.deliver(live::Outcome::RefreshFailure(
        companion::graph::Cause::Http(503),
        String::from("another-account"),
        live::Note::AccountChanged,
    ))
    .unwrap();
    assert!(!ui.restore_header_for_test(object, tenant));
    if initialized {
        // SAFETY: Balances the successful COM initialization above.
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    }
}
