#![allow(unsafe_code)]
#![cfg_attr(
    any(
        all(feature = "calendar", feature = "files"),
        all(feature = "calendar", feature = "people"),
        all(feature = "files", feature = "people")
    ),
    allow(
        dead_code,
        unused_imports,
        reason = "A multi-app build compiles every view into each binary; each links only its own"
    )
)]
// Files and People do not draw with every Calendar primitive yet.
#![cfg_attr(not(feature = "calendar"), allow(dead_code))]

use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr::{self, NonNull};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Globalization::{CP_UTF8, MB_ERR_INVALID_CHARS, MultiByteToWideChar};
use windows_sys::Win32::Graphics::Gdi::HDC;

const RECREATE_TARGET: i32 = i32::from_ne_bytes(0x8899_000c_u32.to_ne_bytes());

#[derive(Clone, Copy, Debug)]
pub enum Error {
    Direct2D,
    DirectWrite,
    TextFormat,
    RenderTarget,
    Brush,
    Draw,
    Resize,
}

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const IID_D2D_FACTORY: Guid = Guid {
    data1: 0x0615_2247,
    data2: 0x6f50,
    data3: 0x465a,
    data4: [0x92, 0x45, 0x11, 0x8b, 0xfd, 0x3b, 0x60, 0x07],
};
const IID_DWRITE_FACTORY: Guid = Guid {
    data1: 0xb859_ee5a,
    data2: 0xd838,
    data3: 0x4b5b,
    data4: [0xa2, 0xe8, 0x1a, 0xdc, 0x7d, 0x93, 0xdb, 0x48],
};

#[link(name = "d2d1")]
unsafe extern "system" {
    fn D2D1CreateFactory(
        factory_type: u32,
        iid: *const Guid,
        options: *const c_void,
        factory: *mut *mut c_void,
    ) -> i32;
}

#[link(name = "dwrite")]
unsafe extern "system" {
    fn DWriteCreateFactory(factory_type: u32, iid: *const Guid, factory: *mut *mut c_void) -> i32;
}

#[repr(C)]
struct Unknown {
    vtable: *const UnknownVtable,
}

#[repr(C)]
struct UnknownVtable {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

struct ComPtr<T>(NonNull<T>);

impl<T> ComPtr<T> {
    fn from_created(pointer: *mut T, status: i32, error: Error) -> Result<Self, Error> {
        if status < 0 {
            return Err(error);
        }
        NonNull::new(pointer).map(Self).ok_or(error)
    }

