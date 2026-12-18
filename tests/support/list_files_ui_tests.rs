/// Renders the list component alone, as `render` does for Calendar.
fn render_list(ui: &list_ui::ListUi, parent: HWND, theme: window::Theme, name: &str) -> Surface {
    render_list_with(ui, parent, theme, name, &list_ui::Photos::default())
}

fn render_list_with(
    ui: &list_ui::ListUi,
    parent: HWND,
    theme: window::Theme,
    name: &str,
    photos: &list_ui::Photos,
) -> Surface {
    let surface = draw_list(ui, parent, theme, photos);
    surface.record(name);
    surface
}

/// Draws the list component offscreen without recording it.
fn draw_list(
    ui: &list_ui::ListUi,
    parent: HWND,
    theme: window::Theme,
    photos: &list_ui::Photos,
) -> Surface {
    let (width, height) = (450, 500);
    let surface = Surface::new(width, height);
    let mut renderer = com::Renderer::new(parent, 96, 450, 500).unwrap();
    let bounds = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    renderer
        .paint_dc(surface.dc, bounds, palette::palette(theme).base, |canvas| {
            ui.paint(canvas, theme, photos);
        })
        .unwrap();
    surface
}

/// The pinned locale name, for render file names.
fn user_locale() -> String {
    golden::LOCALE.to_owned()
}

