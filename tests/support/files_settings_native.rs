use super::*;
use crate::{app::Module, files_app, settings, taskbar_pin};
use std::{
    cell::Cell,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, COLOR_3DFACE, CreateCompatibleDC, CreateDIBSection,
        DIB_RGB_COLORS, DT_CALCRECT, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, FillRect,
        GdiFlush, GetDC, GetObjectW, GetSysColorBrush, LOGFONTW, ReleaseDC, SelectObject,
    },
    System::Threading::{
        CreateMutexW, GetCurrentThreadId, ReleaseMutex, WaitForSingleObject,
    },
    UI::{
        Controls::{LIF_ITEMINDEX, LIF_STATE, LIS_FOCUSED, LITEM, LM_SETITEM},
        Input::KeyboardAndMouse::{
            GetFocus, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, IsWindowEnabled, KEYBDINPUT,
            KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, SendInput,
            VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB,
        },
        WindowsAndMessaging::{
            BM_CLICK, BM_GETCHECK, DefWindowProcW, GW_CHILD, GW_HWNDNEXT, GetClassNameW,
            GetClientRect, GetDlgCtrlID, GetDlgItem, GetLastActivePopup, GetWindow, GetWindowRect,
            GetWindowTextW, PM_REMOVE, PeekMessageW, RegisterClassW, SW_SHOW, SendMessageW,
            SetCursorPos, WM_GETFONT, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_PRINTCLIENT,
            WM_QUIT, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE, WindowFromPoint,
        },
    },
};

mod profiles {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        r"\tests\support\settings_profiles_native.rs"
    ));
}
use profiles::Profile;

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateDesktopW(
        name: *const u16,
        device: *const u16,
        mode: *const core::ffi::c_void,
        flags: u32,
        access: u32,
        security: *const core::ffi::c_void,
    ) -> HANDLE;
    fn GetThreadDesktop(thread: u32) -> HANDLE;
    fn SetThreadDesktop(desktop: HANDLE) -> i32;
    fn CloseDesktop(desktop: HANDLE) -> i32;
    fn OpenInputDesktop(flags: u32, inherit: i32, access: u32) -> HANDLE;
    fn SwitchDesktop(desktop: HANDLE) -> i32;
}

struct Desktop {
    original: HANDLE,
    input: HANDLE,
    private: HANDLE,
    _input_lock: Option<InputLock>,
}

struct NativeWindow(HWND);

struct InputLock(HANDLE);

impl InputLock {
    fn acquire() -> Self {
        const TIMEOUT_MS: u32 = 120_000;
        // SAFETY: The mutex name is static, and default security attributes
        // allow only processes in this logon session to coordinate test input.
        let handle = unsafe {
            CreateMutexW(
                ptr::null(),
                0,
                windows_sys::w!("Local\\OpenCompanion_NativeSettingsInput_v1"),
            )
        };
        assert!(
            !handle.is_null(),
            "CreateMutexW for native settings input: {}",
            std::io::Error::last_os_error()
        );
        // SAFETY: The live mutex handle is closed if this thread cannot acquire it.
        match unsafe { WaitForSingleObject(handle, TIMEOUT_MS) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Self(handle),
            result => {
                unsafe { CloseHandle(handle) };
                panic!("WaitForSingleObject for native settings input returned {result:#x}");
            }
        }
    }
}

impl Drop for InputLock {
    fn drop(&mut self) {
        // SAFETY: This test thread acquired the mutex and releases it once.
        unsafe {
            let released = ReleaseMutex(self.0);
            let error = std::io::Error::last_os_error();
            CloseHandle(self.0);
            assert_ne!(
                released,
                0,
                "ReleaseMutex for native settings input: {error}"
            );
        }
    }
}

impl Drop for NativeWindow {
    fn drop(&mut self) {
        OBSERVATION.with(|slot| slot.set(ptr::null()));
        // SAFETY: Release synthetic windows before their stack-owned state.
        unsafe {
            KillTimer(self.0, 0x169);
            if windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(self.0) != 0 {
                DestroyWindow(self.0);
            }
        }
    }
}

