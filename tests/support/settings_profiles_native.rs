use super::*;
use windows_sys::Win32::Graphics::Gdi::DT_NOPREFIX;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_CHECKBOX, BS_PUSHBUTTON, BS_TYPEMASK, GWL_STYLE, WS_VSCROLL,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Profile {
    Files,
    Calendar,
    People,
}

impl Profile {
    pub(super) const fn definition(self) -> &'static settings::Definition {
        match self {
            Self::Files => &settings::FILES,
            Self::Calendar => &settings::CALENDAR,
            Self::People => &settings::PEOPLE,
        }
    }

    pub(super) const fn pin(self) -> u32 {
        if matches!(self, Self::People) { 4 } else { 5 }
    }

    pub(super) fn items(self) -> Vec<(u32, String, bool)> {
        let items = match self {
            Self::Calendar => vec![
                (1, "Open Outlook calendar", true),
                (6, "New event", true),
                (2, "Go to today", false),
                taskbar_pin::menu_item(5),
                (4, "People cache settings", true),
                (3, "Quit Calendar", true),
            ],
            Self::People => vec![
                (1, "Open People in Outlook on the web", true),
                taskbar_pin::menu_item(4),
                (3, "People cache settings", true),
                (2, "Quit People", true),
            ],
            Self::Files => unreachable!("Files uses its real app adapter"),
        };
        items
            .into_iter()
            .map(|(id, text, enabled)| (id, text.to_string(), enabled))
            .collect()
    }
}

type Case = (u32, bool, u32, taskbar_pin::Pin, bool, bool);

pub(super) const fn cases(render_only: bool) -> &'static [Case] {
    use taskbar_pin::Pin::{Pinned, Unknown, Unpinned};
    if render_only {
        &[
            (96, false, 4, Unpinned, false, true),
            (96, false, 4, Pinned, false, true),
            (96, false, 4, Unknown, false, false),
            (144, false, 4, Unpinned, false, true),
            (192, false, 4, Unpinned, false, true),
            (192, true, 4, Unpinned, false, true),
        ]
    } else {
        &[
            (96, false, 0, Unpinned, false, true),
            (144, false, 0, Unpinned, false, true),
            (192, true, 0, Unpinned, false, true),
            (96, false, 1, Unpinned, false, true),
            (96, false, 3, Unpinned, false, true),
            (96, false, 2, Unpinned, false, true),
            (96, false, 2, Pinned, false, true),
        ]
    }
}

fn bounds(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: The bounded native inspection runs before the synthetic control is destroyed.
    unsafe { GetWindowRect(hwnd, &raw mut rect) };
    rect
}

fn font(hwnd: HWND) -> Option<LOGFONTW> {
    let mut result = LOGFONTW::default();
    let size = i32::try_from(size_of::<LOGFONTW>()).unwrap();
    // SAFETY: The live control's owned font is read into a complete LOGFONTW.
    let read = unsafe {
        GetObjectW(
            SendMessageW(hwnd, WM_GETFONT, 0, 0) as *mut _,
            size,
            (&raw mut result).cast(),
        )
    };
    (read == size).then_some(result)
}

fn label_width(hwnd: HWND) -> Option<i32> {
    let text = chrome::name(&caption(hwnd));
    let mut rect = RECT::default();
    // SAFETY: The control and its font stay live during this bounded measurement.
    unsafe {
        let dc = GetDC(hwnd);
        if dc.is_null() {
            return None;
        }
        let previous = SelectObject(dc, SendMessageW(hwnd, WM_GETFONT, 0, 0) as *mut _);
        let height = DrawTextW(
            dc,
            text.as_ptr(),
            i32::try_from(text.len() - 1).unwrap(),
            &raw mut rect,
            DT_CALCRECT | DT_NOPREFIX,
        );
        SelectObject(dc, previous);
        ReleaseDC(hwnd, dc);
        (height > 0).then_some(rect.right)
    }
}

