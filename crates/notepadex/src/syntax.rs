//! Syntax highlighting in the editor (nex-syntax): which grammar a tab is
//! parsed with, its tree kept up to date, and the colours of the visible
//! lines.
//!
//! The colours come from the extension theme when one is chosen (its
//! `syntax` colours, as in zedex), else from the Notepad++ Style
//! Configurator: the theme picked with "Style Configurator: Select Theme"
//! in the command palette, `stylers.xml` in the settings folder (as
//! `%APPDATA%\Notepad++\stylers.xml` in Notepad++), or Notepad++'s own
//! default and dark mode themes.

use crate::syntax_errors::Errors;
#[cfg(not(target_arch = "wasm32"))]
use crate::syntax_sections::{self, Read, Sections};
use crate::syntax_window::{self as window, Window};
use crate::theme::{EditorColors, Theme};
use egui::Color32;
use nex_core::{Change, Document, Language, TextState};
use nex_syntax::lexers::{self, LexDoc, Lexer};
use nex_syntax::{
    grammars, DocSyntax, HighlightConfig, Loading, OutlineItem, Registry, Style, StyleSheet,
};
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

/// Documents above this size are not parsed as a whole: only what is
/// around the lines on screen is ([`crate::syntax_window`]).
const MAX_BYTES: usize = 16 << 20;

/// Command palette entries (outside the Notepad++ command range).
pub const CMD_TOGGLE: i32 = 900_200;
/// `CMD_THEME + i`: the i-th Notepad++ theme of [`themes`].
pub const CMD_THEME: i32 = 900_210;

/// How a run of text is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paint {
    pub color: Color32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

/// A run of a line in chars (`start..end` of the line's text).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Run {
    pub start: usize,
    pub end: usize,
    pub paint: Paint,
}

/// Lines of more bytes are highlighted only where they are on screen.
pub const LONG_LINE: usize = 20_000;

/// The chars of a line that are on screen, asked for lines longer than
/// [`LONG_LINE`] only.
pub type Shown<'a> = dyn Fn(usize) -> std::ops::Range<usize> + 'a;

/// What the editor asks for the colours of lines `first..last` of a
/// document: their runs, one list per line.
pub type Highlighter<'a> = dyn FnMut(&Document, usize, usize, &Shown) -> Vec<Vec<Run>> + 'a;

/// The stretches (bytes) to highlight for lines `first..last`: all of them
/// at once, or each line on its own when one of them is very long.
fn stretches(
    doc: &Document,
    first: usize,
    last: usize,
    shown: &Shown,
) -> Vec<std::ops::Range<usize>> {
    let start = |line| doc.char_to_offset(doc.line_start(line));
    let end = |line| doc.char_to_offset(doc.line_full_end(line));
    if end(last - 1) - start(first) <= LONG_LINE {
        return std::iter::once(start(first)..end(last - 1)).collect();
    }
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for line in first..last {
        let (a, b) = (start(line), end(line));
        if b - a > LONG_LINE {
            let (from, len) = (doc.line_start(line), doc.line_end(line));
            let r = shown(line);
            let at = |c: usize| doc.char_to_offset(from.saturating_add(c).min(len));
            out.push(at(r.start)..at(r.end));
        } else if let Some(o) = out.last_mut().filter(|o| o.end == a) {
            o.end = b;
        } else {
            out.push(a..b);
        }
    }
    out
}

/// Turns byte offsets of a text into char offsets. Asked in order they
/// take one pass over the text.
struct CharIndex<'a> {
    text: &'a str,
    ascii: bool,
    byte: usize,
    char: usize,
}

impl<'a> CharIndex<'a> {
    fn new(text: &'a str) -> Self {
        CharIndex {
            text,
            ascii: text.is_ascii(),
            byte: 0,
            char: 0,
        }
    }

    /// The char index of byte `byte`; inside a char, that of the next one.
    fn at(&mut self, byte: usize) -> usize {
        let byte = byte.min(self.text.len());
        if self.ascii {
            return byte;
        }
        if byte < self.byte {
            (self.byte, self.char) = (0, 0);
        }
        let starts = |b: &&u8| (**b as i8) >= -0x40;
        let part = &self.text.as_bytes()[self.byte..byte];
        self.char += part.iter().filter(starts).count();
        self.byte = byte;
        self.char
    }
}

struct Tab {
    parser: Parser,
    /// The text the parser has.
    at: Option<TextState>,
    /// The outline, and the revision it is of.
    outline: Option<(u64, Arc<Vec<OutlineItem>>)>,
    /// The runnables, and the revision they are of.
    runnables: Option<(u64, Arc<Vec<nex_syntax::Runnable>>)>,
    /// Both being made in the background, for this revision.
    making: Option<(u64, std::sync::mpsc::Receiver<nex_syntax::Items>)>,
    /// The parts of a large document that are parsed, the one used last
    /// first; `parser` is not used then.
    parts: Vec<Part>,
    /// The trees made for the parts there are, and how often that number
    /// changed.
    part_trees: (u64, u64),
    /// What is known of a large document that has no tree of all of it.
    #[cfg(not(target_arch = "wasm32"))]
    sections: Option<Sections>,
    /// The [`Sections::arrived`] the parts were last compared with.
    #[cfg(not(target_arch = "wasm32"))]
    parts_seen: u64,
    /// The mistakes in the syntax.
    errors: Errors,
    /// The highlights made in the background.
    painted: crate::syntax_behind::Painted,
    /// The same with those that are not drawn, for
    /// [`capture_ranges_soon`](Syntax::capture_ranges_soon).
    captured: crate::syntax_behind::Painted,
}

/// The parts kept of a document: the editor's, the minimap's above and below
/// it, the spell checker's and that of the other view.
const MAX_PARTS: usize = 5;

/// A change that reaches over fewer bytes is parsed again as one, even when
/// it was made of several edits.
const NARROW: usize = 512;

/// Edits of a text: byte ranges before and after them, in order.
type Edits = [(Range<usize>, Range<usize>)];

/// The single edits of the change `c`, when they are several with much
/// between them that stayed the same.
fn scattered(
    doc: &Document,
    since: &TextState,
    c: &Change,
) -> Option<Vec<(Range<usize>, Range<usize>)>> {
    if c.old_end.max(c.new_end) - c.start < NARROW {
        return None;
    }
    doc.edits_since(since).filter(|e| e.len() > 1)
}

/// A parsed part of a large document.
struct Part {
    window: Window,
    parser: Parser,
    /// The text of the document the part is of.
    at: Option<TextState>,
    /// Its highlights made in the background, and those with what is not
    /// drawn, as in [`Tab`].
    #[cfg(not(target_arch = "wasm32"))]
    painted: crate::syntax_behind::Painted,
    #[cfg(not(target_arch = "wasm32"))]
    captured: crate::syntax_behind::Painted,
}

#[cfg(not(target_arch = "wasm32"))]
impl Part {
    /// The highlights of `range` (bytes of `doc`) there are without waiting
    /// for those of the last edits: see [`crate::syntax_behind`]. `None` for
    /// a lexer, which is quick. Without `keep` also those that are not drawn.
    fn spans_soon(
        &mut self,
        registry: &mut Registry,
        doc: &Document,
        range: &Range<usize>,
        look: (u64, usize),
        keep: Option<&dyn Fn() -> Vec<bool>>,
    ) -> Option<Vec<nex_syntax::Span>> {
        let Parser::Tree { doc: syntax, .. } = &mut self.parser else {
            return None;
        };
        let (window, range) = (Some(&self.window), range.clone());
        let (painted, keep) = match keep {
            Some(keep) => (&mut self.painted, keep),
            None => (&mut self.captured, &Vec::new as _),
        };
        Some(painted.spans(syntax, registry, doc, window, range, look, keep))
    }
}

/// How soon the outline or the runnables of a document are wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Those of the text as it is, however long they take.
    Now,
    /// Those of a long document are made in the background; until then the
    /// ones from before the last edits, moved along with the text, will do.
    Soon,
    /// The document is being typed in (crate::pace): the ones there will do.
    Later,
}

/// Where byte `at` of the text before `edits` is now: one inside what was
/// replaced goes to its end. `near` is kept from one call to the next, which
/// is mostly about a place close by.
fn offset_now(edits: &Edits, at: usize, near: &std::cell::Cell<usize>) -> usize {
    let is_next = |i: usize| {
        (i == 0 || edits[i - 1].0.end < at) && edits.get(i).is_none_or(|e| e.0.end >= at)
    };
    let i = near.get();
    let next = (i..=(i + 2).min(edits.len()))
        .find(|i| is_next(*i))
        .unwrap_or_else(|| edits.partition_point(|(old, _)| old.end < at));
    near.set(next);
    match edits.get(next) {
        Some((old, new)) if old.start < at => new.end,
        _ => match next.checked_sub(1).map(|i| &edits[i]) {
            Some((old, new)) => at - old.end + new.end,
            None => at,
        },
    }
}

impl Ask {
    /// What a part that asks in every frame should ask.
    pub fn drawing(busy: bool) -> Ask {
        if busy {
            Ask::Later
        } else {
            Ask::Soon
        }
    }
}

/// Shorter documents (bytes) are never waited for.
const QUICK: usize = 32 << 10;

impl Tab {
    /// The items made in the background, when they have come; those of an
    /// older text are left alone. When items are wanted that are not there,
    /// has them made. Whether the ones there will do meanwhile.
    fn items_can_wait(&mut self, doc: &Document, ask: Ask) -> bool {
        let Parser::Tree { doc: syntax, .. } = &mut self.parser else {
            return false;
        };
        syntax.poll();
        if syntax.has_background() {
            let revision = doc.revision();
            if let Some((of, done)) = &self.making {
                match done.try_recv() {
                    Ok(items) => {
                        if *of == revision {
                            let outline = Some((revision, Arc::new(items.outline)));
                            let runnables = Some((revision, Arc::new(items.runnables)));
                            nex_syntax::drop_behind((
                                std::mem::replace(&mut self.outline, outline),
                                std::mem::replace(&mut self.runnables, runnables),
                            ));
                        }
                        self.making = None;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => self.making = None,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                }
            }
            if ask == Ask::Soon && doc.len_bytes() >= QUICK {
                let there = |r: Option<u64>| r == Some(revision);
                let old = !there(self.outline.as_ref().map(|o| o.0))
                    || !there(self.runnables.as_ref().map(|o| o.0));
                if old && self.making.is_none() && !syntax.pending() {
                    self.making = Some((revision, syntax.items_behind()));
                }
                return true;
            }
        }
        // a tree of the text before will not do: it repaints when done
        ask == Ask::Later || (ask == Ask::Soon && syntax.pending())
    }

    fn new(parser: Parser) -> Tab {
        Tab {
            parser,
            at: None,
            outline: None,
            runnables: None,
            making: None,
            parts: Vec::new(),
            part_trees: (0, 0),
            #[cfg(not(target_arch = "wasm32"))]
            sections: None,
            #[cfg(not(target_arch = "wasm32"))]
            parts_seen: 0,
            errors: Errors::default(),
            painted: Default::default(),
            captured: Default::default(),
        }
    }

    /// The highlights of `range` (bytes of the document), from its first
    /// part when it is `large`. Without `wait` a long injection has none
    /// until it is parsed.
    fn spans(
        &mut self,
        registry: &mut Registry,
        large: bool,
        range: Range<usize>,
        keep: &dyn Fn(u32) -> bool,
        wait: bool,
    ) -> Vec<nex_syntax::Span> {
        if !large {
            return self.parser.highlights(registry, range, keep, wait);
        }
        let Some(Part { window, parser, .. }) = self.parts.first_mut() else {
            return Vec::new();
        };
        let inside = window.inside(range.start)..window.inside(range.end);
        let mut spans = parser.highlights(registry, inside, keep, wait);
        for s in &mut spans {
            (s.start, s.end) = (window.outside(s.start), window.outside(s.end));
        }
        spans
    }

    /// Moves the outline and the runnables along with the text, `now` telling
    /// where a place from byte `first` on is now. They keep their revision,
    /// so they are made again when that is asked for.
    fn move_items(&mut self, first: usize, now: impl Fn(usize) -> usize) {
        let moved = |r: &mut std::ops::Range<usize>| {
            *r = now(r.start)..now(r.end);
        };
        if let Some((_, items)) = &mut self.outline {
            let after = |i: &&mut OutlineItem| i.range.end >= first;
            for i in Arc::make_mut(items).iter_mut().filter(after) {
                moved(&mut i.range);
                moved(&mut i.name_range);
                i.body.iter_mut().for_each(&moved);
                i.annotation.iter_mut().for_each(&moved);
            }
        }
        if let Some((_, items)) = &mut self.runnables {
            for r in Arc::make_mut(items) {
                moved(&mut r.run);
            }
        }
    }
}

/// What a tab's document is highlighted with.
enum Parser {
    /// A tree-sitter grammar (built in or from an extension).
    Tree {
        config: Arc<HighlightConfig>,
        doc: DocSyntax,
    },
    /// A port of the Lexilla lexer Notepad++ uses, for the languages
    /// without a grammar.
    Lexer(LexDoc),
}

impl Parser {
    /// Another parser of the same language, for a part of the text: the web
    /// app waits for that, and needs no worker for it.
    fn again(&self, registry: &mut Registry) -> Parser {
        match self {
            Parser::Tree { config, .. } => {
                let mut doc = DocSyntax::new(registry, config.clone());
                doc.stay_here();
                Parser::Tree {
                    config: config.clone(),
                    doc,
                }
            }
            Parser::Lexer(doc) => Parser::Lexer(LexDoc::new(doc.lexer())),
        }
    }

