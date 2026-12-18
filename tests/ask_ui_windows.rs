#![cfg(windows)]
#![allow(
    dead_code,
    reason = "The fixture harness compiles the shared native shell"
)]
#![allow(unsafe_code)]

extern crate alloc;

#[path = r"..\src\ffi\ask_app.rs"]
mod ask_app;
#[path = r"..\src\ffi\ask_text.rs"]
mod ask_text;

macro_rules! window_test_support {
    () => {};
}

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    r"\tests\support\native_ui_modules.rs"
));

use window::App;
const APP: App = App::Ask;
type AppModule = ask_app::AskUi;

#[path = r"support\golden.rs"]
mod golden;
#[path = r"support\surface.rs"]
mod surface;
use surface::Surface;

use core::ptr;
use std::sync::Mutex;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GWL_STYLE, GetDlgItem, GetWindowLongPtrW, GetWindowTextLengthW,
    GetWindowTextW, SendMessageW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_VISIBLE,
};

static UI_TEST_LOCK: Mutex<()> = Mutex::new(());
include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    r"\tests\support\native_ui_fixture.rs"
));

#[cfg(feature = "ask")]
struct AskCaptureTheme {
    parent: HWND,
    colors: Box<(window::Theme, core::cell::Cell<bool>)>,
}

#[cfg(feature = "ask")]
impl Drop for AskCaptureTheme {
    fn drop(&mut self) {
        // SAFETY: Remove the synchronous fixture hook before its boxed data is released.
        unsafe {
            windows_sys::Win32::UI::Shell::RemoveWindowSubclass(
                self.parent,
                Some(ask_capture_colors),
                0x8093,
            );
        }
    }
}

#[cfg(feature = "ask")]
unsafe extern "system" fn ask_capture_colors(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    _: usize,
    data: usize,
) -> isize {
    use app::Module;
    // SAFETY: The guard keeps this boxed fixture alive until the hook is removed.
    let colors = unsafe { &*(data as *const (window::Theme, core::cell::Cell<bool>)) };
    if let Some(result) = ask_app::AskUi::control_color(message, wparam as _, colors.0) {
        match result {
            Ok(value) => return value,
            Err(_) => colors.1.set(true),
        }
    }
    // SAFETY: Continue the hidden test window's ordinary subclass chain.
    unsafe { windows_sys::Win32::UI::Shell::DefSubclassProc(hwnd, message, wparam, lparam) }
}

#[cfg(feature = "ask")]
fn ask_native_surface(ui: &ask_app::AskUi, parent: HWND, theme: window::Theme) -> Surface {
    ask_native_surface_at(ui, parent, theme, (720, 480), 96)
}

