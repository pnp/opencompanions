#[test]
fn native_persona_organization_reuses_cached_person_photos() {
    use companion::persona::Load;
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;
    let _lock = ui_lock();
    let (_window, mut ui) = people_view();
    open_people_persona(&mut ui);
    people_persona_command(&mut ui, persona_view::TAB_ID + 1, BN_CLICKED);
    let view = ui.persona_for_test();
    let Load::Ready(organization) = &view.state.organization else {
        panic!("sample organization should be loaded");
    };
    let manager = organization.manager.as_ref().unwrap().as_ref().unwrap();
    let reports = &organization.reports.as_ref().unwrap().people;
    let current = view.current.as_ref().unwrap();
    let mut photos = list_ui::Photos::default();
    for person in core::iter::once(manager)
        .chain(core::iter::once(current))
        .chain(reports)
    {
        photos.set(
            &person.id,
            com::Image {
                width: 1,
                height: 1,
                pixels: vec![0, 0, 255, 255],
            },
        );
    }
    let expected = [
        manager.id.clone(),
        current.id.clone(),
        reports[0].id.clone(),
    ];
    let overlapping = companion::persona::Organization {
        manager: Ok(Some(manager.clone())),
        reports: Ok(companion::persona::Members {
            people: vec![
                manager.clone(),
                current.clone(),
                reports[0].clone(),
                reports[0].clone(),
            ],
            more: false,
        }),
        ..companion::persona::Organization::default()
    };
    let generation = view.state.generation;
    ui.receive_for_test(
        ui.account_tag(),
        people_net::Outcome::Persona(
            generation,
            Box::new(companion::persona::Data::Organization(Ok(overlapping))),
        ),
    );
    let view = ui.persona_for_test();
    assert_eq!(view.list.list().len(), expected.len());
    for (index, expected) in expected.iter().enumerate() {
        let row = view.list.list().row(index).unwrap();
        assert_eq!(&row.id, expected);
        assert!(photos.get(&row.id).is_some());
        assert!(
            row.secondary
                .starts_with(["Manager", "Selected person", "Direct report"][index])
        );
        assert_eq!(row.actionable, index != 1);
        match view.action(index) {
            persona_view::Action::Person(person) if index != 1 => assert_eq!(&person.id, expected),
            persona_view::Action::Unavailable if index == 1 => {}
            _ => panic!("only related-person rows must navigate"),
        }
    }
}

#[test]
fn native_persona_organization_preview_renders_and_scales() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    open_people_persona(&mut ui);
    people_persona_command(&mut ui, persona_view::TAB_ID + 1, BN_CLICKED);
    for (name, dark, high) in [
        ("light", false, false),
        ("dark", true, false),
        ("contrast", false, true),
    ] {
        let _ = com::take_drawn();
        let surface = paint_module(&ui, window.0, theme(dark, high), (450, 724));
        assert!(
            com::take_drawn()
                .iter()
                .any(|text| text.contains("Selected person"))
        );
        surface.write_png(
            &std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("org-preview-{name}.png")),
        );
    }

    for (width, height, dpi) in [(340, 724, 96), (510, 1086, 144), (900, 1448, 192)] {
        ui.handle(Input::Layout(width, height, dpi)).unwrap();
        assert!(visible(ui.persona_for_test().list.view()));
        assert_eq!(ui.persona_for_test().list.list().len(), 3);
        let mut rect = RECT::default();
        // SAFETY: The native list is live and rect is writable.
        assert_ne!(
            unsafe { GetWindowRect(ui.persona_for_test().list.view(), &raw mut rect) },
            0
        );
        assert!(
            rect.left >= 0
                && rect.right <= i32::try_from(width).unwrap()
                && rect.bottom <= i32::try_from(height).unwrap()
        );
    }
}

fn org_person(number: u32) -> companion::people::Person {
    companion::people::Person {
        id: format!("00000000-0000-4000-8000-{number:012x}"),
        name: format!("Organization Example {number}"),
        email: format!("org{number}@example.test"),
        title: String::from("Synthetic role"),
        ..companion::people::Person::default()
    }
}

fn open_org_persona(ui: &mut people_app::PeopleUi) -> usize {
    ui.use_live();
    let account = ui.account_tag();
    ui.receive_for_test(
        account,
        people_net::Outcome::Top(Ok(people_net::Loaded {
            fetched: time::utc_now().unwrap(),
            people: demo_people(),
            object: org_person(900).id,
            stored: false,
            changed: false,
        })),
    );
    open_people_persona(ui);
    ui.account_tag()
}

