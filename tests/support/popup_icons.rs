use super::*;
use windows_sys::Win32::Graphics::Gdi::{BITMAP, GetObjectW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMenuItemCount, GetMenuItemInfoW, MFS_CHECKED, MFS_DISABLED, MFT_OWNERDRAW, MIIM_FTYPE,
    MIIM_ID, MIIM_STATE, MIIM_STRING,
};

fn image() -> crate::com::Image {
    crate::com::Image {
        width: 2,
        height: 2,
        pixels: vec![0, 0, 128, 128, 0, 255, 0, 255, 255, 0, 0, 255, 0, 0, 0, 0],
    }
}

fn item(menu: &Menu, command: u32) -> (MENUITEMINFOW, String) {
    let mut label = [0_u16; 64];
    let mut info = MENUITEMINFOW {
        cbSize: u32::try_from(core::mem::size_of::<MENUITEMINFOW>()).unwrap(),
        fMask: MIIM_BITMAP | MIIM_ID | MIIM_STATE | MIIM_STRING | MIIM_FTYPE,
        dwTypeData: label.as_mut_ptr(),
        cch: u32::try_from(label.len()).unwrap(),
        ..Default::default()
    };
    assert_ne!(
        unsafe { GetMenuItemInfoW(menu.0, command, 0, &raw mut info) },
        0
    );
    let text = String::from_utf16_lossy(&label[..usize::try_from(info.cch).unwrap()]);
    (info, text)
}

#[test]
fn type_popup_icons_keep_native_labels_selection_and_scaled_alpha_pixels() {
    let entries = [
        (20, "Word", true),
        (0x15 | CHECKED, "Excel", true),
        (22, "PowerPoint", false),
        (23, "PDF", true),
    ];
    for side in [16, 20, 24, 32, 48] {
        let icons = filter_icons(&entries, side, |_| Some(image()));
        let menu = Menu::new(&entries, &icons).unwrap();
        assert_eq!(unsafe { GetMenuItemCount(menu.0) }, 4);
        for (command, label, _) in entries {
            let (info, text) = item(&menu, command & !CHECKED);
            assert_eq!(text, label);
            assert_eq!(info.wID, command & !CHECKED);
            assert_eq!(info.fType & MFT_OWNERDRAW, 0, "retain native accessibility");
            assert_eq!(info.fState & MFS_CHECKED != 0, command & CHECKED != 0);
            assert_eq!(info.fState & MFS_DISABLED != 0, label == "PowerPoint");
            assert!(!info.hbmpItem.is_null());
            let mut bitmap = BITMAP::default();
            assert_ne!(
                unsafe {
                    GetObjectW(
                        info.hbmpItem,
                        i32::try_from(core::mem::size_of::<BITMAP>()).unwrap(),
                        (&raw mut bitmap).cast(),
                    )
                },
                0
            );
            assert_eq!((bitmap.bmWidth, bitmap.bmHeight), (side, side));
            let pixels = unsafe {
                core::slice::from_raw_parts(
                    bitmap.bmBits.cast::<u8>(),
                    usize::try_from(side * side * 4).unwrap(),
                )
            };
            assert_eq!(&pixels[..4], &[0, 0, 128, 128]);
            assert_eq!(&pixels[pixels.len() - 4..], &[0, 0, 0, 0]);
        }
    }
}

#[test]
fn type_popup_missing_or_invalid_icons_leave_all_commands_usable() {
    let entries = [
        (20, "Word", true),
        (0x15 | CHECKED, "Excel", true),
        (10, "Created", true),
    ];
    let mut requested = Vec::new();
    let icons = filter_icons(&entries, 16, |kind| {
        requested.push(kind);
        match kind {
            companion::files::Kind::Word => None,
            _ => Some(crate::com::Image {
                pixels: Vec::new(),
                ..image()
            }),
        }
    });
    assert_eq!(
        requested,
        [companion::files::Kind::Word, companion::files::Kind::Excel]
    );
    assert!(icons.is_empty());
    let menu = Menu::new(&entries, &icons).unwrap();
    assert_eq!(unsafe { GetMenuItemCount(menu.0) }, 3);
    for (command, label, _) in entries {
        let (info, text) = item(&menu, command & !CHECKED);
        assert_eq!(text, label);
        assert!(info.hbmpItem.is_null());
        assert_eq!(info.fState & MFS_DISABLED, 0);
    }
    assert_ne!(item(&menu, 21).0.fState & MFS_CHECKED, 0);
}