#[cfg(feature = "ask")]
fn ask_native_surface_at(
    ui: &ask_app::AskUi,
    parent: HWND,
    theme: window::Theme,
    size: (i32, i32),
    dpi: u32,
) -> Surface {
    use app::Module;
    use windows_sys::Win32::{
        Foundation::POINT,
        Graphics::Gdi::{IntersectClipRect, MapWindowPoints, RestoreDC, SaveDC, SetViewportOrgEx},
        UI::{
            Input::KeyboardAndMouse::SetFocus,
            Shell::SetWindowSubclass,
            WindowsAndMessaging::{
                GetWindowRect, PRF_CHILDREN, PRF_CLIENT, PRF_ERASEBKGND, PRF_NONCLIENT, WM_PRINT,
            },
        },
    };
    ui.fixture_theme(theme).unwrap();
    // Printer DCs have no edit HWND. Capture at rest so focus colors agree.
    // SAFETY: Only this test thread's hidden window can hold its keyboard focus.
    let focus = unsafe { SetFocus(core::ptr::null_mut()) };
    let surface = Surface::new(size.0, size.1);
    let mut renderer = com::Renderer::new(
        parent,
        dpi,
        u32::try_from(size.0).unwrap(),
        u32::try_from(size.1).unwrap(),
    )
    .unwrap();
    renderer
        .paint_dc(
            surface.dc,
            RECT {
                left: 0,
                top: 0,
                right: size.0,
                bottom: size.1,
            },
            palette::palette(theme).base,
            |canvas| ui.paint(canvas, theme, false),
        )
        .unwrap();
    let guard = AskCaptureTheme {
        parent,
        colors: Box::new((theme, core::cell::Cell::new(false))),
    };
    // SAFETY: Only this hidden test parent receives the fixture's theme hook.
    unsafe {
        assert_ne!(
            SetWindowSubclass(
                parent,
                Some(ask_capture_colors),
                0x8093,
                core::ptr::from_ref(&*guard.colors) as usize,
            ),
            0
        );
        for id in [
            0x8101, 0x8102, 0x8103, 0x8105, 0x8110, 0x8111, 0x8112, 0x8120, 0x8121, 0x8122, 0x8123,
            0x8124, 0x8125,
        ] {
            let control = child(parent, id);
            if !visible(control) {
                continue;
            }
            let mut bounds = RECT::default();
            assert_ne!(GetWindowRect(control, &raw mut bounds), 0);
            let mut origin = POINT {
                x: bounds.left,
                y: bounds.top,
            };
            MapWindowPoints(core::ptr::null_mut(), parent, &raw mut origin, 1);
            let saved = SaveDC(surface.dc);
            assert_ne!(saved, 0);
            assert_ne!(
                SetViewportOrgEx(surface.dc, origin.x, origin.y, core::ptr::null_mut()),
                0
            );
            IntersectClipRect(
                surface.dc,
                0,
                0,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
            );
            SendMessageW(
                control,
                WM_PRINT,
                surface.dc as usize,
                (PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND | PRF_CHILDREN) as isize,
            );
            assert_ne!(RestoreDC(surface.dc, saved), 0);
        }
    }
    assert!(
        !guard.colors.1.get(),
        "native control theme failed during capture"
    );
    // SAFETY: The captured hidden control still belongs to this test thread.
    unsafe { SetFocus(focus) };
    surface
}

#[cfg(feature = "ask")]
#[test]
fn ask_rich_text_formats_native_headings_tables_and_safe_source_text() {
    use app::{Input, Module};

    let _lock = ui_lock();
    let window = signed_out_parent(720, 480);
    let mut ui = ask_app::AskUi::create(window.0, 720, 480, 96).unwrap();
    ui.fixture_conversation().connect();
    ui.fixture_conversation().submit("Synthetic question");
    assert!(ui.fixture_conversation().begin());
    let answer: Result<companion::workiq::Reply, &'static str> = Ok(companion::workiq::Reply {
        text: "# Today\nYour **synthetic** meetings.\n\n| Time | Meeting |\n| --- | --- |\n| 09:00 | [Design review](https://example.com) |".into(),
        context: None,
    });
    ui.handle(Input::Message {
        message: 0x8000 + 0x82,
        wparam: 0,
        lparam: Box::into_raw(Box::new(answer)) as isize,
    })
    .unwrap();
    let content = text(child(window.0, 0x8105));
    assert!(content.contains("Today"));
    assert!(content.contains("synthetic"));
    assert!(content.contains("Design review [1]"));
    assert!(!content.contains("Sources"));
    assert!(!content.contains("https://"));
    assert_eq!(text(child(window.0, 0x8120)), "Show sources (1)");
    assert!(!content.contains("**"));
    assert!(!content.contains("| --- |"));
    for (name, dark, high) in [
        ("light", false, false),
        ("dark", true, false),
        ("contrast", false, true),
    ] {
        ask_native_surface(&ui, window.0, theme(dark, high)).write_png(
            &std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("ask-reply-{name}.png")),
        );
    }
    let native = ask_text::RichText::new(window.0, 0x8190).unwrap();
    native.set("# Today", 600).unwrap();
    assert!(native.fixture_first_word_is_bold().unwrap());
    native
        .set("{\\object\\objdata 1234} \u{1f331}", 600)
        .unwrap();
    assert!(text(native.control.0).contains("{\\object\\objdata 1234}"));
    let literal = "{\\rtf1\\b not formatting} https://example.com/a_b?q=one&b=two";
    native.set_plain(literal).unwrap();
    assert_eq!(text(native.control.0), literal);
}

