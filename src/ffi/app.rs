//! The app-module interface between the app-agnostic shell (`window.rs`:
//! window creation, anchoring, Acrylic and frame, DPI, dismiss rules, theme,
//! renderer, message loop and dialog navigation) and each app's view (data
//! load, drawing, hit-testing, keyboard and actions). The shell reaches an
//! app only through [`Module`]; `Active` names this binary's module.

use alloc::{string::String, vec::Vec};
use core::ffi::CStr;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::HDC;

use super::window::Theme;
use crate::com::Canvas;

/// One timer per window, shared by its independently retryable operations.
pub(super) const RETRY_TIMER: usize = 0x71;

#[cfg_attr(
    not(feature = "files"),
    allow(dead_code, reason = "Files supplies popup kinds")
)]
pub(super) enum PopupKind {
    Filters(u32),
    Row,
    #[cfg(any(feature = "calendar", feature = "files", feature = "people"))]
    App(&'static super::settings::Definition),
    PeopleCache,
}

pub(super) struct Popup {
    #[cfg_attr(
        not(feature = "files"),
        allow(dead_code, reason = "Files consumes popup kinds")
    )]
    pub kind: PopupKind,
    pub items: Vec<(u32, String, bool)>,
    pub at: POINT,
}

impl Popup {
    fn entries(&self) -> Vec<(u32, &str, bool)> {
        self.items
            .iter()
            .map(|(id, text, enabled)| (*id, text.as_str(), *enabled))
            .collect()
    }

    #[cfg(not(any(feature = "calendar", feature = "files", feature = "people")))]
    pub(super) fn show(&self, parent: HWND) -> u32 {
        super::chrome::popup(parent, &self.entries(), self.at)
    }

    #[cfg(any(feature = "calendar", feature = "files", feature = "people"))]
    pub(super) fn show(&self, parent: HWND) -> Result<u32, super::window::Error> {
        let entries = self.entries();
        if let PopupKind::App(definition) = self.kind {
            return super::settings::show(parent, definition, &entries, self.at);
        }
        #[cfg(feature = "files")]
        if matches!(self.kind, PopupKind::Filters(_)) {
            return Ok(super::chrome::files_filters_popup(
                parent, &entries, self.at,
            ));
        }
        Ok(super::chrome::popup(parent, &entries, self.at))
    }
}

#[derive(Clone, Copy, Default)]
struct RetrySlot {
    due: Option<i64>,
    key: usize,
    attempts: u8,
}

#[derive(Default)]
pub(super) struct Retries {
    slots: [RetrySlot; 7],
}

impl Retries {
    /// Returns false for a non-throttle or after the retry budget is spent.
    pub(super) fn record(
        &mut self,
        parent: HWND,
        slot: usize,
        key: usize,
        cause: companion::graph::Cause,
    ) -> Result<bool, ()> {
        let now = super::time::utc_now().map_err(|_| ())?.seconds();
        let is_http = matches!(cause, companion::graph::Cause::Http(429 | 503));
        let until = match cause {
            companion::graph::Cause::Deferred(date) => date.seconds(),
            companion::graph::Cause::Http(429 | 503) => now.saturating_add(30),
            _ => {
                self.clear(slot);
                return Ok(false);
            }
        };
        let entry = &mut self.slots[slot];
        if entry.key != key {
            *entry = RetrySlot {
                key,
                ..RetrySlot::default()
            };
        }
        // SAFETY: This reads the calling process's public identifier.
        let jitter = i64::from(unsafe {
            windows_sys::Win32::System::Threading::GetCurrentProcessId() % 3 + 1
        });
        if let Some(existing) = entry.due {
            entry.due = Some(existing.max(until.saturating_add(jitter)));
            self.arm(parent)?;
            return Ok(true);
        }
        if entry.attempts >= 4 {
            entry.due = None;
            return Ok(false);
        }
        let backoff = if is_http { 30_i64 } else { 1_i64 } << entry.attempts;
        entry.attempts += 1;
        // Add deterministic per-process jitter only after the shared wait.
        entry.due = Some(
            until
                .max(now.saturating_add(backoff))
                .saturating_add(jitter),
        );
        self.arm(parent)?;
        Ok(true)
    }

    pub(super) fn clear(&mut self, slot: usize) {
        self.slots[slot] = RetrySlot::default();
    }

    pub(super) fn pending(&self, slot: usize) -> bool {
        self.slots[slot].due.is_some()
    }

    #[cfg(feature = "calendar")]
    pub(super) fn rekey(&mut self, slot: usize, key: usize) {
        self.slots[slot].key = key;
    }

