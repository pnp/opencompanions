//! Golden renders: the approved visual design, frozen. Every offscreen
//! render in the UI tests is compared with `tests/golden/<name>.png`
//! (synthetic fixtures, fixed clock). Updating a golden needs maintainer
//! approval recorded in `docs/visual-changes.md`;
//! `scripts/update-goldens.ps1` refuses to run without that record.

use core::ffi::c_void;
use core::ptr;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Globalization::IsValidLocaleName;
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows_sys::Win32::UI::Shell::{ASSOCF_NONE, ASSOCSTR_DEFAULTICON, AssocQueryStringW};
use windows_sys::core::GUID;

/// The locale and Windows time zone every golden is rendered in. The
/// harness pins both on any machine.
pub const LOCALE: &str = "nb-NO";
pub const ZONE: &str = "Central European Standard Time";

/// The extensions whose shell icons the Files renders draw.
const ICON_EXTENSIONS: [&str; 14] = [
    ".docx", ".xlsx", ".pptx", ".pdf", ".png", ".jpg", ".exe", ".txt", ".zip", ".one", ".xml",
    ".csv", ".mp4", ".vsdx",
];
/// The font files the canvas draws with.
const FONT_FILES: [&str; 4] = [
    "SegUIVar.ttf",
    "SegoeIcons.ttf",
    "segoeui.ttf",
    "seguisb.ttf",
];

/// A colour channel may differ by this much (rendering noise on another
/// driver; on the recording machine renders are bit-exact)...
const CHANNEL_TOLERANCE: u8 = 4;
/// ...and no pixel may differ by more.
const PIXEL_TOLERANCE: usize = 0;

/// `CLSID_WICImagingFactory` (wincodec.h).
const CLSID_WIC_IMAGING_FACTORY: GUID = GUID::from_u128(0xcaca_f262_9370_4615_a13b_9f55_39da_4c0a);
/// `IID_IWICImagingFactory` (wincodec.h).
const IID_WIC_IMAGING_FACTORY: GUID = GUID::from_u128(0xec5e_c8a9_c395_4314_9c77_54d7_a935_ff70);
/// `GUID_WICPixelFormat32bppBGR` (wincodec.h).
const GUID_PIXEL_FORMAT_BGR: GUID = GUID::from_u128(0x6fdd_c324_4e03_4bfe_b185_3d77_768d_c90e);
/// `GENERIC_READ`.
const GENERIC_READ: u32 = 0x8000_0000;

/// The golden directory.
pub fn directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
}

/// Fails with a clear message when Windows does not know [`LOCALE`]; the
/// UI tests then pin it, with [`ZONE`], for the app's regional formats,
/// text rules and zone conversions (test builds only).
pub fn locale_name() -> &'static [u16] {
    static NAME: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let name: Vec<u16> = LOCALE.encode_utf16().chain(Some(0)).collect();
        // SAFETY: The name is NUL-terminated.
        assert!(
            unsafe { IsValidLocaleName(name.as_ptr()) } != 0,
            "golden renders need the {LOCALE} locale, which this Windows does not know"
        );
        name
    })
}

/// What the renders take from this machine and the harness cannot pin:
/// the canvas fonts and the shell's file-type icons, each as a hash (no
/// paths are stored).
fn machine_inputs() -> Vec<(String, u64)> {
    // FNV-1a: a fixed hash, stable across toolchains (unlike `DefaultHasher`).
    let hash = |bytes: &[u8]| {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |value, byte| {
            (value ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        })
    };
    let fonts = Path::new(&std::env::var_os("WINDIR").unwrap_or_default()).join("Fonts");
    let mut inputs = Vec::new();
    for font in FONT_FILES {
        let length = std::fs::metadata(fonts.join(font)).map_or(0, |meta| meta.len());
        inputs.push((format!("font {font}"), hash(&length.to_le_bytes())));
    }
    for extension in ICON_EXTENSIONS {
        let name: Vec<u16> = extension.encode_utf16().chain(Some(0)).collect();
        let mut buffer = [0_u16; 1024];
        let mut length = 1024_u32;
        // SAFETY: The name is NUL-terminated; the buffer and its length are
        // writable for the call.
        let status = unsafe {
            AssocQueryStringW(
                ASSOCF_NONE,
                ASSOCSTR_DEFAULTICON,
                name.as_ptr(),
                ptr::null(),
                buffer.as_mut_ptr(),
                &raw mut length,
            )
        };
        let icon = if status >= 0 {
            let end = buffer.iter().position(|unit| *unit == 0).unwrap_or(0);
            String::from_utf16_lossy(&buffer[..end]).to_lowercase()
        } else {
            String::new()
        };
        inputs.push((format!("icon {extension}"), hash(icon.as_bytes())));
    }
    inputs
}

