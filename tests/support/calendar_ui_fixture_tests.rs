struct LocalAppData {
    previous: Option<std::ffi::OsString>,
    previous_marker: Option<std::ffi::OsString>,
    root: PathBuf,
}

impl LocalAppData {
    fn new(root: PathBuf) -> Self {
        std::fs::create_dir(&root).unwrap();
        let result = Self {
            previous: std::env::var_os("LOCALAPPDATA"),
            previous_marker: std::env::var_os(cache::TEST_LOCAL_APP_DATA_ENV),
            root,
        };
        cache::register_test_local_app_data(&result.root)
            .expect("test cache root must be synthetic and isolated");
        result
    }
}

impl Drop for LocalAppData {
    fn drop(&mut self) {
        // SAFETY: The test lock still serializes these environment changes.
        unsafe {
            if let Some(value) = &self.previous {
                std::env::set_var("LOCALAPPDATA", value);
            } else {
                std::env::remove_var("LOCALAPPDATA");
            }
            if let Some(value) = &self.previous_marker {
                std::env::set_var(cache::TEST_LOCAL_APP_DATA_ENV, value);
            } else {
                std::env::remove_var(cache::TEST_LOCAL_APP_DATA_ENV);
            }
        }
        if let Err(error) = std::fs::remove_dir_all(&self.root) {
            if error.kind() != std::io::ErrorKind::NotFound {
                eprintln!("Unable to remove a synthetic test cache: {error}");
            }
        }
    }
}

/// Starts the strip's weeks three days before today, so today is its
/// fourth date and tomorrow its fifth, whatever today's weekday.
fn center_today(ui: &mut calendar_ui::CalendarUi) {
    let today = time::clock().unwrap().now.date;
    ui.set_first_weekday((today.weekday() + 4) % 7).unwrap();
}

/// Accessible text of every event proxy in a container.
fn events(container: HWND) -> Vec<String> {
    (calendar_ui::EVENT_ID..calendar_ui::EVENT_ID + 25)
        .map(|id| find(container, id))
        .filter(|hwnd| !hwnd.is_null())
        .map(text)
        .collect()
}

fn extended_style(hwnd: HWND) -> u32 {
    // SAFETY: The control belongs to the test's live window.
    u32::try_from(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) }).unwrap()
}

fn pump() {
    let mut message = MSG::default();
    let mut dispatched = 0_u32;
    // SAFETY: The test thread drains its own queue into a writable MSG.
    while unsafe { PeekMessageW(&raw mut message, ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
        // A message that regenerates itself would hang the test; fail and
        // name it instead.
        dispatched += 1;
        assert!(
            dispatched < 100_000,
            "message {:#x} to control {} repeats without end",
            message.message,
            // SAFETY: A scalar query of a window handle from this queue.
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetDlgCtrlID(message.hwnd) }
        );
        // SAFETY: The message was initialized by PeekMessageW on this thread.
        unsafe {
            TranslateMessage(&raw const message);
            DispatchMessageW(&raw const message);
        }
    }
}

/// The search field is a real, visible edit that the canvas never covers;
/// the invisible proxies stay under the canvas.
fn assert_search_field(ui: &calendar_ui::CalendarUi, parent: HWND) {
    let search = ui.search_window();
    assert!(visible(search), "the search field is a visible native edit");
    assert_ne!(
        extended_style(search) & WS_EX_LAYERED,
        0,
        "own opaque surface"
    );
    let (mut alpha, mut flags) = (0_u8, 0_u32);
    // SAFETY: The layered edit is live and the outputs are writable.
    let read = unsafe {
        GetLayeredWindowAttributes(search, ptr::null_mut(), &raw mut alpha, &raw mut flags)
    };
    assert_ne!(read, 0);
    assert_eq!((alpha, flags & LWA_ALPHA), (255, LWA_ALPHA), "fully opaque");
    let grid = child(parent, calendar_ui::GRID_ID);
    for proxy in [
        child(parent, calendar_ui::ACTION_ID),
        child(parent, calendar_ui::WEEK_ID),
        child(parent, calendar_ui::STATUS_ID),
        grid,
        child(grid, calendar_ui::EVENT_ID),
    ] {
        assert_ne!(
            extended_style(proxy) & WS_EX_TRANSPARENT,
            0,
            "proxies stay inside the canvas clip region"
        );
    }
    // IME results arrive as WM_IME_CHAR; the native edit inserts them.
    // SAFETY: The message carries a scalar UTF-16 unit to the live edit.
    unsafe { SendMessageW(search, WM_IME_CHAR, 0x65e5, 1) };
    pump();
    assert_eq!(text(search), "\u{65e5}");
    // SAFETY: The live search control copies the static empty value.
    assert_ne!(unsafe { SetWindowTextW(search, windows_sys::w!("")) }, 0);
}

/// Opening selects the meeting in progress, else the next one, never a past
/// one, and scrolls so the current time has an hour of context above it.
fn assert_open_state(ui: &mut calendar_ui::CalendarUi, parent: HWND) {
    let summary = child(parent, calendar_ui::SUMMARY_ID);
    assert!(visible(summary), "the upcoming meeting summary is visible");
    assert_eq!(
        text(summary),
        "Join next \u{b7} Planning the community garden"
    );
    let (join, outlook) = (
        child(parent, calendar_ui::ACTION_ID),
        child(parent, calendar_ui::ACTION_ID + 1),
    );
    assert_eq!(
        text(join),
        "Join in Teams: Planning the community garden",
        "next at 08:00"
    );
    ui.set_test_time(9, 35).unwrap();
    assert_eq!(
        text(summary),
        "Open in Outlook now \u{b7} Local seed exchange"
    );
    assert_eq!(ui.scroll_position(), 8 + (9 * 60 + 35) * 64 / 60 - 64);
    assert!(!visible(join), "the meeting in progress has no Teams link");
    assert_eq!(
        text(outlook),
        "Open in Outlook on the web: Local seed exchange"
    );
    ui.set_test_time(10, 0).unwrap();
    assert_eq!(
        text(outlook),
        "Open in Outlook on the web: Library volunteers"
    );
    ui.set_test_time(15, 0).unwrap();
    ui.refresh_fixture(concat!(
        r#"{"value":[{"subject":"Morning stand-up","#,
        r#""start":{"dateTime":"{{TODAY}}T09:00:00.0000000","timeZone":"{{LOCAL_TIME_ZONE}}"},"#,
        r#""end":{"dateTime":"{{TODAY}}T09:15:00.0000000","timeZone":"{{LOCAL_TIME_ZONE}}"},"#,
        r#""isAllDay":false,"isCancelled":false,"showAs":"busy","location":null,"#,
        r#""onlineMeetingProvider":"teamsForBusiness","#,
        r#""onlineMeeting":{"joinUrl":"https://teams.microsoft.com/meet/synthetic-standup"},"#,
        r#""webLink":null}]}"#
    ))
    .unwrap();
    assert!(
        !visible(summary),
        "the summary hides when the only event has no response status"
    );
    assert!(
        !visible(join) && !visible(outlook),
        "no past meeting by default"
    );
    assert_eq!(text(join), "Join in Teams", "nothing is selected");
    ui.set_test_time(8, 0).unwrap();
    ui.refresh().unwrap();
    assert_eq!(text(join), "Join in Teams: Planning the community garden");
}

