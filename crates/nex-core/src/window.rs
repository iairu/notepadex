//! What takes long must not run on the window's thread: the window stands
//! still for that time.
//!
//! A function that takes long, whatever it is given or for much of it, says
//! so at its start with [`slow_work`]. The program itself does nothing about
//! it. NotepadEX's interface tests have a [`listener`] that notes where the
//! window does such work by itself (`uitest::idle_disk`).

use std::sync::OnceLock;

static LISTENER: OnceLock<fn(&str)> = OnceLock::new();

/// Slow work begins on this thread: `what`, in a few words.
#[inline]
pub fn slow_work(what: &str) {
    if let Some(hear) = LISTENER.get() {
        hear(what);
    }
}

/// `hear` is called by [`slow_work`] from now on, on the thread that does the
/// work. The first listener stays.
pub fn listener(hear: fn(&str)) {
    let _ = LISTENER.set(hear);
}
