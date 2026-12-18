#[cfg(test)]
use super::Live;
use super::{
    ActionKind, Availability, CONTENT, Calendar, CalendarUi, Cause, EVENT_ID, Error, Event,
    GRID_PAD, GetCursorPos, GetFocus, GetWindowTextLengthW, HOUR, HWND, MOUSE_CLICK, Ordering,
    POINT, Rect, ScreenToClient, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN,
    VK_END, VK_HOME, VK_NEXT, VK_PRIOR, VK_UP, View, diagnostic, motion, ptr, same_event,
    same_identity, set_text, time,
};

impl CalendarUi {
    #[inline(never)]
    pub(in super::super) fn select_event(
        &mut self,
        id: usize,
        hwnd: HWND,
        reveal: bool,
    ) -> Result<(), Error> {
        self.notice = None;
        let index = id.checked_sub(EVENT_ID).ok_or(Error::Window)?;
        let Some(card) = self.cards.get(index).filter(|card| card.window.0 == hwnd) else {
            return Ok(());
        };
        let placement = card.placement;
        // A mouse click on a painted Join pill joins; on the "…", opens the
        // menu. Enter and Space never look at the pointer.
        if !reveal && MOUSE_CLICK.load(Ordering::Relaxed) {
            let layout = self.layout_dips()?;
            let pointer = self.pointer_dips();
            let over = |bounds: Option<Rect>| {
                bounds
                    .zip(pointer)
                    .is_some_and(|([left, top, right, bottom], (x, y))| {
                        (left..right).contains(&x) && (top..bottom).contains(&y)
                    })
            };
            let join = over(self.join_rect(layout, index));
            let more = over(self.more_rect(layout, index));
            if join || more {
                self.selected_event = Some(placement.event);
                self.chosen_card = Some(index);
                self.expanded = false;
                self.update_action_names()?;
                self.position_controls()?;
                self.invalidate()?;
                return if join {
                    self.activate(ActionKind::Join.id())
                } else {
                    self.menu(false)
                };
            }
        }
        // A click, Enter or Space activates the block: its expanded card
        // (activating an expanded row again closes it). Focus alone
        // (arrows, Tab) selects and closes another card.
        let same =
            self.selected_event == Some(placement.event) && self.selected_card() == Some(index);
        if !same {
            self.attendees.expanded = false;
        }
        let opened = !reveal && (!self.list_mode() || !self.expanded || !same);
        self.expanded = opened || (self.expanded && same && reveal);
        self.selected_event = Some(placement.event);
        self.chosen_card = Some(index);
        self.update_action_names()?;
        self.position_controls()?;
        if reveal {
            self.reveal(index)?;
        }
        if opened && self.showing_results() {
            self.enrich_result(placement.event)?;
        }
        if opened {
            // Focus moves into the card: its first action, else stays.
            if let Some(action) = self
                .buttons
                .iter()
                .find(|action| self.selected_link(action.kind).is_some())
            {
                // SAFETY: The action is a live control owned by this UI thread.
                unsafe { SetFocus(action.window.0) };
            }
        }
        self.invalidate()
    }

    /// Copies the found event's links, place, organizer and attendees into
    /// server result `index` (an index into `results`), then rebuilds the
    /// rows (names and blocked links change) and keeps focus in the
    /// expanded card.
    #[allow(clippy::assigning_clones, reason = "Size: see the assignments")]
    pub(super) fn merge_result(&mut self, index: usize, found: &Event) -> Result<(), Error> {
        let Some(event) = self
            .results
            .as_mut()
            .and_then(|results| results.events.get_mut(index))
        else {
            return Ok(());
        };
        // Plain assignments: `clone_from` would link a generic routine that
        // reuses buffers (about 250 bytes) for a rare, small copy.
        event.join = found.join.clone();
        event.outlook = found.outlook.clone();
        event.organizer = found.organizer.clone();
        event.organizer_address.clone_from(&found.organizer_address);
        event.attendees = found.attendees.clone();
        event.more_attendees = found.more_attendees;
        if event.location.is_none() {
            event.location = found.location.clone();
        }
        if event.availability == Availability::Unknown {
            event.availability = found.availability;
        }
        event.recurring |= found.recurring;
        self.rebuild_keeping(true)
    }

    /// Applies the events around server result `index` (in `results`), if
    /// its search is current; only the event with its identity is used.
    pub(super) fn apply_detail(
        &mut self,
        generation: u32,
        index: usize,
        result: Result<Calendar, Cause>,
    ) -> Result<(), Error> {
        let current = self
            .live
            .as_ref()
            .is_some_and(|live| live.generation == generation);
        let (Ok(calendar), true) = (result, current) else {
            return Ok(());
        };
        let found = self
            .results
            .as_ref()
            .and_then(|results| results.events.get(index))
            .and_then(|target| same_event(&calendar, target))
            .cloned();
        match found {
            Some(found) => self.merge_result(index, &found),
            None => Ok(()),
        }
    }

