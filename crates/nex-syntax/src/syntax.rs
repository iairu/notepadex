//! The syntax tree of one document, kept up to date as the text changes,
//! and the highlights of any part of it.

use crate::errors::SyntaxError;
use crate::registry::{HighlightConfig, Registry};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use streaming_iterator::StreamingIterator;
use tree_sitter::{InputEdit, Node, Parser, Point, QueryCursor, Tree};

/// Injections nest this deep at most (Markdown > HTML > JavaScript >
/// regex).
const MAX_DEPTH: usize = 4;

/// Trees of injected languages that are kept over an edit at most.
const MAX_INJECTED: usize = 2000;

/// A run of text and the style key it is drawn with
/// ([`Registry::key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub key: u32,
}

/// Texts of fewer bytes are always parsed at once.
#[cfg(not(target_arch = "wasm32"))]
const SHORT: usize = 32 << 10;
/// How long parsing an edit may keep the caller waiting; a parse that
/// takes longer is made in the background.
#[cfg(not(target_arch = "wasm32"))]
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(2);

/// An injected language and its tree.
type Injected = (Arc<HighlightConfig>, Tree);

/// One document's tree.
pub struct DocSyntax {
    config: Arc<HighlightConfig>,
    parser: Parser,
    /// While a parse is [`pending`](Self::pending) this is the tree from
    /// before the edits, moved along with the text.
    tree: Option<Tree>,
    text: Arc<String>,
    /// Trees of injected languages, by language and range; those whose
    /// text an edit touches are dropped.
    injected: HashMap<(String, usize, usize), Option<Injected>>,
    #[cfg(not(target_arch = "wasm32"))]
    job: Option<Job>,
    /// Called when a parse in the background is done.
    #[cfg(not(target_arch = "wasm32"))]
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// What [`DocSyntax::items_behind`] makes.
#[derive(Default)]
pub struct Items {
    pub outline: Vec<crate::outline::OutlineItem>,
    pub runnables: Vec<crate::runnables::Runnable>,
}

/// A parse in the background.
#[cfg(not(target_arch = "wasm32"))]
struct Job {
    /// The parser comes back with the tree.
    done: std::sync::mpsc::Receiver<(Parser, Option<Tree>)>,
    /// The edits made since it began.
    edits: Vec<InputEdit>,
}

impl DocSyntax {
    pub fn new(registry: &mut Registry, config: Arc<HighlightConfig>) -> DocSyntax {
        let mut parser = registry.parser(&config);
        let _ = parser.set_language(&config.language);
        DocSyntax {
            config,
            parser,
            tree: None,
            text: Arc::default(),
            injected: HashMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            job: None,
            #[cfg(not(target_arch = "wasm32"))]
            wake: registry.wake.clone(),
        }
    }

    pub fn config(&self) -> &Arc<HighlightConfig> {
        &self.config
    }

    pub fn tree(&self) -> Option<&Tree> {
        self.tree.as_ref()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether the tree is not that of the text yet: a long parse goes on
    /// in the background. The highlights are those of the tree before,
    /// moved along with the text, until [`poll`](Self::poll) finds it done.
    pub fn pending(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.job.is_some();
        #[cfg(target_arch = "wasm32")]
        false
    }

    /// Takes the tree a parse in the background made, when it is done.
    pub fn poll(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::sync::mpsc::TryRecvError;
            let Some(job) = &self.job else { return };
            let (parser, tree) = match job.done.try_recv() {
                Ok((parser, tree)) => (Some(parser), tree),
                Err(TryRecvError::Empty) => return,
                // it panicked: the tree there is will do until the next edit
                Err(TryRecvError::Disconnected) => (None, None),
            };
            let edits = self.job.take().map(|j| j.edits).unwrap_or_default();
            if let Some(parser) = parser {
                self.parser = parser;
            }
            if let Some(mut tree) = tree {
                for e in &edits {
                    tree.edit(e);
                }
                self.tree = Some(tree);
                if !edits.is_empty() {
                    self.parse();
                }
            }
        }
    }

    /// Waits for the parse in the background, if there is one.
    pub fn finish(&mut self) {
        while self.pending() {
            self.poll();
            std::thread::yield_now();
        }
    }

    /// The runnables of the text as last set (see [`crate::runnables`]);
    /// empty when the language has no runnables query.
    pub fn runnables(&self) -> Vec<crate::runnables::Runnable> {
        match (self.config.runnables(), &self.tree) {
            (Some(config), Some(tree)) => crate::runnables::runnables(config, tree, &self.text),
            _ => Vec::new(),
        }
    }

