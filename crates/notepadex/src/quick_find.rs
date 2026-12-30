//! Finding in large documents: a search for a plain text goes through the
//! document piece by piece, without a copy of the whole of it, and stops at
//! the first match it needs. Regular expressions get the whole text, for
//! they may look anywhere.
//!
//! A search of a large document runs in the background ([`Job`]): on another
//! thread, or in a worker in the web app. `find_ops` starts them and does
//! what they are for.

use crate::find::{Mode, Query};
use crate::hits::Hits;
use fancy_regex::Regex;
use nex_core::SearchText;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

/// Bytes of the text searched at once.
const PIECE: usize = 1 << 20;

/// A match: byte range of the text.
pub type Found = (usize, usize);

/// What Replace All replaces: byte ranges of the text, in order, and what
/// comes there.
pub type Replacements = Vec<(std::ops::Range<usize>, String)>;

/// Tells a search that nobody waits for it any more.
pub type Stop = AtomicBool;

/// A query made ready.
pub struct Finder {
    /// "Match whole word only" is left out for a plain text: checking the
    /// matches is many times faster.
    re: Regex,
    whole_word: bool,
    /// The most bytes a match has, for a plain text.
    longest: Option<usize>,
}

/// Part of the text, from byte `base` on.
struct Hay {
    base: usize,
    text: String,
}

impl Finder {
    pub fn new(q: &Query) -> Result<Finder, String> {
        let plain = q.mode != Mode::Regex;
        let longest = plain.then(|| {
            let chars = match q.mode {
                Mode::Extended => crate::find::expand_escapes(&q.text).chars().count(),
                _ => q.text.chars().count(),
            };
            // a letter's other case may be longer than itself
            chars * 4
        });
        let re = Query {
            whole_word: q.whole_word && !plain,
            ..q.clone()
        }
        .regex()?;
        Ok(Finder {
            re,
            whole_word: q.whole_word && plain,
            longest,
        })
    }

    /// The text where the matches that begin in `from..to` are.
    fn hay(&self, text: &SearchText, from: usize, to: usize) -> Hay {
        let (a, b) = match self.longest {
            // and the chars around them, for whole words
            Some(n) => (text.floor(from.saturating_sub(4)), text.ceil(to + n + 4)),
            None => (0, text.len()),
        };
        Hay {
            base: a,
            text: text.slice(a..b),
        }
    }

    /// The first match in `hay` that begins at `at` or after it.
    fn first_in(&self, hay: &Hay, at: usize) -> Option<Found> {
        let mut at = at - hay.base;
        loop {
            let m = self.re.find_from_pos(&hay.text, at).ok()??;
            let (a, b) = (m.start(), m.end());
            if !self.whole_word || is_apart(&hay.text, a, b) {
                return Some((hay.base + a, hay.base + b));
            }
            at = after(&hay.text, a)?;
        }
    }

    /// The first match that begins in `from..=last` and is not `not`.
    pub fn next(
        &self,
        text: &SearchText,
        from: usize,
        last: usize,
        not: Option<Found>,
        stop: &Stop,
    ) -> Option<Found> {
        let last = last.min(text.len());
        let mut from = from;
        while from <= last && !stop.load(Ordering::Relaxed) {
            let to = self.piece_end(text, from).min(last + 1);
            let hay = self.hay(text, from, to);
            let mut found = self.first_in(&hay, from);
            if found.is_some() && found == not {
                found = found
                    .and_then(|m| after(&hay.text, m.0 - hay.base))
                    .and_then(|at| self.first_in(&hay, hay.base + at));
            }
            if let Some(m) = found.filter(|m| m.0 < to) {
                return Some(m);
            }
            from = to;
        }
        None
    }

    /// Where the piece that begins at `from` ends: past the text's end for
    /// the last one.
    fn piece_end(&self, text: &SearchText, from: usize) -> usize {
        if self.longest.is_none() || from + PIECE >= text.len() {
            text.len() + 1
        } else {
            text.ceil(from + PIECE)
        }
    }

