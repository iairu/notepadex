//! The SDK for NotepadEX plugins.
//!
//! A plugin is a type that implements [`Plugin`], made known with
//! [`plugin!`], and a `plugin.toml` that names its commands, panels,
//! settings and permissions. Build it as a `cdylib` for
//! `wasm32-unknown-unknown` and install the `.wasm` with
//! NPP Plug-Ins > NotepadEX Plugins.
//!
//! ```
//! use nex_plugin::{Document, Plugin, Result};
//!
//! #[derive(Default)]
//! struct Shout;
//!
//! impl Plugin for Shout {
//!     fn command(&mut self, _id: &str) -> Result<()> {
//!         let doc = Document::active()?;
//!         doc.replace_selection(&doc.selected_text()?.to_uppercase())
//!     }
//! }
//! # fn main() {}
//! ```
//!
//! Everything outside the plugin's own memory goes through NotepadEX,
//! which checks it against the permissions the user gave: there are no
//! files, sockets, clocks or threads in the sandbox (`std::fs` and the
//! like compile and fail). A plugin that needs a permission it was not
//! given gets an [`Error`] that says so.
//!
//! In `cargo test` there is no NotepadEX: [`testing::with_host`] answers
//! the calls instead.

pub use nex_plugin_api::ui::{Item, Node};
pub use nex_plugin_api::{
    Call, Decoration, DocumentInfo, Event, FileEntry, Reply, Selection, Style, Symbol, Text,
    TextEdit, Time,
};
pub use serde_json::Value;

use serde::de::DeserializeOwned;

/// Why NotepadEX did not do what was asked, in words for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<String> for Error {
    fn from(s: String) -> Error {
        Error(s)
    }
}

impl From<&str> for Error {
    fn from(s: &str) -> Error {
        Error(s.into())
    }
}

/// A plugin. An `Err` from any of these is shown in the status bar and
/// kept in the plugin's log.
pub trait Plugin: Default + 'static {
    /// The plugin was loaded.
    fn start(&mut self) -> Result<()> {
        Ok(())
    }

    /// Command `id` of `plugin.toml` was chosen.
    fn command(&mut self, id: &str) -> Result<()> {
        let _ = id;
        Ok(())
    }

    /// Panel `id` came into view: a good time for [`set_panel`].
    fn panel_opened(&mut self, id: &str) -> Result<()> {
        let _ = id;
        Ok(())
    }

    /// The control `id` of a panel was used: `value` is null for buttons
    /// and list rows, a bool for checkboxes, else the text.
    fn panel_action(&mut self, panel: &str, id: &str, value: &Value) -> Result<()> {
        let _ = (panel, id, value);
        Ok(())
    }

    /// The user changed setting `key`.
    fn setting_changed(&mut self, key: &str, value: &Value) -> Result<()> {
        let _ = (key, value);
        Ok(())
    }

    /// Every other event: documents, timers and responses.
    fn event(&mut self, event: &Event) -> Result<()> {
        let _ = event;
        Ok(())
    }
}

#[doc(hidden)]
pub fn dispatch<P: Plugin>(plugin: &mut P, event: &Event) {
    let done = match event {
        Event::Start { .. } => plugin.start(),
        Event::Command { id } => plugin.command(id),
        Event::PanelOpened { panel } => plugin.panel_opened(panel),
        Event::PanelAction { panel, id, value } => plugin.panel_action(panel, id, value),
        Event::SettingChanged { key, value } => plugin.setting_changed(key, value),
        other => plugin.event(other),
    };
    if let Err(e) = done {
        log(format!("{event:?}: {e}"));
        notify(e.0);
    }
}

/// Makes `$plugin`, a [`Plugin`], the plugin of this crate, with its
/// `plugin.toml` (a path from this source file).
#[macro_export]
macro_rules! plugin {
    ($plugin:ty, $manifest:literal) => {
        // in `cargo test` the plugin counts as used
        #[cfg(not(target_arch = "wasm32"))]
        const _: fn(&mut $plugin, &$crate::Event) = $crate::dispatch::<$plugin>;

        #[cfg(target_arch = "wasm32")]
        const _: () = {
            #[used]
            #[link_section = "nex:plugin"]
            static MANIFEST: [u8; include_bytes!($manifest).len()] = *include_bytes!($manifest);

            thread_local! {
                static PLUGIN: std::cell::RefCell<Option<$plugin>> =
                    const { std::cell::RefCell::new(None) };
            }

            #[no_mangle]
            extern "C" fn nex_event(ptr: *mut u8, len: usize) {
                // SAFETY: NotepadEX wrote `len` bytes to memory it got from
                // `nex_alloc(len)` and leaves them to the plugin
                let json = unsafe { $crate::wasm::take(ptr, len) };
                PLUGIN.with_borrow_mut(|p| {
                    let p = p.get_or_insert_with(|| {
                        $crate::wasm::report_panics();
                        Default::default()
                    });
                    // an event of a later NotepadEX is passed over
                    if let Ok(event) = $crate::wasm::parse(&json) {
                        $crate::dispatch(p, &event);
                    }
                });
            }
        };
    };
}

