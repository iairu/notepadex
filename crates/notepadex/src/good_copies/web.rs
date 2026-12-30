//! The good copies of the web app: the settings are in the browser's
//! localStorage, their copies in its IndexedDB (`platform/web_settings.js`),
//! which browsers store apart from it. All copies are read before the app
//! starts and kept in memory.

use super::{check_kind, kind_of, Kind, KEEP};
use std::collections::BTreeMap;

/// In localStorage once there are copies. When it is gone and they are not,
/// the browser lost the settings: `check_lost`.
const MARK: &str = "notepadex:good-copies";

/// The browser's side.
pub(super) trait Browser {
    fn get(&self, key: &str) -> Option<String>;
    /// False: the storage is full or switched off.
    fn set(&self, key: &str, text: &str) -> bool;
    fn remove(&self, key: &str);
    fn put_copy(&self, name: &str, day: &str, text: &str);
    fn remove_copy(&self, name: &str, day: &str);
    fn today(&self) -> String;
}

fn key(name: &str) -> String {
    format!("notepadex:{name}")
}

#[derive(Default)]
pub(super) struct Copies {
    /// Of each file, the text by its day.
    all: BTreeMap<String, BTreeMap<String, String>>,
    /// What the window has to say.
    pub notes: Vec<String>,
    /// Damaged texts, to be opened as documents: a page has no folder to
    /// put them in.
    pub damaged: Vec<String>,
}

impl Copies {
    /// `stored`: file, day, text, the next file...
    pub fn new(stored: Vec<String>) -> Copies {
        let mut copies = Copies::default();
        for [name, day, text] in stored.as_chunks().0 {
            let days = copies.all.entry(name.clone()).or_default();
            days.insert(day.clone(), text.clone());
        }
        copies
    }

    pub fn note(&mut self, text: String) {
        if !self.notes.contains(&text) {
            self.notes.push(text);
        }
    }

    /// The newest copy that can be read: its day and text.
    fn newest(&self, name: &str, kind: Kind) -> Option<(String, String)> {
        let days = self.all.get(name)?.iter().rev();
        days.filter(|(_, t)| check_kind(kind, t).is_ok())
            .map(|(d, t)| (d.clone(), t.clone()))
            .next()
    }

    /// Brings all settings back when the browser lost its localStorage (a
    /// crash can damage it) and still has the copies. Who clears the site's
    /// data clears both.
    pub fn check_lost(&mut self, b: &dyn Browser) {
        if self.all.is_empty() || b.get(MARK).is_some() || !b.set(MARK, "1") {
            return;
        }
        let mut back = Vec::new();
        for name in self.all.keys() {
            if b.get(&key(name)).is_some() {
                continue;
            }
            let copy = kind_of(name).and_then(|kind| self.newest(name, kind));
            if copy.is_some_and(|(_, text)| b.set(&key(name), &text)) {
                back.push(name.as_str());
            }
        }
        if !back.is_empty() {
            let text = format!(
                "The browser lost the settings of NotepadEX.\nThey were restored from the newest copies: {}.",
                back.join(", ")
            );
            self.note(text);
        }
    }

    /// The text of a settings file, whose damage is repaired. An empty one
    /// was deleted.
    pub fn read(&mut self, b: &dyn Browser, name: &str) -> Option<String> {
        let text = b.get(&key(name))?;
        let Some(kind) = kind_of(name) else {
            return Some(text);
        };
        if text.is_empty() {
            return None;
        }
        let Err(why) = check_kind(kind, &text) else {
            self.keep(b, name, kind, &text);
            return Some(text);
        };
        let copy = self.newest(name, kind);
        let mut said = crate::said!("{name} was damaged ({why}).\n");
        match &copy {
            Some((day, good)) => {
                b.set(&key(name), good);
                said += &format!("NotepadEX restored its copy of {day}.");
            }
            None => {
                b.remove(&key(name));
                said += "There was no copy of it, so the defaults apply.";
            }
        }
        if text.chars().any(|c| c != '\0' && !c.is_whitespace()) {
            said += "\nThe damaged text is open as a new document.";
            self.damaged.push(text);
        }
        self.note(said);
        copy.map(|(_, good)| good)
    }

    /// A copy of the good `text` of a file, as the one of today.
    pub fn keep(&mut self, b: &dyn Browser, name: &str, kind: Kind, text: &str) {
        if kind == Kind::UserJson && !crate::settings_json::is_valid(text) {
            return;
        }
        let text = if name.ends_with(crate::config::FILE) {
            crate::config::without_secrets(text)
        } else {
            text.to_string()
        };
        let today = b.today();
        let days = self.all.entry(name.to_string()).or_default();
        // a day to come: the clock was wrong
        let later: Vec<String> = days.keys().filter(|d| **d > today).cloned().collect();
        for day in &later {
            days.remove(day);
            b.remove_copy(name, day);
        }
        if days.values().next_back() == Some(&text) {
            return;
        }
        b.put_copy(name, &today, &text);
        b.set(MARK, "1");
        days.insert(today, text);
        while days.len() > KEEP {
            if let Some((day, _)) = days.pop_first() {
                b.remove_copy(name, &day);
            }
        }
    }

