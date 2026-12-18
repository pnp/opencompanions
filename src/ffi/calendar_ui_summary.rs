use super::{Calendar, Child, DateTime, Error, Layout, Rect, SUMMARY_ID, SUMMARY_TIMER};
use alloc::string::String;
use companion::calendar::{MeetingSummary, SummaryAction};
use companion::url::AllowedUrl;
use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

pub(super) struct Summary {
    button: Child,
    boundary: Option<DateTime>,
    timer_armed: bool,
    label: String,
}

impl Summary {
    pub(super) fn new(parent: super::HWND) -> Result<Self, Error> {
        Ok(Self {
            button: Child::button(parent, "", 0, SUMMARY_ID)?,
            boundary: None,
            timer_armed: false,
            label: String::new(),
        })
    }

    pub(super) fn update(
        &mut self,
        parent: super::HWND,
        calendar: Option<&Calendar>,
        now: Option<DateTime>,
        actions_ready: bool,
    ) -> Result<(), Error> {
        let selection = calendar
            .zip(now)
            .and_then(|(calendar, now)| Self::selection(calendar, now, actions_ready));
        if let (Some((meeting, action, _url)), Some(calendar)) = (selection, calendar) {
            let event = calendar.events.get(meeting.index).ok_or(Error::Window)?;
            let prefix = match (action, meeting.current) {
                (SummaryAction::Join, true) => "Join now \u{b7} ",
                (SummaryAction::Join, false) => "Join next \u{b7} ",
                (SummaryAction::Outlook, true) => "Open in Outlook now \u{b7} ",
                (SummaryAction::Outlook, false) => "Open in Outlook next \u{b7} ",
            };
            if self.label.strip_prefix(prefix) != Some(event.subject.as_str()) {
                let mut label = String::new();
                label.push_str(prefix);
                label.push_str(&event.subject);
                super::set_text(self.button.0, &label)?;
                self.label = label;
            }
        } else if !self.label.is_empty() {
            super::set_text(self.button.0, "")?;
            self.label.clear();
        }
        let next = selection.and_then(|_| {
            calendar
                .zip(now)
                .and_then(|(calendar, now)| companion::calendar::next_summary_change(calendar, now))
        });
        if next != self.boundary || (next.is_some() && !self.timer_armed) {
            // SAFETY: This window's timer is owned by its UI thread.
            unsafe { KillTimer(parent, SUMMARY_TIMER) };
            self.timer_armed = false;
            if let Some((next, now)) = next.zip(now) {
                let seconds = (next.seconds() - now.seconds()).max(1);
                let milliseconds = u32::try_from(seconds.saturating_mul(1000))
                    .unwrap_or(u32::MAX)
                    .min(i32::MAX as u32);
                // SAFETY: The parent is this thread's live window; no callback.
                if unsafe { SetTimer(parent, SUMMARY_TIMER, milliseconds, None) } == 0 {
                    return Err(Error::RetryTimer);
                }
                self.timer_armed = true;
            }
            self.boundary = next;
        }
        Ok(())
    }

    pub(super) fn place(&self, layout: Layout, dpi: u32) -> Result<(), Error> {
        let right = layout.width - super::MARGIN;
        super::place(
            self.button.0,
            dpi,
            120,
            14,
            right - 76,
            38,
            !self.label.is_empty(),
        )?;
        Ok(())
    }

    pub(super) fn paint(
        &self,
        canvas: &mut super::Canvas<'_>,
        colors: &super::Palette,
        rect: Rect,
        focus: bool,
        hovered: bool,
    ) {
        if self.label.is_empty() {
            return;
        }
        if hovered {
            canvas.fill(rect, 4.0, super::motion::subtle_fill(colors, self.button.0));
        }
        canvas.text(
            &self.label,
            rect,
            super::TextStyle::Caption,
            super::Align::Center,
            &colors.accent,
        );
        if focus {
            canvas.stroke(super::inflate(rect, 1), 5.0, 2.0, &colors.text);
        }
    }

    pub(super) const fn button(&self) -> super::HWND {
        self.button.0
    }

    pub(super) fn timer_fired(&mut self, parent: super::HWND) {
        // SAFETY: This window's timer is owned by its UI thread.
        unsafe { KillTimer(parent, SUMMARY_TIMER) };
        self.timer_armed = false;
    }

    pub(super) fn rect(layout: Layout) -> Rect {
        super::rect(120, 14, layout.width - super::MARGIN - 76, 38)
    }

    pub(super) fn selection(
        calendar: &Calendar,
        now: DateTime,
        actions_ready: bool,
    ) -> Option<(MeetingSummary, SummaryAction, &AllowedUrl)> {
        if !actions_ready {
            return None;
        }
        let meeting = companion::calendar::meeting_summary(calendar, now)?;
        let event = calendar.events.get(meeting.index)?;
        let (action, url) = companion::calendar::summary_action(event, now)?;
        Some((meeting, action, url))
    }
}

impl super::CalendarUi {
    pub(in super::super) fn summary_timer(&mut self) -> Result<(), Error> {
        self.summary.timer_fired(self.parent);
        self.clock = self.read_clock()?;
        self.position_controls()
    }

    pub(in super::super) fn summary_url_to_open(&mut self) -> Result<Option<AllowedUrl>, Error> {
        self.clock = self.read_clock()?;
        let now = self.now_utc();
        let actions_ready = self.actions_ready();
        self.summary
            .update(self.parent, self.calendar.as_ref(), now, actions_ready)?;
        let Some(now) = now else {
            return Ok(None);
        };
        let Some(calendar) = self.calendar.as_ref() else {
            return Ok(None);
        };
        let Some((_, _, url)) = Summary::selection(calendar, now, actions_ready) else {
            return Ok(None);
        };
        Ok(Some(url.clone()))
    }

    pub(super) fn activate_summary(&mut self) -> Result<(), Error> {
        let Some(url) = self.summary_url_to_open()? else {
            return Ok(());
        };
        self.open_result(
            super::link::open(self.parent, &url),
            "Couldn't open the link",
        )
    }
}