#[test]
fn summary_activation_uses_fresh_time_before_the_boundary_timer() {
    let _lock = ui_lock();
    let date = time::clock().unwrap().now.date;
    let zone = time::current_zone().unwrap();
    let utc_at = |hour, minute| {
        time::to_utc_in(
            &zone,
            companion::calendar::DateTime {
                date,
                hour,
                minute,
                second: 0,
            },
        )
        .unwrap()
    };
    time::FIXED_NOW.store(
        utc_at(9, 35).seconds(),
        std::sync::atomic::Ordering::Relaxed,
    );
    let root = std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-summary-boundary",
        std::process::id()
    ));
    let _environment = LocalAppData::new(root);
    // SAFETY: A hidden STATIC window belongs only to this test process.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),
            windows_sys::w!(""),
            0,
            0,
            0,
            450,
            724,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let _window = Window(hwnd);
    let mut ui = calendar_ui::CalendarUi::new(hwnd, 450, 724, 96).unwrap();
    ui.refresh().unwrap();
    assert_eq!(
        ui.summary_url_to_open()
            .unwrap()
            .unwrap()
            .as_str(),
        "https://outlook.office.com/calendar/item/synthetic-seeds"
    );
    assert_eq!(
        text(child(hwnd, calendar_ui::SUMMARY_ID)),
        "Open in Outlook now \u{b7} Local seed exchange"
    );

    time::FIXED_NOW.store(
        utc_at(9, 46).seconds(),
        std::sync::atomic::Ordering::Relaxed,
    );
    assert_eq!(
        ui.summary_url_to_open()
            .unwrap()
            .unwrap()
            .as_str(),
        "https://outlook.office365.com/calendar/item/synthetic-volunteers",
        "activation selects the next event even before the boundary timer runs"
    );
    assert_eq!(
        text(child(hwnd, calendar_ui::SUMMARY_ID)),
        "Open in Outlook next \u{b7} Library volunteers"
    );
}

/// Every clipboard format with its bytes, restored on drop. Only formats
/// held in global memory can be copied; any other (GDI handles, owner
/// display) makes `take` return `None`.
struct SavedClipboard(Vec<(u32, Vec<u8>)>);

fn open_clipboard() -> bool {
    use windows_sys::Win32::System::DataExchange::OpenClipboard;
    (0..40).any(|_| {
        // SAFETY: Opens the clipboard without an owner window.
        let opened = unsafe { OpenClipboard(core::ptr::null_mut()) } != 0;
        if !opened {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        opened
    })
}

impl SavedClipboard {
    fn take() -> Option<Self> {
        use windows_sys::Win32::System::DataExchange::{
            CloseClipboard, EnumClipboardFormats, GetClipboardData,
        };
        use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
        // CF_BITMAP, CF_METAFILEPICT, CF_PALETTE, CF_ENHMETAFILE and the
        // owner-display and private GDI ranges are handles, not memory.
        const HANDLES: [u32; 4] = [2, 3, 9, 14];
        if !open_clipboard() {
            return None;
        }
        let mut saved = Vec::new();
        let mut restorable = true;
        let mut format = 0;
        loop {
            // SAFETY: The clipboard is open on this thread.
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 {
                break;
            }
            if HANDLES.contains(&format)
                || (0x80..=0x8e).contains(&format)
                || (0x300..=0x3ff).contains(&format)
            {
                restorable = false;
                break;
            }
            // SAFETY: The clipboard is open; global memory is locked while
            // it is copied and unlocked afterwards.
            let bytes = unsafe {
                let handle = GetClipboardData(format);
                if handle.is_null() {
                    continue;
                }
                let size = GlobalSize(handle);
                let data = GlobalLock(handle).cast::<u8>();
                if data.is_null() {
                    restorable = false;
                    break;
                }
                let bytes = core::slice::from_raw_parts(data, size).to_vec();
                GlobalUnlock(handle);
                bytes
            };
            saved.push((format, bytes));
        }
        // SAFETY: Closes the clipboard opened above.
        unsafe { CloseClipboard() };
        restorable.then_some(Self(saved))
    }
}

impl Drop for SavedClipboard {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::GlobalFree;
        use windows_sys::Win32::System::DataExchange::{
            CloseClipboard, EmptyClipboard, SetClipboardData,
        };
        use windows_sys::Win32::System::Memory::{
            GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
        };
        if !open_clipboard() {
            eprintln!("clipboard not restored: it stayed busy");
            return;
        }
        // SAFETY: The clipboard is open; each block is filled while locked
        // and owned by the clipboard once SetClipboardData succeeds.
        unsafe {
            EmptyClipboard();
            for (format, bytes) in &self.0 {
                let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
                if memory.is_null() {
                    continue;
                }
                let target = GlobalLock(memory).cast::<u8>();
                if !target.is_null() {
                    core::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
                    GlobalUnlock(memory);
                    if !SetClipboardData(*format, memory).is_null() {
                        continue;
                    }
                }
                GlobalFree(memory);
            }
            CloseClipboard();
        }
    }
}

/// The clipboard's Unicode text, if another process does not hold it.
fn clipboard_text() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    // SAFETY: The clipboard is opened without an owner, read while locked
    // and closed again; the text is NUL-terminated by its writer.
    unsafe {
        if OpenClipboard(core::ptr::null_mut()) == 0 {
            return None;
        }
        let handle = GetClipboardData(13);
        let mut result = None;
        if !handle.is_null() {
            let data = GlobalLock(handle).cast::<u16>();
            if !data.is_null() {
                let mut length = 0;
                while *data.add(length) != 0 {
                    length += 1;
                }
                result = String::from_utf16(core::slice::from_raw_parts(data, length)).ok();
                GlobalUnlock(handle);
            }
        }
        CloseClipboard();
        result
    }
}

fn rectangle(hwnd: HWND) -> RECT {
    let mut result = RECT::default();
    // SAFETY: The control is live and the output rectangle is writable.
    assert_ne!(unsafe { GetWindowRect(hwnd, &raw mut result) }, 0);
    result
}

