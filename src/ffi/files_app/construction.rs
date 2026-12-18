use super::{
    ACTION_ID, APP_MENU_ID, Activity, BACK_ID, CHIP_ID, CLEAR_SEARCH_ID, Child, DETAIL_ACTIONS,
    DETAILS_TEXT_ID, EM_SETCUEBANNER, EM_SETLIMITTEXT, Error, FEED_ID, FEED_TOP, File,
    FileIconResult, FilesUi, Font, HWND, KillTimer, ListUi, MARGIN, PICKER_ID, PROGRESS_DELAY_MS,
    PROGRESS_TIMER, Query, RECT, ROW, Rect, SEARCH_ID, SEARCH_LABEL_ID, SEARCH_TOP, SLOT_COUNT,
    STATUS_ID, SendMessageW, SetTimer, ShellIconResult, State, Style, Suggested, TAB_ORDER,
    TITLE_ID, Vec, Verb, WM_SETFONT, chrome, feed_row, file_icons, motion, open_in_desktop,
    open_store, passes, ptr, redraw_all, search, search_proc, subclass, when, worker,
};
#[cfg(any(test, debug_assertions))]
use super::{SUGGESTED, sample_match, sample_people};

impl FilesUi {
    #[cfg(test)]
    pub(in super::super) fn retry_for_test(&mut self, slot: usize) {
        self.retries.make_due(slot);
    }

    #[cfg(test)]
    pub(in super::super) fn pending_retry_for_test(&self, slot: usize) -> bool {
        self.retries.pending(slot)
    }

    pub(super) fn dips(&self) -> Result<(i32, i32), Error> {
        let dip = |value: i32| {
            i32::try_from(i64::from(value) * 96 / i64::from(self.dpi.max(1)))
                .map_err(|_| Error::Window)
        };
        Ok((dip(self.width)?, dip(self.height)?))
    }

    /// The status line's top, above the bottom margin.
    pub(super) fn status_top(&self) -> i32 {
        self.dips().map_or(700, |(_, height)| height - 30)
    }

    pub(super) fn feed_area(&self, width: i32) -> Rect {
        let bottom = self.status_top() - 8;
        [MARGIN, FEED_TOP, width - MARGIN, bottom.max(FEED_TOP + ROW)]
    }

    /// The header's "…" and account picture.
    pub(super) const fn app_menu_rect(right: i32) -> Rect {
        [right - 68, 12, right - 40, 40]
    }

    pub(super) const fn account_rect(right: i32) -> Rect {
        [right - 28, 12, right, 40]
    }

    pub(super) const fn clear_rect(right: i32) -> Rect {
        [right - 32, SEARCH_TOP + 4, right - 8, SEARCH_TOP + 28]
    }

