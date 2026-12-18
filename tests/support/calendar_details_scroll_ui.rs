use super::*;

fn activate_attendee_overflow(ui: &mut calendar_ui::CalendarUi, parent: HWND) {
    use std::cell::Cell;
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{BM_CLICK, WM_COMMAND};

    thread_local! {
        static COMMAND: Cell<Option<(usize, u32, HWND)>> = const { Cell::new(None) };
    }

    unsafe extern "system" fn record_command(
        hwnd: HWND,
        message: u32,
        wparam: usize,
        lparam: isize,
        _: usize,
        _: usize,
    ) -> isize {
        if message == WM_COMMAND && wparam & 0xffff == 124 {
            COMMAND.with(|command| {
                command.set(Some((
                    wparam & 0xffff,
                    u32::try_from((wparam >> 16) & 0xffff).expect("16-bit notification"),
                    lparam as HWND,
                )));
            });
        }
        // SAFETY: All messages still reach the fixture window's original procedure.
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }

    let toggle = child(parent, 124);
    // SAFETY: The subclass records only scalar command arguments on this test thread.
    unsafe {
        assert_ne!(SetWindowSubclass(parent, Some(record_command), 194, 0), 0);
        SendMessageW(toggle, BM_CLICK, 0, 0);
        assert_ne!(RemoveWindowSubclass(parent, Some(record_command), 194), 0);
    }
    let (id, notification, control) = COMMAND.with(Cell::take).expect("native button command");
    app::Module::handle(
        ui,
        app::Input::Command {
            id,
            notification,
            control,
        },
    )
    .unwrap();
}