impl Desktop {
    fn new(activate: bool) -> Self {
        let input_lock = activate.then(InputLock::acquire);
        let name = chrome::name(&format!("FilesSettings-{}", std::process::id()));
        // SAFETY: Create and activate only this process's synthetic desktop.
        unsafe {
            let original = GetThreadDesktop(GetCurrentThreadId());
            let input = if activate {
                OpenInputDesktop(0, 0, 0x100)
            } else {
                ptr::null_mut()
            };
            if activate {
                assert!(
                    !input.is_null(),
                    "OpenInputDesktop: {}",
                    std::io::Error::last_os_error()
                );
            }
            let private = CreateDesktopW(
                name.as_ptr(),
                ptr::null(),
                ptr::null(),
                0,
                0x1ff,
                ptr::null(),
            );
            assert!(
                !private.is_null(),
                "CreateDesktopW: {}",
                std::io::Error::last_os_error()
            );
            let desktop = Self {
                original,
                input,
                private,
                _input_lock: input_lock,
            };
            assert_ne!(SetThreadDesktop(private), 0);
            if activate {
                assert_ne!(
                    SwitchDesktop(private),
                    0,
                    "SwitchDesktop: {}",
                    std::io::Error::last_os_error()
                );
            }
            desktop
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        // SAFETY: All synthetic windows are gone. Restore the original input desktop.
        unsafe {
            if !self.input.is_null() {
                SwitchDesktop(self.input);
            }
            SetThreadDesktop(self.original);
            CloseDesktop(self.private);
            if !self.input.is_null() {
                CloseDesktop(self.input);
            }
        }
    }
}

thread_local! {
    static OBSERVATION: Cell<*const Observation> = const { Cell::new(ptr::null()) };
    static MOUSE_CLICKS: Cell<u32> = const { Cell::new(0) };
}

struct Observation {
    profile: Profile,
    owner: HWND,
    outside: HWND,
    mode: u32,
    dpi: u32,
    small: bool,
    desktop: bool,
    pin: taskbar_pin::Pin,
    pin_allowed: bool,
    area: RECT,
    stage: Cell<u32>,
    ticks: Cell<u32>,
    failures: Cell<u32>,
    inspected: Cell<bool>,
}

fn fail(observation: &Observation, condition: bool, bit: u32) {
    if !condition {
        observation.failures.set(observation.failures.get() | bit);
    }
}

fn keyboard(keys: &[(u16, bool)]) -> bool {
    let input: Vec<_> = keys
        .iter()
        .map(|(key, up)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: *key,
                    dwFlags: if *up { KEYEVENTF_KEYUP } else { 0 },
                    ..Default::default()
                },
            },
        })
        .collect();
    // SAFETY: The input array is initialized and targets only the active synthetic desktop.
    (unsafe {
        SendInput(
            u32::try_from(input.len()).unwrap(),
            input.as_ptr(),
            i32::try_from(size_of::<INPUT>()).unwrap(),
        )
    }) == u32::try_from(input.len()).unwrap()
}

fn key(key: u16) -> bool {
    keyboard(&[(key, false), (key, true)])
}

fn caption(hwnd: HWND) -> String {
    let mut text = [0; 512];
    // SAFETY: The bounded output buffer receives native control text.
    let count =
        unsafe { GetWindowTextW(hwnd, text.as_mut_ptr(), i32::try_from(text.len()).unwrap()) };
    String::from_utf16_lossy(&text[..usize::try_from(count).unwrap_or(0)])
}