#[cfg(feature = "ask")]
#[test]
fn ask_button_labels_survive_native_first_paint_and_answer_reset() {
    use app::{Input, Module};
    use windows_sys::Win32::{
        Foundation::POINT, Graphics::Gdi::MapWindowPoints, UI::WindowsAndMessaging::GetWindowRect,
    };

    let _lock = ui_lock();
    let window = signed_out_parent(720, 480);
    let mut ui = ask_app::AskUi::create(window.0, 720, 480, 96).unwrap();
    for answered in [false, true, false] {
        if answered {
            ui.fixture_conversation().connect();
            ui.fixture_conversation().submit("Synthetic question");
            assert!(ui.fixture_conversation().begin());
            let reply: Result<companion::workiq::Reply, &'static str> =
                Ok(companion::workiq::Reply {
                    text: "[Synthetic source](https://example.com)".into(),
                    context: None,
                });
            ui.handle(Input::Message {
                message: 0x8082,
                wparam: 0,
                lparam: Box::into_raw(Box::new(reply)) as isize,
            })
            .unwrap();
            #[cfg(feature = "native-auth")]
            ui.handle(Input::Message {
                message: 0x8083,
                wparam: 0,
                lparam: Box::into_raw(Box::new(Ok::<(), ()>(()))) as isize,
            })
            .unwrap();
        } else if text(child(window.0, 0x8105)).contains("Synthetic source") {
            ui.handle(Input::Command {
                id: 0x8103,
                notification: 0,
                control: child(window.0, 0x8103),
            })
            .unwrap();
        }
        assert_eq!(text(child(window.0, 0x8105)).is_empty(), !answered);
        for colors in [theme(false, false), theme(true, false), theme(false, true)] {
            // SAFETY: Compare offscreen frames with the same at-rest focus.
            let focus = unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(core::ptr::null_mut())
            };
            let actual = ask_native_surface(&ui, window.0, colors);
            let expected = paint_module(&ui, window.0, colors, (720, 480));
            // SAFETY: The original fixture control remains live.
            unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(focus) };
            for id in [0x8102, 0x8103, 0x8110, 0x8111, 0x8112, 0x8120] {
                let control = child(window.0, id);
                if !visible(control) {
                    continue;
                }
                let mut bounds = RECT::default();
                // SAFETY: Reads this fixture's live button bounds without pointer retention.
                let origin = unsafe {
                    assert_ne!(GetWindowRect(control, &raw mut bounds), 0);
                    let mut origin = POINT {
                        x: bounds.left,
                        y: bounds.top,
                    };
                    MapWindowPoints(core::ptr::null_mut(), window.0, &raw mut origin, 1);
                    origin
                };
                for y in origin.y + 3..origin.y + bounds.bottom - bounds.top - 3 {
                    for x in origin.x + 3..origin.x + bounds.right - bounds.left - 3 {
                        assert_eq!(
                            actual.pixel(x, y),
                            expected.pixel(x, y),
                            "button {id:x}, answered={answered}, ({x},{y})"
                        );
                    }
                }
            }
        }
    }
}

