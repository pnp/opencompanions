/// The fixed clock of every UI test, so renders match their goldens:
/// Tuesday 10 November 2026, 09:30 UTC (10:30 in Western Europe).
fn fixed_now() -> i64 {
    companion::calendar::DateTime {
        date: companion::calendar::Date::new(2026, 11, 10).unwrap(),
        hour: 9,
        minute: 30,
        second: 0,
    }
    .seconds()
}

/// Renders as `nb-NO` in Central European time on any machine: the app's
/// regional formats, text rules and zone conversions read these instead of
/// the user's settings. Fails clearly if Windows lacks either.
fn pin_environment() {
    static PINNED: std::sync::Once = std::sync::Once::new();
    PINNED.call_once(|| {
        let locale = golden::locale_name();
        let zone = time::named_zone(golden::ZONE).unwrap_or_else(|| {
            panic!(
                "golden renders need the Windows time zone {:?}, which this machine lacks",
                golden::ZONE
            )
        });
        for pinned in [&time::TEST_LOCALE, &search::TEST_LOCALE] {
            pinned.store(
                locale.as_ptr().cast_mut(),
                std::sync::atomic::Ordering::Relaxed,
            );
        }
        time::TEST_ZONE.store(
            Box::into_raw(Box::new(zone)),
            std::sync::atomic::Ordering::Relaxed,
        );
    });
}

/// Serializes the UI tests and fixes their clock, locale and time zone.
fn ui_lock() -> std::sync::MutexGuard<'static, ()> {
    let guard = UI_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache::ensure_test_local_app_data()
        .expect("Windows UI tests require an isolated synthetic LOCALAPPDATA");
    pin_environment();
    time::FIXED_NOW.store(fixed_now(), std::sync::atomic::Ordering::Relaxed);
    guard
}

struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: This test owns the hidden window and releases it once.
        unsafe { DestroyWindow(self.0) };
    }
}

fn text(hwnd: HWND) -> String {
    // SAFETY: The control belongs to this test's live parent window.
    let length = usize::try_from(unsafe { GetWindowTextLengthW(hwnd) }).unwrap();
    let mut buffer = vec![0_u16; length + 1];
    // SAFETY: The buffer has space for the text and its terminator.
    let copied = unsafe {
        GetWindowTextW(
            hwnd,
            buffer.as_mut_ptr(),
            i32::try_from(length + 1).unwrap(),
        )
    };
    String::from_utf16(&buffer[..usize::try_from(copied).unwrap()]).unwrap()
}

fn find(parent: HWND, id: usize) -> HWND {
    // SAFETY: Each queried identifier belongs to this test's live parent.
    unsafe { GetDlgItem(parent, i32::try_from(id).unwrap()) }
}

fn child(parent: HWND, id: usize) -> HWND {
    let hwnd = find(parent, id);
    assert!(!hwnd.is_null(), "missing fixture control {id}");
    hwnd
}

fn style(hwnd: HWND) -> u32 {
    // SAFETY: The control belongs to the test's live window.
    u32::try_from(unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) }).unwrap()
}

fn visible(hwnd: HWND) -> bool {
    style(hwnd) & WS_VISIBLE != 0
}

fn theme(dark: bool, high_contrast: bool) -> window::Theme {
    window::Theme {
        foreground: window::color_from_colorref(0),
        background: window::color_from_colorref(0x00ff_ffff),
        dark,
        high_contrast,
    }
}

fn paint_module(
    module: &impl app::Module,
    parent: HWND,
    theme: window::Theme,
    size: (i32, i32),
) -> Surface {
    let (width, height) = size;
    let surface = Surface::new(width, height);
    let mut renderer = com::Renderer::new(
        parent,
        96,
        u32::try_from(width).unwrap(),
        u32::try_from(height).unwrap(),
    )
    .unwrap();
    let bounds = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    renderer
        .paint_dc(surface.dc, bounds, palette::palette(theme).base, |canvas| {
            module.paint(canvas, theme, false);
        })
        .unwrap();
    surface
}

/// A hidden parent window for a signed-out screen.
fn signed_out_parent(width: i32, height: i32) -> Window {
    // SAFETY: A hidden STATIC window belongs only to this test process.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),
            windows_sys::w!(""),
            0,
            0,
            0,
            width,
            height,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    Window(hwnd)
}
