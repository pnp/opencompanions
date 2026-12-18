//! Raster images for the canvas. The Windows Imaging Component decodes
//! photos (JPEG, PNG from Microsoft Graph) and shell icons into
//! premultiplied BGRA pixels; the canvas draws them as Direct2D bitmaps,
//! square or clipped to a circle. Decoding needs COM on the calling thread
//! (the UI thread initializes it).
//!
//! Untrusted bytes go only to the system decoder, bounded in size; the
//! decoded image is bounded in width and height before any pixel is copied.

use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use windows_sys::Win32::UI::WindowsAndMessaging::HICON;
use windows_sys::core::GUID;

use super::ComPtr;

/// The largest encoded image accepted (Graph photos are a few KB).
pub const MAX_ENCODED: usize = 64 * 1024;
/// The largest decoded side, in pixels (photos 48 or 96, icons up to 256).
pub const MAX_SIDE: u32 = 256;

/// Decoded pixels: premultiplied BGRA, rows of `width * 4` bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// `CLSID_WICImagingFactory` (wincodec.h).
const CLSID_WIC_IMAGING_FACTORY: GUID = GUID::from_u128(0xcaca_f262_9370_4615_a13b_9f55_39da_4c0a);
/// `IID_IWICImagingFactory` (wincodec.h).
const IID_WIC_IMAGING_FACTORY: GUID = GUID::from_u128(0xec5e_c8a9_c395_4314_9c77_54d7_a935_ff70);
/// `GUID_WICPixelFormat32bppPBGRA` (wincodec.h).
const GUID_PIXEL_FORMAT_PBGRA: GUID = GUID::from_u128(0x6fdd_c324_4e03_4bfe_b185_3d77_768d_c910);

#[repr(C)]
struct Factory {
    vtable: *const FactoryVtable,
}