/// The binary interface: see nex_plugin_api.
#[doc(hidden)]
#[cfg(target_arch = "wasm32")]
pub mod wasm {
    use super::*;

    #[link(wasm_import_module = "nex")]
    extern "C" {
        #[link_name = "call"]
        fn nex_call(ptr: *const u8, len: usize) -> u64;
    }

    #[no_mangle]
    extern "C" fn nex_alloc(len: usize) -> *mut u8 {
        let block = vec![0u8; len].into_boxed_slice();
        Box::into_raw(block).cast()
    }

    /// # Safety
    /// `ptr` came from `nex_alloc(len)` and was not freed.
    #[no_mangle]
    unsafe extern "C" fn nex_free(ptr: *mut u8, len: usize) {
        drop(take(ptr, len));
    }

    /// # Safety
    /// As [`nex_free`].
    pub unsafe fn take(ptr: *mut u8, len: usize) -> Box<[u8]> {
        Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len))
    }

    pub fn parse(json: &[u8]) -> std::result::Result<Event, serde_json::Error> {
        serde_json::from_slice(json)
    }

    /// A panic ends the plugin: its message goes to the log first.
    pub fn report_panics() {
        std::panic::set_hook(Box::new(|info| log(info.to_string())));
    }

    pub(crate) fn send(json: &[u8]) -> Vec<u8> {
        // SAFETY: the answer is `len` bytes from `nex_alloc(len)`
        unsafe {
            let packed = nex_call(json.as_ptr(), json.len());
            take((packed >> 32) as usize as *mut u8, packed as u32 as usize).into_vec()
        }
    }
}

/// Stands in for NotepadEX in a plugin's own tests.
#[cfg(not(target_arch = "wasm32"))]
pub mod testing {
    use super::*;
    use std::cell::RefCell;

    type Host = Box<dyn FnMut(Call) -> Reply>;

    thread_local! {
        static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    }

    /// Runs `test` with `host` answering the calls.
    pub fn with_host<R>(host: impl FnMut(Call) -> Reply + 'static, test: impl FnOnce() -> R) -> R {
        HOST.set(Some(Box::new(host)));
        let out = test();
        HOST.set(None);
        out
    }

    /// Hands `plugin` an event as NotepadEX does.
    pub fn send<P: Plugin>(plugin: &mut P, event: &Event) {
        dispatch(plugin, event);
    }

    pub(crate) fn answer(call: Call) -> Reply {
        HOST.with_borrow_mut(|h| match h {
            Some(h) => h(call),
            None => Reply::Error("there is no NotepadEX here: use testing::with_host".into()),
        })
    }
}

/// Makes a call and reads its answer: what the functions below do.
pub fn call<T: DeserializeOwned>(call: Call) -> Result<T> {
    #[cfg(target_arch = "wasm32")]
    let reply = {
        let json = serde_json::to_vec(&call).map_err(|e| Error(e.to_string()))?;
        serde_json::from_slice(&wasm::send(&json)).map_err(|e| Error(e.to_string()))?
    };
    #[cfg(not(target_arch = "wasm32"))]
    let reply = testing::answer(call);
    match reply {
        Reply::Ok(v) => serde_json::from_value(v).map_err(|e| Error(e.to_string())),
        Reply::Error(e) => Err(Error(e)),
    }
}

/// An open document. Positions are byte offsets into its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Document(pub u64);

impl From<&DocumentInfo> for Document {
    fn from(d: &DocumentInfo) -> Document {
        Document(d.id)
    }
}

impl Document {
    /// The document that has the keyboard.
    pub fn active() -> Result<Document> {
        call::<DocumentInfo>(Call::ActiveDocument).map(|d| Document(d.id))
    }

    pub fn all() -> Result<Vec<DocumentInfo>> {
        call(Call::Documents)
    }

    /// Opens a new, unsaved document with `text`.
    pub fn create(text: impl Into<String>) -> Result<Document> {
        call::<DocumentInfo>(Call::NewDocument { text: text.into() }).map(|d| Document(d.id))
    }