    /// Creates the view: every control in tab order, then the stored or
    /// sample feed.
    #[expect(clippy::too_many_lines, reason = "Creates every control in tab order")]
    pub(in super::super) fn new(
        parent: HWND,
        width: u32,
        height: u32,
        dpi: u32,
    ) -> Result<Self, Error> {
        let font = Font::new(dpi)?;
        // Tab order: Back (details), the header's "…", the search box and
        // its clear button, the chips, the lists, the details' controls.
        let back = Child::button(parent, "Back", 0, BACK_ID)?;
        let app_menu = super::super::settings::Menu::new(parent, APP_MENU_ID)?;
        let search_label = Child::label(parent, "Search files", SEARCH_LABEL_ID, 0)?;
        let search = Child::search(parent, SEARCH_ID)?;
        // SAFETY: The font outlives the edit (declared last); the other
        // messages carry scalars or a static string.
        unsafe {
            SendMessageW(search.0, WM_SETFONT, font.0 as usize, 0);
            SendMessageW(search.0, EM_SETLIMITTEXT, 256, 0);
            SendMessageW(
                search.0,
                EM_SETCUEBANNER,
                1,
                windows_sys::w!("Type a file name or words in content") as isize,
            );
        }
        subclass(search.0, search_proc, SEARCH_ID, parent)?;
        let smart_submit = Child::button(parent, "Ask", 0, super::smart::SUBMIT_ID)?;
        let clear_search = Child::button(parent, "Clear search", 0, CLEAR_SEARCH_ID)?;
        // Created in tab order, kept in slot order.
        let mut created: Vec<(usize, Child)> = Vec::with_capacity(SLOT_COUNT);
        for index in TAB_ORDER {
            created.push((index, Child::button(parent, "", 0, CHIP_ID + index)?));
        }
        created.sort_unstable_by_key(|(index, _)| *index);
        let chips: Vec<Child> = created.into_iter().map(|(_, chip)| chip).collect();
        let width_dips = i32::try_from(u64::from(width) * 96 / u64::from(dpi.max(1)))
            .map_err(|_| Error::Window)?;
        let first = [MARGIN, FEED_TOP, width_dips - MARGIN, FEED_TOP + ROW];
        let feed = ListUi::new(
            parent,
            Style::Files,
            first,
            dpi,
            FEED_ID,
            "Files related to you",
        )?;
        let mut picker_list = ListUi::new(parent, Style::Picker, first, dpi, PICKER_ID, "People")?;
        picker_list.set_shown(false)?;
        let title = Child::button(parent, "", 0, TITLE_ID)?;
        let details_text = Child::label(parent, "", DETAILS_TEXT_ID, 0)?;
        let mut actions = Vec::with_capacity(DETAIL_ACTIONS.len());
        for index in 0..DETAIL_ACTIONS.len() {
            actions.push(Child::button(parent, "", 0, ACTION_ID + index)?);
        }
        let status_control = Child::label(parent, "", STATUS_ID, 0)?;
        let annotations = chrome::Annotations::new();
        if let Some(annotations) = &annotations {
            annotations.polite(status_control.0);
            annotations.describe(
                actions[0].0,
                "The link works only for people who already have access",
            );
        }
        let (mut live, files, state) = open_store()?;
        let suggestions = match &mut live {
            Some(live) => core::mem::take(&mut live.suggestions),
            #[cfg(any(test, debug_assertions))]
            None => sample_people(SUGGESTED),
            #[cfg(not(any(test, debug_assertions)))]
            None => Vec::new(),
        };
        let known = match &mut live {
            Some(live) => core::mem::take(&mut live.known),
            #[cfg(any(test, debug_assertions))]
            None => sample_people(usize::MAX)
                .into_iter()
                .map(|(person, _)| person)
                .collect(),
            #[cfg(not(any(test, debug_assertions)))]
            None => Vec::new(),
        };
        let locale = search::Locale::default();
        let people = suggestions
            .into_iter()
            .map(|(person, photo)| Suggested::new(&locale, &person, photo))
            .collect();
        let monogram = live
            .as_mut()
            .and_then(|live| live.claims.take())
            .and_then(|claims| chrome::Monogram::new(&locale, &claims));
        let mut ui = Self {
            parent,
            retries: super::super::app::Retries::default(),
            retry_page: 0,
            width: i32::try_from(width).map_err(|_| Error::Window)?,
            height: i32::try_from(height).map_err(|_| Error::Window)?,
            dpi,
            app_menu,
            popup: None,
            menu_target: None,
            search_label,
            search,
            clear_search,
            smart_submit,
            smart: super::smart::SmartState::default(),
            status_control,
            chips,
            feed,
            back,
            title,
            details_text,
            actions,
            files,
            people,
            known,
            picker: None,
            picker_generation: 0,
            picker_list,
            query: Query::default(),
            state,
            notice: None,
            details: None,
            hover: ptr::null_mut(),
            tip: chrome::Tip::new(parent),
            desktop: open_in_desktop(),
            locale,
            live,
            account: 0,
            account_gate: worker::AccountGate::new(0),
            photo: None,
            monogram,
            app_icon: chrome::app_icon(dpi),
            photo_asked: false,
            photo_in_flight: false,
            searching: false,
            search_offset: 0,
            search_deadline: None,
            latest_search: alloc::sync::Arc::default(),
            #[cfg(test)]
            intercepted_searches: None,
            progress_due: false,
            onedrive: core::cell::OnceCell::new(),
            font,
        };
        if ui.in_progress() {
            ui.hold_progress();
        }
        ui.name_chips()?;
        ui.rebuild()?;
        ui.initialize_smart()?;
        ui.position()?;
        Ok(ui)
    }

