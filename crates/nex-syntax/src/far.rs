//! The syntax trees of long texts in another memory: that of a worker of the
//! web app, which has no threads that share the program's.
//!
//! The page has a [`Line`] to the worker, and there a [`Host`] keeps a
//! [`DocSyntax`] for each long text. The page tells it the edits and asks for
//! what the page's own [`DocSyntax`] makes in the background elsewhere: the
//! highlights, the outline, the mistakes. The worker takes one [`Ask`] after
//! the other, so each answer is about the text as it was when the page asked.

use crate::outline::OutlineItem;
use crate::registry::{Loading, Registry};
use crate::runnables::Runnable;
use crate::syntax::{Items, Span, LONG};
use crate::{DocSyntax, SyntaxError};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use tree_sitter::{InputEdit, Point};

/// Gets the answer, or nothing when there will be none.
#[cfg(not(target_arch = "wasm32"))]
pub type Done = Box<dyn FnOnce(Option<Vec<u8>>) + Send>;
/// (What it makes of the answer may be bound to its thread there.)
#[cfg(target_arch = "wasm32")]
pub type Done = Box<dyn FnOnce(Option<Vec<u8>>)>;

/// What can go to another thread, where there are some.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) trait Goes: Send + 'static {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send + 'static> Goes for T {}
#[cfg(target_arch = "wasm32")]
pub(crate) trait Goes: 'static {}
#[cfg(target_arch = "wasm32")]
impl<T: 'static> Goes for T {}

/// More edits than this at once are told as the text they made.
const MANY: usize = 500;

/// The way to the worker.
#[derive(Clone)]
pub struct Line(Arc<Ways>);

struct Ways {
    ask: Box<dyn Fn(Vec<u8>, Done) + Send + Sync>,
    can: Box<dyn Fn() -> bool + Send + Sync>,
    keep: Box<dyn Fn(bool) + Send + Sync>,
    /// The next text's number, and how many the worker has.
    next: AtomicU32,
    open: AtomicUsize,
}

impl Line {
    /// `ask` takes a message to the worker and what gets the answer, `can`
    /// tells whether there is a worker to be had, and `keep` whether it has
    /// something that has to stay.
    pub fn new(
        ask: impl Fn(Vec<u8>, Done) + Send + Sync + 'static,
        can: impl Fn() -> bool + Send + Sync + 'static,
        keep: impl Fn(bool) + Send + Sync + 'static,
    ) -> Line {
        Line(Arc::new(Ways {
            ask: Box::new(ask),
            can: Box::new(can),
            keep: Box::new(keep),
            next: AtomicU32::new(1),
            open: AtomicUsize::new(0),
        }))
    }

    pub(crate) fn can(&self) -> bool {
        (self.0.can)()
    }

    /// `pick` takes what is wanted out of the answer. Without one the
    /// receiver finds that nobody will send, and `lost` is set.
    fn ask<T: Goes>(
        &self,
        what: &Ask,
        lost: &Arc<AtomicBool>,
        pick: impl FnOnce(Answer) -> Option<T> + Goes,
    ) -> Receiver<T> {
        let (send, answer) = channel();
        let lost = lost.clone();
        let done = move |bytes: Option<Vec<u8>>| {
            let answer = bytes.and_then(|b| postcard::from_bytes(&b).ok());
            match answer.and_then(pick) {
                Some(found) => {
                    let _ = send.send(found);
                }
                None => lost.store(true, Ordering::Relaxed),
            }
        };
        let what = postcard::to_stdvec(what).unwrap_or_default();
        (self.0.ask)(what, Box::new(done));
        answer
    }
}

/// An [`InputEdit`], and what it put in.
#[derive(Serialize, Deserialize)]
struct Edit {
    bytes: [usize; 3],
    points: [(usize, usize); 3],
    text: String,
}

