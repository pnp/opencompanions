//! An offscreen render target for the UI tests: a 32-bit DIB that Direct2D
//! draws into, with PNG output and the golden comparison.

use super::golden;
use core::ffi::c_void;
use core::mem::size_of;
use core::ptr;
use std::path::Path;
use std::sync::Mutex;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, HBITMAP, HDC, HGDIOBJ, SelectObject,
};

pub struct Surface {
    pub dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut c_void,
    pub width: i32,
    pub height: i32,
}

impl Surface {
    pub fn new(width: i32, height: i32) -> Self {
        // SAFETY: A null reference DC creates an independent memory DC.
        let dc = unsafe { CreateCompatibleDC(ptr::null_mut()) };
        assert!(!dc.is_null());
        let information = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: u32::try_from(size_of::<BITMAPINFOHEADER>()).unwrap(),
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..BITMAPINFOHEADER::default()
            },
            ..BITMAPINFO::default()
        };
        let mut pixels: *mut c_void = ptr::null_mut();
        // SAFETY: The DC and DIB description are valid and `pixels` is writable.
        let bitmap = unsafe {
            CreateDIBSection(
                dc,
                &raw const information,
                DIB_RGB_COLORS,
                &raw mut pixels,
                ptr::null_mut(),
                0,
            )
        };
        assert!(!bitmap.is_null() && !pixels.is_null());
        // SAFETY: The bitmap and DC are live and owned by this test.
        let previous = unsafe { SelectObject(dc, bitmap) };
        assert!(!previous.is_null());
        Self {
            dc,
            bitmap,
            previous,
            pixels,
            width,
            height,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        // SAFETY: The selected DIB owns width * height initialized pixels.
        unsafe {
            core::slice::from_raw_parts(
                self.pixels.cast::<u8>(),
                usize::try_from(self.width * self.height * 4).unwrap(),
            )
        }
    }

    /// Returns a COLORREF-style 0x00BBGGRR value.
    pub fn pixel(&self, x: i32, y: i32) -> u32 {
        let index = usize::try_from((y * self.width + x) * 4).unwrap();
        let pixel = &self.bytes()[index..index + 4];
        u32::from(pixel[2]) | (u32::from(pixel[1]) << 8) | (u32::from(pixel[0]) << 16)
    }

    pub fn contains_color(&self, color: u32, tolerance: u8) -> bool {
        let [red, green, blue, _] = color.to_le_bytes();
        self.bytes().chunks_exact(4).any(|pixel| {
            pixel[2].abs_diff(red) <= tolerance
                && pixel[1].abs_diff(green) <= tolerance
                && pixel[0].abs_diff(blue) <= tolerance
        })
    }

    /// Writes the render to `OPENCOMPANION_RENDER_DIR` when set and checks
    /// it against its golden (or records it, in golden update mode).
    pub fn record(&self, name: &str) {
        use std::hash::{Hash, Hasher};
        static SEEN: Mutex<Vec<(String, u64)>> = Mutex::new(Vec::new());
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.bytes().hash(&mut hasher);
        let hash = hasher.finish();
        {
            let mut seen = SEEN
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match seen.iter().find(|(known, _)| known == name) {
                Some((_, known)) => assert_eq!(
                    *known, hash,
                    "two different renders are named {name}: each golden needs its own name"
                ),
                None => seen.push((name.to_owned(), hash)),
            }
        }
        if let Some(directory) = std::env::var_os("OPENCOMPANION_RENDER_DIR") {
            self.write_png(&Path::new(&directory).join(format!("{name}.png")));
        }
        if golden::updating() {
            golden::machine_matches().unwrap();
            self.write_png(&golden::directory().join(format!("{name}.png")));
            return;
        }
        if !golden::comparing() {
            return;
        }
        golden::machine_matches().unwrap();
        let width = u32::try_from(self.width).unwrap();
        let height = u32::try_from(self.height).unwrap();
        if let Err(message) = golden::compare(name, width, height, self.bytes()) {
            let failed = Path::new(env!("CARGO_TARGET_TMPDIR")).join("golden-failures");
            std::fs::create_dir_all(&failed).unwrap();
            self.write_png(&failed.join(format!("{name}.png")));
            panic!("{message}; this render is in {}", failed.display());
        }
    }

    pub fn write_png(&self, path: &Path) {
        fn crc(data: &[u8]) -> u32 {
            let mut value = u32::MAX;
            for byte in data {
                value ^= u32::from(*byte);
                for _ in 0..8 {
                    value = if value & 1 == 0 {
                        value >> 1
                    } else {
                        (value >> 1) ^ 0xedb8_8320
                    };
                }
            }
            !value
        }
        let width = usize::try_from(self.width).unwrap();
        let mut raw = Vec::new();
        for row in self.bytes().chunks_exact(width * 4) {
            raw.push(0);
            for pixel in row.chunks_exact(4) {
                raw.extend([pixel[2], pixel[1], pixel[0]]);
            }
        }
        let mut zlib = vec![0x78, 0x01];
        let blocks: Vec<_> = raw.chunks(65_535).collect();
        for (index, block) in blocks.iter().enumerate() {
            let length = u16::try_from(block.len()).unwrap();
            zlib.push(u8::from(index + 1 == blocks.len()));
            zlib.extend(length.to_le_bytes());
            zlib.extend((!length).to_le_bytes());
            zlib.extend_from_slice(block);
        }
        let (mut a, mut b) = (1_u32, 0_u32);
        for byte in &raw {
            a = (a + u32::from(*byte)) % 65_521;
            b = (b + a) % 65_521;
        }
        zlib.extend(((b << 16) | a).to_be_bytes());
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |kind: &[u8], data: &[u8]| {
            png.extend(u32::try_from(data.len()).unwrap().to_be_bytes());
            let mut body = kind.to_vec();
            body.extend_from_slice(data);
            png.extend_from_slice(&body);
            png.extend(crc(&body).to_be_bytes());
        };
        let mut header = Vec::new();
        header.extend(self.width.to_be_bytes());
        header.extend(self.height.to_be_bytes());
        header.extend([8, 2, 0, 0, 0]);
        chunk(b"IHDR", &header);
        chunk(b"IDAT", &zlib);
        chunk(b"IEND", &[]);
        std::fs::write(path, png).unwrap();
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: These objects belong to the test and the original bitmap is
        // restored before the DIB and its memory DC are released.
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