    /// Progress text ("Loading", "Refreshing", "Searching") is held back
    /// until the work has run 50 ms, so a fast answer never flashes an
    /// indicator (docs/ux-spec.md "Loading delay").
    pub(super) fn hold_progress(&mut self) {
        self.progress_due = false;
        // SAFETY: The parent is this thread's live window; no callback, so
        // the timer posts WM_TIMER, which the module claims.
        unsafe { SetTimer(self.parent, PROGRESS_TIMER, PROGRESS_DELAY_MS, None) };
    }

    /// The delay passed: show whatever progress is still running.
    pub(super) fn release_progress(&mut self) -> Result<(), Error> {
        // SAFETY: Kills this window's own timer; harmless if not running.
        unsafe { KillTimer(self.parent, PROGRESS_TIMER) };
        if self.progress_due {
            return Ok(());
        }
        self.progress_due = true;
        self.show_status()?;
        Ok(redraw_all(self.parent, false)?)
    }

    /// Whether the search box shows the spinner: progress past the loading
    /// delay, in the list view, with Windows animation effects on (the
    /// status line alone says it otherwise).
    pub(super) fn spinning(&self) -> bool {
        self.progress_due && self.details.is_none() && self.in_progress() && motion::enabled()
    }

    /// Skeleton rows replace an empty list; existing results remain visible
    /// with a narrow progress indicator above them.
    pub(super) fn result_progress(&self) -> Option<bool> {
        if !self.progress_due || self.details.is_some() || !self.in_progress() {
            return None;
        }
        Some(if self.picker.is_some() {
            self.picker_list.list().is_empty()
        } else {
            self.feed.list().is_empty()
        })
    }

    /// Repaints only the spinner's area for its next frame.
    pub(super) fn invalidate_spinner(&self) -> Result<(), Error> {
        let bounds =
            chrome::search_spinner_rect([MARGIN, SEARCH_TOP, MARGIN + 40, SEARCH_TOP + 32]);
        self.invalidate_area(bounds)
    }

    fn invalidate_area(&self, bounds: Rect) -> Result<(), Error> {
        let scale =
            |value: i32| companion::geometry::scale_dips(value, self.dpi).ok_or(Error::Draw);
        let area = RECT {
            left: scale(bounds[0])?,
            top: scale(bounds[1])?,
            right: scale(bounds[2])?,
            bottom: scale(bounds[3])?,
        };
        // SAFETY: The parent is this thread's live window; the rectangle
        // outlives the call.
        unsafe {
            windows_sys::Win32::Graphics::Gdi::InvalidateRect(self.parent, &raw const area, 0)
        };
        Ok(())
    }

    /// Whether the status line would show progress.
    pub(super) fn in_progress(&self) -> bool {
        if self.smart_route() {
            return self.smart.busy;
        }
        match &self.picker {
            Some(picker) => picker.searching,
            None => {
                self.searching
                    || (self.search_deadline.is_some() && super::super::app::visible(self.parent))
                    || (self.notice.is_none()
                        && matches!(
                            self.state,
                            State::Loading | State::CacheUnavailable | State::Refreshing { .. }
                        ))
            }
        }
    }