impl Edit {
    fn new(e: &InputEdit, text: &str) -> Edit {
        let point = |p: Point| (p.row, p.column);
        Edit {
            bytes: [e.start_byte, e.old_end_byte, e.new_end_byte],
            points: [
                point(e.start_position),
                point(e.old_end_position),
                point(e.new_end_position),
            ],
            text: text.to_string(),
        }
    }

    fn input(&self) -> InputEdit {
        let point = |(row, column)| Point { row, column };
        InputEdit {
            start_byte: self.bytes[0],
            old_end_byte: self.bytes[1],
            new_end_byte: self.bytes[2],
            start_position: point(self.points[0]),
            old_end_position: point(self.points[1]),
            new_end_position: point(self.points[2]),
        }
    }
}

/// What the page tells and asks about the text numbered `doc`.
#[derive(Serialize, Deserialize)]
enum Ask<'a> {
    /// All of a text, new or known, and the grammar it is parsed with.
    Text {
        doc: u32,
        grammar: &'a str,
        text: &'a str,
    },
    Edits {
        doc: u32,
        edits: Vec<Edit>,
    },
    Highlight {
        doc: u32,
        range: Range<usize>,
        /// The styles that are not drawn, by lexer and capture: the numbers
        /// of the page are others.
        hidden: Vec<(String, String)>,
        /// Also for the grammars of parts in other languages.
        wait: bool,
    },
    Items {
        doc: u32,
    },
    Errors {
        doc: u32,
    },
    Close {
        doc: u32,
    },
}

#[derive(Serialize, Deserialize)]
enum Answer {
    Parsed,
    /// The text or its grammar is not there.
    Failed,
    Spans(Spans),
    Items(Vec<OutlineItem>, Vec<Runnable>),
    Errors(Vec<SyntaxError>),
    Closed,
}

/// Highlights whose keys are places in `keys`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Spans {
    pub spans: Vec<Span>,
    keys: Vec<(String, String)>,
    /// Nothing is missing whose grammar is still loading.
    pub whole: bool,
    /// Languages of parts that the worker does not know.
    pub unknown: HashSet<String>,
}

impl Spans {
    /// The highlights with the keys of `registry`.
    pub fn keyed(&mut self, registry: &mut Registry) -> Vec<Span> {
        let keys: Vec<u32> = std::mem::take(&mut self.keys)
            .into_iter()
            .map(|(lexer, capture)| registry.style_key(&lexer.into(), &capture))
            .collect();
        let mut spans = std::mem::take(&mut self.spans);
        spans.retain_mut(|s| match keys.get(s.key as usize) {
            Some(key) => {
                s.key = *key;
                true
            }
            None => false,
        });
        spans
    }
}

/// What the worker does not know yet of the text.
enum Unsent {
    Edits(Vec<Edit>),
    All,
}

/// A text whose tree the worker has.
pub(crate) struct Far {
    line: Line,
    doc: u32,
    /// The tree of the text, or of one before the last edits, is there.
    pub has_tree: bool,
    parsing: Option<Receiver<()>>,
    unsent: Unsent,
    /// The next highlights wait for grammars: some were missing last time.
    pub wait: bool,
    /// The worker does not have the text any more: it broke down.
    lost: Arc<AtomicBool>,
}

/// What became of the parse in the worker.
pub(crate) enum Parse {
    Nothing,
    Done,
    /// The worker cannot do it.
    Failed,
}

impl Far {
    pub fn new(line: Line) -> Far {
        if line.0.open.fetch_add(1, Ordering::Relaxed) == 0 {
            (line.0.keep)(true);
        }
        Far {
            doc: line.0.next.fetch_add(1, Ordering::Relaxed),
            line,
            has_tree: false,
            parsing: None,
            unsent: Unsent::All,
            wait: false,
            lost: Arc::default(),
        }
    }

    pub fn pending(&self) -> bool {
        self.parsing.is_some()
    }