fn notice_renders_ink(hwnd: HWND) -> bool {
    let mut rect = RECT::default();
    // SAFETY: The synthetic native static control is live on this UI thread.
    if unsafe { GetClientRect(hwnd, &raw mut rect) } == 0
        || !(1..=4096).contains(&rect.right)
        || !(1..=4096).contains(&rect.bottom)
    {
        return false;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(size_of::<BITMAPINFOHEADER>()).unwrap(),
            biWidth: rect.right,
            biHeight: -rect.bottom,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: This test owns the memory DC and bounded DIB, and restores/releases
    // each GDI object before returning. WM_PRINTCLIENT paints the real static.
    unsafe {
        let dc = CreateCompatibleDC(ptr::null_mut());
        if dc.is_null() {
            return false;
        }
        let mut pixels = ptr::null_mut();
        let bitmap = CreateDIBSection(
            dc,
            &raw const info,
            DIB_RGB_COLORS,
            &raw mut pixels,
            ptr::null_mut(),
            0,
        );
        if bitmap.is_null() || pixels.is_null() {
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            DeleteDC(dc);
            return false;
        }
        let previous = SelectObject(dc, bitmap);
        FillRect(dc, &raw const rect, GetSysColorBrush(COLOR_3DFACE));
        SendMessageW(hwnd, WM_PRINTCLIENT, dc as usize, 0);
        GdiFlush();
        let count = usize::try_from(rect.right * rect.bottom).unwrap();
        let pixels = core::slice::from_raw_parts(pixels.cast::<u32>(), count);
        let background = pixels[0].to_le_bytes();
        let ink = pixels
            .iter()
            .filter(|pixel| {
                pixel.to_le_bytes()[..3]
                    .iter()
                    .zip(&background[..3])
                    .map(|(channel, background)| u32::from(channel.abs_diff(*background)))
                    .sum::<u32>()
                    > 80
            })
            .count();
        SelectObject(dc, previous);
        DeleteObject(bitmap);
        DeleteDC(dc);
        ink > 20
    }
}

fn inspect_choices(panel: HWND, observation: &Observation) {
    for (id, checked) in [(101, !observation.desktop), (102, observation.desktop)] {
        fail(
            observation,
            unsafe { SendMessageW(GetDlgItem(panel, id), BM_GETCHECK, 0, 0) }
                == isize::from(checked),
            65536,
        );
    }
    fail(
        observation,
        unsafe { SendMessageW(GetDlgItem(panel, 105), BM_GETCHECK, 0, 0) }
            == isize::from(observation.pin == taskbar_pin::Pin::Pinned),
        0x0002_0000,
    );
    fail(
        observation,
        (unsafe { IsWindowEnabled(GetDlgItem(panel, 105)) } != 0)
            == (observation.pin == taskbar_pin::Pin::Pinned || observation.pin_allowed),
        0x0004_0000,
    );
    let scrollbar = unsafe {
        GetWindowLongPtrW(
            panel,
            windows_sys::Win32::UI::WindowsAndMessaging::GWL_STYLE,
        )
    } & isize::try_from(windows_sys::Win32::UI::WindowsAndMessaging::WS_VSCROLL)
        .unwrap()
        != 0;
    fail(observation, scrollbar == observation.small, 0x0008_0000);
    let mut action = RECT::default();
    let mut preference = RECT::default();
    unsafe {
        GetWindowRect(GetDlgItem(panel, 104), &raw mut action);
        GetWindowRect(GetDlgItem(panel, 106), &raw mut preference);
    }
    fail(
        observation,
        action.right - action.left < preference.right - preference.left,
        0x0010_0000,
    );
}

fn inspect_typography(panel: HWND, heading: HWND, notice: HWND, observation: &Observation) {
    let metrics = |hwnd| {
        let mut font = LOGFONTW::default();
        let size = i32::try_from(core::mem::size_of::<LOGFONTW>()).unwrap();
        // SAFETY: Each live control owns a font; the output is a complete LOGFONTW.
        let read = unsafe {
            GetObjectW(
                SendMessageW(hwnd, WM_GETFONT, 0, 0) as *mut _,
                size,
                (&raw mut font).cast(),
            )
        };
        (read == size).then_some(font)
    };
    let option = unsafe { GetDlgItem(panel, 106) };
    let help = unsafe { GetDlgItem(panel, 107) };
    let cache = unsafe { GetDlgItem(panel, 104) };
    let clear = unsafe { GetDlgItem(panel, 108) };
    let (Some(title), Some(body), Some(caption), Some(link), Some(action)) = (
        metrics(heading),
        metrics(option),
        metrics(notice),
        metrics(help),
        metrics(cache),
    ) else {
        fail(observation, false, 0x0040_0000);
        return;
    };
    fail(
        observation,
        title.lfHeight < body.lfHeight
            && title.lfWeight > body.lfWeight
            && caption.lfHeight > body.lfHeight
            && caption.lfHeight == link.lfHeight
            && caption.lfHeight == action.lfHeight
            && caption.lfWeight == body.lfWeight,
        0x0040_0000,
    );
    let bounds = |hwnd| {
        let mut rect = RECT::default();
        unsafe { GetWindowRect(hwnd, &raw mut rect) };
        rect
    };
    let (title, option, notice, help, cache, clear) = (
        bounds(heading),
        bounds(option),
        bounds(notice),
        bounds(help),
        bounds(cache),
        bounds(clear),
    );
    fail(
        observation,
        title.left == option.left
            && cache.left == option.left
            && clear.left == cache.left
            && notice.left == help.left
            && notice.left > option.left
            && notice.right <= option.right
            && help.right <= option.right,
        0x0080_0000,
    );
    fail(
        observation,
        cache.right == clear.right
            && cache.bottom - cache.top == clear.bottom - clear.top
            && cache.bottom < clear.top,
        0x0100_0000,
    );
}

fn inspect_layout(panel: HWND, observation: &Observation) {
    if observation.profile == Profile::Files {
        inspect_files_layout(panel, observation);
    } else {
        profiles::inspect_layout(panel, observation);
    }
}

fn inspect_files_layout(panel: HWND, observation: &Observation) {
    let mut notice = ptr::null_mut();
    let mut heading = ptr::null_mut();
    let mut controls = 0;
    // SAFETY: The dialog and its native child controls are live on this thread.
    let mut child = unsafe { GetWindow(panel, GW_CHILD) };
    while !child.is_null() {
        let text = caption(child);
        if text == "Files settings" {
            heading = child;
        }
        if text
            == "Work IQ Ask may not be available in your tenant. Submitted questions may incur charges using Copilot Credits. Enabling this setting does not verify access."
        {
            notice = child;
        }
        if (101..=108).contains(&unsafe { GetDlgCtrlID(child) }) {
            controls += 1;
            let mut class = [0; 32];
            let length = unsafe { GetClassNameW(child, class.as_mut_ptr(), 32) };
            fail(
                observation,
                !text.is_empty()
                    && String::from_utf16_lossy(&class[..usize::try_from(length).unwrap_or(0)])
                        == if unsafe { GetDlgCtrlID(child) } == 107 {
                            "SysLink"
                        } else {
                            "Button"
                        },
                2048,
            );
        }
        child = unsafe { GetWindow(child, GW_HWNDNEXT) };
    }
    fail(
        observation,
        !heading.is_null() && !notice.is_null() && controls == 8,
        1,
    );
    inspect_choices(panel, observation);
    if notice.is_null() || heading.is_null() {
        return;
    }
    inspect_typography(panel, heading, notice, observation);
    fail(observation, notice_renders_ink(notice), 16384);
    let mut rect = RECT::default();
    let mut enable = RECT::default();
    let mut about = RECT::default();
    unsafe {
        GetWindowRect(notice, &raw mut rect);
        GetWindowRect(GetDlgItem(panel, 106), &raw mut enable);
        GetWindowRect(GetDlgItem(panel, 107), &raw mut about);
    }
    fail(
        observation,
        enable.bottom <= rect.top && rect.bottom <= about.top,
        2,
    );
    let mut panel_rect = RECT::default();
    unsafe { GetWindowRect(panel, &raw mut panel_rect) };
    fail(
        observation,
        panel_rect.left >= observation.area.left
            && panel_rect.top >= observation.area.top
            && panel_rect.right <= observation.area.right
            && panel_rect.bottom <= observation.area.bottom,
        4096,
    );
    let mut measured = RECT {
        right: rect.right - rect.left,
        ..Default::default()
    };
    let text: Vec<u16> = caption(notice).encode_utf16().collect();
    unsafe {
        let dc = GetDC(notice);
        let font = SendMessageW(notice, WM_GETFONT, 0, 0);
        let old = SelectObject(dc, font as *mut _);
        DrawTextW(
            dc,
            text.as_ptr(),
            i32::try_from(text.len()).unwrap(),
            &raw mut measured,
            DT_CALCRECT | DT_WORDBREAK,
        );
        SelectObject(dc, old);
        ReleaseDC(notice, dc);
    }
    fail(
        observation,
        rect.bottom - rect.top >= measured.bottom
            && measured.bottom > i32::try_from(observation.dpi / 6).unwrap(),
        4,
    );
    fail(
        observation,
        unsafe { IsIconic(observation.owner) } == 0
            && unsafe { IsWindowVisible(observation.owner) } != 0,
        8,
    );
    observation.inspected.set(true);
}

#[expect(
    clippy::too_many_lines,
    reason = "One bounded native input sequence shares timer state"
)]
unsafe extern "system" fn inspect(owner: HWND, _: u32, _: usize, _: u32) {
    OBSERVATION.with(|slot| {
        let pointer = slot.get();
        if pointer.is_null() {
            return;
        }
        // SAFETY: The shared observation outlives the timer and uses Cell for mutation.
        let observation = unsafe { &*pointer };
        observation.ticks.set(observation.ticks.get() + 1);
        let panel = unsafe { GetLastActivePopup(owner) };
        if panel == owner || panel.is_null() {
            return;
        }
        if observation.ticks.get() > 80 {
            observation
                .failures
                .set(observation.failures.get() | 0x8000);
            unsafe { PostMessageW(panel, WM_CLOSE, 0, 0) };
            return;
        }
        let stage = observation.stage.get();
        if stage == 0 {
            inspect_layout(panel, observation);
            if observation.mode != 4 {
                let expected = if observation.profile == Profile::Files {
                    106
                } else {
                    101
                };
                fail(
                    observation,
                    unsafe { GetDlgCtrlID(GetFocus()) } == expected,
                    16,
                );
            }
        }
        if observation.profile != Profile::Files && observation.mode != 2 {
            profiles::input(panel, observation, stage);
            observation.stage.set(stage + 1);
            return;
        }
        if observation.mode == 4 && stage == 0 {
            unsafe { PostMessageW(panel, WM_CLOSE, 0, 0) };
        } else if observation.mode == 2 && stage == 0 {
            let mut rect = RECT::default();
            unsafe {
                GetWindowRect(observation.outside, &raw mut rect);
            }
            let point = POINT {
                x: rect.left + 40,
                y: rect.top + 60,
            };
            // SAFETY: Move and click only after native hit testing confirms the synthetic target.
            unsafe {
                SetCursorPos(point.x, point.y);
                if WindowFromPoint(point) != observation.outside {
                    observation.failures.set(observation.failures.get() | 32);
                    PostMessageW(panel, WM_CLOSE, 0, 0);
                    return;
                }
                let input = [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP].map(|flags| INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dwFlags: flags,
                            ..Default::default()
                        },
                    },
                });
                fail(
                    observation,
                    SendInput(
                        2,
                        input.as_ptr(),
                        i32::try_from(size_of::<INPUT>()).unwrap(),
                    ) == 2,
                    64,
                );
            }
        } else if observation.mode == 1 && stage == 0 {
            fail(observation, key(VK_SPACE), 64);
        } else if observation.mode == 5 {
            if stage == 0 {
                fail(observation, key(VK_TAB), 64);
            } else if stage == 1 {
                fail(observation, unsafe { GetDlgCtrlID(GetFocus()) } == 107, 128);
                fail(observation, key(VK_RETURN), 64);
            }
        } else if observation.mode == 3 {
            match stage {
                0 | 1 => fail(observation, key(VK_TAB), 64),
                2 => {
                    fail(
                        observation,
                        unsafe { GetDlgCtrlID(GetFocus()) }
                            == if observation.desktop { 102 } else { 101 },
                        8192,
                    );
                    fail(
                        observation,
                        key(if observation.desktop {
                            VK_LEFT
                        } else {
                            VK_RIGHT
                        }),
                        64,
                    );
                }
                _ => {}
            }
        } else if observation.mode == 0 {
            match stage {
                0 => fail(observation, key(VK_TAB), 64),
                1 => {
                    fail(observation, unsafe { GetDlgCtrlID(GetFocus()) } == 107, 128);
                    fail(
                        observation,
                        keyboard(&[
                            (VK_SHIFT, false),
                            (VK_TAB, false),
                            (VK_TAB, true),
                            (VK_SHIFT, true),
                        ]),
                        64,
                    );
                }
                2 => {
                    fail(observation, unsafe { GetDlgCtrlID(GetFocus()) } == 106, 256);
                    fail(observation, key(VK_TAB), 64);
                }
                3..=15 => {
                    if unsafe { GetDlgCtrlID(GetFocus()) } != 103 {
                        fail(observation, key(VK_TAB), 64);
                        observation.stage.set(stage + 1);
                        return;
                    }
                    if observation.small {
                        let mut rect = RECT::default();
                        let mut panel_rect = RECT::default();
                        unsafe {
                            GetWindowRect(GetFocus(), &raw mut rect);
                            GetWindowRect(panel, &raw mut panel_rect);
                        }
                        fail(
                            observation,
                            rect.top >= panel_rect.top && rect.bottom <= panel_rect.bottom,
                            1024,
                        );
                    }
                    fail(observation, key(VK_ESCAPE), 64);
                }
                _ => {
                    fail(observation, false, 512);
                    unsafe { PostMessageW(panel, WM_CLOSE, 0, 0) };
                }
            }
        }
        observation.stage.set(stage + 1);
    });
}