    fn as_ptr(&self) -> *mut T {
        self.0.as_ptr()
    }
}

impl<T> Drop for ComPtr<T> {
    fn drop(&mut self) {
        let unknown = self.0.as_ptr().cast::<Unknown>();
        // SAFETY: Every ComPtr is constructed from one owned COM interface
        // reference, whose first three vtable slots are IUnknown's methods.
        unsafe { ((*(*unknown).vtable).release)(unknown.cast()) };
    }
}

#[repr(C)]
struct D2dFactory {
    vtable: *const D2dFactoryVtable,
}

#[repr(C)]
struct D2dFactoryVtable {
    inherited_and_unused: [usize; 10],
    create_path_geometry: unsafe extern "system" fn(*mut D2dFactory, *mut *mut PathGeometry) -> i32,
    unused_before_hwnd_target: [usize; 3],
    create_hwnd_render_target: unsafe extern "system" fn(
        *mut D2dFactory,
        *const RenderTargetProperties,
        *const HwndRenderTargetProperties,
        *mut *mut D2dTarget,
    ) -> i32,
    unused_dxgi_target: usize,
    create_dc_render_target: unsafe extern "system" fn(
        *mut D2dFactory,
        *const RenderTargetProperties,
        *mut *mut DcTarget,
    ) -> i32,
}

#[repr(C)]
struct DwriteFactory {
    vtable: *const DwriteFactoryVtable,
}

/// `IDWriteFactory`: `GetSystemFontCollection` follows the 3 `IUnknown`
/// methods; `CreateTextFormat` is method 15.
#[repr(C)]
struct DwriteFactoryVtable {
    inherited: [usize; 3],
    get_system_font_collection:
        unsafe extern "system" fn(*mut DwriteFactory, *mut *mut FontCollection, i32) -> i32,
    unused_before_format: [usize; 11],
    create_text_format: unsafe extern "system" fn(
        *mut DwriteFactory,
        *const u16,
        *mut c_void,
        u32,
        u32,
        u32,
        f32,
        *const u16,
        *mut *mut TextFormat,
    ) -> i32,
    unused_before_layout: [usize; 2],
    create_text_layout: unsafe extern "system" fn(
        *mut DwriteFactory,
        *const u16,
        u32,
        *mut TextFormat,
        f32,
        f32,
        *mut *mut TextLayout,
    ) -> i32,
    unused_gdi_layout: usize,
    create_ellipsis_trimming_sign:
        unsafe extern "system" fn(*mut DwriteFactory, *mut TextFormat, *mut *mut Unknown) -> i32,
}

/// `IDWriteFontCollection`: only `FindFamilyName` (after the 3 `IUnknown`
/// methods, `GetFontFamilyCount` and `GetFontFamily`).
#[repr(C)]
struct FontCollection {
    vtable: *const FontCollectionVtable,
}

#[repr(C)]
struct FontCollectionVtable {
    inherited_and_unused: [usize; 5],
    find_family_name:
        unsafe extern "system" fn(*mut FontCollection, *const u16, *mut u32, *mut i32) -> i32,
}

#[repr(C)]
struct TextFormat {
    vtable: *const TextFormatVtable,
}

#[repr(C)]
struct TextFormatVtable {
    inherited: [usize; 3],
    set_text_alignment: unsafe extern "system" fn(*mut TextFormat, u32) -> i32,
    set_paragraph_alignment: unsafe extern "system" fn(*mut TextFormat, u32) -> i32,
    set_word_wrapping: unsafe extern "system" fn(*mut TextFormat, u32) -> i32,
    unused_before_trimming: [usize; 3],
    set_trimming: unsafe extern "system" fn(*mut TextFormat, *const Trimming, *mut Unknown) -> i32,
}

/// `IDWriteTextLayout`: only `SetFontWeight` (after the 3 `IUnknown` and
/// 25 `IDWriteTextFormat` methods, then `SetMaxWidth`, `SetMaxHeight`,
/// `SetFontCollection` and `SetFontFamilyName`) and `GetMetrics` (after 27
/// more setters and getters, `Draw` and `GetLineMetrics`).
#[repr(C)]
struct TextLayout {
    vtable: *const TextLayoutVtable,
}

#[repr(C)]
struct TextLayoutVtable {
    inherited_and_unused: [usize; 32],
    set_font_weight: unsafe extern "system" fn(*mut TextLayout, u32, TextRange) -> i32,
    unused_before_metrics: [usize; 27],
    get_metrics: unsafe extern "system" fn(*mut TextLayout, *mut TextMetrics) -> i32,
}

/// `DWRITE_TEXT_METRICS`.
#[repr(C)]
#[derive(Default)]
struct TextMetrics {
    left: f32,
    top: f32,
    width: f32,
    width_including_trailing_whitespace: f32,
    height: f32,
    layout_width: f32,
    layout_height: f32,
    max_bezier_depth: u32,
    line_count: u32,
}

/// `DWRITE_TEXT_RANGE`, in UTF-16 code units.
#[repr(C)]
struct TextRange {
    start: u32,
    length: u32,
}

/// `D2D1_POINT_2F`.
#[repr(C)]
struct PointF {
    x: f32,
    y: f32,
}

#[repr(C)]
struct PathGeometry {
    vtable: *const PathGeometryVtable,
}

#[repr(C)]
struct PathGeometryVtable {
    inherited_and_unused: [usize; 17],
    open: unsafe extern "system" fn(*mut PathGeometry, *mut *mut GeometrySink) -> i32,
}

#[repr(C)]
struct GeometrySink {
    vtable: *const GeometrySinkVtable,
}

/// `ID2D1GeometrySink`, up to `AddBezier`.
#[repr(C)]
struct GeometrySinkVtable {
    inherited_and_unused: [usize; 5],
    begin_figure: unsafe extern "system" fn(*mut GeometrySink, PointF, u32),
    add_lines: unsafe extern "system" fn(*mut GeometrySink, *const PointF, u32),
    unused_add_beziers: usize,
    end_figure: unsafe extern "system" fn(*mut GeometrySink, u32),
    close: unsafe extern "system" fn(*mut GeometrySink) -> i32,
    unused_add_line: usize,
    add_bezier: unsafe extern "system" fn(*mut GeometrySink, *const [PointF; 3]),
}

#[repr(C)]
struct Trimming {
    granularity: u32,
    delimiter: u32,
    delimiter_count: u32,
}

#[repr(C)]
struct Brush {
    vtable: *const BrushVtable,
}

#[repr(C)]
struct BrushVtable {
    inherited_and_unused: [usize; 8],
    set_color: unsafe extern "system" fn(*mut Brush, *const Color),
}

#[repr(C)]
struct D2dTarget {
    vtable: *const HwndTargetVtable,
}

#[repr(C)]
struct DcTarget {
    vtable: *const DcTargetVtable,
}

#[repr(C)]
struct CommonTargetVtable {
    inherited_and_unused: [usize; 4],
    create_bitmap: unsafe extern "system" fn(
        *mut c_void,
        SizeU,
        *const c_void,
        u32,
        *const BitmapProperties,
        *mut *mut Unknown,
    ) -> i32,
    unused_wic_and_shared: [usize; 2],
    create_bitmap_brush: unsafe extern "system" fn(
        *mut c_void,
        *mut Unknown,
        *const BitmapBrushProperties,
        *const BrushProperties,
        *mut *mut Unknown,
    ) -> i32,
    create_solid_color_brush:
        unsafe extern "system" fn(*mut c_void, *const Color, *const c_void, *mut *mut Brush) -> i32,
    unused_before_rounded: [usize; 9],
    draw_rounded_rectangle:
        unsafe extern "system" fn(*mut c_void, *const RoundedRect, *mut Brush, f32, *mut c_void),
    fill_rounded_rectangle: unsafe extern "system" fn(*mut c_void, *const RoundedRect, *mut Brush),
    unused_draw_ellipse: usize,
    fill_ellipse: unsafe extern "system" fn(*mut c_void, *const Ellipse, *mut Unknown),
    unused_draw_geometry: usize,
    fill_geometry:
        unsafe extern "system" fn(*mut c_void, *mut PathGeometry, *mut Brush, *mut c_void),
    unused_before_draw_bitmap: [usize; 2],
    draw_bitmap:
        unsafe extern "system" fn(*mut c_void, *mut Unknown, *const RectF, f32, u32, *const RectF),
    draw_text: unsafe extern "system" fn(
        *mut c_void,
        *const u16,
        u32,
        *mut TextFormat,
        *const RectF,
        *mut Brush,
        u32,
        u32,
    ),
    draw_text_layout:
        unsafe extern "system" fn(*mut c_void, PointF, *mut TextLayout, *mut Brush, u32),
    unused_before_text_antialias: [usize; 5],
    set_text_antialias_mode: unsafe extern "system" fn(*mut c_void, u32),
    unused_before_clip: [usize; 10],
    push_axis_aligned_clip: unsafe extern "system" fn(*mut c_void, *const RectF, u32),
    pop_axis_aligned_clip: unsafe extern "system" fn(*mut c_void),
    clear: unsafe extern "system" fn(*mut c_void, *const Color),
    begin_draw: unsafe extern "system" fn(*mut c_void),
    end_draw: unsafe extern "system" fn(*mut c_void, *mut u64, *mut u64) -> i32,
    get_pixel_format: usize,
    set_dpi: unsafe extern "system" fn(*mut c_void, f32, f32),
    unused_after_dpi: [usize; 5],
}

#[repr(C)]
struct HwndTargetVtable {
    common: CommonTargetVtable,
    check_window_state: usize,
    resize: unsafe extern "system" fn(*mut D2dTarget, *const SizeU) -> i32,
}

#[repr(C)]
struct DcTargetVtable {
    common: CommonTargetVtable,
    bind_dc: unsafe extern "system" fn(*mut DcTarget, HDC, *const RECT) -> i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}

#[repr(C)]
struct PixelFormat {
    format: u32,
    alpha_mode: u32,
}

#[repr(C)]
struct RenderTargetProperties {
    target_type: u32,
    pixel_format: PixelFormat,
    dpi_x: f32,
    dpi_y: f32,
    usage: u32,
    min_level: u32,
}

#[repr(C)]
struct SizeU {
    width: u32,
    height: u32,
}

#[repr(C)]
struct HwndRenderTargetProperties {
    hwnd: HWND,
    pixel_size: SizeU,
    present_options: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[repr(C)]
struct RoundedRect {
    rect: RectF,
    radius_x: f32,
    radius_y: f32,
}

pub mod font;
pub use font::{Align, TextStyle};
use font::{FORMAT_COUNT, FORMATS, family, variable_installed};

#[cfg(any(
    feature = "files",
    feature = "people",
    feature = "calendar",
    feature = "ask"
))]
pub mod image;
#[cfg(any(
    feature = "files",
    feature = "people",
    feature = "calendar",
    feature = "ask"
))]
pub use image::Image;
#[cfg(any(
    feature = "files",
    feature = "people",
    feature = "calendar",
    feature = "ask"
))]
#[allow(unused_imports, reason = "Photos are decoded where people are shown")]
pub use image::{MAX_ENCODED, Undecodable, decode};

