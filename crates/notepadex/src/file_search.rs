//! The work of Find in Files: the folder is listed while its files are
//! searched, on every core, and what is found is handed over as it comes,
//! in the order of the files. It can be stopped at any time.
//!
//! `find_ops` starts it and shows the results.

use crate::find::{after_match, find_all, Found, Query};
use crate::find_ops::Filters;
use crate::hits::{hits_at, FileHits, Hits};
use fancy_regex::Regex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::LazyLock;

/// A query made ready once for many texts.
#[derive(Clone)]
pub struct Matcher {
    re: Regex,
    /// "Match whole word only": the pattern without its word boundaries,
    /// which are looked at here. It is many times faster.
    word: Option<Regex>,
}

/// Every match of `word` in `text[lo..hi]` that is a whole word: those of
/// the pattern `(?<![\w])word(?![\w])`, for a `word` that is plain text.
fn whole_words(word: &Regex, text: &str, lo: usize, hi: usize) -> Vec<Found> {
    let mut out = Vec::new();
    let mut at = lo;
    while let Ok(Some(m)) = word.find_from_pos(text, at) {
        let found = (m.start(), m.end());
        if found.1 > hi {
            break;
        }
        let whole = !text[..found.0].chars().next_back().is_some_and(in_word)
            && !text[found.1..].chars().next().is_some_and(in_word);
        let next = if whole {
            out.push(found);
            after_match(text, found)
        } else {
            // the next match may begin inside this one
            after_match(text, (found.0, found.0))
        };
        let Some(next) = next else { break };
        at = next;
    }
    out
}

/// `\w` of regular expressions.
fn in_word(c: char) -> bool {
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w").expect("a valid pattern"));
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || c == '_'
    } else {
        WORD.is_match(c.encode_utf8(&mut [0; 4])).unwrap_or(false)
    }
}

impl Matcher {
    pub fn new(q: &Query) -> Result<Matcher, String> {
        let word = q
            .whole_word
            .then(|| {
                Query {
                    whole_word: false,
                    ..q.clone()
                }
                .regex()
            })
            .transpose()?;
        Ok(Matcher {
            re: q.regex()?,
            word,
        })
    }

    /// Every match in `text[lo..hi]` (byte offsets).
    pub fn find(&self, text: &str, lo: usize, hi: usize) -> Vec<Found> {
        match &self.word {
            Some(word) => whole_words(word, text, lo, hi),
            None => find_all(&self.re, text, lo, hi),
        }
    }

    /// The hits in a text; with `one_per_line`, see [`hits_at`].
    pub fn hits(&self, text: &str, one_per_line: bool) -> Hits {
        hits_at(text, &self.find(text, 0, text.len()), one_per_line)
    }
}

/// How far a search is.
#[derive(Debug, Default)]
pub struct Progress {
    /// Files searched, of `total` listed so far.
    searched: AtomicUsize,
    total: AtomicUsize,
    /// Every file is listed: `total` is final.
    listed: AtomicBool,
    stop: AtomicBool,
}

impl Progress {
    pub fn searched(&self) -> usize {
        self.searched.load(Ordering::Relaxed)
    }

    pub fn total(&self) -> usize {
        self.total.load(Ordering::Relaxed)
    }