    pub fn forget(&mut self, b: &dyn Browser, name: &str) {
        for day in self.all.remove(name).unwrap_or_default().keys() {
            b.remove_copy(name, day);
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) mod page {
    use super::super::*;
    use super::{Browser, Copies};
    use crate::platform::{storage_get, storage_remove, storage_set, web_settings};
    use std::cell::RefCell;

    struct Page;

    impl Browser for Page {
        fn get(&self, key: &str) -> Option<String> {
            storage_get(key)
        }
        fn set(&self, key: &str, text: &str) -> bool {
            storage_set(key, text)
        }
        fn remove(&self, key: &str) {
            storage_remove(key);
        }
        fn put_copy(&self, name: &str, day: &str, text: &str) {
            web_settings::copy_put(name, day, text);
        }
        fn remove_copy(&self, name: &str, day: &str) {
            web_settings::copy_remove(name, day);
        }
        fn today(&self) -> String {
            super::super::today()
        }
    }

    thread_local! {
        static COPIES: RefCell<Copies> = RefCell::default();
    }

    fn with<R>(f: impl FnOnce(&mut Copies) -> R) -> R {
        COPIES.with(|c| f(&mut c.borrow_mut()))
    }

    /// The stored copies, before the settings are read.
    pub fn start(stored: Vec<String>) {
        with(|c| {
            *c = Copies::new(stored);
            c.check_lost(&Page);
        });
    }

    pub fn read(name: &str) -> Option<String> {
        with(|c| c.read(&Page, name))
    }

    pub fn load(name: &str) -> io::Result<Option<String>> {
        Ok(read(name))
    }

    pub fn write(name: &str, text: &str, put: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        // what is damaged there now is not lost unseen
        if kind_of(name).is_some() {
            read(name);
        }
        put()?;
        if let Some(kind) = kind_of(name) {
            with(|c| c.keep(&Page, name, kind, text));
        }
        Ok(())
    }

    pub fn forget(name: &str) {
        with(|c| c.forget(&Page, name));
    }

    pub fn note(text: String) {
        with(|c| c.note(text));
    }

    /// Once a frame: shows the notes, after another message was read.
    pub fn report(app: &mut crate::app::App) {
        if with(|c| c.notes.is_empty()) || app.dialogs.has_message() {
            return;
        }
        let (notes, damaged) =
            with(|c| (std::mem::take(&mut c.notes), std::mem::take(&mut c.damaged)));
        for text in damaged {
            crate::http_client::new_document(app, &text, "XML");
        }
        app.dialogs.message("Settings", notes.join("\n\n"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        storage: RefCell<BTreeMap<String, String>>,
        copies: RefCell<BTreeMap<(String, String), String>>,
        day: RefCell<String>,
    }

    impl Browser for Fake {
        fn get(&self, key: &str) -> Option<String> {
            self.storage.borrow().get(key).cloned()
        }
        fn set(&self, key: &str, text: &str) -> bool {
            self.storage.borrow_mut().insert(key.into(), text.into());
            true
        }
        fn remove(&self, key: &str) {
            self.storage.borrow_mut().remove(key);
        }
        fn put_copy(&self, name: &str, day: &str, text: &str) {
            let key = (name.into(), day.into());
            self.copies.borrow_mut().insert(key, text.into());
        }
        fn remove_copy(&self, name: &str, day: &str) {
            self.copies.borrow_mut().remove(&(name.into(), day.into()));
        }
        fn today(&self) -> String {
            self.day.borrow().clone()
        }
    }

    const FILE: &str = "shortcuts.xml";
    const GOOD: &str = "<NotepadPlus><Macros /></NotepadPlus>";

    /// A browser with a good shortcuts.xml, and what a new visit loads.
    fn browser() -> Fake {
        let b = Fake::default();
        b.day.replace("2026-12-24".into());
        b.set(&key(FILE), GOOD);
        assert_eq!(Copies::default().read(&b, FILE).as_deref(), Some(GOOD));
        b
    }

    fn visit(b: &Fake) -> Copies {
        let stored = b.copies.borrow();
        let list = stored
            .iter()
            .flat_map(|((n, d), t)| [n.clone(), d.clone(), t.clone()]);
        Copies::new(list.collect())
    }

    #[test]
    fn damaged_settings_come_back() {
        let b = browser();
        b.set(&key(FILE), "<NotepadPlus><Mac");
        let mut c = visit(&b);
        c.check_lost(&b);
        assert_eq!(c.read(&b, FILE).as_deref(), Some(GOOD));
        assert_eq!(b.get(&key(FILE)).as_deref(), Some(GOOD));
        assert_eq!(c.damaged, ["<NotepadPlus><Mac"]);
        assert_eq!(c.notes.len(), 1);
    }

    #[test]
    fn lost_settings_come_back_and_deleted_ones_do_not() {
        let b = browser();
        b.remove(&key(FILE));
        let mut c = visit(&b);
        c.check_lost(&b);
        assert_eq!(c.read(&b, FILE), None);
        b.storage.borrow_mut().clear();
        c.check_lost(&b);
        assert_eq!(c.read(&b, FILE).as_deref(), Some(GOOD));
        c.forget(&b, FILE);
        assert!(b.copies.borrow().is_empty());
    }

    #[test]
    fn the_last_days_are_kept() {
        let b = browser();
        let mut c = visit(&b);
        for day in 1..=9 {
            b.day.replace(format!("2027-01-0{day}"));
            c.keep(&b, FILE, Kind::Xml, &format!("<NotepadPlus a='{day}' />"));
        }
        assert_eq!(b.copies.borrow().len(), KEEP);
        // the clock was wrong
        b.day.replace("2027-01-06".into());
        c.keep(&b, FILE, Kind::Xml, GOOD);
        let days: Vec<String> = b.copies.borrow().keys().map(|k| k.1.clone()).collect();
        assert_eq!(days, ["2027-01-05", "2027-01-06"]);
    }
}