fn expanded_details(attendee_count: usize) -> (Window, calendar_ui::CalendarUi) {
    let (window, mut ui) = live_calendar(520);
    let today = time::clock().unwrap().now.date;
    let mut event = wall_event("details", "Garden planning", today, (8, 9));
    event.pop();
    let attendees = (0..attendee_count)
        .map(|index| {
            format!(
                r#"{{"emailAddress":{{"name":"Gardener {index}","address":"gardener{index}@contoso.example"}},"status":{{"response":"accepted"}}}}"#
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    event.push_str(",\"attendees\":[");
    event.push_str(&attendees);
    event.push_str("]}");
    ui.deliver(refreshed(wall_calendar(&[event]), live::Note::Stored))
        .unwrap();
    ui.scroll_by(-10_000).unwrap();
    let grid = child(window.0, calendar_ui::GRID_ID);
    let card = child(grid, calendar_ui::EVENT_ID);
    ui.select_event(calendar_ui::EVENT_ID, card, false).unwrap();
    (window, ui)
}

fn draw_details(ui: &calendar_ui::CalendarUi, parent: HWND, dpi: u32) -> Surface {
    draw_details_theme(ui, parent, dpi, theme(false, false))
}

fn draw_details_theme(
    ui: &calendar_ui::CalendarUi,
    parent: HWND,
    dpi: u32,
    colors: window::Theme,
) -> Surface {
    let width = 450 * dpi / 96;
    let height = 520 * dpi / 96;
    let surface = Surface::new(
        i32::try_from(width).unwrap(),
        i32::try_from(height).unwrap(),
    );
    com::Renderer::new(parent, dpi, width, height)
        .unwrap()
        .paint_dc(
            surface.dc,
            RECT {
                left: 0,
                top: 0,
                right: surface.width,
                bottom: surface.height,
            },
            colors.background,
            |canvas| ui.paint(canvas, colors, false),
        )
        .unwrap();
    surface
}

#[test]
fn expanded_day_details_wheel_does_not_scroll_the_day_behind_it() {
    let _lock = ui_lock();
    let (window, mut ui) = expanded_details(6);
    let day = ui.scroll_position();
    let _animations = Animations;
    motion::set_enabled(false);
    let before = draw_details(&ui, window.0, 96);
    ui.wheel(48).unwrap();
    assert_eq!(
        ui.scroll_position(),
        day,
        "wheel input for expanded details must leave the day position unchanged"
    );
    let after = draw_details(&ui, window.0, 96);
    assert_ne!(before.bytes(), after.bytes(), "the details actually move");
    for y in 0..320 {
        for x in 0..before.width {
            assert_eq!(
                before.pixel(x, y),
                after.pixel(x, y),
                "the header stays fixed"
            );
        }
    }
    ui.wheel(10_000).unwrap();
    let bottom = draw_details(&ui, window.0, 96);
    ui.wheel(10_000).unwrap();
    assert_eq!(bottom.bytes(), draw_details(&ui, window.0, 96).bytes());
    ui.scroll_key(usize::from(VK_HOME)).unwrap();
    assert_eq!(before.bytes(), draw_details(&ui, window.0, 96).bytes());
    ui.scroll_key(usize::from(VK_END)).unwrap();
    assert_eq!(bottom.bytes(), draw_details(&ui, window.0, 96).bytes());
    assert_eq!(ui.scroll_position(), day);
    assert!(ui.close_card().unwrap());
    ui.wheel(48).unwrap();
    assert_eq!(
        ui.scroll_position(),
        day + 48,
        "the day scrolls after close"
    );
}

#[test]
fn expanded_day_details_that_fit_never_scroll_the_day() {
    let _lock = ui_lock();
    let (window, mut ui) = expanded_details(0);
    let _animations = Animations;
    motion::set_enabled(false);
    let before = draw_details(&ui, window.0, 96);
    for delta in [48, -48, 10_000, -10_000] {
        ui.wheel(delta).unwrap();
        assert_eq!(ui.scroll_position(), 0);
        assert_eq!(before.bytes(), draw_details(&ui, window.0, 96).bytes());
    }
}

#[test]
fn closing_animated_details_cannot_move_the_day_on_a_later_frame() {
    let _lock = ui_lock();
    let (window, mut ui) = expanded_details(6);
    let _animations = Animations;
    motion::set_enabled(true);
    motion::set_now(1_000);
    let before = draw_details(&ui, window.0, 96);
    ui.wheel(48).unwrap();
    assert!(ui.animating());
    for now in [1_016, 1_032, 1_048] {
        ui.animate(now).unwrap();
        assert_eq!(ui.scroll_position(), 0);
    }
    assert_ne!(before.bytes(), draw_details(&ui, window.0, 96).bytes());
    assert!(ui.close_card().unwrap());
    assert!(!ui.animate(1_064).unwrap());
    assert_eq!(ui.scroll_position(), 0);
}

#[test]
fn expanded_day_details_support_precise_wheels_scaled_themes_and_resize() {
    let _lock = ui_lock();
    let _animations = Animations;
    motion::set_enabled(false);
    for (dpi, dark, high) in [(96, false, true), (144, true, false), (192, false, false)] {
        let (window, mut ui) = expanded_details(6);
        ui.layout(450 * dpi / 96, 520 * dpi / 96, dpi).unwrap();
        let colors = theme(dark, high);
        let before = draw_details_theme(&ui, window.0, dpi, colors);
        ui.wheel(1).unwrap();
        assert!(
            before.bytes() != draw_details_theme(&ui, window.0, dpi, colors).bytes(),
            "a precise wheel moves details at {dpi} DPI"
        );
        assert_eq!(ui.scroll_position(), 0);
        ui.wheel(10_000).unwrap();
        assert!(ui.max_scroll() > 0);
        ui.layout(450 * dpi / 96, 724 * dpi / 96, dpi).unwrap();
        assert_eq!(ui.max_scroll(), 0, "the resized details now fit");
        assert_eq!(ui.scroll_position(), 0);
    }
}

#[test]
fn attendee_overflow_expands_retained_people_and_reports_unavailable_attendees() {
    let _lock = ui_lock();
    let _animations = Animations;
    motion::set_enabled(false);
    for (count, hidden, unavailable) in [(7, 1, 0), (50, 44, 0), (594, 44, 544)] {
        let (window, mut ui) = expanded_details(count);
        let toggle = child(window.0, 124);
        assert!(visible(toggle), "overflow must be a native control");
        assert_eq!(text(toggle), format!("+{hidden} more"));
        let notice = child(window.0, 125);
        assert_eq!(visible(notice), unavailable > 0);
        if unavailable > 0 {
            assert_eq!(
                text(notice),
                format!("{unavailable} additional attendees not available in app")
            );
        }
        let day = ui.scroll_position();
        let before = ui.max_scroll();
        activate_attendee_overflow(&mut ui, window.0);
        assert_eq!(text(toggle), "Show fewer attendees");
        assert!(
            ui.max_scroll() > before,
            "expansion must make the remaining rows reachable"
        );
        ui.scroll_key(usize::from(VK_END)).unwrap();
        let last = child(window.0, 126 + count.min(50) - 1);
        assert!(
            visible(last),
            "the last retained attendee must be reachable"
        );
        assert_eq!(
            text(last),
            format!("Gardener {}, accepted", count.min(50) - 1)
        );
        assert_eq!(ui.scroll_position(), day, "the day must not move");
        activate_attendee_overflow(&mut ui, window.0);
        assert_eq!(text(toggle), format!("+{hidden} more"));
        assert_eq!(ui.max_scroll(), before);
        assert!(!visible(last));
        ui.close_card().unwrap();
        assert!(!visible(toggle));
        assert!(!visible(notice));
    }
}

#[test]
fn attendee_overflow_is_hidden_without_retained_overflow_and_resets_after_close() {
    let _lock = ui_lock();
    for count in [0, 6] {
        let (window, mut ui) = expanded_details(count);
        assert!(!visible(child(window.0, 124)));
        assert!(!visible(child(window.0, 125)));
        assert!(find(window.0, 126 + count).is_null());
        ui.close_card().unwrap();
    }
    let (window, mut ui) = expanded_details(50);
    activate_attendee_overflow(&mut ui, window.0);
    ui.close_card().unwrap();
    let grid = child(window.0, calendar_ui::GRID_ID);
    ui.select_event(
        calendar_ui::EVENT_ID,
        child(grid, calendar_ui::EVENT_ID),
        false,
    )
    .unwrap();
    assert_eq!(text(child(window.0, 124)), "+44 more");
    assert!(!visible(child(window.0, 175)));
    let today = time::clock().unwrap().now.date;
    let old_account = ui.account_tag();
    ui.receive(
        old_account,
        live::Outcome::Refresh(Ok(live::Agenda {
            cached: false,
            calendar: wall_calendar(&[wall_event("other", "Other meeting", today, (9, 10))]),
            note: live::Note::AccountChanged,
            object: "test-account-b".to_string(),
        })),
    )
    .unwrap();
    assert!(!visible(child(window.0, 124)));
    for id in 126..176 {
        let row = child(window.0, id);
        assert!(!visible(row));
        assert!(
            text(row).is_empty(),
            "old account's attendee text is cleared"
        );
    }
}

#[test]
fn attendee_overflow_supports_native_scroll_keys_themes_and_dpi() {
    let _lock = ui_lock();
    let _animations = Animations;
    motion::set_enabled(false);
    for (dpi, dark, high) in [(96, false, true), (144, true, false), (192, false, false)] {
        let (window, mut ui) = expanded_details(594);
        ui.layout(450 * dpi / 96, 520 * dpi / 96, dpi).unwrap();
        activate_attendee_overflow(&mut ui, window.0);
        let before = draw_details_theme(&ui, window.0, dpi, theme(dark, high));
        let toggle = child(window.0, 124);
        // SAFETY: This sends keys only to the fixture's live overflow button.
        unsafe {
            assert_ne!(SendMessageW(toggle, WM_GETDLGCODE, 0, 0) & 1, 0);
            SendMessageW(toggle, WM_KEYDOWN, usize::from(VK_END), 0);
        }
        let mut message = MSG::default();
        // SAFETY: The subclass posts its scalar scroll command to the fixture parent.
        assert_ne!(
            unsafe {
                PeekMessageW(
                    &raw mut message,
                    window.0,
                    calendar_ui::SCROLL_MESSAGE,
                    calendar_ui::SCROLL_MESSAGE,
                    PM_REMOVE,
                )
            },
            0
        );
        app::Module::handle(
            &mut ui,
            app::Input::Message {
                message: message.message,
                wparam: message.wParam,
                lparam: message.lParam,
            },
        )
        .unwrap();
        assert!(visible(child(window.0, 175)));
        let after = draw_details_theme(&ui, window.0, dpi, theme(dark, high));
        assert_ne!(
            before.bytes(),
            after.bytes(),
            "the roster moves at {dpi} DPI"
        );
        assert_eq!(ui.scroll_position(), 0);
        assert!(
            visible(toggle),
            "collapse remains available while scrolling"
        );
        ui.layout(450 * dpi / 96, 724 * dpi / 96, dpi).unwrap();
        assert!(visible(toggle));
        activate_attendee_overflow(&mut ui, window.0);
        assert_eq!(text(toggle), "+44 more");
    }
}

#[test]
fn attendee_overflow_hides_with_its_agenda_card_outside_the_viewport() {
    let _lock = ui_lock();
    let (window, mut ui) = live_calendar(520);
    let today = time::clock().unwrap().now.date;
    let mut items = vec![wall_event("details", "Garden planning", today, (8, 9))];
    items.extend(
        (0..20).map(|index| wall_event(&format!("later-{index}"), "Later meeting", today, (9, 10))),
    );
    let mut calendar = wall_calendar(&items);
    calendar.events[0].attendees = (0..50)
        .map(|index| companion::calendar::Attendee {
            id: format!("gardener-{index}"),
            name: format!("Gardener {index}"),
            address: format!("gardener{index}@contoso.example"),
            response: companion::calendar::Response::Accepted,
        })
        .collect();
    calendar.events[0].more_attendees = 1;
    ui.deliver(refreshed(calendar, live::Note::Stored)).unwrap();
    ui.set_view(calendar_ui::View::Agenda).unwrap();
    let grid = child(window.0, calendar_ui::GRID_ID);
    ui.select_event(
        calendar_ui::EVENT_ID,
        child(grid, calendar_ui::EVENT_ID),
        false,
    )
    .unwrap();
    for id in [124, 125] {
        assert!(visible(child(window.0, id)));
    }
    ui.scroll_by(10_000).unwrap();
    for id in [124, 125] {
        assert!(
            !visible(child(window.0, id)),
            "attendee footer must not overlap the header after scrolling away"
        );
    }
    ui.scroll_by(-10_000).unwrap();
    for id in [124, 125] {
        assert!(visible(child(window.0, id)));
    }
}

#[test]
fn attendee_overflow_focus_marks_the_label_without_a_full_width_border() {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;

    let _lock = ui_lock();
    for (dpi, dark, high) in [(96, false, false), (144, true, false), (192, false, true)] {
        let (window, mut ui) = expanded_details(50);
        ui.layout(450 * dpi / 96, 520 * dpi / 96, dpi).unwrap();
        let toggle = child(window.0, 124);
        for expanded in [false, true] {
            if expanded {
                activate_attendee_overflow(&mut ui, window.0);
            }
            let mut bounds = RECT::default();
            // SAFETY: Both windows belong to the fixture's UI thread.
            unsafe {
                assert_ne!(GetWindowRect(toggle, &raw mut bounds), 0);
                SetFocus(ptr::null_mut());
            }
            let mut origin = POINT {
                x: bounds.left,
                y: bounds.top,
            };
            // SAFETY: The live parent converts the fixture control's screen position.
            assert_ne!(unsafe { ScreenToClient(window.0, &raw mut origin) }, 0);
            let before = draw_details_theme(&ui, window.0, dpi, theme(dark, high));
            // SAFETY: The native overflow button belongs to this UI thread.
            unsafe {
                SetFocus(toggle);
                assert_eq!(GetFocus(), toggle);
            }
            let after = draw_details_theme(&ui, window.0, dpi, theme(dark, high));
            let scale = i32::try_from(dpi / 96).unwrap().max(1);
            let height = bounds.bottom - bounds.top;
            let width = bounds.right - bounds.left;
            let mut changed = 0;
            for y in origin.y - 3..origin.y + height + 3 {
                for x in origin.x - 3..origin.x + width + 3 {
                    if before.pixel(x, y) != after.pixel(x, y) {
                        assert!(
                            x >= origin.x
                                && x < origin.x + width / 2
                                && y >= origin.y + height - 6 * scale
                                && y < origin.y + height,
                            "focus must mark only the label, not frame the row at {dpi} DPI"
                        );
                        changed += 1;
                    }
                }
            }
            assert!(changed > 0, "keyboard focus must remain visible");
        }
    }
}

#[test]
fn attendee_overflow_reaches_the_last_person_in_agenda_and_search() {
    let _lock = ui_lock();
    for search in [false, true] {
        let (window, mut ui) = expanded_details(50);
        ui.close_card().unwrap();
        if search {
            let today = time::clock().unwrap().now.date;
            let event = wall_calendar(&[wall_event("details", "Garden planning", today, (8, 9))])
                .events
                .remove(0);
            type_query(&mut ui, "remote criteria");
            let generation = ui.search_generation();
            ui.deliver(live::Outcome::Search(
                generation,
                Ok(search_hits(&[(
                    "Garden planning",
                    event.utc_start,
                    event.utc_end,
                    Some("ical-details"),
                )])),
            ))
            .unwrap();
        } else {
            ui.set_view(calendar_ui::View::Agenda).unwrap();
        }
        let grid = child(window.0, calendar_ui::GRID_ID);
        ui.select_event(
            calendar_ui::EVENT_ID,
            child(grid, calendar_ui::EVENT_ID),
            false,
        )
        .unwrap();
        assert!(visible(child(window.0, 124)), "overflow in list mode");
        activate_attendee_overflow(&mut ui, window.0);
        ui.scroll_key(usize::from(VK_END)).unwrap();
        assert!(visible(child(window.0, 175)), "last person in list mode");
        activate_attendee_overflow(&mut ui, window.0);
        assert_eq!(text(child(window.0, 124)), "+44 more");
        assert!(!visible(child(window.0, 175)));
    }
}