    /// The last match that ends at `end` or before it, begins before
    /// `before` and is not `not`.
    pub fn previous(
        &self,
        text: &SearchText,
        end: usize,
        before: usize,
        not: Option<Found>,
        stop: &Stop,
    ) -> Option<Found> {
        let good = |m: &Found| m.1 <= end && m.0 < before && Some(*m) != not;
        if self.longest.is_none() {
            // where a match begins depends on those before it
            let mut last = None;
            self.each(text, 0, end, stop, |m| {
                if good(&m) {
                    last = Some(m);
                }
            });
            return last;
        }
        let mut to = end;
        while to > 0 && !stop.load(Ordering::Relaxed) {
            let from = text.floor(to.saturating_sub(PIECE));
            let hay = self.hay(text, from, to);
            let mut last = None;
            let mut at = Some(from);
            while let Some(m) = at.and_then(|at| self.first_in(&hay, at)) {
                if m.0 >= to {
                    break;
                }
                if good(&m) {
                    last = Some(m);
                }
                // matches may overlap: the one nearest to the end counts
                at = after(&hay.text, m.0 - hay.base).map(|at| hay.base + at);
            }
            if last.is_some() {
                return last;
            }
            to = from;
        }
        None
    }

    /// Every match in `lo..hi`, one after the other, empty ones too.
    pub fn each(
        &self,
        text: &SearchText,
        lo: usize,
        hi: usize,
        stop: &Stop,
        mut f: impl FnMut(Found),
    ) {
        let mut at = lo;
        while at <= hi {
            let to = self.piece_end(text, at);
            let hay = self.hay(text, at, to);
            loop {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let Some((a, b)) = self.first_in(&hay, at).filter(|m| m.0 < to) else {
                    break;
                };
                if b > hi {
                    return;
                }
                f((a, b));
                at = if b > a {
                    b
                } else {
                    match after(&hay.text, b - hay.base) {
                        Some(next) => hay.base + next,
                        None => return,
                    }
                };
                if at >= to {
                    break;
                }
            }
            at = at.max(to);
        }
    }

    /// What Replace All makes of `lo..hi`: the ranges replaced, and what
    /// comes there. Told to stop, those found until then.
    pub fn replacements(
        &self,
        q: &Query,
        with: &str,
        text: &SearchText,
        lo: usize,
        hi: usize,
        stop: &Stop,
    ) -> Result<Replacements, String> {
        if !self.is_plain() {
            return crate::find::replacements(q, with, &text.slice(0..text.len()), lo, hi);
        }
        let with = match q.mode {
            Mode::Extended => crate::find::expand_escapes(with),
            _ => with.to_string(),
        };
        let mut out = Vec::new();
        self.each(text, lo, hi, stop, |(a, b)| out.push((a..b, with.clone())));
        Ok(out)
    }

    /// Whether a match is at most a piece of text: [`Finder::around`] can
    /// then show it alone.
    pub fn is_plain(&self) -> bool {
        self.longest.is_some()
    }

    /// The text a match at `a..b` needs around it to be one, and where that
    /// text begins.
    pub fn around(&self, text: &SearchText, a: usize, b: usize) -> (usize, String) {
        let hay = self.hay(text, a, b);
        (hay.base, hay.text)
    }
}

/// The start of the char after the one at `at`; none at the end.
fn after(text: &str, at: usize) -> Option<usize> {
    text[at..].chars().next().map(|c| at + c.len_utf8())
}

/// Whether no char of a word (`\w`) is right before or after `a..b`.
fn is_apart(text: &str, a: usize, b: usize) -> bool {
    let before = text[..a].chars().next_back();
    let after = text[b..].chars().next();
    !before.is_some_and(is_word) && !after.is_some_and(is_word)
}