/// Renders the complete Calendar offscreen, as Windows would without Mica.
fn render(
    ui: &calendar_ui::CalendarUi,
    parent: HWND,
    theme: window::Theme,
    scale: i32,
    name: &str,
) -> Surface {
    let (width, height) = (450 * scale, 724 * scale);
    let dpi = u32::try_from(96 * scale).unwrap();
    let surface = Surface::new(width, height);
    let mut renderer = com::Renderer::new(
        parent,
        dpi,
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
        .paint_dc(surface.dc, bounds, theme.background, |canvas| {
            ui.paint(canvas, theme, false);
        })
        .unwrap();
    surface.record(name);
    surface
}

fn assert_hover(ui: &mut calendar_ui::CalendarUi, parent: HWND, grid: HWND) {
    let (join, tomorrow, event) = (
        child(parent, calendar_ui::ACTION_ID),
        child(parent, calendar_ui::WEEK_ID + 4),
        child(grid, calendar_ui::EVENT_ID + 1),
    );
    let light = theme(false, false);
    let expanded = render(ui, parent, light, 1, "calendar-expanded");
    // Join's top end in the expanded card's action row, and the space
    // left of tomorrow's date number (on the window surface).
    assert_eq!(expanded.pixel(120, 304), 0x00bd_6c0f, "Join rest fill");
    assert_eq!(expanded.pixel(264, 188), 0x00f3_f3f3, "tomorrow rest");

    ui.hover(join, false).unwrap();
    let hovered = render(ui, parent, light, 1, "calendar-hover-join");
    assert_eq!(hovered.pixel(120, 304), 0x00a3_5e11, "Join brand hover");

    ui.hover(tomorrow, false).unwrap();
    let hovered = render(ui, parent, light, 1, "calendar-hover-day");
    assert_eq!(hovered.pixel(120, 304), 0x00bd_6c0f, "hover left Join");
    assert_eq!(hovered.pixel(264, 188), 0x00f5_f5f5, "subtle date hover");

    // The rest of the walk is on the day grid: close the card.
    assert!(ui.clear_search().unwrap());
    ui.hover(tomorrow, true).unwrap();
    let idle = render(ui, parent, light, 1, "calendar-idle");
    ui.hover(tomorrow, false).unwrap();

    ui.hover(event, false).unwrap();
    let hovered = render(ui, parent, light, 1, "calendar-hover-event");
    assert_eq!(hovered.pixel(264, 188), 0x00f3_f3f3, "hover left the date");
    assert!(hovered.bytes() != idle.bytes(), "event hover is drawn");

    // A late leave for an earlier window must not clear the current hover.
    ui.hover(join, true).unwrap();
    let late = render(ui, parent, light, 1, "calendar-hover-event");
    assert!(late.bytes() == hovered.bytes(), "stale leave ignored");
    ui.hover(event, true).unwrap();
    let rest = render(ui, parent, light, 1, "calendar-idle");
    assert!(
        rest.bytes() == idle.bytes(),
        "leave restores the rest state"
    );
}

fn assert_appearance(ui: &mut calendar_ui::CalendarUi, parent: HWND) {
    let light = render(ui, parent, theme(false, false), 1, "calendar-light");
    assert_eq!(light.pixel(2, 2), 0x00f3_f3f3, "light window surface");
    assert_eq!(light.pixel(62, 236), 0x00ff_ffff, "light content card");
    // Today is the fourth date (`center_today`); its filled circle uses the
    // brand color.
    assert_eq!(light.pixel(214, 192), 0x00bd_6c0f, "selected date circle");
    assert!(
        light.contains_color(0x00f1_e9fa, 0),
        "unselected event tint"
    );
    // No bottom details panel: the area above the status line is the day
    // card, not an action row.
    assert_eq!(light.pixel(34, 680), 0x00ff_ffff, "no bottom panel");

    let dark = render(ui, parent, theme(true, false), 1, "calendar-dark");
    assert_eq!(dark.pixel(2, 2), 0x0020_2020, "dark window surface");
    assert_eq!(dark.pixel(62, 236), 0x0029_2929, "dark content card");
    assert_eq!(
        dark.pixel(214, 192),
        0x00a3_5e11,
        "dark selected date circle"
    );

    let contrast = render(ui, parent, theme(false, true), 1, "calendar-contrast");
    // SAFETY: COLOR_WINDOW is a documented system color index.
    assert_eq!(contrast.pixel(2, 2), unsafe { GetSysColor(COLOR_WINDOW) });

    ui.layout(900, 1448, 192).unwrap();
    let scaled = render(ui, parent, theme(false, false), 2, "calendar-light-200");
    assert_eq!(scaled.pixel(428, 384), 0x00bd_6c0f, "scaled date circle");
    ui.layout(450, 724, 96).unwrap();

    let brush_surface = Surface::new(1, 1);
    assert!(chrome::edit_brush(ptr::null_mut(), theme(true, false)).is_err());
    assert_ne!(
        chrome::edit_brush(brush_surface.dc, theme(true, false)).unwrap(),
        0
    );
    // SAFETY: The memory DC is live and was configured by edit_brush.
    let colors = unsafe { (GetTextColor(brush_surface.dc), GetBkColor(brush_surface.dc)) };
    // The native edit (not focused here: a memory DC has no window) paints
    // exactly the drawn search box's resting fill, so no rectangle shows.
    assert_eq!(
        colors,
        (0x00ff_ffff, dark.pixel(300, 72)),
        "dark search field matches the box at rest"
    );
}

fn assert_grid_geometry(ui: &mut calendar_ui::CalendarUi, parent: HWND) {
    let grid = child(parent, calendar_ui::GRID_ID);
    let garden = child(grid, calendar_ui::EVENT_ID);
    let seeds = child(grid, calendar_ui::EVENT_ID + 1);
    let (bounds, first, second) = (rectangle(grid), rectangle(garden), rectangle(seeds));
    assert!(first.right <= second.left, "overlaps use separate columns");
    assert_eq!(
        second.top - first.top,
        16,
        "15 minutes equals 16 DIPs (64 per hour)"
    );
    assert_eq!(first.bottom - first.top, 30, "30 minutes less the gap");
    assert!(
        first.top >= bounds.top && first.bottom <= bounds.bottom,
        "the initial viewport shows the morning event"
    );
    // SAFETY: The message targets a live event control.
    let code = unsafe { SendMessageW(garden, WM_GETDLGCODE, 0, 0) };
    assert_ne!(code & isize::try_from(DLGC_WANTARROWS).unwrap(), 0);
    // SAFETY: The event subclass posts a scalar scroll request to its parent.
    unsafe { SendMessageW(garden, WM_KEYDOWN, usize::from(VK_NEXT), 0) };
    let mut message = MSG::default();
    // SAFETY: The test thread owns the parent's queue and a writable MSG.
    let posted = unsafe {
        PeekMessageW(
            &raw mut message,
            parent,
            calendar_ui::SCROLL_MESSAGE,
            calendar_ui::SCROLL_MESSAGE,
            PM_REMOVE,
        )
    };
    assert!(posted != 0 && message.wParam == usize::from(VK_NEXT));

    let start = ui.scroll_position();
    assert_eq!(start, 7 * 64 + 8, "the grid opens an hour before 08:00");
    ui.scroll_key(message.wParam).unwrap();
    assert!(ui.scroll_position() > start);
    assert_hours(ui, grid);
    assert!(
        rectangle(garden).top < first.top,
        "proxies follow scrolling"
    );
    ui.scroll_key(usize::from(VK_HOME)).unwrap();
    assert_eq!(ui.scroll_position(), 0);
    ui.scroll_key(usize::from(VK_END)).unwrap();
    let end = ui.scroll_position();
    assert!(end > 0);
    ui.scroll_by(10_000).unwrap();
    assert_eq!(ui.scroll_position(), end, "scrolling is clamped");
    ui.select_event(calendar_ui::EVENT_ID, garden, true)
        .unwrap();
    assert_eq!(ui.scroll_position(), 9 * 64, "focus reveals the event");
    assert!(rectangle(garden).top >= rectangle(grid).top);
    ui.scroll_by(8 * 64 - ui.scroll_position()).unwrap();

    ui.layout(900, 1448, 192).unwrap();
    assert_eq!(rectangle(garden).bottom - rectangle(garden).top, 60);
    assert_eq!(rectangle(seeds).top - rectangle(garden).top, 32);
    assert_eq!(ui.scroll_position(), 8 * 64, "DIP scrolling survives DPI");
    ui.layout(450, 724, 96).unwrap();
    assert!(ui.layout(450, 724, 0).is_err());
}

#[expect(
    clippy::too_many_lines,
    reason = "The external UI Automation probe and its message pump stay together"
)]
fn assert_accessibility(
    ui: &calendar_ui::CalendarUi,
    parent: HWND,
    baseline_edit: HWND,
    baseline_button: HWND,
) {
    let grid = child(parent, calendar_ui::GRID_ID);
    let (status, button, event, today, summary) = (
        child(parent, calendar_ui::STATUS_ID),
        child(parent, calendar_ui::ACTION_ID),
        child(grid, calendar_ui::EVENT_ID),
        child(parent, calendar_ui::WEEK_ID + 3),
        child(parent, calendar_ui::SUMMARY_ID),
    );
    let script = format!(
        r"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName UIAutomationClientsideProviders
$references = @(
    [System.Windows.Automation.ClientSettings].Assembly.Location,
    [System.Windows.Automation.ClientSideProviderDescription].Assembly.Location,
    [UIAutomationClientsideProviders.UIAutomationClientSideProviders].Assembly.Location
) | Select-Object -Unique
Add-Type -TypeDefinition @'
using System;
using System.Runtime.CompilerServices;
public static class AutomationClientStartup {{
    // Keep a named frame for the .NET Framework default-proxy loader; a
    // PowerShell dynamic frame can make its stack inspection fail.
    [MethodImpl(MethodImplOptions.NoInlining)]
    public static void RegisterDefaults() {{
        System.Windows.Automation.ClientSettings.RegisterClientSideProviders(
            UIAutomationClientsideProviders.UIAutomationClientSideProviders.ClientSideProviderDescriptionTable);
    }}
}}
'@ -ReferencedAssemblies $references
[AutomationClientStartup]::RegisterDefaults()
function Element($handle) {{
    $value = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]::new($handle))
    if ($null -eq $value) {{ throw 'A control has no automation element.' }}
    $value
}}
$search = Element {search}
$root = Element {parent}
$grid = Element {grid}
$status = Element {status}
$button = Element {button}
$summary = Element {summary}
$event = Element {event}
$today = Element {today}
$baselineEdit = Element {baseline_edit}
$baselineButton = Element {baseline_button}
foreach ($element in @($search, $grid, $status, $button, $summary, $event, $today, $baselineEdit, $baselineButton)) {{
    $patterns = @($element.GetSupportedPatterns() | ForEach-Object {{ $_.ProgrammaticName }}) -join ', '
    Write-Output ('Control: ' + $element.Current.ClassName + '; type: ' +
        $element.Current.ControlType.ProgrammaticName + '; name: ' + $element.Current.Name +
        '; patterns: ' + $patterns)
}}
function Require-Pattern($element, $pattern, $label) {{
    $value = $null
    if (-not $element.TryGetCurrentPattern($pattern, [ref] $value)) {{
        throw ($label + ' pattern unavailable.')
    }}
}}
foreach ($pair in @(
    @($search, 'ControlType.Edit'), @($button, 'ControlType.Button'),
    @($summary, 'ControlType.Button'),
    @($event, 'ControlType.Button'), @($today, 'ControlType.Button'),
    @($baselineEdit, 'ControlType.Edit'), @($baselineButton, 'ControlType.Button')
)) {{
    if ($pair[0].Current.ControlType.ProgrammaticName -ne $pair[1]) {{
        throw ('Unexpected control type for ' + $pair[1])
    }}
}}
Require-Pattern $search ([System.Windows.Automation.ValuePattern]::Pattern) 'Search Value'
Require-Pattern $button ([System.Windows.Automation.InvokePattern]::Pattern) 'Button Invoke'
Require-Pattern $summary ([System.Windows.Automation.InvokePattern]::Pattern) 'Summary Invoke'
Require-Pattern $event ([System.Windows.Automation.InvokePattern]::Pattern) 'Event Invoke'
Require-Pattern $today ([System.Windows.Automation.InvokePattern]::Pattern) 'Date Invoke'
Require-Pattern $baselineEdit ([System.Windows.Automation.ValuePattern]::Pattern) 'Baseline edit Value'
Require-Pattern $baselineButton ([System.Windows.Automation.InvokePattern]::Pattern) 'Baseline button Invoke'
if ($search.Current.Name -ne 'Search calendar') {{ throw 'Search name is missing.' }}
if ($grid.Current.Name -notlike 'Schedule*') {{ throw 'Schedule name is missing.' }}
if ($status.Current.Name -notlike 'Synthetic fixture*') {{ throw 'Status name is missing.' }}
if ($button.Current.Name -ne 'Join in Teams: Planning the community garden') {{ throw 'Button name is missing.' }}
if ($summary.Current.Name -ne 'Join next · Planning the community garden') {{ throw 'Summary name is missing.' }}
if ($event.Current.Name -notlike '*Planning the community garden*Garden room*Busy*') {{ throw 'Event name is incomplete.' }}
if ($today.Current.Name -notlike '*Today*selected*') {{ throw 'Today name is missing.' }}
$descendants = $root.FindAll(
    [System.Windows.Automation.TreeScope]::Descendants,
    [System.Windows.Automation.Condition]::TrueCondition)
