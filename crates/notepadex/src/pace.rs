//! Work that can wait while someone types in a long document.
//!
//! The outline, the fold levels, the minimap and the git marks come from
//! the whole text. Made again with every key they are what makes typing in
//! a long document slow, so while keys come in ([`QUIET`]) the ones there
//! are only move along with the text ([`nex_core::Change`]), and they are
//! made again once it rests. Short documents never wait.

use crate::app::App;
use nex_core::Document;
use std::collections::HashMap;

/// Seconds without a change after which a document rests.
const QUIET: f64 = 0.3;
/// Documents of fewer bytes do not wait.
const SHORT: usize = 4 << 10;

/// When each tab's document last changed.
#[derive(Debug, Default)]
pub struct Pace {
    now: f64,
    /// Lineage and revision seen last, and when they became that.
    seen: HashMap<u64, (u64, u64, f64)>,
}

impl Pace {
    /// Whether the document of tab `id` is being changed, so that work on
    /// all of it should wait.
    pub fn busy(&self, id: u64, doc: &Document) -> bool {
        doc.len_bytes() >= SHORT
            && self.seen.get(&id).is_some_and(|&(lineage, revision, at)| {
                // changed in this very frame, or a moment ago
                lineage == doc.lineage() && (revision != doc.revision() || self.now - at < QUIET)
            })
    }

    fn see(&mut self, id: u64, doc: &Document) {
        let state = (doc.lineage(), doc.revision());
        match self.seen.get_mut(&id) {
            Some((lineage, revision, _)) if (*lineage, *revision) == state => {}
            // opened or loaded again: nobody is typing
            Some((lineage, ..)) if *lineage != state.0 => {
                self.seen.insert(id, (state.0, state.1, f64::MIN));
            }
            Some(seen) => *seen = (state.0, state.1, self.now),
            None => {
                self.seen.insert(id, (state.0, state.1, f64::MIN));
            }
        }
    }
}

/// At the start of a frame: notes what changed, and asks for the frame
/// that makes up for the work that waits.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let pace = &mut app.pace;
    pace.now = ctx.input(|i| i.time);
    // forget closed tabs
    if pace.seen.len() > app.tabs.len() {
        let open: std::collections::HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
        pace.seen.retain(|id, _| open.contains(id));
    }
    for t in &app.tabs {
        pace.see(t.id, &t.doc);
        if pace.busy(t.id, &t.doc) {
            let left = QUIET - (pace.now - pace.seen[&t.id].2);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left.max(0.0) + 0.01));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_document_is_busy_until_it_rests() {
        let mut pace = Pace::default();
        let mut doc = Document::from_bytes(&vec![b'a'; SHORT]);
        pace.see(1, &doc);
        assert!(!pace.busy(1, &doc), "just opened");
        doc.insert("b");
        assert!(pace.busy(1, &doc), "before the frame that notes it");
        pace.now = 5.0;
        pace.see(1, &doc);
        assert!(pace.busy(1, &doc));
        pace.now = 5.0 + QUIET + 0.01;
        pace.see(1, &doc);
        assert!(!pace.busy(1, &doc));
        // loaded again
        let doc = Document::from_bytes(&vec![b'c'; SHORT]);
        assert!(!pace.busy(1, &doc));
        pace.see(1, &doc);
        assert!(!pace.busy(1, &doc));
        // a short one
        let mut doc = Document::from_bytes(b"abc");
        pace.see(2, &doc);
        doc.insert("d");
        assert!(!pace.busy(2, &doc));
    }
}
