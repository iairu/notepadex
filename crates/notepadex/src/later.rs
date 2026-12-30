//! Small files that the window has another thread write: settings, lists and
//! what the next start is to know.
//!
//! A file that must not be lost is flushed to the disk when it is written.
//! That takes some milliseconds, seconds on a busy disk, and minutes when the
//! settings folder is on a network drive that is gone. The window goes on
//! meanwhile:
//!
//! * One thread does all of it, in the order it was asked for ([`run`]).
//! * What reads such a file while it waits for its turn gets the new text
//!   ([`waiting`]).
//! * NotepadEX ends only when all is written, or a disk does not let it for
//!   [`AT_THE_END`] ([`finish`]).
//!
//! Only for what may fail without the user being asked: a document they save
//! goes through [`crate::saving`]. On other threads, and where there is no
//! window (the web app and most tests), it is done at once.

#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use std::path::Path;
use std::time::Duration;

/// How long the end of NotepadEX waits for what is left to be written.
#[cfg(not(target_arch = "wasm32"))]
pub const AT_THE_END: Duration = Duration::from_secs(15);

/// How long a command waits that reads what may still be to be written.
pub const COMMAND: Duration = Duration::from_secs(2);

/// Writes `text` as the file `path`, whose folder is made when it is not
/// there.
#[cfg(not(target_arch = "wasm32"))]
pub fn write(path: &Path, text: String) {
    let to = path.to_path_buf();
    put(path, text, move |text| {
        if let Some(dir) = to.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = nex_core::safe_write::write_quick(&to, text);
    });
}

/// Writes `text` as the file `path` with `write`.
pub fn put(path: &Path, text: String, write: impl FnOnce(&str) + Send + 'static) {
    #[cfg(not(target_arch = "wasm32"))]
    desktop::put(path, text, write);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        write(&text);
    }
}

/// Does `work` after all that was asked for before.
#[cfg(not(target_arch = "wasm32"))]
pub fn run(work: impl FnOnce() + Send + 'static) {
    desktop::run(Box::new(work));
}

#[cfg(target_arch = "wasm32")]
pub fn run(work: impl FnOnce() + 'static) {
    work();
}

/// The text that the file `path` gets as soon as it is its turn.
pub fn waiting(path: &Path) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    return desktop::waiting(path);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        None
    }
}

/// Waits until all is written, for `patience` at most. Whether it is.
pub fn finish(patience: Duration) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return desktop::finish(patience);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = patience;
        true
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use std::cell::Cell;
    use std::collections::{HashMap, VecDeque};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
    use std::time::Duration;

    type Work = Box<dyn FnOnce() + Send>;

    #[derive(Default)]
    struct All {
        left: VecDeque<Work>,
        /// The thread is there, and at work or about to look for some.
        working: bool,
        /// The texts that are not written yet, each with its number.
        texts: HashMap<PathBuf, (u64, Arc<str>)>,
        number: u64,
    }

    static ALL: LazyLock<Mutex<All>> = LazyLock::new(Mutex::default);
    static DONE: Condvar = Condvar::new();

    thread_local! {
        /// This is the thread that writes.
        static WRITER: Cell<bool> = const { Cell::new(false) };
    }

    fn lock() -> MutexGuard<'static, All> {
        ALL.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn run(work: Work) {
        if !crate::drives::is_window() {
            work();
            return;
        }
        let mut all = lock();
        all.left.push_back(work);
        if all.working {
            return;
        }
        let thread = std::thread::Builder::new().name("write settings".into());
        all.working = thread.spawn(work_off).is_ok();
        if !all.working {
            // no thread to be had: here, then
            let left = std::mem::take(&mut all.left);
            drop(all);
            left.into_iter().for_each(|work| work());
        }
    }

    fn work_off() {
        WRITER.set(true);
        loop {
            let work = {
                let mut all = lock();
                let next = all.left.pop_front();
                all.working = next.is_some();
                next
            };
            let Some(work) = work else {
                DONE.notify_all();
                return;
            };
            // (what one of them does wrong is not for the others)
            let _ = nex_core::panics::quietly(work);
        }
    }

    pub fn put(path: &Path, text: String, write: impl FnOnce(&str) + Send + 'static) {
        if !crate::drives::is_window() {
            write(&text);
            return;
        }
        let path = path.to_path_buf();
        let text: Arc<str> = text.into();
        let number = {
            let mut all = lock();
            all.number += 1;
            let number = all.number;
            all.texts.insert(path.clone(), (number, text.clone()));
            number
        };
        run(Box::new(move || {
            let is_last = |all: &All| all.texts.get(&path).is_some_and(|(n, _)| *n == number);
            // (a newer text for the file is on its way)
            if !is_last(&lock()) {
                return;
            }
            write(&text);
            let mut all = lock();
            if is_last(&all) {
                all.texts.remove(&path);
            }
        }));
    }

    pub fn waiting(path: &Path) -> Option<String> {
        if WRITER.get() {
            return None;
        }
        lock().texts.get(path).map(|(_, text)| text.to_string())
    }

    pub fn finish(patience: Duration) -> bool {
        if WRITER.get() {
            return true;
        }
        let all = lock();
        let done = DONE.wait_timeout_while(all, patience, |all| all.working);
        done.is_ok_and(|(_, waited)| !waited.timed_out())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn the_last_text_is_written_and_read_meanwhile() {
        let dir = std::env::temp_dir().join(format!("nex-later-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("a/b.txt");
        // without a window it is done at once
        write(&file, "0".into());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "0");
        // (a thread of its own is the window's: other tests have none)
        let of_window = file.clone();
        let window = std::thread::spawn(move || {
            let file = of_window;
            crate::drives::start(&egui::Context::default());
            let (go, wait) = channel::<()>();
            run(move || {
                let _ = wait.recv();
            });
            write(&file, "1".into());
            write(&file, "2".into());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "0");
            assert_eq!(waiting(&file).as_deref(), Some("2"));
            assert!(!finish(Duration::from_millis(20)));
            run(|| panic!("this one fails, and the others go on"));
            go.send(()).unwrap();
            assert!(finish(Duration::from_secs(20)));
            assert_eq!(waiting(&file), None);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "2");
        });
        window.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
