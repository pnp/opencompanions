use super::super::palette::{Palette, palette, rgb};
use super::super::window::Theme;
use super::{DOCUMENT_GLYPH, ListUi, PERSON_GLYPH, Photos, Style, avatar_colors};
use crate::com::{Align, Canvas, Color, Image, Rect, TextStyle};
use companion::files::Kind;
use companion::list::{Focus, Ink, Leading};
use companion::presence::Presence;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;

/// Files' raised row (the reference): a wide, soft shadow, drawn as
/// spreading translucent layers under the card.
#[cfg(feature = "files")]
fn paint_soft(canvas: &mut Canvas<'_>, theme: Theme, [x1, y1, x2, y2]: Rect) {
    let alpha = if theme.dark { 0.05 } else { 0.025 };
    for (spread, radius) in [(10, 16.0), (7, 13.0), (4, 10.0)] {
        canvas.fill(
            [x1 - spread, y1 - spread + 4, x2 + spread, y2 + spread + 4],
            radius,
            &Color {
                red: 0.0,
                green: 0.0,
                blue: 0.0,
                alpha,
            },
        );
    }
}

/// A quick action's colour for its [`Ink`]: full text, muted at rest (at
/// least 3:1 against the surface, WCAG 1.4.11), and the Fluent disabled
/// foreground (`colorNeutralForegroundDisabled`), which is fainter than the
/// resting one. High contrast never dims an available action: window text
/// (highlight text on the selected row), and the system's gray text for a
/// disabled one.
fn action_color(colors: &Palette, theme: Theme, ink: Ink, highlighted: bool) -> Color {
    match ink {
        _ if highlighted => colors.on_fill,
        Ink::Full => colors.text,
        Ink::Rest if theme.high_contrast => colors.text,
        Ink::Rest if theme.dark => rgb(0x8a, 0x8a, 0x8a),
        Ink::Rest => rgb(0x85, 0x85, 0x85),
        Ink::Disabled if theme.high_contrast => colors.muted,
        Ink::Disabled if theme.dark => rgb(0x5c, 0x5c, 0x5c),
        Ink::Disabled => rgb(0xbd, 0xbd, 0xbd),
    }
}

/// The elevated row card: `colorNeutralBackground1` with radius 6 over an
/// approximated `shadow8` (Direct2D blur is not used: two soft offset
/// layers at the token's ambient and key alphas, halved).
fn paint_card(canvas: &mut Canvas<'_>, theme: Theme, [x1, y1, x2, y2]: Rect) {
    let (ambient, key) = if theme.dark {
        (0.12, 0.14)
    } else {
        (0.06, 0.07)
    };
    let shade = |alpha: f32| Color {
        red: 0.0,
        green: 0.0,
        blue: 0.0,
        alpha,
    };
    canvas.fill([x1 - 1, y1 - 1, x2 + 1, y2 + 1], 7.0, &shade(ambient));
    canvas.fill([x1, y1 + 2, x2, y2 + 3], 6.0, &shade(key));
    let card = if theme.dark {
        rgb(0x29, 0x29, 0x29)
    } else {
        rgb(0xff, 0xff, 0xff)
    };
    canvas.fill([x1, y1, x2, y2], 6.0, &card);
}

/// A presence badge's colour (docs/visual-spec.md "Presence colors": the
/// public Fluent tokens' web values; the spec asserts token identities, not
/// historical RGB). High contrast uses the text colour.
#[cfg(feature = "people")]
fn presence_color(presence: Presence, theme: Theme) -> Color {
    if theme.high_contrast {
        return palette(theme).text;
    }
    let [red, green, blue] = match (presence, theme.dark) {
        (Presence::Available, false) => [0x13, 0xa1, 0x0e],
        (Presence::Available, true) => [0x54, 0xb0, 0x54],
        (Presence::Busy | Presence::DoNotDisturb, _) => [0xd1, 0x34, 0x38],
        (Presence::Away, _) => [0xea, 0xa3, 0x00],
        (Presence::OutOfOffice, false) => [0xc2, 0x39, 0xb3],
        (Presence::OutOfOffice, true) => [0xda, 0x7e, 0xd0],
        (Presence::Offline | Presence::Unknown, false) => [0x61, 0x61, 0x61],
        (Presence::Offline | Presence::Unknown, true) => [0xad, 0xad, 0xad],
    };
    rgb(red, green, blue)
}