    /// Bytes of the text that the grammar could not make sense of; `None`
    /// for a lexer, which does not tell.
    fn errors(&self) -> Option<usize> {
        match self {
            Parser::Tree { doc, .. } => Some(doc.error_bytes()),
            Parser::Lexer(_) => None,
        }
    }

    /// About how many bytes it takes for a text of `len`.
    #[cfg(not(target_arch = "wasm32"))]
    fn weight(&self, len: usize) -> usize {
        match self {
            Parser::Tree { doc, .. } => doc.weight(),
            Parser::Lexer(_) => len,
        }
    }

    fn set_text(&mut self, text: String) {
        match self {
            Parser::Tree { doc, .. } => doc.set_text(text),
            Parser::Lexer(doc) => doc.set_text(text),
        }
    }

    /// [`set_text`](Self::set_text), or the start of it when the text is
    /// long.
    fn begin(&mut self, text: String) {
        match self {
            Parser::Tree { doc, .. } => doc.begin(text),
            Parser::Lexer(doc) => doc.set_text(text),
        }
    }

    /// See [`DocSyntax::has_background`].
    fn has_background(&self) -> bool {
        matches!(self, Parser::Tree { doc, .. } if doc.has_background())
    }

    /// Whether the text is still being parsed for the first time.
    fn beginning(&mut self) -> bool {
        match self {
            Parser::Tree { doc, .. } => {
                doc.poll();
                doc.beginning()
            }
            Parser::Lexer(_) => false,
        }
    }

    #[cfg(test)]
    fn is_pending(&self) -> bool {
        matches!(self, Parser::Tree { doc, .. } if doc.pending())
    }

    /// Waits until the text has been parsed once.
    fn begun(&mut self) {
        if self.beginning() {
            if let Parser::Tree { doc, .. } = self {
                doc.finish();
            }
        }
    }

    /// Makes one edit of the text. False when it could not.
    fn edit(&mut self, c: &Change, new: &str) -> bool {
        match self {
            Parser::Tree { doc, .. } => {
                let point = |(row, column)| nex_syntax::Point { row, column };
                let edit = nex_syntax::InputEdit {
                    start_byte: c.start,
                    old_end_byte: c.old_end,
                    new_end_byte: c.new_end,
                    start_position: point(c.start_point),
                    old_end_position: point(c.old_end_point),
                    new_end_position: point(c.new_end_point),
                };
                doc.edit(&edit, new)
            }
            Parser::Lexer(doc) => doc.edit(c.start..c.old_end, new),
        }
    }

    /// Makes many edits of the text at once, which is `text` then. False when
    /// it could not.
    fn edit_many(&mut self, edits: &Edits, text: String) -> bool {
        match self {
            Parser::Tree { doc, .. } => doc.edit_many(edits, text),
            Parser::Lexer(_) => false,
        }
    }

    fn highlights(
        &mut self,
        registry: &mut Registry,
        range: std::ops::Range<usize>,
        keep: &dyn Fn(u32) -> bool,
        wait: bool,
    ) -> Vec<nex_syntax::Span> {
        match self {
            Parser::Tree { doc, .. } if !wait => doc.highlights_soon(registry, range, keep).0,
            Parser::Tree { doc, .. } => doc.highlights(registry, range, keep),
            Parser::Lexer(doc) => doc.highlights(registry, range, keep),
        }
    }
}

/// A Notepad++ theme that can be picked.
pub struct NppTheme {
    pub name: String,
    source: ThemeSource,
}

enum ThemeSource {
    Builtin(&'static str),
    /// A theme of a Zed extension.
    Zed(Box<nex_ext::ThemeDef>),
    #[cfg(not(target_arch = "wasm32"))]
    File(std::path::PathBuf),
}

/// The name of the first theme of the list: stylers.xml.
pub const DEFAULT_NAME: &str = "Default (stylers.xml)";

impl NppTheme {
    /// The theme's XML, with the changes saved by the Style Configurator.
    pub fn xml(&self) -> Result<String, String> {
        if let ThemeSource::Zed(def) = &self.source {
            return Ok(crate::zed_theme::xml(def));
        }
        let custom = if self.name == DEFAULT_NAME {
            "stylers.xml".to_string()
        } else {
            format!("themes/{}.xml", self.name)
        };
        if let Some(xml) = crate::good_copies::read_config(&custom) {
            return Ok(xml);
        }
        match &self.source {
            ThemeSource::Builtin(xml) => Ok(xml.to_string()),
            ThemeSource::Zed(def) => Ok(crate::zed_theme::to_xml(def)),
            #[cfg(not(target_arch = "wasm32"))]
            ThemeSource::File(p) => std::fs::read_to_string(p).map_err(|e| e.to_string()),
        }
    }

    /// The Zed theme's name, for a theme of a Zed extension.
    pub fn zed(&self) -> Option<&str> {
        match &self.source {
            ThemeSource::Zed(def) => Some(&def.name),
            _ => None,
        }
    }

    fn load(&self) -> Result<StyleSheet, String> {
        StyleSheet::parse(&self.xml()?)
    }
}

/// The theme used when none is picked: stylers.xml, or DarkModeDefault in
/// dark mode, with the Style Configurator's changes.
pub fn default_theme_xml(dark: bool) -> String {
    if dark {
        crate::good_copies::read_config("themes/DarkModeDefault.xml")
            .unwrap_or_else(|| nex_syntax::npp_style::DARK_THEME.to_string())
    } else {
        crate::good_copies::read_config("stylers.xml")
            .unwrap_or_else(|| nex_syntax::npp_style::DEFAULT_THEME.to_string())
    }
}

macro_rules! bundled {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_str!(concat!("../../../resources/npp/themes/", $name, ".xml")))),*]
    };
}

/// The themes Notepad++ installs (`themes/*.xml`). The web app keeps only
/// the dark mode one, to stay small.
#[cfg(not(target_arch = "wasm32"))]
const BUNDLED: &[(&str, &str)] = bundled!(
    "Bespin",
    "Black board",
    "Choco",
    "DansLeRuSH-Dark",
    "DarkModeDefault",
    "Deep Black",
    "Hello Kitty",
    "HotFudgeSundae",
    "Mono Industrial",
    "Monokai",
    "MossyLawn",
    "Navajo",
    "Obsidian",
    "Plastic Code Wrap",
    "Ruby Blue",
    "Solarized",
    "Solarized-light",
    "Twilight",
    "Vibrant Ink",
    "Zenburn",
    "khaki",
    "vim Dark Blue",
);
#[cfg(target_arch = "wasm32")]
const BUNDLED: &[(&str, &str)] = bundled!("DarkModeDefault");

/// Every Notepad++ theme that can be picked: "Default (stylers.xml)",
/// the bundled ones, those in `<settings>/themes/` and the themes of the
/// enabled Zed extensions ("<name> (Zed)").
pub fn themes() -> Vec<NppTheme> {
    themes_with(user_themes())
}

/// The user's themes: the files in `<settings>/themes/`.
fn user_themes() -> Vec<PathBuf> {
    #[cfg(target_arch = "wasm32")]
    return Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = crate::lsp::config_dir().map(|d| d.join("themes"));
        let mut user: Vec<_> = (dir.and_then(|d| std::fs::read_dir(d).ok()).into_iter())
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml")))
            .collect();
        user.sort();
        user
    }
}

/// As [`themes`], for the Shortcut Mapper, which asks many times in every
/// frame: another thread looks for the user's themes now and then.
fn themes_seen() -> Vec<NppTheme> {
    type Seen = (Vec<PathBuf>, crate::drives::Look<Vec<PathBuf>>);
    static SEEN: std::sync::Mutex<Seen> =
        std::sync::Mutex::new((Vec::new(), crate::drives::Look::new()));
    const EVERY: std::time::Duration = std::time::Duration::from_secs(2);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let (known, look) = &mut *seen;
    let news = look.again(&crate::app::config_dir(), EVERY, || {
        let before = known.clone();
        move || Some(user_themes()).filter(|now| *now != before)
    });
    if let Some(now) = news {
        *known = now;
    }
    themes_with(known.clone())
}

fn themes_with(user: Vec<PathBuf>) -> Vec<NppTheme> {
    let mut out = vec![NppTheme {
        name: DEFAULT_NAME.into(),
        source: ThemeSource::Builtin(nex_syntax::npp_style::DEFAULT_THEME),
    }];
    out.extend(BUNDLED.iter().map(|(name, xml)| NppTheme {
        name: name.to_string(),
        source: ThemeSource::Builtin(xml),
    }));
    #[cfg(target_arch = "wasm32")]
    let _ = user;
    #[cfg(not(target_arch = "wasm32"))]
    for p in user {
        let name = p
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        out.retain(|t| t.name != name);
        out.push(NppTheme {
            name,
            source: ThemeSource::File(p),
        });
    }
    for def in crate::zed_theme::installed() {
        let name = crate::zed_theme::npp_name(&def.name);
        // its saved changes are read through the Zed theme
        out.retain(|t| t.name != name);
        out.push(NppTheme {
            name,
            source: ThemeSource::Zed(Box::new(def)),
        });
    }
    out
}

pub struct Syntax {
    pub enabled: bool,
    /// [`MAX_BYTES`]; less in the tests.
    limit: usize,
    /// Documents from this size on are looked at in parts too, where their
    /// language allows it: [`syntax_sections::LARGE`]; other in the tests.
    #[cfg(not(target_arch = "wasm32"))]
    large: usize,
    /// Long injections are waited for too in
    /// [`capture_ranges`](Self::capture_ranges): a command reads all of
    /// the text.
    pub patient: bool,
    registry: Registry,
    tabs: HashMap<u64, Tab>,
    /// Style key to how it is drawn; `None` inside: not drawn.
    palette: Vec<Option<Option<Paint>>>,
    /// What the palette was made for: extension theme, dark, Notepad++
    /// theme.
    palette_for: Option<(Option<String>, bool, Option<String>)>,
    /// The Notepad++ theme picked in the command palette.
    pub npp_theme: Option<String>,
    sheet: Option<StyleSheet>,
    /// The theme as the Style Configurator is changing it.
    preview: Option<String>,
    /// The extension theme's colours come from its Notepad++ theme
    /// ("<name> (Zed)"): it was changed in the Style Configurator, or is
    /// being changed.
    zed_sheet: bool,
    /// The extensions whose languages are registered (ids).
    extensions_seen: Vec<String>,
    /// Preferences > Language > Treat backslash as escape character for
    /// SQL.
    sql_backslash: bool,
    /// How often the theme changed.
    theme_changes: u64,
    /// What the theme makes of the colours of diagrams.
    hues: crate::tint::Hues,
}

impl Default for Syntax {
    fn default() -> Self {
        Syntax::new()
    }
}

impl Syntax {
    pub fn new() -> Syntax {
        Syntax {
            enabled: true,
            limit: MAX_BYTES,
            #[cfg(not(target_arch = "wasm32"))]
            large: syntax_sections::LARGE,
            patient: false,
            registry: Registry::new(),
            tabs: HashMap::new(),
            palette: Vec::new(),
            palette_for: None,
            npp_theme: load_choice(),
            sheet: None,
            preview: None,
            zed_sheet: false,
            extensions_seen: Vec::new(),
            sql_backslash: false,
            theme_changes: 0,
            hues: Default::default(),
        }
    }

