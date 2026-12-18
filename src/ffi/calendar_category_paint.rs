//! Category colors for the Calendar's day and agenda event surfaces.

use companion::calendar::Event;
use companion::calendar_categories::{self, Category};
use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};

use super::super::{
    Align, CalendarUi, Canvas, Color, EVENT_COLORS, HWND, ICON_MORE, ICON_REPEAT, Layout, ListRow,
    Palette, TextStyle, Theme, inflate, motion, rect, rgb,
};
use super::{block_text, paint_join_pill};

pub(super) fn event_colors(
    event: &Event,
    index: usize,
    categories: &[Category],
    dark: bool,
) -> ([Color; 3], bool) {
    let colors = calendar_categories::event_preset_by(&event.categories, categories, same_name)
        .and_then(calendar_categories::colors);
    match colors {
        Some([light, dark_surface, light_accent, dark_accent]) => {
            let convert = |value: u32| {
                let [_, red, green, blue] = value.to_be_bytes();
                rgb(red, green, blue)
            };
            (
                [
                    convert(light),
                    convert(dark_surface),
                    convert(if dark { dark_accent } else { light_accent }),
                ],
                true,
            )
        }
        None => (EVENT_COLORS[index % EVENT_COLORS.len()], false),
    }
}

fn same_name(left: &str, right: &str) -> bool {
    if left.is_ascii() && right.is_ascii() {
        return left.eq_ignore_ascii_case(right);
    }
    let encode = |value: &str, buffer: &mut [u16; calendar_categories::MAX_CATEGORY_NAME_BYTES]| {
        let mut length = 0;
        for unit in value.encode_utf16() {
            *buffer.get_mut(length)? = unit;
            length += 1;
        }
        i32::try_from(length).ok()
    };
    let mut left_buffer = [0; calendar_categories::MAX_CATEGORY_NAME_BYTES];
    let mut right_buffer = [0; calendar_categories::MAX_CATEGORY_NAME_BYTES];
    let (Some(left_len), Some(right_len)) = (
        encode(left, &mut left_buffer),
        encode(right, &mut right_buffer),
    ) else {
        return false;
    };
    // SAFETY: Both slices remain live for the call and their lengths are exact.
    unsafe {
        CompareStringOrdinal(
            left_buffer.as_ptr(),
            left_len,
            right_buffer.as_ptr(),
            right_len,
            1,
        ) == CSTR_EQUAL
    }
}

fn event_wash(mut line: Color, categorized: bool, chosen: bool) -> Color {
    line.alpha = match (categorized, chosen) {
        (true, true) => 0.06,
        (true, false) => 0.04,
        (false, true) => 0.22,
        (false, false) => 0.14,
    };
    line
}

impl CalendarUi {
    fn category_colors(&self, event: &Event, index: usize, dark: bool) -> ([Color; 3], bool) {
        let categories = self
            .live
            .as_ref()
            .map_or(&[][..], |live| live.categories.as_slice());
        event_colors(event, index, categories, dark)
    }

    /// One event block of the day grid (docs/visual-spec.md, Calendar
    /// blocks): the event's colour with an accent bar, title, place and
    /// organizer, the "…", a Join pill while joinable, and the recurrence
    /// marker at the bottom end.
    pub(super) fn draw_event(
        &self,
        canvas: &mut Canvas<'_>,
        index: usize,
        (colors, theme): (&Palette, Theme),
        layout: Layout,
        focus: HWND,
    ) {
        let (Some(card), Some(bounds)) = (self.cards.get(index), self.card_rect(layout, index))
        else {
            return;
        };
        let Some(event) = self.events().get(card.placement.event) else {
            return;
        };
        let chosen = self.selected_event == Some(card.placement.event);
        let hovered = self.hover == card.window.0;
        let ([light, dark, line], categorized) =
            self.category_colors(event, card.placement.event, theme.dark);
        // Past events are drawn softer; the spec's palette steps are
        // approximated by alpha (no single factor is specified).
        let past = self.now_utc().is_some_and(|now| event.utc_end <= now);
        let soften = |mut color: Color| {
            if past {
                color.alpha *= 0.55;
            }
            color
        };
        let (light, dark, line) = (&soften(light), &soften(dark), &soften(line));
        let [left, top, right, bottom] = bounds;
        let (text, secondary) = if theme.high_contrast {
            canvas.fill(
                bounds,
                4.0,
                if chosen { &colors.fill } else { &colors.card },
            );
            canvas.stroke(
                bounds,
                4.0,
                if hovered { 2.0 } else { 1.0 },
                if hovered {
                    &colors.border_hover
                } else {
                    &colors.text
                },
            );
            let text = if chosen {
                &colors.on_fill
            } else {
                &colors.text
            };
            (text, text)
        } else {
            if event.availability == companion::calendar::Availability::Tentative {
                // Tentative: the accent bar is hatched (6-DIP tile).
                let mut y = top;
                while y < bottom {
                    canvas.fill([left, y, left + 4, (y + 3).min(bottom)], 0.0, line);
                    y += 6;
                }
            } else {
                canvas.fill(bounds, 4.0, line);
            }
            let surface = [left + 4, top, right, bottom];
            canvas.fill(surface, 4.0, if theme.dark { dark } else { light });
            if hovered || chosen {
                // A translucent wash of the event's accent marks hover and
                // the selected block.
                let wash = event_wash(*line, categorized, chosen);
                canvas.fill(surface, 4.0, &wash);
            }
            (
                if event.cancelled || past {
                    &colors.text3
                } else {
                    &colors.text
                },
                if past { &colors.text3 } else { &colors.text2 },
            )
        };
        let more = self.more_rect(layout, index);
        let join = self.join_rect(layout, index);
        let text_right = join
            .or(more)
            .map_or(right - 4, |[pill_left, _, _, _]| pill_left - 4);
        block_text(
            canvas,
            event,
            card,
            [left, top, text_right, bottom],
            (text, secondary),
        );
        if let Some(more) = more {
            canvas.text(ICON_MORE, more, TextStyle::Icon, Align::Center, secondary);
        }
        if let Some(pill) = join {
            let hovered = chosen && self.hover == self.buttons[0].window.0;
            paint_join_pill(canvas, (colors, theme), pill, hovered);
        }
        if event.recurring && bottom - top >= 44 && right - left >= 64 {
            canvas.text(
                ICON_REPEAT,
                [right - 22, bottom - 20, right - 6, bottom - 4],
                TextStyle::Glyph,
                Align::Center,
                secondary,
            );
        }
        if focus == card.window.0 {
            canvas.stroke(inflate(bounds, 2), 6.0, 2.0, &colors.text);
        }
    }