/// Checks that this machine's fonts and file-type icons are the ones the
/// goldens were recorded with (`tests/golden/machine.txt`), or records
/// them while updating. A difference fails every comparison with a message
/// naming it, instead of a pixel diff that would look like a regression.
pub fn machine_matches() -> Result<(), String> {
    static RESULT: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    RESULT
        .get_or_init(|| {
            let path = directory().join("machine.txt");
            let here = machine_inputs();
            if updating() {
                let mut text = String::new();
                for (name, hash) in &here {
                    use std::fmt::Write;
                    let _ = writeln!(text, "{name}\t{hash:016x}");
                }
                std::fs::write(&path, text).map_err(|error| error.to_string())?;
                return Ok(());
            }
            let recorded = std::fs::read_to_string(&path)
                .map_err(|_| String::from("tests/golden/machine.txt is missing"))?;
            let differing: Vec<&str> = here
                .iter()
                .filter(|(name, hash)| {
                    !recorded
                        .lines()
                        .any(|line| line == format!("{name}\t{hash:016x}"))
                })
                .map(|(name, _)| name.as_str())
                .collect();
            if differing.is_empty() {
                Ok(())
            } else {
                Err(format!(
                    "golden renders can't be compared on this machine: {} differ from the \
                     machine that recorded them. The harness pins the locale ({LOCALE}), the \
                     time zone ({ZONE}) and the clock; fonts and shell file-type icons come \
                     from Windows.                      Re-recording needs maintainer approval (scripts/update-goldens.ps1); \
                     OPENCOMPANION_SKIP_GOLDENS=1 runs behavior tests without visual parity",
                    differing.join(", ")
                ))
            }
        })
        .clone()
}

/// `OPENCOMPANION_GOLDEN_UPDATE` set: renders are written as new goldens
/// instead of compared (only through `scripts/update-goldens.ps1`).
pub fn updating() -> bool {
    std::env::var_os("OPENCOMPANION_GOLDEN_UPDATE").is_some()
}

/// Hosted runners can exercise UI behavior without claiming pixel parity
/// with the recording machine. Strict comparisons remain the default.
pub fn comparing() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        let enabled = std::env::var("OPENCOMPANION_SKIP_GOLDENS").as_deref() != Ok("1");
        if !enabled {
            eprintln!(
                "SKIPPED rendered-pixel comparisons: OPENCOMPANION_SKIP_GOLDENS=1; \
                 UI behavior and the pixel comparator's own tests still run."
            );
        }
        enabled
    })
}

/// Compares a render (`bgra`: rows of `width * 4` bytes, alpha ignored)
/// with its golden. Errors describe a missing or unreadable golden, a size
/// change, or more than [`PIXEL_TOLERANCE`] pixels differing by more than
/// [`CHANNEL_TOLERANCE`].
pub fn compare(name: &str, width: u32, height: u32, bgra: &[u8]) -> Result<(), String> {
    let path = directory().join(format!("{name}.png"));
    if !path.exists() {
        return Err(format!(
            "no golden for {name}: a new screen needs maintainer approval \
             (docs/visual-changes.md), then scripts/update-goldens.ps1"
        ));
    }
    let (golden_width, golden_height, golden) =
        decode(&path).ok_or_else(|| format!("golden {name} could not be decoded"))?;
    if (golden_width, golden_height) != (width, height) {
        return Err(format!(
            "{name}: size {width}x{height}, golden {golden_width}x{golden_height}"
        ));
    }
    let mut differing = 0_usize;
    let mut first = None;
    for (index, (actual, expected)) in bgra.chunks_exact(4).zip(golden.chunks_exact(4)).enumerate()
    {
        if (0..3).any(|channel| actual[channel].abs_diff(expected[channel]) > CHANNEL_TOLERANCE) {
            differing += 1;
            first.get_or_insert(index);
        }
    }
    if differing > PIXEL_TOLERANCE {
        let index = first.unwrap_or_default();
        let width = usize::try_from(width).unwrap_or(1);
        return Err(format!(
            "{name}: {differing} pixels differ from the golden (first at x={}, y={}); \
             the visual design is frozen (AGENTS.md section 2)",
            index % width,
            index / width
        ));
    }
    Ok(())
}

/// A COM object: a pointer to its table of function pointers.
#[repr(C)]
struct Object {
    vtable: *const usize,
}

/// One owned COM reference, released on drop.
struct Owned(*mut Object);