fn org_page(target: u32, people: &[u32], more: bool) -> companion::organization::Page {
    let tail = if more {
        format!(
            r#","@odata.nextLink":"https://graph.microsoft.com/v1.0/users/{}/directReports?$skiptoken=next""#,
            org_person(target).id
        )
    } else {
        String::new()
    };
    let mut page = companion::organization::Page::parse(
        format!(r#"{{"value":[]{tail}}}"#).as_bytes(),
        &org_person(target).id,
    )
    .unwrap();
    page.members.people = people.iter().copied().map(org_person).collect();
    page
}

fn deliver_org(
    ui: &mut people_app::PeopleUi,
    result: Result<companion::organization::Response, companion::graph::Cause>,
) {
    use companion::persona::{Data, Load};
    let account = ui.account_tag();
    let view = ui.persona_for_test();
    let generation = view.state.generation;
    let Load::Ready(organization) = &view.state.organization else {
        panic!("ready organization")
    };
    let request = organization.pending_request().unwrap().clone();
    ui.receive_for_test(
        account,
        people_net::Outcome::Persona(
            generation,
            Box::new(Data::OrganizationUpdate(request, result)),
        ),
    );
}

fn select_org_row(ui: &mut people_app::PeopleUi, position: usize) {
    use app::{Input, Module};
    use windows_sys::Win32::UI::Controls::{
        LVIS_FOCUSED, LVIS_SELECTED, LVITEMW, LVM_SETITEMSTATE, LVN_ITEMCHANGED, NMHDR, NMLISTVIEW,
    };
    let view = ui.persona_for_test().list.view();
    let mut item = LVITEMW {
        state: LVIS_FOCUSED | LVIS_SELECTED,
        stateMask: LVIS_FOCUSED | LVIS_SELECTED,
        ..LVITEMW::default()
    };
    // SAFETY: The synchronous message uses this live list and writable structure.
    unsafe { SendMessageW(view, LVM_SETITEMSTATE, position, (&raw mut item) as isize) };
    let change = NMLISTVIEW {
        hdr: NMHDR {
            hwndFrom: view,
            idFrom: persona_view::LIST_ID,
            code: LVN_ITEMCHANGED,
        },
        iItem: i32::try_from(position).unwrap(),
        uNewState: LVIS_FOCUSED | LVIS_SELECTED,
        ..NMLISTVIEW::default()
    };
    ui.handle(Input::Notify((&raw const change).cast()))
        .unwrap();
}

fn org_native_click(ui: &mut people_app::PeopleUi, position: i32, code: u32) {
    use app::{Input, Module};
    use windows_sys::Win32::UI::Controls::{NMHDR, NMITEMACTIVATE};
    let activation = NMITEMACTIVATE {
        hdr: NMHDR {
            hwndFrom: ui.persona_for_test().list.view(),
            idFrom: persona_view::LIST_ID,
            code,
        },
        iItem: position,
        ..NMITEMACTIVATE::default()
    };
    ui.handle(Input::Notify((&raw const activation).cast()))
        .unwrap();
}

fn org_overlay_click(ui: &mut people_app::PeopleUi, position: usize) {
    use app::{Input, Module};
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::MapWindowPoints;
    use windows_sys::Win32::UI::Controls::LVM_GETITEMRECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_LBUTTONUP;
    let list = ui.persona_for_test().list.view();
    let mut rect = RECT::default();
    // SAFETY: The live list fills the writable row rectangle.
    assert_ne!(
        unsafe { SendMessageW(list, LVM_GETITEMRECT, position, (&raw mut rect) as isize) },
        0
    );
    let mut point = POINT {
        x: (rect.left + rect.right) / 2,
        y: (rect.top + rect.bottom) / 2,
    };
    // SAFETY: Both windows belong to the test and point is writable.
    unsafe { MapWindowPoints(list, ui.parent_window(), &raw mut point, 1) };
    ui.handle(Input::Message {
        message: WM_LBUTTONUP,
        wparam: 0,
        lparam: (point.y as isize) << 16 | (point.x as isize & 0xffff),
    })
    .unwrap();
}

fn org_row_name(ui: &mut people_app::PeopleUi, position: i32) -> String {
    use app::{Input, Module};
    use windows_sys::Win32::UI::Controls::{
        LVIF_TEXT, LVITEMW, LVN_GETDISPINFOW, NMHDR, NMLVDISPINFOW,
    };
    let mut buffer = [0_u16; 512];
    let view = ui.persona_for_test().list.view();
    let mut info = NMLVDISPINFOW {
        hdr: NMHDR {
            hwndFrom: view,
            idFrom: persona_view::LIST_ID,
            code: LVN_GETDISPINFOW,
        },
        item: LVITEMW {
            mask: LVIF_TEXT,
            iItem: position,
            pszText: buffer.as_mut_ptr(),
            cchTextMax: i32::try_from(buffer.len()).unwrap(),
            ..LVITEMW::default()
        },
    };
    ui.handle(Input::Notify((&raw mut info).cast())).unwrap();
    String::from_utf16_lossy(&buffer[..buffer.iter().position(|unit| *unit == 0).unwrap()])
}

#[test]
fn native_persona_full_organization_chain_peers_and_themes() {
    use app::{Input, Module};
    use companion::organization::Response;
    use companion::persona::{Data, Load, Organization};
    use windows_sys::Win32::UI::Controls::{NM_CLICK, NM_DBLCLK, NM_RETURN, NMHDR};
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    let account = open_org_persona(&mut ui);
    people_persona_command(&mut ui, persona_view::TAB_ID + 1, BN_CLICKED);
    let generation = ui.persona_for_test().state.generation;
    let organization = Organization::start(
        &org_person(1).id,
        Ok(Some(org_person(2))),
        Ok(org_page(1, &[5], false)),
    )
    .unwrap();
    ui.receive_for_test(
        account,
        people_net::Outcome::Persona(generation, Box::new(Data::Organization(Ok(organization)))),
    );
    deliver_org(&mut ui, Ok(Response::Manager(Some(org_person(3)))));
    deliver_org(&mut ui, Ok(Response::Manager(Some(org_person(4)))));
    deliver_org(&mut ui, Ok(Response::Manager(Some(org_person(7)))));
    deliver_org(&mut ui, Ok(Response::Manager(Some(org_person(8)))));
    deliver_org(&mut ui, Ok(Response::Manager(Some(org_person(9)))));
    deliver_org(&mut ui, Ok(Response::Manager(None)));
    deliver_org(&mut ui, Ok(Response::People(org_page(2, &[1, 6], false))));
    assert_eq!(ui.persona_for_test().list.list().len(), 6);
    assert!(org_row_name(&mut ui, 0).contains("Show 4 more"));
    assert!(org_row_name(&mut ui, 1).contains("Organization Example 3"));
    assert!(org_row_name(&mut ui, 4).contains("Peer"));
    assert!(visible(child(window.0, persona_view::HOME_ID)));
    assert!(visible(child(window.0, persona_view::PROFILE_ID)));
    for (name, dark, high) in [
        ("light", false, false),
        ("dark", true, false),
        ("contrast", false, true),
    ] {
        let _ = com::take_drawn();
        let surface = paint_module(&ui, window.0, theme(dark, high), (450, 724));
        let drawn = com::take_drawn();
        assert!(drawn.iter().any(|text| text == "Show 4 more"));
        assert!(
            !drawn
                .iter()
                .any(|text| text.contains("Organization Example 4"))
        );
        assert!(drawn.iter().any(|text| text == "Home"));
        surface.write_png(
            &std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("org-full-{name}.png")),
        );
    }
    let original = ui.drill().to_owned();
    select_org_row(&mut ui, 0);
    org_native_click(&mut ui, 0, NM_CLICK);
    assert_eq!(ui.drill(), original);
    assert_eq!(ui.persona_for_test().list.list().len(), 10);
    assert!(org_row_name(&mut ui, 0).contains("Show fewer managers"));
    assert!(org_row_name(&mut ui, 1).contains("Organization Example 9"));
    assert!(
        matches!(&ui.persona_for_test().state.organization, Load::Ready(value) if !value.pending())
    );
    paint_module(&ui, window.0, theme(false, false), (450, 724)).write_png(
        &std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("org-expanded-light.png"),
    );
    select_org_row(&mut ui, 0);
    let header = NMHDR {
        hwndFrom: ui.persona_for_test().list.view(),
        idFrom: persona_view::LIST_ID,
        code: NM_RETURN,
    };
    ui.handle(Input::Notify(&raw const header)).unwrap();
    assert_eq!(ui.persona_for_test().list.list().len(), 6);
    org_overlay_click(&mut ui, 0);
    assert_eq!(ui.persona_for_test().list.list().len(), 10);
    org_native_click(&mut ui, 1, NM_DBLCLK);
    assert_eq!(ui.drill(), org_person(9).id);
    assert!(ui.clear_search().unwrap());
    assert_eq!(ui.drill(), original);
    assert_eq!(ui.persona_for_test().list.list().len(), 10);
    for (width, height, dpi) in [(340, 724, 96), (510, 1086, 144), (900, 1448, 192)] {
        ui.handle(Input::Layout(width, height, dpi)).unwrap();
        for id in [
            persona_view::HOME_ID,
            persona_view::PROFILE_ID,
            persona_view::TEAM_ID,
            persona_view::LIST_ID,
        ] {
            let mut rect = RECT::default();
            // SAFETY: Each handle is a live child and rect is writable.
            assert_ne!(
                unsafe { GetWindowRect(child(window.0, id), &raw mut rect) },
                0
            );
            assert!(
                rect.left >= 0
                    && rect.right <= i32::try_from(width).unwrap()
                    && rect.bottom <= i32::try_from(height).unwrap()
            );
        }
    }
}