fn inspect_precision_wheel(panel: HWND, observation: &Observation) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetScrollInfo, SB_VERT, SCROLLINFO, SIF_POS,
    };
    let position = || {
        let mut info = SCROLLINFO {
            cbSize: u32::try_from(core::mem::size_of::<SCROLLINFO>()).unwrap(),
            fMask: SIF_POS,
            ..Default::default()
        };
        (unsafe { GetScrollInfo(panel, SB_VERT, &raw mut info) } != 0).then_some(info.nPos)
    };
    let wheel = |delta: i16| unsafe {
        SendMessageW(
            panel,
            WM_MOUSEWHEEL,
            usize::from(u16::from_ne_bytes(delta.to_ne_bytes())) << 16,
            0,
        )
    };
    wheel(-120);
    let expected = position();
    wheel(120);
    fail(observation, position() == Some(0), 0x0200_0000);
    for (count, delta) in [(4, -30), (120, -1)] {
        for _ in 0..count {
            wheel(delta);
        }
        fail(
            observation,
            expected.is_some_and(|offset| offset > 0) && position() == expected,
            0x0200_0000,
        );
        wheel(120);
        fail(observation, position() == Some(0), 0x0200_0000);
    }
}

fn inspect_render(panel: HWND) {
    OBSERVATION.with(|slot| {
        let observation = slot.get();
        if !observation.is_null() {
            // SAFETY: The shared observation outlives this synchronous rendering hook.
            let observation = unsafe { &*observation };
            inspect_layout(panel, observation);
            capture_layout(panel, observation);
            if observation.small {
                inspect_precision_wheel(panel, observation);
            }
            if observation.profile != Profile::Files {
                profiles::inspect_manual_pin(panel, observation);
                // SAFETY: Close only the live synthetic panel after inspection.
                unsafe { SendMessageW(panel, WM_CLOSE, 0, 0) };
                return;
            }
            let pin = unsafe { GetDlgItem(panel, 105) };
            let before = unsafe { SendMessageW(pin, BM_GETCHECK, 0, 0) };
            unsafe { SendMessageW(pin, BM_CLICK, 0, 0) };
            fail(
                observation,
                unsafe { SendMessageW(pin, BM_GETCHECK, 0, 0) } == before,
                0x0020_0000,
            );
            let link = unsafe { GetDlgItem(panel, 107) };
            let mut item = LITEM {
                mask: LIF_ITEMINDEX | LIF_STATE,
                state: LIS_FOCUSED,
                stateMask: LIS_FOCUSED,
                ..Default::default()
            };
            unsafe {
                SendMessageW(link, LM_SETITEM, 0, (&raw mut item) as isize);
                SendMessageW(link, WM_KEYDOWN, usize::from(VK_RETURN), 0);
            }
        }
    });
}

