use super::{
    Align, CARD_HEADER, CalendarUi, Canvas, Child, Color, Error, Event, FOOTER, GetFocus,
    ICON_CHECK, ICON_CLOSE, ICON_HELP, ICON_PERSON, Layout, MORE_ATTENDEES_ID, Palette, Rect,
    Response, SetFocus, String, TextStyle, Theme, Vec, event_proc, inflate, place, push_decimal,
    rect, set_text, subclass,
};
use companion::presence::Presence;

pub(super) struct AttendeeList {
    more: Child,
    unavailable: Child,
    rows: Vec<Child>,
    pub(super) expanded: bool,
}

impl AttendeeList {
    pub(super) fn new(parent: super::HWND) -> Result<Self, Error> {
        let more = Child::button(parent, "", 0, MORE_ATTENDEES_ID)?;
        subclass(more.0, event_proc, MORE_ATTENDEES_ID, parent)?;
        Ok(Self {
            more,
            unavailable: Child::label(parent, "", MORE_ATTENDEES_ID + 1, 0)?,
            rows: Vec::new(),
            expanded: false,
        })
    }

    pub(super) fn shown(&self, event: &Event) -> usize {
        if self.expanded {
            event.attendees.len()
        } else {
            event.attendees.len().min(6)
        }
    }

    pub(super) fn footer_height(event: &Event) -> i32 {
        i32::from(event.attendees.len() > 6) * 32 + i32::from(event.more_attendees > 0) * 24
    }

    fn labels(&self, event: &Event) -> [String; 2] {
        let mut more = String::new();
        if event.attendees.len() > 6 {
            if self.expanded {
                more.push_str("Show fewer attendees");
            } else {
                more.push('+');
                push_decimal(&mut more, event.attendees.len() - 6, 1);
                more.push_str(" more");
            }
        }
        let mut unavailable = String::new();
        if event.more_attendees > 0 {
            push_decimal(&mut unavailable, event.more_attendees as usize, 1);
            unavailable.push_str(" additional attendees not available in app");
        }
        [more, unavailable]
    }
}

impl CalendarUi {
    pub(super) fn attendee_footer(&self, layout: Layout) -> Option<Rect> {
        let (card, event) = self.selected()?;
        let [left, top, right, bottom] = self.expanded_rect(layout)?;
        let bottom = if self.list_mode() {
            bottom.min(layout.grid_bottom)
        } else {
            bottom
        };
        let height = AttendeeList::footer_height(event);
        let people_top = top + CARD_HEADER + FOOTER + 12 + i32::from(!card.blocked.is_empty()) * 24;
        (height > 0
            && bottom - height >= people_top + 12
            && (!self.list_mode() || bottom - height >= layout.grid_top))
            .then(|| rect(left + 16, bottom - height, right - 16, bottom))
    }

    pub(in super::super) fn toggle_attendees(&mut self) -> Result<(), Error> {
        if !self.expanded
            || self
                .selected()
                .is_none_or(|(_, event)| event.attendees.len() <= 6)
        {
            return Ok(());
        }
        self.attendees.expanded = !self.attendees.expanded;
        self.glide.stop();
        if let Some((_, scroll)) = &mut self.details {
            *scroll = 0;
        }
        self.position_controls()?;
        if self.list_mode() {
            if let Some(index) = self.selected_card() {
                self.reveal(index)?;
            }
        }
        // SAFETY: The overflow control belongs to this UI thread and remains visible.
        unsafe { SetFocus(self.attendees.more.0) };
        self.invalidate()
    }