    /// Registers the languages and grammars of the installed and enabled
    /// extensions, when they changed.
    pub fn sync_extensions(&mut self, store: &nex_ext::Store) {
        let enabled = || store.extensions.iter().filter(|e| e.enabled);
        let ids: Vec<String> = enabled()
            .map(|e| format!("{}@{}", e.id(), e.manifest.version))
            .collect();
        if ids == self.extensions_seen {
            return;
        }
        self.extensions_seen = ids;
        crate::zed_theme::set_installed(store);
        self.palette_for = None;
        self.registry.clear_extensions();
        for ext in enabled() {
            for name in ext.manifest.grammars.keys() {
                // compiled when the extension was packaged
                let wasm = ext.dir.join("grammars").join(format!("{name}.wasm"));
                if nex_core::fs::is_file(&wasm) {
                    self.registry.add_extension_grammar(name, &wasm);
                }
            }
            for lang in &ext.languages {
                self.registry
                    .add_extension_language(nex_syntax::ExtensionLanguage {
                        name: lang.name.clone(),
                        grammar: lang.grammar.clone(),
                        path_suffixes: lang.path_suffixes.clone(),
                        dir: lang.dir.clone(),
                    });
            }
        }
        // the documents are parsed again with what is there now
        self.tabs.clear();
    }

    /// Repaints when a grammar compiled in the background is ready.
    pub fn set_wake(&mut self, ctx: &egui::Context) {
        #[cfg(target_arch = "wasm32")]
        {
            let ctx = ctx.clone();
            let line = crate::platform::web_work::syntax_line(move || ctx.request_repaint());
            self.registry.set_far(line);
        }
        let ctx = ctx.clone();
        self.registry.set_wake(move || ctx.request_repaint());
    }

    /// Takes the grammars compiled in the background, once a frame.
    pub fn receive(&mut self) {
        self.registry.receive();
    }

    /// See [`Registry::loading`].
    pub fn loading(&self) -> bool {
        self.registry.loading()
    }

    /// Whether the grammar of `doc` is still being compiled: what is in it
    /// is not known yet.
    pub fn grammar_pending(&mut self, lang: &Language, doc: &Document) -> bool {
        self.enabled && matches!(self.config_for(lang, doc), Loading::Pending)
    }

    /// See [`Registry::loaded`].
    pub fn loaded(&self) -> usize {
        self.registry.loaded()
    }

    /// A number that changes when lines of tab `tab_id` have got colours
    /// that [`lines_soon`](Self::lines_soon) gave none for before: they
    /// took too long.
    pub fn late(&self, tab_id: u64) -> u64 {
        self.tabs.get(&tab_id).map_or(0, |t| t.painted.late())
    }

    /// Starts compiling the grammar of a document in the background, so
    /// it is (nearly) ready by the time the document is drawn.
    pub fn prepare(&mut self, lang: &Language, doc: &Document) {
        if self.enabled {
            let _ = self.config_for(lang, doc);
        }
    }

    /// Waits for the grammar of a document, when it is being compiled.
    pub fn wait(&mut self, lang: &Language, doc: &Document) {
        let _ = self.config_for_now(lang, doc);
    }

    /// The grammar a document is parsed with. Built-in grammars are
    /// compiled in the background: `Pending` until they are.
    fn config_for(&mut self, lang: &Language, doc: &Document) -> Loading {
        if lexer_for(lang, doc).is_some() {
            return Loading::Ready(None);
        }
        if let Some(g) = grammars::for_npp_language(lang, doc_file(doc)) {
            if !lang.name.starts_with("ext:") {
                return self.registry.builtin_nowait(g.name);
            }
        }
        // the grammar of an extension that is still being started
        let named = lang.name.strip_prefix("ext:").map(str::to_string);
        let language = named.or_else(|| {
            let ext = doc_file(doc)?.rsplit_once('.')?.1;
            self.registry.extension_language_of(ext)
        });
        if language.is_some_and(|l| self.registry.extension_loading(&l)) {
            return Loading::Pending;
        }
        Loading::Ready(self.config_for_now(lang, doc))
    }

