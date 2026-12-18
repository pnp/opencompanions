#![allow(unsafe_code)]
//! The motion clock, the system "Animation effects" setting and the frame
//! timer id (`companion::motion` holds the curves and animation states).
//! One UI-thread timer runs only while something animates: the shell arms
//! it when the entrance or a view starts an animation and kills it on the
//! first frame with nothing left to move, so an idle window has no timer.

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{BM_GETSTATE, BST_PUSHED, SendMessageW};

use super::palette::Palette;
use crate::com::Color;

/// The shell's frame timer. Distinct from every view timer of the window
/// (see the uniqueness test in `tests/shell_boundary.rs`).
pub(super) const FRAME_TIMER: usize = 0x60;

#[cfg(test)]
std::thread_local! {
    /// Tests run with animations off unless they turn them on, and on a
    /// clock they set: (animations, now in milliseconds).
    static TEST: core::cell::Cell<(bool, u64)> = const { core::cell::Cell::new((false, 0)) };
}

/// Turns animations on or off for this test thread.
#[cfg(test)]
pub(super) fn set_enabled(enabled: bool) {
    TEST.with(|test| test.set((enabled, test.get().1)));
}

/// Sets this test thread's motion clock.
#[cfg(test)]
pub(super) fn set_now(now: u64) {
    TEST.with(|test| test.set((test.get().0, now)));
}

/// Whether the user lets Windows animate ("Animation effects" in
/// Settings > Accessibility > Visual effects). Read when an animation
/// starts, so a change applies to the next one. Unreadable means off.
pub(super) fn enabled() -> bool {
    #[cfg(test)]
    {
        TEST.with(|test| test.get().0)
    }
    #[cfg(not(test))]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };
        let mut enabled = 0_i32;
        // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to the valid
        // local; no profile update is requested.
        let read = unsafe {
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut enabled).cast(), 0)
        };
        read != 0 && enabled != 0
    }
}

/// Milliseconds on a monotonic clock (the performance counter).
pub(super) fn now() -> u64 {
    #[cfg(test)]
    {
        TEST.with(|test| test.get().1)
    }
    #[cfg(not(test))]
    {
        use windows_sys::Win32::System::Performance::{
            QueryPerformanceCounter, QueryPerformanceFrequency,
        };
        let (mut count, mut frequency) = (0_i64, 0_i64);
        // SAFETY: Both calls write one i64 to valid locals; they cannot fail
        // on Windows XP and later.
        unsafe {
            QueryPerformanceCounter(&raw mut count);
            QueryPerformanceFrequency(&raw mut frequency);
        }
        let (Ok(count), Ok(frequency)) = (u64::try_from(count), u64::try_from(frequency)) else {
            return 0;
        };
        if frequency == 0 {
            return 0;
        }
        count / frequency * 1000 + count % frequency * 1000 / frequency
    }
}

/// Whether the owner-drawn button `hwnd` is held down (mouse or Space).
/// Its parent repaints when the state changes (`WM_DRAWITEM` with
/// `ODA_SELECT`, handled by the shell).
pub(super) fn pressed(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    // SAFETY: BM_GETSTATE takes no pointers; a non-button answers 0.
    let state = unsafe { SendMessageW(hwnd, BM_GETSTATE, 0, 0) };
    state & isize::try_from(BST_PUSHED).unwrap_or(0) != 0
}

/// The fill of a hovered subtle button: darker while it is held down.
/// High contrast keeps the window colour for both.
pub(super) fn subtle_fill(colors: &Palette, button: HWND) -> &Color {
    if pressed(button) {
        &colors.subtle_pressed
    } else {
        &colors.subtle_hover
    }
}
