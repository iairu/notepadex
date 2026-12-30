//! A document's text for a search on another thread: it is not copied, and
//! the ranges found become marks that follow the edits made meanwhile.

use crate::document::external;
use crate::Document;
use std::ops::Range;
use std::sync::Arc;
use text::{Anchor, Bias, BufferSnapshot, Point, Rope};

/// The text of a document at one moment. Offsets are bytes of
/// [`Document::rope`].
#[derive(Clone)]
pub struct SearchText {
    rope: Rope,
    /// None for a copy ([`SearchText::copied`]), which makes no marks.
    snapshot: Option<BufferSnapshot>,
    cr_breaks: bool,
    lineage: u64,
    epoch: u32,
    revision: u64,
}

/// Ranges found in a [`SearchText`], for [`Document::put_marks`].
#[derive(Debug)]
pub struct FoundMarks {
    pub(crate) lineage: u64,
    /// Which buffer of the document the anchors are of.
    pub(crate) epoch: u32,
    pub(crate) ranges: Arc<[(Anchor, Anchor)]>,
    /// The starts of their lines, each once.
    pub(crate) lines: Vec<Anchor>,
}

impl FoundMarks {
    /// See [`Document::lineage`].
    pub fn lineage(&self) -> u64 {
        self.lineage
    }
}

impl SearchText {
    pub fn new(doc: &Document) -> SearchText {
        let snapshot = doc.buffer().snapshot().clone();
        SearchText {
            rope: snapshot.as_rope().clone(),
            snapshot: Some(snapshot),
            cr_breaks: doc.cr_breaks(),
            lineage: doc.lineage(),
            epoch: doc.epoch(),
            revision: doc.revision(),
        }
    }

    /// The text again, from the bytes of its [`rope`](Self::rope): in a
    /// worker of the web app, which has a memory of its own.
    pub fn copied(text: &str, cr_breaks: bool) -> SearchText {
        SearchText {
            rope: Rope::from(text),
            snapshot: None,
            cr_breaks,
            lineage: 0,
            epoch: 0,
            revision: 0,
        }
    }

    /// The text of a file that is no document.
    pub fn file(text: &str) -> SearchText {
        use std::sync::atomic::{AtomicU64, Ordering};
        static FILES: AtomicU64 = AtomicU64::new(1);
        SearchText {
            // (documents begin at 1)
            lineage: 0,
            revision: FILES.fetch_add(1, Ordering::Relaxed),
            ..SearchText::copied(text, false)
        }
    }

    /// The bytes for [`copied`](Self::copied).
    pub fn to_copy(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.len());
        for chunk in self.rope.chunks() {
            out.extend_from_slice(chunk.as_bytes());
        }
        out
    }

    /// What no other text is called.
    pub fn name(&self) -> String {
        format!("{}.{}.{}", self.lineage, self.epoch, self.revision)
    }

    /// See [`Document::cr_breaks`].
    pub fn cr_breaks(&self) -> bool {
        self.cr_breaks
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    /// See [`Document::lineage`].
    pub fn lineage(&self) -> u64 {
        self.lineage
    }

    /// Length in bytes.
    pub fn len(&self) -> usize {
        self.rope().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The char boundary at or before `offset`.
    pub fn floor(&self, offset: usize) -> usize {
        self.rope().clip_offset(offset.min(self.len()), Bias::Left)
    }

    /// The char boundary at or after `offset`.
    pub fn ceil(&self, offset: usize) -> usize {
        self.rope().clip_offset(offset.min(self.len()), Bias::Right)
    }

    /// The text of `range`, which is of char boundaries, as
    /// [`Document::text`] gives it.
    pub fn slice(&self, range: Range<usize>) -> String {
        let mut out = String::with_capacity(range.len());
        out.extend(self.rope().chunks_in_range(range));
        external(out, self.cr_breaks)
    }

    /// Marks for `ranges`, which are in order and apart; with `lines` also
    /// the bookmarks of their lines. Empty ranges only count for these.
    pub fn marks(&self, ranges: &[(usize, usize)], lines: bool) -> FoundMarks {
        let Some(s) = &self.snapshot else {
            return FoundMarks {
                lineage: self.lineage,
                epoch: self.epoch,
                ranges: Arc::default(),
                lines: Vec::new(),
            };
        };
        let mut starts = Vec::new();
        if lines {
            let mut last = None;
            for &(a, _) in ranges {
                let row = self.rope().offset_to_point(a).row;
                if last != Some(row) {
                    last = Some(row);
                    starts.push(s.anchor_after(Point::new(row, 0)));
                }
            }
        }
        FoundMarks {
            lineage: self.lineage,
            epoch: self.epoch,
            ranges: ranges
                .iter()
                .filter(|(a, b)| a < b)
                .map(|&(a, b)| (s.anchor_after(a), s.anchor_before(b)))
                .collect(),
            lines: starts,
        }
    }
}