    #[cfg(feature = "calendar")]
    pub(super) fn rekey_operation(&mut self, slot: usize, key: usize) {
        let entry = &mut self.slots[slot];
        if entry.key != key {
            entry.key = key;
            entry.attempts = 0;
        }
    }

    pub(super) fn postpone(&mut self, parent: HWND, slot: usize, key: usize) -> Result<(), ()> {
        self.postpone_for(parent, slot, key, 1)
    }

    pub(super) fn postpone_for(
        &mut self,
        parent: HWND,
        slot: usize,
        key: usize,
        seconds: i64,
    ) -> Result<(), ()> {
        let now = super::time::utc_now().map_err(|_| ())?.seconds();
        let entry = &mut self.slots[slot];
        entry.key = key;
        entry.due = Some(now.saturating_add(seconds));
        self.arm(parent)
    }

    pub(super) fn take_due(&mut self, now: i64, slot: usize) -> Option<usize> {
        let entry = &mut self.slots[slot];
        if entry.due.is_some_and(|due| due <= now) {
            entry.due = None;
            Some(entry.key)
        } else {
            None
        }
    }

    #[cfg(test)]
    pub(super) fn deadline(&self, slot: usize) -> Option<i64> {
        self.slots[slot].due
    }

    #[cfg(test)]
    pub(super) fn state(&self, slot: usize) -> (Option<i64>, usize, u8) {
        let entry = self.slots[slot];
        (entry.due, entry.key, entry.attempts)
    }

    #[cfg(test)]
    pub(super) fn make_due(&mut self, slot: usize) {
        if self.slots[slot].due.is_some() {
            self.slots[slot].due = Some(0);
        }
    }

    pub(super) fn arm(&self, parent: HWND) -> Result<(), ()> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, KillTimer, SetTimer};
        // SAFETY: parent and its timers belong to this UI thread.
        unsafe {
            KillTimer(parent, RETRY_TIMER);
            if IsIconic(parent) != 0 {
                return Ok(());
            }
        }
        let Some(due) = self.slots.iter().filter_map(|slot| slot.due).min() else {
            return Ok(());
        };
        let now = super::time::utc_now().map_err(|_| ())?.seconds();
        let delay = due.saturating_sub(now).max(1).saturating_mul(1000);
        let delay = u32::try_from(delay).unwrap_or(u32::MAX);
        // SAFETY: The parent is this thread's live window, with no callback.
        if unsafe { SetTimer(parent, RETRY_TIMER, delay, None) } == 0 {
            return Err(());
        }
        Ok(())
    }
}

pub(super) fn visible(parent: HWND) -> bool {
    // SAFETY: The parent is this UI thread's live window.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(parent) != 0
            && windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(parent) == 0
    }
}

/// Check immediately before a worker begins another Graph request.
pub(super) fn visible_request<T>(window: usize, request: impl FnOnce() -> T) -> Option<T> {
    visible(window as HWND).then(request)
}

/// A shared preference, not account data. A missing value uses the default;
/// unreadable or malformed values are reported rather than silently ignored.
pub(super) fn people_cache_ttl() -> Result<i64, ()> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let mut hours = 0_u32;
    let mut bytes = 4_u32;
    // SAFETY: The names are terminated and the output is a writable DWORD.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows_sys::w!("Software\\OpenCompanion"),
            windows_sys::w!("PeopleCacheHours"),
            RRF_RT_REG_DWORD,
            core::ptr::null_mut(),
            (&raw mut hours).cast(),
            &raw mut bytes,
        )
    };
    people_cache_value(status, bytes, hours)
}

fn people_cache_value(status: u32, bytes: u32, hours: u32) -> Result<i64, ()> {
    if status == windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND {
        return Ok(companion::sync::PEOPLE_TTL_SECONDS);
    }
    if status != 0 || bytes != 4 || !matches!(hours, 24 | 48 | 72) {
        return Err(());
    }
    Ok(i64::from(hours) * 3600)
}

#[cfg(test)]
mod people_cache_tests {
    use super::*;

    #[test]
    fn shared_preference_rejects_bad_values_and_defaults_when_absent() {
        let missing = windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
        assert_eq!(people_cache_value(missing, 0, 0), Ok(48 * 3600));
        assert_eq!(people_cache_value(0, 4, 24), Ok(24 * 3600));
        assert_eq!(people_cache_value(0, 4, 72), Ok(72 * 3600));
        assert_eq!(people_cache_value(0, 4, 1), Err(()));
        assert_eq!(people_cache_value(0, 2, 48), Err(()));
        assert_eq!(people_cache_value(5, 4, 48), Err(()));
    }
}