#[cfg(feature = "ask")]
#[test]
fn ask_sources_are_separate_explicit_exact_and_replaced_with_the_answer() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::Controls::{LVN_ITEMACTIVATE, NMHDR, NMITEMACTIVATE};
    let _lock = ui_lock();
    let window = signed_out_parent(720, 480);
    let mut ui = ask_app::AskUi::create(window.0, 720, 480, 96).unwrap();
    let click = |ui: &mut ask_app::AskUi, id| {
        ui.handle(Input::Command {
            id,
            notification: 0,
            control: child(window.0, id),
        })
        .unwrap();
    };
    let reply = |ui: &mut ask_app::AskUi, answer: &str| {
        ui.fixture_conversation().connect();
        ui.fixture_conversation().submit("Synthetic question");
        assert!(ui.fixture_conversation().begin());
        let reply: Result<companion::workiq::Reply, &'static str> = Ok(companion::workiq::Reply {
            text: answer.into(),
            context: None,
        });
        ui.handle(Input::Message {
            message: 0x8082,
            wparam: 0,
            lparam: Box::into_raw(Box::new(reply)) as isize,
        })
        .unwrap();
        #[cfg(feature = "native-auth")]
        ui.handle(Input::Message {
            message: 0x8083,
            wparam: 0,
            lparam: Box::into_raw(Box::new(Ok::<(), ()>(()))) as isize,
        })
        .unwrap();
    };
    let target = "https://example.com/report?a=one&b=two#part";
    reply(
        &mut ui,
        &format!("Read [Report & notes]({target}).\n\nSources\n[1] {target}"),
    );
    assert!(!text(child(window.0, 0x8105)).contains("https://"));
    assert!(!visible(child(window.0, 0x8121)));
    assert!(link::take_source_actions().is_empty());
    click(&mut ui, 0x8120);
    assert!(visible(child(window.0, 0x8121)));
    assert_eq!(text(child(window.0, 0x8120)), "Hide sources (1)");
    assert_source_panel_controls_and_capture(&ui, window.0);
    click(&mut ui, 0x8123);
    assert_eq!(text(child(window.0, 0x8125)), target);
    assert!(!visible(child(window.0, 0x8121)));
    assert_eq!(text(child(window.0, 0x8123)), "Back");
    click(&mut ui, 0x8124);
    click(&mut ui, 0x8123);
    let mut notification = NMITEMACTIVATE {
        hdr: NMHDR {
            hwndFrom: child(window.0, 0x8121),
            idFrom: 0x8121,
            code: LVN_ITEMACTIVATE,
        },
        iItem: 0,
        // SAFETY: Other notification fields are integer values or coordinates.
        ..unsafe { core::mem::zeroed() }
    };
    ui.handle(Input::Notify(&raw const notification.hdr))
        .unwrap();
    assert_eq!(
        link::take_source_actions(),
        vec![("copy", target.into()), ("open", target.into())]
    );
    click(&mut ui, 0x8121);
    assert_eq!(link::take_source_actions(), vec![("open", target.into())]);
    notification.iItem = -1;
    ui.handle(Input::Notify(&raw const notification.hdr))
        .unwrap();
    assert!(
        link::take_source_actions().is_empty(),
        "blank space is not a source"
    );
    paint_ask_dpi_themes(&mut ui, window.0);
    ui.handle(Input::Layout(720, 480, 96)).unwrap();
    link::fixture_source_failure(true);
    click(&mut ui, 0x8122);
    assert!(text(child(window.0, 0x8104)).contains("could not open"));
    link::fixture_source_failure(false);
    link::take_source_actions();
    reply(
        &mut ui,
        &format!("Read [Report & notes]({target}).\n\nSources\n[1] {target}"),
    );
    assert!(!text(child(window.0, 0x8104)).contains("could not open"));
    reply(&mut ui, "[Blocked](javascript:alert(1))");
    assert_eq!(text(child(window.0, 0x8123)), "Details");
    assert!(!visible(child(window.0, 0x8121)));
    click(&mut ui, 0x8120);
    click(&mut ui, 0x8122);
    assert!(text(child(window.0, 0x8104)).contains("valid HTTPS"));
    assert!(link::take_source_actions().is_empty());
    click(&mut ui, 0x8103);
    assert!(!visible(child(window.0, 0x8120)));
    assert_eq!(text(child(window.0, 0x8125)), "");
}