    pub fn is_listed(&self) -> bool {
        self.listed.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    #[cfg(target_arch = "wasm32")]
    pub fn set_listed(&self, total: usize) {
        self.total.store(total, Ordering::Relaxed);
        self.listed.store(true, Ordering::Relaxed);
    }
}

/// Puts what comes in any order back in order: files are searched side by
/// side, and the results must not move under the reader's eyes.
#[derive(Debug, Default)]
pub struct InOrder {
    next: usize,
    waiting: BTreeMap<usize, Option<FileHits>>,
}

impl InOrder {
    /// File `n` is searched: gives what can be shown now, `n` itself and
    /// those that waited for it.
    pub fn done(&mut self, n: usize, hits: Option<FileHits>, progress: &Progress) -> Vec<FileHits> {
        self.waiting.insert(n, hits);
        let mut out = Vec::new();
        while let Some(hits) = self.waiting.remove(&self.next) {
            self.next += 1;
            out.extend(hits);
        }
        progress.searched.store(self.next, Ordering::Relaxed);
        out
    }
}

/// Goes through the files under `dir` that `filters` keep, in the order of
/// their paths, until `each` returns false.
pub fn walk(
    dir: &Path,
    filters: &Filters,
    recursive: bool,
    hidden: bool,
    mut each: impl FnMut(PathBuf) -> bool,
) {
    // folders and files still to visit, the next one last
    let mut stack = vec![(dir.to_path_buf(), true)];
    while let Some((path, is_dir)) = stack.pop() {
        if !is_dir {
            if !each(path) {
                return;
            }
            continue;
        }
        let Ok(entries) = nex_core::fs::list(&path) else {
            continue;
        };
        let mut entries: Vec<(PathBuf, bool)> = entries
            .into_iter()
            // (reading a pipe or a device may never end)
            .filter(|e| !e.special)
            .filter(|e| {
                if e.dir {
                    recursive && filters.folder(&e.name, hidden)
                } else {
                    filters.file(&e.name)
                }
            })
            .map(|e| (e.path, e.dir))
            .collect();
        entries.sort_unstable_by(|a, b| b.0.file_name().cmp(&a.0.file_name()));
        stack.append(&mut entries);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use threads::{read_text, start, Event, Request, Source, LARGE};

#[cfg(not(target_arch = "wasm32"))]
mod threads {
    use super::*;
    use crate::search_index::SearchIndex;
    use std::collections::HashMap;
    use std::io::{self, Read};
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::{Arc, Mutex, PoisonError};

    /// The files searched.
    pub enum Source {
        Files(Vec<PathBuf>),
        Folder {
            dir: PathBuf,
            filters: String,
            recursive: bool,
            hidden: bool,
        },
        /// A folder of a server: listed and read there ([`crate::remote`]).
        Remote(crate::remote::Tree),
    }

    pub struct Request {
        pub query: Query,
        pub matcher: Matcher,
        pub source: Source,
        /// The files open in the editor: their tab, and their text there
        /// when that is what to search. The threads put it together.
        pub open: HashMap<PathBuf, (u64, Option<nex_core::FrozenText>)>,
        /// The matches on one line are one hit.
        pub one_per_line: bool,
        /// Tells the files that need not be read.
        pub index: Option<SearchIndex>,
    }

    #[derive(Debug)]
    pub enum Event {
        Hits(FileHits),
        /// The search could not be done.
        Failed(String),
    }

    /// Files from this size on are searched one at a time: with many cores
    /// their texts could fill the memory.
    pub const LARGE: u64 = 16 * 1024 * 1024;

    /// Starts a search in the background. The receiver is disconnected
    /// when it is over; `finished` is called then.
    pub fn start(
        request: Request,
        finished: impl FnOnce() + Send + 'static,
    ) -> (Arc<Progress>, Receiver<Event>) {
        let progress = Arc::new(Progress::default());
        let (tx, rx) = channel();
        let p = progress.clone();
        std::thread::spawn(move || {
            run(request, &p, tx);
            finished();
        });
        (progress, rx)
    }

    fn run(request: Request, progress: &Progress, tx: Sender<Event>) {
        let Request {
            query,
            matcher,
            source,
            open,
            one_per_line,
            index,
        } = request;
        let index = match &source {
            Source::Folder { dir, .. } => index.map(|i| i.search(Some(dir), matcher.re.as_str())),
            Source::Files(_) => index.map(|i| i.search(None, matcher.re.as_str())),
            Source::Remote(_) => None,
        };
        // of a remote folder, the text of the files that may hold a match
        let mut fetched = None;
        let source = match source {
            Source::Remote(tree) => match tree.fetch(&query) {
                Ok((files, texts)) => {
                    fetched = Some(Mutex::new(texts));
                    Source::Files(files)
                }
                Err(e) => {
                    let _ = tx.send(Event::Failed(e));
                    return;
                }
            },
            other => other,
        };
        let (queue, files) = channel::<(usize, PathBuf)>();
        let files = Mutex::new(files);
        let results = Mutex::new((InOrder::default(), tx));
        let large = Mutex::new(());
        let search = |matcher: &Matcher, path: PathBuf| -> Option<FileHits> {
            let in_editor = open.get(&path);
            let mut _alone = None;
            let read;
            let text: &str = match (in_editor, &fetched) {
                (Some((_, Some(text))), _) => {
                    read = text.clone().into_text();
                    &read
                }
                (_, Some(texts)) => {
                    read = lock(texts).remove(&path)?;
                    &read
                }
                _ => {
                    // (asked now, not when the folder was listed: the file
                    // may have been changed since)
                    if let Some(index) = &index {
                        if index.rules_out(&path, &std::fs::metadata(&path).ok()?) {
                            return None;
                        }
                    }
                    let mut file = std::fs::File::open(&path).ok()?;
                    let len = file.metadata().ok()?.len();
                    if len >= LARGE {
                        _alone = Some(lock(&large));
                    }
                    // see `find_ops::text_of`
                    read = read_text(&mut file, len, u64::MAX).ok()??;
                    &read
                }
            };
            let hits = matcher.hits(text, one_per_line);
            (!hits.is_empty()).then(|| FileHits {
                name: path.display().to_string(),
                tab: in_editor.map(|(id, _)| *id),
                path: Some(path),
                hits,
                collapsed: false,
                notes: Vec::new(),
            })
        };
        let worker = || {
            // (its own copy: the threads do not wait for each other's caches)
            let matcher = matcher.clone();
            loop {
                let next = lock(&files).recv();
                let Ok((n, path)) = next else { break };
                if progress.is_stopped() {
                    break;
                }
                // a file that breaks the search must not hold up the rest
                let hits = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    search(&matcher, path)
                }))
                .unwrap_or(None);
                let mut results = lock(&results);
                let (order, tx) = &mut *results;
                for hits in order.done(n, hits, progress) {
                    let _ = tx.send(Event::Hits(hits));
                }
            }
        };
        std::thread::scope(|s| {
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
            for _ in 0..cores {
                s.spawn(worker);
            }
            let mut total = 0;
            let mut add = |path: PathBuf| {
                let sent = queue.send((total, path)).is_ok();
                total += 1;
                progress.total.store(total, Ordering::Relaxed);
                sent && !progress.is_stopped()
            };
            match source {
                Source::Files(files) => {
                    let _ = files.into_iter().all(&mut add);
                }
                Source::Folder {
                    dir,
                    filters,
                    recursive,
                    hidden,
                } => walk(&dir, &Filters::parse(&filters), recursive, hidden, add),
                Source::Remote(_) => unreachable!("fetched above"),
            }
            progress.listed.store(true, Ordering::Relaxed);
            drop(queue);
        });
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What is looked at to tell a binary file.
    const HEAD: usize = 8000;
    /// Files up to this size are read without a look at their start first.
    const SMALL: u64 = 64 * 1024;

    /// Adds the next `most` bytes of `file` to `bytes`, or what there is.
    fn read_more(file: &mut std::fs::File, bytes: &mut Vec<u8>, most: usize) -> io::Result<()> {
        let mut at = bytes.len();
        bytes.resize(at + most, 0);
        while at < bytes.len() {
            match file.read(&mut bytes[at..]) {
                Ok(0) => break,
                Ok(n) => at += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        bytes.truncate(at);
        Ok(())
    }

    /// The text searched in a file of `len` bytes; None when there is
    /// none. Of a file left out, no more is read than it takes to tell. A
    /// text of `most` bytes or more is an error.
    pub fn read_text(file: &mut std::fs::File, len: u64, most: u64) -> io::Result<Option<String>> {
        if len > crate::find_ops::MAX_SEARCHED {
            return Ok(None);
        }
        // small files are read at once: asking the system often is most of
        // the time a small file takes
        let whole = len as usize;
        let at_once = len <= SMALL && len < most;
        let mut bytes = Vec::with_capacity(if len < most { whole } else { HEAD });
        read_more(file, &mut bytes, if at_once { whole } else { HEAD })?;
        if nex_core::is_binary(&bytes) {
            return Ok(None);
        }
        if len >= most {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let rest = whole.saturating_sub(bytes.len());
        read_more(file, &mut bytes, rest)?;
        if whole == 0 || bytes.len() < whole {
            // (files of /proc say they are empty)
            file.read_to_end(&mut bytes)?;
        }
        if most != u64::MAX && bytes.len() as u64 != len {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(crate::find_ops::text_of(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find::Mode;
    use std::collections::HashMap;

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("nex-file-search-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn request(dir: &Path, text: &str) -> Request {
        let query = Query::plain(text, false, false);
        Request {
            matcher: Matcher::new(&query).unwrap(),
            query,
            source: Source::Folder {
                dir: dir.into(),
                filters: "*.txt !skipped.txt !\\left_out".into(),
                recursive: true,
                hidden: false,
            },
            open: HashMap::new(),
            one_per_line: false,
            index: None,
        }
    }

    fn all(rx: std::sync::mpsc::Receiver<Event>) -> Vec<FileHits> {
        rx.iter()
            .map(|e| match e {
                Event::Hits(h) => h,
                Event::Failed(e) => panic!("{e}"),
            })
            .collect()
    }

    #[test]
    fn finds_in_the_order_of_the_files() {
        let dir = folder("order");
        let mut expected = Vec::new();
        for i in 0..300 {
            let sub = dir.join(format!("d{}", i % 7));
            std::fs::create_dir_all(&sub).unwrap();
            let path = sub.join(format!("{i}.txt"));
            // files of very different size are done out of order
            let filler = "nothing here\n".repeat(if i % 10 == 0 { 5000 } else { 1 });
            let hit = i % 3 == 0;
            std::fs::write(
                &path,
                format!("{filler}{}\n", if hit { "a Needle" } else { "-" }),
            )
            .unwrap();
            if hit {
                expected.push(path);
            }
        }
        expected.sort();
        for (name, sub) in [
            ("skipped.txt", ""),
            ("a.txt", "left_out"),
            ("a.txt", ".hidden"),
        ] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
            std::fs::write(dir.join(sub).join(name), "needle").unwrap();
        }
        std::fs::write(dir.join("binary.txt"), b"needle\0needle").unwrap();
        let utf16 = dir.join("utf16.txt");
        let bytes = nex_core::encode("a Needle", nex_core::Encoding::Utf16LeBom);
        std::fs::write(&utf16, bytes).unwrap();
        expected.push(utf16);
        let (progress, rx) = start(request(&dir, "needle"), || {});
        let found: Vec<PathBuf> = all(rx).into_iter().filter_map(|f| f.path).collect();
        assert_eq!(found, expected);
        assert!(progress.is_listed());
        assert_eq!((progress.searched(), progress.total()), (302, 302));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn open_documents_are_searched_as_in_the_editor() {
        let dir = folder("open");
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&a, "old").unwrap();
        std::fs::write(&b, "needle").unwrap();
        let mut r = request(&dir, "needle");
        r.open.insert(
            a.clone(),
            (
                7,
                Some(nex_core::Document::from_text("x\nmy needle").frozen_text()),
            ),
        );
        // "prefer what is on disk": the tab is known, its text is not used
        r.open.insert(b.clone(), (8, None));
        let found = all(start(r, || {}).1);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].tab, found[0].hits[0].line), (Some(7), 1));
        assert_eq!((found[1].tab, found[1].hits[0].line), (Some(8), 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stops() {
        let dir = folder("stop");
        for i in 0..2000 {
            std::fs::write(dir.join(format!("{i}.txt")), "needle\n".repeat(200)).unwrap();
        }
        let (progress, rx) = start(request(&dir, "needle"), || {});
        assert!(matches!(rx.recv(), Ok(Event::Hits(_))));
        progress.stop();
        // the threads end, without the rest of the files
        assert!(all(rx).len() < 1999);
        assert!(progress.searched() < 2000);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Files are read whole whatever their size, and a zero byte tells a
    /// binary file only near its start.
    #[test]
    fn reads_files_of_any_size() {
        let dir = folder("sizes");
        let path = dir.join("a.txt");
        for len in [0, 1, 7_999, 8_000, 8_001, 65_535, 65_536, 65_537, 300_000] {
            let text: String = ('a'..='z').cycle().take(len).collect();
            std::fs::write(&path, &text).unwrap();
            let read = |said: u64| {
                let mut file = std::fs::File::open(&path).unwrap();
                read_text(&mut file, said, u64::MAX).unwrap()
            };
            assert_eq!(read(len as u64).as_ref(), Some(&text), "{len}");
            // the system may say 0 (/proc) or too much (/sys)
            assert_eq!(read(0).as_ref(), Some(&text), "{len}");
            assert_eq!(read(len as u64 + 4096), Some(text.clone()), "{len}");
            for (at, is_text) in [(100, false), (7_999, false), (8_000, true)] {
                if at < len {
                    let mut bytes = text.clone().into_bytes();
                    bytes[at] = 0;
                    std::fs::write(&path, bytes).unwrap();
                    assert_eq!(read(len as u64).is_some(), is_text, "{len} {at}");
                }
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn walks_in_the_order_of_paths() {
        let dir = folder("walk");
        for f in [
            "b/z.txt",
            "b.txt",
            "b/a/1.txt",
            "a.txt",
            "B/c.txt",
            "b-c/x.txt",
            "b/a.txt",
        ] {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "").unwrap();
        }
        let mut out = Vec::new();
        walk(&dir, &Filters::parse(""), true, false, |p| {
            out.push(p);
            true
        });
        let mut sorted = out.clone();
        sorted.sort();
        assert_eq!(out, sorted);
        assert!(out.len() >= 6);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hits_are_those_of_the_find_dialog() {
        let text = "one two\r\nžltý Two.three\ttwos\nTWO\n\ntwo two two twotwo two two\nlast two";
        let query = |text: &str, mode, whole_word| Query {
            text: text.into(),
            mode,
            whole_word,
            ..Default::default()
        };
        for q in [
            query("two", Mode::Normal, false),
            query("two", Mode::Normal, true),
            query("wo", Mode::Normal, true),
            query("two\\r\\n", Mode::Extended, false),
            query("^", Mode::Regex, false),
            query("(?<=t)w.", Mode::Regex, false),
            query("absent", Mode::Normal, true),
            query("two two", Mode::Normal, true),
            query(".", Mode::Normal, true),
            query("\\r\\n", Mode::Extended, true),
            query("žltý", Mode::Normal, true),
            query("lt", Mode::Normal, true),
        ] {
            // the pattern as it is, without the shortcut for whole words
            let found = find_all(&q.regex().unwrap(), text, 0, text.len());
            assert_eq!(
                Matcher::new(&q).unwrap().hits(text, false),
                hits_at(text, &found, false),
                "{q:?}"
            );
        }
    }
}
