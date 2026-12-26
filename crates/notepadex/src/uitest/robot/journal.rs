//! What the documents had, moment by moment, written down outside of the
//! program's own folder. The next start is compared with it.

use crate::app::App;
use crate::uitest::driver::Ui;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

/// A document at one moment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Doc {
    /// The same for as long as the document is open.
    pub id: u64,
    /// Its file, or the name of its tab.
    pub name: String,
    pub in_file: bool,
    /// Its text, a number in [`Journal::texts`].
    pub text: usize,
    /// What its file would have, were it saved now.
    pub bytes: Option<u64>,
    pub dirty: bool,
}

pub type Moment = Vec<Doc>;

#[derive(Serialize, Deserialize)]
enum Line {
    Text(String),
    Moment(Moment),
    /// The session has all of this moment, or (none) keeps no text at all.
    Stored(Option<usize>),
    /// Another program wrote a file (path, content) at this moment.
    Outside(usize, String, u64),
    /// So did NotepadEX, or was about to.
    Saving(usize, String, u64),
}

#[derive(Default)]
pub struct Journal {
    file: Option<File>,
    pub texts: Vec<String>,
    pub moments: Vec<Moment>,
    pub stored: Option<usize>,
    pub outside: Vec<(usize, String, u64)>,
    saving: Vec<(usize, String, u64)>,
    numbers: HashMap<String, usize>,
    /// The documents as they were looked at last: only what changed is
    /// looked at again.
    seen: HashMap<u64, ((u64, String, String), Doc)>,
}

/// The journal, for the threads that save files, and the moment it is at.
static SAVES: Mutex<Option<(usize, File)>> = Mutex::new(None);

/// A line in one piece: other threads write theirs.
fn put(file: &mut File, line: &Line) {
    let mut text = serde_json::to_string(line).expect("a line");
    text.push('\n');
    file.write_all(text.as_bytes()).expect("the journal");
}

/// The program is about to save `bytes` as the file `path`.
pub fn writes(path: &Path, bytes: &[u8]) {
    if let Some((at, file)) = &mut *SAVES.lock().unwrap() {
        let path = path.display().to_string();
        put(file, &Line::Saving(*at, path, hash(bytes)));
    }
}

