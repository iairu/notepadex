//! The system's file and message boxes (crate `rfd`).
//!
//! NotepadEX depends on this crate under the name `rfd`, so its code reads
//! as if it used `rfd` itself, and that is what it gets. With the feature
//! `script`, which only NotepadEX's tests turn on, the same types take their
//! answers from [`script`] instead: a box of the system would stop a test
//! until somebody clicks it.

#[cfg(all(not(target_arch = "wasm32"), not(feature = "script")))]
pub use rfd::{MessageButtons, MessageDialogResult, MessageLevel};
#[cfg(all(not(target_arch = "wasm32"), not(feature = "script")))]
pub use shown::{FileDialog, MessageDialog};

#[cfg(all(not(target_arch = "wasm32"), feature = "script"))]
pub use rfd::{MessageButtons, MessageDialogResult, MessageLevel};
#[cfg(all(not(target_arch = "wasm32"), feature = "script"))]
pub use scripted::{FileDialog, MessageDialog};

#[cfg(windows)]
pub mod question;

#[cfg(not(target_arch = "wasm32"))]
static ON_WAIT: std::sync::OnceLock<fn(bool)> = std::sync::OnceLock::new();

/// Calls `f` on the thread that shows a box: with true before, and with
/// false once the user has answered it. A thread that waits for the user
/// does not hang.
#[cfg(not(target_arch = "wasm32"))]
pub fn on_wait(f: fn(bool)) {
    let _ = ON_WAIT.set(f);
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "script")))]
mod shown {
    use std::path::{Path, PathBuf};

    /// Shows a box, and says so ([`crate::on_wait`]).
    fn wait<R>(show: impl FnOnce() -> R) -> R {
        struct Over;
        impl Drop for Over {
            fn drop(&mut self) {
                if let Some(f) = crate::ON_WAIT.get() {
                    f(false);
                }
            }
        }
        if let Some(f) = crate::ON_WAIT.get() {
            f(true);
        }
        let _over = Over;
        show()
    }

    /// `rfd::FileDialog`.
    #[derive(Default, Clone, Debug)]
    pub struct FileDialog(rfd::FileDialog);

    impl FileDialog {
        pub fn new() -> Self {
            Self::default()
        }
        pub fn add_filter(self, name: impl Into<String>, ext: &[impl ToString]) -> Self {
            Self(self.0.add_filter(name, ext))
        }
        pub fn set_directory<P: AsRef<Path>>(self, path: P) -> Self {
            Self(self.0.set_directory(path))
        }
        pub fn set_file_name(self, name: impl Into<String>) -> Self {
            Self(self.0.set_file_name(name))
        }
        pub fn set_title(self, title: impl Into<String>) -> Self {
            Self(self.0.set_title(title))
        }
        pub fn set_can_create_directories(self, can: bool) -> Self {
            Self(self.0.set_can_create_directories(can))
        }
        pub fn pick_file(self) -> Option<PathBuf> {
            wait(|| self.0.pick_file())
        }
        pub fn pick_files(self) -> Option<Vec<PathBuf>> {
            wait(|| self.0.pick_files())
        }
        pub fn pick_folder(self) -> Option<PathBuf> {
            wait(|| self.0.pick_folder())
        }
        pub fn pick_folders(self) -> Option<Vec<PathBuf>> {
            wait(|| self.0.pick_folders())
        }
        pub fn save_file(self) -> Option<PathBuf> {
            wait(|| self.0.save_file())
        }
    }

    /// `rfd::MessageDialog`.
    #[derive(Default, Clone, Debug)]
    pub struct MessageDialog(rfd::MessageDialog);

    impl MessageDialog {
        pub fn new() -> Self {
            Self::default()
        }
        pub fn set_level(self, level: rfd::MessageLevel) -> Self {
            Self(self.0.set_level(level))
        }
        pub fn set_title(self, title: impl Into<String>) -> Self {
            Self(self.0.set_title(title))
        }
        pub fn set_description(self, text: impl Into<String>) -> Self {
            Self(self.0.set_description(text))
        }
        pub fn set_buttons(self, buttons: rfd::MessageButtons) -> Self {
            Self(self.0.set_buttons(buttons))
        }
        pub fn show(self) -> rfd::MessageDialogResult {
            wait(|| self.0.show())
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "script"))]
pub mod script {
    //! What the boxes answer, and which ones were asked for. Boxes are
    //! shown from the thread of the interface, so the script is per thread.

    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::path::PathBuf;

