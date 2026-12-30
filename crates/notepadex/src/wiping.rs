//! The memory allocator of the desktop program: the system's, which
//! overwrites what is freed while NotepadEX is locked ([`crate::away`]). The
//! texts, rows and keys that are let go of then would otherwise lie in the
//! free memory of the program until something else needs it.
//!
//! The rest of the time it costs a look at a flag.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, Ordering};

#[global_allocator]
static MEMORY: Wiping = Wiping;

struct Wiping;

static ON: AtomicBool = AtomicBool::new(false);

/// Whether freed memory is overwritten from now on.
pub fn wipe_freed(on: bool) {
    ON.store(on, Ordering::Release);
}

/// Overwrites `size` bytes, although nobody reads them again.
///
/// # Safety
/// They may be written to.
unsafe fn wipe(start: *mut u8, size: usize) {
    start.write_bytes(0, size);
    // the compiler has to think that this reads them
    std::arch::asm!("/* {0} */", in(reg) start, options(nostack, preserves_flags));
}

// SAFETY: everything is the system allocator's. Memory is written to while it
// is still the caller's to free, and by nobody else.
unsafe impl GlobalAlloc for Wiping {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        System.alloc(layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        System.alloc_zeroed(layout)
    }

    unsafe fn dealloc(&self, start: *mut u8, layout: Layout) {
        if ON.load(Ordering::Relaxed) {
            wipe(start, layout.size());
        }
        System.dealloc(start, layout);
    }

    unsafe fn realloc(&self, start: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if !ON.load(Ordering::Relaxed) {
            return System.realloc(start, layout, size);
        }
        // the system would free the old place as it is
        let new = System.alloc(Layout::from_size_align_unchecked(size, layout.align()));
        if !new.is_null() {
            new.copy_from_nonoverlapping(start, layout.size().min(size));
            self.dealloc(start, layout);
        }
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_grows_and_shrinks_stays_the_same() {
        // (other tests go on meanwhile, and must not notice)
        wipe_freed(true);
        let mut all: Vec<u32> = Vec::new();
        for i in 0..100_000 {
            all.push(i);
        }
        all.truncate(1000);
        all.shrink_to_fit();
        assert!(all.iter().copied().eq(0..1000));
        wipe_freed(false);
    }
}
