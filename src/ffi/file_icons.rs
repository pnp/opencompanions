#![allow(unsafe_code)]
//! Public Fluent file-type PNGs, fetched only for file types currently shown.
//! Requests are anonymous, fixed-host, HTTPS-only and never follow redirects.

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use windows_sys::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
    WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_OPTION_SECURE_PROTOCOLS,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
};

const BASE: &str = "/files/fabric-cdn-prod_20260917.001/assets/item-types/48/";
const MAX_BYTES: usize = crate::com::MAX_ENCODED;
const CHUNK: usize = 8192;
const PNG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

pub(super) const FILE_ICON_MESSAGE: u32 = 0x8024;
pub(super) const SHELL_ICON_MESSAGE: u32 = 0x8025;

pub(super) struct FileIconResult {
    pub asset: String,
    pub bytes: Option<Vec<u8>>,
}

pub(super) struct ShellIconResult {
    pub extension: String,
    pub image: Option<crate::com::Image>,
}

#[cfg(feature = "files")]
pub(super) fn menu_image(kind: companion::files::Kind) -> Option<crate::com::Image> {
    use companion::files::Kind;
    let asset = match kind {
        Kind::Word => "docx",
        Kind::Excel => "xlsx",
        Kind::PowerPoint => "pptx",
        Kind::Pdf => "pdf",
        Kind::Other => return None,
    };
    super::cache::read_public_icon(asset)
        .ok()
        .flatten()
        .filter(|bytes| valid_png(bytes))
        .and_then(|bytes| crate::com::decode(&bytes).ok())
        .or_else(|| super::list_ui::shell_icon(kind))
}

/// Both file views use the same bounded requests and public disk cache.
pub(super) fn request(
    list: &mut super::list_ui::ListUi,
    parent: windows_sys::Win32::Foundation::HWND,
) {
    use super::{chrome, list_ui, worker};
    for asset in list.file_icon_requests() {
        if !worker::start(parent, FILE_ICON_MESSAGE, 0, move || FileIconResult {
            bytes: load(&asset),
            asset,
        }) {
            chrome::diagnostic(c"OpenCompanion: file icon worker failed.".as_ptr().cast());
        }
    }
    loop {
        let requests = list.shell_icon_requests();
        if requests.is_empty() {
            break;
        }
        for extension in requests {
            let requested = extension.clone();
            if !worker::start(parent, SHELL_ICON_MESSAGE, 0, move || ShellIconResult {
                image: list_ui::associated_icon(&requested),
                extension: requested,
            }) {
                list.apply_shell_icon(&extension, None);
                chrome::diagnostic(c"OpenCompanion: shell icon worker failed.".as_ptr().cast());
            }
        }
    }
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Option<Self> {
        (!raw.is_null()).then_some(Self(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: This guard uniquely owns a live WinHTTP handle.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn is_asset(asset: &str) -> bool {
    !asset.is_empty()
        && asset.len() <= 32
        && asset
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

fn valid_png(bytes: &[u8]) -> bool {
    bytes.len() >= 24
        && bytes.len() <= MAX_BYTES
        && bytes.starts_with(PNG)
        && bytes.get(12..16) == Some(b"IHDR")
        && bytes[16..20] == 48_u32.to_be_bytes()
        && bytes[20..24] == 48_u32.to_be_bytes()
}

/// Returns a cached icon, or downloads and caches the fixed public CDN asset.
pub(super) fn load(asset: &str) -> Option<Vec<u8>> {
    if !is_asset(asset) {
        return None;
    }
    if let Ok(Some(bytes)) = super::cache::read_public_icon(asset) {
        if valid_png(&bytes) {
            return Some(bytes);
        }
    }
    let bytes = download(asset)?;
    if valid_png(&bytes) {
        let _ = super::cache::write_public_icon(asset, &bytes);
        Some(bytes)
    } else {
        None
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "One WinHTTP request, each handle checked in order"
)]
fn download(asset: &str) -> Option<Vec<u8>> {
    let agent = wide("OpenCompanion");
    // SAFETY: The user agent is NUL-terminated; automatic proxy discovery is
    // selected and the synchronous session has no inherited state.
    let session = Handle::new(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        )
    })?;
    // SAFETY: The live session receives bounded resolve/connect/send/receive
    // timeouts, in milliseconds.
    if unsafe { WinHttpSetTimeouts(session.0, 5_000, 5_000, 5_000, 5_000) } == 0 {
        return None;
    }
    let protocols = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
    // SAFETY: The live session receives a four-byte protocol value.
    if unsafe {
        WinHttpSetOption(
            session.0,
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            (&raw const protocols).cast(),
            4,
        )
    } == 0
    {
        return None;
    }
    // Keep the hostname bounded in the binary as well as in the request.
    let host = windows_sys::w!("\0res.cdn.office.net");
    // SAFETY: Skipping the first NUL leaves a static NUL-terminated hostname.
    let connection = Handle::new(unsafe {
        WinHttpConnect(session.0, host.add(1), INTERNET_DEFAULT_HTTPS_PORT, 0)
    })?;
    let mut name = alloc::string::String::from(BASE);
    name.push_str(asset);
    name.push_str(".png");
    let path = wide(&name);
    let verb = wide("GET");
    // SAFETY: The live connection and NUL-terminated request strings remain
    // valid for the duration of the synchronous call.
    let request = Handle::new(unsafe {
        WinHttpOpenRequest(
            connection.0,
            verb.as_ptr(),
            path.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    })?;
    let redirects = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    // SAFETY: Redirects are disabled both through the explicit policy and
    // the feature flag; no cookies or credentials are attached.
    if unsafe {
        WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&raw const redirects).cast(),
            4,
        )
    } == 0
    {
        return None;
    }
    let disabled = windows_sys::Win32::Networking::WinHttp::WINHTTP_DISABLE_COOKIES
        | windows_sys::Win32::Networking::WinHttp::WINHTTP_DISABLE_REDIRECTS;
    // SAFETY: The request receives a four-byte feature mask.
    if unsafe {
        WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&raw const disabled).cast(),
            4,
        )
    } == 0
    {
        return None;
    }
    // SAFETY: No custom headers or body are needed for a public PNG GET.
    if unsafe { WinHttpSendRequest(request.0, ptr::null(), 0, ptr::null(), 0, 0, 0) } == 0 {
        return None;
    }
    // SAFETY: The request has been sent; no async completion data is used.
    if unsafe { WinHttpReceiveResponse(request.0, ptr::null_mut()) } == 0 {
        return None;
    }
    let mut status = 0_u32;
    let mut status_bytes = 4_u32;
    // SAFETY: The status query writes one u32 into a four-byte local.
    if unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&raw mut status).cast(),
            &raw mut status_bytes,
            ptr::null_mut(),
        )
    } == 0
        || status != 200
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(CHUNK);
    loop {
        let count = (MAX_BYTES - bytes.len() + 1).min(CHUNK);
        let mut chunk = [0_u8; CHUNK];
        let mut read = 0_u32;
        // SAFETY: The request is live, and the chunk has `count` writable
        // bytes; the API writes the initialized byte count to `read`.
        if unsafe {
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                u32::try_from(count).ok()?,
                &raw mut read,
            )
        } == 0
        {
            return None;
        }
        let read = usize::try_from(read).ok()?;
        if read == 0 {
            return valid_png(&bytes).then_some(bytes);
        }
        if read > count || read > MAX_BYTES - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
}