/// `D2D1_BITMAP_PROPERTIES`: premultiplied BGRA at 96 DPI, so one pixel is
/// one DIP before the destination rectangle scales it.
#[repr(C)]
struct BitmapProperties {
    format: u32,
    alpha_mode: u32,
    dpi_x: f32,
    dpi_y: f32,
}

/// `D2D1_BITMAP_BRUSH_PROPERTIES`.
#[repr(C)]
struct BitmapBrushProperties {
    extend_x: u32,
    extend_y: u32,
    interpolation: u32,
}

/// `D2D1_BRUSH_PROPERTIES`: opacity and a 3x2 transform.
#[repr(C)]
struct BrushProperties {
    opacity: f32,
    transform: [f32; 6],
}

/// `D2D1_ELLIPSE`.
#[repr(C)]
struct Ellipse {
    x: f32,
    y: f32,
    radius_x: f32,
    radius_y: f32,
}

#[cfg(test)]
std::thread_local! {
    static DRAWN: core::cell::RefCell<std::vec::Vec<alloc::string::String>> =
        const { core::cell::RefCell::new(std::vec::Vec::new()) };
    static WINDOW_PAINTS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

#[cfg(test)]
#[allow(dead_code, reason = "Used by modal repaint regression tests")]
pub fn window_paints() -> usize {
    WINDOW_PAINTS.with(core::cell::Cell::get)
}

/// Test builds only: the text drawn on this thread since the last call, in
/// drawing order.
#[cfg(test)]
#[allow(dead_code, reason = "Used by the list rendering tests")]
pub fn take_drawn() -> std::vec::Vec<alloc::string::String> {
    DRAWN.with(|drawn| core::mem::take(&mut *drawn.borrow_mut()))
}

/// One Direct2D drawing pass. Coordinates are device-independent pixels.
pub struct Canvas<'a> {
    target: *mut c_void,
    vtable: *const CommonTargetVtable,
    brush: *mut Brush,
    formats: &'a [ComPtr<TextFormat>; FORMAT_COUNT],
    #[cfg_attr(
        not(feature = "files"),
        allow(dead_code, reason = "Files' marked text")
    )]
    dwrite: *mut DwriteFactory,
    /// The renderer's Direct2D factory, borrowed for the pass (Files'
    /// shield geometry).
    #[cfg_attr(
        not(feature = "files"),
        allow(dead_code, reason = "Files' sensitivity labels")
    )]
    d2d: *mut D2dFactory,
    /// UTF-16 conversion buffer, reused by every text call in the pass.
    wide: Vec<u16>,
    /// Multiplies the alpha of everything drawn (fades); 1 by default.
    opacity: f32,
}