    fn config_for_now(&mut self, lang: &Language, doc: &Document) -> Option<Arc<HighlightConfig>> {
        let file = doc
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|f| f.to_str());
        if let Some(name) = lang.name.strip_prefix("ext:") {
            return self.registry.extension(name).or_else(|| {
                // an extension language that brings no queries
                self.registry.by_name(name)
            });
        }
        if let Some(g) = grammars::for_npp_language(lang, file) {
            return self.registry.builtin(g.name);
        }
        // an extension that knows the file's extension
        let ext = file?.rsplit_once('.')?.1.to_string();
        self.registry.by_name(&ext)
    }

    /// Preferences > Language > Treat backslash as escape character for
    /// SQL. The SQL grammar knows only `''`; with the option a `\'` (or
    /// `\"`) is read as that, and `\\` as two plain characters.
    pub fn set_sql_backslash_escape(&mut self, on: bool) {
        if self.sql_backslash != on {
            self.sql_backslash = on;
            for t in self.tabs.values_mut() {
                t.at = None;
                t.parts.clear();
                #[cfg(not(target_arch = "wasm32"))]
                {
                    t.sections = None;
                }
            }
        }
    }

    /// A parser for the grammar called `name` (see
    /// [`Registry::parser_of`]).
    pub fn parser_of(&mut self, name: &str) -> Option<(String, nex_syntax::structural::Parser)> {
        self.registry.parser_of(name)
    }

    pub fn forget(&mut self, tab_id: u64) {
        self.tabs.remove(&tab_id);
    }

    /// [`forget`](Self::forget), but dropping what there was of the tab is
    /// left to the caller: the tree of a long text takes a moment.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn take(&mut self, tab_id: u64) -> Option<Box<dyn std::any::Any + Send>> {
        self.tabs.remove(&tab_id).map(|t| Box::new(t) as _)
    }

    /// Takes the trees made in the background since, also of tabs that are
    /// out of sight by now: nobody else asks for those. Whether some are
    /// still being made.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn poll(&mut self) -> bool {
        let mut pending = false;
        for tab in self.tabs.values_mut() {
            let parts = tab.parts.iter_mut().map(|p| &mut p.parser);
            pending |= tab.sections.as_mut().is_some_and(Sections::poll);
            for parser in std::iter::once(&mut tab.parser).chain(parts) {
                if let Parser::Tree { doc, .. } = parser {
                    doc.poll();
                    pending |= doc.pending();
                }
            }
        }
        pending
    }

    /// About how many bytes the tree of a tab takes, whose text has `len`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn weight(&self, tab_id: u64, len: usize) -> usize {
        self.tabs.get(&tab_id).map_or(0, |t| {
            // (parts also stand in for a tree that is being made: it may be
            // there by now)
            let whole = match t.parser {
                Parser::Lexer(_) if !t.parts.is_empty() => 0,
                _ => t.parser.weight(len),
            };
            let parts = t.parts.iter();
            let sections = t.sections.as_ref().map_or(0, Sections::weight);
            whole
                + sections
                + parts
                    .map(|p| p.parser.weight(p.window.end - p.window.start))
                    .sum::<usize>()
        })
    }

    /// Makes the palette fit the theme.
    pub fn sync_theme(&mut self, extension_theme: Option<&nex_ext::ThemeDef>, theme: &Theme) {
        let key = (
            extension_theme.map(|d| d.name.clone()),
            theme.is_dark(),
            self.npp_theme.clone(),
        );
        if self.palette_for.as_ref() == Some(&key) {
            return;
        }
        self.palette_for = Some(key);
        self.palette.clear();
        self.theme_changes += 1;
        self.zed_sheet = extension_theme
            .is_some_and(|d| self.preview.is_some() || crate::zed_theme::customized(&d.name));
        self.sheet = match extension_theme {
            Some(_) if !self.zed_sheet => None,
            _ => Some(self.style_sheet(theme.is_dark(), extension_theme)),
        };
        // the styles in use, then the theme's named colours
        let mut lists: Vec<Vec<[u8; 3]>> = Vec::new();
        lists.extend(self.sheet.as_ref().map(StyleSheet::colors));
        if let Some(def) = extension_theme {
            let rgb = |c: &nex_ext::Rgba| [c.r, c.g, c.b];
            let named = ["red", "green", "yellow", "blue", "magenta", "cyan"];
            let named = named.iter().filter_map(|n| {
                let key = format!("terminal.ansi.{n}");
                def.style.get(&key).map(rgb)
            });
            lists.push(named.collect());
            lists.push(def.syntax.values().map(rgb).collect());
        }
        self.hues = crate::tint::Hues::of(&lists);
    }

    /// The Notepad++ theme in use: the one being changed, the extension
    /// theme's, or the one picked.
    fn style_sheet(&self, dark: bool, extension_theme: Option<&nex_ext::ThemeDef>) -> StyleSheet {
        if let Some(Ok(sheet)) = self.preview.as_deref().map(StyleSheet::parse) {
            return sheet;
        }
        if let Some(def) = extension_theme {
            if let Ok(sheet) = StyleSheet::parse(&crate::zed_theme::xml(def)) {
                return sheet;
            }
        }
        if let Some(name) = &self.npp_theme {
            if let Some(Ok(sheet)) = themes().iter().find(|t| &t.name == name).map(|t| t.load()) {
                return sheet;
            }
        }
        StyleSheet::parse(&default_theme_xml(dark)).unwrap_or_else(|_| {
            if dark {
                StyleSheet::dark_theme()
            } else {
                StyleSheet::default_theme()
            }
        })
    }

    /// Shows a theme being changed (Style Configurator), or stops.
    pub fn set_preview(&mut self, xml: Option<String>) {
        self.preview = xml;
        self.reload();
    }

    /// Reads the theme again on the next frame.
    pub fn reload(&mut self) {
        self.palette_for = None;
    }

    /// The colours diagrams are shown in, on the editor's `colors`.
    pub fn tint(&self, colors: &EditorColors) -> crate::tint::Tint {
        crate::tint::Tint::new(colors, self.hues)
    }

    /// How often the theme changed: what was read from it is out of date
    /// when this is another number.
    pub fn theme_changes(&self) -> u64 {
        self.theme_changes
    }

    /// The Notepad++ theme in use; None: an extension theme's own colours.
    pub fn sheet(&self) -> Option<&StyleSheet> {
        self.sheet.as_ref()
    }

    /// The editor colours of the picked Notepad++ theme (its Global
    /// Styles), over those of `base`.
    pub fn editor_colors(&self, base: EditorColors) -> EditorColors {
        let Some(sheet) = self
            .sheet
            .as_ref()
            .filter(|_| self.npp_theme.is_some() || self.preview.is_some() || self.zed_sheet)
        else {
            return base;
        };
        let c = |rgb: Option<[u8; 3]>| rgb.map(|[r, g, b]| Color32::from_rgb(r, g, b));
        let fg = |name: &str| c(sheet.global(name).and_then(|s| s.fg));
        let bg = |name: &str| c(sheet.global(name).and_then(|s| s.bg));
        EditorColors {
            bg: bg("Default Style").unwrap_or(base.bg),
            fg: fg("Default Style").unwrap_or(base.fg),
            current_line: bg("Current line background colour").unwrap_or(base.current_line),
            selection: bg("Selected text colour").unwrap_or(base.selection),
            margin_bg: bg("Line number margin").unwrap_or(base.margin_bg),
            margin_fg: fg("Line number margin").unwrap_or(base.margin_fg),
            fold_margin: bg("Fold margin").unwrap_or(base.fold_margin),
            fold_fg: fg("Fold").unwrap_or(base.fold_fg),
            fold_fill: bg("Fold").unwrap_or(base.fold_fill),
            fold_active: fg("Fold active").unwrap_or(base.fold_active),
            whitespace: fg("White space symbol").unwrap_or(base.whitespace),
            indent_guide: fg("Indent guideline style").unwrap_or(base.indent_guide),
            brace: fg("Brace highlight style").unwrap_or(base.brace),
            bad_brace: fg("Bad brace colour").unwrap_or(base.bad_brace),
            caret: fg("Caret colour").unwrap_or(base.caret),
            edge: fg("Edge colour").unwrap_or(base.edge),
            selected_fg: fg("Selected text colour").unwrap_or(base.selected_fg),
            eol_custom: fg("EOL custom color").unwrap_or(base.eol_custom),
            npc_custom: fg("Non-printing characters custom color").unwrap_or(base.npc_custom),
        }
    }

    /// The editor's font in the theme in use: Global Styles > Default
    /// Style, and what Global override forces. A Zed theme not changed in
    /// the Style Configurator has none (the built-in font).
    pub fn editor_font(&self) -> crate::editor_font::Spec {
        self.sheet
            .as_ref()
            .map(crate::editor_font::Spec::of)
            .unwrap_or_default()
    }

    fn resolve(&mut self, extension_theme: Option<&nex_ext::ThemeDef>) {
        while self.palette.len() < self.registry.key_count() {
            let id = self.palette.len() as u32;
            let extension_theme = extension_theme.filter(|_| !self.zed_sheet);
            let paint = self.registry.key(id).and_then(|(lexer, capture)| {
                if let Some(def) = extension_theme {
                    // a lexer's style: `capture|#id`
                    let capture = capture.split("|#").next().unwrap_or(capture);
                    let c = def.syntax_color(capture)?;
                    return Some(Paint {
                        color: Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a.max(0x60)),
                        bold: false,
                        italic: false,
                        underline: false,
                    });
                }
                let s: Style = self.sheet.as_ref()?.style_for(lexer, capture)?;
                let [r, g, b] = s.fg?;
                Some(Paint {
                    color: Color32::from_rgb(r, g, b),
                    bold: s.bold,
                    italic: s.italic,
                    underline: s.underline,
                })
            });
            self.palette.push(Some(paint));
        }
    }

    /// The colour of highlight name `capture` ("function", "type"...) in
    /// language `lexer`, for colours that come from a language server.
    pub fn capture_paint(
        &self,
        lexer: &str,
        capture: &str,
        extension_theme: Option<&nex_ext::ThemeDef>,
    ) -> Option<Paint> {
        if !self.enabled {
            return None;
        }
        if let Some(def) = extension_theme.filter(|_| !self.zed_sheet) {
            let c = def.syntax_color(capture)?;
            return Some(Paint {
                color: Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a.max(0x60)),
                bold: false,
                italic: false,
                underline: false,
            });
        }
        let s: Style = self.sheet.as_ref()?.style_for(lexer, capture)?;
        let [r, g, b] = s.fg?;
        Some(Paint {
            color: Color32::from_rgb(r, g, b),
            bold: s.bold,
            italic: s.italic,
            underline: s.underline,
        })
    }

    /// The runs of lines `first..last` of a tab's document. Lines without
    /// highlighting get none.
    #[allow(clippy::too_many_arguments)]
    pub fn lines(
        &mut self,
        tab_id: u64,
        lang: &Language,
        doc: &Document,
        extension_theme: Option<&nex_ext::ThemeDef>,
        first: usize,
        last: usize,
        shown: &Shown,
    ) -> Vec<Vec<Run>> {
        let lines = first..last;
        self.lines_or_wait(tab_id, lang, doc, extension_theme, lines, shown, true)
    }

    /// [`lines`](Self::lines); without `wait` a part in another language has
    /// no colours until its grammar has loaded and it is parsed.
    #[allow(clippy::too_many_arguments)]
    fn lines_or_wait(
        &mut self,
        tab_id: u64,
        lang: &Language,
        doc: &Document,
        extension_theme: Option<&nex_ext::ThemeDef>,
        lines: Range<usize>,
        shown: &Shown,
        wait: bool,
    ) -> Vec<Vec<Run>> {
        let (first, last) = (lines.start, lines.end.min(doc.len_lines()));
        if !self.enabled || first >= last {
            return Vec::new();
        }
        if !self.prepare_tab(tab_id, lang, doc) {
            return Vec::new();
        }
        self.resolve(extension_theme);
        let start = doc.char_to_offset(doc.line_start(first));
        let end = doc.char_to_offset(doc.line_full_end(last - 1));
        let large = self.in_parts(tab_id, lang, doc);
        if large {
            if !self.part(tab_id, lang, doc, start..end) {
                return Vec::new();
            }
        } else {
            self.bring_up_to_date(tab_id, lang, doc);
        }
        let tab = self.tabs.get_mut(&tab_id).expect("just made");
        tab.parser.begun();
        let stretches = stretches(doc, first, last, shown);
        let palette = &self.palette;
        // keys made while highlighting (an injected language) are drawn
        // from the next frame on
        let keep = |k: u32| match palette.get(k as usize) {
            Some(Some(p)) => p.is_some(),
            _ => true,
        };
        let mut spans = Vec::new();
        #[cfg(not(target_arch = "wasm32"))]
        let stretches = match (large && !wait, &stretches[..], tab.parts.first_mut()) {
            // typing in it does not wait for them
            (true, [range], Some(part)) => {
                let known = palette.len() + self.registry.loaded();
                let look = (self.theme_changes, known);
                let keep = || palette.iter().map(|p| !matches!(p, Some(None))).collect();
                match part.spans_soon(&mut self.registry, doc, range, look, Some(&keep)) {
                    Some(found) => {
                        spans = found;
                        Vec::new()
                    }
                    None => stretches,
                }
            }
            _ => stretches,
        };
        for r in stretches {
            spans.extend(tab.spans(&mut self.registry, large, r, &keep, wait));
        }
        self.resolve(extension_theme);
        self.runs(doc, &spans, first, last)
    }

    /// [`lines`](Self::lines) for a document that is typed in: those of a
    /// long one are highlighted in the background, and until that is done
    /// the colours there are move along with the text. A part in another
    /// language has no colours until its grammar has loaded.
    #[allow(clippy::too_many_arguments)]
    pub fn lines_soon(
        &mut self,
        tab_id: u64,
        lang: &Language,
        doc: &Document,
        extension_theme: Option<&nex_ext::ThemeDef>,
        first: usize,
        last: usize,
        shown: &Shown,
    ) -> Vec<Vec<Run>> {
        {
            let last = last.min(doc.len_lines());
            let long = (nex_syntax::SHORT..=self.limit).contains(&doc.len_bytes());
            if self.enabled
                && first < last
                && long
                && self.prepare_tab(tab_id, lang, doc)
                && !self.in_parts(tab_id, lang, doc)
            {
                let start = doc.char_to_offset(doc.line_start(first));
                let end = doc.char_to_offset(doc.line_full_end(last - 1));
                // all of the lines, or the part on screen of a very long one
                let wanted = stretches(doc, first, last, shown);
                let whole = wanted.len() == 1 && wanted[0] == (start..end);
                let tab = self.tabs.get(&tab_id).expect("just made");
                let tree = matches!(tab.parser, Parser::Tree { .. });
                if tree && wanted.len() == 1 {
                    self.resolve(extension_theme);
                    self.bring_up_to_date(tab_id, lang, doc);
                }
                let tab = self.tabs.get_mut(&tab_id).expect("just made");
                let tree = tree && tab.parser.has_background();
                if tree && wanted.len() == 1 && (whole || !tab.parser.beginning()) {
                    if tab.parser.beginning() && !tab.painted.covers(doc, &wanted[0]) {
                        return self.first_look(tab_id, lang, doc, extension_theme, first, last);
                    }
                    let palette = &self.palette;
                    let keep = || palette.iter().map(|p| !matches!(p, Some(None))).collect();
                    // (both only grow)
                    let known = palette.len() + self.registry.loaded();
                    let look = (self.theme_changes, known);
                    let tab = self.tabs.get_mut(&tab_id).expect("just made");
                    if let Parser::Tree { doc: syntax, .. } = &mut tab.parser {
                        let registry = &mut self.registry;
                        let range = wanted[0].clone();
                        let spans = tab
                            .painted
                            .spans(syntax, registry, doc, None, range, look, &keep);
                        self.resolve(extension_theme);
                        return self.runs(doc, &spans, first, last);
                    }
                }
            }
        }
        self.lines_or_wait(
            tab_id,
            lang,
            doc,
            extension_theme,
            first..last,
            shown,
            false,
        )
    }

    /// The runs of lines `first..last` of a long document that is parsed for
    /// the first time: only the part around them is, until that is done.
    fn first_look(
        &mut self,
        tab_id: u64,
        lang: &Language,
        doc: &Document,
        extension_theme: Option<&nex_ext::ThemeDef>,
        first: usize,
        last: usize,
    ) -> Vec<Vec<Run>> {
        let start = doc.char_to_offset(doc.line_start(first));
        let end = doc.char_to_offset(doc.line_full_end(last - 1));
        if !self.part(tab_id, lang, doc, start..end) {
            return Vec::new();
        }
        let palette = &self.palette;
        let keep = |k: u32| !matches!(palette.get(k as usize), Some(None));
        let tab = self.tabs.get_mut(&tab_id).expect("just made");
        let spans = tab.spans(&mut self.registry, true, start..end, &keep, false);
        self.resolve(extension_theme);
        self.runs(doc, &spans, first, last)
    }

    /// `spans` as the runs of lines `first..last`.
    fn runs(
        &self,
        doc: &Document,
        spans: &[nex_syntax::Span],
        first: usize,
        last: usize,
    ) -> Vec<Vec<Run>> {
        let mut out = Vec::with_capacity(last - first);
        let mut si = 0;
        for line in first..last {
            let line_start = doc.char_to_offset(doc.line_start(line));
            let line_end = doc.char_to_offset(doc.line_end(line));
            let mut runs = Vec::new();
            while si < spans.len() && spans[si].end <= line_start {
                si += 1;
            }
            // of a very long line only the part with spans is read
            let (text, from, chars) = if line_end - line_start > LONG_LINE {
                let here = &spans[si..];
                let here = &here[..here.partition_point(|s| s.start < line_end)];
                let from = here.first().map_or(line_start, |s| s.start.max(line_start));
                let to = here.last().map_or(from, |s| s.end.min(line_end));
                let rope = doc.rope();
                let from = rope.floor_char_boundary(from);
                let to = rope.ceil_char_boundary(to).max(from);
                let text: String = rope.chunks_in_range(from..to).collect();
                let chars = doc.offset_to_char(from) - doc.line_start(line);
                (text, from - line_start, chars)
            } else {
                (doc.line_text(line), 0, 0)
            };
            let mut index = CharIndex::new(&text);
            let mut char_at = |byte: usize| chars + index.at(byte - from);
            let mut j = si;
            while j < spans.len() && spans[j].start < line_end {
                let s = spans[j];
                j += 1;
                let Some(Some(Some(paint))) = self.palette.get(s.key as usize) else {
                    continue;
                };
                let a = s.start.max(line_start) - line_start;
                let b = s.end.min(line_end) - line_start;
                if a >= b {
                    continue;
                }
                runs.push(Run {
                    start: char_at(a),
                    end: char_at(b),
                    paint: *paint,
                });
            }
            out.push(runs);
        }
        out
    }
}

impl Syntax {
    /// Makes sure tab `tab_id` has the parser of its language. False while
    /// its grammar loads, or when it has none.
    fn prepare_tab(&mut self, tab_id: u64, lang: &Language, doc: &Document) -> bool {
        if let Some(lexer) = lexer_for(lang, doc) {
            if !matches!(self.tabs.get(&tab_id), Some(Tab { parser: Parser::Lexer(d), .. }) if std::ptr::eq(d.lexer(), lexer))
            {
                let parser = Parser::Lexer(LexDoc::new(lexer));
                self.tabs.insert(tab_id, Tab::new(parser));
            }
        } else {
            let config = match self.config_for(lang, doc) {
                Loading::Ready(Some(config)) => config,
                Loading::Ready(None) => {
                    self.tabs.remove(&tab_id);
                    return false;
                }
                // drawn without colours until the grammar is ready
                Loading::Pending => return false,
            };
            self.tree_tab(tab_id, config);
        }
        true
    }

    /// A number that changes when more of tab `tab_id` was parsed:
    /// [`capture_ranges`](Self::capture_ranges) then has more to tell.
    pub fn trees(&mut self, tab_id: u64) -> u64 {
        let Some(tab) = self.tabs.get_mut(&tab_id) else {
            return 0;
        };
        // (both only grow)
        let captured = tab.captured.arrived();
        // the parts of a large document come and go
        let mut of_parts = 0;
        for p in &mut tab.parts {
            if let Parser::Tree { doc, .. } = &mut p.parser {
                doc.poll();
                of_parts += 1 + doc.trees();
                #[cfg(not(target_arch = "wasm32"))]
                {
                    of_parts += p.captured.arrived();
                }
            }
        }
        if of_parts != tab.part_trees.0 {
            tab.part_trees = (of_parts, tab.part_trees.1 + 1);
        }
        match &mut tab.parser {
            Parser::Tree { doc, .. } => {
                doc.poll();
                doc.trees() + captured + tab.part_trees.1
            }
            Parser::Lexer(_) => 0,
        }
    }

