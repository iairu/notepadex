//! Panics that are expected and handled where they happen: no crash report
//! is written for them.

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};

thread_local! {
    static EXPECTED: Cell<u32> = const { Cell::new(0) };
}

/// Runs `f`; None when it panicked, which its caller knows how to handle.
pub fn quietly<R>(f: impl FnOnce() -> R) -> Option<R> {
    handled(|| catch_unwind(AssertUnwindSafe(f))).ok()
}

/// Runs `f`, which catches the panics in it by itself.
pub fn handled<R>(f: impl FnOnce() -> R) -> R {
    EXPECTED.with(|e| e.set(e.get() + 1));
    let result = f();
    EXPECTED.with(|e| e.set(e.get().saturating_sub(1)));
    result
}

/// Within [`handled`]: panics from here on are not expected any more.
pub fn handled_no_more() {
    EXPECTED.with(|e| e.set(0));
}

/// What a caught panic said.
pub fn message(payload: &(dyn std::any::Any + Send)) -> String {
    (payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_default()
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
        // the rest of it is not
        handled(|| {
            assert!(expected());
            handled_no_more();
            assert!(!expected());
            assert_eq!(quietly(expected), Some(true));
        });
        assert!(!expected());
    }
}
