#![allow(unsafe_code)]

extern crate alloc;

#[path = r"..\src\com\mod.rs"]
mod com;

use core::ffi::c_void;
use core::mem::size_of;
use core::ptr;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, HBITMAP, HDC, HGDIOBJ, SelectObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow};

struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: This test owns the hidden window and releases it once.
        unsafe { DestroyWindow(self.0) };
    }
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut c_void,
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: Restore the original object before deleting the test bitmap
        // and its memory DC, all owned by this test.
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "The offscreen resources and render assertions share one lifetime"
)]
fn canvas_renders_text_rounded_shapes_and_clipping_offscreen() {
    const WIDTH: i32 = 200;
    const HEIGHT: i32 = 80;
    // SAFETY: A hidden STATIC window belongs only to this test process.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            windows_sys::w!("STATIC"),
            windows_sys::w!(""),
            0,
            0,
            0,
            WIDTH,
            HEIGHT,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let window = Window(hwnd);
    // SAFETY: A null reference DC creates an independent memory DC.
    let dc = unsafe { CreateCompatibleDC(ptr::null_mut()) };
    assert!(!dc.is_null());
    let information = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(size_of::<BITMAPINFOHEADER>()).unwrap(),
            biWidth: WIDTH,
            biHeight: -HEIGHT,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..BITMAPINFOHEADER::default()
        },
        ..BITMAPINFO::default()
    };
    let mut pixels = ptr::null_mut();
    // SAFETY: The memory DC and DIB description are valid; `pixels` receives
    // the bitmap's writable storage.
    let bitmap = unsafe {
        CreateDIBSection(
            dc,
            &raw const information,
            DIB_RGB_COLORS,
            &raw mut pixels,
            ptr::null_mut(),
            0,
        )
    };
    assert!(!bitmap.is_null());
    assert!(!pixels.is_null());
    // SAFETY: Both objects are live and owned by this test.
    let previous = unsafe { SelectObject(dc, bitmap) };
    assert!(!previous.is_null());
    let surface = Surface {
        dc,
        bitmap,
        previous,
        pixels,
    };
    let mut renderer = com::Renderer::new(window.0, 96, WIDTH as u32, HEIGHT as u32).unwrap();
    let color = |red, green, blue| com::Color {
        red,
        green,
        blue,
        alpha: 1.0,
    };
    let bounds = RECT {
        left: 0,
        top: 0,
        right: WIDTH,
        bottom: HEIGHT,
    };
    renderer
        .paint_dc(surface.dc, bounds, color(1.0, 1.0, 1.0), |canvas| {
            let style = com::TextStyle::Body;
            let left = com::Align::Leading;
            canvas.text(
                "Red text",
                [5, 5, 130, 35],
                style,
                left,
                &color(1.0, 0.0, 0.0),
            );
            canvas.text(
                "Blue text",
                [5, 40, 130, 70],
                style,
                left,
                &color(0.0, 0.0, 1.0),
            );
            canvas.fill([140, 5, 170, 35], 15.0, &color(0.0, 1.0, 0.0));
            canvas.clip([140, 40, 160, 75]);
            canvas.fill([140, 40, 190, 75], 0.0, &color(0.0, 0.0, 0.0));
            canvas.unclip();
            canvas.stroke([175, 5, 195, 35], 0.0, 2.0, &color(0.0, 0.0, 1.0));
        })
        .unwrap();
    // SAFETY: The DIB section owns WIDTH * HEIGHT initialized 32-bit pixels
    // and remains selected into its DC for this read.
    let pixels = unsafe {
        core::slice::from_raw_parts(surface.pixels.cast::<u8>(), (WIDTH * HEIGHT * 4) as usize)
    };
    let mut red = 0;
    let mut blue = 0;
    for pixel in pixels.chunks_exact(4).take((WIDTH * 36) as usize) {
        red += usize::from(pixel[2] > 180 && pixel[1] < 100 && pixel[0] < 100);
    }
    for pixel in pixels.chunks_exact(4).skip((WIDTH * 40) as usize) {
        blue += usize::from(pixel[0] > 180 && pixel[1] < 100 && pixel[2] < 100);
    }
    assert!(red > 0, "red text was not drawn");
    assert!(blue > 0, "blue text was not drawn");
    let pixel = |x: usize, y: usize| &pixels[(y * WIDTH as usize + x) * 4..][..3];
    assert_eq!(pixel(155, 20), [0, 255, 0], "circle center was not filled");
    assert_eq!(
        pixel(140, 5),
        [255, 255, 255],
        "a full radius must not fill the bounding-box corner"
    );
    assert_eq!(pixel(150, 50), [0, 0, 0], "inside the clip is drawn");
    assert_eq!(
        pixel(170, 50),
        [255, 255, 255],
        "outside the clip is preserved"
    );
    assert_eq!(
        pixel(176, 20),
        [255, 0, 0],
        "the stroke stays inside its bounds"
    );
    assert_eq!(pixel(185, 20), [255, 255, 255], "a stroke does not fill");
    let long = "An untrusted subject that is much wider than its box";
    renderer
        .paint_dc(surface.dc, bounds, color(1.0, 1.0, 1.0), |canvas| {
            canvas.text(
                long,
                [5, 5, 100, 25],
                com::TextStyle::Body,
                com::Align::Leading,
                &color(0.0, 0.0, 0.0),
            );
        })
        .unwrap();
    // SAFETY: The same DIB remains selected and initialized.
    let pixels = unsafe {
        core::slice::from_raw_parts(surface.pixels.cast::<u8>(), (WIDTH * HEIGHT * 4) as usize)
    };
    let pixel = |x: usize, y: usize| &pixels[(y * WIDTH as usize + x) * 4..][..3];
    assert!(
        (0..HEIGHT as usize).all(|y| (100..WIDTH as usize).all(|x| pixel(x, y) == [255, 255, 255])),
        "single-line text is clipped to its rectangle"
    );
    assert!(
        (25..HEIGHT as usize).all(|y| (0..WIDTH as usize).all(|x| pixel(x, y) == [255, 255, 255])),
        "text does not wrap onto another line"
    );
}

/// The UTF-16 family name behind a `com::font::family` pointer.
fn family_name(face: com::font::Face, variable: bool) -> String {
    let pointer = com::font::family(face, variable);
    let mut length = 0;
    // SAFETY: `family` returns static NUL-terminated UTF-16 literals; the
    // scan stops at the terminator.
    while unsafe { *pointer.add(length) } != 0 {
        length += 1;
    }
    // SAFETY: The `length` units before the terminator are initialized.
    String::from_utf16(unsafe { core::slice::from_raw_parts(pointer, length) }).unwrap()
}

#[test]
fn text_uses_segoe_ui_variable_and_falls_back_to_segoe_ui() {
    use com::font::Face::{Display, Icons, Text};
    assert_eq!(family_name(Display, true), "Segoe UI Variable Display");
    assert_eq!(family_name(Text, true), "Segoe UI Variable Text");
    assert_eq!(family_name(Display, false), "Segoe UI");
    assert_eq!(family_name(Text, false), "Segoe UI");
    for variable in [false, true] {
        assert_eq!(family_name(Icons, variable), "Segoe Fluent Icons");
    }
    // The GDI search field gets the canvas' body family on this machine.
    let body = com::font::text_family();
    assert!(body == com::font::family(Text, true) || body == com::font::family(Text, false));
}