pub(super) fn inspect_layout(panel: HWND, observation: &Observation) {
    let profile = observation.profile;
    let title = if profile == Profile::Calendar {
        "Calendar settings"
    } else {
        "People settings"
    };
    let expected = profile.items();
    let mut ids = Vec::new();
    let mut heading = ptr::null_mut();
    // SAFETY: Native children stay live throughout this synchronous inspection.
    let mut child = unsafe { GetWindow(panel, GW_CHILD) };
    while !child.is_null() {
        let label = caption(child);
        let id = unsafe { GetDlgCtrlID(child) };
        fail(
            observation,
            !label.to_ascii_lowercase().contains("work iq"),
            1,
        );
        if id > 100 {
            ids.push(id);
            let mut class = [0; 32];
            let length = unsafe { GetClassNameW(child, class.as_mut_ptr(), 32) };
            fail(
                observation,
                String::from_utf16_lossy(&class[..usize::try_from(length).unwrap_or(0)])
                    == "Button",
                2,
            );
        } else {
            fail(observation, label == title, 4);
            heading = child;
        }
        child = unsafe { GetWindow(child, GW_HWNDNEXT) };
    }
    ids.sort_unstable();
    let mut expected_ids: Vec<_> = expected
        .iter()
        .map(|(id, _, _)| i32::try_from((id & !chrome::CHECKED) + 100).unwrap())
        .collect();
    expected_ids.sort_unstable();
    fail(
        observation,
        ids == expected_ids && caption(panel) == title && !heading.is_null(),
        8,
    );
    let scale = |value| chrome::scale(value, observation.dpi).unwrap();
    inspect_controls(panel, heading, observation, &expected);
    inspect_command_column(panel, heading, observation);
    fail(
        observation,
        font(heading).is_some_and(|font| font.lfHeight == -scale(16) && font.lfWeight == 600),
        256,
    );
    let pin = unsafe { GetDlgItem(panel, i32::try_from(profile.pin() + 100).unwrap()) };
    fail(
        observation,
        unsafe { SendMessageW(pin, BM_GETCHECK, 0, 0) }
            == isize::from(observation.pin == taskbar_pin::Pin::Pinned),
        512,
    );
    if profile == Profile::Calendar {
        let primary: Vec<_> = [101, 106, 102]
            .map(|id| bounds(unsafe { GetDlgItem(panel, id) }))
            .into_iter()
            .collect();
        fail(
            observation,
            primary
                .windows(2)
                .all(|pair| pair[0].right == pair[1].right && pair[0].bottom < pair[1].top),
            1024,
        );
    }
    let rect = bounds(panel);
    fail(
        observation,
        rect.left >= observation.area.left
            && rect.top >= observation.area.top
            && rect.right <= observation.area.right
            && rect.bottom <= observation.area.bottom,
        2048,
    );
    let scroll =
        unsafe { GetWindowLongPtrW(panel, GWL_STYLE) } & isize::try_from(WS_VSCROLL).unwrap() != 0;
    fail(observation, scroll == observation.small, 4096);
    observation.inspected.set(true);
}

fn inspect_command_column(panel: HWND, heading: HWND, observation: &Observation) {
    let scale = |value| chrome::scale(value, observation.dpi).unwrap();
    // SAFETY: These synthetic controls stay live throughout inspection.
    let (primary, maintenance) = unsafe {
        (
            GetDlgItem(panel, 101),
            GetDlgItem(
                panel,
                if observation.profile == Profile::Calendar {
                    104
                } else {
                    103
                },
            ),
        )
    };
    let column = bounds(heading);
    fail(
        observation,
        bounds(primary).right == column.right && bounds(maintenance).right == column.right,
        16384,
    );
    if !observation.small {
        fail(
            observation,
            label_width(primary)
                .is_some_and(|width| column.right - column.left == width + scale(20)),
            32768,
        );
        let mut client = RECT::default();
        let mut column = column;
        // SAFETY: Both rectangles are writable; the live dialog owns the heading.
        unsafe {
            GetClientRect(panel, &raw mut client);
            windows_sys::Win32::Graphics::Gdi::MapWindowPoints(
                ptr::null_mut(),
                panel,
                (&raw mut column).cast(),
                2,
            );
        }
        fail(observation, client.right - column.right == scale(16), 65536);
    }
}