    /// The outline of the text as last set (see [`crate::outline`]); empty
    /// when the language has no outline query.
    pub fn outline(&self) -> Vec<crate::outline::OutlineItem> {
        match (self.config.outline(), &self.tree) {
            (Some(config), Some(tree)) => crate::outline::outline(config, tree, &self.text, false),
            _ => Vec::new(),
        }
    }

    /// The [`outline`](Self::outline) and the [`runnables`](Self::runnables)
    /// made in the background, for a text too long to wait for them.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn items_behind(&self) -> std::sync::mpsc::Receiver<Items> {
        let (send, done) = std::sync::mpsc::channel();
        let config = self.config.clone();
        let (text, tree) = (self.text.clone(), self.tree.clone());
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let mut items = Items::default();
            if let Some(tree) = &tree {
                if let Some(c) = config.outline() {
                    items.outline = crate::outline::outline(c, tree, &text, false);
                }
                if let Some(c) = config.runnables() {
                    items.runnables = crate::runnables::runnables(c, tree, &text);
                }
            }
            drop(text);
            let _ = send.send(items);
            if let Some(wake) = wake {
                wake();
            }
        });
        done
    }

    /// How many bytes of the text are in errors: what the grammar could not
    /// make sense of.
    pub fn error_bytes(&self) -> usize {
        let Some(tree) = &self.tree else { return 0 };
        let mut sum = 0;
        let mut cursor = tree.walk();
        loop {
            let node = cursor.node();
            if node.is_error() {
                sum += node.end_byte() - node.start_byte();
            } else if node.has_error() && cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return sum;
                }
            }
        }
    }

    /// The mistakes in the syntax of the text as last set (see
    /// [`crate::errors`]).
    pub fn errors(&self) -> Vec<SyntaxError> {
        match &self.tree {
            Some(tree) => crate::errors::check(&self.config.name, tree, &self.text),
            None => Vec::new(),
        }
    }

    /// The [`errors`](Self::errors) found in the background, for a text too
    /// long to wait for them.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn errors_behind(&self) -> std::sync::mpsc::Receiver<Vec<SyntaxError>> {
        let (send, done) = std::sync::mpsc::channel();
        let config = self.config.clone();
        let (text, tree) = (self.text.clone(), self.tree.clone());
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let found = tree.map(|tree| crate::errors::check(&config.name, &tree, &text));
            drop(text);
            let _ = send.send(found.unwrap_or_default());
            if let Some(wake) = wake {
                wake();
            }
        });
        done
    }

    /// Brings the tree up to `text`. The change from the last text is
    /// found by comparing the two, and only that part is parsed again, at
    /// once.
    pub fn set_text(&mut self, text: String) {
        self.finish();
        if self.tree.is_some() && text == *self.text {
            return;
        }
        let edit = self.tree.is_some().then(|| diff(&self.text, &text));
        self.text = Arc::new(text);
        if let Some(edit) = edit {
            self.edited(&edit);
        }
        self.parse_now();
    }

    /// Makes one edit of the text, found by the caller: `inserted` takes
    /// the place of the bytes `edit` tells. Nothing is compared, so this is
    /// what a long document is typed in with. False when the edit does not
    /// fit the text; it is unchanged then.
    ///
    /// An edit that takes long to parse (it leaves a string or a bracket
    /// open, or many places changed) is parsed in the background: see
    /// [`pending`](Self::pending).
    pub fn edit(&mut self, edit: &InputEdit, inserted: &str) -> bool {
        self.poll();
        let range = edit.start_byte..edit.old_end_byte;
        let fits = self.text.get(range.clone()).is_some()
            && edit.new_end_byte == edit.start_byte + inserted.len();
        if !fits || self.tree.is_none() {
            return false;
        }
        Arc::make_mut(&mut self.text).replace_range(range, inserted);
        self.edited(edit);
        self.parse();
        true
    }

    /// Moves the trees along with an edit of the text.
    fn edited(&mut self, edit: &InputEdit) {
        if let Some(tree) = &mut self.tree {
            tree.edit(edit);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(job) = &mut self.job {
            job.edits.push(*edit);
        }
        let injected = std::mem::take(&mut self.injected);
        if injected.len() > MAX_INJECTED {
            return;
        }
        self.injected = injected
            .into_iter()
            .filter_map(|((lang, start, end), tree)| {
                if end < edit.start_byte {
                    Some(((lang, start, end), tree))
                } else if start > edit.old_end_byte {
                    let now = |at: usize| at - edit.old_end_byte + edit.new_end_byte;
                    Some(((lang, now(start), now(end)), tree))
                } else {
                    None
                }
            })
            .collect();
    }

    /// Parses the text, starting from the tree there is.
    fn parse(&mut self) {
        if self.pending() {
            // the edits are made up for when it is done
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.text.len() >= SHORT && self.tree.is_some() {
            let _ = self.parser.set_language(&self.config.language);
            match self.parse_for(PATIENCE) {
                Some(tree) => self.tree = Some(tree),
                None => self.parse_behind(),
            }
            return;
        }
        self.parse_now();
    }

    /// Parses the text, however long it takes.
    fn parse_now(&mut self) {
        let _ = self.parser.set_language(&self.config.language);
        self.tree = self.parser.parse(&*self.text, self.tree.as_ref());
    }

    /// Parses the text, but gives up after `time`.
    #[cfg(not(target_arch = "wasm32"))]
    fn parse_for(&mut self, time: std::time::Duration) -> Option<Tree> {
        let began = std::time::Instant::now();
        let mut progress = |_: &tree_sitter::ParseState| {
            if began.elapsed() > time {
                std::ops::ControlFlow::Break(())
            } else {
                std::ops::ControlFlow::Continue(())
            }
        };
        let options = tree_sitter::ParseOptions::new().progress_callback(&mut progress);
        let text = self.text.as_bytes();
        let tree = self.parser.parse_with_options(
            &mut |at, _| text.get(at..).unwrap_or_default(),
            self.tree.as_ref(),
            Some(options),
        );
        if tree.is_none() {
            // or it would go on with this text at the next one
            self.parser.reset();
        }
        tree
    }

    /// Parses the text in the background.
    #[cfg(not(target_arch = "wasm32"))]
    fn parse_behind(&mut self) {
        let (send, done) = std::sync::mpsc::channel();
        let mut parser = std::mem::replace(&mut self.parser, Parser::new());
        let (text, tree) = (self.text.clone(), self.tree.clone());
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let tree = parser.parse(&*text, tree.as_ref());
            // before the text is handed back: an edit then need not copy it
            drop(text);
            let _ = send.send((parser, tree));
            if let Some(wake) = wake {
                wake();
            }
        });
        self.job = Some(Job {
            done,
            edits: Vec::new(),
        });
    }

    /// The highlights of `range` (bytes), without overlaps and in order.
    /// Captures for which `keep` says no are not drawn, so that what is
    /// under them (a string around an unstyled `@variable`) shows.
    pub fn highlights(
        &mut self,
        registry: &mut Registry,
        range: Range<usize>,
        keep: &dyn Fn(u32) -> bool,
    ) -> Vec<Span> {
        self.poll();
        let range = range.start.min(self.text.len())..range.end.min(self.text.len());
        if range.is_empty() {
            return Vec::new();
        }
        let Some(tree) = self.tree.clone() else {
            return Vec::new();
        };
        let mut paint = vec![u32::MAX; range.len()];
        let config = self.config.clone();
        let text = self.text.clone();
        self.paint(
            registry,
            &config,
            tree.root_node(),
            &text,
            0,
            range.clone(),
            &mut paint,
            keep,
            0,
        );
        let mut out: Vec<Span> = Vec::new();
        for (i, &key) in paint.iter().enumerate() {
            if key == u32::MAX {
                continue;
            }
            let at = range.start + i;
            match out.last_mut() {
                Some(s) if s.key == key && s.end == at => s.end = at + 1,
                _ => out.push(Span {
                    start: at,
                    end: at + 1,
                    key,
                }),
            }
        }
        out
    }

    /// Paints the captures of `root` (whose text is `text`, starting at
    /// `offset` of the document) over `paint`, which covers `range` of the
    /// document, and then what is injected into it.
    #[allow(clippy::too_many_arguments)]
    fn paint(
        &mut self,
        registry: &mut Registry,
        config: &HighlightConfig,
        root: Node,
        text: &str,
        offset: usize,
        range: Range<usize>,
        paint: &mut [u32],
        keep: &dyn Fn(u32) -> bool,
        depth: usize,
    ) {
        // the part of `text` that is shown
        let local = range.start.saturating_sub(offset)..range.end.saturating_sub(offset);
        let local = local.start.min(text.len())..local.end.min(text.len());
        if local.is_empty() {
            return;
        }
        let bytes = text.as_bytes();
        let mut found: Vec<(usize, usize, usize, u32)> = Vec::new();
        {
            let mut cursor = QueryCursor::new();
            cursor.set_byte_range(local.clone());
            let mut captures = cursor.captures(&config.highlights, root, bytes);
            while let Some((m, index)) = captures.next() {
                let c = m.captures()[*index];
                let Some(Some(key)) = config.capture_keys.get(c.index as usize) else {
                    continue;
                };
                if !keep(*key) {
                    continue;
                }
                let r = c.node.byte_range();
                found.push((r.start, r.end, m.pattern_index, *key));
            }
        }
        // outer nodes first, so that what is inside them paints over
        // them; of the patterns for the same node the last one wins
        found.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
        for (start, end, _, key) in found {
            fill(paint, &range, offset + start..offset + end, key);
        }

        if depth >= MAX_DEPTH {
            return;
        }
        let Some(injections) = &config.injections else {
            return;
        };
        let Some(content_index) = config.injection_content else {
            return;
        };
        let mut wanted: Vec<(String, usize, usize)> = Vec::new();
        {
            let mut cursor = QueryCursor::new();
            cursor.set_byte_range(local.clone());
            let mut matches = cursor.matches(injections, root, bytes);
            while let Some(m) = matches.next() {
                let mut lang = injections
                    .property_settings(m.pattern_index)
                    .iter()
                    .find(|p| &*p.key == "injection.language" || &*p.key == "language")
                    .and_then(|p| p.value.as_deref().map(str::to_string));
                let mut content = None;
                for c in m.captures() {
                    if c.index == content_index {
                        content = Some(c.node.byte_range());
                    } else if Some(c.index) == config.injection_language {
                        if let Ok(t) = c.node.utf8_text(bytes) {
                            lang = Some(t.trim().to_string());
                        }
                    }
                }
                if let (Some(lang), Some(r)) = (lang, content) {
                    if !r.is_empty() && r.start < local.end && r.end > local.start {
                        wanted.push((lang.to_lowercase(), r.start, r.end));
                    }
                }
            }
        }
        for (lang, start, end) in wanted {
            // the tree of a text that was edited since may cut a character
            let Some(inner_text) = text.get(start..end) else {
                continue;
            };
            let key = (lang.clone(), offset + start, offset + end);
            if !self.injected.contains_key(&key) {
                let parsed = self.parse_injection(registry, &lang, inner_text);
                self.injected.insert(key.clone(), parsed);
            }
            let Some(Some((inner, tree))) = self.injected.get(&key).cloned() else {
                continue;
            };
            self.paint(
                registry,
                &inner,
                tree.root_node(),
                inner_text,
                offset + start,
                range.clone(),
                paint,
                keep,
                depth + 1,
            );
        }
    }

    fn parse_injection(
        &mut self,
        registry: &mut Registry,
        lang: &str,
        text: &str,
    ) -> Option<Injected> {
        let config = registry.by_name(lang)?;
        let mut parser = if config.wasm {
            registry.parser(&config)
        } else {
            std::mem::replace(&mut self.parser, Parser::new())
        };
        let tree = parser
            .set_language(&config.language)
            .ok()
            .and_then(|_| parser.parse(text, None));
        if !config.wasm {
            self.parser = parser;
        }
        Some((config, tree?))
    }
}

