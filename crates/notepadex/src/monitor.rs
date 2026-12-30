//! View > Monitoring (tail -f): the documents that follow their file.
//!
//! The files are looked at twice a second on another thread, one after the
//! other. What a program added to a file is read there too, and only that
//! is put in the document: a long log, or many of them, do not hold up the
//! window. A file that was written anew is read whole, also there.
//!
//! A huge file (crate::huge_view) and the log viewer (crate::log_viewer)
//! read what is new themselves.

use crate::app::{file_stamp, App};
use nex_core::{Document, Encoding, FrozenText};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::SystemTime;

/// Seconds between two looks at the files.
const EVERY: f64 = 0.5;
/// Bytes compared to tell whether a file only got longer.
const MARK: usize = 256;

type Stamp = Option<(SystemTime, u64)>;

#[derive(Default)]
pub struct Monitor {
    next: f64,
    /// Where each document's text ends in its file.
    read: HashMap<u64, Place>,
    /// The look that is underway.
    looking: Option<Receiver<News>>,
}

/// The document holds its file up to here.
#[derive(Debug, Clone, PartialEq)]
struct Place {
    /// The revision that does.
    revision: u64,
    offset: u64,
    /// The first bytes of the file, and those before `offset`.
    head: Vec<u8>,
    last: Vec<u8>,
}

/// A document to look at the file of.
struct Question {
    tab: u64,
    path: PathBuf,
    /// The file as the document has it.
    stamp: Stamp,
    revision: u64,
    encoding: Encoding,
    /// None: the document sleeps (crate::sleep).
    text: Option<FrozenText>,
    place: Option<Place>,
}

/// A file that changed.
struct News {
    tab: u64,
    path: PathBuf,
    stamp: Stamp,
    /// The revision of the document it was compared with.
    revision: u64,
    place: Place,
    change: Change,
}

#[derive(Debug, PartialEq)]
enum Change {
    None,
    /// This follows the text there is.
    Added(String),
    /// The text is another one.
    Text(String),
}

/// Every frame: takes in what was found, and looks at the files again.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if !app.tabs.iter().any(|t| t.view.monitoring) {
        app.monitor.read.clear();
        app.monitor.looking = None;
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(EVERY));
    take_news(app);
    let now = ctx.input(|i| i.time);
    if now < app.monitor.next {
        return;
    }
    app.monitor.next = now + EVERY;
    crate::huge_view::monitor(app);
    if app.monitor.looking.is_some() {
        // a slow disk: the look before is not over
        return;
    }
    let logs = &app.logs;
    let read = &app.monitor.read;
    let questions: Vec<Question> = app
        .tabs
        .iter()
        // the log viewer follows the file itself, and a plugin may have
        // changed the text
        .filter(|t| t.view.monitoring && !t.doc.is_outside() && !logs.is_on(t.id))
        .filter(|t| !t.doc.is_dirty() && !t.doc.is_sealed())
        .filter_map(|t| {
            Some(Question {
                tab: t.id,
                path: t.doc.path.clone()?,
                stamp: t.view.monitor_stamp,
                revision: t.doc.revision(),
                encoding: t.doc.encoding,
                text: (!t.doc.is_asleep()).then(|| t.doc.frozen_text()),
                place: read.get(&t.id).cloned(),
            })
        })
        .collect();
    let open: std::collections::HashSet<u64> = questions.iter().map(|q| q.tab).collect();
    app.monitor.read.retain(|id, _| open.contains(id));
    if questions.is_empty() {
        return;
    }
    let (send, found) = std::sync::mpsc::channel();
    app.monitor.looking = Some(found);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            look(questions, &send, &|| ctx.request_repaint());
        });
    }
    #[cfg(target_arch = "wasm32")]
    {
        look(questions, &send, &|| ());
        drop(send);
        take_news(app);
    }
}

fn look(questions: Vec<Question>, send: &Sender<News>, wake: &dyn Fn()) {
    let mut any = false;
    for q in questions {
        let Some(news) = news_of(q) else { continue };
        if send.send(news).is_err() {
            return;
        }
        any = true;
    }
    // once for all of them
    if any {
        wake();
    }
}