$eventWindows = @($descendants | Where-Object {{ $_.Current.NativeWindowHandle -eq {event} }})
if ($eventWindows.Count -eq 0) {{ throw 'Event control is absent from the automation tree.' }}
# The unpainted hours proxy is still a named, scrollable List of 24 items.
$hours = Element {hours}
if ($hours.Current.ControlType.ProgrammaticName -ne 'ControlType.List') {{ throw 'Hours is not a List.' }}
if ($hours.Current.Name -ne 'Hours') {{ throw 'Hours name is missing.' }}
$scroll = $null
if (-not $hours.TryGetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern, [ref] $scroll)) {{
    throw 'Hours Scroll pattern unavailable.'
}}
if (-not $scroll.Current.VerticallyScrollable) {{ throw 'Hours do not report scrollable.' }}
$items = $hours.FindAll([System.Windows.Automation.TreeScope]::Children,
    [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::ListItem))
if ($items.Count -ne 24) {{ throw ('Hours has ' + $items.Count + ' items.') }}
",
        search = ui.search_window() as usize,
        hours = ui.hour_list().view() as usize,
        parent = parent as usize,
        grid = grid as usize,
        status = status as usize,
        button = button as usize,
        summary = summary as usize,
        event = event as usize,
        today = today as usize,
        baseline_edit = baseline_edit as usize,
        baseline_button = baseline_button as usize
    );
    let mut process = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut message = MSG::default();
    loop {
        // SAFETY: This test thread owns the hidden windows and a writable MSG;
        // pumping also services synchronous UI Automation requests.
        while unsafe { PeekMessageW(&raw mut message, ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            // SAFETY: PeekMessageW initialized the message for this UI thread.
            unsafe {
                TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
        }
        if process.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() >= deadline {
            process.kill().unwrap();
            process.wait().unwrap();
            panic!("UI Automation probe timed out");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = process.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "UI Automation probe failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn tab_order(parent: HWND, search: HWND) -> Vec<HWND> {
    let mut visited = Vec::new();
    let mut current = search;
    for _ in 0..64 {
        // SAFETY: The live parent owns these controls; the function only walks
        // the dialog's current tab order without changing focus.
        current = unsafe { GetNextDlgTabItem(parent, current, 0) };
        assert!(!current.is_null());
        if current == search {
            break;
        }
        visited.push(current);
    }
    visited
}

fn assert_tab_order(parent: HWND, ui: &calendar_ui::CalendarUi, expected: &[HWND]) {
    let visited = tab_order(parent, ui.search_window());
    let positions: Vec<_> = expected
        .iter()
        .map(|hwnd| {
            visited
                .iter()
                .position(|candidate| candidate == hwnd)
                .expect("a control is missing from tab navigation")
        })
        .collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "tab order must follow the visual order"
    );
}

fn assert_visible_accessibility(ui: &mut calendar_ui::CalendarUi, parent: HWND) {
    let baseline_control = |class: *const u16, text: *const u16| {
        // SAFETY: Both class and text are static NUL-terminated strings. The
        // returned child belongs to this test's live parent window.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class,
                text,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                0,
                0,
                100,
                24,
                parent,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        Window(hwnd)
    };
    let baseline_edit = baseline_control(windows_sys::w!("EDIT"), windows_sys::w!("sample"));
    let baseline_button = baseline_control(windows_sys::w!("BUTTON"), windows_sys::w!("Sample"));
    // SAFETY: These indices request the virtual desktop origin.
    let (left, top) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        )
    };
    // SAFETY: The test-owned window is placed outside the virtual screen
    // without activation so UI Automation sees visible native controls.
    assert_ne!(
        unsafe {
            SetWindowPos(
                parent,
                ptr::null_mut(),
                left.saturating_sub(450),
                top.saturating_sub(724),
                450,
                724,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
            )
        },
        0
    );
    assert_accessibility(ui, parent, baseline_edit.0, baseline_button.0);
    // SAFETY: Hiding this test-owned window does not change focus.
    unsafe { ShowWindow(parent, SW_HIDE) };
}

fn grid_name(parent: HWND) -> String {
    text(child(parent, calendar_ui::GRID_ID))
}

fn assert_first_page_is_not_complete(ui: &mut calendar_ui::CalendarUi, parent: HWND) {
    ui.refresh_fixture(r#"{"value":[],"@odata.nextLink":"synthetic-next-page"}"#)
        .unwrap();
    assert!(grid_name(parent).contains("No events on this page"));
    // SAFETY: The live search control copies the static UTF-16 value.
    assert_ne!(
        unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("missing")) },
        0
    );
    ui.search_changed().unwrap();
    assert!(grid_name(parent).contains("No matching events on this page"));
    render(ui, parent, theme(true, false), 1, "calendar-empty-dark");
    render(ui, parent, theme(false, true), 1, "calendar-empty-contrast");
    let surface = render(ui, parent, theme(false, false), 1, "calendar-empty");
    assert!(
        surface.contains_color(0x0061_6161, 8),
        "the empty message is drawn"
    );
}

