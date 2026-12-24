//! A limit on memory, so that a file which claims to be enormous fails the
//! test instead of filling the computer.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

/// More than any small file needs.
const MOST: usize = 1 << 30;

static USED: AtomicUsize = AtomicUsize::new(0);

/// The system's memory, up to 1 GB at a time. Beyond it Rust ends the
/// process with "memory allocation of ... bytes failed".
pub struct Capped;

impl Capped {
    fn take(size: usize) -> bool {
        if USED.fetch_add(size, Ordering::Relaxed).saturating_add(size) > MOST {
            USED.fetch_sub(size, Ordering::Relaxed);
            return false;
        }
        true
    }
}

// SAFETY: every call goes to the system's allocator with the same arguments;
// only sizes are counted beside it.
unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !Capped::take(layout.size()) {
            return std::ptr::null_mut();
        }
        System.alloc(layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if !Capped::take(layout.size()) {
            return std::ptr::null_mut();
        }
        System.alloc_zeroed(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        USED.fetch_sub(layout.size(), Ordering::Relaxed);
        System.dealloc(ptr, layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if !Capped::take(size) {
            return std::ptr::null_mut();
        }
        let new = System.realloc(ptr, layout, size);
        let freed = if new.is_null() { size } else { layout.size() };
        USED.fetch_sub(freed, Ordering::Relaxed);
        new
    }
}