fn fill(paint: &mut [u32], range: &Range<usize>, span: Range<usize>, key: u32) {
    let a = span.start.max(range.start);
    let b = span.end.min(range.end);
    if a < b {
        paint[a - range.start..b - range.start].fill(key);
    }
}

/// The single edit that turns `old` into `new`: what they do not have in
/// common between their common start and their common end.
pub fn diff(old: &str, new: &str) -> InputEdit {
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let mut start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
        start -= 1;
    }
    let room = a.len().min(b.len()) - start;
    let mut tail = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(room)
        .take_while(|(x, y)| x == y)
        .count();
    while !old.is_char_boundary(a.len() - tail) || !new.is_char_boundary(b.len() - tail) {
        tail -= 1;
    }
    let old_end = a.len() - tail;
    let new_end = b.len() - tail;
    let start_position = point_at(old, start);
    InputEdit {
        start_byte: start,
        old_end_byte: old_end,
        new_end_byte: new_end,
        start_position,
        old_end_position: advance(start_position, &old[start..old_end]),
        new_end_position: advance(start_position, &new[start..new_end]),
    }
}

fn point_at(text: &str, byte: usize) -> Point {
    advance(Point::new(0, 0), &text[..byte])
}

fn advance(mut p: Point, text: &str) -> Point {
    match text.rfind('\n') {
        Some(i) => {
            p.row += text.bytes().filter(|&c| c == b'\n').count();
            p.column = text.len() - i - 1;
        }
        None => p.column += text.len(),
    }
    p
}