fn assert_first_page_is_recorded(ui: &mut calendar_ui::CalendarUi, status: HWND) {
    let mut paged = include_str!(r"..\..\fixtures\calendar\agenda.json")
        .trim_end()
        .to_owned();
    assert_eq!(paged.pop(), Some('}'));
    paged.push_str(r#","@odata.nextLink":"synthetic-next-page"}"#);
    ui.refresh_fixture(&paged).unwrap();
    assert!(text(status).contains("first page only"));
}

#[expect(
    clippy::too_many_lines,
    reason = "The fixture sequence checks cache, selection, filtering and failure together"
)]
fn exercise_fixture(check_accessibility: bool) {
    let _lock = ui_lock();
    let suffix = if check_accessibility {
        "uia"
    } else {
        "fixture"
    };
    let root = std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-{suffix}",
        std::process::id()
    ));
    let environment = LocalAppData::new(root.clone());

    // SAFETY: A hidden STATIC window belongs only to this test process.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),
            windows_sys::w!(""),
            0,
            0,
            0,
            450,
            724,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let window = Window(hwnd);
    let parent = window.0;
    {
        let mut ui = calendar_ui::CalendarUi::new(parent, 450, 724, 96).unwrap();
        center_today(&mut ui);
        ui.set_test_time(8, 0).unwrap();
        let mut cue = [0_u16; 64];
        // SAFETY: The live edit writes at most the supplied buffer length.
        assert_ne!(
            unsafe {
                SendMessageW(
                    ui.search_window(),
                    EM_GETCUEBANNER,
                    cue.as_mut_ptr() as usize,
                    isize::try_from(cue.len()).unwrap(),
                )
            },
            0
        );
        let cue_end = cue.iter().position(|unit| *unit == 0).unwrap();
        assert_eq!(
            String::from_utf16(&cue[..cue_end]).unwrap(),
            "Search for a calendar event"
        );
        assert_eq!(text(child(parent, 102)), "Search calendar");
        assert!(text(ui.search_window()).is_empty());
        // The loading text waits 50 ms, so a fast answer never flashes it;
        // after the delay it shows once.
        let status = child(parent, calendar_ui::STATUS_ID);
        assert_eq!(text(status), "", "held for 50 ms");
        ui.release_progress().unwrap();
        assert_eq!(text(status), "Loading synthetic fixture...");
        ui.release_progress().unwrap();
        assert_eq!(text(status), "Loading synthetic fixture...");
        ui.refresh().unwrap();
        let grid = child(parent, calendar_ui::GRID_ID);
        let status = child(parent, calendar_ui::STATUS_ID);
        assert!(text(status).starts_with("Synthetic fixture"));
        let timed = events(grid);
        assert!(
            timed
                .iter()
                .any(|value| value.contains("Planning the community garden")
                    && value.contains("Garden room")
                    && value.contains("Busy"))
        );
        let summary = child(parent, calendar_ui::SUMMARY_ID);
        assert!(visible(summary), "the next meeting has a validated action");
        assert_eq!(
            text(summary),
            "Join next \u{b7} Planning the community garden"
        );
        assert_ne!(style(summary) & WS_TABSTOP, 0, "summary is keyboard accessible");
        for index in 0..7 {
            let day = child(parent, calendar_ui::WEEK_ID + index);
            assert_eq!(
                style(day) & WS_DISABLED == 0,
                index == 3 || index == 4,
                "only today and tomorrow are selectable"
            );
        }
        // Dates follow the regional format; UI words stay English.
        let today = time::clock().unwrap().now.date;
        assert_eq!(
            text(child(parent, calendar_ui::WEEK_ID + 3)),
            format!("{}, Today, selected", time::date(today).unwrap())
        );
        assert_search_field(&ui, parent);
        assert!(!visible(child(parent, calendar_ui::ALL_DAY_ID)));
        // No bottom panel: the actions show in the activated block's card.
        ui.select_event(
            calendar_ui::EVENT_ID,
            child(grid, calendar_ui::EVENT_ID),
            false,
        )
        .unwrap();
        assert!(visible(child(parent, calendar_ui::ACTION_ID)));
        assert_eq!(
            text(child(parent, calendar_ui::ACTION_ID)),
            "Join in Teams: Planning the community garden"
        );
        // Escape closes the card first (and keeps the search empty).
        assert!(ui.clear_search().unwrap());
        assert_grid_geometry(&mut ui, parent);
        assert_open_state(&mut ui, parent);
        assert_appearance(&mut ui, parent);
        let expand = |ui: &mut calendar_ui::CalendarUi| {
            ui.select_event(
                calendar_ui::EVENT_ID,
                child(grid, calendar_ui::EVENT_ID),
                false,
            )
            .unwrap();
        };
        expand(&mut ui);
        assert_hover(&mut ui, parent, grid);
        expand(&mut ui);
        let (today, tomorrow, first_event, join) = (
            child(parent, calendar_ui::WEEK_ID + 3),
            child(parent, calendar_ui::WEEK_ID + 4),
            child(grid, calendar_ui::EVENT_ID),
            child(parent, calendar_ui::ACTION_ID),
        );
        // An open card hides the grid: Tab goes from the week to its actions.
        let _ = first_event;
        assert_tab_order(parent, &ui, &[today, tomorrow, join]);
        // Copy link: next to Join, only for an allowed join link.
        let copy = child(parent, calendar_ui::ACTION_ID + 2);
        assert!(visible(copy));
        assert!(text(copy).starts_with("Copy meeting link"));
        assert_tab_order(parent, &ui, &[join, copy]);
        // The user's clipboard is saved first and restored afterwards (also
        // on failure). If it holds data that cannot be restored exactly
        // (for example a bitmap handle), the round trip is skipped rather
        // than clobbering it.
        // The probe expects the fixture status, before the copy checks
        // replace it.
        if check_accessibility {
            assert_visible_accessibility(&mut ui, parent);
        }
        let before = clipboard_text();
        if let Some(restore) = SavedClipboard::take() {
            let copied = (0..20).find_map(|_| {
                if ui.activate(calendar_ui::ACTION_ID + 2).is_ok() {
                    if let Some(value) = clipboard_text() {
                        return Some(value);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
                None
            });
            let copied = copied.expect("the clipboard was unavailable");
            assert!(
                copied.starts_with("https://teams.microsoft.com/"),
                "{copied}"
            );
            assert!(companion::url::AllowedUrl::new(&copied).is_ok());
            assert_eq!(text(child(parent, calendar_ui::STATUS_ID)), "Link copied");
            drop(restore);
            assert_eq!(clipboard_text(), before, "the user's clipboard is restored");
        } else {
            eprintln!("clipboard round trip skipped: contents cannot be restored exactly");
        }
        // A busy clipboard is reported, never announced as copied, and does
        // not close the app.
        {
            let _held = HeldClipboard::new();
            ui.activate(calendar_ui::ACTION_ID + 2).unwrap();
            assert_eq!(
                text(child(parent, calendar_ui::STATUS_ID)),
                "Couldn't copy the link"
            );
        }

        assert!(ui.select_day(calendar_ui::WEEK_ID).is_err());
        // Today shown: a passive badge, no "Go to today" button.
        assert!(!visible(child(parent, calendar_ui::TODAY_ID)));
        ui.select_day(calendar_ui::WEEK_ID + 4).unwrap();
        let go_today = child(parent, calendar_ui::TODAY_ID);
        assert!(visible(go_today));
        assert_eq!(text(go_today), "Go to today");
        assert_tab_order(
            parent,
            &ui,
            &[go_today, child(parent, calendar_ui::WEEK_ID + 4)],
        );
        let lane = child(parent, calendar_ui::ALL_DAY_ID);
        assert!(visible(lane));
        assert!(text(child(lane, calendar_ui::EVENT_ID)).contains("Museum day"));
        assert!(text(child(grid, calendar_ui::EVENT_ID + 1)).contains("Observing the night sky"));
        assert!(rectangle(lane).bottom <= rectangle(grid).top);
        assert!(!visible(child(parent, calendar_ui::ACTION_ID)));
        // No bottom panel: actions wait for the block's card.
        assert!(!visible(child(parent, calendar_ui::ACTION_ID + 1)));
        assert!(text(child(parent, calendar_ui::WEEK_ID + 4)).ends_with("Tomorrow, selected"));
        assert_tab_order(
            parent,
            &ui,
            &[
                child(lane, calendar_ui::EVENT_ID),
                child(grid, calendar_ui::EVENT_ID + 1),
            ],
        );
        render(&ui, parent, theme(false, false), 1, "calendar-tomorrow");
        render(&ui, parent, theme(true, false), 1, "calendar-tomorrow-dark");
        render(
            &ui,
            parent,
            theme(false, true),
            1,
            "calendar-tomorrow-contrast",
        );
        ui.select_event(
            calendar_ui::EVENT_ID + 1,
            child(grid, calendar_ui::EVENT_ID + 1),
            false,
        )
        .unwrap();
        assert!(visible(child(parent, calendar_ui::ACTION_ID + 1)));
        // No join link: no Join or Copy link in the card.
        assert!(!visible(child(parent, calendar_ui::ACTION_ID)));
        assert!(!visible(child(parent, calendar_ui::ACTION_ID + 2)));
        render(&ui, parent, theme(false, false), 1, "calendar-card");
        render(&ui, parent, theme(true, false), 1, "calendar-card-dark");
        render(&ui, parent, theme(false, true), 1, "calendar-card-contrast");
        assert!(ui.clear_search().unwrap(), "Escape closes the card");
        ui.select_day(calendar_ui::TODAY_ID).unwrap();
        assert!(!visible(go_today));
        assert!(text(child(parent, calendar_ui::WEEK_ID + 3)).ends_with("Today, selected"));
        // Organizer, answers and recurrence are named, not only drawn.
        let planning = child(grid, calendar_ui::EVENT_ID);
        let name = text(planning);
        assert!(name.contains("Planning the community garden"), "{name}");
        assert!(
            name.contains(
                "Organizer: Synthetic Robin. 4 invited, 1 accepted, 1 tentative, 1 declined"
            ),
            "{name}"
        );
        assert!(
            events(grid)
                .iter()
                .any(|value| value.contains("Library volunteers") && value.contains("Recurring")),
        );
        ui.select_event(calendar_ui::EVENT_ID, planning, false)
            .unwrap();
        // Activation moves focus into the card: its first action.
        // SAFETY: GetFocus reads this thread's focus window.
        assert_eq!(unsafe { GetFocus() }, child(parent, calendar_ui::ACTION_ID));
        render(&ui, parent, theme(false, false), 1, "calendar-invitees");
        render(&ui, parent, theme(true, false), 1, "calendar-invitees-dark");
        render(
            &ui,
            parent,
            theme(false, true),
            1,
            "calendar-invitees-contrast",
        );
        assert!(ui.clear_search().unwrap(), "Escape closes the card");

        ui.refresh_fixture("{").unwrap();
        assert!(text(status).contains("actions unavailable"));
        assert!(!visible(child(parent, calendar_ui::ACTION_ID)));
        assert!(!visible(child(parent, calendar_ui::ACTION_ID + 1)));
        ui.refresh().unwrap();
        // SAFETY: The live search control copies the static UTF-16 value.
        assert_ne!(
            unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("GARDEN")) },
            0
        );
        ui.search_changed().unwrap();
        let filtered = events(grid);
        assert!(
            filtered
                .iter()
                .any(|value| value.contains("Planning the community garden"))
        );
        assert!(
            !filtered
                .iter()
                .any(|value| value.contains("Library volunteers"))
        );
        assert_first_page_is_recorded(&mut ui, status);

        // The first Escape clears a non-empty search; then it closes.
        assert_eq!(text(ui.search_window()), "GARDEN");
        let focused = child(grid, calendar_ui::EVENT_ID);
        // SAFETY: The event proxy is a live child owned by this thread.
        unsafe { SetFocus(focused) };
        // SAFETY: GetFocus reads this thread's focus window.
        assert_eq!(unsafe { GetFocus() }, focused, "test focuses an event");
        assert!(ui.clear_search().unwrap(), "Escape clears the search first");
        assert!(text(ui.search_window()).is_empty());
        // Clearing rebuilds the proxies; focus returns to the same event.
        // SAFETY: GetFocus reads this thread's focus window.
        let refocused = unsafe { GetFocus() };
        assert!(text(refocused).contains("Planning the community garden"));
        assert!(
            events(grid)
                .iter()
                .any(|value| value.contains("Library volunteers")),
            "clearing restores every event"
        );
        assert!(
            !ui.clear_search().unwrap(),
            "empty search lets Escape close"
        );

        // SAFETY: The live search control copies the static empty value.
        assert_ne!(
            unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("")) },
            0
        );
        ui.search_changed().unwrap();
        ui.refresh_fixture(include_str!(r"..\..\fixtures\calendar\hostile.json"))
            .unwrap();
        let hostile = events(grid).join("\n");
        assert!(hostile.contains("<script>Not markup</script>"));
        assert!(hostile.contains("Unavailable link: javascript:alert(1)"));
        assert!(!visible(child(parent, calendar_ui::ACTION_ID)));
        assert!(!visible(child(parent, calendar_ui::ACTION_ID + 1)));
        render(&ui, parent, theme(false, false), 1, "calendar-hostile");
        ui.refresh_fixture(concat!(
            r#"{"value":[{"subject":"Q&A","#,
            r#""start":{"dateTime":"{{TODAY}}T09:00:00.0000000","timeZone":"{{LOCAL_TIME_ZONE}}"},"#,
            r#""end":{"dateTime":"{{TODAY}}T09:30:00.0000000","timeZone":"{{LOCAL_TIME_ZONE}}"},"#,
            r#""isAllDay":false,"isCancelled":false,"showAs":"busy","#,
            r#""location":{"displayName":"R&D lab"},"#,
            r#""onlineMeetingProvider":"teamsForBusiness","#,
            r#""onlineMeeting":{"joinUrl":"https://teams.microsoft.com/meet/synthetic-qa"},"#,
            r#""webLink":"https://example.com/?a=1&b=2"}]}"#
        ))
        .unwrap();
        // Untrusted "&" is escaped in every native name, so it can never
        // become a one-key mnemonic or vanish from a screen reader.
        assert_eq!(
            text(child(parent, calendar_ui::ACTION_ID)),
            "Join in Teams: Q&&A"
        );
        assert_eq!(
            text(child(parent, calendar_ui::ACTION_ID + 1)),
            "Open in Outlook on the web: Q&&A"
        );
        let name = text(child(grid, calendar_ui::EVENT_ID));
        assert!(name.contains("Q&&A"), "{name}");
        assert!(name.contains("R&&D lab"), "{name}");
        assert!(
            name.contains("Unavailable link: https://example.com/?a=1&&b=2"),
            "{name}"
        );
        assert_eq!(name.matches('&').count() % 2, 0, "no single ampersand");
        assert_first_page_is_recorded(&mut ui, status);
    }
    {
        let mut ui = calendar_ui::CalendarUi::new(parent, 450, 724, 96).unwrap();
        center_today(&mut ui);
        let status = child(parent, calendar_ui::STATUS_ID);
        // The cached state still loads: held 50 ms like any progress text.
        assert_eq!(text(status), "");
        ui.release_progress().unwrap();
        assert!(text(status).contains("Cached "));
        assert!(text(status).contains("first page only"));
        assert!(!visible(child(parent, calendar_ui::ACTION_ID)));
        assert!(
            events(child(parent, calendar_ui::GRID_ID))
                .iter()
                .any(|value| value.contains("Planning the community garden"))
        );
        assert_first_page_is_not_complete(&mut ui, parent);
    }
    drop(window);
    drop(environment);
    assert!(!root.exists());
}

