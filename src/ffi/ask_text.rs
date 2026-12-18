#![allow(unsafe_code)]
//! Read-only OS rich text. Only our generated RTF reaches its parser.

use super::{
    chrome::{Child, Error, colorref},
    palette::palette,
    window::Theme,
};
use core::{mem::size_of, ptr};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE, HWND},
    System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    UI::WindowsAndMessaging::{
        ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, LWA_ALPHA, SendMessageW,
        SetLayeredWindowAttributes, SetWindowTextW, WS_EX_LAYERED, WS_TABSTOP, WS_VSCROLL,
    },
};

struct Library(HMODULE);

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: This owns one successful LoadLibraryExW reference.
        unsafe { FreeLibrary(self.0) };
    }
}

pub(super) struct RichText {
    pub(super) control: Child,
    _library: Library,
}

// Richedit.h: windows-sys does not expose this message-only interface.
const EM_SETBKGNDCOLOR: u32 = 0x400 + 67;
const EM_SETCHARFORMAT: u32 = 0x400 + 68;
const EM_AUTOURLDETECT: u32 = 0x400 + 91;
const EM_SETTEXTEX: u32 = 0x400 + 97;

#[repr(C)]
struct SetText {
    flags: u32,
    codepage: u32,
}

#[repr(C)]
#[derive(Default)]
struct CharacterFormat {
    size: u32,
    mask: u32,
    effects: u32,
    height: i32,
    offset: i32,
    color: u32,
    charset: u8,
    family: u8,
    face: [u16; 32],
}

impl RichText {
    pub(super) fn new(parent: HWND, id: usize) -> Result<Self, Error> {
        // SAFETY: Load only the OS component from System32, not a package/search-path DLL.
        let module = unsafe {
            LoadLibraryExW(
                windows_sys::w!("Msftedit.dll"),
                ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return Err(Error::Window);
        }
        let library = Library(module);
        let control = Child::create(
            parent,
            windows_sys::w!("RICHEDIT50W"),
            "",
            WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY) as u32,
            id,
            WS_EX_LAYERED,
        )?;
        let view = Self {
            control,
            _library: library,
        };
        // SAFETY: This thread owns the live layered control; URL detection is explicitly off.
        unsafe {
            if SetLayeredWindowAttributes(view.control.0, 0, 255, LWA_ALPHA) == 0 {
                return Err(Error::Window);
            }
            SendMessageW(view.control.0, EM_AUTOURLDETECT, 0, 0);
        }
        Ok(view)
    }

    pub(super) fn set(
        &self,
        source: &str,
        width: u32,
    ) -> Result<alloc::vec::Vec<companion::ask::sources::Source>, Error> {
        if source.is_empty() {
            // SAFETY: An explicit native clear needs no RTF document or parser.
            if unsafe { SetWindowTextW(self.control.0, windows_sys::w!("")) } == 0 {
                return Err(Error::Draw);
            }
            self.theme(super::window::read_theme().map_err(|_| Error::Draw)?)?;
            return Ok(alloc::vec::Vec::new());
        }
        let document = companion::ask::markdown::render(source, width).map_err(|_| Error::Draw)?;
        self.set_rtf(document.rtf)?;
        Ok(document.sources)
    }

    pub(super) fn set_plain(&self, value: &str) -> Result<(), Error> {
        self.set_rtf(companion::ask::markdown::literal(value).map_err(|_| Error::Draw)?)
    }

    fn set_rtf(&self, mut document: alloc::string::String) -> Result<(), Error> {
        document.push('\0');
        let options = SetText {
            flags: 0,
            codepage: 65001,
        };
        // SAFETY: Both inputs remain live through synchronous parsing; RTF is generated and escaped.
        let result = unsafe {
            SendMessageW(
                self.control.0,
                EM_SETTEXTEX,
                &raw const options as usize,
                document.as_ptr() as isize,
            )
        };
        if result != 1 {
            return Err(Error::Draw);
        }
        self.theme(super::window::read_theme().map_err(|_| Error::Draw)?)
    }

    pub(super) fn theme(&self, theme: Theme) -> Result<(), Error> {
        let colors = palette(theme);
        let format = CharacterFormat {
            size: u32::try_from(size_of::<CharacterFormat>()).map_err(|_| Error::Draw)?,
            mask: 0x4000_0000,
            effects: 0,
            height: 0,
            offset: 0,
            color: colorref(colors.text),
            charset: 0,
            family: 0,
            face: [0; 32],
        };
        // SAFETY: The control and synchronous format input belong to this UI thread.
        unsafe {
            SendMessageW(
                self.control.0,
                EM_SETBKGNDCOLOR,
                0,
                isize::try_from(colorref(colors.card)).map_err(|_| Error::Draw)?,
            );
            let result = SendMessageW(
                self.control.0,
                EM_SETCHARFORMAT,
                4,
                &raw const format as isize,
            );
            if result == 0 {
                return Err(Error::Draw);
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn fixture_first_word_is_bold(&self) -> Result<bool, Error> {
        let mut format = CharacterFormat {
            size: u32::try_from(size_of::<CharacterFormat>()).map_err(|_| Error::Draw)?,
            ..CharacterFormat::default()
        };
        // SAFETY: Selects a synthetic test word and reads its native character format.
        unsafe {
            SendMessageW(self.control.0, 0x00b1, 0, 5);
            if SendMessageW(self.control.0, 0x400 + 58, 1, &raw mut format as isize) == 0 {
                return Err(Error::Draw);
            }
        }
        Ok(format.effects & 1 != 0)
    }
}