/// Shows the same person-cache setting from any companion.
#[cfg(any(feature = "calendar", feature = "people"))]
pub(super) fn people_cache_menu(
    parent: HWND,
    at: windows_sys::Win32::Foundation::POINT,
) -> Result<bool, ()> {
    let ttl = people_cache_ttl()?;
    let checked = |hours| {
        if ttl == i64::from(hours) * 3600 {
            super::chrome::CHECKED
        } else {
            0
        }
    };
    let chosen = super::chrome::popup(
        parent,
        &[
            (0x18 | checked(24), "People cache: 24 hours", true),
            (0x30 | checked(48), "People cache: 48 hours", true),
            (0x48 | checked(72), "People cache: 72 hours", true),
        ],
        at,
    );
    save_people_cache_choice(chosen)
}

#[cfg(feature = "files")]
pub(super) fn people_cache_items() -> Result<Vec<(u32, String, bool)>, ()> {
    let ttl = people_cache_ttl()?;
    let checked = |hours| {
        if ttl == i64::from(hours) * 3600 {
            super::chrome::CHECKED
        } else {
            0
        }
    };
    Ok(alloc::vec![
        (
            0x18 | checked(24),
            String::from("People cache: 24 hours"),
            true
        ),
        (
            0x30 | checked(48),
            String::from("People cache: 48 hours"),
            true
        ),
        (
            0x48 | checked(72),
            String::from("People cache: 72 hours"),
            true
        ),
    ])
}

pub(super) fn save_people_cache_choice(chosen: u32) -> Result<bool, ()> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_DWORD, RegSetKeyValueW};
    if chosen == 0 {
        return Ok(false);
    }
    if !matches!(chosen, 24 | 48 | 72) {
        return Err(());
    }
    // SAFETY: The names are terminated and the input is a single DWORD.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            windows_sys::w!("Software\\OpenCompanion"),
            windows_sys::w!("PeopleCacheHours"),
            REG_DWORD,
            (&raw const chosen).cast(),
            4,
        )
    };
    (status == 0).then_some(true).ok_or(())
}

/// Whether a completed dataset refresh is still within its existing TTL.
#[cfg(any(feature = "files", feature = "people", test))]
pub(super) fn refresh_fresh(refreshed: Option<companion::calendar::DateTime>, ttl: i64) -> bool {
    let position = companion::sync::DatasetSync {
        refreshed,
        next: None,
    };
    super::time::utc_now().is_ok_and(|now| position.fresh(now, ttl))
}

/// One input the shell routes to the module.
#[derive(Clone, Copy)]
#[cfg_attr(
    not(feature = "calendar"),
    allow(
        dead_code,
        reason = "Read by the app modules; Files and People are not wired yet"
    )
)]
pub(super) enum Input {
    /// Repaint the module's controls (theme or focus changed).
    Invalidate,
    /// The client size and DPI: width, height, dpi.
    Layout(u32, u32, u32),
    /// A mouse wheel movement in DIPs (positive scrolls down).
    Scroll(i32),
    /// The pointer moved over (or left) a window of this thread.
    Hover(HWND, bool),
    /// A `WM_COMMAND` from a child; Enter is already routed to the focused
    /// control.
    Command {
        id: usize,
        notification: u32,
        control: HWND,
    },
    /// A `WM_NOTIFY` from a child; the pointer is the message's `lparam`,
    /// valid only during the synchronous call.
    #[cfg_attr(
        not(any(feature = "files", feature = "people")),
        allow(dead_code, reason = "Read by the list views of Files and People")
    )]
    Notify(*const windows_sys::Win32::UI::Controls::NMHDR),
    /// A message the module claimed with [`Module::handles`].
    Message {
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    },
}

/// What each app implements. All calls happen on the UI thread, with the
/// module taken out of the shell's slot so reentrant messages cannot alias
/// it.
pub(super) trait Module: Sized {
    type Error: Copy + core::fmt::Debug;
    /// Whether the app has a view; `false` draws only the title.
    const PRESENT: bool = true;

