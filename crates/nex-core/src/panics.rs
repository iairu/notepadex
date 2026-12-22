//! Panics that are expected and handled where they happen: no crash report
//! is written for them.

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};

thread_local! {
    static EXPECTED: Cell<u32> = const { Cell::new(0) };
}

/// Runs `f`; None when it panicked, which its caller knows how to handle.
pub fn quietly<R>(f: impl FnOnce() -> R) -> Option<R> {
    EXPECTED.with(|e| e.set(e.get() + 1));
    let result = catch_unwind(AssertUnwindSafe(f));
    EXPECTED.with(|e| e.set(e.get() - 1));
    result.ok()
}

/// Whether a panic on this thread is one that [`quietly`] waits for.
pub fn expected() -> bool {
    EXPECTED.with(|e| e.get()) > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_when_a_panic_is_expected() {
        assert!(!expected());
        assert_eq!(quietly(expected), Some(true));
        assert_eq!(quietly(|| -> u8 { panic!("expected") }), None);
        assert!(!expected());
    }
}