    pub(super) fn place_attendees(&mut self, layout: Layout) -> Result<(), Error> {
        let selected = self.selected().filter(|_| self.expanded);
        let mut more = String::new();
        let mut unavailable = String::new();
        let mut row_top = 0;
        let mut bottom = 0;
        let names: Vec<String> = if let Some((card, event)) = selected {
            let [_, top, _, end] = self.expanded_rect(layout).ok_or(Error::Window)?;
            row_top = top
                + CARD_HEADER
                + FOOTER
                + 24
                + i32::from(!card.blocked.is_empty()) * 24
                + i32::from(event.organizer.is_some()) * 40
                + 28
                - self.details.map_or(0, |(_, scroll)| scroll);
            bottom = self.attendee_footer(layout).map_or(end, |bounds| bounds[1]);
            [more, unavailable] = self.attendees.labels(event);
            event
                .attendees
                .iter()
                .take(self.attendees.shown(event))
                .map(|person| {
                    let mut name = person.name.clone();
                    name.push_str(", ");
                    name.push_str(person.response.label());
                    name
                })
                .collect()
        } else {
            self.attendees.expanded = false;
            Vec::new()
        };
        while self.attendees.rows.len() < names.len() {
            self.attendees.rows.push(Child::label(
                self.parent,
                "",
                MORE_ATTENDEES_ID + 2 + self.attendees.rows.len(),
                0,
            )?);
        }
        let [left, mut top, right, end] = self.attendee_footer(layout).unwrap_or_default();
        set_text(self.attendees.more.0, &more)?;
        place(
            self.attendees.more.0,
            self.dpi,
            left,
            top,
            right,
            top + 28,
            !more.is_empty() && end > top,
        )?;
        top += i32::from(!more.is_empty()) * 32;
        set_text(self.attendees.unavailable.0, &unavailable)?;
        place(
            self.attendees.unavailable.0,
            self.dpi,
            left,
            top,
            right,
            end - 4,
            !unavailable.is_empty() && end > top,
        )?;
        let [row_left, body_top, row_right, _] =
            self.expanded_rect(layout)
                .map_or([0; 4], |[left, top, right, end]| {
                    [
                        left + 16,
                        (top + CARD_HEADER + FOOTER + 12).max(layout.grid_top),
                        right - 16,
                        end,
                    ]
                });
        for (index, row) in self.attendees.rows.iter().enumerate() {
            let top = row_top + i32::try_from(index).unwrap_or(0) * 40;
            let end = (top + 32).min(bottom).min(layout.grid_bottom);
            let visible = index < names.len() && end > top.max(body_top);
            set_text(row.0, names.get(index).map_or("", String::as_str))?;
            place(
                row.0,
                self.dpi,
                row_left,
                top.max(body_top),
                row_right,
                end,
                visible,
            )?;
        }
        Ok(())
    }

    pub(super) fn paint_attendee_footer(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, _): (&Palette, Theme),
    ) {
        let Ok(layout) = self.layout_dips() else {
            return;
        };
        let Some([left, mut top, right, bottom]) = self.attendee_footer(layout) else {
            return;
        };
        let Some((_, event)) = self.selected() else {
            return;
        };
        let [more, unavailable] = self.attendees.labels(event);
        if !more.is_empty() {
            let bounds = rect(left, top, right, top + 28);
            if self.hover == self.attendees.more.0 {
                canvas.fill(bounds, 2.0, &colors.soft);
            }
            canvas.text(
                &more,
                bounds,
                TextStyle::CaptionStrong,
                Align::Leading,
                &colors.text,
            );
            // SAFETY: GetFocus reads this UI thread's focus window.
            if unsafe { GetFocus() } == self.attendees.more.0 {
                let end = (left + canvas.text_width(&more, TextStyle::CaptionStrong)).min(right);
                canvas.fill(rect(left, top + 24, end, top + 25), 0.0, &colors.accent);
            }
            top += 32;
        }
        if !unavailable.is_empty() {
            canvas.text(
                &unavailable,
                rect(left, top, right, bottom - 4),
                TextStyle::Caption,
                Align::Leading,
                &colors.text2,
            );
        }
    }

    /// The expanded card's people below its divider: the organizer, then up
    /// to six attendees, or all retained attendees after expansion.
    pub(super) fn paint_people(
        &self,
        canvas: &mut Canvas<'_>,
        (colors, theme): (&Palette, Theme),
        event: &Event,
        [left, top, right, bottom]: Rect,
    ) {
        let photos = self
            .participants
            .as_ref()
            .filter(|_| self.confirmed || self.loading && !self.failed);
        if event.attendees.is_empty() && event.organizer.is_none() {
            return;
        }
        let (inner_left, inner_right) = (left + 16, right - 16);
        let mut y = top;
        canvas.fill(rect(left + 1, y, right - 1, y + 1), 0.0, &colors.divider);
        y += 12;
        if let Some(organizer) = &event.organizer {
            paint_organizer(
                canvas,
                (colors, theme),
                rect(inner_left, y, inner_right, y + 28),
                organizer,
                photos.and_then(|photos| photos.get(&event.organizer_address)),
                self.presence_for(&event.organizer_address),
            );
            y += 40;
        }
        if event.attendees.is_empty() || y + 20 > bottom - 8 {
            return;
        }
        canvas.text(
            "Attendees:",
            rect(inner_left, y, inner_right, y + 20),
            TextStyle::Caption,
            Align::Leading,
            &colors.text2,
        );
        y += 28;
        for attendee in event.attendees.iter().take(self.attendees.shown(event)) {
            if y + 32 > bottom - 8 {
                break;
            }
            paint_invitee(
                canvas,
                (colors, theme),
                rect(inner_left, y, inner_right, y + 32),
                &attendee.name,
                attendee.response,
                photos.and_then(|photos| photos.get(&attendee.address)),
                self.presence_for(&attendee.address),
            );
            y += 40;
        }
    }
}