/// The presence badge at the avatar's bottom end (12 DIPs on rows, 16 on
/// the person card) with a 1-DIP ring in the surface colour. Each state
/// has its own symbol (docs/visual-spec.md 3: "not color alone"):
/// available a check, away a clock, out of office an arrow, do not disturb
/// a bar, offline and unknown a ring with a cross; busy is the plain disc.
/// The row's accessible name also carries the presence name.
#[cfg(feature = "people")]
pub(in super::super) fn paint_badge(
    canvas: &mut Canvas<'_>,
    theme: Theme,
    presence: Presence,
    avatar: Rect,
    size: i32,
) {
    let [_, _, right, bottom] = avatar;
    let ring = [right - size - 1, bottom - size - 1, right + 1, bottom + 1];
    let badge = [right - size, bottom - size, right, bottom];
    let colors = palette(theme);
    #[expect(clippy::cast_precision_loss, reason = "Badge sizes are 12 or 16")]
    let radius = size as f32 / 2.0;
    canvas.fill(ring, radius + 1.0, &colors.base);
    let color = presence_color(presence, theme);
    let symbol = match presence {
        Presence::Available => Some("\u{e73e}"),
        Presence::Away => Some("\u{e917}"),
        Presence::OutOfOffice => Some("\u{e72b}"),
        Presence::Offline | Presence::Unknown => Some("\u{e711}"),
        Presence::Busy | Presence::DoNotDisturb => None,
    };
    match presence {
        Presence::Offline | Presence::Unknown | Presence::OutOfOffice => {
            canvas.stroke(
                [badge[0] + 1, badge[1] + 1, badge[2] - 1, badge[3] - 1],
                radius - 1.0,
                1.5,
                &color,
            );
        }
        Presence::DoNotDisturb => {
            canvas.fill(badge, radius, &color);
            let bar = size / 4;
            canvas.fill(
                [
                    badge[0] + bar,
                    badge[1] + size / 2 - 1,
                    badge[2] - bar,
                    badge[3] - size / 2 + 1,
                ],
                1.0,
                &colors.base,
            );
        }
        _ => canvas.fill(badge, radius, &color),
    }
    if let Some(symbol) = symbol {
        // On the disc the symbol is the surface colour; on a ring it takes
        // the state colour.
        let ink = if matches!(presence, Presence::Available | Presence::Away) {
            colors.base
        } else {
            color
        };
        let inset = size / 8;
        canvas.text(
            symbol,
            [
                badge[0] + inset,
                badge[1] + inset,
                badge[2] - inset,
                badge[3] - inset,
            ],
            TextStyle::Glyph,
            Align::Center,
            &ink,
        );
    }
}

impl ListUi {
    /// A row's name, 14/20 semibold (spec: names); in Files the query's
    /// words are drawn bold where they occur.
    fn paint_name(&self, canvas: &mut Canvas<'_>, name: &str, bounds: Rect, color: &Color) {
        if !self.query.trim().is_empty() {
            let locale = super::super::search::Locale::default();
            canvas.text_marked(name, bounds, TextStyle::BodyStrong, color, |text| {
                locale.marks(text, &self.query)
            });
            return;
        }
        canvas.text(name, bounds, TextStyle::BodyStrong, Align::Leading, color);
    }