fn capture_layout(panel: HWND, observation: &Observation) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        PRF_CHILDREN, PRF_CLIENT, PRF_ERASEBKGND, WM_PRINT,
    };

    let Some(directory) = std::env::var_os("OPENCOMPANION_RENDER_DIR") else {
        return;
    };
    if observation.small || observation.pin != taskbar_pin::Pin::Unpinned {
        return;
    }
    let mut bounds = RECT::default();
    // SAFETY: Capture only this test's synthetic dialog and its native child controls.
    unsafe {
        assert_ne!(GetClientRect(panel, &raw mut bounds), 0);
    }
    let surface = crate::surface::Surface::new(bounds.right, bounds.bottom);
    // SAFETY: The owned memory DC and surface outlive synchronous native painting.
    unsafe {
        FillRect(
            surface.dc,
            &raw const bounds,
            GetSysColorBrush(COLOR_3DFACE),
        );
        SendMessageW(
            panel,
            WM_PRINT,
            surface.dc as usize,
            (PRF_CLIENT | PRF_ERASEBKGND | PRF_CHILDREN) as isize,
        );
        GdiFlush();
    }
    let app = match observation.profile {
        Profile::Files => "files",
        Profile::Calendar => "calendar",
        Profile::People => "people",
    };
    let directory = std::path::Path::new(&directory);
    std::fs::create_dir_all(directory).unwrap();
    surface.write_png(&directory.join(format!(
        "{app}-settings-{}dpi-pin-{}-desktop-{}.png",
        observation.dpi, observation.pin_allowed, observation.desktop,
    )));
}

