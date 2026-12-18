//! People control construction and timer cleanup.

use super::{
    BACK_ID, BANNER_ID, BEST_ID, CARD_ACTION_ID, CARD_ACTIONS, CARD_TEXT_ID, CLEAR_SEARCH_ID,
    CONTENT_TOP, Child, Drill, EM_SETCUEBANNER, EM_SETLIMITTEXT, Error, Font, HWND, KillTimer,
    LIST_IDS, ListUi, MARGIN, MEETING_TIMER, MEETING_TITLE_ID, Opened, PRESENCE_TIMER,
    PROGRESS_TIMER, PeopleUi, Photos, ROW, SEARCH_ID, SEARCH_LABEL_ID, SEARCH_TIMER, SETTINGS_ID,
    SORT_IDS, STATUS_ID, SendMessageW, String, Style, UNDO_ID, Vec, WM_SETFONT, Which, chrome, com,
    open_store, persona_view, ptr, search, search_proc, subclass, worker,
};
#[cfg(any(test, debug_assertions))]
use super::{sample_presence, sample_schedules, time};

impl PeopleUi {
    #[expect(clippy::too_many_lines, reason = "Creates every control in tab order")]
    pub(super) fn new(parent: HWND, width: u32, height: u32, dpi: u32) -> Result<Self, Error> {
        let font = Font::new(dpi)?;
        // Tab order: Back (drill-ins), the header's "…", the search box and
        // its clear button, the banner, the card and its actions, the
        // invitee order toggle, the lists, Undo.
        let back = Child::button(parent, "Back", 0, BACK_ID)?;
        let settings = super::settings::Menu::new(parent, SETTINGS_ID)?;
        let search_label = Child::label(parent, "Search people", SEARCH_LABEL_ID, 0)?;
        let search = Child::search(parent, SEARCH_ID)?;
        // SAFETY: The font outlives the edit (declared last); the other
        // messages carry scalars or a static string.
        unsafe {
            SendMessageW(search.0, WM_SETFONT, font.0 as usize, 0);
            SendMessageW(search.0, EM_SETLIMITTEXT, 256, 0);
            // Names and job titles are searchable; skills are not (no API).
            SendMessageW(
                search.0,
                EM_SETCUEBANNER,
                1,
                windows_sys::w!("Search for a person by name or role") as isize,
            );
        }
        subclass(search.0, search_proc, SEARCH_ID, parent)?;
        let clear_search = Child::button(parent, "Clear search", 0, CLEAR_SEARCH_ID)?;
        let banner = Child::button(parent, "", 0, BANNER_ID)?;
        let best = Child::button(parent, "", 0, BEST_ID)?;
        let mut card_actions = Vec::with_capacity(CARD_ACTIONS.len());
        for (index, action) in CARD_ACTIONS.iter().enumerate() {
            card_actions.push(Child::button(
                parent,
                action.label(),
                0,
                CARD_ACTION_ID + index,
            )?);
        }
        let card_text = Child::label(parent, "", CARD_TEXT_ID, 0)?;
        let meeting_title = Child::label(parent, "", MEETING_TITLE_ID, 0)?;
        let sort = [
            Child::button(parent, "Meeting order", 0, SORT_IDS[0])?,
            Child::button(parent, "A to Z", 0, SORT_IDS[1])?,
        ];
        let width_dips = i32::try_from(u64::from(width) * 96 / u64::from(dpi.max(1)))
            .map_err(|_| Error::Window)?;
        let area = [MARGIN, CONTENT_TOP, width_dips - MARGIN, CONTENT_TOP + ROW];
        let list = |which: Which| {
            ListUi::new(
                parent,
                Style::People,
                area,
                dpi,
                LIST_IDS[which as usize],
                which.title(),
            )
        };
        let lists = [
            list(Which::Favorites)?,
            list(Which::Top)?,
            list(Which::Invited)?,
        ];
        let persona = persona_view::View::new(parent, dpi)?;
        let undo = Child::button(parent, "Undo", 0, UNDO_ID)?;
        let status_control = Child::label(parent, "", STATUS_ID, 0)?;
        let annotations = chrome::Annotations::new();
        if let Some(annotations) = &annotations {
            annotations.polite(status_control.0);
        }
        let Opened {
            live,
            people,
            meeting,
            favorites,
            saved,
            state,
            claims,
        } = open_store()?;
        let locale = search::Locale::default();
        let monogram = claims.and_then(|claims| chrome::Monogram::new(&locale, &claims));
        let photos = Photos::default();
        let schedules = Vec::new();
        #[cfg(any(test, debug_assertions))]
        let (mut photos, mut schedules) = (photos, schedules);
        #[cfg(any(test, debug_assertions))]
        if live.is_none() {
            photos.set_presence(&[], sample_presence(&people));
            if let Ok(now) = time::utc_now() {
                schedules = sample_schedules(&people, now.seconds());
            }
        }
        let mut ui = Self {
            parent,
            retries: super::app::Retries::default(),
            retry_enrichment: 0,
            #[cfg(test)]
            intercepted_enrichments: None,
            width: i32::try_from(width).map_err(|_| Error::Window)?,
            height: i32::try_from(height).map_err(|_| Error::Window)?,
            dpi,
            back,
            settings,
            search_label,
            search,
            clear_search,
            banner,
            best,
            card_actions,
            card_text,
            meeting_title,
            sort,
            lists,
            persona,
            profile_history: Vec::new(),
            undo,
            status_control,
            people,
            meeting,
            favorites,
            saved,
            removed: None,
            query: String::new(),
            generation: 0,
            search_photo_ids: None,
            state,
            notice: None,
            active: Which::Top,
            drill: Drill::None,
            profile_person: None,
            best_id: None,
            alphabetical: false,
            hover: ptr::null_mut(),
            locale,
            live,
            schedules,
            searching: false,
            progress_due: false,
            _annotations: annotations,
            photos,
            me: None,
            monogram,
            app_icon: chrome::app_icon(dpi),
            account: 0,
            account_gate: worker::AccountGate::new(0),
            font,
        };
        if let Some(live) = &ui.live {
            for photo in &live.photos {
                if let Some(image) = photo
                    .bytes
                    .as_deref()
                    .and_then(|bytes| com::decode(bytes).ok())
                {
                    ui.photos.set(&photo.id, image);
                }
            }
        }
        if ui.in_progress() {
            ui.hold_progress();
        }
        ui.apply_query()?;
        ui.sync_meeting_timer()?;
        Ok(ui)
    }
}

impl Drop for PeopleUi {
    fn drop(&mut self) {
        self.stop_undo();
        // SAFETY: Kills this window's own timers; harmless if not running.
        unsafe {
            KillTimer(self.parent, SEARCH_TIMER);
            KillTimer(self.parent, PROGRESS_TIMER);
            KillTimer(self.parent, PRESENCE_TIMER);
            KillTimer(self.parent, super::app::RETRY_TIMER);
            KillTimer(self.parent, MEETING_TIMER);
        }
    }
}
