//! What NotepadEX starts outside its own window: programs, the browser, the
//! file manager, the system's clipboard, sounds.
//!
//! The interface tests (uitest) click every command. Each place that would
//! reach the rest of the computer asks [`kept_in`] first: in a test it
//! writes down what was asked for and nothing happens. In the program
//! itself it is always `false`.

#[cfg(not(test))]
#[inline(always)]
pub fn kept_in(_what: &str, _detail: &str) -> bool {
    false
}

#[cfg(test)]
pub fn kept_in(what: &str, detail: &str) -> bool {
    crate::uitest::outside(what, detail)
}