fn inspect_controls(
    panel: HWND,
    heading: HWND,
    observation: &Observation,
    expected: &[(u32, String, bool)],
) {
    let profile = observation.profile;
    let scale = |value| chrome::scale(value, observation.dpi).unwrap();
    for (command, label, enabled) in expected {
        let id = command & !chrome::CHECKED;
        let control = unsafe { GetDlgItem(panel, i32::try_from(id + 100).unwrap()) };
        let style = unsafe { GetWindowLongPtrW(control, GWL_STYLE) };
        let is_pin = id == profile.pin();
        fail(
            observation,
            caption(control) == *label && (unsafe { IsWindowEnabled(control) } != 0) == *enabled,
            16,
        );
        fail(
            observation,
            style & isize::try_from(BS_TYPEMASK).unwrap()
                == if is_pin {
                    isize::try_from(BS_CHECKBOX).unwrap()
                } else {
                    isize::try_from(BS_PUSHBUTTON).unwrap()
                },
            32,
        );
        let body = is_pin || id == 1 || (profile == Profile::Calendar && matches!(id, 2 | 6));
        fail(
            observation,
            font(control).is_some_and(|font| {
                font.lfHeight == -scale(if body { 14 } else { 12 }) && font.lfWeight == 400
            }),
            64,
        );
        fail(
            observation,
            bounds(control).left == bounds(heading).left,
            128,
        );
    }
}

pub(super) fn inspect_manual_pin(panel: HWND, observation: &Observation) {
    let pin = unsafe {
        GetDlgItem(
            panel,
            i32::try_from(observation.profile.pin() + 100).unwrap(),
        )
    };
    let before = unsafe { SendMessageW(pin, BM_GETCHECK, 0, 0) };
    // SAFETY: Exercise the synthetic manual checkbox without calling the shell pin adapter.
    unsafe { SendMessageW(pin, BM_CLICK, 0, 0) };
    fail(
        observation,
        unsafe { SendMessageW(pin, BM_GETCHECK, 0, 0) } == before,
        8192,
    );
}

pub(super) fn input(panel: HWND, observation: &Observation, stage: u32) {
    match (observation.mode, stage) {
        (0, 0) => fail(observation, key(VK_ESCAPE), 0x4000),
        (1, 0) => fail(observation, key(VK_RETURN), 0x4000),
        (3, 0) => fail(observation, key(VK_TAB), 0x4000),
        (3, 1) if observation.profile == Profile::Calendar => {
            fail(
                observation,
                unsafe { GetDlgCtrlID(GetFocus()) } == 106,
                0x4000,
            );
            fail(observation, key(VK_TAB), 0x4000);
        }
        (3, 1 | 2) => {
            fail(
                observation,
                unsafe { GetDlgCtrlID(GetFocus()) }
                    == i32::try_from(observation.profile.pin() + 100).unwrap(),
                0x4000,
            );
            fail(observation, key(VK_SPACE), 0x4000);
        }
        _ => {
            // SAFETY: End a failed native-input sequence promptly, without touching live apps.
            unsafe { PostMessageW(panel, WM_CLOSE, 0, 0) };
            fail(observation, false, 0x4000);
        }
    }
}

#[test]
fn native_calendar_settings_rendering_and_layout() {
    run_private(
        "window::files_settings::profiles::native_calendar_settings_rendering_and_layout",
        "COMPANION_CALENDAR_SETTINGS_RENDER_CHILD",
        true,
        |render_only| exercise_profile(render_only, Profile::Calendar),
    );
}

#[test]
fn native_calendar_settings_keyboard_mouse_and_lifecycle() {
    run_private(
        "window::files_settings::profiles::native_calendar_settings_keyboard_mouse_and_lifecycle",
        "COMPANION_CALENDAR_SETTINGS_INPUT_CHILD",
        false,
        |render_only| exercise_profile(render_only, Profile::Calendar),
    );
}

#[test]
fn native_people_settings_rendering_and_layout() {
    run_private(
        "window::files_settings::profiles::native_people_settings_rendering_and_layout",
        "COMPANION_PEOPLE_SETTINGS_RENDER_CHILD",
        true,
        |render_only| exercise_profile(render_only, Profile::People),
    );
}

#[test]
fn native_people_settings_keyboard_mouse_and_lifecycle() {
    run_private(
        "window::files_settings::profiles::native_people_settings_keyboard_mouse_and_lifecycle",
        "COMPANION_PEOPLE_SETTINGS_INPUT_CHILD",
        false,
        |render_only| exercise_profile(render_only, Profile::People),
    );
}