impl Owned {
    fn new(object: *mut c_void, status: i32) -> Option<Self> {
        (status >= 0 && !object.is_null()).then(|| Self(object.cast()))
    }

    /// Slot `index` of this object's vtable.
    fn slot(&self, index: usize) -> usize {
        // SAFETY: The object is live and every index read is a slot of the
        // documented interface it was created as.
        unsafe { *(*self.0).vtable.add(index) }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: `IUnknown::Release` (slot 2) of the reference this owns.
        unsafe {
            let release: unsafe extern "system" fn(*mut Object) -> u32 =
                core::mem::transmute(self.slot(2));
            release(self.0);
        }
    }
}

/// Decodes a PNG with the system's WIC decoder into 32-bit BGR rows.
pub fn decode(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    let wide: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: Initializes COM on this test thread; a repeated call (or an
    // apartment chosen earlier) is harmless for this use.
    unsafe { CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    let mut object = ptr::null_mut();
    // SAFETY: Documented CLSID/IID of an in-process server; the out pointer
    // receives one owned reference on success.
    let status = unsafe {
        CoCreateInstance(
            &CLSID_WIC_IMAGING_FACTORY,
            ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_WIC_IMAGING_FACTORY,
            &raw mut object,
        )
    };
    let factory = Owned::new(object, status)?;
    let mut decoder = ptr::null_mut();
    // SAFETY: `IWICImagingFactory::CreateDecoderFromFilename` (slot 3) with
    // a NUL-terminated path, no vendor, read access, metadata on demand.
    let status = unsafe {
        let create: unsafe extern "system" fn(
            *mut Object,
            *const u16,
            *const GUID,
            u32,
            u32,
            *mut *mut c_void,
        ) -> i32 = core::mem::transmute(factory.slot(3));
        create(
            factory.0,
            wide.as_ptr(),
            ptr::null(),
            GENERIC_READ,
            0,
            &raw mut decoder,
        )
    };
    let decoder = Owned::new(decoder, status)?;
    let mut frame = ptr::null_mut();
    // SAFETY: `IWICBitmapDecoder::GetFrame` (slot 13): frame 0 of a PNG.
    let status = unsafe {
        let get: unsafe extern "system" fn(*mut Object, u32, *mut *mut c_void) -> i32 =
            core::mem::transmute(decoder.slot(13));
        get(decoder.0, 0, &raw mut frame)
    };
    let frame = Owned::new(frame, status)?;
    let mut converter = ptr::null_mut();
    // SAFETY: `IWICImagingFactory::CreateFormatConverter` (slot 10).
    let status = unsafe {
        let create: unsafe extern "system" fn(*mut Object, *mut *mut c_void) -> i32 =
            core::mem::transmute(factory.slot(10));
        create(factory.0, &raw mut converter)
    };
    let converter = Owned::new(converter, status)?;
    // SAFETY: `IWICFormatConverter::Initialize` (slot 8) from the live
    // frame to 32-bit BGR: no palette, no dithering, alpha threshold 0.
    let status = unsafe {
        let initialize: unsafe extern "system" fn(
            *mut Object,
            *mut Object,
            *const GUID,
            u32,
            *mut c_void,
            f64,
            u32,
        ) -> i32 = core::mem::transmute(converter.slot(8));
        initialize(
            converter.0,
            frame.0,
            &GUID_PIXEL_FORMAT_BGR,
            0,
            ptr::null_mut(),
            0.0,
            0,
        )
    };
    if status < 0 {
        return None;
    }
    let (mut width, mut height) = (0_u32, 0_u32);
    // SAFETY: `IWICBitmapSource::GetSize` (slot 3) into two locals.
    let status = unsafe {
        let size: unsafe extern "system" fn(*mut Object, *mut u32, *mut u32) -> i32 =
            core::mem::transmute(converter.slot(3));
        size(converter.0, &raw mut width, &raw mut height)
    };
    if status < 0 {
        return None;
    }
    let stride = width.checked_mul(4)?;
    let size = stride.checked_mul(height)?;
    let mut pixels = vec![0_u8; usize::try_from(size).ok()?];
    // SAFETY: `IWICBitmapSource::CopyPixels` (slot 7) of the whole image
    // into a buffer of exactly `stride * height` bytes.
    let status = unsafe {
        let copy: unsafe extern "system" fn(*mut Object, *const c_void, u32, u32, *mut u8) -> i32 =
            core::mem::transmute(converter.slot(7));
        copy(converter.0, ptr::null(), stride, size, pixels.as_mut_ptr())
    };
    (status >= 0).then_some((width, height, pixels))
}