    /// Draws the rows: separators, the hover/selection card and accent, the
    /// file tile or avatar, one or two text lines, the quick actions (a
    /// disabled one dimmed, without hover), the focus ring and,
    /// when the rows overflow, the scroll indicator. High contrast uses the
    /// system highlight colours for selection and the hot-track colour for
    /// hover.
    #[allow(clippy::too_many_lines, reason = "One pass over the visible rows")]
    pub(in super::super) fn paint(&self, canvas: &mut Canvas<'_>, theme: Theme, photos: &Photos) {
        #[cfg(feature = "files")]
        self.shields.borrow_mut().clear();
        if self.hidden {
            return;
        }
        let colors = palette(theme);
        let [left, top, right, bottom] = self.area;
        // SAFETY: GetFocus reads this thread's focus window.
        let focus = unsafe { GetFocus() };
        let selected = match self.list.focus() {
            Focus::Row(position) => Some(position),
            Focus::Search => None,
        };
        canvas.clip([left, top, right, bottom]);
        let height = self.style.row_height();
        for (position, row) in self.list.visible().enumerate() {
            let Some((row_top, row_bottom)) = self.list.row_span(position) else {
                continue;
            };
            if row_bottom <= 0 || row_top >= bottom - top {
                continue;
            }
            let y = top + row_top;
            let hovered = self.list.hover() == Some(position);
            let chosen = selected == Some(position);
            let highlighted = theme.high_contrast && chosen;
            self.paint_surface(canvas, theme, position, selected, [left, y, right]);
            let text_color = if highlighted {
                &colors.on_fill
            } else {
                &colors.text
            };
            let detail_color = if highlighted {
                &colors.on_fill
            } else {
                &colors.text3
            };
            let text_left = paint_leading(
                canvas,
                theme,
                &row.leading,
                self.picture(row, photos),
                photos.presence(&row.id),
                [left, y, height],
                highlighted,
            );
            // Rows keep their quick actions in view: muted at rest, full
            // strength on hover or focus, disabled fainter still
            // (`List::action_ink`; docs/visual-spec.md 3, 4).
            let text_right = right - self.style.quick_width();
            // Names are 14/20 semibold; a single line is centred in the row.
            let line = if row.secondary.is_empty() {
                (height - 20) / 2
            } else {
                (height - 36) / 2
            };
            #[cfg_attr(not(feature = "files"), allow(unused_mut, reason = "Files' labels"))]
            let mut name_right = text_right;
            #[cfg(feature = "files")]
            if let Some(label) = &row.sensitivity {
                // The shield follows the name, which shortens to keep it in
                // view (Office's label mark).
                let width = if self.query.trim().is_empty() {
                    canvas.text_width(&row.primary, TextStyle::BodyStrong)
                } else {
                    let locale = super::super::search::Locale::default();
                    canvas.text_width_marked(&row.primary, TextStyle::BodyStrong, |text| {
                        locale.marks(text, &self.query)
                    })
                } + 2;
                name_right = (text_left + width).min(text_right - SHIELD_ROOM);
                let shield = shield_rect(name_right, y + line);
                if name_right > text_left {
                    let behind = if highlighted {
                        &colors.fill
                    } else {
                        &colors.base
                    };
                    paint_sensitivity_shield(canvas, label, theme, shield, (text_color, behind));
                    self.shields.borrow_mut().push((position, shield));
                }
            }
            self.paint_name(
                canvas,
                &row.primary,
                [text_left, y + line, name_right, y + line + 20],
                text_color,
            );
            if !row.secondary.is_empty() {
                canvas.text(
                    &row.secondary,
                    [text_left, y + line + 20, text_right, y + line + 36],
                    TextStyle::Caption,
                    Align::Leading,
                    detail_color,
                );
            }
            // The quick actions; a working one under the pointer gets a
            // subtle fill.
            let middle = y + height / 2;
            let zone = hovered.then(|| self.quick_zone()).flatten();
            for (index, quick) in self.style.quick().iter().enumerate() {
                let enabled = self.enabled(row.actionable, index);
                let bounds = [
                    right - quick.from,
                    middle - 16,
                    right - quick.to,
                    middle + 16,
                ];
                if enabled && !theme.high_contrast && zone == Some(index) {
                    let fill = if self.pressed {
                        &colors.subtle_pressed
                    } else {
                        &colors.subtle_hover
                    };
                    canvas.fill(bounds, 4.0, fill);
                }
                let ink = self.list.action_ink(position, enabled);
                canvas.text(
                    quick.glyph,
                    bounds,
                    TextStyle::Icon,
                    Align::Center,
                    &action_color(&colors, theme, ink, highlighted),
                );
            }
            if chosen && focus == self.view.0 {
                canvas.stroke([left + 2, y, right - 2, y + height], 6.0, 2.0, &colors.text);
            }
        }
        self.paint_scroll(canvas, &colors);
        canvas.unclip();
    }

