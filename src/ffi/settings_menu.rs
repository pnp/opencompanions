//! A settings button and its deferred popup travel with the app view.

use core::ops::Deref;
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{
        Controls::{
            TTF_IDISHWND, TTF_SUBCLASS, TTM_ADDTOOLW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
        },
        WindowsAndMessaging::{CreateWindowExW, SendMessageW, WS_POPUP},
    },
};

#[cfg(any(feature = "calendar", feature = "people", test))]
use super::super::app::Popup;
use super::super::chrome::{Child, Error};

pub(in super::super) struct Menu {
    _tooltip: Child,
    button: Child,
    #[cfg(any(feature = "calendar", feature = "people", test))]
    pending: Option<Popup>,
}

impl Menu {
    pub(in super::super) fn new(parent: HWND, id: usize) -> Result<Self, Error> {
        let button = Child::button(parent, "More options", 0, id)?;
        // SAFETY: The owner is live. This guard releases the tooltip before its button.
        let tooltip = Child(unsafe {
            CreateWindowExW(
                0,
                windows_sys::w!("tooltips_class32"),
                core::ptr::null(),
                WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
                0,
                0,
                0,
                0,
                parent,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                core::ptr::null(),
            )
        });
        if tooltip.0.is_null() {
            return Err(Error::Window);
        }
        let tool = TTTOOLINFOW {
            cbSize: u32::try_from(core::mem::size_of::<TTTOOLINFOW>())
                .map_err(|_| Error::Window)?,
            uFlags: TTF_IDISHWND | TTF_SUBCLASS,
            hwnd: button.0,
            uId: button.0 as usize,
            lpszText: windows_sys::w!("More options").cast_mut(),
            ..TTTOOLINFOW::default()
        };
        // SAFETY: The native tooltip copies the tool and subclasses the live button.
        if unsafe { SendMessageW(tooltip.0, TTM_ADDTOOLW, 0, (&raw const tool) as isize) } == 0 {
            return Err(Error::Window);
        }
        Ok(Self {
            _tooltip: tooltip,
            button,
            #[cfg(any(feature = "calendar", feature = "people", test))]
            pending: None,
        })
    }

    #[cfg(any(feature = "calendar", feature = "people", test))]
    pub(in super::super) fn queue(&mut self, popup: Popup) {
        self.pending = Some(popup);
    }

    #[cfg(any(feature = "calendar", feature = "people", test))]
    pub(in super::super) fn take_popup(&mut self) -> Option<Popup> {
        self.pending.take()
    }
}

impl Deref for Menu {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.button
    }
}