/// WCAG relative luminance contrast between two colours.
fn contrast(first: com::Color, second: com::Color) -> f32 {
    let luminance = |color: com::Color| {
        let channel = |value: f32| {
            if value <= 0.039_28 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(color.red) + 0.7152 * channel(color.green) + 0.0722 * channel(color.blue)
    };
    let (a, b) = (luminance(first), luminance(second));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The list view's item count.
fn item_count(ui: &list_ui::ListUi) -> usize {
    // SAFETY: The list view is a live child of the test window.
    let count = unsafe {
        SendMessageW(
            ui.view(),
            windows_sys::Win32::UI::Controls::LVM_GETITEMCOUNT,
            0,
            0,
        )
    };
    usize::try_from(count).unwrap()
}

/// The name the list view gets for an item, through the same
/// `LVN_GETDISPINFOW` request Windows sends for UI Automation.
fn item_name(ui: &mut list_ui::ListUi, index: usize) -> String {
    use windows_sys::Win32::UI::Controls::{LVIF_TEXT, LVN_GETDISPINFOW, NMLVDISPINFOW};
    let mut buffer = vec![0_u16; 1024];
    // SAFETY: NMLVDISPINFOW is plain data; zero is valid for every member.
    let mut info: NMLVDISPINFOW = unsafe { core::mem::zeroed() };
    info.hdr.hwndFrom = ui.view();
    info.hdr.code = LVN_GETDISPINFOW;
    info.item.mask = LVIF_TEXT;
    info.item.iItem = i32::try_from(index).unwrap();
    info.item.pszText = buffer.as_mut_ptr();
    info.item.cchTextMax = 1024;
    // SAFETY: The header is a complete LVN_GETDISPINFOW structure whose text
    // buffer outlives the call.
    unsafe { ui.notify(&raw const info.hdr) };
    let length = buffer.iter().position(|&unit| unit == 0).unwrap();
    String::from_utf16(&buffer[..length]).unwrap()
}

/// The list view's focused item.
fn focused_item(ui: &list_ui::ListUi) -> Option<usize> {
    use windows_sys::Win32::UI::Controls::{LVM_GETNEXTITEM, LVNI_FOCUSED};
    // SAFETY: The list view is a live child of the test window.
    let index = unsafe {
        SendMessageW(
            ui.view(),
            LVM_GETNEXTITEM,
            usize::MAX,
            isize::try_from(LVNI_FOCUSED).unwrap(),
        )
    };
    usize::try_from(index).ok()
}

#[test]
fn acrylic_tint_keeps_text_contrast_over_the_worst_backdrop() {
    // DWM's Acrylic luminosity layer keeps the light material bright and the
    // dark one dark: the worst backdrops behind the tint are taken as 0xb4
    // (light) and 0x8c (dark); the brightest dark Acrylic measured on a real
    // machine was about 0x79.
    for (dark, backdrop) in [(false, 0xb4), (true, 0x8c)] {
        let theme = theme(dark, false);
        let colors = palette::palette(theme);
        let tint = palette::material(theme);
        assert_eq!(
            (tint.red, tint.green, tint.blue),
            (colors.base.red, colors.base.green, colors.base.blue)
        );
        assert!(tint.alpha > 0.0 && tint.alpha < 1.0, "frosted, not opaque");
        let under = f32::from(u8::try_from(backdrop).unwrap()) / 255.0;
        let over = |value: f32| value * tint.alpha + under * (1.0 - tint.alpha);
        let surface = com::Color {
            red: over(tint.red),
            green: over(tint.green),
            blue: over(tint.blue),
            alpha: 1.0,
        };
        for (name, color) in [
            ("text", colors.text),
            ("text2", colors.text2),
            ("text3", colors.text3),
            ("accent", colors.accent),
        ] {
            let ratio = contrast(color, surface);
            assert!(ratio >= 4.5, "{name} dark={dark}: {ratio}");
        }
    }
}

#[test]
fn list_colours_meet_contrast() {
    use companion::files::Kind;
    for dark in [false, true] {
        let theme = theme(dark, false);
        let colors = palette::palette(theme);
        for index in 0..companion::list::AVATAR_COLORS {
            let (fill, ink) = list_ui::avatar_colors(index, theme);
            assert!(contrast(fill, ink) >= 4.5, "avatar {index} dark={dark}");
        }
        for kind in [
            Kind::Word,
            Kind::Excel,
            Kind::PowerPoint,
            Kind::Pdf,
            Kind::Other,
        ] {
            let color = list_ui::kind_color(kind, theme);
            for background in [colors.base, colors.subtle_hover] {
                assert!(contrast(color, background) >= 3.0, "{kind:?} dark={dark}");
            }
        }
    }
}

/// Bitmap support (redesign Phase 1): Graph photos (JPEG, PNG) and shell
/// file-type icons decode through WIC; the canvas draws them clipped to a
/// circle (avatars) or as a tile. Hostile input fails closed.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "Decode, icon and drawing checks share one COM apartment"
)]
fn photos_and_shell_icons_decode_and_draw_as_circles_or_tiles() {
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    use windows_sys::Win32::UI::Shell::{
        SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
    };
    let _lock = ui_lock();
    // SAFETY: Initializes COM for WIC on this test thread; balanced below.
    let com_ready = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    } >= 0;
    let jpeg = com::decode(include_bytes!(r"..\..\fixtures\images\avatar-48.jpg")).unwrap();
    assert_eq!(
        (jpeg.width, jpeg.height, jpeg.pixels.len()),
        (48, 48, 48 * 48 * 4)
    );
    let png_bytes = include_bytes!(r"..\..\fixtures\images\avatar-96.png");
    let png = com::decode(png_bytes).unwrap();
    assert_eq!((png.width, png.height), (96, 96));
    // The system decoder may fill a truncated PNG's missing rows; the
    // result is then still exactly the declared, bounded size.
    if let Ok(partial) = com::decode(&png_bytes[..png_bytes.len() / 2]) {
        assert_eq!(partial.pixels.len(), 96 * 96 * 4);
    }
    for hostile in [
        &[][..],
        b"<html>not an image</html>",
        &[0xff_u8, 0xd8, 0xff, 0xe0, 0, 0x10][..],
    ] {
        assert!(com::decode(hostile).is_err(), "{} bytes", hostile.len());
    }
    assert!(com::decode(&vec![0_u8; com::MAX_ENCODED + 1]).is_err());
    // A file-type icon by extension alone: no file is touched.
    let mut info = SHFILEINFOW::default();
    // SAFETY: The extension is NUL-terminated; the output is a writable
    // local of the size passed.
    let found = unsafe {
        SHGetFileInfoW(
            windows_sys::w!(".docx"),
            FILE_ATTRIBUTE_NORMAL,
            &raw mut info,
            u32::try_from(size_of::<SHFILEINFOW>()).unwrap(),
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
        )
    };
    assert_ne!(found, 0);
    let icon = com::image::from_icon(info.hIcon);
    // SAFETY: The icon was returned to this test, which destroys it once.
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(info.hIcon) };
    let icon = icon.unwrap();
    assert!(icon.width >= 16 && icon.width == icon.height);
    assert!(com::image::from_icon(ptr::null_mut()).is_err());

    // SAFETY: A hidden STATIC window belongs only to this test process.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),
            windows_sys::w!(""),
            0,
            0,
            0,
            160,
            60,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let _window = Window(hwnd);
    let surface = Surface::new(160, 60);
    let mut renderer = com::Renderer::new(hwnd, 96, 160, 60).unwrap();
    let bounds = RECT {
        left: 0,
        top: 0,
        right: 160,
        bottom: 60,
    };
    let white = window::color_from_colorref(0x00ff_ffff);
    renderer
        .paint_dc(surface.dc, bounds, white, |canvas| {
            canvas.image(&png, [0, 0, 48, 48], true);
            canvas.image(&jpeg, [56, 0, 104, 48], false);
            canvas.image(&icon, [112, 0, 144, 32], false);
        })
        .unwrap();
    let near = |actual: u32, expected: u32| {
        let (a, e) = (actual.to_le_bytes(), expected.to_le_bytes());
        (0..3).all(|i| a[i].abs_diff(e[i]) <= 40)
    };
    // Circle: gold centre, green ring inside, white outside the circle.
    assert!(
        near(surface.pixel(24, 24), 0x0000_d7ff),
        "{:x}",
        surface.pixel(24, 24)
    );
    assert!(
        near(surface.pixel(24, 3), 0x0040_8020),
        "{:x}",
        surface.pixel(24, 3)
    );
    assert_eq!(
        surface.pixel(1, 1),
        0x00ff_ffff,
        "corner outside the circle"
    );
    // Tile: the photo's corner is drawn.
    assert!(
        near(surface.pixel(57, 1), 0x0040_8020),
        "{:x}",
        surface.pixel(57, 1)
    );
    assert_ne!(surface.pixel(128, 16), 0x00ff_ffff, "the icon is drawn");
    surface.record("images");
    if com_ready {
        // SAFETY: Balances the successful CoInitializeEx above.
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    }
}

/// Duplicate rows while scrolling (Phase 0 of the redesign run): a 500-row
/// list, scrolled by wheel steps from top to bottom, draws every row once
/// per frame, in order, and together the frames draw every row. Repeated
/// IDs in the input are shown once.
#[test]
fn a_500_row_list_draws_each_row_once_and_in_order_while_scrolling() {
    use companion::list::{Leading, Row};
    let _lock = ui_lock();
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
            500,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let _window = Window(hwnd);
    let locale = search::Locale::named("en-US");
    let row = |index: usize| {
        Row::new(
            format!("id-{index}"),
            Leading::Avatar {
                initials: None,
                color: 0,
            },
            &format!("Row {index:03}"),
            "",
            true,
        )
    };
    let mut rows: Vec<Row> = (0..500).map(row).collect();
    // Repeats in the local tier and across tiers are dropped.
    rows.insert(10, row(3));
    let server = vec![row(499), row(7)];
    let mut ui = list_ui::ListUi::new(
        hwnd,
        list_ui::Style::People,
        [0, 20, 450, 480],
        96,
        2010,
        "Rows",
    )
    .unwrap();
    ui.set_rows(rows, server, "", &locale).unwrap();
    assert_eq!(ui.list().len(), 500);
    let index = |text: &str| {
        text.strip_prefix("Row ")
            .and_then(|n| n.parse::<usize>().ok())
    };
    let mut seen = vec![0_u32; 500];
    let mut frames = 0;
    loop {
        let _ = com::take_drawn();
        // The first frame is the golden; the scrolled frames are checked by
        // the drawn rows below.
        if frames == 0 {
            render_list(&ui, hwnd, theme(false, false), "list-500");
        } else {
            draw_list(&ui, hwnd, theme(false, false), &list_ui::Photos::default());
        }
        let drawn: Vec<usize> = com::take_drawn()
            .iter()
            .filter_map(|text| index(text))
            .collect();
        assert!(!drawn.is_empty());
        assert!(
            drawn.windows(2).all(|pair| pair[1] == pair[0] + 1),
            "one frame draws consecutive rows once: {drawn:?}"
        );
        for row in drawn {
            seen[row] += 1;
        }
        frames += 1;
        let before = ui.list().scroll();
        ui.scroll_by(120).unwrap();
        if ui.list().scroll() == before {
            break;
        }
    }
    assert!(frames > 20, "the walk scrolled through the list");
    assert!(seen.iter().all(|count| *count >= 1), "every row was drawn");
}