    /// A row's surface: the separator above it (hidden next to the
    /// elevated row), the hover/selection card and the selection accent
    /// (People 3 x 36, Files 3 x 24).
    fn paint_surface(
        &self,
        canvas: &mut Canvas<'_>,
        theme: Theme,
        position: usize,
        selected: Option<usize>,
        [left, y, right]: [i32; 3],
    ) {
        let colors = palette(theme);
        let height = self.style.row_height();
        let fill = [left + 4, y + 2, right - 4, y + height - 2];
        // How strongly a row is raised: selection at once, hover with its
        // fade. High contrast switches at once, keeping system colours.
        let strength = |at: usize| {
            if selected == Some(at) || (theme.high_contrast && self.list.hover() == Some(at)) {
                1.0
            } else if theme.high_contrast {
                0.0
            } else {
                self.fade.alpha(at)
            }
        };
        let hovered = self.list.hover() == Some(position);
        let chosen = selected == Some(position);
        if position > 0 {
            let raised = strength(position);
            let above = strength(position - 1);
            let covered = if raised > above { raised } else { above };
            if covered < 1.0 {
                let base = canvas.opacity();
                canvas.set_opacity(base * (1.0 - covered));
                self.paint_divider(canvas, theme, [left, y, right]);
                canvas.set_opacity(base);
            }
        }
        if theme.high_contrast && chosen {
            canvas.fill(fill, 6.0, &colors.fill);
        } else if theme.high_contrast && hovered {
            canvas.stroke(fill, 6.0, 1.0, &colors.border_hover);
        } else if !theme.high_contrast && strength(position) > 0.0 {
            let base = canvas.opacity();
            canvas.set_opacity(base * strength(position));
            #[cfg(feature = "files")]
            if matches!(self.style, Style::Files | Style::Picker) {
                paint_soft(canvas, theme, fill);
            }
            paint_card(canvas, theme, fill);
            canvas.set_opacity(base);
        }
        if chosen {
            let half = if self.style == Style::People { 18 } else { 12 };
            let middle = y + height / 2;
            let bar = if theme.high_contrast {
                &colors.on_fill
            } else {
                &colors.accent
            };
            canvas.fill([left + 4, middle - half, left + 7, middle + half], 1.5, bar);
        }
    }

    /// A row separator: a hairline in the text's own hue at low alpha, so it
    /// stays quiet over Mica and Acrylic alike (light about
    /// `colorNeutralStroke2`, dark a step below it). People's runs the row's
    /// width; Files' is fainter and inset 10. High contrast keeps its own
    /// outlines instead.
    fn paint_divider(&self, canvas: &mut Canvas<'_>, theme: Theme, [left, y, right]: [i32; 3]) {
        if theme.high_contrast {
            return;
        }
        let mut color = if theme.dark {
            rgb(0xff, 0xff, 0xff)
        } else {
            rgb(0x00, 0x00, 0x00)
        };
        // Files' person search sits among Files' rows and draws like them.
        let files = matches!(self.style, Style::Files | Style::Picker);
        let (inset, alpha) = match (files, theme.dark) {
            (true, true) => (10, 0.07),
            (true, false) => (10, 0.06),
            (false, true) => (4, 0.09),
            (false, false) => (4, 0.08),
        };
        color.alpha = alpha;
        canvas.fill([left + inset, y, right - inset, y + 1], 0.0, &color);
    }

    /// The scroll thumb, drawn as Calendar's: 3 DIPs at the right edge,
    /// half-transparent secondary text colour, only when rows overflow.
    fn paint_scroll(&self, canvas: &mut Canvas<'_>, colors: &Palette) {
        let [_, top, right, bottom] = self.area;
        let viewport = bottom - top;
        let content = i32::try_from(self.list.len())
            .unwrap_or(i32::MAX)
            .saturating_mul(self.style.row_height());
        if content <= viewport || viewport <= 0 {
            return;
        }
        let thumb = (viewport * viewport / content).max(24);
        let offset = self.list.scroll().clamp(0, content - viewport);
        let y = top + offset * (viewport - thumb) / (content - viewport);
        let mut color = colors.text3;
        color.alpha = 0.5;
        canvas.fill([right - 3, y + 2, right, y + thumb - 2], 1.5, &color);
    }
}

/// The type colour of a file glyph: Word blue, Excel green,
/// `PowerPoint` orange, PDF red, others grey. Each meets 3:1 against the
/// light or dark base and hover fill. High contrast uses the text colour.
pub(in super::super) fn kind_color(kind: Kind, theme: Theme) -> Color {
    let colors = palette(theme);
    if theme.high_contrast {
        return colors.text;
    }
    let dark = theme.dark;
    match kind {
        Kind::Word => {
            if dark {
                rgb(0x6c, 0xa4, 0xf0)
            } else {
                rgb(0x18, 0x5a, 0xbd)
            }
        }
        Kind::Excel => {
            if dark {
                rgb(0x4c, 0xc2, 0x7d)
            } else {
                rgb(0x10, 0x7c, 0x41)
            }
        }
        Kind::PowerPoint => {
            if dark {
                rgb(0xf0, 0x86, 0x5e)
            } else {
                rgb(0xc4, 0x3e, 0x1c)
            }
        }
        Kind::Pdf => {
            if dark {
                rgb(0xf4, 0x7e, 0x86)
            } else {
                rgb(0xc5, 0x0f, 0x1f)
            }
        }
        Kind::Other => colors.text3,
    }
}