/// Converts UTF-8 display text to UTF-16 once, at the Win32 boundary, with
/// `MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS)` into a reused
/// buffer (cleared first). Returns `false` if the text cannot be converted.
/// Display text is neutralized before it reaches here (AGENTS.md 3a).
pub fn wide_into(text: &str, output: &mut Vec<u16>) -> bool {
    output.clear();
    if text.is_empty() {
        return true;
    }
    let Ok(length) = i32::try_from(text.len()) else {
        return false;
    };
    // SAFETY: The input is `length` valid bytes; a null output with size 0
    // only measures.
    let needed = unsafe {
        MultiByteToWideChar(
            CP_UTF8,
            MB_ERR_INVALID_CHARS,
            text.as_ptr(),
            length,
            ptr::null_mut(),
            0,
        )
    };
    let Ok(units) = usize::try_from(needed) else {
        return false;
    };
    if units == 0 {
        return false;
    }
    output.resize(units, 0);
    // SAFETY: The output holds exactly `needed` units, as measured above.
    let written = unsafe {
        MultiByteToWideChar(
            CP_UTF8,
            MB_ERR_INVALID_CHARS,
            text.as_ptr(),
            length,
            output.as_mut_ptr(),
            needed,
        )
    };
    if written != needed {
        output.clear();
        return false;
    }
    true
}

/// A rectangle in whole device-independent pixels: left, top, right, bottom.
pub type Rect = [i32; 4];

#[expect(
    clippy::cast_precision_loss,
    reason = "DIP coordinates are small integers"
)]
fn to_rect(value: &Rect, inset: f32) -> RectF {
    RectF {
        left: value[0] as f32 + inset,
        top: value[1] as f32 + inset,
        right: value[2] as f32 - inset,
        bottom: value[3] as f32 - inset,
    }
}

