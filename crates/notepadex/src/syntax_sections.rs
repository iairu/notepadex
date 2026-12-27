//! The outline, the runnables and the mistakes of a large document, and where
//! the things in it begin, without a syntax tree of all of it
//! ([`nex_syntax::sections`]): a tree takes up to 85 times the memory of the
//! text. The colours come from parsed parts ([`crate::syntax_window`]), which
//! begin where a thing does, so they are those of the whole.
//!
//! It is all looked for on another thread. While someone types, what was
//! found moves along with the text.

use crate::syntax::Ask;
use nex_core::text::{Bias, Rope};
use nex_core::{Document, TextState};
use nex_syntax::sections::{now, Patch, Scan, Source};
use nex_syntax::{DocSyntax, OutlineItem};
use std::ops::Range;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Weak};

/// Documents from this size (bytes) on have no tree of all of it.
pub const LARGE: usize = 1 << 20;

/// Makes what the grammar gets of a part of the text, which is as long.
pub type Read = fn(String) -> String;

/// The text as it was when the search began.
struct Snapshot {
    rope: Rope,
    read: Read,
    /// Gone when nobody waits for what is found.
    wanted: Weak<()>,
}

impl Source for Snapshot {
    fn len(&self) -> usize {
        self.rope.len()
    }
    fn part(&self, range: Range<usize>) -> String {
        let mut text = String::with_capacity(range.len());
        text.extend(self.rope.chunks_in_range(range));
        (self.read)(text)
    }
    fn floor(&self, at: usize) -> usize {
        self.rope.clip_offset(at.min(self.rope.len()), Bias::Left)
    }
    fn given_up(&self) -> bool {
        self.wanted.strong_count() == 0
    }
}

/// What was found.
enum Found {
    /// In all of the text.
    All(Scan),
    /// The same, for one that is known but for what edits did to all of it.
    Again(Option<Scan>),
    /// In what was edited.
    Part(Patch),
    /// It has to be parsed as a whole.
    Nothing,
}

struct Making {
    of: TextState,
    done: Receiver<Found>,
    /// What came, until [`Sections::update`] takes it.
    came: Option<Found>,
    _wanted: Arc<()>,
}

/// What is known of one document.
pub struct Sections {
    read: Read,
    scan: Option<Scan>,
    /// The text the places of `scan` are in.
    at: Option<TextState>,
    /// What was edited since `scan` was made: bytes of the text at `at`.
    dirty: Option<Range<usize>>,
    making: Option<Making>,
    /// It is one large thing: only a whole tree will do.
    refused: bool,
    /// An edit may have changed what is far after it, such as a bracket
    /// around it: all of the text is to be looked through again.
    unsure: bool,
    /// It was, and something was open then: it is looked through once more
    /// after the next edit.
    doubt: bool,
    /// How often something came.
    arrived: u64,
    /// The outline as a list, for who asks for it again and again, and the
    /// text and the number of `arrived` it is of.
    listed: Option<(TextState, u64, Arc<Vec<OutlineItem>>)>,
}

impl Sections {
    pub fn new(read: Read) -> Sections {
        Sections {
            read,
            scan: None,
            at: None,
            dirty: None,
            making: None,
            refused: false,
            unsure: false,
            doubt: false,
            arrived: 0,
            listed: None,
        }
    }

    /// Whether the document cannot be looked at in parts.
    pub fn refused(&self) -> bool {
        self.refused
    }

    /// What there is, moved along with the text.
    pub fn scan(&self) -> Option<&Scan> {
        self.scan.as_ref()
    }

    /// All items of the outline there is, for [`Ask::Now`] made once.
    pub fn outline(&mut self, ask: Ask) -> Arc<Vec<OutlineItem>> {
        let (Some(scan), Some(at)) = (&self.scan, &self.at) else {
            return Arc::default();
        };
        if ask == Ask::Now {
            return Arc::new(scan.outline.to_vec());
        }
        match &self.listed {
            Some((of, n, items)) if of == at && *n == self.arrived => items.clone(),
            _ => {
                let items = Arc::new(scan.outline.to_vec());
                self.listed = Some((at.clone(), self.arrived, items.clone()));
                items
            }
        }
    }

    /// Whether that is of the text as it is.
    pub fn current(&self) -> bool {
        self.scan.is_some() && self.dirty.is_none()
    }

    /// Whether nothing at all is known of it.
    pub fn unknown(&self) -> bool {
        self.scan.as_ref().is_none_or(|s| s.starts.is_empty())
    }

    /// A number that changes when something came from the background.
    pub fn arrived(&self) -> u64 {
        self.arrived
    }

    /// Looks whether what is being made is there. Whether it is not.
    pub fn poll(&mut self) -> bool {
        let Some(m) = &mut self.making else {
            return false;
        };
        if m.came.is_none() {
            match m.done.try_recv() {
                Ok(came) => m.came = Some(came),
                Err(TryRecvError::Empty) => return true,
                // it panicked: a whole tree may do better
                Err(TryRecvError::Disconnected) => m.came = Some(Found::Nothing),
            }
        }
        false
    }