    /// An agenda row: start time, the event's colour bar, title and place,
    /// the "…" and a Join pill while joinable.
    pub(super) fn paint_agenda_row(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        layout: Layout,
        (index, row): (usize, &ListRow),
    ) {
        let (Some(card), Some(bounds)) = (self.cards.get(index), self.card_rect(layout, index))
        else {
            return;
        };
        let Some(event) = self.events().get(card.placement.event) else {
            return;
        };
        let [left, top, right, bottom] = bounds;
        let chosen = self.selected_event == Some(card.placement.event);
        if chosen || self.hover == card.window.0 {
            canvas.fill(
                inflate(bounds, -2),
                6.0,
                motion::subtle_fill(colors, card.window.0),
            );
        }
        let past = self.now_utc().is_some_and(|now| event.utc_end <= now);
        let (text, secondary) = if past {
            (&colors.text3, &colors.text3)
        } else {
            (&colors.text, &colors.text2)
        };
        canvas.text(
            &row.label,
            rect(left + 12, top, left + 76, bottom),
            TextStyle::Caption,
            Align::Leading,
            secondary,
        );
        let ([_, _, line], _) = self.category_colors(event, card.placement.event, theme.dark);
        let line = if theme.high_contrast {
            colors.text
        } else {
            line
        };
        canvas.fill(rect(left + 80, top + 8, left + 84, bottom - 8), 2.0, &line);
        let more = self.more_rect(layout, index);
        let join = self.join_rect(layout, index);
        let text_right = join
            .or(more)
            .map_or(right - 8, |[pill_left, _, _, _]| pill_left - 6);
        canvas.text(
            &event.subject,
            rect(left + 92, top + 7, text_right, top + 27),
            TextStyle::BodyStrong,
            Align::Leading,
            if event.cancelled { secondary } else { text },
        );
        canvas.text(
            &card.detail,
            rect(left + 92, top + 27, text_right, top + 45),
            TextStyle::Caption,
            Align::Leading,
            secondary,
        );
        if let Some(more) = more {
            canvas.text(ICON_MORE, more, TextStyle::Icon, Align::Center, secondary);
        }
        if let Some(pill) = join {
            let hovered = chosen && self.hover == self.buttons[0].window.0;
            paint_join_pill(canvas, (colors, theme), pill, hovered);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{event_colors, event_wash};
    use companion::calendar::{self, Source};
    use companion::calendar_categories::Category;

    #[test]
    fn windows_name_comparison_ignores_case_without_conflating_names() {
        assert!(super::same_name("Blå", "BLÅ"));
        assert!(!super::same_name("Blue", "Green"));
    }

    #[test]
    fn category_color_and_fallback_are_consistent_across_themes() {
        let body = br#"{"value":[{"start":{"dateTime":"2028-02-28T09:00:00","timeZone":"UTC"},"end":{"dateTime":"2028-02-28T10:00:00","timeZone":"UTC"},"isAllDay":false,"subject":"Synthetic","categories":["Bl\u00e5"]}]}"#;
        let calendar = calendar::parse(body, &calendar::from_utc(Some), Source::Graph).unwrap();
        let event = &calendar.events[0];
        let mapping = [Category {
            name: "BLÅ".into(),
            preset: Some(0),
        }];
        let (light, known) = event_colors(event, 0, &mapping, false);
        let (dark, dark_known) = event_colors(event, 0, &mapping, true);
        assert!(known && dark_known);
        assert_eq!(light[0], dark[0]);
        assert_eq!(light[1], dark[1]);
        assert_ne!(light[2], dark[2]);
        assert!(!event_colors(event, 0, &[], false).1);
        assert!((event_wash(light[2], true, true).alpha - 0.06).abs() < f32::EPSILON);
        assert!((event_wash(light[2], false, true).alpha - 0.22).abs() < f32::EPSILON);
    }
}