/// The room a sensitivity shield takes after a name: a 4-DIP gap, the
/// 12-DIP shield and the padlock plate's 3-DIP overhang.
#[cfg(feature = "files")]
pub(in super::super) const SHIELD_ROOM: i32 = 19;

/// The shield after a name ending at `left`, on a 20-DIP line at `top`.
#[cfg(feature = "files")]
pub(in super::super) const fn shield_rect(left: i32, top: i32) -> Rect {
    [left + 4, top + 3, left + 16, top + 17]
}

/// A sensitivity label's passive mark (Office's): a shield filled with the
/// label colour (theme `text3` without one) and, when the label encrypts,
/// a small padlock in `text` at its bottom-right corner, separated from the
/// shield by a gap in `behind`. High contrast fills the shield with `text`.
#[cfg(feature = "files")]
pub(in super::super) fn paint_sensitivity_shield(
    canvas: &mut Canvas<'_>,
    label: &companion::files::SensitivityLabel,
    theme: Theme,
    rect: Rect,
    (text, behind): (&Color, &Color),
) {
    let fill = if theme.high_contrast {
        *text
    } else {
        label
            .color
            .map_or(palette(theme).text3, |[r, g, b]| rgb(r, g, b))
    };
    canvas.fill_shield(rect, &fill);
    if label.is_encrypted == Some(true) {
        // A small padlock over the shield's bottom-right corner, drawn from
        // shapes (the icon font's padlock is too large at its smallest
        // size), cut from the shield by a 1-DIP gap that follows its outline.
        let [_, _, right, bottom] = rect;
        let shackle = [right - 4, bottom - 7, right + 1, bottom - 2];
        let body = [right - 5, bottom - 4, right + 2, bottom];
        let [l, t, r, b] = shackle;
        canvas.stroke([l - 1, t - 1, r + 1, b + 1], 2.0, 3.2, behind);
        let [l, t, r, b] = body;
        canvas.fill([l - 1, t - 1, r + 1, b + 1], 2.0, behind);
        canvas.stroke(shackle, 2.0, 1.2, text);
        canvas.fill(body, 1.0, text);
    }
}

/// Draws a row's file glyph or avatar circle and returns where its text
/// starts. The avatar is always a circle: initials, or the person glyph
/// when none can be derived.
/// Draws a row's leading visual at `left` in a row at `y` of `height`
/// DIPs and returns where the text starts: a 48-DIP file tile (radius 6,
/// 1-DIP border, the shell icon inset 8, else the kind glyph) or a 48-DIP
/// avatar (the photo clipped to a circle, else initials or a person
/// glyph), 12 DIPs from the row edge and 12 before the text.
fn paint_leading(
    canvas: &mut Canvas<'_>,
    theme: Theme,
    leading: &Leading,
    picture: Option<&Image>,
    presence: Option<Presence>,
    [left, y, height]: [i32; 3],
    highlighted: bool,
) -> i32 {
    let colors = palette(theme);
    let middle = y + height / 2;
    let square = [left + 12, middle - 24, left + 60, middle + 24];
    match leading {
        Leading::File { kind, .. } => {
            let (fill, border) = tile_colors(theme);
            canvas.fill(square, 6.0, &fill);
            canvas.stroke(square, 6.0, 1.0, &border);
            let inner = [square[0] + 8, square[1] + 8, square[2] - 8, square[3] - 8];
            if let Some(icon) = picture {
                canvas.image(icon, inner, false);
            } else if badge(canvas, *kind, theme, inner, highlighted) {
            } else {
                let color = if highlighted {
                    colors.on_fill
                } else {
                    kind_color(*kind, theme)
                };
                canvas.text(
                    DOCUMENT_GLYPH,
                    inner,
                    TextStyle::Icon,
                    Align::Center,
                    &color,
                );
            }
        }
        Leading::Avatar { initials, color } => {
            paint_avatar(
                canvas,
                theme,
                (initials.as_deref(), *color),
                picture,
                presence,
                (square, 12),
            );
        }
    }
    left + 72
}