#[test]
fn native_persona_full_organization_team_paging_keyboard_and_back() {
    use app::{Input, Module};
    use companion::organization::Response;
    use companion::persona::{Data, Organization, Section};
    use windows_sys::Win32::UI::Controls::{NM_CLICK, NM_DBLCLK, NM_RETURN, NMHDR};
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    let account = open_org_persona(&mut ui);
    let original = ui.drill().to_owned();
    people_persona_command(&mut ui, persona_view::TAB_ID + 1, BN_CLICKED);
    let generation = ui.persona_for_test().state.generation;
    let organization =
        Organization::start(&org_person(1).id, Ok(None), Ok(org_page(1, &[2], true))).unwrap();
    ui.receive_for_test(
        account,
        people_net::Outcome::Persona(generation, Box::new(Data::Organization(Ok(organization)))),
    );
    select_org_row(&mut ui, 1);
    org_native_click(&mut ui, 1, NM_CLICK);
    assert_eq!(ui.drill(), original);
    select_org_row(&mut ui, 0);
    org_overlay_click(&mut ui, 1);
    assert_eq!(ui.drill(), original);
    people_persona_command(&mut ui, persona_view::TEAM_ID, BN_CLICKED);
    deliver_org(&mut ui, Ok(Response::People(org_page(2, &[3], false))));
    assert_eq!(ui.persona_for_test().list.list().len(), 4);
    assert!(text(child(window.0, persona_view::TEAM_ID)).contains("Collapse"));
    people_persona_command(&mut ui, persona_view::TEAM_ID, BN_CLICKED);
    assert_eq!(ui.persona_for_test().list.list().len(), 3);
    people_persona_command(&mut ui, persona_view::TEAM_ID, BN_CLICKED);
    assert_eq!(ui.persona_for_test().list.list().len(), 4);
    select_org_row(&mut ui, 3);
    let header = NMHDR {
        hwndFrom: ui.persona_for_test().list.view(),
        idFrom: persona_view::LIST_ID,
        code: NM_RETURN,
    };
    org_native_click(&mut ui, 3, NM_CLICK);
    deliver_org(&mut ui, Ok(Response::People(org_page(1, &[4], false))));
    assert_eq!(ui.persona_for_test().list.list().len(), 4);
    select_org_row(&mut ui, 3);
    ui.handle(Input::Notify(&raw const header)).unwrap();
    assert_eq!(ui.drill(), org_person(4).id);
    assert_eq!(ui.persona_for_test().state.section, Section::Organization);
    assert!(ui.clear_search().unwrap());
    assert_eq!(ui.drill(), original);
    assert_eq!(ui.persona_for_test().list.list().len(), 4);
    org_native_click(&mut ui, 3, NM_DBLCLK);
    assert_eq!(ui.drill(), org_person(4).id);
    assert!(ui.clear_search().unwrap());
    org_overlay_click(&mut ui, 3);
    org_overlay_click(&mut ui, 3);
    assert_eq!(ui.drill(), org_person(4).id);
    people_persona_command(&mut ui, persona_view::PROFILE_ID, BN_CLICKED);
    assert_eq!(ui.persona_for_test().state.section, Section::Overview);
}