pub fn hash(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

impl Journal {
    pub fn begin(path: &Path) -> Journal {
        let file = File::create(path).expect("the journal");
        *SAVES.lock().unwrap() = Some((0, file.try_clone().expect("the journal")));
        Journal {
            file: Some(file),
            ..Journal::default()
        }
    }

    /// None when there is none: this is the first start.
    pub fn read(path: &Path) -> Option<Journal> {
        let mut j = Journal::default();
        for line in std::fs::read_to_string(path).ok()?.lines() {
            // (the last one may be cut short)
            match serde_json::from_str(line) {
                Ok(Line::Text(t)) => j.texts.push(t),
                Ok(Line::Moment(m)) => j.moments.push(m),
                Ok(Line::Stored(s)) => j.stored = s,
                Ok(Line::Outside(at, path, bytes)) => j.outside.push((at, path, bytes)),
                Ok(Line::Saving(at, path, bytes)) => j.saving.push((at, path, bytes)),
                Err(_) => break,
            }
        }
        Some(j)
    }

    fn put(&mut self, line: &Line) {
        if let Some(f) = &mut self.file {
            put(f, line);
        }
    }

    pub fn text(&self, doc: &Doc) -> &str {
        &self.texts[doc.text]
    }

    pub fn last(&self) -> &[Doc] {
        self.moments.last().map_or(&[], |m| m)
    }

    /// Another program wrote `bytes` into the file `path`.
    pub fn outside(&mut self, path: String, bytes: &[u8]) {
        let at = self.moments.len().saturating_sub(1);
        let bytes = hash(bytes);
        self.put(&Line::Outside(at, path.clone(), bytes));
        self.outside.push((at, path, bytes));
    }

    /// Looks at the documents of `app`, after every frame.
    pub fn look(&mut self, app: &App) {
        let now = self.moment(app);
        if self.moments.last() != Some(&now) {
            self.put(&Line::Moment(now.clone()));
            self.moments.push(now);
            if let Some((at, _)) = &mut *SAVES.lock().unwrap() {
                *at = self.moments.len() - 1;
            }
        }
        let at = self.moments.len() - 1;
        // what the program says of itself is what the next start checks
        let stored = match keeps_text(app) {
            true if crate::session::is_stored(app) => Some(at),
            true => self.stored,
            false => None,
        };
        if stored != self.stored {
            self.stored = stored;
            self.put(&Line::Stored(stored));
        }
    }

    pub fn moment(&mut self, app: &App) -> Moment {
        let kept = (0..app.tabs.len()).filter(|&i| is_document(app, i));
        let mut now = Vec::new();
        for i in kept {
            let (tab, doc) = (&app.tabs[i], &app.tabs[i].doc);
            let name = tab.full_name();
            let as_saved = format!("{:?} {}", doc.encoding, doc.eol as u8);
            let print = (doc.revision(), as_saved, name);
            let id = doc.lineage();
            let known = self.seen.get(&id).filter(|(p, _)| *p == print);
            let known = known.map(|(_, d)| d.clone());
            let doc = Doc {
                dirty: doc.is_dirty(),
                ..known.unwrap_or_else(|| Doc {
                    id,
                    name: print.2.clone(),
                    in_file: doc.path.is_some(),
                    text: self.number(doc.text()),
                    bytes: doc.file_bytes().ok().map(|b| hash(&b)),
                    dirty: false,
                })
            };
            self.seen.insert(id, (print, doc.clone()));
            now.push(doc);
        }
        now
    }

    fn number(&mut self, text: String) -> usize {
        if let Some(n) = self.numbers.get(&text) {
            return *n;
        }
        self.put(&Line::Text(text.clone()));
        self.numbers.insert(text.clone(), self.texts.len());
        self.texts.push(text);
        self.texts.len() - 1
    }

    /// What is missing in the program that was started after this journal
    /// ended, and shows `now` (whose texts are in `new`).
    pub fn lost(&self, now: &[Doc], new: &Journal) -> Vec<String> {
        let mut lost = Vec::new();
        self.lost_files(&mut lost);
        self.lost_documents(now, new, &mut lost);
        lost
    }

    /// Each document of the last moment that was stored has to be there,
    /// with the text of that moment or of a later one.
    fn lost_documents(&self, now: &[Doc], new: &Journal, lost: &mut Vec<String>) {
        let Some(stored) = self.stored else {
            return;
        };
        let since = &self.moments[stored..];
        let mut taken = vec![false; now.len()];
        for doc in &since[0] {
            let later: Vec<&Doc> = since
                .iter()
                .filter_map(|m| m.iter().find(|d| d.id == doc.id))
                .collect();
            // closed since then, or never had a text
            if later.len() < since.len() || later.iter().any(|d| self.text(d).is_empty()) {
                continue;
            }
            // (its file may have been written by another program)
            let outside =
                |d: &Doc| (self.outside.iter()).any(|(_, path, _)| *path == d.name && doc.in_file);
            // Its text was in its file, and what that has now is looked at in
            // `lost_files`. It may be read in another encoding than it was, or
            // have been saved in one that could not hold everything.
            let in_file = |l: &Doc| l.in_file && !l.dirty;
            let same_file = |l: &Doc, d: &Doc| {
                l.name == d.name && (in_file(l) || l.bytes.is_some() && l.bytes == d.bytes)
            };
            let fits = |d: &Doc| {
                later.iter().any(|l| l.name == d.name)
                    && (later
                        .iter()
                        .any(|l| self.text(l) == new.text(d) || !d.dirty && same_file(l, d))
                        || !d.dirty && outside(d))
            };
            // under a new name when Save As had just ended
            let saved_as = |d: &Doc| {
                (self.saving.iter()).any(|(at, path, _)| *at >= stored && *path == d.name)
                    && later.iter().any(|l| self.text(l) == new.text(d))
            };
            let free = |i: &usize| !taken[*i];
            let found = (0..now.len())
                .filter(free)
                .find(|&i| fits(&now[i]))
                .or_else(|| (0..now.len()).filter(free).find(|&i| saved_as(&now[i])));
            match found {
                Some(i) => taken[i] = true,
                // closed when the end came, before that was written down
                None if in_file(later[later.len() - 1]) => {}
                None => {
                    let same = now
                        .iter()
                        .filter(|d| later.iter().any(|l| l.name == d.name));
                    let there = match same.map(|d| short(new.text(d))).next() {
                        Some(text) => format!("it has {text}"),
                        None => "it is not open".into(),
                    };
                    lost.push(format!(
                        "text lost after the restart: {} had {}, and now {there}",
                        doc.name,
                        short(self.text(later[later.len() - 1])),
                    ));
                }
            }
        }
    }

    /// Each file has what was last known to be saved in it, or something
    /// that was saved later: never a part of it.
    fn lost_files(&self, lost: &mut Vec<String>) {
        let mut saved: HashMap<&str, (usize, &Doc)> = HashMap::new();
        for (at, moment) in self.moments.iter().enumerate() {
            for doc in moment.iter().filter(|d| d.in_file) {
                if !doc.dirty && doc.bytes.is_some() {
                    saved.insert(&doc.name, (at, doc));
                }
            }
        }
        for (path, (at, doc)) in saved {
            // on a server: `life` looks there
            if crate::sftp::parse_url(path).is_some() {
                continue;
            }
            // renamed since
            let renamed = |d: &Doc| d.id == doc.id && d.name != doc.name;
            if self.moments[at..].iter().flatten().any(renamed) {
                continue;
            }
            let there = std::fs::read(path).ok();
            let known = there.as_deref().map(hash);
            let of_document = self.moments[at..]
                .iter()
                .flatten()
                .any(|d| d.name == *path && d.bytes == known);
            let of_others =
                (self.outside.iter()).any(|(_, p, bytes)| p == path && Some(*bytes) == known);
            let of_a_save = (self.saving.iter())
                .any(|(n, p, bytes)| *n >= at && p == path && Some(*bytes) == known);
            if known.is_none() || !(of_document || of_others || of_a_save) {
                let there = there.map(|b| short(&String::from_utf8_lossy(&b)));
                lost.push(format!(
                    "saved file damaged: {path} had {}, and now {}",
                    short(self.text(doc)),
                    there.unwrap_or_else(|| "it is gone".into()),
                ));
            }
        }
    }
}

/// The session keeps unsaved text, as the settings are now.
pub fn keeps_text(app: &App) -> bool {
    app.session.persist && crate::file_prefs::snapshot_mode(app)
}

/// Not a view of something else, and one whose text comes back by itself at
/// the next start.
fn is_document(app: &App, i: usize) -> bool {
    let tab = &app.tabs[i];
    !tab.split.shadow
        && !tab.doc.is_encrypted()
        && !tab.doc.is_outside()
        && !crate::folder_compare::is_view(app, tab.id)
        && !crate::help::is_view(app, tab.id)
        && !crate::collab::is_notes(app, i)
}

/// A text in one line, for a message.
pub fn short(text: &str) -> String {
    let n = text.chars().count();
    match n > 160 {
        false => format!("{text:?}"),
        true => {
            let head: String = text.chars().take(80).collect();
            let tail: String = text.chars().skip(n - 60).collect();
            format!("{head:?}...{tail:?} ({n} characters)")
        }
    }
}

/// Draws until all files of the session are open.
pub fn until_open(ui: &mut Ui) {
    let began = std::time::Instant::now();
    while !ui.app().opening.waiting().is_empty() && began.elapsed().as_secs() < 30 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        ui.frame();
    }
    ui.settle();
}
