//! The syntax tree of one document, kept up to date as the text changes,
//! and the highlights of any part of it.

use crate::errors::SyntaxError;
use crate::far::{is_long, Far, Line, Parse, Spans};
use crate::registry::{HighlightConfig, Registry};
use crate::Parser;
use std::collections::HashMap;
use std::ops::{ControlFlow, Range};
use std::sync::Arc;
use streaming_iterator::StreamingIterator;
use tree_sitter::{
    InputEdit, Node, Point, QueryCursor, QueryCursorOptions, QueryCursorState, Tree,
};

/// Injections nest this deep at most (Markdown > HTML > JavaScript >
/// regex).
const MAX_DEPTH: usize = 4;

/// Trees of injected languages that are kept over an edit at most.
const MAX_INJECTED: usize = 2000;

/// A run of text and the style key it is drawn with
/// ([`Registry::key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub key: u32,
}

/// Edits of texts of fewer bytes are parsed, and highlighted, at once;
/// those of longer ones in the background.
pub const SHORT: usize = 32 << 10;

/// Of the injections of a long text (the formatting of each paragraph of
/// Markdown is one) this many bytes are parsed at once, and the rest in the
/// background. A paragraph of 20 KB can take 25 ms.
#[cfg(not(target_arch = "wasm32"))]
const AT_ONCE: usize = 4 << 10;

/// The window waits this long for highlights at most, when they can be made
/// in the background instead.
#[cfg(not(target_arch = "wasm32"))]
const PATIENCE: std::time::Duration =
    // (with the ThreadSanitizer nothing is done in 30 ms: tools/sanitize.py)
    std::time::Duration::from_millis(if cfg!(thread_sanitizer) { 1_000 } else { 30 });

/// An error with this many children is not gone through as a whole when a
/// part of it is highlighted, and neither is what is nested this deep: see
/// [`pieces`].
const CROWD: u32 = 2000;
const DEEP: usize = 500;

/// Levels around a part of something deep that are looked at.
const AROUND: usize = 100;

/// A text from this length (bytes) on can be parsed for the first time in
/// the background: see [`DocSyntax::begin`]. A shorter one takes no longer
/// than a part of a long one.
pub const LONG: usize = 32 << 10;

/// An edit that reaches over this many bytes of a long text (Replace All,
/// or its undo) leaves nothing of the tree to go on from, and moving the
/// tree along takes as long as a parse. The text is parsed anew then.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const WIDE: usize = 128 << 10;

/// The tree of a long text is moved along with more edits than this in the
/// background. It takes about 4 µs for each.
const MANY: usize = 500;

/// A tree is moved along with edits for this long, the rest is done in the
/// background: in one that is tens of thousands of levels deep, as with a
/// bracket that is not closed yet, a single edit takes milliseconds.
#[cfg(not(target_arch = "wasm32"))]
const MOVING: std::time::Duration = std::time::Duration::from_millis(8);

/// Moves `tree` along with `edits`, for as long as [`MOVING`], and gives
/// those that are left.
#[cfg(not(target_arch = "wasm32"))]
fn move_along<'a>(tree: &mut Tree, edits: &'a [InputEdit]) -> &'a [InputEdit] {
    let begun = std::time::Instant::now();
    for (i, e) in edits.iter().enumerate() {
        if i > 0 && begun.elapsed() >= MOVING {
            return &edits[i..];
        }
        tree.edit(e);
    }
    &[]
}

/// For more edits than this at once the text is parsed anew: moving the tree
/// along with them would take as long.
const MOST: usize = 100_000;

/// Drops `what` on another thread: the tree or the outline of a long text
/// is so many pieces that this takes longer than a frame.
pub fn drop_behind<T: Send + 'static>(what: T) {
    #[cfg(target_arch = "wasm32")]
    drop(what);
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::mpsc::{channel, Sender};
        type Waste = Box<dyn std::any::Any + Send>;
        static WASTE: std::sync::OnceLock<Sender<Waste>> = std::sync::OnceLock::new();
        let waste = WASTE.get_or_init(|| {
            let (send, waste) = channel::<Waste>();
            // without the thread it is dropped here: nobody receives it
            let _ = std::thread::Builder::new()
                .name("drop".into())
                .spawn(move || waste.into_iter().for_each(drop));
            send
        });
        let _ = waste.send(Box::new(what));
    }
}

/// About how many bytes a tree takes. Measured: 60 to 145 for each node, the
/// parts of it without a name included. What the text has to do with it
/// differs far more, from 15 to 85 bytes for each of its bytes.
fn tree_weight(config: &HighlightConfig, tree: &Tree) -> usize {
    let node = match &*config.name {
        // it keeps the state of its scanner with every token
        "markdown" => 275,
        _ => 100,
    };
    node * tree.root_node().descendant_count()
}

/// An injected language and its tree.
type Injected = (Arc<HighlightConfig>, Tree);
/// The language and the range (bytes of the document) of an injection.
type Place = (String, usize, usize);
/// An injection to be parsed in the background: its language, its text and
/// who gets the tree.
#[cfg(not(target_arch = "wasm32"))]
type Later = (
    tree_sitter::Language,
    String,
    std::sync::mpsc::Sender<Option<Tree>>,
);
#[cfg(target_arch = "wasm32")]
type Later = ();
/// Finds or makes the tree of an injection, whose text is given.
type Inject<'a> = dyn FnMut(&Place, &str) -> Option<Injected> + 'a;

