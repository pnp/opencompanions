#![allow(unsafe_code)]

use core::alloc::{GlobalAlloc, Layout};
use core::mem::size_of;
use core::ptr::{self, null_mut};
#[cfg(debug_assertions)]
use windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringA;
use windows_sys::Win32::System::Memory::{GetProcessHeap, HeapAlloc, HeapFree};

struct ProcessHeap;

#[cfg_attr(not(test), global_allocator)]
static ALLOCATOR: ProcessHeap = ProcessHeap;

// SAFETY: Each allocation stores the original process-heap pointer immediately
// before an aligned result; deallocation retrieves and frees that same pointer.
unsafe impl GlobalAlloc for ProcessHeap {
    #[expect(
        clippy::cast_ptr_alignment,
        reason = "The aligned allocation leaves a pointer-aligned header"
    )]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let header = size_of::<*mut u8>();
        let Some(extra) = (layout.align() - 1).checked_add(header) else {
            return null_mut();
        };
        let Some(size) = layout.size().max(1).checked_add(extra) else {
            return null_mut();
        };

        // SAFETY: GetProcessHeap takes no arguments; HeapAlloc receives a valid
        // process heap and a checked nonzero size.
        let heap = unsafe { GetProcessHeap() };
        if heap.is_null() {
            return null_mut();
        }
        // SAFETY: `heap` is the current process heap and `size` was checked.
        let raw = unsafe { HeapAlloc(heap, 0, size).cast::<u8>() };
        if raw.is_null() {
            return null_mut();
        }

        // SAFETY: The allocation reserves at least `header` bytes.
        let start = unsafe { raw.add(header) };
        let padding = start.addr().wrapping_neg() & (layout.align() - 1);
        // SAFETY: Space for the maximum alignment padding was included above.
        let aligned = unsafe { start.add(padding) };
        // SAFETY: HeapAlloc's x64 alignment and the requested power-of-two
        // alignment make this header pointer-aligned and inside the allocation.
        unsafe { aligned.sub(header).cast::<*mut u8>().write(raw) };
        aligned
    }

    #[expect(
        clippy::cast_ptr_alignment,
        reason = "The header has the pointer alignment established by alloc"
    )]
    unsafe fn dealloc(&self, allocation: *mut u8, _layout: Layout) {
        // SAFETY: GlobalAlloc calls dealloc with a live pointer returned by
        // alloc; alloc stored its original heap pointer directly before it.
        let raw = unsafe {
            allocation
                .sub(size_of::<*mut u8>())
                .cast::<*mut u8>()
                .read()
        };
        // SAFETY: The stored pointer belongs to the current process heap and
        // this deallocation is its unique release.
        if unsafe { HeapFree(GetProcessHeap(), 0, raw.cast()) } == 0 {
            #[cfg(debug_assertions)]
            // SAFETY: The diagnostic is a static NUL-terminated string.
            unsafe {
                OutputDebugStringA(c"OpenCompanion: HeapFree failed.".as_ptr().cast());
            }
            super::exit(1);
        }
    }
}

#[cfg(not(test))]
#[unsafe(no_mangle)]
pub static _fltused: i32 = 0;

/// # Safety
///
/// The caller must provide valid, nonoverlapping ranges of `count` bytes.
#[cfg_attr(not(test), unsafe(no_mangle))]
pub unsafe extern "C" fn memcpy(destination: *mut u8, source: *const u8, count: usize) -> *mut u8 {
    for index in 0..count {
        // SAFETY: The caller guarantees both ranges are valid and disjoint.
        unsafe {
            ptr::write_volatile(
                destination.add(index),
                ptr::read_volatile(source.add(index)),
            );
        }
    }
    destination
}

/// # Safety
///
/// The caller must provide readable and writable ranges of `count` bytes.
#[cfg_attr(not(test), unsafe(no_mangle))]
pub unsafe extern "C" fn memmove(destination: *mut u8, source: *const u8, count: usize) -> *mut u8 {
    if destination.addr() <= source.addr() {
        for index in 0..count {
            // SAFETY: The ranges are valid; forward order handles this overlap.
            unsafe {
                ptr::write_volatile(
                    destination.add(index),
                    ptr::read_volatile(source.add(index)),
                );
            }
        }
    } else {
        for index in (0..count).rev() {
            // SAFETY: The ranges are valid; reverse order handles this overlap.
            unsafe {
                ptr::write_volatile(
                    destination.add(index),
                    ptr::read_volatile(source.add(index)),
                );
            }
        }
    }
    destination
}