#[cfg(feature = "ask")]
fn assert_source_viewport(parent: HWND, minimum_answer: i32, maximum_list: i32) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::Controls::{
        LVM_GETCOLUMNWIDTH, LVM_GETEXTENDEDLISTVIEWSTYLE, LVS_EX_ONECLICKACTIVATE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetClientRect, GetWindowLongW, GetWindowRect, WS_HSCROLL,
    };
    let list = child(parent, 0x8121);
    let mut client = RECT::default();
    let mut list_bounds = RECT::default();
    let mut answer_bounds = RECT::default();
    // SAFETY: All queries inspect live controls owned by this test thread.
    unsafe {
        assert_ne!(GetClientRect(list, &raw mut client), 0);
        assert_ne!(GetWindowRect(list, &raw mut list_bounds), 0);
        assert_ne!(
            GetWindowRect(child(parent, 0x8105), &raw mut answer_bounds),
            0
        );
        let columns = SendMessageW(list, LVM_GETCOLUMNWIDTH, 0, 0)
            + SendMessageW(list, LVM_GETCOLUMNWIDTH, 1, 0);
        assert!(
            columns <= isize::try_from(client.right).unwrap(),
            "{columns} > {}",
            client.right
        );
        assert_eq!(
            GetWindowLongW(list, GWL_STYLE) & i32::try_from(WS_HSCROLL).unwrap(),
            0
        );
        assert_eq!(
            SendMessageW(list, LVM_GETEXTENDEDLISTVIEWSTYLE, 0, 0)
                & isize::try_from(LVS_EX_ONECLICKACTIVATE).unwrap(),
            0,
        );
    }
    assert!(answer_bounds.bottom - answer_bounds.top >= minimum_answer);
    assert!(answer_bounds.bottom < list_bounds.top);
    assert!(list_bounds.bottom - list_bounds.top <= maximum_list);
}

#[cfg(feature = "ask")]
#[test]
fn source_drawer_preserves_answer_space_and_fits_its_native_viewport() {
    use app::{Input, Module};
    use core::fmt::Write;
    let _lock = ui_lock();
    for (width, height, dpi) in [(540, 480, 96), (720, 480, 192), (900, 600, 144)] {
        let px = |value: u32| value * dpi / 96;
        let window = signed_out_parent(
            i32::try_from(px(width)).unwrap(),
            i32::try_from(px(height)).unwrap(),
        );
        let mut ui = ask_app::AskUi::create(window.0, px(width), px(height), dpi).unwrap();
        let mut answer = String::from(
            "# Project update\n\n**Ready:** the design review is complete.\n\n\
             - Confirm the next milestone.\n- Share the review notes.\n\nSources\n",
        );
        for index in 1..=12 {
            writeln!(
                answer,
                "[{index}] https://example.com/search?q=Project+{index}"
            )
            .unwrap();
        }
        ui.fixture_conversation().connect();
        // SAFETY: Sets only the hidden fixture's live question control.
        unsafe {
            assert_ne!(
                windows_sys::Win32::UI::WindowsAndMessaging::SetWindowTextW(
                    child(window.0, 0x8101),
                    windows_sys::w!("Summarize project updates"),
                ),
                0
            );
        }
        ui.fixture_conversation()
            .submit("Summarize project updates");
        assert!(ui.fixture_conversation().begin());
        let result: Result<companion::workiq::Reply, &'static str> = Ok(companion::workiq::Reply {
            text: answer,
            context: None,
        });
        ui.handle(Input::Message {
            message: 0x8082,
            wparam: 0,
            lparam: Box::into_raw(Box::new(result)) as isize,
        })
        .unwrap();
        #[cfg(feature = "native-auth")]
        ui.handle(Input::Message {
            message: 0x8083,
            wparam: 0,
            lparam: Box::into_raw(Box::new(Ok::<(), ()>(()))) as isize,
        })
        .unwrap();
        ui.handle(Input::Command {
            id: 0x8120,
            notification: 0,
            control: child(window.0, 0x8120),
        })
        .unwrap();
        assert_source_viewport(
            window.0,
            i32::try_from(px(110)).unwrap(),
            i32::try_from(px(112)).unwrap(),
        );
        for (name, dark, high) in [
            ("light", false, false),
            ("dark", true, false),
            ("contrast", false, true),
        ] {
            ask_native_surface_at(
                &ui,
                window.0,
                theme(dark, high),
                (
                    i32::try_from(px(width)).unwrap(),
                    i32::try_from(px(height)).unwrap(),
                ),
                dpi,
            )
            .write_png(
                &std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
                    .join(format!("ask-source-design-{width}-{dpi}-{name}.png")),
            );
        }
    }
}

#[cfg(all(feature = "ask", feature = "native-auth"))]
#[path = r"..\src\ffi\workiq_http.rs"]
mod workiq_http;

