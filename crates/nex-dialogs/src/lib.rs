//! The system's file and message boxes (crate `rfd`).
//!
//! NotepadEX depends on this crate under the name `rfd`, so its code reads
//! as if it used `rfd` itself, and that is what it gets. With the feature
//! `script`, which only NotepadEX's tests turn on, the same types take their
//! answers from [`script`] instead: a box of the system would stop a test
//! until somebody clicks it.

#[cfg(all(not(target_arch = "wasm32"), not(feature = "script")))]
pub use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};

#[cfg(all(not(target_arch = "wasm32"), feature = "script"))]
pub use rfd::{MessageButtons, MessageDialogResult, MessageLevel};
#[cfg(all(not(target_arch = "wasm32"), feature = "script"))]
pub use scripted::{FileDialog, MessageDialog};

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

    /// The boxes shown since the last call, as "open file: Title".
    pub fn take_asked() -> Vec<String> {
        SCRIPT.with(|s| std::mem::take(&mut s.borrow_mut().asked))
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
        pub fn set_file_name(self, _name: impl Into<String>) -> Self {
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
