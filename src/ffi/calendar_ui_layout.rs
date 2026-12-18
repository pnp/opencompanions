use super::{
    AGENDA_NAME, ALL_DAY_ID, ARROW, Action, ActionKind, CLEAR_SEARCH_ID, CLOSE_ID, CONTENT,
    CalendarUi, Child, DATE_ID, DATE_TOP, Error, Font, GRID_ID, GRID_PAD, GUTTER, HOUR, HOURS_ID,
    HWND, HourList, Layout, MARGIN, MENU_ID, MONTH_ROW, ROWS_ID, Rect, SEARCH_ID, SEARCH_LABEL_ID,
    SEARCH_TOP, SEE_ALL_ID, STATUS_FROM_BOTTOM, STATUS_ID, Scroll, String, TODAY_ID, TodayControl,
    VIEW_ID, Vec, View, WEEK_TOP, chrome, column, container_proc, diagnostic, dips, open_cache,
    page_notice, place, ptr, rect, search, subclass, time, week_controls, week_start,
};
use windows_sys::Win32::UI::Controls::{EM_SETCUEBANNER, EM_SETLIMITTEXT};
use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_SETFONT, WS_EX_CONTROLPARENT};

impl CalendarUi {
    #[inline(never)]
    #[expect(
        clippy::too_many_lines,
        reason = "One constructor creates the controls in tab order"
    )]
    pub(in super::super) fn new(
        parent: HWND,
        width: u32,
        height: u32,
        dpi: u32,
    ) -> Result<Self, Error> {
        let clock = time::clock().map_err(|_| Error::Clock)?;
        let (live, directory, calendar, status, claims) = open_cache()?;
        let monogram =
            claims.and_then(|claims| chrome::Monogram::new(&search::Locale::default(), &claims));
        let status = page_notice(&status, calendar.as_ref());
        let font = Font::new(dpi)?;
        let app_menu = super::super::settings::Menu::new(parent, MENU_ID)?;
        let summary = super::summary::Summary::new(parent)?;
        let search_label = Child::label(parent, "Search calendar", SEARCH_LABEL_ID, 0)?;
        let search = Child::search(parent, SEARCH_ID)?;
        // SAFETY: The font outlives the edit (it is the last field dropped),
        // and the remaining messages carry scalars or a static string.
        let cue = unsafe {
            SendMessageW(search.0, WM_SETFONT, font.0 as usize, 0);
            SendMessageW(search.0, EM_SETLIMITTEXT, 256, 0);
            SendMessageW(
                search.0,
                EM_SETCUEBANNER,
                1,
                windows_sys::w!("Search for a calendar event") as isize,
            )
        };
        if cue == 0 {
            diagnostic(c"OpenCompanion: search cue unavailable.".as_ptr().cast());
        }
        let clear = Child::button(parent, "Clear search", 0, CLEAR_SEARCH_ID)?;
        // Empty until the 50 ms progress delay passes (`release_progress`).
        let status_control = Child::label(parent, "", STATUS_ID, 0)?;
        if let Some(annotations) = chrome::Annotations::new() {
            annotations.polite(status_control.0);
        }
        let selected_date = clock.now.date;
        let date_label = time::date(selected_date).map_err(|_| Error::Clock)?;
        // Before the date strip, so tab order follows the visual order.
        let first_weekday = time::first_weekday();
        let date_button = Child::button(parent, "Choose a date", 0, DATE_ID)?;
        let today = Child::button(parent, "Go to today", 0, TODAY_ID)?;
        let view_button = Child::button(parent, "View: Day", 0, VIEW_ID)?;
        let (arrows, week) = week_controls(parent, selected_date)?;
        let all_day = Child::label(parent, "All day", ALL_DAY_ID, WS_EX_CONTROLPARENT)?;
        subclass(all_day.0, container_proc, 1, parent)?;
        let grid = Child::label(parent, "Schedule", GRID_ID, WS_EX_CONTROLPARENT)?;
        subclass(grid.0, container_proc, 1, parent)?;
        let hour_list = HourList::new(grid.0, HOURS_ID, "Hours").map_err(|_| Error::Window)?;
        let row_list = HourList::new(grid.0, ROWS_ID, AGENDA_NAME).map_err(|_| Error::Window)?;
        let see_all_button = Child::button(parent, "See all results", 0, SEE_ALL_ID)?;
        let action = |kind: ActionKind| -> Result<Action, Error> {
            Ok(Action {
                kind,
                window: Child::button(parent, kind.label(), 0, kind.id())?,
            })
        };
        let close = Child::button(parent, "Back", 0, CLOSE_ID)?;
        let buttons = [
            action(ActionKind::Join)?,
            action(ActionKind::Outlook)?,
            action(ActionKind::Copy)?,
        ];
        let mut result = Self {
            parent,
            retries: super::super::app::Retries::default(),
            cards: Vec::new(),
            search_label,
            app_menu,
            photo: None,
            participants: None,
            participant_generation: 0,
            participant_gate: super::worker::AccountGate::new(0),
            #[cfg(test)]
            participant_identity_for_test: None,
            monogram,
            app_icon: chrome::app_icon(dpi),
            photo_asked: false,
            photo_in_flight: false,
            search,
            clear,
            status_control,
            summary,
            week,
            anchor: week_start(selected_date, first_weekday).ok_or(Error::Clock)?,
            first_weekday,
            month: false,
            view: View::Day,
            date_button,
            view_button,
            arrows,
            rows: Vec::new(),
            content: CONTENT,
            see_all: false,
            see_all_button,
            all_day,
            grid,
            hour_list,
            row_list,
            row_name: AGENDA_NAME,
            today,
            close,
            buttons,
            attendees: super::people::AttendeeList::new(parent)?,
            hours: Vec::new(),
            calendar,
            other_calendar: None,
            other_first: None,
            other_failure: None,
            other_due: false,
            confirmed: false,
            failed: false,
            clock,
            selected_date,
            selected_event: None,
            chosen_card: None,
            expanded: false,
            hover: ptr::null_mut(),
            date_label,
            grid_message: String::new(),
            directory,
            status,
            loading: true,
            progress_due: false,
            notice: None,
            live,
            results: None,
            listed: Vec::new(),
            local: 0,
            server_rows: Vec::new(),
            search_status: String::new(),
            diagnostic: String::new(),
            filter: Vec::new(),
            dpi,
            width,
            height,
            scroll: 0,
            details: None,
            glide: Scroll::new(),
            font,
            #[cfg(test)]
            test_time: None,
        };
        result.hold_progress();
        result.scroll = result.open_scroll();
        result.update_week()?;
        result.populate()?;
        result.layout(width, height, dpi)?;
        Ok(result)
    }

    pub(super) fn layout_dips(&self) -> Result<Layout, Error> {
        let width = dips(self.width, self.dpi)?;
        let height = dips(self.height, self.dpi)?;
        let lane = self.view == View::Day
            && !self.showing_results()
            && self.cards.iter().any(|card| card.placement.all_day);
        // No bottom details panel (docs/visual-spec.md section 5): the panel
        // reaches the window's bottom margin; actions are inline on the
        // block, in its menu or in the expanded card.
        let panel_top = if self.showing_results() {
            // Below the "Quick results" heading; the strip is hidden.
            DATE_TOP + 32
        } else if self.month {
            WEEK_TOP + 20 + 6 * MONTH_ROW + 4
        } else {
            WEEK_TOP + 64
        };
        // The panel ends 8 above the status line at the bottom.
        let panel_bottom = (height - STATUS_FROM_BOTTOM - 8).max(panel_top + 120);
        let grid_top = panel_top + if lane { 40 } else { 0 };
        Ok(Layout {
            width: width.max(MARGIN * 2 + GUTTER + 160),
            height,
            lane,
            panel_top,
            panel_bottom,
            grid_top,
            grid_bottom: (panel_bottom - 4).max(grid_top + HOUR / 2),
        })
    }

    #[inline(never)]
    pub(in super::super) fn layout(
        &mut self,
        width: u32,
        height: u32,
        dpi: u32,
    ) -> Result<(), Error> {
        if dpi != self.dpi {
            let font = Font::new(dpi)?;
            // SAFETY: The edit is live; the new font is retained by this UI
            // before the previous one is released by the assignment below.
            unsafe { SendMessageW(self.search.0, WM_SETFONT, font.0 as usize, 0) };
            self.font = font;
        }
        dips(width, dpi)?;
        self.width = width;
        self.height = height;
        self.dpi = dpi;
        self.position_controls()
    }

    /// The date heading, "Today" (another day only) and the view button.
    pub(super) fn header_rects(layout: Layout) -> [Rect; 3] {
        let right = layout.inner_right();
        let view = rect(right - 116, DATE_TOP, right, DATE_TOP + 32);
        let today = rect(right - 116 - 72, DATE_TOP + 4, right - 124, DATE_TOP + 28);
        let heading = rect(MARGIN - 4, DATE_TOP, right - 196, DATE_TOP + 32);
        [heading, today, view]
    }

    /// One date button's circle: the strip's row, or the month grid's.
    pub(super) fn day_rect(layout: Layout, index: usize) -> Result<Rect, Error> {
        let (left, right) = Self::strip(layout);
        let (first, last) = column(right - left, index % 7, 7)?;
        let row = i32::try_from(index / 7).map_err(|_| Error::Window)?;
        let center = left + (first + last) / 2;
        let top = WEEK_TOP + 20 + row * MONTH_ROW;
        Ok(rect(center - 16, top, center + 16, top + 32))
    }

    /// Places the header controls and the date buttons.
    fn place_header(&self, layout: Layout) -> Result<(), Error> {
        let dpi = self.dpi;
        let results = self.showing_results();
        let (_, count) = self.first_shown().ok_or(Error::Clock)?;
        for (index, day) in self.week.iter().enumerate() {
            let [left, top, right, bottom] = Self::day_rect(layout, index)?;
            place(
                day.window.0,
                dpi,
                left,
                top,
                right,
                bottom,
                !results && index < count,
            )?;
        }
        for (arrow, bounds) in self.arrows.iter().zip(self.arrow_rects(layout)) {
            let [left, top, right, bottom] = bounds;
            place(arrow.0, dpi, left, top, right, bottom, !results)?;
        }
        let [heading, today, view] = Self::header_rects(layout);
        place(
            self.date_button.0,
            dpi,
            heading[0],
            heading[1],
            heading[2],
            heading[3],
            !results,
        )?;
        place(
            self.today.0,
            dpi,
            today[0],
            today[1],
            today[2],
            today[3],
            self.today_control() == Some(TodayControl::Button),
        )?;
        place(
            self.view_button.0,
            dpi,
            view[0],
            view[1],
            view[2],
            view[3],
            !results,
        )?;
        Ok(())
    }

    /// The date buttons' horizontal extent: inside the margins, between the
    /// arrows.
    fn strip(layout: Layout) -> (i32, i32) {
        (MARGIN + ARROW, layout.width - MARGIN - ARROW)
    }

    /// The arrows inside the margins, level with the week's numbers or the
    /// month grid's middle.
    pub(super) fn arrow_rects(&self, layout: Layout) -> [Rect; 2] {
        let middle = if self.month {
            WEEK_TOP + 20 + 3 * MONTH_ROW - 2
        } else {
            WEEK_TOP + 36
        };
        let (top, bottom) = (middle - 16, middle + 16);
        let right = layout.width - MARGIN;
        [
            rect(MARGIN, top, MARGIN + ARROW, bottom),
            rect(right - ARROW, top, right, bottom),
        ]
    }

    /// Places the header's menu, the search box with its clear button and
    /// the status line.
    fn place_top(&self, layout: Layout) -> Result<(), Error> {
        let dpi = self.dpi;
        let right = layout.width - MARGIN;
        let [left, top, menu_right, bottom] = Self::app_menu_rect(layout);
        place(self.app_menu.0, dpi, left, top, menu_right, bottom, true)?;
        place(
            self.search_label.0,
            dpi,
            MARGIN,
            SEARCH_TOP,
            MARGIN + 36,
            SEARCH_TOP + 32,
            true,
        )?;
        place(
            self.search.0,
            dpi,
            MARGIN + 40,
            SEARCH_TOP + 6,
            right - 40,
            SEARCH_TOP + 26,
            true,
        )?;
        let [left, top, clear_right, bottom] = Self::clear_rect(layout);
        place(
            self.clear.0,
            dpi,
            left,
            top,
            clear_right,
            bottom,
            !self.filter.is_empty(),
        )?;
        let [left, top, status_right, bottom] = layout.status();
        place(
            self.status_control.0,
            dpi,
            left,
            top,
            status_right,
            bottom,
            true,
        )?;
        self.summary.place(layout, dpi)?;
        Ok(())
    }

    pub(super) fn position_controls(&mut self) -> Result<(), Error> {
        self.summary.update(
            self.parent,
            self.calendar.as_ref(),
            self.now_utc(),
            self.actions_ready(),
        )?;
        self.prepare_participants();
        self.prepare_presence()?;
        self.relayout_rows();
        let layout = self.layout_dips()?;
        let list = self.list_mode();
        self.sync_details(layout);
        let content = if list { self.content } else { CONTENT };
        self.scroll = self.scroll.clamp(0, (content - layout.viewport()).max(0));
        let dpi = self.dpi;
        let inner_left = Layout::inner_left();
        let inner_right = layout.inner_right();
        self.place_top(layout)?;
        self.place_header(layout)?;
        place(
            self.all_day.0,
            dpi,
            inner_left,
            layout.panel_top,
            inner_right,
            layout.panel_top + 38,
            layout.lane,
        )?;
        // An open day card covers the grid; its blocks leave the tab order.
        // An expanded row stays in the list.
        place(
            self.grid.0,
            dpi,
            inner_left,
            layout.grid_top,
            inner_right,
            layout.grid_bottom,
            list || !self.expanded,
        )?;
        // Inset by the grid padding, so the list's origin equals the scroll.
        let hours = [
            0,
            GRID_PAD,
            inner_right - inner_left,
            layout.viewport() - GRID_PAD,
        ];
        self.hour_list
            .place(dpi, hours, HOUR, !list && !self.hours.is_empty())
            .map_err(|_| Error::Window)?;
        self.hour_list.set_origin(self.scroll);
        // The list modes' one item spans the rows, so the proxy's scroll
        // range is the rows' and its origin equals the scroll position.
        self.row_list
            .place_span(
                dpi,
                [0, 0, inner_right - inner_left, layout.viewport()],
                self.content.max(1),
                list,
            )
            .map_err(|_| Error::Window)?;
        self.row_list.set_origin(self.scroll);
        for (index, card) in self.cards.iter().enumerate() {
            let bounds = self.card_rect(layout, index);
            let origin = if card.placement.all_day && !list {
                layout.panel_top
            } else {
                layout.grid_top
            };
            // Every shown row stays in the tab order and the UIA tree; the
            // container clips it, and focus scrolls it into view (`reveal`).
            let visible = bounds.is_some();
            let [left, top, card_right, bottom] = bounds.unwrap_or_default();
            place(
                card.window.0,
                dpi,
                left - inner_left,
                top - origin,
                card_right - inner_left,
                bottom - origin,
                visible,
            )?;
        }
        let see_all = self.see_all_rect(layout);
        let [left, top, see_right, bottom] = see_all.unwrap_or_default();
        place(
            self.see_all_button.0,
            dpi,
            left,
            top,
            see_right,
            bottom,
            see_all.is_some(),
        )?;
        self.place_actions(layout)?;
        self.place_attendees(layout)
    }
}