#[cfg(feature = "ask")]
fn assert_source_panel_controls_and_capture(ui: &ask_app::AskUi, parent: HWND) {
    // SAFETY: Reads the native tab order of this hidden test parent.
    unsafe {
        assert_eq!(
            windows_sys::Win32::UI::WindowsAndMessaging::GetNextDlgTabItem(
                parent,
                child(parent, 0x8120),
                0,
            ),
            child(parent, 0x8121),
        );
    }
    let mut row_text = [0_u16; 256];
    let mut row = windows_sys::Win32::UI::Controls::LVITEMW {
        pszText: row_text.as_mut_ptr(),
        cchTextMax: 256,
        // SAFETY: Other fields are scalar values or optional null pointers.
        ..unsafe { core::mem::zeroed() }
    };
    // SAFETY: The synchronous list query writes only to the advertised text buffer.
    let length = unsafe {
        SendMessageW(
            child(parent, 0x8121),
            windows_sys::Win32::UI::Controls::LVM_GETITEMTEXTW,
            0,
            &raw mut row as isize,
        )
    };
    assert_eq!(
        String::from_utf16(&row_text[..usize::try_from(length).unwrap()]).unwrap(),
        "[1] Report & notes",
    );
    row.iSubItem = 1;
    // SAFETY: The second native subitem uses the same correctly sized output buffer.
    let length = unsafe {
        SendMessageW(
            child(parent, 0x8121),
            windows_sys::Win32::UI::Controls::LVM_GETITEMTEXTW,
            0,
            &raw mut row as isize,
        )
    };
    assert_eq!(
        String::from_utf16(&row_text[..usize::try_from(length).unwrap()]).unwrap(),
        "example.com",
    );
    for (name, dark, high) in [
        ("light", false, false),
        ("dark", true, false),
        ("contrast", false, true),
    ] {
        ask_native_surface(ui, parent, theme(dark, high)).write_png(
            &std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("ask-sources-{name}.png")),
        );
    }
}

#[cfg(all(feature = "ask", not(feature = "native-auth")))]
#[test]
fn ask_skeleton_controls_validate_reset_and_render_without_a_service() {
    use app::{Input, Module};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BN_CLICKED, BN_KILLFOCUS, BN_SETFOCUS, EN_KILLFOCUS, EN_SETFOCUS, GetNextDlgTabItem,
        SetWindowTextW,
    };

    let _lock = ui_lock();
    let window = signed_out_parent(720, 480);
    let mut ui = ask_app::AskUi::create(window.0, 720, 480, 96).unwrap();
    let prompt = child(window.0, 0x8101);
    let ask = child(window.0, 0x8102);
    let new = child(window.0, 0x8103);
    let status = child(window.0, 0x8104);
    assert_eq!(text(child(window.0, 0x8100)), "Ask about your work");
    assert_eq!(ui.initial_focus(), prompt);
    // SAFETY: Reads tab order from children of the hidden test window.
    unsafe {
        assert_eq!(GetNextDlgTabItem(window.0, prompt, 0), ask);
        assert_eq!(GetNextDlgTabItem(window.0, ask, 0), child(window.0, 0x8110));
        assert_eq!(
            GetNextDlgTabItem(window.0, child(window.0, 0x8110), 0),
            child(window.0, 0x8111)
        );
        assert_eq!(
            GetNextDlgTabItem(window.0, child(window.0, 0x8111), 0),
            child(window.0, 0x8112)
        );
        assert_eq!(
            GetNextDlgTabItem(window.0, child(window.0, 0x8112), 0),
            prompt
        );
    }
    let command = |id, control| Input::Command {
        id,
        notification: BN_CLICKED,
        control,
    };
    for (id, control, notification) in [
        (0x8101, prompt, EN_SETFOCUS),
        (0x8101, prompt, EN_KILLFOCUS),
        (0x8102, ask, BN_SETFOCUS),
        (0x8102, ask, BN_KILLFOCUS),
        (0x8103, new, BN_SETFOCUS),
        (0x8103, new, BN_KILLFOCUS),
    ] {
        // Win32 can discard hidden-window invalid regions. Observe requests
        // at the shared redraw boundary without opening a visible window.
        let before = chrome::REDRAW_REQUESTS.with(core::cell::Cell::get);
        ui.handle(Input::Command {
            id,
            notification,
            control,
        })
        .unwrap();
        assert_eq!(
            chrome::REDRAW_REQUESTS.with(core::cell::Cell::get),
            before + 1,
            "Ask must redraw when keyboard focus changes"
        );
    }
    ui.handle(command(0x8102, ask)).unwrap();
    assert_eq!(text(status), "Enter a question first");
    for (id, expected) in [
        (0x8110, "What meetings do I have today?"),
        (0x8111, "Summarize recent discussions about project risks"),
        (0x8112, "Help me draft a team update about my recent work"),
    ] {
        ui.handle(command(id, child(window.0, id))).unwrap();
        assert_eq!(text(prompt), expected);
        assert_eq!(text(status), "Enter a question first");
        assert!(ui.fixture_conversation().prompt().is_empty());
    }
    // SAFETY: Writes synthetic input to this thread's live edit control.
    unsafe { SetWindowTextW(prompt, windows_sys::w!("What is on my calendar?")) };
    // Enter from the focused prompt uses the same dispatch as the Ask button.
    ui.handle(command(0x8101, prompt)).unwrap();
    assert_eq!(text(status), "Work IQ is not connected");
    assert_eq!(text(prompt), "What is on my calendar?");
    ui.handle(command(0x8103, new)).unwrap();
    assert_eq!(text(prompt), "");
    assert_eq!(text(status), "Work IQ is not connected");
    for (name, dark, high) in [
        ("light", false, false),
        ("dark", true, false),
        ("contrast", false, true),
    ] {
        ask_native_surface(&ui, window.0, theme(dark, high)).write_png(
            &std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("ask-welcome-{name}.png")),
        );
    }

    paint_ask_dpi_themes(&mut ui, window.0);
    drop(ui);
    assert!(find(window.0, 0x8101).is_null());
}