    /// Rebuilds both lists for the type chip, then applies the query.
    pub(super) fn rebuild(&mut self) -> Result<(), Error> {
        self.set_lists()?;
        self.apply_query()
    }

    /// Replaces the rows (stored feed, then the current server tier), keeping
    /// the filter and a surviving focused row (a refresh).
    pub(super) fn set_lists(&mut self) -> Result<(), Error> {
        if self.smart_route() {
            return self.smart_rows();
        }
        let kind = self.query.kind;
        let verb = match self.query.activity {
            Some(Activity::Shared) => Verb::Shared,
            Some(Activity::Created) => Verb::Created,
            _ => Verb::Modified,
        };
        let me = self
            .live
            .as_ref()
            .and_then(|live| live.address.as_deref())
            .map(str::to_ascii_lowercase);
        let row =
            |file: &File| feed_row(file, verb, when(file.time(verb)).as_deref(), me.as_deref());
        // With an activity or person filter in live mode only Graph can tell
        // which files match, so the stored feed is not shown. The fixture
        // matches its synthetic people by name.
        let person = self
            .query
            .person
            .and_then(|index| self.people.get(index))
            .map(|person| person.name.as_str());
        let filtered = self.query.activity.is_some() || person.is_some();
        let feed: Vec<_> = if self.live.is_some() && filtered {
            Vec::new()
        } else {
            self.files
                .iter()
                .filter(|file| passes(kind, &file.name))
                .filter(|file| {
                    #[cfg(not(any(test, debug_assertions)))]
                    {
                        let _ = file;
                        person.is_none()
                    }
                    #[cfg(any(test, debug_assertions))]
                    person.is_none_or(|name| sample_match(file, name, self.query.activity))
                })
                .map(row)
                .collect()
        };
        let server: Vec<_> = self
            .live
            .as_ref()
            .filter(|live| live.server_generation == Some(self.query.generation))
            .map(|live| {
                live.server
                    .iter()
                    .filter(|file| passes(kind, &file.name))
                    .map(row)
                    .collect()
            })
            .unwrap_or_default();
        self.feed
            .set_rows(feed, server, &self.query.text, &self.locale)?;
        if self.live.is_some() {
            self.load_file_icons();
        }
        Ok(())
    }

    /// Fetches the next small batch of file-type icons off the UI thread.
    fn load_file_icons(&mut self) {
        file_icons::request(&mut self.feed, self.parent);
    }

    pub(super) fn apply_file_icon(&mut self, result: &FileIconResult) -> Result<(), Error> {
        let changed = result
            .bytes
            .as_deref()
            .is_some_and(|bytes| self.feed.apply_file_icon(&result.asset, bytes));
        if !changed {
            chrome::diagnostic(c"OpenCompanion: file icon load failed.".as_ptr().cast());
        }
        self.load_file_icons();
        if changed {
            redraw_all(self.parent, false)?;
        }
        Ok(())
    }

    pub(super) fn apply_shell_icon(&mut self, result: ShellIconResult) -> Result<(), Error> {
        let changed = self.feed.apply_shell_icon(&result.extension, result.image);
        self.load_file_icons();
        if changed {
            redraw_all(self.parent, false)?;
        }
        Ok(())
    }

    /// Updates the count in a Sample or Ready state.
    pub(super) fn recount(&mut self) {
        let shown = self.feed.list().len();
        self.state = match self.state {
            State::Sample { .. } => State::Sample { shown },
            State::Ready { .. } => State::Ready {
                shown,
                partial: self.live.as_ref().is_some_and(|live| {
                    if live.server_generation == Some(self.query.generation) {
                        live.server_partial
                    } else if self.query.text.trim().is_empty()
                        && self.query.kind.is_none()
                        && self.query.activity.is_none()
                        && self.query.person.is_none()
                    {
                        live.feed_partial
                    } else {
                        false
                    }
                }),
            },
            ref other => other.clone(),
        };
    }
}