/// One document's tree.
pub struct DocSyntax {
    config: Arc<HighlightConfig>,
    /// While a parse is [`pending`](Self::pending) this is the tree from
    /// before the edits, moved along with the text.
    tree: Option<Tree>,
    text: Arc<String>,
    /// Trees of injected languages, by language and range; those whose
    /// text an edit touches are dropped.
    injected: HashMap<Place, Option<Injected>>,
    /// The languages injected so far, by the name they were asked for.
    languages: HashMap<String, Option<Arc<HighlightConfig>>>,
    /// How many trees there were: another number means other highlights.
    trees: u64,
    /// See [`edits_behind`](Self::edits_behind).
    #[cfg(not(target_arch = "wasm32"))]
    edits_behind: bool,
    #[cfg(not(target_arch = "wasm32"))]
    job: Option<Job>,
    /// The long injections that are parsed in the background.
    #[cfg(not(target_arch = "wasm32"))]
    injecting: Vec<Injecting>,
    /// Called when a parse in the background is done.
    #[cfg(not(target_arch = "wasm32"))]
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    /// The way to the worker that a long text is parsed in, where there is
    /// one, and that text there.
    line: Option<Line>,
    far: Option<Far>,
    /// `tree` is not the text's: with `far` it is only made when there is no
    /// time to wait for the worker, and moves along with the text then.
    old: bool,
}

/// What [`DocSyntax::items_behind`] makes.
#[derive(Default)]
pub struct Items {
    pub outline: Vec<crate::outline::OutlineItem>,
    pub runnables: Vec<crate::runnables::Runnable>,
}

/// What [`DocSyntax::highlights_behind`] makes.
#[derive(Default)]
pub struct Highlights {
    pub spans: Vec<Span>,
    /// Trees of injections that were made for it.
    injected: Vec<(Place, Option<Injected>)>,
    /// The languages injected that were not loaded: the spans lack them.
    missing: std::collections::HashSet<String>,
    /// They took so short that [`DocSyntax::highlights_in_time`] should
    /// make some too.
    pub quick: bool,
    /// Those of a worker, for [`DocSyntax::took`] to make spans of.
    far: Option<Spans>,
}

/// A parse in the background.
#[cfg(not(target_arch = "wasm32"))]
struct Job {
    done: std::sync::mpsc::Receiver<Made>,
    /// The edits made since it began.
    edits: Vec<InputEdit>,
}

/// What a [`Job`] makes.
#[cfg(not(target_arch = "wasm32"))]
enum Made {
    /// The tree from before, moved along with the edits the job was given.
    Moved(Tree),
    /// The new tree, or none.
    Parsed(Option<Tree>),
}

/// An injection that is parsed in the background.
#[cfg(not(target_arch = "wasm32"))]
struct Injecting {
    place: Place,
    config: Arc<HighlightConfig>,
    done: std::sync::mpsc::Receiver<Option<Tree>>,
}

impl DocSyntax {
    pub fn new(registry: &mut Registry, config: Arc<HighlightConfig>) -> DocSyntax {
        // (the worker knows no grammars of extensions)
        let line = registry
            .far
            .clone()
            .filter(|_| registry.is_builtin(&config));
        DocSyntax {
            config,
            tree: None,
            text: Arc::default(),
            injected: HashMap::new(),
            languages: HashMap::new(),
            trees: 0,
            #[cfg(not(target_arch = "wasm32"))]
            edits_behind: false,
            #[cfg(not(target_arch = "wasm32"))]
            job: None,
            #[cfg(not(target_arch = "wasm32"))]
            injecting: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            wake: registry.wake.clone(),
            line,
            far: None,
            old: false,
        }
    }

    /// The text is parsed here from now on, however long it is, and not in a
    /// worker ([`crate::far`]).
    pub fn stay_here(&mut self) {
        self.line = None;
        if self.far.take().is_some() {
            self.parse_now();
        }
    }

    /// Whether what takes long is made in the background, by a thread or a
    /// worker.
    pub fn has_background(&self) -> bool {
        cfg!(not(target_arch = "wasm32")) || self.far.is_some()
    }

    #[cfg(test)]
    pub(crate) fn far_is_none(&self) -> bool {
        self.far.is_none()
    }

    /// Whether there is a tree, of the text or of the one before the last
    /// edits, wherever it is.
    pub fn has_tree(&self) -> bool {
        self.far
            .as_ref()
            .map_or(self.tree.is_some(), |f| f.has_tree)
    }

    /// Whether the worker is to parse the text.
    fn goes_far(&self) -> bool {
        let is = self.far.is_some();
        is_long(self.text.len(), is) && self.line.as_ref().is_some_and(Line::can)
    }

    /// With the tree in a worker: makes one here too, to go on with at once.
    fn parse_here(&mut self) {
        if self.far.is_some() && (self.tree.is_none() || self.old) {
            self.make_tree();
        }
    }

    /// The worker's part of the text here is its again.
    fn send(&mut self) {
        if let Some(far) = &mut self.far {
            far.send(&self.config.name, &self.text);
        }
    }