/// `\w` of the regular expressions.
fn is_word(c: char) -> bool {
    static WORD: std::sync::LazyLock<Option<Regex>> =
        std::sync::LazyLock::new(|| Regex::new(r"\w").ok());
    if c.is_ascii() {
        return c.is_ascii_alphanumeric() || c == '_';
    }
    let word = WORD.as_ref();
    word.is_some_and(|w| w.is_match(c.encode_utf8(&mut [0; 4])).unwrap_or(false))
}

// ----- in the background ------------------------------------------------------

/// Documents up to this many bytes are searched at once.
const LARGE: usize = if cfg!(target_arch = "wasm32") {
    128 << 10
} else {
    1 << 20
};

/// How long the window waits for a search before it goes on without it:
/// most are over by then, and what they found shows in the same frame.
#[cfg(not(target_arch = "wasm32"))]
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(12);

/// A search that can be done elsewhere: on another thread, or in the web app
/// in a worker, which has a memory of its own and gets copies of it and of
/// the text ([`serve`]).
pub trait Work: Serialize + DeserializeOwned + Send + 'static {
    /// Its number in [`serve`].
    const KIND: u8;
    type Answer: Serialize + DeserializeOwned + Send + 'static;

    fn run(&self, text: &SearchText, stop: &Stop) -> Self::Answer;
}

/// Where Find Next and the like go.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Goal {
    /// From the selection `at`, in the bytes `within`.
    Next {
        at: Found,
        within: Found,
        backward: bool,
        wrap: bool,
    },
    /// The first match from `start` on that is not empty, in the bytes
    /// `within`: what is typed in the inline bar.
    Typed { start: usize, within: Found },
    /// Incremental Search, from `start` on or back.
    Step { start: usize, back: bool },
}

/// The match gone to, in chars, and whether the search went past an end of
/// the document.
pub type Went = Option<((usize, usize), bool)>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Go {
    pub query: Query,
    pub goal: Goal,
}

impl Work for Go {
    const KIND: u8 = 0;
    type Answer = Went;

    fn run(&self, text: &SearchText, stop: &Stop) -> Went {
        let finder = Finder::new(&self.query).ok()?;
        let (found, wrapped) = match self.goal {
            Goal::Next {
                at: (a, b),
                within: (lo, hi),
                backward,
                wrap,
            } => {
                let not = Some((a, b));
                let inside = |m: &Found| m.0 >= lo && m.1 <= hi;
                let (first, again) = if backward {
                    let end = a.min(hi);
                    let first = finder.previous(text, end, end.max(1), not, stop);
                    let first = first.filter(inside);
                    let again = || finder.previous(text, hi, usize::MAX, None, stop);
                    (first, (wrap && first.is_none()).then(again))
                } else {
                    let first = finder.next(text, b.max(lo), hi, not, stop);
                    let first = first.filter(inside);
                    let again = || finder.next(text, lo, b.min(hi), None, stop);
                    (first, (wrap && first.is_none()).then(again))
                };
                let again = again.flatten().filter(inside);
                first.map(|m| (m, false)).or(again.map(|m| (m, true)))
            }
            Goal::Typed {
                start,
                within: (lo, hi),
            } => {
                let inside = |m: &Found| m.1 <= hi && m.1 > m.0;
                let first = finder.next(text, start, hi, None, stop).filter(inside);
                let again = || finder.next(text, lo, start, None, stop).filter(inside);
                first.or_else(again).map(|m| (m, false))
            }
            Goal::Step { start, back: true } => finder
                .previous(text, start, usize::MAX, None, stop)
                .or_else(|| finder.previous(text, text.len(), usize::MAX, None, stop))
                .map(|m| (m, false)),
            Goal::Step { start, back: false } => finder
                .next(text, start, text.len(), None, stop)
                .or_else(|| finder.next(text, 0, start, None, stop))
                .map(|m| (m, false)),
        }?;
        let rope = text.rope();
        let chars = (rope.offset_to_char(found.0), rope.offset_to_char(found.1));
        Some((chars, wrapped))
    }
}