unsafe extern "system" fn outside_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_LBUTTONDOWN {
        MOUSE_CLICKS.with(|count| count.set(count.get() + 1));
    }
    // SAFETY: Unhandled messages use the native procedure and original parameters.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn pump() {
    let mut message = MSG::default();
    // SAFETY: Dispatch only this synthetic UI thread's queued messages.
    unsafe {
        while PeekMessageW(&raw mut message, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            if message.message != WM_QUIT {
                TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
        }
    }
}

fn exercise(render_only: bool) {
    exercise_profile(render_only, Profile::Files);
}

#[expect(
    clippy::too_many_lines,
    reason = "One scoped private-desktop fixture covers all interaction cases"
)]
fn exercise_profile(render_only: bool, profile: Profile) {
    let desktop = Desktop::new(!render_only);
    eprintln!(
        "Native notice pixels use current OS control colors. Alternate OS light/dark/high-contrast visual checks are not run; shared OS settings are not changed."
    );
    let com = Com::new();
    let instance = unsafe { GetModuleHandleA(ptr::null()) };
    let class_name = windows_sys::w!("CompanionSettingsTest");
    let outside_class = windows_sys::w!("CompanionSettingsOutsideTest");
    for (name, procedure) in [
        (
            class_name,
            window_proc as unsafe extern "system" fn(_, _, _, _) -> _,
        ),
        (outside_class, outside_proc),
    ] {
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: name,
            ..Default::default()
        };
        assert_ne!(unsafe { RegisterClassW(&raw const class) }, 0);
    }
    let cases: &[_] = if profile != Profile::Files {
        profiles::cases(render_only)
    } else if render_only {
        &[
            (96, false, 4, taskbar_pin::Pin::Unpinned, false, false),
            (96, false, 4, taskbar_pin::Pin::Unpinned, true, false),
            (96, false, 4, taskbar_pin::Pin::Pinned, false, false),
            (96, false, 4, taskbar_pin::Pin::Unpinned, false, true),
            (96, false, 4, taskbar_pin::Pin::Unknown, false, false),
            (144, false, 4, taskbar_pin::Pin::Unpinned, false, false),
            (192, false, 4, taskbar_pin::Pin::Unpinned, false, false),
            (192, true, 4, taskbar_pin::Pin::Unpinned, false, false),
        ]
    } else {
        &[
            (96, false, 0, taskbar_pin::Pin::Unpinned, false, false),
            (144, false, 0, taskbar_pin::Pin::Unpinned, false, false),
            (192, true, 0, taskbar_pin::Pin::Unpinned, false, false),
            (96, false, 1, taskbar_pin::Pin::Unpinned, false, false),
            (96, false, 3, taskbar_pin::Pin::Unpinned, false, false),
            (96, false, 3, taskbar_pin::Pin::Unpinned, true, false),
            (96, false, 0, taskbar_pin::Pin::Pinned, false, false),
            (96, false, 2, taskbar_pin::Pin::Unpinned, false, false),
            (96, false, 2, taskbar_pin::Pin::Pinned, false, false),
            (96, false, 5, taskbar_pin::Pin::Unpinned, false, false),
        ]
    };
    for &(dpi, small, mode, pin, desktop_open, pin_allowed) in cases {
        let mut state = State {
            cursor: Point { x: 0, y: 0 },
            theme: read_theme().unwrap(),
            mica: false,
            renderer: RenderSlot::new(),
            module: RenderSlot::new(),
            deferred: Vec::new(),
            activated: false,
            ready: false,
            minimized: false,
            restart_on_activation: false,
            destroyed: false,
            recovering_target: false,
            error: None,
            wheel: Wheel::new(),
            entrance: None,
            opacity: 1.0,
            timer: false,
            first_frame_logged: false,
            first_content_logged: false,
        };
        let state_ptr = NonNull::from(&mut state);
        let outside = unsafe {
            CreateWindowExW(
                0,
                outside_class,
                windows_sys::w!("Synthetic outside click target"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                0,
                0,
                220,
                180,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        assert!(!outside.is_null());
        let _outside = NativeWindow(outside);
        let owner = unsafe {
            CreateWindowExW(
                0,
                class_name,
                windows_sys::w!("Synthetic Files"),
                frame::STYLE,
                250,
                50,
                550,
                650,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        assert!(!owner.is_null());
        let _owner = NativeWindow(owner);
        unsafe {
            SetWindowLongPtrW(owner, GWLP_USERDATA, state_ptr.as_ptr() as isize);
        }
        restore_renderer(state_ptr, Renderer::new(owner, 96, 550, 650).unwrap()).unwrap();
        taskbar_pin::set_for_test(pin, pin_allowed);
        let mut module = Box::new(files_app::FilesUi::new(owner, 550, 650, 96).unwrap());
        module
            .handle(crate::app::Input::Command {
                id: files_app::APP_MENU_ID,
                notification: 0,
                control: ptr::null_mut(),
            })
            .unwrap();
        let mut popup = module.take_popup().unwrap();
        if profile != Profile::Files {
            popup.items = profile.items();
        }
        for (id, _, _) in &mut popup.items {
            let command = *id & !chrome::CHECKED;
            if profile == Profile::Files && matches!(command, 1 | 2) {
                *id = command
                    | if (command == 2) == desktop_open {
                        chrome::CHECKED
                    } else {
                        0
                    };
            }
        }
        let entries: Vec<_> = popup
            .items
            .iter()
            .map(|(id, text, enabled)| (*id, text.as_str(), *enabled))
            .collect();
        let previous_focus = module.search_window();
        restore_module(state_ptr, module).unwrap();
        unsafe {
            ShowWindow(owner, SW_SHOW);
            SetForegroundWindow(owner);
            SetFocus(previous_focus);
        }
        pump();
        let area = if small {
            RECT {
                left: 250,
                top: 0,
                right: 650,
                bottom: 300,
            }
        } else {
            RECT {
                left: 250,
                top: 0,
                right: 1250,
                bottom: if dpi == 192 { 1080 } else { 720 },
            }
        };
        let observation = Observation {
            profile,
            owner,
            outside,
            mode,
            dpi,
            small,
            desktop: desktop_open,
            pin,
            pin_allowed,
            area,
            stage: Cell::new(0),
            ticks: Cell::new(0),
            failures: Cell::new(0),
            inspected: Cell::new(false),
        };
        OBSERVATION.with(|slot| slot.set(&raw const observation));
        MOUSE_CLICKS.with(|count| count.set(0));
        if render_only {
            settings::RENDER_OBSERVER.with(|slot| slot.set(Some(inspect_render)));
        } else {
            assert_ne!(unsafe { SetTimer(owner, 0x169, 80, Some(inspect)) }, 0);
        }
        let selected = settings::show_at(
            owner,
            profile.definition(),
            &entries,
            POINT { x: 400, y: 80 },
            dpi,
            area,
        );
        settings::RENDER_OBSERVER.with(|slot| slot.set(None));
        let selected = selected.unwrap();
        unsafe {
            KillTimer(owner, 0x169);
        }
        OBSERVATION.with(|slot| slot.set(ptr::null()));
        pump();
        assert!(observation.inspected.get(), "panel was not inspected");
        assert_eq!(
            observation.failures.get(),
            0,
            "DPI {dpi}, small {small}, mode {mode}, pin {pin:?}"
        );
        assert_eq!(
            selected,
            if profile == Profile::Files {
                match mode {
                    1 => 6,
                    4 | 5 => 7,
                    3 => {
                        if desktop_open {
                            1
                        } else {
                            2
                        }
                    }
                    _ => 0,
                }
            } else {
                match mode {
                    1 => 1,
                    3 => profile.pin(),
                    _ => 0,
                }
            }
        );
        if mode == 2 {
            assert!(
                MOUSE_CLICKS.with(Cell::get) > 0,
                "outside target must receive a real mouse down"
            );
            if matches!(pin, taskbar_pin::Pin::Pinned) {
                assert!(state.destroyed);
            } else {
                assert!(state.minimized && unsafe { IsIconic(owner) } != 0);
            }
        } else if !render_only {
            assert!(
                !state.minimized && !state.destroyed,
                "owned panel must retain the companion"
            );
            if !render_only {
                assert_eq!(
                    unsafe { GetFocus() },
                    previous_focus,
                    "Escape/selection restores native focus"
                );
            }
        }
        assert!(
            state.error.is_none(),
            "native shell error: {:?}",
            state.error
        );
        unsafe {
            if !state.destroyed {
                DestroyWindow(owner);
            }
            DestroyWindow(outside);
        }
        pump();
        taskbar_pin::set_for_test(taskbar_pin::Pin::Unknown, false);
    }
    drop(com);
    drop(desktop);
}

fn run_private(test: &str, child_flag: &str, render_only: bool, exercise: fn(bool)) {
    if std::env::var_os(child_flag).is_some() {
        std::thread::spawn(move || exercise(render_only))
            .join()
            .unwrap();
        return;
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env(child_flag, "1")
        .env_remove("OPENCOMPANION_DEV_TOKEN")
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let timeout = if render_only { 30 } else { 150 };
    let deadline = Instant::now() + Duration::from_secs(timeout);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(
                status.success(),
                "synthetic settings process failed: {status}"
            );
            break;
        }

        if Instant::now() > deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("synthetic settings timed out");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn native_files_settings_keyboard_mouse_layout_and_lifecycle() {
    run_private(
        "window::files_settings::native_files_settings_keyboard_mouse_layout_and_lifecycle",
        "COMPANION_SETTINGS_PRIVATE_CHILD",
        false,
        exercise,
    );
}

#[test]
fn native_files_settings_rendering_and_layout() {
    run_private(
        "window::files_settings::native_files_settings_rendering_and_layout",
        "COMPANION_SETTINGS_RENDER_CHILD",
        true,
        exercise,
    );
}