/// Turns this test thread's animations back off when a motion test ends,
/// even when it fails.
struct Animations;

impl Drop for Animations {
    fn drop(&mut self) {
        motion::set_enabled(false);
    }
}

/// A list's vertical scroll origin in the native proxy, in pixels.
fn list_origin(ui: &list_ui::ListUi) -> i32 {
    use windows_sys::Win32::UI::Controls::LVM_GETORIGIN;
    let mut origin = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
    // SAFETY: The list view is live; the point is a local out-parameter.
    unsafe { SendMessageW(ui.view(), LVM_GETORIGIN, 0, (&raw mut origin) as isize) };
    origin.y
}

/// Fluent motion in the list (docs/ux-spec.md, "Motion"): the hover card
/// fades in and out and then stops animating, a quick action shows pressed
/// while the button is down, and a wheel turn glides in pixel steps with
/// the proxy's origin moving with every frame. Without the system's
/// animation setting everything is final at once.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One walk through the list's hover, press and wheel motion"
)]
fn list_hover_fades_presses_and_wheel_glides_end_where_the_proxy_is() {
    use companion::list::{Leading, Row};
    let _lock = ui_lock();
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
            500,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let _window = Window(hwnd);
    let locale = search::Locale::named("en-US");
    let rows: Vec<Row> = (0..40)
        .map(|index| {
            Row::new(
                format!("id-{index}"),
                Leading::Avatar {
                    initials: None,
                    color: 0,
                },
                &format!("Row {index:03}"),
                "",
                true,
            )
        })
        .collect();
    let mut ui = list_ui::ListUi::new(
        hwnd,
        list_ui::Style::People,
        [0, 20, 450, 480],
        96,
        2010,
        "Rows",
    )
    .unwrap();
    ui.set_rows(rows, Vec::new(), "", &locale).unwrap();
    let light = theme(false, false);
    let base = draw_list(&ui, hwnd, light, &list_ui::Photos::default()).pixel(300, 26);
    let card_pixel = |ui: &list_ui::ListUi| {
        draw_list(ui, hwnd, light, &list_ui::Photos::default()).pixel(300, 26)
    };
    let _animations = Animations;

    // Animations off (the default in tests): the card is there at once.
    assert!(ui.hover(Some(30)));
    assert!(!ui.animating());
    let raised = card_pixel(&ui);
    assert_ne!(raised, base, "the hover card is drawn");
    assert!(ui.hover(None));
    assert_eq!(card_pixel(&ui), base);

    motion::set_enabled(true);
    motion::set_now(10_000);
    assert!(ui.hover(Some(30)));
    assert!(ui.animating(), "the card fades in");
    assert_eq!(card_pixel(&ui), base, "it starts transparent");
    assert!(ui.animate(10_050).unwrap());
    let halfway = card_pixel(&ui);
    assert!(
        halfway != base && halfway != raised,
        "half faded: {halfway:x}"
    );
    ui.animate(10_200).unwrap();
    assert!(
        !ui.animating(),
        "the fade ends, and with it the frame timer"
    );
    assert_eq!(card_pixel(&ui), raised);
    motion::set_now(11_000);
    assert!(ui.hover(None));
    assert!(ui.animating(), "the card fades out");
    assert_eq!(card_pixel(&ui), raised);
    ui.animate(11_200).unwrap();
    assert!(!ui.animating());
    assert_eq!(card_pixel(&ui), base);

    // Chat shows pressed while the button is down.
    assert!(ui.press(385, 50));
    assert!(!ui.press(385, 50), "already pressed");
    assert!(ui.release());
    assert!(!ui.release());
    assert!(!ui.press(10, 50), "no quick action at the avatar");
    assert!(!ui.press(330, 50), "the redundant profile action is gone");

    // The list view scrolls by pixels, so the canvas follows it exactly.
    let top = ui.list().scroll();
    assert_eq!(list_origin(&ui), top);
    ui.scroll_by(10).unwrap();
    assert_eq!((ui.list().scroll(), list_origin(&ui)), (top + 10, top + 10));
    motion::set_now(20_000);
    ui.wheel(48).unwrap();
    assert!(ui.animating());
    assert_eq!(
        ui.list().scroll(),
        top + 10,
        "the glide starts on the next frame"
    );
    let mut now = 20_000;
    let mut previous = top + 10;
    while ui.animating() {
        now += 16;
        assert!(ui.animate(now).unwrap());
        let shown = ui.list().scroll();
        assert!(shown >= previous, "{shown} after {previous}");
        assert_eq!(list_origin(&ui), shown, "the proxy moves with the rows");
        previous = shown;
        assert!(now < 21_000, "the glide ends");
    }
    assert_eq!((ui.list().scroll(), list_origin(&ui)), (top + 58, top + 58));
    // A second turn while gliding adds up; the end clamps to the rows.
    ui.wheel(100_000).unwrap();
    while ui.animating() {
        now += 16;
        ui.animate(now).unwrap();
        assert!(now < 21_000, "the glide ends");
    }
    let end = ui.list().scroll();
    assert_eq!(list_origin(&ui), end);
    assert!(end >= ui.list().max_scroll() - 1, "{end}");
    motion::set_enabled(false);
    ui.wheel(-48).unwrap();
    assert!(!ui.animating());
    assert_eq!((ui.list().scroll(), list_origin(&ui)), (end - 48, end - 48));
}