    /// Notes edits that made `text`, one after the other.
    pub fn edited(&mut self, edits: &[InputEdit], text: &str) {
        let Unsent::Edits(unsent) = &mut self.unsent else {
            return;
        };
        let put = |e: &InputEdit| text.get(e.start_byte..e.new_end_byte);
        let size: usize = edits.iter().map(|e| e.new_end_byte - e.start_byte).sum();
        let few = unsent.len() + edits.len() <= MANY && size <= text.len() / 2;
        let new: Option<Vec<Edit>> = edits.iter().map(|e| Some(Edit::new(e, put(e)?))).collect();
        match new.filter(|_| few) {
            Some(new) => unsent.extend(new),
            None => self.unsent = Unsent::All,
        }
    }

    /// Tells the worker of the edits it does not know.
    pub fn send(&mut self, grammar: &str, text: &str) {
        let doc = self.doc;
        let what = match std::mem::replace(&mut self.unsent, Unsent::Edits(Vec::new())) {
            Unsent::Edits(edits) if edits.is_empty() => return,
            Unsent::Edits(edits) => Ask::Edits { doc, edits },
            Unsent::All => Ask::Text { doc, grammar, text },
        };
        // (of parses that are on their way only the last one matters)
        self.parsing = Some(self.line.ask(&what, &self.lost, |a| {
            matches!(a, Answer::Parsed).then_some(())
        }));
    }

    /// Whether a parse came to its end since.
    pub fn poll(&mut self) -> Parse {
        if self.lost.load(Ordering::Relaxed) {
            return Parse::Failed;
        }
        let Some(parsing) = &self.parsing else {
            return Parse::Nothing;
        };
        match parsing.try_recv() {
            Ok(()) => {
                self.parsing = None;
                self.has_tree = true;
                Parse::Done
            }
            Err(TryRecvError::Empty) => Parse::Nothing,
            Err(TryRecvError::Disconnected) => Parse::Failed,
        }
    }

    pub fn highlights<T: Goes>(
        &mut self,
        range: Range<usize>,
        hidden: Vec<(String, String)>,
        then: impl FnOnce(Spans) -> T + Goes,
    ) -> Receiver<T> {
        let what = Ask::Highlight {
            doc: self.doc,
            range,
            hidden,
            wait: std::mem::take(&mut self.wait),
        };
        self.line.ask(&what, &self.lost, |a| match a {
            Answer::Spans(spans) => Some(then(spans)),
            _ => None,
        })
    }

    pub fn items(&self) -> Receiver<Items> {
        self.line
            .ask(&Ask::Items { doc: self.doc }, &self.lost, |a| match a {
                Answer::Items(outline, runnables) => Some(Items { outline, runnables }),
                _ => None,
            })
    }

    pub fn errors(&self) -> Receiver<Vec<SyntaxError>> {
        self.line
            .ask(&Ask::Errors { doc: self.doc }, &self.lost, |a| match a {
                Answer::Errors(errors) => Some(errors),
                _ => None,
            })
    }
}

impl Drop for Far {
    fn drop(&mut self) {
        let _: Receiver<()> = self
            .line
            .ask(&Ask::Close { doc: self.doc }, &self.lost, |_| None);
        if self.line.0.open.fetch_sub(1, Ordering::Relaxed) == 1 {
            (self.line.0.keep)(false);
        }
    }
}

/// In the worker: the texts and their trees.
pub struct Host {
    registry: Registry,
    docs: HashMap<u32, DocSyntax>,
    /// What there is no answer to yet.
    todo: Option<Vec<u8>>,
}