/// How many matches are in the bytes `within`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Count {
    pub query: Query,
    pub within: Found,
}

impl Work for Count {
    const KIND: u8 = 1;
    type Answer = usize;

    fn run(&self, text: &SearchText, stop: &Stop) -> usize {
        let mut n = 0;
        if let Ok(finder) = Finder::new(&self.query) {
            finder.each(text, self.within.0, self.within.1, stop, |_| n += 1);
        }
        n
    }
}

/// Every match in the bytes `within`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Each {
    pub query: Query,
    pub within: Found,
}

impl Work for Each {
    const KIND: u8 = 2;
    type Answer = Vec<Found>;

    fn run(&self, text: &SearchText, stop: &Stop) -> Vec<Found> {
        let mut found = Vec::new();
        if let Ok(finder) = Finder::new(&self.query) {
            finder.each(text, self.within.0, self.within.1, stop, |m| found.push(m));
        }
        found
    }
}

/// What Replace All replaces in the bytes `within`, or everywhere.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Replace {
    pub query: Query,
    pub with: String,
    pub within: Option<Found>,
}

impl Work for Replace {
    const KIND: u8 = 3;
    type Answer = Result<Replacements, String>;

    fn run(&self, text: &SearchText, stop: &Stop) -> Self::Answer {
        let finder = Finder::new(&self.query)?;
        let (lo, hi) = self.within.unwrap_or((0, text.len()));
        finder.replacements(&self.query, &self.with, text, lo, hi, stop)
    }
}

/// Find All: the hits in the bytes `within`, or everywhere.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct List {
    pub query: Query,
    pub within: Option<Found>,
    pub one_per_line: bool,
}

impl Work for List {
    const KIND: u8 = 4;
    type Answer = Hits;

    fn run(&self, text: &SearchText, _stop: &Stop) -> Hits {
        let Ok(matcher) = crate::file_search::Matcher::new(&self.query) else {
            return Hits::default();
        };
        let text = text.slice(0..text.len());
        let (lo, hi) = self.within.unwrap_or((0, text.len()));
        crate::hits::hits_at(&text, &matcher.find(&text, lo, hi), self.one_per_line)
    }
}

/// Every match that is not empty, in chars, and the lines they begin on, for
/// the marks along the scroll bar.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Places {
    pub query: Query,
}

impl Work for Places {
    const KIND: u8 = 5;
    type Answer = (Vec<(usize, usize)>, Vec<usize>);

    fn run(&self, text: &SearchText, _stop: &Stop) -> Self::Answer {
        let all = text.slice(0..text.len());
        let ranges = crate::find::find_chars(&self.query, &all, 0, usize::MAX);
        // an empty match (`^`, `x*`) marks nothing
        let mut ranges = ranges.unwrap_or_default();
        ranges.retain(|(a, b)| b > a);
        let rope = text.rope();
        let line_of = |at| rope.offset_to_point(rope.char_to_offset(at)).row as usize;
        let mut lines: Vec<usize> = ranges.iter().map(|r| line_of(r.0)).collect();
        lines.dedup();
        (ranges, lines)
    }
}

/// A search in the background. Dropped, it stops.
#[derive(Debug)]
pub struct Job<T> {
    stop: std::sync::Arc<Stop>,
    answer: std::sync::mpsc::Receiver<T>,
    #[cfg(target_arch = "wasm32")]
    _ticket: crate::platform::web_work::Ticket,
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// What [`run`] came to.
pub enum Outcome<T> {
    Done(T),
    Later(Job<T>),
}

/// Does `work` on a text and makes of what it found what `then` gives: right
/// away when `now`, or when the text is short.
pub fn run<W: Work, T: Send + 'static>(
    ctx: &egui::Context,
    text: SearchText,
    now: bool,
    work: W,
    then: impl FnOnce(&SearchText, W::Answer) -> T + Send + 'static,
) -> Outcome<T> {
    if now || text.len() <= LARGE || !can_wait() {
        let found = work.run(&text, &Stop::default());
        return Outcome::Done(then(&text, found));
    }
    let job = later(ctx, text, work, then);
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(found) = job.answer.recv_timeout(PATIENCE) {
        return Outcome::Done(found);
    }
    Outcome::Later(job)
}