#[test]
fn file_icon_fallback_uses_each_windows_association() {
    use companion::files::Kind;
    use companion::list::{Leading, Row};

    let _lock = ui_lock();
    // SAFETY: The hidden window belongs only to this test.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),
            windows_sys::w!(""),
            0,
            0,
            0,
            450,
            400,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let _window = Window(hwnd);
    let mut ui = list_ui::ListUi::new(
        hwnd,
        list_ui::Style::Files,
        [0, 0, 400, 300],
        96,
        2000,
        "Files",
    )
    .unwrap();
    let rows = ["a.txt", "b.png"]
        .into_iter()
        .map(|name| {
            Row::new(
                name.to_string(),
                Leading::File {
                    kind: Kind::Other,
                    extension: companion::files::icon_extension(name),
                },
                name,
                "",
                false,
            )
        })
        .collect();
    ui.set_rows(rows, Vec::new(), "", &search::Locale::named("en-US"))
        .unwrap();
    assert_eq!(ui.shell_icon_requests(), ["txt", "png"]);
    assert!(ui.shell_icon_requests().is_empty());
    let txt = com::Image {
        width: 1,
        height: 1,
        pixels: vec![1, 2, 3, 4],
    };
    let png = com::Image {
        width: 1,
        height: 1,
        pixels: vec![5, 6, 7, 8],
    };
    assert!(ui.apply_shell_icon("txt", Some(txt.clone())));
    assert!(ui.apply_shell_icon("png", Some(png.clone())));
    assert_eq!(ui.file_icon("txt", Kind::Other), Some(&txt));
    assert_eq!(ui.file_icon("png", Kind::Other), Some(&png));

    // SAFETY: Initializes COM on this test thread for the image decoder.
    let status = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    };
    assert!(status >= 0);
    assert!(ui.apply_file_icon("txt", include_bytes!(r"..\..\fixtures\images\avatar-96.png")));
    assert_ne!(ui.file_icon("txt", Kind::Other), Some(&txt));
    assert_eq!(ui.file_icon("png", Kind::Other), Some(&png));

    let rows = (0..20)
        .map(|index| {
            let extension = format!("type{index}");
            Row::new(
                extension.clone(),
                Leading::File {
                    kind: Kind::Other,
                    extension,
                },
                "File",
                "",
                false,
            )
        })
        .collect();
    ui.set_rows(rows, Vec::new(), "", &search::Locale::named("en-US"))
        .unwrap();
    let pending = ui.shell_icon_requests();
    assert_eq!(pending.len(), 16);
    assert!(ui.shell_icon_requests().is_empty());
    assert!(!ui.apply_shell_icon(&pending[0], None));
    assert_eq!(ui.shell_icon_requests().len(), 1);
    ui.set_rows(Vec::new(), Vec::new(), "", &search::Locale::named("en-US"))
        .unwrap();
    assert!(!ui.apply_shell_icon(&pending[1], Some(txt)));
    assert!(ui.shell_icon_requests().is_empty());
    // SAFETY: Balances the successful COM initialization above.
    unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
}

