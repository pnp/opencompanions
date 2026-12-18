use super::*;
use companion::presence::Presence;

fn planning(ui: &mut calendar_ui::CalendarUi, parent: HWND) -> (usize, HWND) {
    ui.refresh_fixture(include_str!(r"..\..\fixtures\calendar\agenda.json"))
        .unwrap();
    let grid = child(parent, calendar_ui::GRID_ID);
    let (id, card) = (calendar_ui::EVENT_ID..calendar_ui::EVENT_ID + 25)
        .map(|id| (id, find(grid, id)))
        .find(|(_, card)| !card.is_null() && text(*card).contains("Planning the community garden"))
        .unwrap();
    ui.select_event(id, card, false).unwrap();
    (id, card)
}

fn draw_presence(
    ui: &calendar_ui::CalendarUi,
    parent: HWND,
    dpi: u32,
    theme: window::Theme,
) -> Surface {
    let width = 450 * dpi / 96;
    let height = 724 * dpi / 96;
    let surface = Surface::new(
        i32::try_from(width).unwrap(),
        i32::try_from(height).unwrap(),
    );
    let mut renderer = com::Renderer::new(parent, dpi, width, height).unwrap();
    renderer
        .paint_dc(
            surface.dc,
            RECT {
                left: 0,
                top: 0,
                right: surface.width,
                bottom: surface.height,
            },
            theme.background,
            |canvas| ui.paint(canvas, theme, false),
        )
        .unwrap();
    surface
}

#[test]
fn calendar_presence_denied_keeps_agenda_actions_and_accessible_text() {
    let _lock = ui_lock();
    let (window, mut ui) = live_calendar(724);
    let (_, card) = planning(&mut ui, window.0);
    let original = text(card);
    let generation = ui.pending_presence_for_test(&["avery@contoso.example"]);
    ui.receive(
        ui.account_tag(),
        live::Outcome::Presence(
            generation,
            Err(presence_net::Error::Cause(Cause::Http(403))),
        ),
    )
    .unwrap();
    assert!(ui.shows_content());
    assert_eq!(text(card), original);
    assert!(ui.selected_subject().unwrap().contains("Planning"));
    assert!(!child(window.0, calendar_ui::ACTION_ID).is_null());
}

#[test]
fn calendar_presence_stays_distinct_from_rsvp_and_reuses_fresh_selection_data() {
    let _lock = ui_lock();
    let (window, mut ui) = live_calendar(724);
    let (id, card) = planning(&mut ui, window.0);
    let original = text(card);
    let generation = ui.pending_presence_for_test(&["avery@contoso.example"]);
    ui.receive(
        ui.account_tag(),
        live::Outcome::Presence(
            generation,
            Ok(vec![("avery@contoso.example".to_string(), Presence::Busy)]),
        ),
    )
    .unwrap();
    let accessible = text(card);
    assert!(accessible.starts_with(&original));
    assert!(accessible.contains("Synthetic Avery: Current presence: Busy"));
    assert!(accessible.contains(companion::calendar::Response::Accepted.label()));
    let grid = child(window.0, calendar_ui::GRID_ID);
    let other = (calendar_ui::EVENT_ID..calendar_ui::EVENT_ID + 25)
        .map(|id| (id, find(grid, id)))
        .find(|(_, card)| !card.is_null() && text(*card).contains("Local seed exchange"))
        .unwrap();
    ui.select_event(other.0, other.1, false).unwrap();
    assert!(!text(card).contains("Current presence"));
    ui.receive(
        ui.account_tag(),
        live::Outcome::Presence(
            generation,
            Ok(vec![(
                "avery@contoso.example".to_string(),
                Presence::Offline,
            )]),
        ),
    )
    .unwrap();
    assert!(!text(other.1).contains("Current presence"));
    ui.select_event(id, card, false).unwrap();
    assert!(text(card).contains("Current presence: Busy"));
    ui.receive(
        ui.account_tag(),
        live::Outcome::Refresh(Ok(live::Agenda {
            cached: false,
            calendar: companion::calendar::Calendar {
                events: Vec::new(),
                first_page_only: false,
                response_schema: true,
                cached_at: None,
                categories_complete: true,
            },
            note: live::Note::AccountChanged,
            object: "test-account-b".to_string(),
        })),
    )
    .unwrap();
    assert!(ui.selected_subject().is_none());
}