/// Whether there is something to search in the background with: not in a
/// browser without workers.
pub fn can_wait() -> bool {
    #[cfg(target_arch = "wasm32")]
    return crate::platform::web_work::can();
    #[cfg(not(target_arch = "wasm32"))]
    true
}

/// [`run`] in the background, whatever the length of the text.
#[cfg(not(target_arch = "wasm32"))]
fn later<W: Work, T: Send + 'static>(
    ctx: &egui::Context,
    text: SearchText,
    work: W,
    then: impl FnOnce(&SearchText, W::Answer) -> T + Send + 'static,
) -> Job<T> {
    let stop = std::sync::Arc::new(Stop::default());
    let (send, answer) = std::sync::mpsc::channel();
    let job = Job {
        stop: stop.clone(),
        answer,
    };
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let found = then(&text, work.run(&text, &stop));
        if send.send(found).is_ok() {
            ctx.request_repaint();
        }
    });
    job
}

#[cfg(target_arch = "wasm32")]
pub fn later<W: Work, T: Send + 'static>(
    ctx: &egui::Context,
    text: SearchText,
    work: W,
    then: impl FnOnce(&SearchText, W::Answer) -> T + Send + 'static,
) -> Job<T> {
    use crate::platform::web_work::{behind, Text, FIND};
    let what = postcard::to_stdvec(&work).unwrap_or_default();
    let head = (W::KIND, text.cr_breaks(), what);
    let (copy, here, ctx) = (text.clone(), text.clone(), ctx.clone());
    let named = Text {
        name: text.name(),
        bytes: Box::new(move || copy.to_copy()),
    };
    let (ticket, answer) = behind(
        FIND,
        &head,
        Some(named),
        move || work.run(&here, &Stop::default()),
        move |found| then(&text, found),
        move || ctx.request_repaint(),
    );
    Job {
        stop: Default::default(),
        answer,
        _ticket: ticket,
    }
}

/// In a worker of the web app: does a [`Work`] on the text, which comes along
/// unless it is the one from the time before.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn serve(head: &[u8], text: Option<Vec<u8>>) -> Vec<u8> {
    thread_local! {
        static LAST: std::cell::RefCell<Option<SearchText>> = const { std::cell::RefCell::new(None) };
    }
    fn answer<W: Work>(work: &[u8], text: &SearchText) -> Vec<u8> {
        let work = postcard::from_bytes::<W>(work).ok();
        let found = work.map(|w| w.run(text, &Stop::default()));
        found
            .and_then(|f| postcard::to_stdvec(&f).ok())
            .unwrap_or_default()
    }
    let Ok((kind, cr_breaks, work)) = postcard::from_bytes::<(u8, bool, Vec<u8>)>(head) else {
        return Vec::new();
    };
    LAST.with(|last| {
        let mut last = last.borrow_mut();
        if let Some(text) = text {
            // (the old one goes first: they are large)
            *last = None;
            let text = String::from_utf8(text).unwrap_or_default();
            *last = Some(SearchText::copied(&text, cr_breaks));
        }
        let Some(text) = &*last else {
            return Vec::new();
        };
        match kind {
            Go::KIND => answer::<Go>(&work, text),
            Count::KIND => answer::<Count>(&work, text),
            Each::KIND => answer::<Each>(&work, text),
            Replace::KIND => answer::<Replace>(&work, text),
            List::KIND => answer::<List>(&work, text),
            Places::KIND => answer::<Places>(&work, text),
            _ => Vec::new(),
        }
    })
}