fn paint_ask_dpi_themes(ui: &mut ask_app::AskUi, parent: HWND) {
    use app::{Input, Module};

    for dpi in [96_u32, 144, 192] {
        let width = 720 * dpi / 96;
        let height = 480 * dpi / 96;
        ui.handle(Input::Layout(width, height, dpi)).unwrap();
        for (dark, high) in [(false, false), (true, false), (false, true)] {
            let theme = theme(dark, high);
            ui.fixture_theme(theme).unwrap();
            let surface = Surface::new(
                i32::try_from(width).unwrap(),
                i32::try_from(height).unwrap(),
            );
            let mut renderer = com::Renderer::new(parent, dpi, width, height).unwrap();
            let bounds = RECT {
                left: 0,
                top: 0,
                right: i32::try_from(width).unwrap(),
                bottom: i32::try_from(height).unwrap(),
            };
            renderer
                .paint_dc(surface.dc, bounds, palette::palette(theme).base, |canvas| {
                    ui.paint(canvas, theme, false);
                })
                .unwrap();
        }
    }
}

#[cfg(feature = "ask")]
#[test]
fn ask_completed_worker_answer_is_accessible_and_new_conversation_clears_it() {
    use app::{Input, Module};
    use companion::{ask::Status, workiq::Reply};
    use windows_sys::Win32::UI::WindowsAndMessaging::{BN_CLICKED, WM_APP};
    let _lock = ui_lock();
    let window = signed_out_parent(720, 480);
    let mut ui = ask_app::AskUi::create(window.0, 720, 480, 96).unwrap();
    ui.fixture_conversation().connect();
    // SAFETY: Writes synthetic text to the hidden window's live edit control.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SetWindowTextW(
            child(window.0, 0x8101),
            windows_sys::w!("Synthetic question"),
        );
    }
    ui.fixture_conversation().submit("Synthetic question");
    assert!(ui.fixture_conversation().begin());
    ui.handle(Input::Command {
        id: 0x8102,
        notification: BN_CLICKED,
        control: child(window.0, 0x8102),
    })
    .unwrap();
    assert_eq!(ui.fixture_conversation().status(), Status::Busy);
    ui.handle(Input::Command {
        id: 0x8110,
        notification: BN_CLICKED,
        control: child(window.0, 0x8110),
    })
    .unwrap();
    assert_eq!(text(child(window.0, 0x8101)), "Synthetic question");
    assert!(
        !ui.clear_search().unwrap(),
        "Escape must still reach shell dismissal while busy"
    );
    let result: Result<Reply, &'static str> = Ok(Reply {
        text: "Synthetic answer.\r\nSource: https://example.com".into(),
        context: Some("synthetic-context".into()),
    });
    let message = WM_APP + 0x82;
    assert!(ask_app::AskUi::handles(message, 0));
    ui.handle(Input::Message {
        message,
        wparam: 0,
        lparam: alloc::boxed::Box::into_raw(alloc::boxed::Box::new(result)) as isize,
    })
    .unwrap();
    assert_eq!(
        text(child(window.0, 0x8105)),
        "Synthetic answer.\r\nSource: https://example.com"
    );
    #[cfg(feature = "native-auth")]
    {
        assert!(ui.retain_on_dismiss());
        ui.handle(Input::Message {
            message: WM_APP + 0x83,
            wparam: 0,
            lparam: Box::into_raw(Box::new(Ok::<(), ()>(()))) as isize,
        })
        .unwrap();
    }
    assert_eq!(text(child(window.0, 0x8104)), "Work IQ answered");
    assert!(!visible(child(window.0, 0x8110)));
    assert!(visible(child(window.0, 0x8105)));
    ui.handle(Input::Command {
        id: 0x8103,
        notification: BN_CLICKED,
        control: child(window.0, 0x8103),
    })
    .unwrap();
    assert_eq!(text(child(window.0, 0x8105)), "");
    assert_eq!(ui.fixture_conversation().context(), None);
    assert!(visible(child(window.0, 0x8110)));
    assert!(!visible(child(window.0, 0x8105)));
}