    /// The languages of parts of the text that are not known.
    pub(crate) fn unknown_languages(&self) -> impl Iterator<Item = String> + '_ {
        let unknown = self.languages.iter().filter(|(_, c)| c.is_none());
        unknown.map(|(name, _)| name.clone())
    }

    /// Makes `edits` one after the other, and parses the text once. False
    /// when one does not fit.
    pub(crate) fn edit_all<'a>(
        &mut self,
        edits: impl Iterator<Item = (InputEdit, &'a str)>,
    ) -> bool {
        for (edit, inserted) in edits {
            let range = edit.start_byte..edit.old_end_byte;
            if self.text.get(range.clone()).is_none()
                || edit.new_end_byte != edit.start_byte + inserted.len()
            {
                return false;
            }
            Arc::make_mut(&mut self.text).replace_range(range, inserted);
            self.edited(&[edit]);
        }
        self.parse();
        self.finish();
        true
    }

    /// From now on edits are parsed in the background, however short the
    /// text is. For a part of a long one: where it is cut the grammar may not
    /// make sense of it, and then a parse takes several times as long.
    pub fn edits_behind(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.edits_behind = true;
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

    /// About how many bytes the trees and the text take.
    pub fn weight(&self) -> usize {
        let injected = self.injected.values().flatten();
        let trees = self.tree.iter().map(|t| (&self.config, t));
        let trees = trees.chain(injected.map(|(c, t)| (c, t)));
        trees.map(|(c, t)| tree_weight(c, t)).sum::<usize>() + self.text.capacity()
    }

    /// Whether the tree is not that of the text yet: a long parse goes on
    /// in the background. The highlights are those of the tree before,
    /// moved along with the text, until [`poll`](Self::poll) finds it done.
    pub fn pending(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.job.is_some() {
            return true;
        }
        self.far.as_ref().is_some_and(Far::pending)
    }

    /// A number that changes with every tree that was parsed.
    pub fn trees(&self) -> u64 {
        self.trees
    }

    /// Takes the trees parses in the background made, when they are done.
    pub fn poll(&mut self) {
        match self.far.as_mut().map_or(Parse::Nothing, Far::poll) {
            Parse::Nothing => {}
            Parse::Done => {
                self.trees += 1;
                // the edits made meanwhile
                self.send();
            }
            // it is done here then
            Parse::Failed => self.stay_here(),
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::sync::mpsc::TryRecvError;
            let before = self.injecting.len();
            let injected = &mut self.injected;
            self.injecting.retain(|i| {
                let tree = match i.done.try_recv() {
                    Ok(tree) => tree,
                    Err(TryRecvError::Empty) => return true,
                    // it panicked: that text stays without colours
                    Err(TryRecvError::Disconnected) => None,
                };
                let found = tree.map(|t| (i.config.clone(), t));
                injected.insert(i.place.clone(), found);
                false
            });
            if self.injecting.len() < before {
                self.trees += 1;
            }
            let Some(job) = &self.job else { return };
            let tree = loop {
                match job.done.try_recv() {
                    Ok(Made::Moved(mut tree)) => {
                        let few = job.edits.len() <= MANY;
                        let can = few && !job.edits.iter().any(|e| self.is_wide(e));
                        if can && move_along(&mut tree, &job.edits).is_empty() {
                            drop_behind(self.tree.replace(tree));
                        } else {
                            drop_behind(tree);
                        }
                    }
                    Ok(Made::Parsed(tree)) => break tree,
                    Err(TryRecvError::Empty) => return,
                    // it panicked: the tree there is will do until the next
                    // edit
                    Err(TryRecvError::Disconnected) => break None,
                }
            };
            let edits = self.job.take().map(|j| j.edits).unwrap_or_default();
            if let Some(mut tree) = tree {
                if edits.iter().any(|e| self.is_wide(e)) {
                    drop_behind((tree, self.tree.take()));
                    self.parse();
                    return;
                }
                if edits.len() > MANY {
                    drop_behind(self.tree.take());
                    self.parse_behind(Some(tree), edits);
                    return;
                }
                let left = move_along(&mut tree, &edits);
                if !left.is_empty() {
                    // the tree from before has the edits already, and will
                    // do until then
                    self.parse_behind(Some(tree), left.to_vec());
                    return;
                }
                drop_behind(self.tree.replace(tree));
                self.trees += 1;
                if !edits.is_empty() {
                    self.parse();
                }
            }
        }
    }

    /// Waits for the parse in the background, if there is one.
    pub fn finish(&mut self) {
        if self.far.is_some() {
            // a worker cannot be waited for
            self.poll();
            self.parse_here();
            return;
        }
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
    /// made in the background, for a text too long to wait for them. (Only
    /// with [`has_background`](Self::has_background).)
    pub fn items_behind(&mut self) -> std::sync::mpsc::Receiver<Items> {
        self.send();
        if let Some(far) = &self.far {
            return far.items();
        }
        self.items_on_thread()
    }

    #[cfg(target_arch = "wasm32")]
    fn items_on_thread(&self) -> std::sync::mpsc::Receiver<Items> {
        std::sync::mpsc::channel().1
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn items_on_thread(&self) -> std::sync::mpsc::Receiver<Items> {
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

    /// Has `make` done in the background, with the language of the text. It
    /// repaints when that is there.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn behind<T: Send + 'static>(
        &self,
        make: impl FnOnce(&HighlightConfig) -> T + Send + 'static,
    ) -> std::sync::mpsc::Receiver<T> {
        let (send, done) = std::sync::mpsc::channel();
        let (config, wake) = (self.config.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let _ = send.send(make(&config));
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
    /// long to wait for them. (Only with
    /// [`has_background`](Self::has_background).)
    pub fn errors_behind(&mut self) -> std::sync::mpsc::Receiver<Vec<SyntaxError>> {
        self.send();
        if let Some(far) = &self.far {
            return far.errors();
        }
        self.errors_on_thread()
    }

    #[cfg(target_arch = "wasm32")]
    fn errors_on_thread(&self) -> std::sync::mpsc::Receiver<Vec<SyntaxError>> {
        std::sync::mpsc::channel().1
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn errors_on_thread(&self) -> std::sync::mpsc::Receiver<Vec<SyntaxError>> {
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
        // (with its tree of the text before)
        self.far = None;
        if self.tree.is_some() && text == *self.text {
            return;
        }
        let edit = self.tree.is_some().then(|| diff(&self.text, &text));
        self.text = Arc::new(text);
        if let Some(edit) = edit {
            self.edited(&[edit]);
        }
        self.parse_now();
    }

    /// [`set_text`](Self::set_text), but the first tree of a long text is
    /// made in the background: see [`beginning`](Self::beginning). So are
    /// the later ones, as after an [`edit`](Self::edit), also of a short text
    /// with [`edits_behind`](Self::edits_behind).
    pub fn begin(&mut self, text: String) {
        #[cfg(not(target_arch = "wasm32"))]
        let behind = text.len() >= LONG || (self.edits_behind && self.tree.is_some());
        #[cfg(target_arch = "wasm32")]
        let behind = text.len() >= LONG && self.line.as_ref().is_some_and(Line::can);
        if behind || self.far.is_some() {
            self.poll();
            if self.has_tree() || self.pending() {
                if text != *self.text {
                    let edit = diff(&self.text, &text);
                    self.text = Arc::new(text);
                    self.edited(&[edit]);
                    self.parse();
                }
            } else {
                self.text = Arc::new(text);
                self.parse();
            }
            return;
        }
        self.set_text(text);
    }

    /// Whether the first tree is still being made: there are no highlights
    /// until then.
    pub fn beginning(&self) -> bool {
        !self.has_tree() && (self.tree.is_none() || self.old) && self.pending()
    }

    /// Makes one edit of the text, found by the caller: `inserted` takes
    /// the place of the bytes `edit` tells. Nothing is compared, so this is
    /// what a long document is typed in with. False when the edit does not
    /// fit the text; it is unchanged then.
    ///
    /// An edit of a long text is parsed in the background: see
    /// [`pending`](Self::pending).
    pub fn edit(&mut self, edit: &InputEdit, inserted: &str) -> bool {
        self.poll();
        let range = edit.start_byte..edit.old_end_byte;
        let fits = self.text.get(range.clone()).is_some()
            && edit.new_end_byte == edit.start_byte + inserted.len();
        if !fits || (!self.has_tree() && !self.pending()) {
            return false;
        }
        Arc::make_mut(&mut self.text).replace_range(range, inserted);
        self.edited(&[*edit]);
        self.parse();
        true
    }

    /// Makes many edits at once, however far apart: `edits` are the byte
    /// ranges of the text before and of the new `text`, in order. Only what
    /// is around each is parsed again. False when the edits do not fit, or
    /// are better parsed anew; nothing is changed then.
    pub fn edit_many(&mut self, edits: &[(Range<usize>, Range<usize>)], text: String) -> bool {
        self.poll();
        if !self.has_tree() && !self.pending() {
            return false;
        }
        let Some(edits) = input_edits(&self.text, &text, edits) else {
            return false;
        };
        #[cfg(not(target_arch = "wasm32"))]
        if edits.iter().any(|e| self.is_wide(e)) {
            return false;
        }
        self.text = Arc::new(text);
        #[cfg(not(target_arch = "wasm32"))]
        if edits.len() > MANY && self.text.len() >= LONG && self.far.is_none() {
            let tree = self.tree.take();
            self.move_injected(&edits);
            match &mut self.job {
                // made up for when it is done
                Some(job) => {
                    job.edits.extend(edits);
                    drop_behind(tree);
                }
                None => self.parse_behind(tree, edits),
            }
            return true;
        }
        self.edited(&edits);
        self.parse();
        true
    }

    /// See [`WIDE`].
    #[cfg(not(target_arch = "wasm32"))]
    fn is_wide(&self, edit: &InputEdit) -> bool {
        self.text.len() >= LONG && edit.old_end_byte - edit.start_byte >= WIDE
    }

    /// Moves the trees along with edits of the text, which are made already,
    /// one after the other.
    fn edited(&mut self, edits: &[InputEdit]) {
        #[cfg(not(target_arch = "wasm32"))]
        if edits.iter().any(|e| self.is_wide(e)) {
            drop_behind(self.tree.take());
        }
        if let Some(far) = &mut self.far {
            far.edited(edits, &self.text);
            self.old = true;
            if edits.len() > MANY {
                self.tree = None;
            }
        }
        if let Some(tree) = &mut self.tree {
            edits.iter().for_each(|e| tree.edit(e));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(job) = &mut self.job {
            job.edits.extend(edits);
        }
        self.move_injected(edits);
    }

    /// The part of [`edited`](Self::edited) that is about the injections.
    /// `edits` are in the order of the text.
    fn move_injected(&mut self, edits: &[InputEdit]) {
        #[cfg(not(target_arch = "wasm32"))]
        let none = self.injected.is_empty() && self.injecting.is_empty();
        #[cfg(target_arch = "wasm32")]
        let none = self.injected.is_empty();
        if none {
            return;
        }
        // where each took text away before all of them, and how far what is
        // after it moves
        let mut by = 0isize;
        let places: Vec<(Range<usize>, isize)> = edits
            .iter()
            .map(|e| {
                let old = |at: usize| (at as isize - by) as usize;
                let range = old(e.start_byte)..old(e.old_end_byte);
                by += e.new_end_byte as isize - e.old_end_byte as isize;
                (range, by)
            })
            .collect();
        // where an injection is now, when its text is still the same
        let moved = |(lang, start, end): Place| -> Option<Place> {
            let next = places.partition_point(|(old, _)| old.end < start);
            if places.get(next).is_some_and(|(old, _)| old.start <= end) {
                return None;
            }
            let by = next.checked_sub(1).map_or(0, |i| places[i].1);
            let now = |at: usize| (at as isize + by) as usize;
            Some((lang, now(start), now(end)))
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.injecting = std::mem::take(&mut self.injecting)
                .into_iter()
                .filter_map(|i| {
                    let place = moved(i.place)?;
                    Some(Injecting { place, ..i })
                })
                .collect();
        }
        let mut injected = std::mem::take(&mut self.injected);
        // the tree of a long paragraph takes milliseconds to drop
        let mut gone: Vec<Option<Injected>> = Vec::new();
        if injected.len() > MAX_INJECTED {
            gone.extend(injected.drain().map(|(_, tree)| tree));
        }
        self.injected.reserve(injected.len());
        for (place, tree) in injected {
            match moved(place) {
                Some(place) => {
                    self.injected.insert(place, tree);
                }
                None => gone.push(tree),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if !gone.is_empty() {
            drop_behind(gone);
        }
    }

    /// Parses the text, starting from the tree there is.
    fn parse(&mut self) {
        if self.pending() {
            // the edits are made up for when it is done
            return;
        }
        if self.goes_far() {
            if self.far.is_none() {
                self.far = self.line.clone().map(Far::new);
                // (one that just grew long keeps its colours)
                self.old = true;
                if self.tree.is_some() && self.text.len() < 2 * LONG {
                    self.parse_here();
                    self.trees += 1;
                    self.far.iter_mut().for_each(|f| f.has_tree = true);
                }
            }
            self.send();
            return;
        }
        // it is not as long any more
        self.far = None;
        #[cfg(not(target_arch = "wasm32"))]
        if self.text.len() >= LONG
            || ((self.text.len() >= SHORT || self.edits_behind) && self.tree.is_some())
        {
            self.parse_behind(self.tree.clone(), Vec::new());
            return;
        }
        self.parse_now();
    }

    /// Parses the text, however long it takes.
    fn parse_now(&mut self) {
        self.make_tree();
        self.trees += 1;
    }

    fn make_tree(&mut self) {
        let mut parser = Parser::new();
        let _ = parser.set_language(&self.config.language);
        self.tree = parser.parse(&*self.text, self.tree.as_ref());
        self.old = false;
    }

    /// Parses the text in the background, starting from `tree`, which is
    /// moved along with `edits` there first.
    #[cfg(not(target_arch = "wasm32"))]
    fn parse_behind(&mut self, mut tree: Option<Tree>, edits: Vec<InputEdit>) {
        let (send, done) = std::sync::mpsc::channel();
        let language = self.config.language.clone();
        let text = self.text.clone();
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            if let Some(tree) = tree.as_mut().filter(|_| !edits.is_empty()) {
                edits.iter().for_each(|e| tree.edit(e));
                let _ = send.send(Made::Moved(tree.clone()));
            }
            let mut parser = Parser::new();
            let _ = parser.set_language(&language);
            let tree = parser.parse(&*text, tree.as_ref());
            // for the next one
            drop(parser);
            // before the text is handed back: an edit then need not copy it
            drop(text);
            let _ = send.send(Made::Parsed(tree));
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
        self.highlights_or_wait(registry, range, keep, true, &Time::unlimited())
            .0
    }

    /// The [`highlights`](Self::highlights) there are without waiting for
    /// the grammar of an injection (see [`Registry::loaded`]), nor for
    /// a long injection (a code block that is not closed takes all that is
    /// after it): that is parsed in the background, and is another of the
    /// [`trees`](Self::trees) when done. Whether nothing is missing.
    pub fn highlights_soon(
        &mut self,
        registry: &mut Registry,
        range: Range<usize>,
        keep: &dyn Fn(u32) -> bool,
    ) -> (Vec<Span>, bool) {
        self.highlights_or_wait(registry, range, keep, false, &Time::unlimited())
    }

    /// [`highlights_soon`](Self::highlights_soon), for a caller that can
    /// have them made in the background: `None` when that is needed, as
    /// they take longer than 30 ms, or the tree is in a worker.
    pub fn highlights_in_time(
        &mut self,
        registry: &mut Registry,
        range: Range<usize>,
        keep: &dyn Fn(u32) -> bool,
    ) -> Option<Vec<Span>> {
        self.poll();
        if self.far.is_some() && (self.tree.is_none() || self.old) {
            return None;
        }
        #[cfg(not(target_arch = "wasm32"))]
        let time = Time::short();
        #[cfg(target_arch = "wasm32")]
        let time = Time::unlimited();
        let (spans, _) = self.highlights_or_wait(registry, range, keep, false, &time);
        (!time.is_up()).then_some(spans)
    }

    fn highlights_or_wait(
        &mut self,
        registry: &mut Registry,
        range: Range<usize>,
        keep: &dyn Fn(u32) -> bool,
        wait: bool,
        time: &Time,
    ) -> (Vec<Span>, bool) {
        self.poll();
        let range = range.start.min(self.text.len())..range.end.min(self.text.len());
        if range.is_empty() {
            return (Vec::new(), true);
        }
        self.parse_here();
        let Some(tree) = self.tree.clone() else {
            return (Vec::new(), !self.pending());
        };
        let (config, text) = (self.config.clone(), self.text.clone());
        let mut whole = true;
        // bytes of injections, and those that are left for the background
        let mut parsed_now = 0;
        let mut later: Vec<Later> = Vec::new();
        let mut inject = |place: &Place, text: &str| {
            if !self.injected.contains_key(place) {
                // asked for again when its grammar has loaded
                let Ok(config) = registry.injected(&place.0, wait) else {
                    whole = false;
                    return None;
                };
                self.languages.insert(place.0.clone(), config.clone());
                parsed_now += text.len();
                if !wait && self.inject_behind(&config, place, text, parsed_now, &mut later) {
                    whole = false;
                    return None;
                }
                let parsed = config.and_then(|c| parse_injection(c, text));
                self.injected.insert(place.clone(), parsed);
            }
            self.injected.get(place).cloned().flatten()
        };
        let spans = spans_of(&config, &tree, &text, range, keep, &mut inject, time);
        #[cfg(not(target_arch = "wasm32"))]
        if !later.is_empty() {
            let wake = self.wake.clone();
            // the short ones need not wait for a long one
            later.sort_by_key(|(_, text, _)| text.len());
            std::thread::spawn(move || {
                let mut parser = Parser::new();
                for (language, text, done) in later {
                    if let Some(wake) = wake.as_ref().filter(|_| text.len() >= SHORT) {
                        wake();
                    }
                    let tree = parser
                        .set_language(&language)
                        .ok()
                        .and_then(|_| parser.parse(&text, None));
                    let _ = done.send(tree);
                }
                if let Some(wake) = wake {
                    wake();
                }
            });
        }
        (spans, whole)
    }

    /// Has a long injection parsed in the background (it goes to `later`),
    /// unless it is already. False when it is to be parsed at once: it is
    /// short, or its language is none. `parsed_now`
    /// are the bytes of the injections asked for so far, with this one.
    #[allow(unused_variables, clippy::ptr_arg)]
    fn inject_behind(
        &mut self,
        config: &Option<Arc<HighlightConfig>>,
        place: &Place,
        text: &str,
        parsed_now: usize,
        later: &mut Vec<Later>,
    ) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if text.len() >= SHORT
            || (parsed_now > AT_ONCE && (self.text.len() >= SHORT || self.edits_behind))
        {
            if self.injecting.iter().any(|i| i.place == *place) {
                return true;
            }
            let Some(config) = config.clone() else {
                return false;
            };
            let (send, done) = std::sync::mpsc::channel();
            later.push((config.language.clone(), text.to_string(), send));
            self.injecting.push(Injecting {
                place: place.clone(),
                config,
                done,
            });
            return true;
        }
        false
    }

    /// The [`highlights`](Self::highlights) of `range` made in the
    /// background. `keep` tells by key what is drawn; so are the keys
    /// after its end. [`took`](Self::took) wants to see what comes. (Only
    /// with [`has_background`](Self::has_background).)
    pub fn highlights_behind(
        &mut self,
        registry: &Registry,
        range: Range<usize>,
        keep: Vec<bool>,
    ) -> std::sync::mpsc::Receiver<Highlights> {
        self.poll();
        self.send();
        if let Some(far) = &mut self.far {
            let range = range.start.min(self.text.len())..range.end.min(self.text.len());
            let hidden = (0..).zip(&keep).filter(|(_, keep)| !**keep);
            let hidden = hidden
                .filter_map(|(k, _)| registry.key(k))
                .map(|(lexer, capture)| (lexer.to_string(), capture.to_string()));
            return far.highlights(range, hidden.collect(), |spans| Highlights {
                far: Some(spans),
                ..Highlights::default()
            });
        }
        self.highlights_on_thread(range, keep)
    }

    #[cfg(target_arch = "wasm32")]
    fn highlights_on_thread(
        &mut self,
        _range: Range<usize>,
        _keep: Vec<bool>,
    ) -> std::sync::mpsc::Receiver<Highlights> {
        std::sync::mpsc::channel().1
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn highlights_on_thread(
        &mut self,
        range: Range<usize>,
        keep: Vec<bool>,
    ) -> std::sync::mpsc::Receiver<Highlights> {
        let (send, done) = std::sync::mpsc::channel();
        let range = range.start.min(self.text.len())..range.end.min(self.text.len());
        let (config, text, tree) = (self.config.clone(), self.text.clone(), self.tree.clone());
        let near: HashMap<Place, Option<Injected>> = self
            .injected
            .iter()
            .filter(|(p, _)| p.1 < range.end && p.2 > range.start)
            .map(|(p, i)| (p.clone(), i.clone()))
            .collect();
        let languages = self.languages.clone();
        // those come with another tree
        let injecting: Vec<Place> = self.injecting.iter().map(|i| i.place.clone()).collect();
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let began = std::time::Instant::now();
            let mut made: HashMap<Place, Option<Injected>> = HashMap::new();
            let mut missing = std::collections::HashSet::new();
            let keep = |k: u32| keep.get(k as usize).copied().unwrap_or(true);
            let mut inject = |place: &Place, text: &str| {
                if let Some(i) = near.get(place).or_else(|| made.get(place)) {
                    return i.clone();
                }
                if injecting.contains(place) {
                    return None;
                }
                let config = match languages.get(&place.0) {
                    Some(Some(c)) => c.clone(),
                    Some(None) => return None,
                    _ => {
                        missing.insert(place.0.clone());
                        return None;
                    }
                };
                let found = parse_injection(config, text);
                made.insert(place.clone(), found.clone());
                found
            };
            let spans = match &tree {
                Some(tree) if !range.is_empty() => spans_of(
                    &config,
                    tree,
                    &text,
                    range,
                    &keep,
                    &mut inject,
                    &Time::unlimited(),
                ),
                _ => Vec::new(),
            };
            // before the text is handed back: an edit then need not copy it
            drop(text);
            let _ = send.send(Highlights {
                spans,
                injected: made.into_iter().collect(),
                missing,
                quick: began.elapsed() < PATIENCE / 2,
                far: None,
            });
            if let Some(wake) = wake {
                wake();
            }
        });
        done
    }

    /// Loads the languages that `h` lacks. Whether there is one now, so that
    /// it can be made in the background again, with all there is. (For the
    /// others there is nothing to do until a grammar has loaded, see
    /// [`Registry::loaded`].) A worker loads them itself, and tells when it
    /// is there.
    pub fn load_missing(&mut self, registry: &mut Registry, h: &Highlights) -> bool {
        let mut loaded = false;
        if let (Some(spans), true) = (&h.far, self.far.is_some()) {
            let known = |name: &String| matches!(registry.injected(name, false), Ok(Some(_)));
            if spans.unknown.iter().any(known) {
                // one of an extension
                self.stay_here();
                return true;
            }
            if let Some(far) = &mut self.far {
                far.wait = !spans.whole;
            }
            return !spans.whole;
        }
        for name in &h.missing {
            // `Err` while its grammar is being loaded
            if let Ok(config) = registry.injected(name, false) {
                self.languages.insert(name.clone(), config);
                loaded = true;
            }
        }
        loaded
    }

    /// Keeps the trees made along with `h`, when the text is `current`: still
    /// the one it was made of. Its spans are there after this.
    pub fn took(&mut self, registry: &mut Registry, h: &mut Highlights, current: bool) {
        if let Some(far) = &mut h.far {
            h.spans = far.keyed(registry);
        }
        let made = std::mem::take(&mut h.injected);
        let mut gone = Vec::new();
        for (place, tree) in made {
            if !current || self.injected.contains_key(&place) {
                gone.push(tree);
            } else {
                self.injected.insert(place, tree);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if !gone.is_empty() {
            drop_behind(gone);
        }
    }
}

fn parse_injection(config: Arc<HighlightConfig>, text: &str) -> Option<Injected> {
    let mut parser = Parser::new();
    parser.set_language(&config.language).ok()?;
    let tree = parser.parse(text, None)?;
    Some((config, tree))
}

/// How long highlights may take, and whether that was too short.
#[derive(Default)]
struct Time {
    #[cfg(not(target_arch = "wasm32"))]
    end: Option<std::time::Instant>,
    up: std::cell::Cell<bool>,
}

impl Time {
    fn unlimited() -> Time {
        Time::default()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn short() -> Time {
        Time {
            end: Some(std::time::Instant::now() + PATIENCE),
            ..Time::default()
        }
    }

    /// Asked by a query as it goes on: it stops when the time is up.
    fn check(&self) -> ControlFlow<()> {
        #[cfg(not(target_arch = "wasm32"))]
        if self.end.is_some_and(|end| std::time::Instant::now() >= end) {
            self.up.set(true);
        }
        match self.up.get() {
            true => ControlFlow::Break(()),
            false => ControlFlow::Continue(()),
        }
    }

    /// Whether something was left out.
    fn is_up(&self) -> bool {
        self.up.get()
    }
}

/// The nodes a query has to be run on for `range` of the text below `root`,
/// each with its part of the range. That is `root` alone, unless a query
/// would take seconds for it. One goes through every child of the nodes that
/// reach into the range, and through every level above it, and for each it
/// goes through all it has begun to match so far. A bracket that is not
/// closed yet can make a long text one error with all the rest as its
/// children, or one expression, nested a level deeper with each operator.
/// - Of an error with a [`CROWD`] of children it is those in the range.
/// - Of something [`DEEP`] it is the levels next to the range.
///
/// Some are missing when the time is up.
fn pieces<'t>(root: Node<'t>, range: Range<usize>, time: &Time) -> Vec<(Node<'t>, Range<usize>)> {
    let part_of = |n: &Node, range: &Range<usize>| {
        n.start_byte().max(range.start)..n.end_byte().min(range.end)
    };
    let mut out = Vec::new();
    let mut todo = vec![(root, range)];
    while let Some((node, range)) = todo.pop() {
        let mut cursor = node.walk();
        // the range up to here is done
        let mut from = range.start;
        // the part of the parent of a first child, and how many levels
        // above it had the same
        let mut parent: Option<(Range<usize>, usize)> = None;
        let mut looked = 0usize;
        'walk: loop {
            looked += 1;
            if looked.is_multiple_of(1024) && time.check().is_break() {
                return out;
            }
            let at = cursor.node();
            let mut part = part_of(&at, &range);
            let mut levels = 0;
            let mut deep = false;
            if let Some((above, count)) = parent.take() {
                if part == above {
                    levels = count + 1;
                } else if count >= DEEP {
                    // the parent is the last one of them
                    cursor.goto_parent();
                    (part, deep) = (above, true);
                }
            }
            if !deep {
                // (smaller ones are neither)
                let large = !part.is_empty() && at.descendant_count() >= DEEP;
                let crowded = large && at.is_error() && at.child_count() >= CROWD;
                if large && !crowded && cursor.goto_first_child_for_byte(part.start).is_some() {
                    parent = Some((part, levels));
                    continue;
                }
                deep = levels >= DEEP;
                // (one that is far down is looked at from there again)
                if crowded && !deep {
                    if from < part.start {
                        out.push((node, from..part.start));
                    }
                    from = part.end;
                    let mut child = at.walk();
                    let mut more = child.goto_first_child_for_byte(part.start).is_some();
                    while more && child.node().start_byte() < part.end {
                        let part = part_of(&child.node(), &part);
                        if !part.is_empty() {
                            todo.push((child.node(), part));
                        }
                        more = child.goto_next_sibling();
                    }
                }
            }
            if deep {
                if from < part.start {
                    out.push((node, from..part.start));
                }
                from = part.end;
                for _ in 0..AROUND {
                    cursor.goto_parent();
                }
                todo.push((cursor.node(), part));
            }
            // on to what is next in the range
            loop {
                if cursor.node().end_byte() >= range.end {
                    break 'walk;
                }
                if cursor.goto_next_sibling() {
                    break;
                }
                if !cursor.goto_parent() {
                    break 'walk;
                }
            }
        }
        if from < range.end {
            out.push((node, from..range.end));
        }
    }
    out
}

/// All the [`pieces`].
#[cfg(test)]
pub(crate) fn pieces_of(root: Node, range: Range<usize>) -> Vec<(Node, Range<usize>)> {
    pieces(root, range, &Time::unlimited())
}

/// The highlights of `range` of `text`, whose tree is `tree`: without
/// overlaps and in order.
fn spans_of(
    config: &HighlightConfig,
    tree: &Tree,
    text: &str,
    range: Range<usize>,
    keep: &dyn Fn(u32) -> bool,
    inject: &mut Inject,
    time: &Time,
) -> Vec<Span> {
    let mut paint = vec![u32::MAX; range.len()];
    paint_node(
        config,
        tree.root_node(),
        text,
        0,
        range.clone(),
        &mut paint,
        keep,
        0,
        inject,
        time,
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
fn paint_node(
    config: &HighlightConfig,
    root: Node,
    text: &str,
    offset: usize,
    range: Range<usize>,
    paint: &mut [u32],
    keep: &dyn Fn(u32) -> bool,
    depth: usize,
    inject: &mut Inject,
    time: &Time,
) {
    // the part of `text` that is shown
    let local = range.start.saturating_sub(offset)..range.end.saturating_sub(offset);
    let local = local.start.min(text.len())..local.end.min(text.len());
    if local.is_empty() {
        return;
    }
    let bytes = text.as_bytes();
    let pieces = pieces(root, local.clone(), time);
    let mut found: Vec<(usize, usize, usize, u32)> = Vec::new();
    {
        let mut cursor = QueryCursor::new();
        for (node, part) in &pieces {
            let mut stop = |_: &QueryCursorState| time.check();
            let options = QueryCursorOptions::new().progress_callback(&mut stop);
            cursor.set_byte_range(part.clone());
            let mut captures =
                cursor.captures_with_options(&config.highlights, *node, bytes, options);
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
        for (node, part) in &pieces {
            let mut stop = |_: &QueryCursorState| time.check();
            let options = QueryCursorOptions::new().progress_callback(&mut stop);
            cursor.set_byte_range(part.clone());
            let mut matches = cursor.matches_with_options(injections, *node, bytes, options);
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
    }
    for (lang, start, end) in wanted {
        // the tree of a text that was edited since may cut a character
        let Some(inner_text) = text.get(start..end) else {
            continue;
        };
        let Some((inner, tree)) = inject(&(lang, offset + start, offset + end), inner_text) else {
            continue;
        };
        paint_node(
            &inner,
            tree.root_node(),
            inner_text,
            offset + start,
            range.clone(),
            paint,
            keep,
            depth + 1,
            inject,
            time,
        );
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

/// `edits` (byte ranges of `old` and of `new`, in order) as edits made one
/// after the other. `None` when they do not turn the one text into the other,
/// or are more than [`MOST`].
fn input_edits(
    old: &str,
    new: &str,
    edits: &[(Range<usize>, Range<usize>)],
) -> Option<Vec<InputEdit>> {
    if edits.len() > MOST {
        return None;
    }
    let mut out = Vec::with_capacity(edits.len());
    let (mut old_at, mut new_at, mut point) = (0, 0, Point::new(0, 0));
    for (was, is) in edits {
        let (gone, put) = (old.get(was.clone())?, new.get(is.clone())?);
        // what is between them is the same
        let between = new.get(new_at..is.start)?;
        if was.start.checked_sub(old_at)? != between.len() {
            return None;
        }
        let start = advance(point, between);
        point = advance(start, put);
        out.push(InputEdit {
            start_byte: is.start,
            old_end_byte: is.start + gone.len(),
            new_end_byte: is.end,
            start_position: start,
            old_end_position: advance(start, gone),
            new_end_position: point,
        });
        (old_at, new_at) = (was.end, is.end);
    }
    (old.len() - old_at == new.len() - new_at).then_some(out)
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