fn take_news(app: &mut App) {
    let mut news = Vec::new();
    if let Some(found) = &app.monitor.looking {
        loop {
            match found.try_recv() {
                Ok(n) => news.push(n),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    app.monitor.looking = None;
                    break;
                }
            }
        }
    }
    for n in news {
        let Some(tab) = app.tabs.iter_mut().find(|t| t.id == n.tab) else {
            continue;
        };
        // changed, saved elsewhere or no longer monitored since: the next
        // look compares with what it is now
        if !tab.view.monitoring
            || tab.doc.is_dirty()
            || tab.doc.revision() != n.revision
            || tab.doc.path.as_ref() != Some(&n.path)
        {
            continue;
        }
        tab.view.monitor_stamp = n.stamp;
        let changed = match n.change {
            Change::None => false,
            // (it sleeps on)
            Change::Added(text) if tab.doc.append_asleep(&text) => true,
            Change::Added(text) => {
                let end = tab.doc.len_chars();
                tab.doc.replace_range(end, end, &text);
                true
            }
            Change::Text(text) => tab.doc.set_text(&text),
        };
        if changed {
            tab.doc.mark_clean();
            let end = tab.doc.len_chars();
            tab.doc.set_caret(end, false);
            tab.view.reveal_caret = true;
        }
        let mut place = n.place;
        place.revision = tab.doc.revision();
        app.monitor.read.insert(n.tab, place);
        app.watch.wrote(n.tab, n.path, n.stamp);
    }
}

/// What is new in a file, if it changed.
fn news_of(q: Question) -> Option<News> {
    let stamp = file_stamp(&q.path);
    if stamp.is_none() || stamp == q.stamp {
        return None;
    }
    let place = q.place.as_ref().filter(|p| p.revision == q.revision);
    let (place, change) = match place.and_then(|p| added(&q.path, p, q.encoding)) {
        Some((place, text)) if text.is_empty() => (place, Change::None),
        Some((place, text)) => (place, Change::Added(text)),
        None => whole(&q.path, q.text)?,
    };
    Some(News {
        tab: q.tab,
        path: q.path,
        stamp,
        revision: q.revision,
        place,
        change,
    })
}

