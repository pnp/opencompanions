use super::{
    CARD_HEADER, CalendarUi, Card, Event, FOOTER, Layout, MARGIN, Palette, Rect, Theme,
    paint::paint_scrollbar,
};
use crate::com::Canvas;

impl CalendarUi {
    /// The expanded row's extra height: the card below the row's header.
    pub(super) fn expanded_height(&self, event: &Event, card: &Card) -> i32 {
        let mut height = CARD_HEADER + FOOTER + 16;
        if !card.blocked.is_empty() {
            height += 24;
        }
        if event.organizer.is_some() {
            height += 40;
        }
        if !event.attendees.is_empty() {
            let shown = self.attendees.shown(event);
            height += 28 + i32::try_from(shown).unwrap_or(6) * 40;
        }
        height += super::people::AttendeeList::footer_height(event);
        height + 8
    }

    pub(super) fn active_scroll(&self) -> i32 {
        self.details.map_or(self.scroll, |(_, scroll)| scroll)
    }

    pub(super) fn details_limit(&self, layout: Layout) -> i32 {
        self.selected().zip(self.expanded_rect(layout)).map_or(
            0,
            |((card, event), [_, top, _, bottom])| {
                (self.expanded_height(event, card) - (bottom - top)).max(0)
            },
        )
    }

    pub(super) fn sync_details(&mut self, layout: Layout) {
        let event = self
            .selected_event
            .filter(|_| self.expanded && !self.list_mode());
        if self.details.map(|(event, _)| event) != event {
            self.glide.stop();
            self.details = event.map(|event| (event, 0));
        }
        let limit = self.details_limit(layout);
        if let Some((_, scroll)) = &mut self.details {
            *scroll = (*scroll).clamp(0, limit);
        }
    }

    pub(super) fn paint_scrolled_people(
        &self,
        canvas: &mut Canvas<'_>,
        colors: (&Palette, Theme),
        event: &Event,
        [left, top, right, bottom]: Rect,
    ) {
        let Ok(mut layout) = self.layout_dips() else {
            return;
        };
        let limit = self.details.map_or(0, |_| self.details_limit(layout));
        let scroll = self.details.map_or(0, |(_, scroll)| scroll);
        let bottom = self
            .attendee_footer(layout)
            .map_or(bottom, |bounds| bounds[1]);
        canvas.clip([left, top, right, bottom]);
        self.paint_people(
            canvas,
            colors,
            event,
            [left, top - scroll, right, bottom + limit - scroll],
        );
        layout.width = right + MARGIN;
        layout.grid_top = top;
        layout.grid_bottom = bottom;
        paint_scrollbar(canvas, colors.0, layout, scroll, bottom - top + limit);
        canvas.unclip();
        self.paint_attendee_footer(canvas, colors);
    }
}