impl Canvas<'_> {
    fn set_color(&mut self, color: &Color) {
        let faded = Color {
            alpha: color.alpha * self.opacity,
            ..*color
        };
        // SAFETY: The brush belongs to this live drawing pass.
        unsafe { ((*(*self.brush).vtable).set_color)(self.brush, &raw const faded) };
    }

    /// The opacity everything drawn next is multiplied by (0..=1): the
    /// entrance's content fade and the row hover fades.
    pub fn set_opacity(&mut self, opacity: f32) {
        self.opacity = opacity.clamp(0.0, 1.0);
    }

    #[must_use]
    #[cfg_attr(
        not(any(feature = "files", feature = "people")),
        allow(dead_code, reason = "The list rows' hover fades")
    )]
    pub const fn opacity(&self) -> f32 {
        self.opacity
    }

    /// Fills a rectangle; a radius of half the size draws a circle.
    pub fn fill(&mut self, rect: Rect, radius: f32, color: &Color) {
        self.stroke(rect, radius, 0.0, color);
    }

    /// Outlines a rectangle inside its bounds, or fills it when `width` is 0.
    pub fn stroke(&mut self, rect: Rect, radius: f32, width: f32, color: &Color) {
        self.set_color(color);
        let shape = RoundedRect {
            rect: to_rect(&rect, width * 0.5),
            radius_x: radius,
            radius_y: radius,
        };
        // SAFETY: The target is between BeginDraw and EndDraw on its owning
        // thread; the shape and brush stay live, and a null stroke style
        // selects a solid line.
        unsafe {
            if width == 0.0 {
                ((*self.vtable).fill_rounded_rectangle)(self.target, &raw const shape, self.brush);
            } else {
                ((*self.vtable).draw_rounded_rectangle)(
                    self.target,
                    &raw const shape,
                    self.brush,
                    width,
                    ptr::null_mut(),
                );
            }
        }
    }

    /// Draws untrusted plain text on one line, ellipsized to `rect`.
    pub fn text(&mut self, text: &str, rect: Rect, style: TextStyle, align: Align, color: &Color) {
        #[cfg(test)]
        DRAWN.with(|drawn| drawn.borrow_mut().push(alloc::string::String::from(text)));
        let mut value = core::mem::take(&mut self.wide);
        if !wide_into(text, &mut value) {
            self.wide = value;
            return;
        }
        let Ok(length) = u32::try_from(value.len()) else {
            self.wide = value;
            return;
        };
        self.set_color(color);
        let bounds = to_rect(&rect, 0.0);
        let format = self.formats[style as usize].as_ptr();
        // SAFETY: The format, text, bounds and brush stay live for these calls;
        // alignment is a documented DWRITE_TEXT_ALIGNMENT value.
        unsafe {
            ((*(*format).vtable).set_text_alignment)(format, align as u32);
            ((*self.vtable).draw_text)(
                self.target,
                value.as_ptr(),
                length,
                format,
                &raw const bounds,
                self.brush,
                2,
                0,
            );
        }
        self.wide = value;
    }

    /// Like [`Canvas::text`], with the UTF-16 ranges `marks` returns for the
    /// converted text drawn bold (query matches). Falls back to plain text
    /// when there are no marks or DirectWrite refuses the layout.
    #[cfg(any(
        feature = "files",
        feature = "people",
        feature = "calendar",
        feature = "ask"
    ))]
    pub fn text_marked(
        &mut self,
        text: &str,
        rect: Rect,
        style: TextStyle,
        color: &Color,
        marks: impl Fn(&[u16]) -> Vec<(u32, u32)>,
    ) {
        let mut value = core::mem::take(&mut self.wide);
        let ranges = if wide_into(text, &mut value) {
            marks(&value)
        } else {
            Vec::new()
        };
        let length = u32::try_from(value.len())
            .ok()
            .filter(|_| !ranges.is_empty());
        self.wide = value;
        let Some(length) = length else {
            self.text(text, rect, style, Align::Leading, color);
            return;
        };
        #[cfg(test)]
        DRAWN.with(|drawn| drawn.borrow_mut().push(alloc::string::String::from(text)));
        self.set_color(color);
        let bounds = to_rect(&rect, 0.0);
        let format = self.formats[style as usize].as_ptr();
        let mut layout = ptr::null_mut();
        // SAFETY: The factory, format and text stay live for the call, and
        // a successful call returns one owned layout reference.
        let status = unsafe {
            ((*(*format).vtable).set_text_alignment)(format, Align::Leading as u32);
            ((*(*self.dwrite).vtable).create_text_layout)(
                self.dwrite,
                self.wide.as_ptr(),
                length,
                format,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                &raw mut layout,
            )
        };
        let Ok(owned) = ComPtr::from_created(layout, status, Error::TextFormat) else {
            self.text(text, rect, style, Align::Leading, color);
            return;
        };
        let layout = owned.as_ptr();
        for (start, length) in ranges {
            // SAFETY: The layout is live; out-of-range ranges are clamped
            // by DirectWrite. 700 is DWRITE_FONT_WEIGHT_BOLD.
            unsafe {
                ((*(*layout).vtable).set_font_weight)(layout, 700, TextRange { start, length });
            }
        }
        // SAFETY: The target is between BeginDraw and EndDraw; the layout
        // and brush are live; 2 clips to the layout box like `text`.
        unsafe {
            ((*self.vtable).draw_text_layout)(
                self.target,
                PointF {
                    x: bounds.left,
                    y: bounds.top,
                },
                layout,
                self.brush,
                2,
            );
        }
    }

    /// The width `text` takes in `style`, in whole DIPs rounded up; 0 when
    /// DirectWrite refuses the layout. Places a marker after a label.
    #[cfg(any(
        feature = "calendar",
        feature = "files",
        feature = "people",
        feature = "ask"
    ))]
    pub fn text_width(&mut self, text: &str, style: TextStyle) -> i32 {
        self.marked_width(text, style, |_| Vec::new())
    }

    /// Measures text with the same bold query ranges as `text_marked`.
    #[cfg(feature = "files")]
    pub fn text_width_marked(
        &mut self,
        text: &str,
        style: TextStyle,
        marks: impl Fn(&[u16]) -> Vec<(u32, u32)>,
    ) -> i32 {
        self.marked_width(text, style, marks)
    }

    #[cfg(any(
        feature = "calendar",
        feature = "files",
        feature = "people",
        feature = "ask"
    ))]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "Widths are clamped to the 4096-DIP layout box"
    )]
    fn marked_width(
        &mut self,
        text: &str,
        style: TextStyle,
        marks: impl Fn(&[u16]) -> Vec<(u32, u32)>,
    ) -> i32 {
        let mut value = core::mem::take(&mut self.wide);
        let converted = wide_into(text, &mut value);
        self.wide = value;
        let Ok(length) = u32::try_from(self.wide.len()) else {
            return 0;
        };
        if !converted || length == 0 {
            return 0;
        }
        let format = self.formats[style as usize].as_ptr();
        let mut layout = ptr::null_mut();
        // SAFETY: The factory, format and text stay live for the call, and
        // a successful call returns one owned layout reference.
        let status = unsafe {
            ((*(*format).vtable).set_text_alignment)(format, Align::Leading as u32);
            ((*(*self.dwrite).vtable).create_text_layout)(
                self.dwrite,
                self.wide.as_ptr(),
                length,
                format,
                4096.0,
                256.0,
                &raw mut layout,
            )
        };
        let Ok(owned) = ComPtr::from_created(layout, status, Error::TextFormat) else {
            return 0;
        };
        let layout = owned.as_ptr();
        for (start, length) in marks(&self.wide) {
            // SAFETY: The layout is live; DirectWrite clamps ranges.
            unsafe {
                ((*(*layout).vtable).set_font_weight)(layout, 700, TextRange { start, length });
            }
        }
        let mut metrics = TextMetrics::default();
        // SAFETY: The layout is live and the metrics structure is writable.
        let status = unsafe { ((*(*layout).vtable).get_metrics)(layout, &raw mut metrics) };
        if status < 0 || !metrics.width.is_finite() {
            return 0;
        }
        (metrics.width.clamp(0.0, 4096.0) + 0.99) as i32
    }

    /// Draws decoded pixels scaled into `rect`, or clipped to the circle
    /// inscribed in it (avatars). Nothing is drawn if Direct2D refuses the
    /// bitmap; the caller's fallback stays underneath.
    #[cfg(any(
        feature = "files",
        feature = "people",
        feature = "calendar",
        feature = "ask"
    ))]
    #[expect(
        clippy::cast_precision_loss,
        reason = "Image sides are at most 256 pixels"
    )]
    pub fn image(&mut self, image: &Image, rect: Rect, circle: bool) {
        let expected = u64::from(image.width) * u64::from(image.height) * 4;
        if image.width == 0 || image.height == 0 || image.pixels.len() as u64 != expected {
            return;
        }
        let properties = BitmapProperties {
            // DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED.
            format: 87,
            alpha_mode: 1,
            dpi_x: 96.0,
            dpi_y: 96.0,
        };
        let mut bitmap = ptr::null_mut();
        // SAFETY: Between BeginDraw and EndDraw on the owning thread; the
        // pixels hold `height` rows of `width * 4` bytes (checked above) and
        // are copied by the call.
        let status = unsafe {
            ((*self.vtable).create_bitmap)(
                self.target,
                SizeU {
                    width: image.width,
                    height: image.height,
                },
                image.pixels.as_ptr().cast(),
                image.width * 4,
                &raw const properties,
                &raw mut bitmap,
            )
        };
        let Ok(bitmap) = ComPtr::from_created(bitmap, status, Error::Draw) else {
            return;
        };
        let bounds = to_rect(&rect, 0.0);
        if !circle {
            // SAFETY: Live target and bitmap; linear interpolation (1); a
            // null source rectangle draws the whole bitmap.
            unsafe {
                ((*self.vtable).draw_bitmap)(
                    self.target,
                    bitmap.as_ptr(),
                    &raw const bounds,
                    self.opacity,
                    1,
                    ptr::null(),
                );
            }
            return;
        }
        let (width, height) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
        let brush_properties = BrushProperties {
            opacity: self.opacity,
            transform: [
                width / image.width as f32,
                0.0,
                0.0,
                height / image.height as f32,
                bounds.left,
                bounds.top,
            ],
        };
        let mode = BitmapBrushProperties {
            // D2D1_EXTEND_MODE_CLAMP, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR.
            extend_x: 0,
            extend_y: 0,
            interpolation: 1,
        };
        let mut brush = ptr::null_mut();
        // SAFETY: Live target and bitmap; both property structures outlive
        // the call; the out pointer receives one owned reference on success.
        let status = unsafe {
            ((*self.vtable).create_bitmap_brush)(
                self.target,
                bitmap.as_ptr(),
                &raw const mode,
                &raw const brush_properties,
                &raw mut brush,
            )
        };
        let Ok(brush) = ComPtr::from_created(brush, status, Error::Draw) else {
            return;
        };
        let ellipse = Ellipse {
            x: bounds.left + width * 0.5,
            y: bounds.top + height * 0.5,
            radius_x: width * 0.5,
            radius_y: height * 0.5,
        };
        // SAFETY: Live target, ellipse and brush within this drawing pass.
        unsafe { ((*self.vtable).fill_ellipse)(self.target, &raw const ellipse, brush.as_ptr()) };
    }

    /// Fills a shield (flat shoulders, curved sides to a bottom point)
    /// inside `rect`: Files' sensitivity label mark.
    #[cfg_attr(
        not(feature = "files"),
        allow(dead_code, reason = "Files' sensitivity labels")
    )]
    #[expect(
        clippy::cast_precision_loss,
        reason = "DIP coordinates are small integers"
    )]
    pub fn fill_shield(&mut self, rect: Rect, color: &Color) {
        let (left, top) = (rect[0] as f32, rect[1] as f32);
        let (width, height) = ((rect[2] - rect[0]) as f32, (rect[3] - rect[1]) as f32);
        let at = |x: f32, y: f32| PointF {
            x: left + width * x,
            y: top + height * y,
        };
        let mut path = ptr::null_mut();
        // SAFETY: The renderer's factory outlives the pass; the out pointer
        // receives one owned reference.
        let status =
            unsafe { ((*(*self.d2d).vtable).create_path_geometry)(self.d2d, &raw mut path) };
        let Ok(path) = ComPtr::from_created(path, status, Error::Draw) else {
            return;
        };
        let mut sink = ptr::null_mut();
        // SAFETY: A new, unopened path; the out pointer receives the sink.
        let status = unsafe { ((*(*path.as_ptr()).vtable).open)(path.as_ptr(), &raw mut sink) };
        let Ok(sink) = ComPtr::from_created(sink, status, Error::Draw) else {
            return;
        };
        let lines = [at(1.0, 0.16), at(1.0, 0.48)];
        let right = [at(1.0, 0.76), at(0.78, 0.91), at(0.5, 1.0)];
        let left_side = [at(0.22, 0.91), at(0.0, 0.76), at(0.0, 0.48)];
        let shoulder = at(0.0, 0.16);
        let s = sink.as_ptr();
        // SAFETY: The open sink takes one filled, closed figure, then is
        // closed before the geometry is drawn; every point outlives its call.
        let closed = unsafe {
            let vtable = &*(*s).vtable;
            // D2D1_FIGURE_BEGIN_FILLED.
            (vtable.begin_figure)(s, at(0.5, 0.0), 0);
            (vtable.add_lines)(s, lines.as_ptr(), 2);
            (vtable.add_bezier)(s, &raw const right);
            (vtable.add_bezier)(s, &raw const left_side);
            (vtable.add_lines)(s, &raw const shoulder, 1);
            // D2D1_FIGURE_END_CLOSED.
            (vtable.end_figure)(s, 1);
            (vtable.close)(s)
        };
        if closed < 0 {
            return;
        }
        self.set_color(color);
        // SAFETY: Live target, closed geometry and brush in this pass; no
        // opacity brush.
        unsafe {
            ((*self.vtable).fill_geometry)(self.target, path.as_ptr(), self.brush, ptr::null_mut());
        }
    }

    pub fn clip(&mut self, rect: Rect) {
        let bounds = to_rect(&rect, 0.0);
        // SAFETY: The caller pairs every clip with `unclip` in this pass.
        unsafe { ((*self.vtable).push_axis_aligned_clip)(self.target, &raw const bounds, 1) };
    }

    pub fn unclip(&mut self) {
        // SAFETY: This pops the clip pushed earlier in the same pass.
        unsafe { ((*self.vtable).pop_axis_aligned_clip)(self.target) };
    }
}