/// # Safety
///
/// The caller must provide a writable range of `count` bytes.
#[cfg_attr(not(test), unsafe(no_mangle))]
pub unsafe extern "C" fn memset(destination: *mut u8, value: i32, count: usize) -> *mut u8 {
    for index in 0..count {
        // SAFETY: The caller guarantees the destination range is writable.
        unsafe { ptr::write_volatile(destination.add(index), value.to_le_bytes()[0]) };
    }
    destination
}

/// # Safety
///
/// The caller must provide two readable ranges of `count` bytes.
#[cfg_attr(not(test), unsafe(no_mangle))]
pub unsafe extern "C" fn memcmp(left: *const u8, right: *const u8, count: usize) -> i32 {
    for index in 0..count {
        // SAFETY: The caller guarantees that both ranges are readable.
        let (a, b) = unsafe {
            (
                ptr::read_volatile(left.add(index)),
                ptr::read_volatile(right.add(index)),
            )
        };
        if a != b {
            return i32::from(a) - i32::from(b);
        }
    }
    0
}

/// # Safety
///
/// The caller must provide a readable NUL-terminated byte string.
#[cfg_attr(not(test), unsafe(no_mangle))]
pub unsafe extern "C" fn strlen(value: *const u8) -> usize {
    let mut length = 0;
    loop {
        // SAFETY: The caller guarantees a readable terminator, so each byte
        // through and including that terminator is valid to read.
        if unsafe { ptr::read_volatile(value.add(length)) } == 0 {
            return length;
        }
        length += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::{ALLOCATOR, GlobalAlloc, Layout, memcmp, memcpy, memmove, memset, strlen};

    #[test]
    fn allocator_preserves_requested_alignments() {
        for alignment in [1, 2, 4, 8, 16, 32, 64, 256, 4096] {
            let layout = Layout::from_size_align(33, alignment).unwrap();
            // SAFETY: The layout is valid and nonzero; the pointer is
            // checked before use and freed once with the same layout.
            unsafe {
                let pointer = ALLOCATOR.alloc(layout);
                assert!(!pointer.is_null());
                assert_eq!(pointer.addr() % alignment, 0);
                pointer.write(0x5a);
                pointer.add(layout.size() - 1).write(0xa5);
                assert_eq!(pointer.read(), 0x5a);
                assert_eq!(pointer.add(layout.size() - 1).read(), 0xa5);
                ALLOCATOR.dealloc(pointer, layout);
            }
        }
    }

    #[test]
    fn overlapping_moves_work_in_both_directions() {
        let mut right = *b"abcdef";
        let mut left = right;
        // SAFETY: Both operations stay inside their respective arrays;
        // memmove is explicitly defined for overlapping ranges.
        unsafe {
            memmove(right.as_mut_ptr().add(1), right.as_ptr(), 5);
            memmove(left.as_mut_ptr(), left.as_ptr().add(1), 5);
        }
        assert_eq!(&right, b"aabcde");
        assert_eq!(&left, b"bcdeff");
    }

    #[test]
    fn byte_operations_use_c_semantics() {
        let source = [0, 0x80, 0xff];
        let mut destination = [0; 3];
        // SAFETY: The arrays are distinct and all ranges are in bounds;
        // the string has a readable NUL terminator.
        unsafe {
            memcpy(destination.as_mut_ptr(), source.as_ptr(), source.len());
            assert_eq!(
                memcmp(source.as_ptr(), destination.as_ptr(), source.len()),
                0
            );
            memset(destination.as_mut_ptr(), -1, destination.len());
            assert!(memcmp(source.as_ptr(), destination.as_ptr(), source.len()) < 0);
            assert!(memcmp([0x80_u8].as_ptr(), [0x7f_u8].as_ptr(), 1) > 0);
            assert_eq!(strlen(c"abc".as_ptr().cast()), 3);
            assert_eq!(strlen(c"".as_ptr().cast()), 0);
        }
        assert_eq!(destination, [0xff; 3]);
    }
}