#[test]
fn windows_association_lookup_uses_the_real_extension() {
    std::thread::spawn(|| {
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
        use windows_sys::Win32::UI::Shell::{
            SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
        };
        // SAFETY: Initializes COM for this worker thread.
        let status = unsafe {
            windows_sys::Win32::System::Com::CoInitializeEx(
                ptr::null(),
                windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
            )
        };
        assert!(status >= 0);
        for (extension, name) in [
            ("txt", windows_sys::w!(".txt")),
            ("png", windows_sys::w!(".png")),
        ] {
            // SAFETY: SHFILEINFOW accepts zero initialization.
            let mut info: SHFILEINFOW = unsafe { core::mem::zeroed() };
            // SAFETY: The filename and output are valid for this call; no file is accessed.
            let found = unsafe {
                SHGetFileInfoW(
                    name,
                    FILE_ATTRIBUTE_NORMAL,
                    &raw mut info,
                    u32::try_from(core::mem::size_of::<SHFILEINFOW>()).unwrap(),
                    SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
                )
            };
            assert_ne!(found, 0);
            assert!(!info.hIcon.is_null());
            let expected = com::image::from_icon(info.hIcon).unwrap();
            // SAFETY: The shell returned this owned icon.
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(info.hIcon) };
            assert_eq!(list_ui::associated_icon(extension), Some(expected));
        }
        assert!(list_ui::associated_icon("bad/name").is_none());
        assert!(list_ui::associated_icon("").is_none());
        // SAFETY: Balances the successful initialization above.
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    })
    .join()
    .unwrap();
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One fixture walk through Files and People rows"
)]
fn the_list_component_draws_rows_and_exposes_proxies() {
    use companion::files::Kind;
    use companion::list::{Focus, Leading, Row, avatar};
    let _lock = ui_lock();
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
            400,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let _window = Window(hwnd);
    let locale = search::Locale::named("en-US");
    let region = user_locale();
    // The date follows the user's regional format, as Calendar's.
    let date = time::short_date(companion::calendar::Date::new(2026, 11, 7).unwrap()).unwrap();
    let secondary = format!("Modified {date}{}Avery Fernsby", calendar_ui::SEPARATOR);
    let names = [
        "Synthetic garden plan.docx",
        "Seed budget.xlsx",
        "invoice\u{202e}fdp.exe",
        "Harvest talk.pptx",
        "Soil report.pdf",
        "Bed\u{200b}map.png",
        "Compost rota.docx",
        "Pollinator survey.xlsx",
        "Greenhouse layout.pptx",
    ];
    let files: Vec<Row> = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            Row::new(
                format!("f{index}"),
                Leading::File {
                    kind: Kind::from_name(name),
                    extension: companion::files::icon_extension(name),
                },
                name,
                &secondary,
                index != 2,
            )
        })
        .collect();
    let mut ui = list_ui::ListUi::new(
        hwnd,
        list_ui::Style::Files,
        [20, 20, 430, 380],
        96,
        2000,
        "Your files",
    )
    .unwrap();
    ui.set_rows(files, Vec::new(), "", &locale).unwrap();
    let requests = ui.file_icon_requests();
    assert!(requests.iter().any(|asset| asset == "docx"));
    assert!(!ui.apply_file_icon("docx", b"invalid PNG"));
    assert!(
        !ui.file_icon_requests().iter().any(|asset| asset == "docx"),
        "a failed icon is not retried on the next scheduling pass"
    );
    assert!(ui.overflows(), "nine 68-DIP rows overflow 360 DIPs");
    // The unpainted proxies settle WM_PAINT (`pump` fails on a message that
    // repeats without end).
    pump();
    // The proxy never paints and is click-through; it still scrolls for
    // assistive technology. The canvas hit-tests clicks itself.
    assert_unpainted(ui.view());
    assert_unpainted(child(hwnd, 2001));
    assert!(scrollable(ui.view()), "the proxy keeps its scroll range");
    // A click on the second row (y 20 + 68 + 10 DIPs) acts like NM_CLICK.
    assert_eq!(ui.click_at(200, 98), list_ui::Notice::Activate(1));
    assert_eq!(focused_item(&ui), Some(1));
    // Copy link is the only row button, at right - 44 to right - 12.
    assert_eq!(ui.click_at(400, 98), list_ui::Notice::Quick(1, 0));
    assert_eq!(ui.click_at(360, 98), list_ui::Notice::Activate(1));
    assert_eq!(ui.click_at(400, 190), list_ui::Notice::Activate(2));
    assert_eq!(
        ui.click_at(10, 98),
        list_ui::Notice::None,
        "left of the list"
    );
    assert_eq!(
        ui.click_at(200, 390),
        list_ui::Notice::None,
        "below the list"
    );
    assert_eq!(list_ui::point(0x0056_00C8), (200, 86));
    assert_eq!(
        list_ui::point(isize::try_from(0xFFF6_FFEC_u32).unwrap()),
        (-20, -10)
    );
    ui.set_filter("", &locale).unwrap();
    // One native list view holds every row; a label before it names it.
    assert_eq!(item_count(&ui), 9);
    assert_eq!(text(child(hwnd, 2001)), "Your files");
    assert!(visible(child(hwnd, 2000)));
    // The spoofed name is neutralized, and its type comes from ".exe".
    assert_eq!(
        item_name(&mut ui, 2),
        format!("invoice\u{fffd}fdp.exe, {secondary}. This file's link can't be opened here.")
    );
    assert_eq!(
        ui.list().row(2).unwrap().leading,
        Leading::File {
            kind: Kind::Other,
            extension: String::from("exe")
        }
    );
    assert!(ui.focus_first());
    assert_eq!(focused_item(&ui), Some(0));
    assert_eq!(ui.list().focus(), Focus::Row(0));
    assert!(ui.hover(Some(20 + 68 + 10)));
    for (name, dark, high) in [
        ("light", false, false),
        ("dark", true, false),
        ("contrast", false, true),
    ] {
        let theme = theme(dark, high);
        let surface = render_list(&ui, hwnd, theme, &format!("list-files-{name}-{region}"));
        if !high {
            let colorref = |color: com::Color| {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "Colour channels are in 0..=1"
                )]
                let byte = |value: f32| (value * 255.0).round() as u32;
                byte(color.red) | byte(color.green) << 8 | byte(color.blue) << 16
            };
            // The first row's 48-DIP file tile holds the shell's icon.
            let base = colorref(palette::palette(theme).base);
            assert_ne!(surface.pixel(36, 54), base, "{name}: icon drawn");
        }
    }
    ui.set_filter("budget", &locale).unwrap();
    assert_eq!(item_count(&ui), 1);
    assert_eq!(
        ui.list().focus(),
        Focus::Search,
        "a query change resets the selection"
    );
    assert_eq!(focused_item(&ui), None);
    assert!(!ui.overflows());

    // Hostile names: digits only, emoji only, symbols only, empty, and
    // bidi/zero-width only all draw the person glyph in the circle. The
    // last row has no secondary line and is centred.
    let people: Vec<Row> = [
        ("Avery", "Fernsby", "Seed librarian"),
        ("Briar", "Quillon", "Compost lead"),
        ("", "", "1 2 3"),
        ("", "", "\u{1f600}\u{1f33f}"),
        ("", "", "#$%&"),
        ("", "", ""),
        ("", "", "\u{202e}\u{200b}"),
    ]
    .iter()
    .enumerate()
    .map(|(index, (given, surname, title))| {
        let display = if given.is_empty() {
            (*title).to_string()
        } else {
            format!("{given} {surname}")
        };
        let id = format!("00000000-0000-0000-0000-00000000000{index}");
        let secondary = if given.is_empty() { "" } else { title };
        Row::new(
            id.clone(),
            avatar(&locale, &id, given, surname, &display),
            &display,
            secondary,
            true,
        )
    })
    .collect();
    for row in &people[2..] {
        assert!(
            matches!(row.leading, Leading::Avatar { initials: None, .. }),
            "{:?}",
            row.primary
        );
    }
    let mut ui = list_ui::ListUi::new(
        hwnd,
        list_ui::Style::People,
        [20, 20, 430, 480],
        96,
        3000,
        "People",
    )
    .unwrap();
    // A photo and presence badges (no state told by colour alone: the
    // offline badge is a ring, do-not-disturb carries a bar).
    let mut photos = list_ui::Photos::default();
    // SAFETY: COM for WIC on this test thread, balanced below.
    let com = unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(
            ptr::null(),
            windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32,
        )
    };
    photos.set(
        &people[0].id,
        com::decode(include_bytes!(r"..\..\fixtures\images\avatar-48.jpg")).unwrap(),
    );
    photos.set_presence(&[], vec![
        (
            people[0].id.clone(),
            companion::presence::Presence::Available,
        ),
        (
            people[1].id.clone(),
            companion::presence::Presence::DoNotDisturb,
        ),
        (people[2].id.clone(), companion::presence::Presence::Offline),
    ]);
    ui.set_rows(people, Vec::new(), "", &locale).unwrap();
    assert!(ui.focus_first());
    for (name, dark, high) in [
        ("light", false, false),
        ("dark", true, false),
        ("contrast", false, true),
    ] {
        let surface = render_list_with(
            &ui,
            hwnd,
            theme(dark, high),
            &format!("list-people-{name}-{region}"),
            &photos,
        );
        if !dark && !high {
            // The first row's 16-DIP badge sits at the avatar's bottom end
            // (avatar 32..80 x 30..78): the available green disc around
            // its check mark.
            let green = 0x13 | 0xa1 << 8 | 0x0e << 16;
            assert!((64..80).any(|x| (62..78).any(|y| surface.pixel(x, y) == green)));
            // The glyph's exact pixels depend on the Windows icon font;
            // hosted behavior-only runs do not establish visual parity.
            if golden::comparing() {
                assert_ne!(surface.pixel(72, 70), green, "the check mark");
            }
            // The offline badge (third row) is a ring: its centre is not grey.
            assert_ne!(
                surface.pixel(72, 70 + 2 * 68),
                0x61 | 0x61 << 8 | 0x61 << 16
            );
        }
    }
    if com >= 0 {
        // SAFETY: Balances the successful CoInitializeEx above.
        unsafe { windows_sys::Win32::System::Com::CoUninitialize() };
    }
}