    pub fn info(self) -> Result<DocumentInfo> {
        Self::all()?
            .into_iter()
            .find(|d| d.id == self.0)
            .ok_or_else(|| "the document is closed".into())
    }

    /// The whole text, and the revision to hand to [`Document::edit`].
    pub fn text(self) -> Result<Text> {
        call(Call::Text {
            document: self.0,
            start: None,
            end: None,
        })
    }

    pub fn slice(self, range: std::ops::Range<usize>) -> Result<String> {
        call::<Text>(Call::Text {
            document: self.0,
            start: Some(range.start),
            end: Some(range.end),
        })
        .map(|t| t.text)
    }

    /// The main selection first; an empty one is a caret.
    pub fn selections(self) -> Result<Vec<Selection>> {
        call(Call::Selections { document: self.0 })
    }

    pub fn selection(self) -> Result<Selection> {
        Ok(self.selections()?.first().copied().unwrap_or_default())
    }

    pub fn select(self, selections: Vec<Selection>) -> Result<()> {
        call(Call::Select {
            document: self.0,
            selections,
        })
    }

    pub fn selected_text(self) -> Result<String> {
        let s = self.selection()?;
        self.slice(s.start()..s.end())
    }

    /// Puts `text` in place of the main selection, or at the caret.
    pub fn replace_selection(self, text: &str) -> Result<()> {
        let s = self.selection()?;
        self.edit(
            vec![TextEdit {
                start: s.start(),
                end: s.end(),
                text: text.into(),
            }],
            None,
        )
        .map(drop)
    }

    /// Makes `edits` in one undo step. Their positions are all those of the
    /// text before any of them. The user can type while a plugin works:
    /// with `revision`, from [`Document::text`], nothing is changed when
    /// the text is no longer the one that was read. Returns the new
    /// revision.
    pub fn edit(self, edits: Vec<TextEdit>, revision: Option<u64>) -> Result<u64> {
        call(Call::Edit {
            document: self.0,
            revision,
            edits,
        })
    }

    /// Brings the document to the front with the caret at `position`.
    pub fn reveal(self, position: usize) -> Result<()> {
        call(Call::Reveal {
            document: self.0,
            position,
        })
    }

    /// Replaces the plugin's decorations called `set`; an empty list takes
    /// them away.
    pub fn decorate(self, set: &str, decorations: Vec<Decoration>) -> Result<()> {
        call(Call::Decorate {
            document: self.0,
            set: set.into(),
            decorations,
        })
    }
}

/// Files of the Explorer's folders: paths start with the folder's name,
/// "project/src/main.rs".
pub mod workspace {
    use super::*;

    /// The workspace's folders for "", else what is in a folder of it.
    pub fn list(path: &str) -> Result<Vec<FileEntry>> {
        call(Call::ListFiles { path: path.into() })
    }

    pub fn read(path: &str) -> Result<String> {
        call(Call::ReadFile { path: path.into() })
    }

    pub fn write(path: &str, text: impl Into<String>) -> Result<()> {
        call(Call::WriteFile {
            path: path.into(),
            text: text.into(),
        })
    }

    /// Opens a file in a tab.
    pub fn open(path: &str) -> Result<()> {
        call(Call::OpenFile { path: path.into() })
    }
}

/// A line in the plugin's log, in NPP Plug-Ins > NotepadEX Plugins.
pub fn log(text: impl Into<String>) {
    let _ = call::<()>(Call::Log { text: text.into() });
}

/// A short text in the status bar.
pub fn notify(text: impl Into<String>) {
    let _ = call::<()>(Call::Notify { text: text.into() });
}

/// A message box, in answer to a command or a panel.
pub fn message(title: &str, text: impl Into<String>) -> Result<()> {
    call(Call::Message {
        title: title.into(),
        text: text.into(),
    })
}

pub fn set_panel(id: &str, content: Node) -> Result<()> {
    call(Call::SetPanel {
        panel: id.into(),
        content,
    })
}

pub fn show_panel(id: &str) -> Result<()> {
    call(Call::ShowPanel { panel: id.into() })
}

/// Greys command `id` out in the menus, or puts a check mark before it.
pub fn set_command(id: &str, enabled: bool, checked: bool) -> Result<()> {
    call(Call::SetCommand {
        command: id.into(),
        enabled: Some(enabled),
        checked: Some(checked),
    })
}

/// The value of setting `key`, as `bool`, a number or `String`.
pub fn setting<T: DeserializeOwned>(key: &str) -> Result<T> {
    call(Call::Setting { key: key.into() })
}