impl Host {
    /// `wake` is called when a grammar has loaded that an answer waits for.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Host {
        let mut registry = Registry::new();
        registry.set_wake(wake);
        Host {
            registry,
            docs: HashMap::new(),
            todo: None,
        }
    }

    /// Takes a message of the page. The next one comes after its
    /// [`answer`](Self::answer).
    pub fn take(&mut self, message: Vec<u8>) {
        self.todo = Some(message);
    }

    /// The answer to it. None while a grammar loads that it needs, or when
    /// it was given.
    pub fn answer(&mut self) -> Option<Vec<u8>> {
        let todo = self.todo.take()?;
        self.registry.receive();
        let answer = match postcard::from_bytes(&todo) {
            Ok(ask) => self.work(ask),
            Err(_) => Some(Answer::Failed),
        };
        match answer {
            Some(answer) => Some(postcard::to_stdvec(&answer).unwrap_or_default()),
            None => {
                self.todo = Some(todo);
                None
            }
        }
    }

    fn work(&mut self, ask: Ask) -> Option<Answer> {
        Some(match ask {
            Ask::Text { doc, grammar, text } => {
                let config = match self.registry.builtin_nowait(grammar) {
                    Loading::Ready(Some(config)) => config,
                    Loading::Ready(None) => return Some(Answer::Failed),
                    Loading::Pending => return None,
                };
                let registry = &mut self.registry;
                let known = self.docs.entry(doc);
                let known = known.or_insert_with(|| DocSyntax::new(registry, config));
                known.set_text(text.to_string());
                Answer::Parsed
            }
            Ask::Edits { doc, edits } => {
                let edits = edits.iter().map(|e| (e.input(), &*e.text));
                let known = self.docs.get_mut(&doc);
                match known.is_some_and(|known| known.edit_all(edits)) {
                    true => Answer::Parsed,
                    false => Answer::Failed,
                }
            }
            Ask::Highlight {
                doc,
                range,
                hidden,
                wait,
            } => {
                let Some(known) = self.docs.get_mut(&doc) else {
                    return Some(Answer::Failed);
                };
                let registry = &mut self.registry;
                let hidden: HashSet<u32> = hidden
                    .into_iter()
                    .map(|(lexer, capture)| registry.style_key(&lexer.into(), &capture))
                    .collect();
                let keep = |k: u32| !hidden.contains(&k);
                let (mut spans, whole) = match cfg!(target_arch = "wasm32") {
                    // (nothing but a grammar can be late there)
                    true => known.highlights_soon(registry, range, &keep),
                    false => (known.highlights(registry, range, &keep), true),
                };
                if wait && !whole {
                    return None;
                }
                let mut places = HashMap::new();
                let mut keys = Vec::new();
                for s in &mut spans {
                    let key = s.key;
                    s.key = *places.entry(key).or_insert_with(|| {
                        let (lexer, capture) = registry.key(key).unwrap_or_default();
                        keys.push((lexer.to_string(), capture.to_string()));
                        keys.len() as u32 - 1
                    });
                }
                Answer::Spans(Spans {
                    spans,
                    keys,
                    whole,
                    unknown: known.unknown_languages().collect(),
                })
            }
            Ask::Items { doc } => match self.docs.get(&doc) {
                Some(known) => Answer::Items(known.outline(), known.runnables()),
                None => Answer::Failed,
            },
            Ask::Errors { doc } => match self.docs.get(&doc) {
                Some(known) => Answer::Errors(known.errors()),
                None => Answer::Failed,
            },
            Ask::Close { doc } => {
                self.docs.remove(&doc);
                Answer::Closed
            }
        })
    }
}