    /// Creates the module's controls in `parent`.
    fn create(parent: HWND, width: u32, height: u32, dpi: u32) -> Result<Self, Self::Error>;
    fn parent_window(&self) -> HWND;
    /// The control focused when the window opens (the search field).
    fn initial_focus(&self) -> HWND;
    /// Whether a window message other than the shell's belongs to the module
    /// (posted app messages, timers).
    fn handles(message: u32, wparam: WPARAM) -> bool;
    fn handle(&mut self, input: Input) -> Result<(), Self::Error>;
    fn take_popup(&mut self) -> Option<Popup> {
        None
    }
    fn popup_result(&mut self, _popup: Popup, _chosen: u32) -> Result<(), Self::Error> {
        Ok(())
    }
    /// Releases what an input owns when the module is unavailable (closing).
    fn discard(input: Input);
    /// Clears a non-empty search; whether Escape was consumed.
    fn clear_search(&mut self) -> Result<bool, Self::Error>;
    /// Draws the view. `mica` is true over the system material (Acrylic):
    /// the shell already cleared to the tinted surface, so the view draws no
    /// surface fill of its own.
    fn paint(&self, canvas: &mut Canvas<'_>, theme: Theme, mica: bool);
    /// Redraws the module's child windows, synchronously when `now`.
    fn redraw_all(parent: HWND, now: bool) -> Result<(), Self::Error>;
    /// The brush for a `WM_CTLCOLOR*` message, or `None` for the default.
    fn control_color(message: u32, dc: HDC, theme: Theme) -> Option<Result<LRESULT, Self::Error>>;
    /// Starts the first refresh after the cached frame is shown; `false` if
    /// it could not be queued.
    fn start(parent: HWND) -> bool;
    /// Stops view timers before the flyout is dismissed.
    fn suspend(_parent: HWND) {}
    /// Keeps accepted work alive when a pinned popup is dismissed.
    fn retain_on_dismiss(&self) -> bool {
        false
    }
    /// Resumes the view after a hidden flyout is opened again.
    fn reopen(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    /// A new launch must create a new process to re-evaluate its token source.
    fn restart_on_activation(&self) -> bool {
        false
    }
    /// A fixed, user-facing description of an error.
    fn describe(error: Self::Error) -> &'static CStr;
    /// Whether a view animation (a hover fade, a wheel glide) runs; the
    /// shell then keeps its frame timer until [`Module::animate`] says it
    /// has finished.
    fn animating(&self) -> bool {
        false
    }
    /// Advances the view's animations to `now` (motion clock, ms) and
    /// repaints what moved. Returns whether any still runs.
    fn animate(&mut self, now: u64) -> Result<bool, Self::Error> {
        let _ = now;
        Ok(false)
    }
    /// Whether useful content (rows, events or a definitive result) is
    /// shown; debug builds log when it is first presented (R10).
    #[cfg_attr(
        not(debug_assertions),
        allow(dead_code, reason = "Launch timing is logged by debug builds only")
    )]
    fn has_content(&self) -> bool;
}

/// This binary's module, named by its root (`src/bin/<app>.rs`), so each
/// binary links only its own view even when every feature is enabled.
pub(super) type Active = crate::AppModule;

/// The module of an app whose view is not built yet: it is never created,
/// so the shell draws only the title.
#[derive(Debug)]
#[allow(dead_code, reason = "Used by binaries whose view is not built yet")]
pub(crate) enum Placeholder {}

/// The placeholder's only error: there is no view to create.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code, reason = "Used by binaries whose view is not built yet")]
pub(crate) struct Unavailable;

impl Module for Placeholder {
    type Error = Unavailable;
    const PRESENT: bool = false;

    fn create(_: HWND, _: u32, _: u32, _: u32) -> Result<Self, Unavailable> {
        Err(Unavailable)
    }
    fn parent_window(&self) -> HWND {
        match *self {}
    }
    fn initial_focus(&self) -> HWND {
        match *self {}
    }
    fn handles(_: u32, _: WPARAM) -> bool {
        false
    }
    fn handle(&mut self, _: Input) -> Result<(), Unavailable> {
        match *self {}
    }
    fn discard(_: Input) {}
    fn clear_search(&mut self) -> Result<bool, Unavailable> {
        match *self {}
    }
    fn paint(&self, _: &mut Canvas<'_>, _: Theme, _: bool) {
        match *self {}
    }
    fn redraw_all(_: HWND, _: bool) -> Result<(), Unavailable> {
        Ok(())
    }
    fn control_color(_: u32, _: HDC, _: Theme) -> Option<Result<LRESULT, Unavailable>> {
        None
    }
    fn start(_: HWND) -> bool {
        true
    }
    fn describe(_: Unavailable) -> &'static CStr {
        c"This app is not available in this build."
    }
    fn has_content(&self) -> bool {
        false
    }
}
