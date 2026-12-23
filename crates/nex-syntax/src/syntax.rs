//! The syntax tree of one document, kept up to date as the text changes,
//! and the highlights of any part of it.

use crate::registry::{HighlightConfig, Registry};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use streaming_iterator::StreamingIterator;
use tree_sitter::{InputEdit, Node, Parser, Point, QueryCursor, Tree};

/// Injections nest this deep at most (Markdown > HTML > JavaScript >
/// regex).
const MAX_DEPTH: usize = 4;

/// A run of text and the style key it is drawn with
/// ([`Registry::key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub key: u32,
}

/// An injected language and its tree.
type Injected = (Arc<HighlightConfig>, Tree);

/// One document's tree.
pub struct DocSyntax {
    config: Arc<HighlightConfig>,
    parser: Parser,
    tree: Option<Tree>,
    text: String,
    /// Trees of injected languages, by language and range; dropped
    /// whenever the text changes.
    injected: HashMap<(String, usize, usize), Option<Injected>>,
}

impl DocSyntax {
    pub fn new(registry: &mut Registry, config: Arc<HighlightConfig>) -> DocSyntax {
        let mut parser = registry.parser(&config);
        let _ = parser.set_language(&config.language);
        DocSyntax {
            config,
            parser,
            tree: None,
            text: String::new(),
            injected: HashMap::new(),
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

    /// Brings the tree up to `text`. The change from the last text is
    /// found by comparing the two, and only that part is parsed again.
    pub fn set_text(&mut self, text: String) {
        if self.tree.is_some() && text == self.text {
            return;
        }
        if let Some(tree) = &mut self.tree {
            let edit = diff(&self.text, &text);
            tree.edit(&edit);
        }
        self.text = text;
        self.parse();
    }

    /// Makes one edit of the text, found by the caller: `inserted` takes
    /// the place of the bytes `edit` tells. Nothing is compared or copied,
    /// so this is what a long document is typed in with. False when the
    /// edit does not fit the text; it is unchanged then.
    pub fn edit(&mut self, edit: &InputEdit, inserted: &str) -> bool {
        let range = edit.start_byte..edit.old_end_byte;
        let fits = self.text.get(range.clone()).is_some()
            && edit.new_end_byte == edit.start_byte + inserted.len();
        let Some(tree) = self.tree.as_mut().filter(|_| fits) else {
            return false;
        };
        tree.edit(edit);
        self.text.replace_range(range, inserted);
        self.parse();
        true
    }

    fn parse(&mut self) {
        let _ = self.parser.set_language(&self.config.language);
        self.tree = self.parser.parse(&self.text, self.tree.as_ref());
        self.injected.clear();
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
        let range = range.start.min(self.text.len())..range.end.min(self.text.len());
        if range.is_empty() {
            return Vec::new();
        }
        let Some(tree) = self.tree.clone() else {
            return Vec::new();
        };
        let mut paint = vec![u32::MAX; range.len()];
        let config = self.config.clone();
        let text = std::mem::take(&mut self.text);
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
        self.text = text;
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
            let key = (lang.clone(), offset + start, offset + end);
            if !self.injected.contains_key(&key) {
                let parsed = self.parse_injection(registry, &lang, &text[start..end]);
                self.injected.insert(key.clone(), parsed);
            }
            let Some(Some((inner, tree))) = self.injected.get(&key).cloned() else {
                continue;
            };
            self.paint(
                registry,
                &inner,
                tree.root_node(),
                &text[start..end],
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