    /// Scrolls card `index` into view.
    pub(super) fn reveal(&mut self, index: usize) -> Result<(), Error> {
        let layout = self.layout_dips()?;
        let viewport = layout.viewport();
        let (top, bottom) = if self.list_mode() {
            let Some(row) = self.rows.iter().find(|row| row.card == Some(index)) else {
                return Ok(());
            };
            (row.top, row.top + row.height)
        } else {
            let Some(card) = self.cards.get(index) else {
                return Ok(());
            };
            let placement = card.placement;
            if placement.all_day {
                return Ok(());
            }
            (
                i32::from(placement.start) * HOUR / 60,
                GRID_PAD * 2 + i32::from(placement.end) * HOUR / 60,
            )
        };
        let before = self.scroll;
        if top < self.scroll {
            self.scroll = top;
        } else if bottom > self.scroll + viewport {
            self.scroll = (bottom - viewport).min(top);
        }
        if self.scroll != before {
            self.position_controls()?;
        }
        Ok(())
    }

    /// The pointer in the parent's DIPs.
    pub(super) fn pointer_dips(&self) -> Option<(i32, i32)> {
        let mut point = POINT { x: 0, y: 0 };
        // SAFETY: Both calls write into a local; the parent is live.
        let ok = unsafe {
            GetCursorPos(&raw mut point) != 0 && ScreenToClient(self.parent, &raw mut point) != 0
        };
        let scale =
            |value: i32| i32::try_from(i64::from(value) * 96 / i64::from(self.dpi.max(1))).ok();
        ok.then(|| Some((scale(point.x)?, scale(point.y)?)))
            .flatten()
    }

    /// The scroll position when a day opens: today shows the current time
    /// with about an hour of context above it; another day opens at 8 AM.
    pub(super) fn open_scroll(&self) -> i32 {
        // The agenda starts with the selected day's heading.
        if self.view == View::Agenda {
            return 0;
        }
        let now = self.clock.now;
        if self.selected_date == now.date {
            GRID_PAD + (i32::from(now.hour) * 60 + i32::from(now.minute)) * HOUR / 60 - HOUR
        } else {
            8 * HOUR
        }
    }