    /// [`capture_ranges`](Self::capture_ranges) for a document that is typed
    /// in: a long one is looked through in the background, and until that is
    /// done the ranges there are move along with the text.
    /// [`trees`](Self::trees) tells when to ask again.
    pub fn capture_ranges_soon(
        &mut self,
        tab_id: u64,
        lang: &Language,
        doc: &Document,
        lines: Range<usize>,
        wanted: impl Fn(&str) -> bool,
    ) -> Option<Vec<Vec<(usize, usize)>>> {
        self.captures(tab_id, lang, doc, lines, wanted, true)
    }

    /// The char ranges of lines `first..last` that a highlight name
    /// matching `wanted` covers ("comment", "string"...), one list a line,
    /// for the spell checker. Lines longer than [`LONG_LINE`] have none.
    /// `None` without highlighting (switched off, or the grammar still
    /// loading).
    pub fn capture_ranges(
        &mut self,
        tab_id: u64,
        lang: &Language,
        doc: &Document,
        first: usize,
        last: usize,
        wanted: impl Fn(&str) -> bool,
    ) -> Option<Vec<Vec<(usize, usize)>>> {
        self.captures(tab_id, lang, doc, first..last, wanted, false)
    }

    fn captures(
        &mut self,
        tab_id: u64,
        lang: &Language,
        doc: &Document,
        lines: Range<usize>,
        wanted: impl Fn(&str) -> bool,
        soon: bool,
    ) -> Option<Vec<Vec<(usize, usize)>>> {
        // (the web app has no other thread to parse a long text for this)
        let soon = soon || crate::platform::IS_WEB;
        let (first, last) = (lines.start, lines.end);
        if !self.enabled || first >= last || doc.is_outside() {
            return None;
        }
        if !self.prepare_tab(tab_id, lang, doc) {
            return None;
        }
        let last = last.min(doc.len_lines());
        if first >= last {
            return Some(Vec::new());
        }
        let start = doc.char_to_offset(doc.line_start(first));
        let end = doc.char_to_offset(doc.line_full_end(last - 1));
        let mut large = self.in_parts(tab_id, lang, doc);
        if !large {
            self.bring_up_to_date(tab_id, lang, doc);
            // the part on screen will do until all of it is parsed
            let tab = self.tabs.get_mut(&tab_id)?;
            large = tab.parser.beginning();
            if large && soon && end - start <= LONG_LINE && tab.captured.covers(doc, &(start..end))
            {
                large = false;
            }
        }
        if large && !self.part(tab_id, lang, doc, start..end) {
            return None;
        }
        let tab = self.tabs.get_mut(&tab_id)?;
        let mut spans = Vec::new();
        let mut rest = stretches(doc, first, last, &|_| 0..0);
        let long = doc.len_bytes() >= nex_syntax::SHORT && tab.parser.has_background();
        if soon && !large && long && rest.len() == 1 {
            if let Parser::Tree { doc: syntax, .. } = &mut tab.parser {
                let registry = &mut self.registry;
                let range = rest.remove(0);
                let look = (0, registry.loaded());
                spans = tab
                    .captured
                    .spans(syntax, registry, doc, None, range, look, &Vec::new);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if soon && large && rest.len() == 1 {
            let look = (0, self.registry.loaded());
            let part = tab.parts.first_mut();
            let found =
                part.and_then(|p| p.spans_soon(&mut self.registry, doc, &rest[0], look, None));
            if let Some(found) = found {
                spans = found;
                rest.clear();
            }
        }
        for r in rest {
            spans.extend(tab.spans(&mut self.registry, large, r, &|_| true, self.patient));
        }
        let mut out = Vec::with_capacity(last - first);
        let mut si = 0;
        for line in first..last {
            let line_start = doc.char_to_offset(doc.line_start(line));
            let line_end = doc.char_to_offset(doc.line_end(line));
            let mut ranges = Vec::new();
            while si < spans.len() && spans[si].end <= line_start {
                si += 1;
            }
            let mut text: Option<String> = None;
            let mut found = Vec::new();
            let mut j = si;
            while j < spans.len() && spans[j].start < line_end {
                let s = spans[j];
                j += 1;
                let hit = self
                    .registry
                    .key(s.key)
                    .is_some_and(|(_, capture)| wanted(capture));
                let a = s.start.max(line_start) - line_start;
                let b = s.end.min(line_end) - line_start;
                if !hit || a >= b {
                    continue;
                }
                text.get_or_insert_with(|| doc.line_text(line));
                found.push((a, b));
            }
            if let Some(text) = &text {
                let mut index = CharIndex::new(text);
                ranges.extend(found.iter().map(|&(a, b)| (index.at(a), index.at(b))));
            }
            out.push(ranges);
        }
        Some(out)
    }

    /// Whether only parts of the document of tab `tab_id`, which has its
    /// parser, are parsed: a tree of all of it would take too much memory.
    /// Where the things in it begin is looked for in the background then.
    #[cfg_attr(target_arch = "wasm32", allow(unused_variables))]
    fn in_parts(&mut self, tab_id: u64, lang: &Language, doc: &Document) -> bool {
        if doc.len_bytes() > self.limit {
            return true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(tab) = self.tabs.get_mut(&tab_id) {
            // not to and fro when it is about that large
            let least = match tab.sections {
                Some(_) => self.large / 2,
                None => self.large,
            };
            let splits = match &tab.parser {
                Parser::Tree { config, .. } => nex_syntax::sections::splits(config),
                Parser::Lexer(_) => false,
            };
            if !splits || doc.len_bytes() < least {
                tab.sections = None;
                tab.parts_seen = 0;
                return false;
            }
            // what is parsed is not quite the text then
            let read: Read = match self.sql_backslash && lang.lang_type == nex_core::LangType::SQL {
                true => sql_escapes,
                false => |text| text,
            };
            let sections = tab.sections.get_or_insert_with(|| Sections::new(read));
            if let Parser::Tree { doc: syntax, .. } = &tab.parser {
                sections.update(syntax, doc);
            }
            if sections.refused() {
                return false;
            }
            if sections.arrived() != tab.parts_seen {
                tab.parts_seen = sections.arrived();
                // those from before begin where it seemed right
                if let Some(scan) = sections.scan() {
                    tab.parts.retain(|p| scan.starts_at(p.window.start));
                }
            }
            if tab.at.is_some() {
                // it was small until now
                let parser = tab.parser.again(&mut self.registry);
                let new = Tab {
                    sections: tab.sections.take(),
                    parts_seen: tab.parts_seen,
                    errors: std::mem::take(&mut tab.errors),
                    ..Tab::new(parser)
                };
                nex_syntax::drop_behind(std::mem::replace(tab, new));
            }
            if let (Some(sections), Parser::Tree { doc: syntax, .. }) =
                (&mut tab.sections, &tab.parser)
            {
                if sections.unknown() {
                    sections.begin(syntax, doc);
                }
            }
            return true;
        }
        false
    }

    /// What is known of the document of tab `tab_id`, which is
    /// [`in_parts`](Self::in_parts), as soon as `ask` says. `None` when it
    /// turns out that it needs a tree of all of it.
    #[cfg(not(target_arch = "wasm32"))]
    fn sections(&mut self, tab_id: u64, doc: &Document, ask: Ask) -> Option<&mut Sections> {
        let tab = self.tabs.get_mut(&tab_id)?;
        let (Some(sections), Parser::Tree { doc: syntax, .. }) = (&mut tab.sections, &tab.parser)
        else {
            return None;
        };
        match ask {
            Ask::Now => sections.finish(syntax, doc),
            Ask::Soon => sections.begin(syntax, doc),
            Ask::Later => {}
        }
        (!sections.refused()).then_some(sections)
    }

    /// Makes sure tab `tab_id` is parsed with the grammar of `config`.
    fn tree_tab(&mut self, tab_id: u64, config: Arc<HighlightConfig>) {
        if !matches!(self.tabs.get(&tab_id), Some(Tab { parser: Parser::Tree { config: c, .. }, .. }) if Arc::ptr_eq(c, &config))
        {
            let doc = DocSyntax::new(&mut self.registry, config.clone());
            let parser = Parser::Tree { config, doc };
            self.tabs.insert(tab_id, Tab::new(parser));
        }
    }

    /// Makes the first part of tab `tab_id`, whose document is large (or not
    /// parsed yet), one that has bytes `range` of the text as it is now. False when that is
    /// too much to parse.
    fn part(&mut self, tab_id: u64, lang: &Language, doc: &Document, range: Range<usize>) -> bool {
        if range.len() > window::LONGEST {
            return false;
        }
        let sql = self.sql_backslash && lang.lang_type == nex_core::LangType::SQL;
        let Some(tab) = self.tabs.get_mut(&tab_id) else {
            return false;
        };
        if tab.at.is_some() && doc.len_bytes() > self.limit {
            // it was small until now
            *tab = Tab::new(tab.parser.again(&mut self.registry));
        }
        let rope = doc.rope();
        let slice = |r: Range<usize>| -> String { rope.chunks_in_range(r).collect() };
        let whole = |w: &Window| {
            let around = w.lead.len() + w.tail.len();
            let mut text = String::with_capacity(around + w.end - w.start);
            text.push_str(&w.lead);
            text.extend(rope.chunks_in_range(w.start..w.end));
            text.push_str(&w.tail);
            // the escapes keep every byte where it is
            if sql {
                sql_escapes(text)
            } else {
                text
            }
        };

        // the parts there are follow the text
        tab.parts.retain_mut(|p| {
            let Some(at) = &p.at else { return false };
            if doc.is_state(at) {
                return true;
            }
            let Some(c) = doc.change_since(at) else {
                return false;
            };
            if let Some(edits) = scattered(doc, at, &c) {
                let Some(inner) = p.window.follow_many(&edits) else {
                    return false;
                };
                p.at = Some(doc.text_state());
                let whole = || whole(&p.window);
                if !inner.is_empty() && (sql || !p.parser.edit_many(&inner, whole())) {
                    p.parser.begin(whole());
                }
                return true;
            }
            let before = p.window.clone();
            if !p.window.follow(&c) {
                return false;
            }
            p.at = Some(doc.text_state());
            let within = before.start <= c.start && c.old_end <= before.end;
            if within {
                let begin = rope.offset_to_point(p.window.start);
                let (row, column) = (begin.row as usize, begin.column as usize);
                let inner = p.window.change(&c, row, column);
                let new = slice(c.start..c.new_end);
                if sql || !p.parser.edit(&inner, &new) {
                    // compares the two, and parses what is new
                    p.parser.begin(whole(&p.window));
                }
            }
            true
        });
        if let Some(i) = tab.parts.iter().position(|p| p.window.covers(&range)) {
            tab.parts[..=i].rotate_right(1);
            return true;
        }

        // another part, around the range
        #[cfg(not(target_arch = "wasm32"))]
        let known = tab.sections.as_ref().and_then(Sections::scan);
        #[cfg(not(target_arch = "wasm32"))]
        let known = known.and_then(|s| Some((s, window::between(s, &range)?)));
        #[cfg(not(target_arch = "wasm32"))]
        let known = match (known, &tab.parser) {
            (Some((scan, (from, to))), Parser::Tree { config, .. }) => {
                let around = scan.around(config, from, to);
                Some((from.at, to.map(|to| to.at), around))
            }
            _ => None,
        };
        #[cfg(target_arch = "wasm32")]
        let known: Option<(usize, Option<usize>, (String, String))> = None;
        let (behind, ahead) = match doc.len_bytes() > self.limit {
            true => (window::BEHIND, window::AHEAD),
            false => (window::NEAR, window::NEAR),
        };
        let line_at = |at: usize| {
            let row = rope.offset_to_point(at).row;
            rope.point_to_offset(nex_core::text::Point::new(row, 0))
        };
        let clip = |at: usize| rope.clip_offset(at.min(rope.len()), nex_core::text::Bias::Left);
        let mut from = line_at(clip(range.start.saturating_sub(behind)));
        if range.start - from > window::LONGEST {
            // a very long line before the screen
            from = range.start;
        }
        let before = slice(from..range.start);
        let start = from + window::start_in(&before, lang.lang_type);
        // whole lines, unless they are very long
        let end = clip(range.end + ahead);
        let end = line_at(end).max(range.end);
        let (start, end) = match &known {
            Some((s, e, _)) => (*s, e.unwrap_or(end)),
            None => (start, end),
        };
        let guessed = known.is_none();
        let head = slice(0..clip(256));
        let mut around = known.map(|(.., around)| around);
        let mut make = |start: usize, parser: &Parser, registry: &mut Registry| {
            let (lead, tail) = match around.take() {
                Some((lead, tail)) => (lead.into(), tail),
                None => {
                    let lead = window::lead(lang.lang_type, &slice(start..end), &head);
                    (lead.into(), String::new())
                }
            };
            let window = Window {
                start,
                end,
                lead,
                tail,
            };
            let mut parser = parser.again(registry);
            parser.set_text(whole(&window));
            if let Parser::Tree { doc, .. } = &mut parser {
                doc.edits_behind();
            }
            Part {
                window,
                parser,
                at: Some(doc.text_state()),
                #[cfg(not(target_arch = "wasm32"))]
                painted: Default::default(),
                #[cfg(not(target_arch = "wasm32"))]
                captured: Default::default(),
            }
        };
        let mut part = make(start, &tab.parser, &mut self.registry);
        let errors = part.parser.errors().filter(|e| *e > 0 && guessed);
        if let Some(errors) = errors {
            let other = window::other_start(&slice(start..range.start), lang.lang_type)
                .map(|at| make(start + at, &tab.parser, &mut self.registry));
            if let Some(other) = other {
                if other.parser.errors().is_some_and(|e| e < errors) {
                    part = other;
                }
            }
        }
        tab.parts.insert(0, part);
        tab.parts.truncate(MAX_PARTS);
        true
    }

    /// The colours of `range` (bytes) of `text`, a part of a document that
    /// is not in memory ([`crate::huge_view`]), as byte ranges of `text`.
    /// `lead` is what is parsed before it. The part before it is parsed on
    /// from when little changed.
    #[allow(clippy::too_many_arguments)]
    pub fn fragment(
        &mut self,
        tab_id: u64,
        lang: &Language,
        doc: &Document,
        extension_theme: Option<&nex_ext::ThemeDef>,
        lead: &'static str,
        text: &str,
        range: Range<usize>,
    ) -> Option<Vec<(Range<usize>, Paint)>> {
        if !self.enabled || !self.prepare_tab(tab_id, lang, doc) {
            return None;
        }
        self.resolve(extension_theme);
        let sql = self.sql_backslash && lang.lang_type == nex_core::LangType::SQL;
        let tab = self.tabs.get_mut(&tab_id)?;
        if tab.parts.is_empty() {
            let parser = tab.parser.again(&mut self.registry);
            tab.parts.push(Part {
                window: Window {
                    start: 0,
                    end: 0,
                    lead: lead.into(),
                    tail: String::new(),
                },
                parser,
                at: None,
                #[cfg(not(target_arch = "wasm32"))]
                painted: Default::default(),
                #[cfg(not(target_arch = "wasm32"))]
                captured: Default::default(),
            });
        }
        let part = &mut tab.parts[0];
        part.window = Window {
            start: 0,
            end: text.len(),
            lead: lead.into(),
            tail: String::new(),
        };
        let all = format!("{lead}{text}");
        part.parser
            .set_text(if sql { sql_escapes(all) } else { all });
        let palette = &self.palette;
        let keep = |k: u32| match palette.get(k as usize) {
            Some(Some(p)) => p.is_some(),
            _ => true,
        };
        let spans = tab.spans(&mut self.registry, true, range, &keep, true);
        self.resolve(extension_theme);
        let paint =
            |s: nex_syntax::Span| Some((s.start..s.end, (*self.palette.get(s.key as usize)?)??));
        Some(spans.into_iter().filter_map(paint).collect())
    }

    /// Gives the parser of tab `tab_id` the document's text, when it
    /// changed since. A long text is parsed in the background the first
    /// time ([`Parser::beginning`]).
    fn bring_up_to_date(&mut self, tab_id: u64, lang: &Language, doc: &Document) {
        let sql = self.sql_backslash && lang.lang_type == nex_core::LangType::SQL;
        let Some(tab) = self.tabs.get_mut(&tab_id) else {
            return;
        };
        if !tab.parser.beginning() {
            tab.parts.clear();
        }
        if tab.at.as_ref().is_some_and(|at| doc.is_state(at)) {
            return;
        }
        // an edit of the text the parser has, when it is one
        let change = tab.at.as_ref().and_then(|at| doc.change_since(at));
        let many = (tab.at.as_ref().zip(change.as_ref()))
            .filter(|_| matches!(tab.parser, Parser::Tree { .. }))
            .and_then(|(at, c)| scattered(doc, at, c));
        // several far apart: what is between them is not parsed again
        let edited = many.as_ref().filter(|_| !sql);
        let edited = edited.is_some_and(|e| tab.parser.edit_many(e, doc.buffer().text()));
        let one = change.filter(|_| !sql && !edited);
        let edited = edited
            || one.is_some_and(|c| {
                let new: String = doc.buffer().text_for_range(c.start..c.new_end).collect();
                tab.parser.edit(&c, &new)
            });
        if !edited {
            let text = doc.buffer().text();
            // the escapes keep every byte where it is
            let text = if sql { sql_escapes(text) } else { text };
            tab.parser.begin(text);
        }
        match (change, many) {
            (Some(c), Some(edits)) => {
                let near = Default::default();
                tab.move_items(c.start, |at| offset_now(&edits, at, &near));
            }
            (Some(c), None) => tab.move_items(c.start, |at| c.offset_now(at)),
            (None, _) => nex_syntax::drop_behind((tab.outline.take(), tab.runnables.take())),
        }
        tab.at = Some(doc.text_state());
    }

    /// The incorrect syntax in a tab's document, and in how many seconds
    /// to ask again: while someone types, the mistakes there are only move
    /// along with the text. `served` tells that a language server looks at
    /// the document.
    pub fn errors(
        &mut self,
        tab_id: u64,
        lang: &Language,
        doc: &Document,
        served: bool,
        now: f64,
    ) -> (Arc<Vec<crate::lsp_ui::Squiggle>>, Option<f64>) {
        let none = || (Arc::default(), None);
        // of a large document only parts are parsed
        if !self.enabled
            || doc.len_bytes() > self.limit
            || doc.is_outside()
            || lexer_for(lang, doc).is_some()
        {
            return none();
        }
        let Loading::Ready(Some(config)) = self.config_for(lang, doc) else {
            return none();
        };
        if !crate::syntax_errors::checked(lang, &config.name, doc_file(doc), served) {
            return none();
        }
        self.tree_tab(tab_id, config);
        #[cfg(not(target_arch = "wasm32"))]
        if self.in_parts(tab_id, lang, doc) {
            return match self.tabs.get_mut(&tab_id) {
                Some(Tab {
                    parser: Parser::Tree { doc: syntax, .. },
                    sections: Some(sections),
                    errors,
                    ..
                }) => errors.update_in_parts(sections, syntax, doc, now),
                _ => none(),
            };
        }
        self.bring_up_to_date(tab_id, lang, doc);
        match self.tabs.get_mut(&tab_id) {
            Some(Tab {
                parser: Parser::Tree { doc: syntax, .. },
                errors,
                ..
            }) => errors.update(syntax, doc, now),
            _ => none(),
        }
    }

    /// The items of the [`outline`](Self::outline) around byte `at`, the
    /// outermost first, without a list of all of them.
    pub fn symbols_around(
        &mut self,
        tab_id: u64,
        lang: &Language,
        doc: &Document,
        ask: Ask,
        at: usize,
    ) -> Option<Vec<OutlineItem>> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(config) = self.outlined(lang, doc) {
            self.tree_tab(tab_id, config);
            if self.in_parts(tab_id, lang, doc) {
                if let Some(sections) = self.sections(tab_id, doc, ask) {
                    let scan = sections.scan();
                    return Some(scan.map(|s| s.outline.containing(at)).unwrap_or_default());
                }
            }
        }
        let items = self.outline(tab_id, lang, doc, ask)?;
        let around = nex_syntax::symbols_containing(&items, at);
        Some(around.into_iter().cloned().collect())
    }

    /// The grammar of a document whose [`outline`](Self::outline) can be
    /// told.
    fn outlined(&mut self, lang: &Language, doc: &Document) -> Option<Arc<HighlightConfig>> {
        // of a file that stays on the disk there is no text here
        if doc.len_bytes() > self.limit || doc.is_outside() || lexer_for(lang, doc).is_some() {
            return None;
        }
        let Loading::Ready(Some(config)) = self.config_for(lang, doc) else {
            return None;
        };
        config.outline()?;
        Some(config)
    }

    /// The outline of a tab's document from its syntax tree (zedex's
    /// `outline.scm` queries): `None` when its language has no grammar
    /// with an outline query, or the grammar is still loading. Ranges are
    /// bytes of the document's text.
    pub fn outline(
        &mut self,
        tab_id: u64,
        lang: &Language,
        doc: &Document,
        ask: Ask,
    ) -> Option<Arc<Vec<OutlineItem>>> {
        let config = self.outlined(lang, doc)?;
        self.tree_tab(tab_id, config);
        #[cfg(not(target_arch = "wasm32"))]
        if self.in_parts(tab_id, lang, doc) {
            if let Some(sections) = self.sections(tab_id, doc, ask) {
                return Some(sections.outline(ask));
            }
        }
        self.bring_up_to_date(tab_id, lang, doc);
        let tab = self.tabs.get_mut(&tab_id)?;
        let revision = doc.revision();
        let can_wait = tab.items_can_wait(doc, ask);
        if let Some((r, items)) = &tab.outline {
            if *r == revision || can_wait {
                return Some(items.clone());
            }
        }
        let Parser::Tree { doc: syntax, .. } = &mut tab.parser else {
            return None;
        };
        if can_wait && first_ones_wait(syntax, doc) {
            return Some(Arc::default());
        }
        syntax.finish();
        let items = Arc::new(syntax.outline());
        tab.outline = Some((revision, items.clone()));
        Some(items)
    }

    /// The runnables of a tab's document from its syntax tree (zedex's
    /// `runnables.scm` queries): tests, `main` functions, scripts; and
    /// whether they are those of the text as it is.
    pub fn runnables(
        &mut self,
        tab_id: u64,
        lang: &Language,
        doc: &Document,
        ask: Ask,
    ) -> Option<(Arc<Vec<nex_syntax::Runnable>>, bool)> {
        // of a file that stays on the disk there is no text here
        if doc.len_bytes() > self.limit || doc.is_outside() || lexer_for(lang, doc).is_some() {
            return None;
        }
        let Loading::Ready(Some(config)) = self.config_for(lang, doc) else {
            return None;
        };
        config.runnables()?;
        self.tree_tab(tab_id, config);
        #[cfg(not(target_arch = "wasm32"))]
        if self.in_parts(tab_id, lang, doc) {
            if let Some(sections) = self.sections(tab_id, doc, ask) {
                let items = sections.scan().map(|s| s.runnables.clone());
                return Some((items.unwrap_or_default(), sections.current()));
            }
        }
        self.bring_up_to_date(tab_id, lang, doc);
        let tab = self.tabs.get_mut(&tab_id)?;
        let revision = doc.revision();
        let can_wait = tab.items_can_wait(doc, ask);
        if let Some((r, items)) = &tab.runnables {
            if *r == revision || can_wait {
                return Some((items.clone(), *r == revision));
            }
        }
        let Parser::Tree { doc: syntax, .. } = &mut tab.parser else {
            return None;
        };
        if can_wait && first_ones_wait(syntax, doc) {
            return Some((Arc::default(), false));
        }
        syntax.finish();
        let items = Arc::new(syntax.runnables());
        tab.runnables = Some((revision, items.clone()));
        Some((items, true))
    }
}

/// Whether `doc` is so long that drawing goes on without its outline and
/// runnables until the first ones are there.
fn first_ones_wait(syntax: &DocSyntax, doc: &Document) -> bool {
    syntax.has_background() && doc.len_bytes() >= nex_syntax::LONG
}

/// The Lexilla lexer port for a Notepad++ language that has no
/// tree-sitter grammar (Perl, Tcl, NSIS...).
fn lexer_for(lang: &Language, doc: &Document) -> Option<&'static Lexer> {
    if lang.name.starts_with("ext:") || grammars::for_npp_language(lang, doc_file(doc)).is_some() {
        return None;
    }
    lexers::LEXERS.iter().find(|l| l.name == lang.name)
}

fn doc_file(doc: &Document) -> Option<&str> {
    doc.path
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|f| f.to_str())
}