pub fn set_setting(key: &str, value: impl Into<Value>) -> Result<()> {
    call(Call::SetSetting {
        key: key.into(),
        value: value.into(),
    })
}

/// A value kept with [`store`], if there is one.
pub fn stored<T: DeserializeOwned>(key: &str) -> Result<Option<T>> {
    call(Call::Stored { key: key.into() })
}

/// Keeps a value between runs. `Value::Null` forgets it.
pub fn store(key: &str, value: impl Into<Value>) -> Result<()> {
    call(Call::Store {
        key: key.into(),
        value: value.into(),
    })
}

/// Puts text on the clipboard.
pub fn copy(text: impl Into<String>) -> Result<()> {
    call(Call::Copy { text: text.into() })
}

/// The local time.
pub fn time() -> Result<Time> {
    call(Call::Time)
}

/// [`Event::Timer`] with `id` in `millis` milliseconds. Starting it again
/// before that puts it off: wait for a pause in the typing this way.
pub fn timer(id: &str, millis: u32) -> Result<()> {
    call(Call::Timer {
        id: id.into(),
        millis,
    })
}

/// Sends a GET request and returns its number; the answer comes as
/// [`Event::HttpResponse`]. [`Call::Http`] has the other methods.
pub fn http_get(url: &str) -> Result<u64> {
    call(Call::Http {
        method: "GET".into(),
        url: url.into(),
        headers: Vec::new(),
        body: String::new(),
    })
}

/// Makes panels shorter to write.
pub mod ui {
    pub use nex_plugin_api::ui::{Item, Node};

    pub fn column(children: impl IntoIterator<Item = Node>) -> Node {
        Node::Column {
            children: children.into_iter().collect(),
        }
    }

    pub fn row(children: impl IntoIterator<Item = Node>) -> Node {
        Node::Row {
            children: children.into_iter().collect(),
        }
    }

    pub fn heading(text: impl Into<String>) -> Node {
        Node::Heading { text: text.into() }
    }

    pub fn text(text: impl Into<String>) -> Node {
        Node::Text {
            text: text.into(),
            color: None,
            monospace: false,
        }
    }

    pub fn button(id: impl Into<String>, text: impl Into<String>) -> Node {
        Node::Button {
            id: id.into(),
            text: text.into(),
            enabled: true,
        }
    }

    pub fn checkbox(id: impl Into<String>, text: impl Into<String>, checked: bool) -> Node {
        Node::Checkbox {
            id: id.into(),
            text: text.into(),
            checked,
        }
    }

    pub fn list(items: impl IntoIterator<Item = Item>) -> Node {
        Node::List {
            items: items.into_iter().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct Shout;

    impl Plugin for Shout {
        fn command(&mut self, _: &str) -> Result<()> {
            let doc = Document::active()?;
            doc.replace_selection(&doc.selected_text()?.to_uppercase())
        }
    }

    #[test]
    fn a_command_edits_through_the_host() {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let seen = calls.clone();
        let json = |v| Reply::Ok(serde_json::to_value(v).unwrap());
        testing::with_host(
            move |c| {
                seen.borrow_mut().push(c.clone());
                match c {
                    Call::ActiveDocument => Reply::Ok(
                        serde_json::to_value(DocumentInfo {
                            id: 7,
                            ..Default::default()
                        })
                        .unwrap(),
                    ),
                    Call::Selections { .. } => json(vec![Selection {
                        anchor: 5,
                        caret: 2,
                    }]),
                    Call::Text { .. } => Reply::Ok(
                        serde_json::to_value(Text {
                            text: "abc".into(),
                            revision: 1,
                        })
                        .unwrap(),
                    ),
                    Call::Edit { .. } => Reply::Ok(2.into()),
                    _ => Reply::Ok(Value::Null),
                }
            },
            || testing::send(&mut Shout, &Event::Command { id: "x".into() }),
        );
        assert_eq!(
            calls.borrow().last(),
            Some(&Call::Edit {
                document: 7,
                revision: None,
                edits: vec![TextEdit {
                    start: 2,
                    end: 5,
                    text: "ABC".into()
                }]
            })
        );
    }

    #[test]
    fn failures_are_told() {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let seen = calls.clone();
        testing::with_host(
            move |c| {
                seen.borrow_mut().push(c);
                Reply::Error("not allowed".into())
            },
            || testing::send(&mut Shout, &Event::Command { id: "x".into() }),
        );
        assert!(calls
            .borrow()
            .iter()
            .any(|c| matches!(c, Call::Notify { text } if text == "not allowed")));
    }
}