#[test]
fn files_render_from_the_fixture_feed() {
    use companion::files::{feed_row, parse_search};
    let _lock = ui_lock();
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
            500,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let _window = Window(hwnd);
    let locale = search::Locale::named("en-US");
    let region = user_locale();
    let feed = parse_search(include_bytes!(r"..\..\fixtures\files\feed.json")).unwrap();
    let date = |value: Option<companion::calendar::DateTime>| {
        value
            .and_then(time::to_local)
            .and_then(|local| time::short_date(local.date).ok())
    };
    let rows: Vec<_> = feed
        .files
        .iter()
        .map(|file| {
            feed_row(
                file,
                companion::files::Verb::Modified,
                date(file.modified).as_deref(),
                None,
            )
        })
        .collect();
    let mut ui = list_ui::ListUi::new(
        hwnd,
        list_ui::Style::Files,
        [20, 20, 430, 480],
        96,
        2000,
        "Your files",
    )
    .unwrap();
    // The last two rows stand in for a server tier.
    let mut rows = rows;
    let server = rows.split_off(7);
    ui.set_rows(rows, server, "", &locale).unwrap();
    assert_eq!(ui.list().len(), 9);
    let refused = item_name(&mut ui, 5);
    assert!(refused.ends_with(". This file's link can't be opened here."));
    assert!(!refused.contains("Link unavailable"), "{refused}");
    assert!(ui.focus_first());
    for (name, dark, high) in [
        ("light", false, false),
        ("dark", true, false),
        ("contrast", false, true),
    ] {
        render_list(
            &ui,
            hwnd,
            theme(dark, high),
            &format!("files-feed-{name}-{region}"),
        );
    }
    ui.set_filter("report", &locale).unwrap();
    // One local match; the second tier is Graph's answer for the query and
    // is never filtered again locally.
    assert_eq!(ui.list().len(), 1 + 2);
}

/// Renders a whole view through its module interface, as the shell does.
fn render_module(
    module: &impl app::Module,
    parent: HWND,
    theme: window::Theme,
    size: (i32, i32),
    name: &str,
) -> Surface {
    let surface = paint_module(module, parent, theme, size);
    surface.record(name);
    surface
}