/// The Notepad++ theme picked earlier.
pub fn load_choice() -> Option<String> {
    stored_choice(&crate::profiles::active())
}

/// The editor's colours with the background and the text of the picked
/// Notepad++ theme or the changed extension theme `def`, before there is an
/// [`App`]. The program reads the whole theme soon after: here the window
/// waits, so only the one style is looked at.
#[cfg(not(target_arch = "wasm32"))]
pub fn stored_colors(
    npp_theme: Option<&str>,
    def: Option<&nex_ext::ThemeDef>,
    theme: &Theme,
) -> EditorColors {
    let xml = match def {
        Some(def) if crate::zed_theme::customized(&def.name) => Some(crate::zed_theme::xml(def)),
        Some(_) => None,
        None => npp_theme.and_then(|name| {
            let all = themes();
            all.iter().find(|t| t.name == name)?.xml().ok()
        }),
    };
    let sheet = xml.as_deref().and_then(default_style);
    let style = sheet.as_ref().and_then(|s| s.global("Default Style"));
    let rgb = |c: Option<[u8; 3]>| c.map(|[r, g, b]| Color32::from_rgb(r, g, b));
    EditorColors {
        bg: rgb(style.and_then(|s| s.bg)).unwrap_or(theme.editor.bg),
        fg: rgb(style.and_then(|s| s.fg)).unwrap_or(theme.editor.fg),
        ..theme.editor
    }
}