impl<T> Job<T> {
    /// What it found, once it is over. An error: it never will be.
    pub fn poll(&self) -> Result<Option<T>, ()> {
        use std::sync::mpsc::TryRecvError;
        match self.answer.try_recv() {
            Ok(found) => Ok(Some(found)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find::find_chars;
    use nex_core::Document;

    fn all(f: &Finder, t: &SearchText, lo: usize, hi: usize) -> Vec<Found> {
        let mut out = Vec::new();
        f.each(t, lo, hi, &Stop::default(), |m| out.push(m));
        out
    }

    fn queries() -> Vec<Query> {
        let mut out = Vec::new();
        for (text, mode) in [
            ("ab", Mode::Normal),
            ("AA", Mode::Normal),
            ("k", Mode::Normal),
            ("é.", Mode::Normal),
            (r"b\r\n", Mode::Extended),
            (r"\w+$", Mode::Regex),
            ("^", Mode::Regex),
            ("x*", Mode::Regex),
            (r"(?<=a)b", Mode::Regex),
        ] {
            for bits in 0..4 {
                out.push(Query {
                    text: text.into(),
                    mode,
                    match_case: bits & 1 != 0,
                    whole_word: bits & 2 != 0 && mode != Mode::Regex,
                    dot_newline: false,
                });
            }
        }
        out
    }

    const TEXT: &str = "ab AB aaaa é.é. xab\r\nÉ. K\u{212A}k k éab ab\r\n\r\nab_ ab-ab";

    /// The same matches as the search of the whole text finds.
    #[test]
    fn finds_what_the_whole_search_finds() {
        for text in [TEXT, ""] {
            let doc = Document::from_bytes(text.as_bytes());
            let t = SearchText::new(&doc);
            let n = doc.len_chars();
            for q in queries() {
                let f = Finder::new(&q).unwrap();
                for (lo, hi) in [(0, n), (n / 4, n / 2), (n / 3, n)] {
                    let want: Vec<Found> = find_chars(&q, text, lo, hi)
                        .unwrap()
                        .iter()
                        .map(|&(a, b)| (doc.char_to_offset(a), doc.char_to_offset(b)))
                        .collect();
                    let (lo, hi) = (doc.char_to_offset(lo), doc.char_to_offset(hi));
                    assert_eq!(all(&f, &t, lo, hi), want, "{q:?} {lo}..{hi}");
                }
            }
        }
    }

    #[test]
    fn next_and_previous() {
        let doc = Document::from_bytes(TEXT.as_bytes());
        let t = SearchText::new(&doc);
        let stop = Stop::default();
        for q in queries() {
            let f = Finder::new(&q).unwrap();
            // every place a match can begin
            let mut places: Vec<Found> = Vec::new();
            for (i, _) in TEXT.char_indices().chain([(TEXT.len(), ' ')]) {
                places.extend(f.next(&t, i, t.len(), None, &stop));
            }
            places.dedup();
            for (i, _) in TEXT.char_indices() {
                let want = places.iter().find(|m| m.0 >= i).copied();
                assert_eq!(f.next(&t, i, t.len(), None, &stop), want, "{q:?} {i}");
                if let Some(m) = want {
                    let next = f.next(&t, m.0, t.len(), want, &stop);
                    let after = places.iter().find(|p| p.0 > m.0).copied();
                    assert_eq!(next, after, "{q:?} after {m:?}");
                }
                if f.is_plain() {
                    let want = places.iter().rfind(|m| m.1 <= i).copied();
                    assert_eq!(
                        f.previous(&t, i, usize::MAX, None, &stop),
                        want,
                        "{q:?} before {i}"
                    );
                }
            }
        }
        // the one nearest to the caret, as Notepad++
        let doc = Document::from_bytes(b"aaaaa");
        let t = SearchText::new(&doc);
        let f = Finder::new(&Query::plain("aa", true, false)).unwrap();
        assert_eq!(f.previous(&t, 5, usize::MAX, None, &stop), Some((3, 5)));
        assert_eq!(f.previous(&t, 3, usize::MAX, None, &stop), Some((1, 3)));
        assert_eq!(
            f.previous(&t, 5, usize::MAX, Some((3, 5)), &stop),
            Some((2, 4))
        );
        assert_eq!(f.next(&t, 0, 0, Some((0, 2)), &stop), None);
    }

    /// Matches across the ends of the pieces.
    #[test]
    fn across_pieces() {
        let stop = Stop::default();
        for shift in 0..8 {
            let mut text = "é".repeat((PIECE - 8) / 2);
            text.push_str(&"-".repeat(shift));
            text.push_str(" needle needle ");
            text.push_str(&"é".repeat(PIECE));
            text.push_str(" Needle");
            let doc = Document::from_bytes(text.as_bytes());
            let t = SearchText::new(&doc);
            let at: Vec<Found> = text
                .to_lowercase()
                .match_indices("needle")
                .map(|(i, m)| (i, i + m.len()))
                .collect();
            for whole in [false, true] {
                let f = Finder::new(&Query::plain("needle", false, whole)).unwrap();
                assert_eq!(all(&f, &t, 0, t.len()), at);
                assert_eq!(f.next(&t, 0, t.len(), None, &stop), Some(at[0]));
                assert_eq!(f.next(&t, at[1].1, t.len(), None, &stop), Some(at[2]));
                assert_eq!(
                    f.previous(&t, t.len(), usize::MAX, None, &stop),
                    Some(at[2])
                );
                assert_eq!(
                    f.previous(&t, at[2].0, usize::MAX, None, &stop),
                    Some(at[1])
                );
                assert_eq!(
                    f.previous(&t, at[1].0, usize::MAX, None, &stop),
                    Some(at[0])
                );
                assert_eq!(f.previous(&t, at[0].0, usize::MAX, None, &stop), None);
            }
        }
    }

    /// A worker of the web app finds what the page would, also in the text it
    /// got the time before.
    #[test]
    fn a_worker_finds_the_same() {
        fn both<W: Work>(work: &W, t: &SearchText, send: bool) {
            let what = postcard::to_stdvec(work).unwrap();
            let head = postcard::to_stdvec(&(W::KIND, t.cr_breaks(), what)).unwrap();
            let got = serve(&head, send.then(|| t.to_copy()));
            let want = postcard::to_stdvec(&work.run(t, &Stop::default())).unwrap();
            assert_eq!(got, want, "{}", W::KIND);
            assert!(postcard::from_bytes::<W::Answer>(&got).is_ok());
        }
        for text in [TEXT, "a ab\rAB\rab", ""] {
            let doc = Document::from_bytes(text.as_bytes());
            let t = SearchText::new(&doc);
            let within = (0, t.len());
            for (i, query) in queries().into_iter().enumerate() {
                let goals = [
                    Goal::Next {
                        at: (0, 0),
                        within,
                        backward: i % 2 == 0,
                        wrap: true,
                    },
                    Goal::Typed { start: 0, within },
                    Goal::Step {
                        start: 0,
                        back: true,
                    },
                ];
                for goal in goals {
                    let query = query.clone();
                    both(&Go { query, goal }, &t, i == 0);
                }
                let q = || query.clone();
                both(&Count { query: q(), within }, &t, false);
                both(&Each { query: q(), within }, &t, false);
                let replace = Replace {
                    query: q(),
                    with: "$0é".into(),
                    within: None,
                };
                both(&replace, &t, false);
                let list = List {
                    query: q(),
                    within: None,
                    one_per_line: i % 2 == 0,
                };
                both(&list, &t, false);
                both(&Places { query: q() }, &t, false);
            }
        }
    }
}