/// Whether a text of `len` bytes is one for the worker; `is` tells that the
/// worker has it now.
pub(crate) fn is_long(len: usize, is: bool) -> bool {
    // not to and fro when it is about that long
    len >= if is { LONG / 2 } else { LONG }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    type Sent = Arc<Mutex<VecDeque<(Vec<u8>, Done)>>>;

    /// A page and its worker, which works when told to.
    struct Both {
        registry: Registry,
        sent: Sent,
        host: Host,
        kept: Arc<AtomicBool>,
    }

    impl Both {
        fn new() -> Both {
            let (sent, kept) = (Sent::default(), Arc::new(AtomicBool::new(false)));
            let (to, keep) = (sent.clone(), kept.clone());
            let mut registry = Registry::new();
            registry.set_far(Line::new(
                move |what, done| to.lock().unwrap().push_back((what, done)),
                || true,
                move |some| keep.store(some, Ordering::Relaxed),
            ));
            Both {
                registry,
                sent,
                host: Host::new(|| ()),
                kept,
            }
        }

        fn doc(&mut self, grammar: &str) -> DocSyntax {
            let config = self.registry.builtin(grammar).unwrap();
            DocSyntax::new(&mut self.registry, config)
        }

        fn waiting(&self) -> usize {
            self.sent.lock().unwrap().len()
        }

        /// The worker does all there is to do.
        fn work(&mut self) {
            loop {
                let next = self.sent.lock().unwrap().pop_front();
                let Some((what, done)) = next else { return };
                self.host.take(what);
                let answer = loop {
                    if let Some(answer) = self.host.answer() {
                        break answer;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                };
                done(Some(answer));
            }
        }

        fn rest(&mut self, doc: &mut DocSyntax) {
            while doc.pending() {
                self.work();
                doc.poll();
            }
        }

        fn spans(&mut self, doc: &mut DocSyntax, range: Range<usize>) -> Vec<Span> {
            loop {
                let made = doc.highlights_behind(&self.registry, range.clone(), Vec::new());
                self.work();
                let mut made = made.recv().unwrap();
                doc.took(&mut self.registry, &mut made, true);
                if !doc.load_missing(&mut self.registry, &made) {
                    return made.spans;
                }
            }
        }
    }

    /// What a parse here of the whole text makes.
    fn plain(both: &mut Both, grammar: &str, text: &str) -> DocSyntax {
        let mut doc = both.doc(grammar);
        doc.stay_here();
        doc.set_text(text.to_string());
        doc
    }

    #[test]
    fn a_worker_makes_what_the_page_would() {
        let mut both = Both::new();
        let html = "<p class=\"é\">text</p>\n<script>let a = 'é' + f(1);</script>\n";
        for (grammar, item) in [("rust", "fn é() { let s = \"é\"; }\n"), ("html", html)] {
            let mut text = item.repeat(2 * LONG / item.len());
            let mut doc = both.doc(grammar);
            doc.begin(text.clone());
            assert!(doc.beginning() && doc.has_background());
            both.rest(&mut doc);
            assert!(doc.has_tree() && !doc.beginning());
            let mut seed = 7usize;
            for round in 0..40 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) % (1 << 31);
                let at = text.floor_char_boundary(seed % text.len());
                let end = text.ceil_char_boundary((at + seed % 9).min(text.len()));
                let put = ["x", "", "\"", "é\n", "</script>", "}"][seed / 7 % 6];
                let mut new = text.clone();
                new.replace_range(at..end, put);
                let trees = doc.trees();
                let edit = crate::syntax::diff(&text, &new);
                assert!(doc.edit(&edit, &new[edit.start_byte..edit.new_end_byte]));
                text = new;
                assert_eq!(doc.trees(), trees);
                // the worker is slower than the keys now and then
                if round % 3 == 0 {
                    continue;
                }
                let from = at.saturating_sub(300);
                let range = text.floor_char_boundary(from)..(at + 300).min(text.len());
                let far = both.spans(&mut doc, range.clone());
                both.rest(&mut doc);
                assert!(doc.text() == text);
                let mut here = plain(&mut both, grammar, &text);
                // (a parse that goes on from a tree can differ in a text
                // with mistakes, but not in which text it is)
                let keep = |_| true;
                let known = here.highlights(&mut both.registry, range, &keep);
                if round % 3 == 1 && here.error_bytes() == 0 {
                    assert_eq!(far, known, "{grammar} {round}");
                }
                assert!(!far.is_empty());
            }
            // Replace All
            let new = text.replace('e', "ee").replace('}', "}\n");
            doc.begin(new.clone());
            both.rest(&mut doc);
            let (items, errors) = (doc.items_behind(), doc.errors_behind());
            both.work();
            let here = plain(&mut both, grammar, &new);
            let items = items.recv().unwrap();
            assert_eq!(items.outline.len(), here.outline().len(), "{grammar}");
            assert_eq!(items.runnables, here.runnables());
            errors.recv().unwrap();
        }
    }

    #[test]
    fn styles_that_are_not_drawn_are_left_out() {
        let mut both = Both::new();
        let mut doc = both.doc("rust");
        doc.begin("fn a() { \"s\" }\n".repeat(LONG / 10));
        both.rest(&mut doc);
        let all = both.spans(&mut doc, 0..15);
        let string = all.iter().find(|s| s.start == 9).unwrap().key;
        let mut keep = vec![true; both.registry.key_count()];
        keep[string as usize] = false;
        let some = doc.highlights_behind(&both.registry, 0..15, keep);
        both.work();
        let mut some = some.recv().unwrap();
        doc.took(&mut both.registry, &mut some, true);
        assert!(!some.spans.iter().any(|s| s.key == string));
        assert!(!some.spans.is_empty());
    }

    /// While the worker is at work the edits are told as one, and a text that
    /// gets short comes back.
    #[test]
    fn edits_are_told_together() {
        let mut both = Both::new();
        let item = "fn a() {}\n";
        let mut doc = both.doc("rust");
        doc.begin(item.repeat(LONG / item.len() - 1));
        assert!(!doc.has_tree() || !both.kept.load(Ordering::Relaxed));
        doc.finish();
        assert_eq!(both.waiting(), 0);
        // it grows long, and keeps its colours
        doc.begin(item.repeat(LONG / item.len() + 5));
        assert_eq!(both.waiting(), 1);
        assert!(both.kept.load(Ordering::Relaxed) && !doc.beginning());
        let now = doc.highlights_in_time(&mut both.registry, 0..20, &|_| true);
        assert!(now.is_some_and(|s| !s.is_empty()));
        for _ in 0..20 {
            let text = format!(" {}", doc.text());
            assert!(doc.edit(&crate::syntax::diff(doc.text(), &text), " "));
        }
        assert_eq!(both.waiting(), 1);
        assert!(doc
            .highlights_in_time(&mut both.registry, 0..20, &|_| true)
            .is_none());
        both.work();
        doc.poll();
        assert_eq!(both.waiting(), 1);
        both.rest(&mut doc);
        // nobody waits for the worker who cannot
        doc.finish();
        assert_eq!(doc.outline().len(), LONG / item.len() + 5);
        doc.begin(item.repeat(5));
        doc.finish();
        both.work();
        assert!(!both.kept.load(Ordering::Relaxed) && both.host.docs.is_empty());
        assert_eq!(doc.outline().len(), 5);
    }

    /// The page goes on by itself when the worker broke down.
    #[test]
    fn a_worker_may_be_lost() {
        let item = "fn a() {}\n";
        let text = item.repeat(LONG / 5);
        for at_highlights in [false, true] {
            let mut both = Both::new();
            let mut doc = both.doc("rust");
            doc.begin(text.clone());
            if at_highlights {
                both.rest(&mut doc);
                let lost = doc.highlights_behind(&both.registry, 0..9, Vec::new());
                both.sent.lock().unwrap().pop_front().unwrap().1(None);
                assert!(lost.recv().is_err());
            } else {
                both.sent.lock().unwrap().pop_front().unwrap().1(None);
            }
            doc.poll();
            assert!(doc.has_tree() && !doc.pending());
            let spans = doc.highlights(&mut both.registry, 0..9, &|_| true);
            assert!(!spans.is_empty());
            assert!(doc.far_is_none());
        }
    }
}