    #[cfg_attr(
        not(test),
        expect(clippy::unused_self, reason = "Tests read a fixed time")
    )]
    pub(super) fn read_clock(&self) -> Result<time::Clock, Error> {
        #[cfg_attr(not(test), expect(unused_mut, reason = "Only tests fix the time"))]
        let mut clock = time::clock().map_err(|_| Error::Clock)?;
        #[cfg(test)]
        if let Some((hour, minute)) = self.test_time {
            clock.now.hour = hour;
            clock.now.minute = minute;
            clock.now.second = 0;
        }
        Ok(clock)
    }

    /// The account `use_live` shows data for.
    #[cfg(test)]
    pub(in super::super) const TEST_ACCOUNT: &'static str = "test-account-a";

    /// Switches to live mode for an account without a token, so tests can
    /// deliver worker outcomes.
    #[cfg(test)]
    pub(in super::super) fn use_live(&mut self) -> Result<(), Error> {
        self.live = Some(Live::new(Some(Self::TEST_ACCOUNT.to_string())));
        self.update_week()
    }

    /// Fixes the local time of day for deterministic tests and reopens the
    /// day as a launch at that time would.
    #[cfg(test)]
    pub(in super::super) fn set_test_time(&mut self, hour: u8, minute: u8) -> Result<(), Error> {
        self.test_time = Some((hour, minute));
        self.clock = self.read_clock()?;
        self.scroll = self.open_scroll();
        self.selected_event = None;
        self.rebuild()
    }

    pub(in super::super) fn scroll_by(&mut self, delta: i32) -> Result<(), Error> {
        if let Some((_, scroll)) = &mut self.details {
            *scroll = scroll.saturating_add(delta);
        } else {
            self.scroll = self.scroll.saturating_add(delta);
        }
        self.position_controls()?;
        self.invalidate()
    }

    /// The largest scroll position of the shown grid or list.
    pub(in super::super) fn max_scroll(&self) -> i32 {
        if self.details.is_some() {
            return self
                .layout_dips()
                .map_or(0, |layout| self.details_limit(layout));
        }
        let content = if self.list_mode() {
            self.content
        } else {
            CONTENT
        };
        self.layout_dips()
            .map_or(0, |layout| (content - layout.viewport()).max(0))
    }

    /// A wheel turn of `delta` DIPs: glides there with animations, at once
    /// without. Every frame moves the hour list's and the rows' proxies with
    /// the grid, so the Scroll pattern always reports what is shown.
    pub(in super::super) fn wheel(&mut self, delta: i32) -> Result<(), Error> {
        let current = self.active_scroll();
        let shown = self.glide.by(
            current,
            delta,
            self.max_scroll(),
            motion::now(),
            motion::enabled(),
        );
        if shown != current {
            self.scroll_by(shown - current)?;
            let current = self.active_scroll();
            self.glide.settle(current);
        }
        Ok(())
    }

    /// Whether a wheel glide runs.
    pub(in super::super) const fn animating(&self) -> bool {
        self.glide.active()
    }

    /// Advances a wheel glide to `now`; whether it still runs. A scroll by
    /// other means meanwhile (keys, assistive technology, a new day) ends it.
    pub(in super::super) fn animate(&mut self, now: u64) -> Result<bool, Error> {
        let current = self.active_scroll();
        if let Some(next) = self.glide.step(current, now) {
            self.scroll_by(next - current)?;
            let current = self.active_scroll();
            self.glide.settle(current);
        }
        Ok(self.glide.active())
    }

    pub(in super::super) fn scroll_key(&mut self, key: usize) -> Result<(), Error> {
        let current = self.active_scroll();
        let page = (self.layout_dips()?.viewport() - HOUR / 2).max(HOUR / 2);
        let target = match u16::try_from(key).map_err(|_| Error::Window)? {
            VK_UP => current - HOUR / 2,
            VK_DOWN => current + HOUR / 2,
            VK_PRIOR => current - page,
            VK_NEXT => current + page,
            VK_HOME => 0,
            VK_END => self.max_scroll(),
            _ => return Err(Error::Window),
        };
        self.scroll_by(target - current)
    }

    /// Records the window under the mouse so the canvas can draw hover
    /// states. `leave` reports that the mouse left `hwnd`.
    pub(in super::super) fn hover(&mut self, hwnd: HWND, leave: bool) -> Result<(), Error> {
        let next = if !leave {
            hwnd
        } else if hwnd == self.hover {
            ptr::null_mut()
        } else {
            return Ok(());
        };
        if next == self.hover {
            return Ok(());
        }
        self.hover = next;
        if !leave {
            let mut track = TRACKMOUSEEVENT {
                cbSize: u32::try_from(size_of::<TRACKMOUSEEVENT>()).map_err(|_| Error::Window)?,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: The structure is initialized and sized; the HWND
            // received a mouse message on this thread.
            if unsafe { TrackMouseEvent(&raw mut track) } == 0 {
                diagnostic(
                    c"OpenCompanion: hover tracking unavailable."
                        .as_ptr()
                        .cast(),
                );
            }
        }
        self.invalidate()
    }

    /// Closes the expanded card ("Back", Escape, a click outside it) and
    /// returns focus to its block. Returns `false` when no card was open.
    pub(in super::super) fn close_card(&mut self) -> Result<bool, Error> {
        if !self.expanded {
            return Ok(false);
        }
        self.expanded = false;
        // The blocks show again before one of them can take focus.
        self.position_controls()?;
        if let Some(card) = self.selected_card().and_then(|index| self.cards.get(index)) {
            // SAFETY: The block is a live control owned by this UI thread.
            unsafe { SetFocus(card.window.0) };
        }
        self.invalidate()?;
        Ok(true)
    }

    /// A click on the window's own surface (not a control): outside an
    /// open card, it closes the card.
    pub(in super::super) fn click(&mut self) -> Result<(), Error> {
        let (Ok(layout), Some((x, y))) = (self.layout_dips(), self.pointer_dips()) else {
            return Ok(());
        };
        if let Some([left, top, right, bottom]) = self.expanded_rect(layout) {
            if !((left..right).contains(&x) && (top..bottom).contains(&y)) {
                self.close_card()?;
            }
        }
        Ok(())
    }

    /// Clears a non-empty search. Returns `false` when it was already empty,
    /// so the caller can close the window instead. Rebuilding replaces the
    /// event proxies, so a focused event regains focus afterwards.
    pub(in super::super) fn clear_search(&mut self) -> Result<bool, Error> {
        // Escape first closes an expanded card and returns to its block.
        if self.close_card()? {
            return Ok(true);
        }
        self.clear_text()
    }

    /// Empties the search box (its clear button); `false` if it was empty.
    pub(in super::super) fn clear_text(&mut self) -> Result<bool, Error> {
        // SAFETY: The search control is live and owned by this UI thread.
        if unsafe { GetWindowTextLengthW(self.search.0) } == 0 {
            return Ok(false);
        }
        // SAFETY: GetFocus reads this thread's focus window without side effects.
        let focus = unsafe { GetFocus() };
        let focused = self
            .cards
            .iter()
            .find(|card| card.window.0 == focus)
            .and_then(|card| self.events().get(card.placement.event))
            .cloned();
        set_text(self.search.0, "")?;
        self.search_changed()?;
        if let Some(event) = focused {
            // The same event, wherever clearing the search moved it.
            let found = self.cards.iter().position(|card| {
                self.events()
                    .get(card.placement.event)
                    .is_some_and(|shown| same_identity(shown, &event))
            });
            let target = found
                .and_then(|index| self.cards.get(index))
                .map_or(self.search.0, |card| card.window.0);
            if let Some(index) = found {
                self.selected_event = self.cards.get(index).map(|card| card.placement.event);
                self.chosen_card = Some(index);
                self.update_action_names()?;
                self.position_controls()?;
                self.reveal(index)?;
                self.invalidate()?;
            }
            // SAFETY: The target is a live control owned by this UI thread.
            unsafe { SetFocus(target) };
        }
        Ok(true)
    }
}