#[cfg(all(feature = "ask", feature = "native-auth"))]
#[test]
fn ask_notification_failure_preserves_answer_and_duplicate_results_do_not_retry() {
    use app::{Input, Module};
    use companion::workiq::Reply;
    use windows_sys::Win32::UI::WindowsAndMessaging::{BN_CLICKED, WM_APP};

    let _lock = ui_lock();
    let window = signed_out_parent(720, 480);
    let mut ui = ask_app::AskUi::create(window.0, 720, 480, 96).unwrap();
    ui.fixture_conversation().submit("Synthetic task");
    assert!(ui.fixture_conversation().begin());
    assert!(ui.retain_on_dismiss());
    for result in [
        Ok(Reply {
            text: "Synthetic answer".into(),
            context: Some("synthetic-context".into()),
        }),
        Err("Duplicate result must not replace the answer"),
    ] {
        ui.handle(Input::Message {
            message: WM_APP + 0x82,
            wparam: 0,
            lparam: Box::into_raw(Box::new(result)) as isize,
        })
        .unwrap();
    }
    ui.handle(Input::Command {
        id: 0x8103,
        notification: BN_CLICKED,
        control: child(window.0, 0x8103),
    })
    .unwrap();
    assert!(ui.retain_on_dismiss(), "delivery is still pending");
    assert_eq!(text(child(window.0, 0x8105)), "Synthetic answer");
    for delivered in [Err::<(), ()>(()), Ok(())] {
        ui.handle(Input::Message {
            message: WM_APP + 0x83,
            wparam: 0,
            lparam: Box::into_raw(Box::new(delivered)) as isize,
        })
        .unwrap();
    }
    assert_eq!(text(child(window.0, 0x8105)), "Synthetic answer");
    assert_eq!(
        ui.fixture_conversation().context(),
        Some("synthetic-context")
    );
    assert!(text(child(window.0, 0x8104)).contains("notification unavailable"));
    assert!(!ui.retain_on_dismiss());
    ui.handle(Input::Command {
        id: 0x8103,
        notification: BN_CLICKED,
        control: child(window.0, 0x8103),
    })
    .unwrap();
    assert_eq!(text(child(window.0, 0x8105)), "");
}
