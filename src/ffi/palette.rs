#![allow(unsafe_code)]
//! Design tokens shared by the Calendar UI and the list component.

use windows_sys::Win32::Graphics::Gdi::{
    COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_HOTLIGHT, COLOR_WINDOW,
    COLOR_WINDOWTEXT, GetSysColor, SYS_COLOR_INDEX,
};

use super::window::{Theme, color_from_colorref};
use crate::com::Color;
use companion::list::AVATAR_COLORS;

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub(super) base: Color,
    pub(super) text: Color,
    pub(super) text2: Color,
    pub(super) text3: Color,
    pub(super) muted: Color,
    pub(super) card: Color,
    pub(super) divider: Color,
    pub(super) border: Color,
    pub(super) accent: Color,
    pub(super) fill: Color,
    pub(super) on_fill: Color,
    pub(super) soft: Color,
    pub(super) card_hover: Color,
    pub(super) subtle_hover: Color,
    /// A subtle control held down (Fluent `colorSubtleBackgroundPressed`).
    pub(super) subtle_pressed: Color,
    pub(super) border_hover: Color,
    pub(super) fill_hover: Color,
    /// A primary button held down (Fluent `colorBrandBackgroundPressed`).
    pub(super) fill_pressed: Color,
}

pub(super) const fn rgb(red: u8, green: u8, blue: u8) -> Color {
    Color {
        red: red as f32 / 255.0,
        green: green as f32 / 255.0,
        blue: blue as f32 / 255.0,
        alpha: 1.0,
    }
}

fn system(index: SYS_COLOR_INDEX) -> Color {
    // SAFETY: Callers pass documented system color indices.
    color_from_colorref(unsafe { GetSysColor(index) })
}

/// The surface's opacity over Acrylic, light and dark: the theme's surface
/// colour over the system's frosted backdrop reads as frosted glass, and
/// every text colour keeps 4.5:1 contrast against the worst backdrop the
/// system material shows (tested: light no darker than `0xb4`, dark no
/// brighter than `0x8c`; docs/ux-spec.md "Material").
pub(super) const TINT: [f32; 2] = [0.88, 0.85];

/// The clear colour over Acrylic: the surface (`base`) at the theme's tint
/// opacity, straight (not premultiplied) alpha.
pub(super) fn material(theme: Theme) -> Color {
    let mut color = palette(theme).base;
    color.alpha = TINT[usize::from(theme.dark)];
    color
}

/// Avatar colours, derived from the public Fluent UI avatar palette: light
/// themes draw the shade on the tint, dark themes the tint on the shade.
/// Each pair meets 4.5:1 text contrast (tested).
const AVATAR: [(u32, u32); AVATAR_COLORS as usize] = [
    (0x00f1_bbbc, 0x0075_1d1f), // red
    (0x00ef_c4ad, 0x0071_2d09), // pumpkin
    (0x00f9_e2ae, 0x0063_4300), // marigold
    (0x00a7_e3a5, 0x0009_4509), // green
    (0x00a6_e9ed, 0x0000_575d), // teal
    (0x00a9_d3f2, 0x0000_4377), // blue
    (0x00c8_d1fa, 0x002c_3c85), // cornflower
    (0x00c6_b1de, 0x0040_1b6c), // purple
    (0x00ed_bbe7, 0x006b_0062), // magenta
    (0x00dd_c3b0, 0x0050_301a), // brown
];

/// The circle fill and text colour for an avatar colour index.
pub(super) fn avatar_colors(index: u8, theme: Theme) -> (Color, Color) {
    let colors = palette(theme);
    if theme.high_contrast {
        return (colors.base, colors.text);
    }
    let (tint, shade) = AVATAR[usize::from(index) % AVATAR.len()];
    let color = |value: u32| {
        let [blue, green, red, _] = value.to_le_bytes();
        rgb(red, green, blue)
    };
    if theme.dark {
        (color(shade), color(tint))
    } else {
        (color(tint), color(shade))
    }
}

// Values follow the public Fluent UI web light and dark color tokens; see
// PROVENANCE.md. High contrast uses the user's system colors.
pub(super) fn palette(theme: Theme) -> Palette {
    if theme.high_contrast {
        let window = system(COLOR_WINDOW);
        let text = system(COLOR_WINDOWTEXT);
        return Palette {
            base: window,
            text,
            text2: text,
            text3: text,
            muted: system(COLOR_GRAYTEXT),
            card: window,
            divider: text,
            border: text,
            accent: text,
            fill: system(COLOR_HIGHLIGHT),
            on_fill: system(COLOR_HIGHLIGHTTEXT),
            soft: window,
            card_hover: window,
            subtle_hover: window,
            subtle_pressed: window,
            border_hover: system(COLOR_HOTLIGHT),
            fill_hover: system(COLOR_HIGHLIGHT),
            fill_pressed: system(COLOR_HIGHLIGHT),
        };
    }
    if theme.dark {
        Palette {
            base: rgb(0x20, 0x20, 0x20),
            text: rgb(0xff, 0xff, 0xff),
            text2: rgb(0xd6, 0xd6, 0xd6),
            text3: rgb(0xad, 0xad, 0xad),
            muted: rgb(0x99, 0x99, 0x99),
            card: rgb(0x29, 0x29, 0x29),
            divider: rgb(0x3d, 0x3d, 0x3d),
            border: rgb(0x66, 0x66, 0x66),
            accent: rgb(0x47, 0x9e, 0xf5),
            fill: rgb(0x11, 0x5e, 0xa3),
            on_fill: rgb(0xff, 0xff, 0xff),
            soft: rgb(0x08, 0x23, 0x38),
            card_hover: rgb(0x3d, 0x3d, 0x3d),
            subtle_hover: rgb(0x38, 0x38, 0x38),
            subtle_pressed: rgb(0x2e, 0x2e, 0x2e),
            border_hover: rgb(0x75, 0x75, 0x75),
            fill_hover: rgb(0x0f, 0x6c, 0xbd),
            fill_pressed: rgb(0x0c, 0x3b, 0x5e),
        }
    } else {
        Palette {
            base: rgb(0xf3, 0xf3, 0xf3),
            text: rgb(0x24, 0x24, 0x24),
            text2: rgb(0x42, 0x42, 0x42),
            text3: rgb(0x61, 0x61, 0x61),
            muted: rgb(0x70, 0x70, 0x70),
            card: rgb(0xff, 0xff, 0xff),
            divider: rgb(0xe0, 0xe0, 0xe0),
            border: rgb(0xd1, 0xd1, 0xd1),
            accent: rgb(0x0f, 0x6c, 0xbd),
            fill: rgb(0x0f, 0x6c, 0xbd),
            on_fill: rgb(0xff, 0xff, 0xff),
            soft: rgb(0xeb, 0xf3, 0xfc),
            card_hover: rgb(0xf5, 0xf5, 0xf5),
            subtle_hover: rgb(0xf5, 0xf5, 0xf5),
            subtle_pressed: rgb(0xe0, 0xe0, 0xe0),
            border_hover: rgb(0xc7, 0xc7, 0xc7),
            fill_hover: rgb(0x11, 0x5e, 0xa3),
            fill_pressed: rgb(0x0c, 0x3b, 0x5e),
        }
    }
}