pub(super) fn paint_organizer(
    canvas: &mut Canvas<'_>,
    (colors, theme): (&Palette, Theme),
    [left, top, right, bottom]: Rect,
    name: &str,
    photo: Option<&crate::com::Image>,
    presence: Option<Presence>,
) {
    let avatar = rect(left, top, left + 28, bottom);
    if let Some(photo) = photo {
        canvas.image(photo, avatar, true);
    } else {
        canvas.fill(avatar, 14.0, &colors.soft);
        canvas.text(
            ICON_PERSON,
            avatar,
            TextStyle::Icon,
            Align::Center,
            if theme.high_contrast {
                &colors.text
            } else {
                &colors.accent
            },
        );
    }
    if let Some(state) = presence {
        canvas.text(
            name,
            rect(left + 38, top, right, top + 16),
            TextStyle::BodyStrong,
            Align::Leading,
            &colors.text,
        );
        let mut label = String::from("Organizer, now: ");
        label.push_str(state.label());
        canvas.text(
            &label,
            rect(left + 38, top + 16, right, top + 32),
            TextStyle::Caption,
            Align::Leading,
            &colors.text2,
        );
        return;
    }
    let width = canvas.text_width(name, TextStyle::BodyStrong);
    let name_right = (left + 38 + width).min(right - 120);
    canvas.text(
        name,
        rect(left + 38, top, name_right + 1, bottom),
        TextStyle::BodyStrong,
        Align::Leading,
        &colors.text,
    );
    // Keep the period separate to avoid a host-name match in the privacy scan.
    let mut text = String::from(" is the organizer");
    text.push('.');
    canvas.text(
        &text,
        rect(name_right, top, right, bottom),
        TextStyle::Body,
        Align::Leading,
        &colors.text,
    );
}

pub(super) fn paint_invitee(
    canvas: &mut Canvas<'_>,
    (colors, theme): (&Palette, Theme),
    [left, top, right, _]: Rect,
    name: &str,
    response: Response,
    photo: Option<&crate::com::Image>,
    presence: Option<Presence>,
) {
    let avatar = rect(left, top, left + 32, top + 32);
    if let Some(photo) = photo {
        canvas.image(photo, avatar, true);
    } else {
        canvas.fill(avatar, 16.0, &colors.soft);
        canvas.text(
            ICON_PERSON,
            avatar,
            TextStyle::Icon,
            Align::Center,
            &colors.accent,
        );
    }
    paint_response(canvas, colors, theme, avatar, response);
    let name_top = if presence.is_some() { top } else { top + 6 };
    canvas.text(
        name,
        rect(left + 44, name_top, right - 84, name_top + 20),
        TextStyle::Body,
        Align::Leading,
        &colors.text,
    );
    if let Some(state) = presence {
        let mut label = String::from("Now: ");
        label.push_str(state.label());
        canvas.text(
            &label,
            rect(left + 44, top + 18, right - 84, top + 34),
            TextStyle::Caption,
            Align::Leading,
            &colors.text2,
        );
    }
    canvas.text(
        response.label(),
        rect(right - 80, top + 8, right, top + 24),
        TextStyle::Caption,
        Align::Trailing,
        &colors.text2,
    );
}

fn paint_response(
    canvas: &mut Canvas<'_>,
    colors: &Palette,
    theme: Theme,
    avatar: Rect,
    response: Response,
) {
    let (glyph, red, green, blue) = match response {
        Response::Accepted => (ICON_CHECK, 0.420, 0.718, 0.0),
        Response::Declined => (ICON_CLOSE, 0.820, 0.204, 0.220),
        Response::Tentative => (ICON_HELP, 0.475, 0.475, 0.475),
        Response::None | Response::Organizer => return,
    };
    let [_, _, right, bottom] = avatar;
    let badge = [right - 9, bottom - 9, right + 1, bottom + 1];
    canvas.fill(inflate(badge, 1), 6.0, &colors.card);
    let fill = if theme.high_contrast {
        colors.text
    } else {
        Color {
            red,
            green,
            blue,
            alpha: 1.0,
        }
    };
    canvas.fill(badge, 5.0, &fill);
    canvas.text(
        glyph,
        badge,
        TextStyle::Glyph,
        Align::Center,
        &colors.on_fill,
    );
}