/// An Office-style type picture in the 32-DIP `inner` square of a file
/// tile, drawn (no icon artwork is copied): a page with two lines, and a
/// square in the type colour carrying the app letter (W, X, P) or "PDF".
/// Used when Windows has no app registered for the type. Returns `false`
/// for other kinds, a highlighted row and high contrast (the glyph is drawn
/// instead).
#[cfg(any(feature = "files", feature = "people"))]
fn badge(
    canvas: &mut Canvas<'_>,
    kind: Kind,
    theme: Theme,
    [x, y, _, _]: Rect,
    highlighted: bool,
) -> bool {
    if highlighted || theme.high_contrast {
        return false;
    }
    let letter = match kind {
        Kind::Word => "W",
        Kind::Excel => "X",
        Kind::PowerPoint => "P",
        Kind::Pdf => "PDF",
        Kind::Other => return false,
    };
    let color = kind_color(
        kind,
        Theme {
            dark: false,
            ..theme
        },
    );
    let page = if theme.dark {
        rgb(0x3a, 0x3a, 0x3a)
    } else {
        rgb(0xff, 0xff, 0xff)
    };
    let edge = if theme.dark {
        rgb(0x6e, 0x6e, 0x6e)
    } else {
        rgb(0xc8, 0xc8, 0xc8)
    };
    canvas.fill([x + 9, y + 2, x + 30, y + 30], 2.0, &page);
    canvas.stroke([x + 9, y + 2, x + 30, y + 30], 2.0, 1.0, &edge);
    for line in [11, 16, 21] {
        canvas.fill([x + 20, y + line, x + 27, y + line + 2], 1.0, &color);
    }
    let wide = letter.len() > 1;
    let badge = [x, y + 8, x + if wide { 25 } else { 18 }, y + 26];
    canvas.fill(badge, 2.0, &color);
    canvas.text(
        letter,
        badge,
        if wide {
            TextStyle::CaptionStrong
        } else {
            TextStyle::BodyStrong
        },
        Align::Center,
        &rgb(0xff, 0xff, 0xff),
    );
    true
}

#[cfg(not(any(feature = "files", feature = "people")))]
fn badge(_: &mut Canvas<'_>, _: Kind, _: Theme, _: Rect, _: bool) -> bool {
    false
}

/// An avatar of any size: the photo clipped to a circle, else initials (or
/// a person glyph) on the avatar colour, with the presence badge (`badge`
/// DIPs; People only) on its lower right.
pub(in super::super) fn paint_avatar(
    canvas: &mut Canvas<'_>,
    theme: Theme,
    (initials, color): (Option<&str>, u8),
    picture: Option<&Image>,
    #[cfg_attr(
        not(feature = "people"),
        expect(unused_variables, reason = "People's badges")
    )]
    presence: Option<Presence>,
    (square, badge): (Rect, i32),
) {
    let radius = f32::from(u8::try_from((square[2] - square[0]) / 2).unwrap_or(24));
    let (fill, ink) = avatar_colors(color, theme);
    canvas.fill(square, radius, &fill);
    if let Some(photo) = picture {
        canvas.image(photo, square, true);
    } else {
        let style = if square[2] - square[0] > 56 {
            TextStyle::Title
        } else if square[2] - square[0] < 40 {
            TextStyle::CaptionStrong
        } else {
            TextStyle::BodyStrong
        };
        match initials {
            Some(initials) => canvas.text(initials, square, style, Align::Center, &ink),
            None => canvas.text(PERSON_GLYPH, square, TextStyle::Icon, Align::Center, &ink),
        }
    }
    if theme.high_contrast {
        canvas.stroke(square, radius, 1.0, &ink);
    }
    #[cfg(feature = "people")]
    if let Some(presence) = presence {
        paint_badge(canvas, theme, presence, square, badge);
    }
    #[cfg(not(feature = "people"))]
    let _ = badge;
}

/// The file tile's rest fill (`colorNeutralBackgroundAlpha`) and border
/// (`colorNeutralStrokeAlpha`); high contrast draws only a text-coloured
/// border.
fn tile_colors(theme: Theme) -> (Color, Color) {
    let rgba = |red: f32, green: f32, blue: f32, alpha: f32| Color {
        red,
        green,
        blue,
        alpha,
    };
    if theme.high_contrast {
        (rgba(0.0, 0.0, 0.0, 0.0), palette(theme).text)
    } else if theme.dark {
        let shade = 26.0 / 255.0;
        (rgba(shade, shade, shade, 0.5), rgba(1.0, 1.0, 1.0, 0.10))
    } else {
        (rgba(1.0, 1.0, 1.0, 0.5), rgba(0.0, 0.0, 0.0, 0.05))
    }
}