/// `IWICImagingFactory`, only the slots used.
#[repr(C)]
struct FactoryVtable {
    unknown_and_from_filename: [usize; 4],
    create_decoder_from_stream: unsafe extern "system" fn(
        *mut Factory,
        *mut Stream,
        *const GUID,
        u32,
        *mut *mut Decoder,
    ) -> i32,
    unused_before_converter: [usize; 5],
    create_format_converter: unsafe extern "system" fn(*mut Factory, *mut *mut Converter) -> i32,
    unused_before_stream: [usize; 3],
    create_stream: unsafe extern "system" fn(*mut Factory, *mut *mut Stream) -> i32,
    unused_before_icon: [usize; 7],
    create_bitmap_from_hicon:
        unsafe extern "system" fn(*mut Factory, HICON, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct Stream {
    vtable: *const StreamVtable,
}

/// `IWICStream` (after `IStream`), only `InitializeFromMemory`.
#[repr(C)]
struct StreamVtable {
    unknown_and_stream: [usize; 16],
    initialize_from_memory: unsafe extern "system" fn(*mut Stream, *mut u8, u32) -> i32,
}

#[repr(C)]
struct Decoder {
    vtable: *const DecoderVtable,
}

/// `IWICBitmapDecoder`, only `GetFrame`.
#[repr(C)]
struct DecoderVtable {
    unknown_and_unused: [usize; 13],
    get_frame: unsafe extern "system" fn(*mut Decoder, u32, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct Converter {
    vtable: *const ConverterVtable,
}

/// `IWICFormatConverter` (an `IWICBitmapSource`), only the slots used.
#[repr(C)]
struct ConverterVtable {
    unknown: [usize; 3],
    get_size: unsafe extern "system" fn(*mut Converter, *mut u32, *mut u32) -> i32,
    unused_before_copy: [usize; 3],
    copy_pixels: unsafe extern "system" fn(*mut Converter, *const c_void, u32, u32, *mut u8) -> i32,
    initialize: unsafe extern "system" fn(
        *mut Converter,
        *mut c_void,
        *const GUID,
        u32,
        *mut c_void,
        f64,
        u32,
    ) -> i32,
}

/// A failed decode; the caller shows its fallback (initials, glyph).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Undecodable;

fn factory() -> Result<ComPtr<Factory>, Undecodable> {
    let mut object = ptr::null_mut();
    // SAFETY: Documented CLSID/IID of an in-process server; COM is
    // initialized on this thread; the out pointer receives one owned
    // reference on success.
    let status = unsafe {
        windows_sys::Win32::System::Com::CoCreateInstance(
            &CLSID_WIC_IMAGING_FACTORY,
            ptr::null_mut(),
            windows_sys::Win32::System::Com::CLSCTX_INPROC_SERVER,
            &IID_WIC_IMAGING_FACTORY,
            &raw mut object,
        )
    };
    ComPtr::from_created(object.cast::<Factory>(), status, super::Error::Draw)
        .map_err(|_| Undecodable)
}

/// Decodes a JPEG or PNG (any format the system decoder knows) into
/// premultiplied BGRA.
///
/// # Errors
///
/// Fails for empty, oversized, malformed or too large images.
pub fn decode(bytes: &[u8]) -> Result<Image, Undecodable> {
    if bytes.is_empty() || bytes.len() > MAX_ENCODED {
        return Err(Undecodable);
    }
    let length = u32::try_from(bytes.len()).map_err(|_| Undecodable)?;
    let factory = factory()?;
    let mut stream = ptr::null_mut();
    // SAFETY: The factory is live; the out pointer receives one owned
    // reference on success.
    let status =
        unsafe { ((*(*factory.as_ptr()).vtable).create_stream)(factory.as_ptr(), &raw mut stream) };
    let stream =
        ComPtr::from_created(stream, status, super::Error::Draw).map_err(|_| Undecodable)?;
    // SAFETY: The stream only reads the buffer (the API takes a mutable
    // pointer but never writes through it); the buffer outlives the stream,
    // the decoder and the frame, which are all released before return.
    let status = unsafe {
        ((*(*stream.as_ptr()).vtable).initialize_from_memory)(
            stream.as_ptr(),
            bytes.as_ptr().cast_mut(),
            length,
        )
    };
    if status < 0 {
        return Err(Undecodable);
    }
    let mut decoder = ptr::null_mut();
    // SAFETY: Live factory and stream; no preferred vendor (null);
    // WICDecodeMetadataCacheOnDemand is 0.
    let status = unsafe {
        ((*(*factory.as_ptr()).vtable).create_decoder_from_stream)(
            factory.as_ptr(),
            stream.as_ptr(),
            ptr::null(),
            0,
            &raw mut decoder,
        )
    };
    let decoder =
        ComPtr::from_created(decoder, status, super::Error::Draw).map_err(|_| Undecodable)?;
    let mut frame = ptr::null_mut();
    // SAFETY: The decoder is live; frame 0 exists for every still image.
    let status =
        unsafe { ((*(*decoder.as_ptr()).vtable).get_frame)(decoder.as_ptr(), 0, &raw mut frame) };
    let frame = ComPtr::from_created(frame, status, super::Error::Draw).map_err(|_| Undecodable)?;
    convert(&factory, frame.as_ptr())
}

/// Converts a shell icon (the caller keeps and destroys it) into
/// premultiplied BGRA.
///
/// # Errors
///
/// Fails when the icon cannot be read or is too large.
pub fn from_icon(icon: HICON) -> Result<Image, Undecodable> {
    if icon.is_null() {
        return Err(Undecodable);
    }
    let factory = factory()?;
    let mut bitmap = ptr::null_mut();
    // SAFETY: Live factory; the icon handle is valid for the call and is
    // copied, not owned, by the bitmap.
    let status = unsafe {
        ((*(*factory.as_ptr()).vtable).create_bitmap_from_hicon)(
            factory.as_ptr(),
            icon,
            &raw mut bitmap,
        )
    };
    let bitmap = ComPtr::from_created(bitmap.cast::<super::Unknown>(), status, super::Error::Draw)
        .map_err(|_| Undecodable)?;
    convert(&factory, bitmap.as_ptr().cast())
}

/// Copies any WIC bitmap source as premultiplied BGRA.
fn convert(factory: &ComPtr<Factory>, source: *mut c_void) -> Result<Image, Undecodable> {
    let mut converter = ptr::null_mut();
    // SAFETY: The factory is live; the out pointer receives one owned
    // reference on success.
    let status = unsafe {
        ((*(*factory.as_ptr()).vtable).create_format_converter)(
            factory.as_ptr(),
            &raw mut converter,
        )
    };
    let converter =
        ComPtr::from_created(converter, status, super::Error::Draw).map_err(|_| Undecodable)?;
    let this = converter.as_ptr();
    // SAFETY: `source` is a live IWICBitmapSource owned by the caller for
    // this call; no palette (null), no dithering (0), custom palette type
    // (0), alpha threshold 0.
    let status = unsafe {
        ((*(*this).vtable).initialize)(
            this,
            source,
            &GUID_PIXEL_FORMAT_PBGRA,
            0,
            ptr::null_mut(),
            0.0,
            0,
        )
    };
    if status < 0 {
        return Err(Undecodable);
    }
    let (mut width, mut height) = (0, 0);
    // SAFETY: The converter is initialized; both outputs are locals.
    let status = unsafe { ((*(*this).vtable).get_size)(this, &raw mut width, &raw mut height) };
    if status < 0 || width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(Undecodable);
    }
    let stride = width.checked_mul(4).ok_or(Undecodable)?;
    let size = stride.checked_mul(height).ok_or(Undecodable)?;
    let mut pixels = alloc::vec![0_u8; usize::try_from(size).map_err(|_| Undecodable)?];
    // SAFETY: The buffer holds exactly `stride * height` bytes, the size
    // passed; a null rectangle copies the whole image.
    let status = unsafe {
        ((*(*this).vtable).copy_pixels)(this, ptr::null(), stride, size, pixels.as_mut_ptr())
    };
    if status < 0 {
        return Err(Undecodable);
    }
    Ok(Image {
        width,
        height,
        pixels,
    })
}
