use super::App;

pub(super) const fn app_id_for(app: App, development: bool) -> &'static [u16] {
    const CALENDAR: [u16; 27] = utf16(b"PnP.OpenCompanion.Calendar\0");
    const FILES: [u16; 24] = utf16(b"PnP.OpenCompanion.Files\0");
    const PEOPLE: [u16; 25] = utf16(b"PnP.OpenCompanion.People\0");
    const ASK: [u16; 22] = utf16(b"PnP.OpenCompanion.Ask\0");
    const CALENDAR_DEV: [u16; 39] = utf16(b"PnP.OpenCompanion.Calendar.Development\0");
    const FILES_DEV: [u16; 36] = utf16(b"PnP.OpenCompanion.Files.Development\0");
    const PEOPLE_DEV: [u16; 37] = utf16(b"PnP.OpenCompanion.People.Development\0");
    const ASK_DEV: [u16; 34] = utf16(b"PnP.OpenCompanion.Ask.Development\0");
    match (app, development) {
        (App::Calendar, false) => &CALENDAR,
        (App::Files, false) => &FILES,
        (App::People, false) => &PEOPLE,
        (App::Ask, false) => &ASK,
        (App::Calendar, true) => &CALENDAR_DEV,
        (App::Files, true) => &FILES_DEV,
        (App::People, true) => &PEOPLE_DEV,
        (App::Ask, true) => &ASK_DEV,
    }
}

pub(super) const fn shortcut_name_for(app: App, development: bool) -> &'static [u16] {
    const CALENDAR: [u16; 28] = utf16(b"\\OpenCompanion Calendar.lnk\0");
    const FILES: [u16; 25] = utf16(b"\\OpenCompanion Files.lnk\0");
    const PEOPLE: [u16; 26] = utf16(b"\\OpenCompanion People.lnk\0");
    const ASK: [u16; 23] = utf16(b"\\OpenCompanion Ask.lnk\0");
    const CALENDAR_DEV: [u16; 42] = utf16(b"\\OpenCompanion Calendar (Development).lnk\0");
    const FILES_DEV: [u16; 39] = utf16(b"\\OpenCompanion Files (Development).lnk\0");
    const PEOPLE_DEV: [u16; 40] = utf16(b"\\OpenCompanion People (Development).lnk\0");
    const ASK_DEV: [u16; 37] = utf16(b"\\OpenCompanion Ask (Development).lnk\0");
    match (app, development) {
        (App::Calendar, false) => &CALENDAR,
        (App::Files, false) => &FILES,
        (App::People, false) => &PEOPLE,
        (App::Ask, false) => &ASK,
        (App::Calendar, true) => &CALENDAR_DEV,
        (App::Files, true) => &FILES_DEV,
        (App::People, true) => &PEOPLE_DEV,
        (App::Ask, true) => &ASK_DEV,
    }
}

pub(super) const fn utf16<const N: usize>(text: &[u8; N]) -> [u16; N] {
    let mut wide = [0; N];
    let mut index = 0;
    while index < N {
        wide[index] = text[index] as u16;
        index += 1;
    }
    wide
}