    #[derive(Default)]
    struct Script {
        paths: VecDeque<Vec<PathBuf>>,
        messages: VecDeque<rfd::MessageDialogResult>,
        asked: Vec<String>,
        names: Vec<String>,
    }

    thread_local! {
        static SCRIPT: RefCell<Script> = RefCell::new(Script::default());
    }

    /// The next file box is answered with `paths`; a box with no answer
    /// left is cancelled.
    pub fn answer_paths(paths: impl IntoIterator<Item = PathBuf>) {
        SCRIPT.with(|s| s.borrow_mut().paths.push_back(paths.into_iter().collect()));
    }

    /// The next message box is answered with `result`.
    pub fn answer_message(result: rfd::MessageDialogResult) {
        SCRIPT.with(|s| s.borrow_mut().messages.push_back(result));
    }

    /// The answers that no box has taken are given to none.
    pub fn forget_answers() {
        SCRIPT.with(|s| {
            let mut s = s.borrow_mut();
            s.paths.clear();
            s.messages.clear();
        });
    }

    /// The boxes shown since the last call, as "open file: Title".
    pub fn take_asked() -> Vec<String> {
        SCRIPT.with(|s| std::mem::take(&mut s.borrow_mut().asked))
    }

    /// The names that the boxes for saving started with, since the last call.
    pub fn take_names() -> Vec<String> {
        SCRIPT.with(|s| std::mem::take(&mut s.borrow_mut().names))
    }

    pub(crate) fn named(name: &str) {
        SCRIPT.with(|s| s.borrow_mut().names.push(name.to_string()));
    }

    pub(crate) fn paths(kind: &str, title: &str) -> Vec<PathBuf> {
        SCRIPT.with(|s| {
            let mut s = s.borrow_mut();
            s.asked.push(format!("{kind}: {title}"));
            s.paths.pop_front().unwrap_or_default()
        })
    }

    pub(crate) fn message(title: &str) -> rfd::MessageDialogResult {
        SCRIPT.with(|s| {
            let mut s = s.borrow_mut();
            s.asked.push(format!("message: {title}"));
            s.messages
                .pop_front()
                .unwrap_or(rfd::MessageDialogResult::Cancel)
        })
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "script"))]
mod scripted {
    use crate::script;
    use std::path::{Path, PathBuf};

    /// `rfd::FileDialog`, answered from the script.
    #[derive(Default, Clone, Debug)]
    pub struct FileDialog {
        title: String,
        name: String,
    }

    impl FileDialog {
        pub fn new() -> Self {
            Self::default()
        }
        pub fn add_filter(self, _name: impl Into<String>, _ext: &[impl ToString]) -> Self {
            self
        }
        pub fn set_directory<P: AsRef<Path>>(self, _path: P) -> Self {
            self
        }
        pub fn set_file_name(mut self, name: impl Into<String>) -> Self {
            self.name = name.into();
            self
        }
        pub fn set_title(mut self, title: impl Into<String>) -> Self {
            self.title = title.into();
            self
        }
        pub fn set_can_create_directories(self, _can: bool) -> Self {
            self
        }
        pub fn pick_file(self) -> Option<PathBuf> {
            script::paths("open file", &self.title).into_iter().next()
        }
        pub fn pick_files(self) -> Option<Vec<PathBuf>> {
            Some(script::paths("open files", &self.title)).filter(|p| !p.is_empty())
        }
        pub fn pick_folder(self) -> Option<PathBuf> {
            script::paths("open folder", &self.title).into_iter().next()
        }
        pub fn pick_folders(self) -> Option<Vec<PathBuf>> {
            Some(script::paths("open folders", &self.title)).filter(|p| !p.is_empty())
        }
        pub fn save_file(self) -> Option<PathBuf> {
            script::named(&self.name);
            script::paths("save file", &self.title).into_iter().next()
        }
    }

    /// `rfd::MessageDialog`, answered from the script.
    #[derive(Default, Clone, Debug)]
    pub struct MessageDialog {
        title: String,
    }

    impl MessageDialog {
        pub fn new() -> Self {
            Self::default()
        }
        pub fn set_level(self, _level: rfd::MessageLevel) -> Self {
            self
        }
        pub fn set_title(mut self, title: impl Into<String>) -> Self {
            self.title = title.into();
            self
        }
        pub fn set_description(self, _text: impl Into<String>) -> Self {
            self
        }
        pub fn set_buttons(self, _buttons: rfd::MessageButtons) -> Self {
            self
        }
        pub fn show(self) -> rfd::MessageDialogResult {
            script::message(&self.title)
        }
    }
}