#[test]
fn fixture_search_and_cached_first_state_work_without_an_interactive_desktop() {
    exercise_fixture(false);
}

#[test]
#[ignore = "requires a connected Windows desktop"]
fn native_controls_expose_required_accessibility_patterns_and_names() {
    exercise_fixture(true);
}

#[test]
fn dates_follow_the_regional_locale_while_ui_strings_stay_english() {
    // UI strings are English (the display language, English-only for now);
    // dates use the regional format, as in Windows and Outlook. The fixture
    // test checks the English labels around the user-locale date.
    let date = companion::calendar::Date::new(2026, 11, 6).unwrap();
    let norwegian = time::date_in("nb-NO", date).unwrap();
    assert!(
        norwegian.contains("fredag") && norwegian.contains("november"),
        "{norwegian}"
    );
    let german = time::date_in("de-DE", date).unwrap();
    assert!(
        german.contains("Freitag") && german.contains("November"),
        "{german}"
    );
}

#[test]
fn week_arrows_move_the_strip_within_the_days_with_data() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    let _lock = ui_lock();
    let root = std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-weeks",
        std::process::id()
    ));
    let _environment = LocalAppData::new(root);
    // SAFETY: A hidden STATIC window belongs only to this test process.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),
            windows_sys::w!(""),
            0,
            0,
            0,
            450,
            724,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let window = Window(hwnd);
    let parent = window.0;
    let mut ui = calendar_ui::CalendarUi::new(parent, 450, 724, 96).unwrap();
    center_today(&mut ui);
    let (previous, next) = (
        child(parent, calendar_ui::PREVIOUS_WEEK_ID),
        child(parent, calendar_ui::PREVIOUS_WEEK_ID + 1),
    );
    // SAFETY: IsWindowEnabled reads the state of this test's live controls.
    let enabled = |control: HWND| unsafe { IsWindowEnabled(control) } != 0;
    assert_eq!(text(previous), "Previous week");
    assert_eq!(text(next), "Next week");
    // The fixture has today and tomorrow only: both inside the strip.
    assert!(!enabled(previous) && !enabled(next));
    ui.set_test_time(8, 0).unwrap();
    ui.use_live().unwrap();
    // Live mode reaches a year either side of today: days outside the
    // store's three weeks load on demand, so both arrows are available.
    assert!(enabled(previous) && enabled(next));
    let first_day = || text(child(parent, calendar_ui::WEEK_ID));
    let start = first_day();
    for _ in 0..5 {
        ui.shift_week(calendar_ui::PREVIOUS_WEEK_ID + 1).unwrap();
    }
    assert_ne!(first_day(), start);
    assert!(enabled(previous) && enabled(next));
    // A day far outside the window can be chosen; after the 50 ms loading
    // delay it shows a loading note until its days arrive (the test has no
    // worker result to wait for).
    ui.select_day(calendar_ui::WEEK_ID + 2).unwrap();
    ui.release_progress().unwrap();
    assert!(text(child(parent, calendar_ui::GRID_ID)).contains("Loading..."));
    // "Go to today" restores the strip.
    ui.select_day(calendar_ui::TODAY_ID).unwrap();
    assert_eq!(first_day(), start);
    assert!(text(child(parent, calendar_ui::WEEK_ID + 3)).contains("Today"));
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One sequence walks the card, both views and the month grid"
)]
fn the_card_closes_and_views_and_months_switch() {
    let _lock = ui_lock();
    let root = std::env::temp_dir().join(format!(
        "opencompanion-ui-test-{}-views",
        std::process::id()
    ));
    let _environment = LocalAppData::new(root);
    // SAFETY: A hidden STATIC window belongs only to this test process.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),
            windows_sys::w!(""),
            0,
            0,
            0,
            450,
            724,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let window = Window(hwnd);
    let parent = window.0;
    let mut ui = calendar_ui::CalendarUi::new(parent, 450, 724, 96).unwrap();
    center_today(&mut ui);
    ui.set_test_time(8, 0).unwrap();
    ui.refresh().unwrap();
    let grid = child(parent, calendar_ui::GRID_ID);
    let back = child(parent, calendar_ui::CLOSE_ID);
    let light = theme(false, false);

    // "Back" closes the day's card and returns focus to its block.
    assert!(!visible(back));
    let garden = child(grid, calendar_ui::EVENT_ID);
    ui.select_event(calendar_ui::EVENT_ID, garden, false)
        .unwrap();
    assert!(visible(back) && !visible(grid));
    assert_eq!(text(back), "Back");
    assert!(ui.close_card().unwrap());
    assert!(!visible(back) && visible(grid));
    // SAFETY: GetFocus reads this thread's focus window.
    assert_eq!(unsafe { GetFocus() }, child(grid, calendar_ui::EVENT_ID));
    assert!(!ui.close_card().unwrap(), "nothing left to close");

    // The view button names the view; Agenda lists the days as rows.
    let view = child(parent, calendar_ui::VIEW_ID);
    assert_eq!(text(view), "View: Day");
    ui.set_view(calendar_ui::View::Agenda).unwrap();
    assert_eq!(ui.current_view(), calendar_ui::View::Agenda);
    assert_eq!(text(view), "View: Agenda");
    assert!(!visible(child(grid, calendar_ui::HOURS_ID)), "no hour list");
    let rows = events(grid);
    assert!(rows.len() >= 2, "today's and tomorrow's events: {rows:?}");
    assert!(
        rows.iter()
            .any(|row| row.contains("Planning the community garden"))
    );
    render(&ui, parent, light, 1, "calendar-agenda");
    render(&ui, parent, theme(true, false), 1, "calendar-agenda-dark");
    render(
        &ui,
        parent,
        theme(false, true),
        1,
        "calendar-agenda-contrast",
    );
    // Activating a row expands it in place; activating it again closes it.
    let first = child(grid, calendar_ui::EVENT_ID);
    ui.select_event(calendar_ui::EVENT_ID, first, false)
        .unwrap();
    assert!(visible(grid), "an expanded row stays in its list");
    assert!(visible(child(parent, calendar_ui::ACTION_ID + 1)), "Open");
    assert!(!visible(back), "rows have no Back");
    render(&ui, parent, light, 1, "calendar-agenda-expanded");
    render(
        &ui,
        parent,
        theme(true, false),
        1,
        "calendar-agenda-expanded-dark",
    );
    render(
        &ui,
        parent,
        theme(false, true),
        1,
        "calendar-agenda-expanded-contrast",
    );
    ui.select_event(calendar_ui::EVENT_ID, first, false)
        .unwrap();
    assert!(!visible(child(parent, calendar_ui::ACTION_ID + 1)));
    // Every row stays reachable even when scrolled out of view (the list
    // container clips it).
    ui.layout(450, 400, 96).unwrap();
    ui.scroll_by(10_000).unwrap();
    assert!(ui.scroll_position() > 0);
    let shown = (0..rows.len())
        .filter(|index| visible(find(grid, calendar_ui::EVENT_ID + index)))
        .count();
    assert_eq!(shown, rows.len(), "no row leaves the tab order");
    // Choosing a date in the agenda starts at that day's heading.
    let tomorrow = (0..7)
        .find(|index| text(child(parent, calendar_ui::WEEK_ID + index)).contains("Tomorrow"))
        .unwrap();
    ui.select_day(calendar_ui::WEEK_ID + tomorrow).unwrap();
    assert_eq!(ui.scroll_position(), 0);
    ui.layout(450, 724, 96).unwrap();
    ui.select_day(calendar_ui::TODAY_ID).unwrap();
    ui.set_view(calendar_ui::View::Day).unwrap();
    assert!(visible(child(grid, calendar_ui::HOURS_ID)));

    // The date heading opens the month grid: six weeks, month arrows.
    let heading = child(parent, calendar_ui::DATE_ID);
    assert!(text(heading).ends_with("Choose a date"));
    assert!(!visible(child(parent, calendar_ui::WEEK_ID + 7)));
    ui.toggle_month().unwrap();
    assert!(text(heading).ends_with("Close the month"));
    assert!(visible(child(
        parent,
        calendar_ui::WEEK_ID + calendar_ui::DAYS - 1
    )));
    assert_eq!(
        text(child(parent, calendar_ui::PREVIOUS_WEEK_ID)),
        "Previous month"
    );
    render(&ui, parent, light, 1, "calendar-month");
    render(&ui, parent, theme(true, false), 1, "calendar-month-dark");
    render(
        &ui,
        parent,
        theme(false, true),
        1,
        "calendar-month-contrast",
    );
    // Choosing a date closes the grid and shows that day.
    let today = time::clock().unwrap().now.date;
    let index = (0..calendar_ui::DAYS)
        .find(|index| text(child(parent, calendar_ui::WEEK_ID + index)).contains("Today"))
        .unwrap();
    ui.select_day(calendar_ui::WEEK_ID + index).unwrap();
    assert!(!visible(child(parent, calendar_ui::WEEK_ID + 7)));
    assert!(text(heading).ends_with("Choose a date"));
    assert!(text(child(parent, calendar_ui::WEEK_ID + 3)).contains(&time::date(today).unwrap()));
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One sequence checks refresh, failure, search and account states"
)]
fn live_outcomes_drive_cache_states_and_search_results() {
    let _lock = ui_lock();
    let root =
        std::env::temp_dir().join(format!("opencompanion-ui-test-{}-live", std::process::id()));
    let _environment = LocalAppData::new(root);
    // SAFETY: A hidden STATIC window belongs only to this test process.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),
            windows_sys::w!(""),
            0,
            0,
            0,
            450,
            724,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let window = Window(hwnd);
    let parent = window.0;
    let mut ui = calendar_ui::CalendarUi::new(parent, 450, 724, 96).unwrap();
    center_today(&mut ui);
    ui.set_test_time(8, 0).unwrap();
    ui.use_live().unwrap();
    let clock = time::clock().unwrap();
    let agenda = || {
        let input = companion::calendar::prepare_fixture(
            include_str!(r"..\..\fixtures\calendar\agenda.json"),
            clock.now.date,
            &clock.zone,
        )
        .unwrap();
        let zone = time::current_zone().unwrap();
        let times =
            companion::calendar::from_wall(&clock.zone, |local| time::to_utc_in(&zone, local).ok());
        let mut calendar = companion::calendar::parse(
            input.as_bytes(),
            &times,
            companion::calendar::Source::Graph,
        )
        .unwrap();
        calendar.cached_at = Some(clock.now);
        calendar
    };
    let status = child(parent, calendar_ui::STATUS_ID);
    let grid = child(parent, calendar_ui::GRID_ID);
    let directory = std::path::PathBuf::from(std::ffi::OsString::from_wide(
        &cache::default_directory().unwrap(),
    ));

    // A refresh shows live data with actions. The worker stored it before
    // its delta link; the UI never writes the shared store.
    ui.deliver(live::Outcome::Refresh(Ok(live::Agenda {
        cached: false,
        calendar: agenda(),
        note: live::Note::Stored,
        object: calendar_ui::CalendarUi::TEST_ACCOUNT.to_string(),
    })))
    .unwrap();
    assert!(text(status).starts_with("Updated "), "{}", text(status));
    ui.select_event(
        calendar_ui::EVENT_ID,
        child(grid, calendar_ui::EVENT_ID),
        false,
    )
    .unwrap();
    assert!(visible(child(parent, calendar_ui::ACTION_ID)));
    assert!(!directory.join("calendar.bin").exists());
    assert!(!directory.join("sync.bin").exists());
    ui.deliver(live::Outcome::Refresh(Ok(live::Agenda {
        cached: false,
        calendar: agenda(),
        note: live::Note::StoreUnavailable,
        object: calendar_ui::CalendarUi::TEST_ACCOUNT.to_string(),
    })))
    .unwrap();
    assert!(
        text(status).ends_with(" \u{b7} account couldn't be confirmed; actions unavailable"),
        "{}",
        text(status)
    );

    // A failure keeps the text but removes every action.
    for (cause, label, detail) in [
        (
            Cause::Transport(Stage::Connect, 12029),
            "Offline",
            "WinHTTP 12029 at connect",
        ),
        (Cause::Http(401), "Sign-in required", "HTTP 401"),
        (Cause::Http(403), "No access to this calendar", "HTTP 403"),
        (Cause::Http(500), "Couldn't refresh", "HTTP 500"),
        (Cause::Http(504), "Microsoft Graph is busy", "HTTP 504"),
        (
            Cause::Deferred(companion::calendar::DateTime::parse("2030-05-14T10:15:00").unwrap()),
            "Microsoft Graph is busy until ",
            "waiting until 2030-05-14T10:15:00Z",
        ),
    ] {
        ui.deliver(live::Outcome::Refresh(Err(cause))).unwrap();
        assert!(text(status).starts_with(label), "{}", text(status));
        // Debug builds show the technical cause in small text.
        assert_eq!(ui.diagnostic(), detail);
        assert!(!visible(child(parent, calendar_ui::ACTION_ID)));
        assert!(
            events(grid)
                .iter()
                .any(|value| value.contains("Planning the community garden"))
        );
    }

    // Typing filters this view; Graph results then replace it.
    let to_local = |utc: companion::calendar::DateTime| Some(utc);
    let results = companion::calendar::parse_search(
        include_bytes!(r"..\..\fixtures\calendar\search.json"),
        to_local,
    )
    .unwrap();
    // A search started for the earlier query answers during the next
    // query's debounce: its result never lands in the newer query.
    let earlier = ui.search_generation();
    // SAFETY: The live search control copies the static UTF-16 value.
    assert_ne!(
        unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("garden")) },
        0
    );
    ui.search_changed().unwrap();
    ui.deliver(live::Outcome::Search(earlier, Ok(results.clone())))
        .unwrap();
    assert!(
        !events(grid)
            .iter()
            .any(|value| value.contains("Garden committee")),
        "a result for an earlier query is ignored"
    );
    ui.deliver(live::Outcome::Search(7, Ok(results.clone())))
        .unwrap();
    assert!(
        !events(grid)
            .iter()
            .any(|value| value.contains("Garden committee")),
        "a stale generation is ignored"
    );
    ui.deliver(live::Outcome::Search(ui.search_generation(), Ok(results)))
        .unwrap();
    assert_eq!(text(status), "Search results \u{b7} partial");
    let rows = events(grid);
    // The local matches first, then Graph's results in Graph's order.
    assert!(rows.len() > 2, "{rows:?}");
    let (local, server) = rows.split_at(rows.len() - 2);
    assert!(
        local
            .iter()
            .all(|row| row.to_lowercase().contains("garden")),
        "{local:?}"
    );
    assert!(server[0].contains("Garden committee") && server[0].contains("Garden room"));
    assert!(
        server[0]
            .contains(&time::date(companion::calendar::Date::new(2030, 5, 14).unwrap()).unwrap())
    );
    assert!(server[1].contains("Garden open day"));
    assert!(
        !rows.iter().any(|value| value.contains("seeds")),
        "summaries are never shown"
    );
    render(&ui, parent, theme(true, false), 1, "calendar-search-dark");
    render(
        &ui,
        parent,
        theme(false, true),
        1,
        "calendar-search-contrast",
    );
    let surface = render(&ui, parent, theme(false, false), 1, "calendar-search");
    assert!(
        surface.contains_color(0x0061_6161, 8),
        "result text is drawn"
    );
    ui.deliver(live::Outcome::Search(
        ui.search_generation(),
        Err(Cause::Transport(Stage::Send, 12007)),
    ))
    .unwrap();
    assert!(text(status).starts_with("Offline \u{b7} showing matches"));

    // Clearing the search returns to the agenda.
    assert!(ui.clear_search().unwrap());
    assert!(
        text(status).starts_with("Microsoft Graph is busy"),
        "the agenda state returns"
    );
    assert!(
        events(grid)
            .iter()
            .any(|value| value.contains("Planning the community garden"))
    );

    render(
        &ui,
        parent,
        theme(false, false),
        1,
        "calendar-failure-debug",
    );

    // Graph names another account: the worker cleared the store.
    ui.deliver(live::Outcome::Refresh(Ok(live::Agenda {
        cached: false,
        calendar: agenda(),
        note: live::Note::AccountChanged,
        object: "test-account-b".to_string(),
    })))
    .unwrap();
    assert!(text(status).contains("account changed, cache cleared"));
    assert!(ui.diagnostic().is_empty(), "success clears the diagnostic");
    drop(ui);
}