pub struct Renderer {
    target: Option<ComPtr<D2dTarget>>,
    formats: [ComPtr<TextFormat>; FORMAT_COUNT],
    d2d_factory: ComPtr<D2dFactory>,
    dwrite_factory: ComPtr<DwriteFactory>,
    hwnd: HWND,
    dpi: u32,
    width: u32,
    height: u32,
}

#[expect(
    clippy::cast_precision_loss,
    reason = "Direct2D takes DPI as f32; real display DPI fits exactly"
)]
fn target_properties(dpi: u32) -> RenderTargetProperties {
    RenderTargetProperties {
        target_type: 0,
        pixel_format: PixelFormat {
            format: 87,
            alpha_mode: 1,
        },
        dpi_x: dpi as f32,
        dpi_y: dpi as f32,
        usage: 0,
        min_level: 0,
    }
}

/// Runs one complete BeginDraw/EndDraw pass on a live render target.
fn run_pass(
    target: *mut c_void,
    vtable: *const CommonTargetVtable,
    formats: &[ComPtr<TextFormat>; FORMAT_COUNT],
    dwrite: *mut DwriteFactory,
    d2d: *mut D2dFactory,
    background: Color,
    draw: impl FnOnce(&mut Canvas<'_>),
) -> Result<i32, Error> {
    let mut brush = ptr::null_mut();
    // SAFETY: The target and color are live, null brush properties select
    // defaults, and the output receives an owned brush reference.
    let status = unsafe {
        ((*vtable).create_solid_color_brush)(
            target,
            &raw const background,
            ptr::null(),
            &raw mut brush,
        )
    };
    let brush = ComPtr::from_created(brush, status, Error::Brush)?;
    // SAFETY: The target is live, grayscale antialiasing is valid for a
    // premultiplied surface, and BeginDraw is matched by EndDraw below.
    unsafe {
        ((*vtable).set_text_antialias_mode)(target, 2);
        ((*vtable).begin_draw)(target);
        ((*vtable).clear)(target, &raw const background);
    }
    let mut canvas = Canvas {
        target,
        vtable,
        brush: brush.as_ptr(),
        formats,
        dwrite,
        d2d,
        wide: Vec::new(),
        opacity: 1.0,
    };
    draw(&mut canvas);
    // SAFETY: This matches the BeginDraw above on the same live target.
    Ok(unsafe { ((*vtable).end_draw)(target, ptr::null_mut(), ptr::null_mut()) })
}

impl Renderer {
    pub fn new(hwnd: HWND, dpi: u32, width: u32, height: u32) -> Result<Self, Error> {
        let mut d2d = ptr::null_mut();
        // SAFETY: The IID and output pointer match D2D1CreateFactory's ABI;
        // null options select defaults and the returned reference is owned.
        let status = unsafe { D2D1CreateFactory(0, &IID_D2D_FACTORY, ptr::null(), &raw mut d2d) };
        let d2d_factory = ComPtr::from_created(d2d.cast(), status, Error::Direct2D)?;

        let mut dwrite = ptr::null_mut();
        // SAFETY: The IID and output pointer match DWriteCreateFactory's ABI;
        // a successful call returns one owned factory reference.
        let status = unsafe { DWriteCreateFactory(0, &IID_DWRITE_FACTORY, &raw mut dwrite) };
        let dwrite_factory: ComPtr<DwriteFactory> =
            ComPtr::from_created(dwrite.cast(), status, Error::DirectWrite)?;

        let variable = variable_installed(&dwrite_factory);
        let mut formats = Vec::with_capacity(FORMATS.len());
        for (face, weight, size) in FORMATS {
            formats.push(Self::text_format(
                &dwrite_factory,
                family(face, variable),
                weight,
                size,
            )?);
        }
        let formats: [ComPtr<TextFormat>; FORMAT_COUNT] =
            formats.try_into().map_err(|_| Error::TextFormat)?;
        let mut renderer = Self {
            target: None,
            formats,
            d2d_factory,
            dwrite_factory,
            hwnd,
            dpi,
            width,
            height,
        };
        renderer.ensure_target()?;
        Ok(renderer)
    }

    fn text_format(
        factory: &ComPtr<DwriteFactory>,
        family: *const u16,
        weight: u32,
        size: f32,
    ) -> Result<ComPtr<TextFormat>, Error> {
        let mut format = ptr::null_mut();
        let factory = factory.as_ptr();
        // SAFETY: The factory and vtable are live; the family (from `family`)
        // and locale are static NUL-terminated UTF-16 literals, and the
        // output receives an owned text format.
        let status = unsafe {
            ((*(*factory).vtable).create_text_format)(
                factory,
                family,
                ptr::null_mut(),
                weight,
                0,
                5,
                size,
                windows_sys::w!("en-us"),
                &raw mut format,
            )
        };
        let format = ComPtr::from_created(format, status, Error::TextFormat)?;
        let mut sign = ptr::null_mut();
        let trimming = Trimming {
            granularity: 1,
            delimiter: 0,
            delimiter_count: 0,
        };
        // SAFETY: The live format receives documented enumeration values:
        // centered paragraphs, no wrapping and character trimming. The
        // format retains its own reference to the trimming sign.
        let status = unsafe {
            let raw = format.as_ptr();
            let vtable = (*raw).vtable;
            let sign_status =
                ((*(*factory).vtable).create_ellipsis_trimming_sign)(factory, raw, &raw mut sign);
            let sign = ComPtr::from_created(sign, sign_status, Error::TextFormat)?;
            ((*vtable).set_paragraph_alignment)(raw, 2)
                | ((*vtable).set_word_wrapping)(raw, 1)
                | ((*vtable).set_trimming)(raw, &raw const trimming, sign.as_ptr())
        };
        if status < 0 {
            return Err(Error::TextFormat);
        }
        Ok(format)
    }

    fn ensure_target(&mut self) -> Result<(), Error> {
        if self.target.is_some() {
            return Ok(());
        }
        let properties = target_properties(self.dpi);
        let window_properties = HwndRenderTargetProperties {
            hwnd: self.hwnd,
            pixel_size: SizeU {
                width: self.width,
                height: self.height,
            },
            present_options: 0,
        };
        let mut target = ptr::null_mut();
        let factory = self.d2d_factory.as_ptr();
        // SAFETY: The factory is live, the property layouts match the SDK,
        // the HWND is owned by the UI thread, and the output is initialized.
        let status = unsafe {
            ((*(*factory).vtable).create_hwnd_render_target)(
                factory,
                &raw const properties,
                &raw const window_properties,
                &raw mut target,
            )
        };
        self.target = Some(ComPtr::from_created(target, status, Error::RenderTarget)?);
        Ok(())
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "Direct2D takes DPI as f32; real display DPI fits exactly"
    )]
    pub fn resize(&mut self, width: u32, height: u32, dpi: u32) -> Result<(), Error> {
        if width == 0 || height == 0 || dpi == 0 {
            return Ok(());
        }
        if (width, height, dpi) == (self.width, self.height, self.dpi) {
            return Ok(());
        }
        self.width = width;
        self.height = height;
        self.dpi = dpi;
        if let Some(target) = &self.target {
            let target = target.as_ptr();
            let size = SizeU { width, height };
            // SAFETY: The live target is on its owning UI thread; dimensions
            // are physical pixels and the DPI value is positive.
            let status = unsafe {
                ((*(*target).vtable).common.set_dpi)(target.cast(), dpi as f32, dpi as f32);
                ((*(*target).vtable).resize)(target, &raw const size)
            };
            if status == RECREATE_TARGET {
                self.target = None;
            } else if status < 0 {
                return Err(Error::Resize);
            }
        }
        Ok(())
    }

    /// Paints the window. Returns false when Direct2D requests a target
    /// recreation and the frame must be drawn again.
    pub fn paint(
        &mut self,
        background: Color,
        draw: impl FnOnce(&mut Canvas<'_>),
    ) -> Result<bool, Error> {
        #[cfg(test)]
        WINDOW_PAINTS.with(|count| count.set(count.get() + 1));
        self.ensure_target()?;
        let Some(target) = &self.target else {
            return Err(Error::RenderTarget);
        };
        let target = target.as_ptr();
        // SAFETY: The live target's vtable begins with the common methods.
        let vtable = unsafe { &raw const (*(*target).vtable).common };
        let status = run_pass(
            target.cast(),
            vtable,
            &self.formats,
            self.dwrite_factory.as_ptr(),
            self.d2d_factory.as_ptr(),
            background,
            draw,
        )?;
        if status == RECREATE_TARGET {
            self.target = None;
            Ok(false)
        } else if status < 0 {
            Err(Error::Draw)
        } else {
            Ok(true)
        }
    }

    /// Paints into a caller-owned device context, for offscreen checks.
    #[cfg(test)]
    pub fn paint_dc(
        &mut self,
        dc: HDC,
        bounds: RECT,
        background: Color,
        draw: impl FnOnce(&mut Canvas<'_>),
    ) -> Result<(), Error> {
        let properties = target_properties(self.dpi);
        let mut target = ptr::null_mut();
        let factory = self.d2d_factory.as_ptr();
        // SAFETY: The live factory initializes one owned DC render target.
        let status = unsafe {
            ((*(*factory).vtable).create_dc_render_target)(
                factory,
                &raw const properties,
                &raw mut target,
            )
        };
        let target: ComPtr<DcTarget> = ComPtr::from_created(target, status, Error::RenderTarget)?;
        let raw = target.as_ptr();
        // SAFETY: The caller's DC and rectangle stay live for this pass.
        if unsafe { ((*(*raw).vtable).bind_dc)(raw, dc, &raw const bounds) } < 0 {
            return Err(Error::Draw);
        }
        // SAFETY: The live target's vtable begins with the common methods.
        let vtable = unsafe { &raw const (*(*raw).vtable).common };
        if run_pass(
            raw.cast(),
            vtable,
            &self.formats,
            self.dwrite_factory.as_ptr(),
            self.d2d_factory.as_ptr(),
            background,
            draw,
        )? < 0
        {
            return Err(Error::Draw);
        }
        Ok(())
    }
}