/// The style "Default Style" of a theme, without reading the rest of it.
#[cfg(not(target_arch = "wasm32"))]
fn default_style(xml: &str) -> Option<StyleSheet> {
    let name = xml.find("name=\"Default Style\"")?;
    let begin = xml[..name].rfind('<')?;
    let end = name + xml[name..].find('>')?;
    let style = xml[begin..end].trim_end_matches('/');
    // (a file without any language is refused)
    StyleSheet::parse(&format!("<a><LexerType name=\"-\"/>{style}/></a>")).ok()
}

/// The file of the picked Notepad++ theme.
pub const CHOICE_FILE: &str = "stylerTheme.txt";

/// The Notepad++ theme picked in a profile.
pub fn stored_choice(profile: &crate::profiles::Profile) -> Option<String> {
    let file = profile.resolve(CHOICE_FILE);
    // the default profile's stays on this device, wherever the settings are
    #[cfg(not(target_arch = "wasm32"))]
    let name = if file == CHOICE_FILE {
        std::fs::read_to_string(crate::lsp::config_dir()?.join(CHOICE_FILE)).ok()?
    } else {
        crate::app::read_raw(&file)?
    };
    #[cfg(target_arch = "wasm32")]
    let name = crate::app::read_raw(&file)?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Remembers the Notepad++ theme picked.
pub fn save_choice(name: Option<&str>) {
    let file = crate::profiles::resolve(CHOICE_FILE);
    #[cfg(not(target_arch = "wasm32"))]
    if file == CHOICE_FILE {
        if let Some(dir) = crate::lsp::config_dir() {
            let _ = std::fs::create_dir_all(&dir);
            let _ = nex_core::safe_write::write(dir.join(CHOICE_FILE), name.unwrap_or(""));
        }
        return;
    }
    let _ = crate::app::write_raw(&file, name.unwrap_or(""));
}

/// Command palette entries: turning highlighting off and on, and the
/// Notepad++ themes.
pub fn palette_entries() -> Vec<(String, i32)> {
    let mut out = vec![("Syntax Highlighting: Toggle".to_string(), CMD_TOGGLE)];
    for (i, t) in themes_seen().iter().enumerate() {
        out.push((
            format!("Style Configurator: Select Theme \"{}\"", t.name),
            CMD_THEME + i as i32,
        ));
    }
    out
}

/// Runs a command of [`palette_entries`]; false for other commands.
pub fn run_command(app: &mut crate::app::App, ctx: &egui::Context, id: i32) -> bool {
    if id == CMD_TOGGLE {
        app.syntax.enabled = !app.syntax.enabled;
        let state = if app.syntax.enabled { "on" } else { "off" };
        app.notify(ctx, format!("Syntax highlighting is {state}"));
        return true;
    }
    let Some(i) = id.checked_sub(CMD_THEME).filter(|i| (0..1000).contains(i)) else {
        return false;
    };
    let all = themes();
    let Some(theme) = all.get(i as usize) else {
        return false;
    };
    if let Err(e) = theme.load() {
        app.notify(ctx, format!("{}: {e}", theme.name));
        return true;
    }
    // a Zed theme: the extension theme, window and all
    if let Some(zed) = theme.zed() {
        if let Err(e) = app.extensions.store.set_theme(Some(zed)) {
            app.notify(ctx, format!("The theme was not saved: {e}"));
        }
        app.syntax.palette_for = None;
        return true;
    }
    // "Default (stylers.xml)": the theme that goes with the window's mode
    let name = (i != 0).then(|| theme.name.clone());
    save_choice(name.as_deref());
    app.syntax.npp_theme = name;
    app.syntax.palette_for = None;
    // a Notepad++ theme takes the place of the extension theme
    if app.extensions.store.theme().is_some() {
        if let Err(e) = app.extensions.store.set_theme(None) {
            app.notify(ctx, format!("The theme was not saved: {e}"));
        }
    }
    true
}

/// The SQL text the grammar parses when a backslash escapes: the same
/// length, so that every offset stays.
fn sql_escapes(text: String) -> String {
    if !text.contains('\\') {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some(q @ ('\'' | '"')) => {
                out.push(q);
                out.push(q);
            }
            Some('\\') => out.push_str("__"),
            Some(other) => {
                out.push(c);
                out.push(other);
            }
            None => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &Shown = &|_| 0..usize::MAX;

    #[test]
    fn a_very_long_line_is_coloured_in_part() {
        let long = "x".repeat(LONG_LINE + 1);
        let doc = Document::from_bytes(format!("é\none\n{long}\ntwo\nthree\n").as_bytes());
        let shown = |_: usize| 100..200;
        // the é is two bytes; the long line starts at byte 7
        let after = 7 + long.len() + 1;
        assert_eq!(
            stretches(&doc, 0, 5, &shown),
            [0..7, 107..207, after..after + 10]
        );
        let past_the_end = |_: usize| long.len() - 5..usize::MAX;
        let end = 7 + long.len();
        let only = stretches(&doc, 2, 3, &past_the_end);
        assert_eq!((only.len(), only[0].clone()), (1, end - 5..end));
        // ordinary lines go together
        let all = stretches(&doc, 3, 5, &shown);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0], after..after + 10);
    }

    #[test]
    fn char_index_counts_chars() {
        assert_eq!(CharIndex::new("abc").at(2), 2);
        let mut i = CharIndex::new("héllo");
        assert_eq!(i.at(3), 2);
        assert_eq!(i.at(99), 5);
        assert_eq!(i.at(1), 1, "back again");
        assert_eq!(i.at(2), 2, "inside the é");
    }

    /// Share of the lines of `text` that have the same colours when only a
    /// part around them is parsed, ten lines at a time.
    fn alike(file: &str, text: &str) -> f64 {
        let mut doc = Document::from_bytes(text.as_bytes());
        doc.path = Some(file.into());
        let lang = nex_core::lang::detect(std::path::Path::new(file));
        let mut whole = Syntax::new();
        whole.sync_theme(None, &Theme::new(crate::theme::Mode::Light));
        whole.wait(lang, &doc);
        let mut parts = Syntax::new();
        parts.limit = 0;
        parts.sync_theme(None, &Theme::new(crate::theme::Mode::Light));
        parts.wait(lang, &doc);
        let n = doc.len_lines();
        let (mut same, mut all) = (0, 0);
        // twice: what is injected is drawn from the second frame on
        whole.lines(1, lang, &doc, None, 0, n, ALL);
        let expected = whole.lines(1, lang, &doc, None, 0, n, ALL);
        assert!(expected.iter().any(|l| !l.is_empty()), "{file}: colours");
        for first in (0..n - 10).step_by(n / 40) {
            parts.lines(1, lang, &doc, None, first, first + 10, ALL);
            let got = parts.lines(1, lang, &doc, None, first, first + 10, ALL);
            for (a, b) in got.iter().zip(&expected[first..]) {
                all += 1;
                same += (a == b) as usize;
            }
        }
        same as f64 / all as f64
    }

    #[test]
    fn a_part_has_the_colours_of_the_whole() {
        let repeat = |part: &str| -> String {
            (0..400_000 / part.len())
                .map(|i| part.replace("{n}", &i.to_string()))
                .collect()
        };
        let json = repeat("    {\n      \"id\": {n},\n      \"on\": true,\n      \"name\": \"a b\",\n      \"tags\": [\n        \"x\",\n        null\n      ]\n    },\n");
        let py = repeat("def f_{n}(a, b=1):\n    \"\"\"What it does.\n\n    it's \"quoted\" and for if while\n    \"\"\"\n    # a comment\n    return a + b * {n}\n\n\nclass C_{n}:\n    x = 'text'\n\n");
        let cases = [
            ("a.json", format!("{{\n  \"rows\": [\n{json}    {{}}\n  ]\n}}\n")),
            ("a.py", py),
            ("a.rs", repeat("/// Item {n}\npub fn item_{n}(v: &[u32]) -> Option<String> {\n    // a note\n    let s = \"text\";\n    Some(format!(\"{s}: {}\", v.len() + {n}))\n}\n\n")),
            ("a.xml", format!("<rows>\n{}</rows>\n", repeat("  <row id=\"{n}\">\n    <!-- note -->\n    <name>a &amp; b</name>\n  </row>\n"))),
            ("a.sql", repeat("-- table {n}\nCREATE TABLE t{n} (id INT PRIMARY KEY, name TEXT);\nINSERT INTO t{n} VALUES ({n}, 'a b'), (2, 'c');\n")),
            ("a.c", repeat("/* item {n}\n * more of it\n */\nstatic int f{n}(const char *s) {\n    if (*s == 'a') {\n        return {n};\n    }\n    return 0;\n}\n\n")),
            ("a.js", repeat("export function f{n}(a) {\n  const t = `x ${a}\n  if for let`;\n  return t + \"s\"; // note\n}\n\n")),
            ("a.php", format!("<?php\n{}", repeat("/** doc */\nfunction f{n}($a) {\n    echo \"x $a\";\n    return {n};\n}\n\n"))),
            ("a.html", format!("<html>\n<body>\n{}</body>\n</html>\n", repeat("<div class=\"a\">\n  <p>text {n}</p>\n  <script>\n    let a = {n};\n  </script>\n</div>\n"))),
            ("a.css", repeat(".c{n} {\n  color: #ff0000;\n  margin: 0 {n}px;\n}\n")),
            ("a.pl", repeat("# note {n}\nsub f{n} {\n    my ($a) = @_;\n    print \"x $a\";\n}\n\n")),
            ("a.yaml", format!("rows:\n{}", repeat("  - id: {n}\n    name: \"a b\"\n    on: true\n"))),
            ("a.md", repeat("## Part {n}\n\nSome *text* with `code`.\n\n- one\n- two\n\n```rust\nlet a = 1;\n```\n\n")),
        ];
        for (file, text) in cases {
            let share = alike(file, &text);
            println!("{file}: {share:.3}");
            assert!(share > 0.97, "{file}: {share}");
        }
    }

    #[test]
    fn a_part_follows_the_edits() {
        let text = "fn a() {\n    let s = \"text\";\n}\n".repeat(20_000);
        let mut doc = Document::from_bytes(text.as_bytes());
        doc.path = Some("a.rs".into());
        let lang = nex_core::lang::detect(std::path::Path::new("a.rs"));
        let mut s = Syntax::new();
        s.limit = 0;
        s.sync_theme(None, &Theme::new(crate::theme::Mode::Light));
        s.wait(lang, &doc);
        // the colours once a parse that takes long is done
        let parsed = |s: &mut Syntax, doc: &Document, r: Range<usize>| {
            s.lines(1, lang, doc, None, r.start, r.end, ALL);
            for part in &mut s.tabs.get_mut(&1).expect("a tab").parts {
                if let Parser::Tree { doc, .. } = &mut part.parser {
                    doc.finish();
                }
            }
            s.lines(1, lang, doc, None, r.start, r.end, ALL)
        };
        let first = 30_000;
        let before = parsed(&mut s, &doc, first..first + 6);
        assert_eq!(before.len(), 6);
        // far above, on screen, and far below
        doc.replace_range(0, 0, "// one\n// two\n");
        assert_eq!(parsed(&mut s, &doc, first + 2..first + 8), before);
        assert_eq!(s.tabs[&1].parts.len(), 1, "the same part, moved");
        let at = doc.line_start(first + 2);
        doc.replace_range(at, at, "// new\n");
        let after = parsed(&mut s, &doc, first + 2..first + 9);
        assert_eq!(after[1..], before[..]);
        assert_eq!(after[0].len(), 1);
        let end = doc.len_chars();
        doc.replace_range(end - 9, end, "");
        assert_eq!(parsed(&mut s, &doc, first + 3..first + 9), before);
        assert_eq!(s.tabs[&1].parts.len(), 1);
        // all of it goes
        doc.replace_range(0, doc.len_chars(), "fn b() {}\n");
        assert_eq!(parsed(&mut s, &doc, 0..1).len(), 1);
        // and lines without end are left alone
        doc.insert(&"x ".repeat(window::LONGEST));
        assert!(parsed(&mut s, &doc, 0..9).is_empty());
    }

    #[test]
    fn places_move_along_with_many_edits() {
        let edits = [(2..4, 2..3), (6..6, 5..8), (10..12, 12..12)];
        let near = std::cell::Cell::new(0);
        let now: Vec<usize> = (0..15).map(|at| offset_now(&edits, at, &near)).collect();
        assert_eq!(now, [0, 1, 2, 3, 3, 4, 5, 9, 10, 11, 12, 12, 12, 13, 14]);
        // in any order
        for at in [14, 0, 7, 12, 3, 13] {
            assert_eq!(offset_now(&edits, at, &near), now[at]);
        }
    }

    /// Changes all over a long document neither take its colours away nor
    /// have a part of it parsed while the window waits.
    #[test]
    fn scattered_edits_keep_the_colours() {
        for (limit, lines) in [(MAX_BYTES, 60_000), (0, 60_000)] {
            let text = "fn a() {\n    let s = \"text\";\n}\n".repeat(lines / 3);
            let mut doc = Document::from_bytes(text.as_bytes());
            doc.path = Some("a.rs".into());
            let lang = nex_core::lang::detect(std::path::Path::new("a.rs"));
            let mut s = Syntax::new();
            s.limit = limit;
            s.sync_theme(None, &Theme::new(crate::theme::Mode::Light));
            s.wait(lang, &doc);
            let shown = 30_000..30_006;
            let colours = |s: &mut Syntax, doc: &Document, all: bool| {
                let look =
                    |s: &mut Syntax| s.lines_soon(1, lang, doc, None, shown.start, shown.end, ALL);
                let mut lines = look(s);
                let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
                while all && (s.poll() || s.tabs[&1].parser.is_pending()) {
                    assert!(std::time::Instant::now() < end);
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                if all {
                    // those of the new tree come from the background
                    for _ in 0..50 {
                        lines = look(s);
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                }
                lines
            };
            let before = colours(&mut s, &doc, true);
            assert!(before.iter().any(|l| !l.is_empty()));
            let parts = s.tabs[&1].parts.len();
            let edits: Vec<_> = (0..lines)
                .step_by(30)
                .map(|l| doc.char_to_offset(doc.line_start(l)))
                .map(|at| (at..at, "  ".to_string()))
                .collect();
            doc.replace_many(&edits);
            // the first line is two further in
            let mut expected = before.clone();
            for run in &mut expected[0] {
                (run.start, run.end) = (run.start + 2, run.end + 2);
            }
            assert!(colours(&mut s, &doc, false) == expected);
            let caret = doc.line_start(shown.start);
            doc.set_caret(caret, false);
            doc.type_text(" ");
            doc.delete_back();
            assert!(colours(&mut s, &doc, false) == expected);
            assert_eq!(s.tabs[&1].parts.len(), parts, "no other part");
            assert!(colours(&mut s, &doc, true) == expected);
        }
    }

    /// The first look at a long file does not wait for all of it.
    #[test]
    fn a_long_document_is_shown_before_it_is_parsed() {
        let text = "fn a() {\n    let s = \"text\";\n}\n".repeat(60_000);
        let mut doc = Document::from_bytes(text.as_bytes());
        doc.path = Some("a.rs".into());
        let lang = nex_core::lang::detect(std::path::Path::new("a.rs"));
        let mut s = Syntax::new();
        s.large = usize::MAX;
        s.sync_theme(None, &Theme::new(crate::theme::Mode::Light));
        s.wait(lang, &doc);
        // the first look also makes the palette
        for _ in 0..2 {
            s.lines_soon(2, lang, &doc, None, 0, 6, ALL);
        }
        let early = s.lines_soon(1, lang, &doc, None, 90_000, 90_006, ALL);
        assert!(s.tabs.get_mut(&1).unwrap().parser.beginning());
        let (items, whole) = s.runnables(1, lang, &doc, Ask::Soon).unwrap();
        assert!(items.is_empty() && !whole);
        assert!(s
            .outline(1, lang, &doc, Ask::Soon)
            .is_some_and(|o| o.is_empty()));
        // who needs it now gets all of it
        let outline = s.outline(1, lang, &doc, Ask::Now).unwrap();
        assert_eq!(outline.len(), 60_000);
        let late = s.lines_soon(1, lang, &doc, None, 90_000, 90_006, ALL);
        assert_eq!(early, late);
        assert!(early.iter().any(|l| !l.is_empty()));
        assert!(s.tabs[&1].parts.is_empty());
    }

    /// A large document has no tree of all of it, and what is shown is the
    /// same.
    #[test]
    fn a_large_document_is_known_without_its_tree() {
        let part = "/// Item {n}\n#[test]\nfn a{n}() {\n    let s = \"te\nfn x() { /* t\";\n}\n";
        let text: String = (0..30_000)
            .map(|n| part.replace("{n}", &n.to_string()))
            .collect();
        let mut doc = Document::from_bytes(text.as_bytes());
        doc.path = Some("a.rs".into());
        let lang = nex_core::lang::detect(std::path::Path::new("a.rs"));
        let new = |large: usize| {
            let mut s = Syntax::new();
            s.large = large;
            s.sync_theme(None, &Theme::new(crate::theme::Mode::Light));
            s
        };
        let (mut s, mut whole) = (new(syntax_sections::LARGE), new(usize::MAX));
        s.wait(lang, &doc);
        whole.wait(lang, &doc);
        // before anything is known of it
        let early = s.outline(1, lang, &doc, Ask::Soon).unwrap();
        assert!(early.is_empty());
        assert!(s.lines(1, lang, &doc, None, 90_000, 90_006, ALL).len() == 6);
        let mut same = |doc: &Document| {
            let outline = whole.outline(1, lang, doc, Ask::Now);
            assert!(s.outline(1, lang, doc, Ask::Now) == outline);
            let runnables = whole.runnables(1, lang, doc, Ask::Now);
            assert!(s.runnables(1, lang, doc, Ask::Now) == runnables);
            for first in [0, 3, 90_001, 100_003, doc.len_lines() - 9] {
                // the first look also makes the palette, and on a busy
                // computer the colours come a little later
                let mut look = || {
                    let part = s.lines(1, lang, doc, None, first, first + 9, ALL);
                    (part, whole.lines(1, lang, doc, None, first, first + 9, ALL))
                };
                look();
                let mut tries = 0;
                while tries < 500 * crate::uitest::SLOWER && look().0 != look().1 {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    tries += 1;
                }
                let (part, all) = look();
                assert_eq!(part, all, "{first}");
            }
            // the memory: that of a tree is 40 times the text
            let len = doc.len_bytes();
            assert!(whole.weight(1, len) > 15 * len);
            assert!(s.weight(1, len) < 15 * len, "{}", s.weight(1, len) / len);
            outline.unwrap().len()
        };
        assert_eq!(same(&doc), 30_000);
        let at = doc.line_start(90_000);
        doc.replace_range(at, at, "fn more() {}\n");
        assert_eq!(same(&doc), 30_001);
        doc.replace_range(at + 40, at + 4_000, "");
        same(&doc);
        // a bracket left open at one end and an edit at the other: it still
        // has no tree of all of it
        doc.replace_range(0, 0, "fn open() { x((\n");
        let end = doc.len_chars();
        doc.replace_range(end, end, "fn end() {}\n");
        let outline = s.outline(1, lang, &doc, Ask::Now).unwrap();
        assert!(outline.len() > 25_000);
        assert_eq!(outline.last().unwrap().text, "fn end");
        let tab = &s.tabs[&1];
        assert!(tab.at.is_none() && !tab.sections.as_ref().unwrap().refused());
        // small again: it has a tree
        doc.replace_range(100, doc.len_chars(), "");
        s.lines(1, lang, &doc, None, 0, 2, ALL);
        assert!(s.tabs[&1].sections.is_none() && s.tabs[&1].at.is_some());
    }
    /// So does one that is a single long thing, such as a class or an array.
    #[test]
    fn a_long_thing_is_known_without_its_tree() {
        let some = |count: usize, part: &str| -> String {
            (0..count)
                .map(|n| part.replace("{n}", &n.to_string()))
                .collect()
        };
        let row = "  {\n    \"id\": {n},\n    \"name\": \"a {n}\",\n    \"at\": [1, null]\n  },\n";
        let method = "  // part {n}\n  public function item_{n}($a) {\n    return ['id' => {n}, 'b' => \"x $a\"];\n  }\n\n";
        let cell = "<tr class=\"r{n}\">\n  <td>a &amp; {n}</td>\n</tr>\n";
        let value = "({n}, 'it\\'s {n}', '\\\\'),\n";
        let texts = [
            (
                "a.json",
                format!("{{\n\"rows\": [\n{}  {{}}\n]\n}}\n", some(18_000, row)),
                row,
            ),
            (
                "a.php",
                format!("<?php\nclass Big {{\n{}}}\n", some(14_000, method)),
                method,
            ),
            (
                "a.html",
                format!(
                    "<html>\n<body>\n<table>\n{}</table>\n</body>\n</html>\n",
                    some(25_000, cell)
                ),
                cell,
            ),
            (
                "a.sql",
                format!("INSERT INTO t VALUES\n{}(0, 'z');\n", some(60_000, value)),
                value,
            ),
        ];
        for (file, text, more) in texts {
            assert!(text.len() > syntax_sections::LARGE, "{file}");
            let mut doc = Document::from_bytes(text.as_bytes());
            doc.path = Some(file.into());
            let lang = nex_core::lang::detect(std::path::Path::new(file));
            let new = |large: usize| {
                let mut s = Syntax::new();
                s.large = large;
                s.set_sql_backslash_escape(true);
                s.sync_theme(None, &Theme::new(crate::theme::Mode::Light));
                s
            };
            let (mut s, mut whole) = (new(syntax_sections::LARGE), new(usize::MAX));
            s.wait(lang, &doc);
            whole.wait(lang, &doc);
            let mut same = |doc: &Document, what: &str| {
                let outline = whole.outline(1, lang, doc, Ask::Now);
                assert!(
                    s.outline(1, lang, doc, Ask::Now) == outline,
                    "{file}, {what}"
                );
                let lines = doc.len_lines();
                for first in [0, lines / 3 + 1, lines / 2 + 2, lines - 9] {
                    let mut look = || {
                        let part = s.lines(1, lang, doc, None, first, first + 9, ALL);
                        (part, whole.lines(1, lang, doc, None, first, first + 9, ALL))
                    };
                    look();
                    let mut tries = 0;
                    while tries < 500 * crate::uitest::SLOWER && look().0 != look().1 {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                        tries += 1;
                    }
                    let (part, all) = look();
                    assert_eq!(part, all, "{file}, {what}, line {first}");
                }
                let len = doc.len_bytes();
                let tab = &s.tabs[&1];
                assert!(tab.at.is_none() && !tab.sections.as_ref().unwrap().refused());
                assert!(
                    s.weight(1, len) < 20 * len,
                    "{file}: {}",
                    s.weight(1, len) / len
                );
            };
            same(&doc, "as it is");
            // in the middle, where one of its parts begins
            let begins = more.split(['\n', '{']).next().unwrap();
            let begins = if begins.trim().is_empty() {
                "  {"
            } else {
                begins
            };
            let middle = (doc.len_lines() / 2..)
                .find(|l| doc.line_text(*l).starts_with(begins))
                .unwrap();
            let at = doc.line_start(middle);
            doc.replace_range(at, at, &more.replace("{n}", "77"));
            same(&doc, "one more");
            doc.replace_range(at, at + 1, "");
            same(&doc, "a character less");
            // something around all of it, one end first
            if file == "a.json" {
                doc.replace_range(0, 0, "[");
                let end = doc.len_chars();
                doc.replace_range(end, end, "]");
                same(&doc, "in a list");
            }
        }
    }
}