    /// Takes what has come, and brings it all to the text of `doc`, whose
    /// parser is `syntax`.
    pub fn update(&mut self, syntax: &DocSyntax, doc: &Document) {
        self.poll();
        self.follow(doc);
        let Some(m) = self.making.take_if(|m| m.came.is_some()) else {
            return;
        };
        // what was edited meanwhile
        let edits = match doc.is_state(&m.of) {
            true => Some(Vec::new()),
            false => doc.edits_since(&m.of),
        };
        let edited = |edits: &[(Range<usize>, Range<usize>)]| {
            Some(edits.first()?.1.start..edits.last()?.1.end)
        };
        self.arrived += 1;
        match (m.came, edits, &mut self.scan) {
            (Some(Found::All(mut scan)), Some(edits), _) => {
                if !edits.is_empty() {
                    scan.follow(&edits);
                }
                nex_syntax::drop_behind(self.scan.replace(scan));
                self.at = Some(doc.text_state());
                self.dirty = edited(&edits);
            }
            (Some(Found::Part(mut patch)), Some(edits), Some(scan)) => {
                if !edits.is_empty() {
                    patch.follow(&edits);
                }
                let sure = scan.apply(patch, syntax.config(), doc.len_bytes());
                self.unsure |= !sure || self.doubt;
                self.dirty = edited(&edits);
            }
            // while something is open that will be closed, what there was
            // before says more
            (Some(Found::Again(Some(mut new))), Some(edits), Some(scan))
                if !new.unclosed() || new.errors.len() < scan.errors.len() =>
            {
                self.doubt = false;
                if !edits.is_empty() {
                    new.follow(&edits);
                }
                nex_syntax::drop_behind(std::mem::replace(scan, new));
            }
            (Some(Found::Again(_)), ..) => self.doubt = true,
            (Some(Found::Nothing), ..) => self.refused = true,
            // it is of a text too long ago
            _ => {}
        }
    }

    /// Moves what there is along with the text.
    fn follow(&mut self, doc: &Document) {
        let Some(at) = self.at.as_ref().filter(|at| !doc.is_state(at)) else {
            return;
        };
        if at.lineage() != doc.lineage() {
            // another text
            *self = Sections::new(self.read);
            return;
        }
        match (doc.edits_since(at), &mut self.scan) {
            (Some(edits), Some(scan)) => {
                if let (Some(first), Some(last)) = (edits.first(), edits.last()) {
                    let new = first.1.start..last.1.end;
                    scan.follow(&edits);
                    self.dirty = Some(match self.dirty.take() {
                        Some(d) => {
                            let (a, b) = (now(&edits, d.start), now(&edits, d.end));
                            a.min(new.start)..b.max(new.end)
                        }
                        None => new,
                    });
                }
            }
            // too many edits to tell: all of it is looked through again
            _ => {
                self.scan = Some(Scan::default());
                self.dirty = Some(0..doc.len_bytes());
            }
        }
        self.at = Some(doc.text_state());
    }

    /// Has the text looked through, or what was edited in it, unless that is
    /// done or being done. `syntax` is of the language of `doc`.
    pub fn begin(&mut self, syntax: &DocSyntax, doc: &Document) {
        if self.making.is_some() || self.refused || !self.wants_more() {
            return;
        }
        let again = self.current();
        self.unsure &= !again;
        let wanted = Arc::new(());
        let text = Snapshot {
            rope: doc.rope().clone(),
            read: self.read,
            wanted: Arc::downgrade(&wanted),
        };
        // (when all of it was replaced, nothing but the start of the text is
        // left to go on from. After a lot of edits, or one at each end, it
        // still has things in it, even if one is left open just now)
        let old = self.scan.as_ref().zip(self.dirty.clone());
        let old = old.filter(|(s, d)| s.starts.len() != 1 || d.len() < text.len());
        let old = old.map(|(s, d)| (s.known(), d));
        let done = syntax.behind(move |config| match old {
            None if again => Found::Again(Scan::new(config, &text)),
            Some((known, dirty)) => {
                let patch = Scan::again(&known, config, &text, dirty);
                patch.map_or(Found::Nothing, Found::Part)
            }
            None => Scan::new(config, &text).map_or(Found::Nothing, Found::All),
        });
        self.making = Some(Making {
            of: doc.text_state(),
            done,
            came: None,
            _wanted: wanted,
        });
    }

    /// Waits until all is known of the text as it is, or it is refused.
    pub fn finish(&mut self, syntax: &DocSyntax, doc: &Document) {
        self.update(syntax, doc);
        while !self.refused && (self.wants_more() || self.is_checking()) {
            self.begin(syntax, doc);
            if let Some(m) = self.making.as_mut().filter(|m| m.came.is_none()) {
                m.came = Some(m.done.recv().unwrap_or(Found::Nothing));
            }
            self.update(syntax, doc);
        }
    }

    /// Whether there is something to look through.
    pub fn wants_more(&self) -> bool {
        !self.current() || self.unsure
    }

    /// Whether all of the text is being looked through again.
    fn is_checking(&self) -> bool {
        self.current() && self.making.is_some()
    }

    /// About how many bytes it takes.
    pub fn weight(&self) -> usize {
        self.scan.as_ref().map_or(0, Scan::weight)
    }
}