#[test]
fn native_persona_full_organization_revalidation_restarts_pending_work() {
    use companion::graph::Cause;
    use companion::persona::{Data, Load, Organization};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    let account = open_org_persona(&mut ui);
    people_persona_command(&mut ui, persona_view::TAB_ID + 1, BN_CLICKED);
    let generation = ui.persona_for_test().state.generation;
    let organization = Organization::start(
        &org_person(1).id,
        Ok(Some(org_person(9))),
        Ok(org_page(1, &[2], false)),
    )
    .unwrap();
    ui.receive_for_test(
        account,
        people_net::Outcome::Persona(generation, Box::new(Data::Organization(Ok(organization)))),
    );
    people_persona_command(&mut ui, persona_view::HOME_ID, BN_CLICKED);
    assert_eq!(ui.persona_for_test().home_pending, Some(generation));
    ui.require_confirmation_for_test();
    assert!(ui.persona_for_test().home_pending.is_none());
    let current_account = ui.account_tag();
    assert_ne!(current_account, account);
    ui.receive_for_test(
        current_account,
        people_net::Outcome::Account(Ok((org_person(900).id, false))),
    );
    let current_generation = ui.persona_for_test().state.generation;
    assert_ne!(current_generation, generation);
    let Load::Ready(organization) = &ui.persona_for_test().state.organization else {
        panic!("ready results must survive same-account confirmation")
    };
    assert_eq!(organization.reports.as_ref().unwrap().people.len(), 1);
    assert!(
        organization.pending(),
        "interrupted relationship must restart"
    );
    // SAFETY: Home is a live native child control owned by this test.
    assert_ne!(
        unsafe { IsWindowEnabled(child(window.0, persona_view::HOME_ID)) },
        0
    );
    people_persona_command(&mut ui, persona_view::HOME_ID, BN_CLICKED);
    assert_eq!(ui.persona_for_test().home_pending, Some(current_generation));
    ui.receive_for_test(
        account,
        people_net::Outcome::OrganizationHome(generation, Box::new(Err(Cause::Local))),
    );
    assert_eq!(ui.persona_for_test().home_pending, Some(current_generation));
    ui.receive_for_test(
        current_account,
        people_net::Outcome::OrganizationHome(current_generation, Box::new(Err(Cause::Local))),
    );
    assert!(ui.persona_for_test().home_pending.is_none());
}