/// Restores Files' default (open in the browser) when dropped.
struct BrowserDefault;
impl Drop for BrowserDefault {
    fn drop(&mut self) {
        let value = 0_u32;
        // SAFETY: Static UTF-16 names; one DWORD read during the call.
        unsafe {
            windows_sys::Win32::System::Registry::RegSetKeyValueW(
                windows_sys::Win32::System::Registry::HKEY_CURRENT_USER,
                windows_sys::w!("Software\\OpenCompanion"),
                windows_sys::w!("FilesOpenInDesktop"),
                windows_sys::Win32::System::Registry::REG_DWORD,
                (&raw const value).cast(),
                4,
            )
        };
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One walk through the Files view: chips, keys, states and renders"
)]
fn the_files_view_filters_moves_focus_and_shows_honest_states() {
    use app::{Input, Module};
    use companion::files::{Activity, Chip};
    use companion::status::State;
    use windows_sys::Win32::UI::WindowsAndMessaging::{BN_CLICKED, EN_CHANGE};
    let _lock = ui_lock();
    // SAFETY: A hidden STATIC window belongs only to this test process.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows_sys::w!("STATIC"),
            windows_sys::w!(""),
            0,
            0,
            0,
            550,
            725,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let _window = Window(hwnd);
    let mut ui = files_app::FilesUi::new(hwnd, 550, 725, 96).unwrap();
    let region = user_locale();
    // Seven demo files.
    assert_eq!(ui.feed_list().list().len(), 7);
    assert_eq!(ui.status(), "Sample data, no account \u{b7} 7 files");
    assert_eq!(text(child(hwnd, files_app::STATUS_ID)), ui.status());
    assert_eq!(
        text(child(hwnd, files_app::FEED_ID + 1)),
        "Files related to you"
    );
    let click = |ui: &mut files_app::FilesUi, id: usize| {
        ui.handle(Input::Command {
            id,
            notification: BN_CLICKED,
            control: child(hwnd, id),
        })
        .unwrap();
    };
    let chip = |index: usize| child(hwnd, files_app::CHIP_ID + index);
    let renders = |ui: &files_app::FilesUi, label: &str| {
        for (name, dark, high) in [
            ("light", false, false),
            ("dark", true, false),
            ("contrast", false, true),
        ] {
            render_module(
                ui,
                hwnd,
                theme(dark, high),
                (550, 725),
                &format!("files-{label}{name}-{region}"),
            );
        }
    };
    // At rest: "Me", "Type", the person search and the suggested (sample)
    // people; the second person goes behind "+1" at this width.
    assert_eq!(text(chip(0)), "My activity filter: any");
    assert_eq!(text(chip(1)), "Type filter: any type");
    assert_eq!(text(chip(2)), "Avery Fernsby filter");
    assert_eq!(text(chip(3)), "Briar Quillon filter");
    for index in 0..files_app::SLOT_COUNT {
        assert_eq!(
            visible(chip(index)),
            [0, 1, 2, 7, files_app::FIND_SLOT].contains(&index),
            "chip {index}"
        );
    }
    assert_eq!(text(chip(7)), "+1 more filters");
    // Type: one value; choosing another replaces it, None clears it.
    ui.set_kind(Some(Chip::Pdf)).unwrap();
    assert_eq!(text(chip(1)), "Type filter: PDF, selected");
    assert_eq!(ui.feed_list().list().len(), 1);
    ui.set_kind(Some(Chip::Word)).unwrap();
    assert_eq!(ui.feed_list().list().len(), 2);
    ui.set_kind(None).unwrap();
    assert_eq!(ui.feed_list().list().len(), 7);
    // A person chip: their activity chips replace "Me"; what does not fit
    // goes behind "+N".
    click(&mut ui, files_app::CHIP_ID + 2);
    assert_eq!(
        text(chip(2)),
        "Avery Fernsby filter, selected, press to remove"
    );
    assert!(!visible(chip(0)) && !visible(chip(3)));
    assert!(visible(chip(4)) && visible(chip(5)));
    assert!(visible(chip(7)), "overflow");
    assert_eq!(text(chip(7)), "+2 more filters");
    assert!(visible(chip(files_app::CLEAR_SLOT)), "clear all");
    assert_eq!(
        ui.feed_list().list().len(),
        2,
        "modified or created by them"
    );
    renders(&ui, "person-");
    click(&mut ui, files_app::CHIP_ID + 4);
    assert_eq!(text(chip(4)), "Created filter, selected");
    assert_eq!(ui.feed_list().list().len(), 1);
    assert!(
        ui.feed_list()
            .list()
            .row(0)
            .unwrap()
            .secondary
            .contains("Avery Fernsby created this"),
        "Created results name the creator"
    );
    // The selected person's chip clears the person and their activity.
    click(&mut ui, files_app::CHIP_ID + 2);
    assert_eq!(text(chip(2)), "Avery Fernsby filter");
    assert!(visible(chip(0)) && !visible(chip(4)));
    assert_eq!(ui.feed_list().list().len(), 7);
    // Categories combine; the search text is kept across filter changes.
    // SAFETY: The search edit is a live child; the text is NUL-terminated.
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("garden")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    // Names and locations match ("Garden club").
    assert_eq!(ui.feed_list().list().len(), 4);
    assert!(visible(child(hwnd, files_app::CLEAR_SEARCH_ID)), "clear ×");
    ui.set_kind(Some(Chip::Word)).unwrap();
    ui.set_activity(Some(Activity::Created)).unwrap();
    assert_eq!(text(chip(0)), "My activity filter: Created by me, selected");
    assert_eq!(ui.feed_list().list().len(), 2, "query and type chip kept");
    assert!(ui.status().ends_with("My activity filters need sign-in"));
    renders(&ui, "filters-");
    ui.set_activity(None).unwrap();
    ui.set_kind(None).unwrap();
    assert_eq!(text(chip(1)), "Type filter: any type");
    assert_eq!(ui.feed_list().list().len(), 4);
    assert!(
        ui.clear_search().unwrap(),
        "Escape clears a non-empty query first"
    );
    assert!(!visible(child(hwnd, files_app::CLEAR_SEARCH_ID)));
    assert!(!ui.clear_search().unwrap(), "then the shell closes");
    assert_eq!(ui.feed_list().list().len(), 7);
    // Down from the search field focuses the first row of the list view.
    ui.handle(Input::Message {
        message: list_ui::LIST_KEY_MESSAGE,
        wparam: 0x28,
        lparam: 0,
    })
    .unwrap();
    assert_eq!(focused_item(ui.feed_list()), Some(0));
    // SAFETY: Reads this thread's focus window.
    assert_eq!(unsafe { GetFocus() }, child(hwnd, files_app::FEED_ID));
    assert_eq!(
        ui.feed_list().list().row(0).unwrap().secondary,
        format!(
            "Garden club \u{2022} Avery Fernsby modified this {}",
            ui.relative_modified(0)
        ),
        "location, then the modifier's sentence"
    );
    // The app menu's choice is kept for the next launch; the guard
    // restores the default even if an assertion fails.
    let _default = BrowserDefault;
    assert_eq!(text(child(hwnd, files_app::APP_MENU_ID)), "More options");
    ui.choose_open_in(true).unwrap();
    assert_eq!(ui.status(), "Files open in the desktop app");
    assert!(files_app::open_in_desktop());
    ui.choose_open_in(false).unwrap();
    assert!(!files_app::open_in_desktop());
    renders(&ui, "");
    // The details drill-in: Back, the title link and the action icons,
    // named for their file; the lists leave the view and the UIA tree.
    ui.open_details().unwrap();
    assert!(ui.initial_focus_is_back_for_test());
    assert!(visible(child(hwnd, files_app::BACK_ID)));
    assert!(!visible(child(hwnd, files_app::FEED_ID)));
    assert!(!visible(ui.search_window()));
    assert_eq!(text(child(hwnd, files_app::TITLE_ID)), "Open Garden plan");
    // The drawn breadcrumb, latest activity and preview note are readable.
    let details = child(hwnd, files_app::DETAILS_TEXT_ID);
    assert!(visible(details));
    let read = text(details);
    assert!(read.starts_with("Garden club"), "{read}");
    assert!(read.contains("modified"), "{read}");
    assert!(read.ends_with("Preview isn't available here"), "{read}");
    assert_eq!(
        text(child(hwnd, files_app::ACTION_ID)),
        "Copy link to Garden plan"
    );
    assert_eq!(
        text(child(hwnd, files_app::ACTION_ID + 2)),
        "Open the folder of Garden plan in the browser"
    );
    assert!(
        visible(child(hwnd, files_app::ACTION_ID + 3)),
        "Word opens in the desktop app"
    );
    assert_eq!(ui.status(), "Details: Garden plan");
    renders(&ui, "details-");
    // Copy link: announced only after the clipboard took the link (R07).
    let before = clipboard_text();
    if let Some(restore) = SavedClipboard::take() {
        click(&mut ui, files_app::ACTION_ID);
        assert_eq!(
            ui.status(),
            "Link copied. It works for people who already have access"
        );
        assert_eq!(
            clipboard_text().as_deref(),
            Some(
                "https://contoso.sharepoint.com/sites/garden/Shared%20Documents/Garden%20plan.docx"
            )
        );
        drop(restore);
        assert_eq!(clipboard_text(), before, "the user's clipboard is restored");
    }
    {
        let _held = HeldClipboard::new();
        click(&mut ui, files_app::ACTION_ID);
        assert_eq!(ui.status(), "Couldn't copy the link");
    }
    // Esc (or Back) returns to the same row.
    assert!(
        ui.clear_search().unwrap(),
        "Escape leaves the details first"
    );
    assert!(!visible(child(hwnd, files_app::BACK_ID)));
    assert!(visible(child(hwnd, files_app::FEED_ID)));
    assert_eq!(focused_item(ui.feed_list()), Some(0));
    // A query change drops the selection and with it every action target,
    // so an outdated row can never be activated (R08, AGENTS.md 5.9 (9)).
    // SAFETY: The search edit is a live child; the text is NUL-terminated.
    unsafe { SetWindowTextW(ui.search_window(), windows_sys::w!("seed")) };
    ui.handle(Input::Command {
        id: files_app::SEARCH_ID,
        notification: EN_CHANGE,
        control: ui.search_window(),
    })
    .unwrap();
    assert_eq!(focused_item(ui.feed_list()), None);
    assert!(!ui.copy_available());
    assert!(ui.clear_search().unwrap());
    ui.handle(Input::Message {
        message: list_ui::LIST_KEY_MESSAGE,
        wparam: 0x28,
        lparam: 0,
    })
    .unwrap();
    // Every honest state has its own text; useful rows stay, and the
    // status control (read by screen readers) leads with their count.
    let states = [
        (
            "ready",
            State::Ready {
                shown: 7,
                partial: true,
            },
            "7 files \u{b7} Partial",
        ),
        ("empty", State::Empty, "No files found"),
        (
            "offline",
            State::Offline {
                updated: Some("14:05".into()),
            },
            "7 files \u{b7} Offline \u{b7} Updated 14:05",
        ),
        ("signin", State::SignIn, "7 files \u{b7} Sign-in required"),
        (
            "noaccess",
            State::NoAccess,
            "7 files \u{b7} This account has no access to files",
        ),
        (
            "busy",
            State::Busy {
                until: Some("14:30".into()),
            },
            "7 files \u{b7} Microsoft Graph is busy until 14:30",
        ),
        (
            "failed",
            State::Failed { kept: true },
            "7 files \u{b7} Couldn't refresh \u{b7} showing earlier data",
        ),
    ];
    for (name, state, expected) in states {
        ui.set_state(state).unwrap();
        assert_eq!(text(child(hwnd, files_app::STATUS_ID)), expected);
        // Stored feed rows are not followed outside a confirmed result (R01).
        assert_eq!(ui.copy_available(), name == "ready", "{name}");
        for (variant, theme) in [
            ("", theme(false, false)),
            ("-dark", theme(true, false)),
            ("-contrast", theme(false, true)),
        ] {
            render_module(
                &ui,
                hwnd,
                theme,
                (550, 725),
                &format!("files-state-{name}{variant}-{region}"),
            );
        }
    }
    drop(ui);
}

#[test]
fn presence_refresh_matches_ids_without_case() {
    use companion::presence::Presence;
    let mut photos = list_ui::Photos::default();
    photos.set_presence(&[], vec![("abcd".into(), Presence::Busy)]);
    assert_eq!(photos.presence("ABCD"), Some(Presence::Busy));
    photos.set_presence(&["ABCD".into()], vec![("ABCD".into(), Presence::Available)]);
    assert_eq!(photos.presence("abcd"), Some(Presence::Available));
    photos.set_presence(&["abcd".into()], Vec::new());
    assert_eq!(photos.presence("ABCD"), None);
}