/// What was added to the file after `place`; none when it has to be read
/// whole.
fn added(path: &Path, place: &Place, encoding: Encoding) -> Option<(Place, String)> {
    if place.offset == 0 || !matches!(encoding, Encoding::Utf8 | Encoding::Utf8Bom) {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut holds = |at: u64, bytes: &[u8]| {
        let mut there = vec![0; bytes.len()];
        file.seek(SeekFrom::Start(at)).is_ok()
            && file.read_exact(&mut there).is_ok()
            && there == bytes
    };
    let last = place.offset - place.last.len() as u64;
    if !holds(0, &place.head) || !holds(last, &place.last) {
        return None;
    }
    // (now at the offset)
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    // a character may be half written
    let whole = match std::str::from_utf8(&bytes) {
        Ok(_) => bytes.len(),
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        Err(_) => return None,
    };
    bytes.truncate(whole);
    let mut place = place.clone();
    place.offset += whole as u64;
    place
        .last
        .extend_from_slice(&bytes[whole.saturating_sub(MARK)..]);
    let extra = place.last.len().saturating_sub(MARK);
    place.last.drain(..extra);
    Some((place, String::from_utf8(bytes).ok()?))
}

/// The file read whole, against the text `old`.
fn whole(path: &Path, old: Option<FrozenText>) -> Option<(Place, Change)> {
    let bytes = nex_core::fs::read(path).ok()?;
    if nex_core::age::is_encrypted(&bytes) {
        return None;
    }
    let doc = Document::from_bytes(&bytes);
    // the end of it may be half a character: the next look reads it again
    let ends_well = std::str::from_utf8(&bytes).is_ok();
    let place = Place {
        revision: 0,
        offset: if ends_well { bytes.len() as u64 } else { 0 },
        head: bytes[..bytes.len().min(MARK)].to_vec(),
        last: bytes[bytes.len().saturating_sub(MARK)..].to_vec(),
    };
    let new = doc.text();
    let Some(old) = old else {
        return Some((place, Change::Text(new)));
    };
    let old = old.into_text();
    let change = match new.strip_prefix(old.as_str()) {
        Some("") => Change::None,
        Some(more) if !old.is_empty() && !old.ends_with('\r') => Change::Added(more.to_owned()),
        _ => Change::Text(new),
    };
    Some((place, change))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A document and its file, looked at as [`frame`] does.
    struct Followed {
        path: PathBuf,
        doc: Document,
        stamp: Stamp,
        place: Option<Place>,
    }

    impl Followed {
        fn new(name: &str, bytes: &[u8]) -> Followed {
            let path = std::env::temp_dir().join(format!("nex_mon_{name}_{}", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            Followed {
                doc: Document::load(&path).unwrap(),
                stamp: file_stamp(&path),
                path,
                place: None,
            }
        }

        fn add(&self, bytes: &[u8]) {
            use std::io::Write;
            let file = std::fs::OpenOptions::new().append(true).open(&self.path);
            file.unwrap().write_all(bytes).unwrap();
        }

        /// What a look finds, put in the document.
        fn look(&mut self) -> Option<Change> {
            let news = news_of(Question {
                tab: 1,
                path: self.path.clone(),
                stamp: self.stamp,
                revision: self.doc.revision(),
                encoding: self.doc.encoding,
                text: Some(self.doc.frozen_text()),
                place: self.place.clone(),
            })?;
            match &news.change {
                Change::None => {}
                Change::Added(t) => {
                    let end = self.doc.len_chars();
                    self.doc.replace_range(end, end, t);
                }
                Change::Text(t) => {
                    self.doc.set_text(t);
                }
            }
            self.stamp = news.stamp;
            self.place = Some(Place {
                revision: self.doc.revision(),
                ..news.place
            });
            Some(news.change)
        }
    }

    impl Drop for Followed {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    #[test]
    fn follows_what_is_added() {
        let mut f = Followed::new("added", b"one\n");
        assert_eq!(f.look(), None, "nothing new");
        f.add(b"two\n");
        assert_eq!(f.look(), Some(Change::Added("two\n".into())));
        // from now on only the end is read
        let place = f.place.clone().unwrap();
        assert_eq!(place.offset, 8);
        f.add("t\u{159}i".as_bytes());
        assert_eq!(f.look(), Some(Change::Added("t\u{159}i".into())));
        // half a character waits for the other half
        f.add(&"\u{20AC}".as_bytes()[..2]);
        assert_eq!(f.look(), Some(Change::None));
        f.add(&"\u{20AC}".as_bytes()[2..]);
        assert_eq!(f.look(), Some(Change::Added("\u{20AC}".into())));
        assert_eq!(f.doc.text(), "one\ntwo\nt\u{159}i\u{20AC}");
    }

    #[test]
    fn reads_a_file_written_anew() {
        let mut f = Followed::new("anew", b"one\ntwo\n");
        f.add(b"three\n");
        f.look();
        std::fs::write(&f.path, b"another\nlonger file\n").unwrap();
        assert!(matches!(f.look(), Some(Change::Text(_))));
        assert_eq!(f.doc.text(), "another\nlonger file\n");
        // shorter
        std::fs::write(&f.path, b"x").unwrap();
        f.look();
        assert_eq!(f.doc.text(), "x");
        // not UTF-8 (any more)
        f.add(b" caf\xe9 au lait\n");
        f.look();
        assert_eq!(f.doc.text(), Document::load(&f.path).unwrap().text());
    }

    #[test]
    fn a_document_changed_since_is_compared_whole() {
        let mut f = Followed::new("changed", b"one\n");
        f.add(b"two\n");
        f.look();
        f.doc.replace_range(0, 3, "ONE");
        f.add(b"three\n");
        assert!(matches!(f.look(), Some(Change::Text(_))));
        assert_eq!(f.doc.text(), "one\ntwo\nthree\n");
    }
}