#[test]
fn native_persona_full_organization_home_checks_identity_and_preserves_back() {
    use companion::persona::{Contact, Data, Organization, Section};
    use windows_sys::Win32::UI::WindowsAndMessaging::BN_CLICKED;
    let path = persona_net::organization::home_path(&org_person(900).id).unwrap();
    let fields = path.split_once("?$select=").unwrap().1;
    for field in [
        "businessPhones",
        "mobilePhone",
        "officeLocation",
        "companyName",
        "department",
    ] {
        assert!(
            fields.split(',').any(|selected| selected == field),
            "{field}"
        );
    }
    let _lock = ui_lock();
    let (window, mut ui) = people_view();
    let account = open_org_persona(&mut ui);
    let original = ui.drill().to_owned();
    people_persona_command(&mut ui, persona_view::TAB_ID + 1, BN_CLICKED);
    let generation = ui.persona_for_test().state.generation;
    let organization =
        Organization::start(&org_person(1).id, Ok(None), Ok(org_page(1, &[], false))).unwrap();
    ui.receive_for_test(
        account,
        people_net::Outcome::Persona(generation, Box::new(Data::Organization(Ok(organization)))),
    );
    people_persona_command(&mut ui, persona_view::HOME_ID, BN_CLICKED);
    let wrong = Contact {
        person: org_person(901),
        ..Contact::default()
    };
    ui.receive_for_test(
        account,
        people_net::Outcome::OrganizationHome(generation, Box::new(Ok(wrong))),
    );
    assert_eq!(ui.drill(), original);
    assert!(ui.persona_for_test().home_pending.is_none());
    people_persona_command(&mut ui, persona_view::HOME_ID, BN_CLICKED);
    let mut own =
        companion::persona::parse_contact(include_bytes!(r"..\..\fixtures\persona\contact.json"))
            .unwrap();
    own.person.id = org_person(900).id;
    let expected = own.clone();
    ui.receive_for_test(
        account,
        people_net::Outcome::OrganizationHome(generation, Box::new(Ok(own))),
    );
    assert_eq!(ui.drill(), org_person(900).id);
    assert_eq!(ui.persona_for_test().state.section, Section::Organization);
    assert!(visible(child(window.0, persona_view::HOME_ID)));
    people_persona_command(&mut ui, persona_view::TAB_ID, BN_CLICKED);
    let companion::persona::Load::Ready(contact) = &ui.persona_for_test().state.contact else {
        panic!("Home must supply complete Overview data")
    };
    assert_eq!(
        contact.fields().collect::<Vec<_>>(),
        expected.fields().collect::<Vec<_>>()
    );
    assert!(ui.clear_search().unwrap());
    assert_eq!(ui.drill(), original);
    assert_eq!(ui.persona_for_test().state.section, Section::Organization);
}