#[test]
fn calendar_presence_renders_in_high_contrast_and_scaled_layouts_without_golden_changes() {
    let _lock = ui_lock();
    for (dpi, high_contrast) in [(96, false), (144, true), (192, false)] {
        let (window, mut ui) = live_calendar(724);
        planning(&mut ui, window.0);
        ui.layout(450 * dpi / 96, 724 * dpi / 96, dpi).unwrap();
        let theme = theme(false, high_contrast);
        let before = draw_presence(&ui, window.0, dpi, theme);
        let generation = ui.pending_presence_for_test(&["avery@contoso.example"]);
        ui.receive(
            ui.account_tag(),
            live::Outcome::Presence(
                generation,
                Ok(vec![("avery@contoso.example".to_string(), Presence::Busy)]),
            ),
        )
        .unwrap();
        let after = draw_presence(&ui, window.0, dpi, theme);
        assert!(
            (0..before.height)
                .any(|y| (0..before.width).any(|x| before.pixel(x, y) != after.pixel(x, y))),
            "presence text changes the rendered expanded card at {dpi} DPI"
        );
    }
}

#[test]
fn compact_presence_badges_stay_on_the_people_avatar_corner_at_each_dpi() {
    use companion::list::{Row, avatar};
    let _lock = ui_lock();
    for (dpi, dark, high) in [(96, false, false), (144, true, false), (192, false, true)] {
        let (window, _) = live_calendar(724);
        let locale = search::Locale::named("en-US");
        let mut list = list_ui::ListUi::new(
            window.0,
            list_ui::Style::People,
            [20, 20, 430, 480],
            dpi,
            3000,
            "People",
        )
        .unwrap();
        list.set_rows(
            vec![Row::new(
                "synthetic-person".to_string(),
                avatar(
                    &locale,
                    "synthetic-person",
                    "Avery",
                    "Fernsby",
                    "Avery Fernsby",
                ),
                "Avery Fernsby",
                "",
                true,
            )],
            Vec::new(),
            "",
            &locale,
        )
        .unwrap();
        let draw = |photos: &list_ui::Photos| {
            let width = 450 * dpi / 96;
            let height = 500 * dpi / 96;
            let surface = Surface::new(
                i32::try_from(width).unwrap(),
                i32::try_from(height).unwrap(),
            );
            com::Renderer::new(window.0, dpi, width, height)
                .unwrap()
                .paint_dc(
                    surface.dc,
                    RECT {
                        left: 0,
                        top: 0,
                        right: surface.width,
                        bottom: surface.height,
                    },
                    palette::palette(theme(dark, high)).base,
                    |canvas| list.paint(canvas, theme(dark, high), photos),
                )
                .unwrap();
            surface
        };
        let mut photos = list_ui::Photos::default();
        let before = draw(&photos);
        let mut symbols = Vec::new();
        for state in [
            Presence::Available,
            Presence::Busy,
            Presence::Away,
            Presence::DoNotDisturb,
            Presence::OutOfOffice,
            Presence::Offline,
            Presence::Unknown,
        ] {
            photos.set_presence(&[], vec![("synthetic-person".to_string(), state)]);
            let after = draw(&photos);
            let [left, top, right, bottom] =
                [66, 64, 82, 80].map(|dip| dip * i32::try_from(dpi).unwrap() / 96);
            let mut changed = 0;
            for y in 0..after.height {
                for x in 0..after.width {
                    if before.pixel(x, y) != after.pixel(x, y) {
                        assert!(
                            (left..right).contains(&x) && (top..bottom).contains(&y),
                            "{state:?} exceeds the compact avatar corner at {dpi} DPI: {x},{y}"
                        );
                        changed += 1;
                    }
                }
            }
            assert!(changed > 0, "{state:?} remains visible at {dpi} DPI");
            if high && state != Presence::Unknown {
                let mut pixels = Vec::new();
                for y in top..bottom {
                    for x in left..right {
                        pixels.push(after.pixel(x, y));
                    }
                }
                assert!(
                    !symbols.contains(&pixels),
                    "{state:?} must have a distinct shape without status colours"
                );
                symbols.push(pixels);
            }
        }
    }
}

#[test]
fn compact_presence_calendar_rsvp_badges_do_not_dominate_participant_avatars() {
    let _lock = ui_lock();
    for (dpi, dark) in [(96, false), (144, true), (192, false)] {
        let (window, mut ui) = live_calendar(724);
        planning(&mut ui, window.0);
        ui.layout(450 * dpi / 96, 724 * dpi / 96, dpi).unwrap();
        let surface = draw_presence(&ui, window.0, dpi, theme(dark, false));
        let mut found = false;
        for y in 0..surface.height {
            let green = (0..surface.width)
                .filter(|&x| surface.pixel(x, y) == 0x00_b7_6b)
                .collect::<Vec<_>>();
            if let (Some(left), Some(right)) = (green.first(), green.last()) {
                found = true;
                assert!(
                    right - left < i32::try_from(10 * dpi / 96).unwrap(),
                    "the accepted RSVP badge exceeds 10 DIPs at {dpi} DPI"
                );
            }
        }
        assert!(found, "the accepted RSVP remains visible at {dpi} DPI");
    }
}
