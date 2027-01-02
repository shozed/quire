//! Where the app gets its memory from: as usual, but for large pieces, which are mostly pictures. Of those, the
//! Mac would keep some for the app after they were let go, and count them as its own. So they are asked for and
//! given back without that.

use std::alloc::{GlobalAlloc, Layout, System};
use std::ffi::c_void;
use std::ptr;

/// What is at least as large as this is asked for on its own.
const LARGE: usize = 4 << 20;
/// Such a piece starts where a page of memory does, which is enough for anything but what wants more than that.
const PAGE: usize = 4096;

const READ_AND_WRITE: i32 = 0x1 | 0x2;
/// Private, and with no file behind it.
const PLAIN: i32 = 0x2 | 0x1000;

unsafe extern "C" {
    fn mmap(at: *mut c_void, size: usize, protection: i32, flags: i32, file: i32, offset: i64) -> *mut c_void;
    fn munmap(at: *mut c_void, size: usize) -> i32;
}

pub struct Memory;

fn is_large(layout: &Layout) -> bool {
    layout.size() >= LARGE && layout.align() <= PAGE
}

// Whether a piece is large goes by its layout alone, so it is given back to where it came from.
unsafe impl GlobalAlloc for Memory {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !is_large(&layout) {
            return unsafe { System.alloc(layout) };
        }
        let piece = unsafe { mmap(ptr::null_mut(), layout.size(), READ_AND_WRITE, PLAIN, -1, 0) };
        // It says -1 when there is none.
        if piece.addr() == usize::MAX { ptr::null_mut() } else { piece.cast() }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if is_large(&layout) {
            // These are empty to begin with.
            unsafe { self.alloc(layout) }
        } else {
            unsafe { System.alloc_zeroed(layout) }
        }
    }

    unsafe fn dealloc(&self, piece: *mut u8, layout: Layout) {
        if is_large(&layout) {
            unsafe { munmap(piece.cast(), layout.size()) };
        } else {
            unsafe { System.dealloc(piece, layout) };
        }
    }

    unsafe fn realloc(&self, piece: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // The caller has made sure that this is a size there can be.
        let wanted = unsafe { Layout::from_size_align_unchecked(size, layout.align()) };
        if !is_large(&layout) && !is_large(&wanted) {
            return unsafe { System.realloc(piece, layout, size) };
        }
        let moved = unsafe { self.alloc(wanted) };
        if !moved.is_null() {
            unsafe {
                ptr::copy_nonoverlapping(piece, moved, layout.size().min(size));
                self.dealloc(piece, layout);
            }
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_in_it_stays_as_it_grows_and_shrinks() {
        // The tests get their memory from here too.
        let mut bytes: Vec<u8> = (0..1000).map(|at| at as u8).collect();
        let first = bytes.clone();
        for size in [LARGE - 1, LARGE, 3 * LARGE + 5, LARGE + 1, 2000] {
            bytes.resize(size, 7);
            bytes.shrink_to_fit();
            assert_eq!(bytes.len(), size);
            assert_eq!(bytes[..1000], first);
            assert!(bytes[1000..].iter().all(|byte| *byte == 7));
        }
    }

    #[test]
    fn a_large_piece_is_empty_to_begin_with() {
        for _ in 0..3 {
            let mut bytes = vec![0_u8; 2 * LARGE];
            assert!(bytes.iter().all(|byte| *byte == 0));
            bytes.fill(1);
        }
    }

    #[test]
    fn one_that_has_to_start_at_a_far_round_place_does() {
        let layout = Layout::from_size_align(2 * LARGE, 1 << 16).unwrap();
        let piece = unsafe { Memory.alloc(layout) };
        assert!(!piece.is_null() && piece.addr().is_multiple_of(1 << 16));
        unsafe { Memory.dealloc(piece, layout) };
    }
}
