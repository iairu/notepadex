//! The text editing widget (the role Scintilla plays in Notepad++).

use crate::doc_font::FlowRow;
use crate::faded_text::Fading;
use crate::proportional::{self, Advances, Fit, Row};
use crate::scroll_menu::ResponseExt as _;
use crate::wrap::Layout;
use egui::{
    pos2, vec2, Align2, Color32, Event, EventFilter, FontId, Key, Modifiers, Rect, ScrollArea,
    Sense, Stroke, Ui, ViewportCommand,
};
use nex_core::{Document, Selection};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

// Default colours of the Notepad++ "Default (stylers.xml)" theme.
const BOOKMARK: Color32 = Color32::from_rgb(0x40, 0x60, 0xE0);

/// Per-document view state.
/// View > Typewriter Mode: what was drawn last.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Typewriter {
    /// The room above the first line, the height of a row and how many
    /// there are.
    above: f32,
    row_h: f32,
    rows: usize,
    /// The caret's row was in the middle (not scrolled away from).
    held: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ViewState {
    /// The snippets of the document, and the one being filled in
    /// (crate::snippets).
    pub snippets: crate::snippets::InView,
    /// Where the caret's line is on screen, when it is visible (set every
    /// frame): Inline Assist opens under it.
    pub caret_rect: Option<egui::Rect>,
    /// The revision and caret the blinking began anew for, and when: a
    /// caret that types or moves is always seen.
    pub blink: (Option<(u64, usize)>, f64),
    /// The text area on screen (set every frame; None before the first).
    pub text_rect: Option<egui::Rect>,
    /// Column the caret wants to be in while moving vertically.
    pub desired_col: Option<usize>,
    /// The same in points, in a font that is not monospaced: with the
    /// `desired_col` it goes with.
    pub desired_x: Option<(usize, f32)>,
    /// The widths of the characters, in such a font (set every frame).
    pub advances: Option<&'static Advances>,
    /// Scroll the caret into view on the next frame.
    pub reveal_caret: bool,
    /// Widest line seen so far, in columns (tracks the scroll width the
    /// way Scintilla does).
    pub max_cols: usize,
    /// The same in points, in a font that is not monospaced.
    pub max_x: f32,
    /// The line that is as wide as that.
    pub widest: usize,
    /// The brace matching the one at the caret: the document, its revision
    /// and the place of the brace, and where the other one is.
    pub brace_match: Option<((u64, u64, usize), Option<usize>)>,
    pub focus: bool,
    /// On a phone or tablet: a finger on the text scrolls it, a tap places
    /// the caret and a long press selects a word.
    pub touch: bool,
    /// Overtype mode (Insert key): typed characters replace the next one.
    pub overtype: bool,
    /// Edit > Read-Only (and View > Monitoring): the text cannot be
    /// changed in the editor.
    pub read_only: bool,
    /// View > Monitoring (tail -f): reload the file when it changes.
    pub monitoring: bool,
    /// The file's modification time and size when last read.
    pub monitor_stamp: Option<(std::time::SystemTime, u64)>,
    /// First line shown and the line after the last one (set every frame).
    pub visible_lines: (usize, usize),
    /// Scroll so that this line is at the top (the Document Map asks).
    pub scroll_to_line: Option<usize>,
    /// Columns per row while View > Word wrap is on (set every frame).
    pub wrap_cols: Option<usize>,
    /// The room of a row then, in a font that is not monospaced.
    pub fit: Option<Fit>,
    /// Columns that fit in the text area (set every frame; Split Lines
    /// breaks there).
    pub text_cols: usize,
    /// Search > Bookmark > Paste to (Replace) Bookmarked Lines: the next
    /// paste replaces each bookmarked line.
    pub paste_to_bookmarks: bool,
    /// The rows of the last frame and what they were made from: document
    /// revision, row width and tab width.
    pub layout: Option<(LayoutKey, std::sync::Arc<Layout>)>,
    /// The fold levels of the document: its revision, language and levels.
    pub folds: Option<(u64, &'static str, std::sync::Arc<crate::fold::Levels>)>,
    /// The text `folds` fit, and the one `layout` is of.
    pub folds_at: Option<nex_core::TextState>,
    /// The fold levels being made in the background, for a large document.
    pub fold_job: Option<crate::fold::Job>,
    /// Wakes the window when they are. Without it they are made at once.
    pub fold_wake: Option<egui::Context>,
    pub layout_at: Option<nex_core::TextState>,
    /// A long document being wrapped in the background (crate::wrap), and
    /// whether that has to wait: the mouse button is down, and the text and
    /// the scroll bar stay as they are under the pointer.
    pub wrap_job: Option<crate::wrap::Job>,
    pub wrap_waits: bool,
    /// The first row on screen as far as the last frame told, and how many
    /// rows were added above it since then: the text stays where it is.
    pub top_row: f32,
    pub rows_added: isize,
    /// The document is long and being typed in: what comes from all of it
    /// moves along with the text until it rests (crate::pace).
    pub busy: bool,
    /// Language server diagnostics, hover and completion (crate::lsp).
    pub lsp: crate::lsp_ui::LspView,
    /// The column (rectangular) selection, while there is one. The
    /// document holds one selection per line of it.
    pub rect: Option<RectSel>,
    /// What the mouse drag that is going on does.
    pub drag: Option<DragMode>,
    /// The last press of the mouse button on the text.
    pub press: Option<Press>,
    /// Edit > Begin/End Select (in Column Mode): where the first use of
    /// the command left the caret, and whether it was the column one.
    pub begin_select: Option<(usize, bool)>,
    /// Edit > Text Direction RTL.
    pub rtl: bool,
    /// The text an input method is composing (Japanese, Chinese, Korean
    /// input), shown at the caret until it is committed.
    pub preedit: String,
    /// The part of [`Self::preedit`] the input method works on (the
    /// clause being converted), in chars; its end is where the input
    /// method's caret stands. None: no caret in the composition.
    pub preedit_range: Option<std::ops::Range<usize>>,
    /// Brackets and quotes Auto-Insert closed, to step over (Preferences
    /// > Auto-Completion).
    pub pairs: crate::typing::InsertedPairs,
    /// Highlights set before each frame: Smart Highlighting and matching
    /// tags (style and char range, see [`mark_colour`]).
    pub extra_marks: Vec<(u8, usize, usize)>,
    /// The inline Find bar over the top right corner of the text (set before
    /// each frame by crate::inline_find): how far it reaches in from the
    /// right, and down.
    pub find_cover: egui::Vec2,
    /// The room above the first line the text was last drawn with for it.
    pub find_room: f32,
    /// Plugins > DSpellCheck: the misspelt words on screen (set before
    /// each frame by crate::spell) and the one right-clicked.
    pub spell: crate::spell::SpellView,
    /// The same of its grammar and style checker (crate::grammar).
    pub grammar: crate::grammar::GrammarView,
    /// Characters that are not what they look like (crate::deceptive).
    pub deceptive: crate::deceptive::DeceptiveView,
    /// Preferences > Editing 1 > Line Wrap (set every frame).
    pub wrap_indent: crate::editing_prefs::WrapIndent,
    /// Preferences > Editing 1 > Enable virtual space: the caret stands
    /// this many columns past the end of its line, at this position.
    pub virtual_space: Option<(usize, usize)>,
    /// Where dragged selected text would be dropped.
    pub drop_at: Option<usize>,
    /// The headings and functions of the document, for the screen reader's
    /// text of the web app (crate::a11y_web, set before each frame).
    pub headings: Option<std::sync::Arc<crate::a11y_text::Headings>>,
    /// What Notepad++ plugins drew on the view (crate::npp, set before
    /// each frame): indicator looks and line markers.
    pub plugin: Option<std::sync::Arc<PluginDecor>>,
    /// The completion list and the call tip a Notepad++ plugin opened.
    pub popups: crate::npp::popup::Popups,
    /// The room the rows under lines have (set every frame): pictures in
    /// annotations take rows by it.
    pub note_room: NoteRoom,
    /// The click-to-expand row under this line was clicked (crate::repl
    /// shows the rest of the output, or cuts it again).
    pub note_clicked: Option<usize>,
    /// Where the pictures with a [`AnnotationPicture::slot`] are on screen,
    /// and what is seen of the text area (set every frame): crate::repl
    /// draws tables and widgets there.
    pub note_spots: Vec<NoteSpot>,
    /// The cells of a notebook, drawn as fields (crate::repl::fields, set
    /// before each frame), and where their boxes on screen are.
    pub cells: Option<std::sync::Arc<crate::repl::fields::Drawn>>,
    pub cell_spots: Vec<crate::repl::fields::FieldSpot>,
    /// Where the editor was drawn last frame, in points (crate::npp sizes
    /// the plugins' Scintilla windows to it).
    pub screen_rect: Option<egui::Rect>,
    /// Where the text was drawn in it (crate::npp tells plugins).
    pub text_area: Option<TextArea>,
    /// The lines changed since the last commit (crate::git, set when the
    /// document is in a git repository).
    pub git: Option<std::sync::Arc<crate::git::Marks>>,
    /// Preferences > Editing 1 > Show saved or committed text in partial opacity: which
    /// text that is (crate::faded_text).
    pub faded: Option<crate::faded_text::Rule>,
    /// The lines with something to run (a test, `main`): a ▶ in the
    /// margin (crate::tasks, from the syntax tree's runnables).
    pub runnables: Option<std::sync::Arc<std::collections::BTreeSet<usize>>>,
    /// The tests of the document and what is known of them: a mark in
    /// place of the ▶ (crate::test_explorer).
    pub tests: Option<std::sync::Arc<crate::test_explorer::TestMarks>>,
    /// The lines the tests ran, after a run with coverage
    /// (crate::test_explorer).
    pub coverage: Option<std::sync::Arc<crate::test_explorer::CoverageMarks>>,
    /// The ▶ of this line was clicked (crate::tasks runs it).
    pub runnable_clicked: Option<usize>,
    /// A click in the bookmark margin sets a breakpoint rather than a
    /// bookmark (crate::debugger, while the Debugger is open); Alt+click
    /// always does.
    pub breakpoint_margin: bool,
    /// The line whose breakpoint was clicked, and whether Shift was held
    /// (crate::debugger toggles it, or edits it with Shift).
    pub breakpoint_clicked: Option<(usize, bool)>,
    /// Inline blame (crate::git): the line, the text after its end and
    /// the tooltip of that text.
    pub git_blame: Option<(usize, String, String)>,
    /// The merge conflicts of the document (crate::git): their lines are
    /// coloured, and actions follow each `<<<<<<<` line.
    pub conflicts: Option<std::sync::Arc<Vec<crate::git::conflicts::Conflict>>>,
    /// The lines the agent changed (from 0, sorted), in green until the
    /// user decides on them (crate::agent).
    pub agent_lines: std::sync::Arc<Vec<usize>>,
    /// The action of a conflict that was clicked (crate::git applies it).
    pub conflict_clicked: Option<(usize, crate::git::conflicts::Resolve)>,
    /// Rainbow brackets: the bracket depth each line starts at.
    pub rainbow: crate::brackets::Rainbow,
    /// The document is a note: its `[[links]]` are underlined and followed
    /// on a double-click (crate::wiki, set before each frame).
    pub wiki_links: bool,
    /// A `[[link]]` was double-clicked here (crate::wiki follows it).
    pub wiki_clicked: Option<usize>,
    /// View > Live Markdown Editing: the document's blocks and the lines
    /// drawn rendered (crate::live_markdown, set before each frame).
    pub live_md: Option<crate::live_markdown::LiveView>,
    /// A picture pasted with Ctrl+V (a screenshot): crate::ocr pastes its
    /// text.
    pub pasted_picture: Option<std::sync::Arc<egui::ColorImage>>,
    /// An AI completion offered at the caret (crate::ai_complete), shown
    /// in grey: Tab takes it, Ctrl+Right takes its next word, Esc drops it.
    pub ghost: Option<Ghost>,
    /// Some of it was just taken with a key.
    pub ghost_taken: bool,
    /// The edit predicted to come next, maybe elsewhere in the document
    /// (crate::ai_complete): Tab goes there, Tab again makes it, Esc drops
    /// it.
    pub next_edit: Option<NextEdit>,
    /// A predicted edit was made, or a completion dropped with Esc: now is
    /// the time to ask for the next edit.
    pub ask_next_edit: bool,
    /// Vim mode's Normal and Visual modes: a block caret on the
    /// character (crate::vim, set every frame).
    pub vim_block: bool,
    /// Where the others are in a shared document (crate::collab).
    pub peers: Vec<Peer>,
    /// A shared document this participant may only watch.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub watching: bool,
    /// Lines others put in (or took out) above the first one shown: the
    /// next frame scrolls by them, so that the text stays in its place.
    pub shift_lines: isize,
    /// How far the text was scrolled in the last frame, in points.
    pub scroll_top: f32,
    /// Where the text glides to, while smooth scrolling is on: the offset of
    /// a whole row.
    pub glide: Option<f32>,
    /// The size of the editor in the last frame, and that of the text in it
    /// without the scroll bars.
    pub page: (egui::Vec2, egui::Vec2),
    /// The same at once, without an animation: a view that follows another
    /// one counts from where it is.
    pub follow_line: Option<usize>,
    /// How far the text is scrolled sideways, in columns, and where to
    /// scroll it to next.
    pub scroll_left: f32,
    pub scroll_to_left: Option<f32>,
    /// `scroll_left` when View > Synchronize Horizontal Scrolling was
    /// turned on or the document came into view: the views keep this
    /// distance.
    pub sync_left: f32,
    /// Typewriter Mode, as drawn last.
    pub typewriter: Typewriter,
    /// A side of View > Compare: its gaps and colours, and how far it is
    /// scrolled (crate::compare, set before each frame).
    pub compare: Option<crate::compare::SideView>,
    /// A change that is offered (crate::agent::inline), shown in the text,
    /// and where the room it keeps under a line was drawn.
    pub proposal: Option<std::sync::Arc<crate::proposal::Proposal>>,
    pub proposal_room: Option<f32>,
    /// The minimap and the marks along the scroll bar (crate::minimap).
    pub map: crate::minimap::MapState,
    /// The Pixel Cats, while they are shown here.
    pub cats: Option<Box<crate::pixel_cats::State>>,
    /// Power Mode's effects, while it is on here.
    pub power: Option<Box<crate::power_mode::State>>,
}

/// Where the text is in the editor, in points from the top left corner of
/// [`ViewState::screen_rect`]: how a position becomes a place, and back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextArea {
    /// The first column of the first row, scrolled as it is.
    pub origin: egui::Pos2,
    /// The size of a column and of a row.
    pub cell: egui::Vec2,
    /// The widths of the margins, as Notepad++ numbers them: line numbers,
    /// bookmarks, folding, and the others.
    pub margins: [f32; 4],
    /// Edit > Text Direction RTL: x is mirrored, both sides add up to this.
    pub mirror: Option<f32>,
    pub tab: usize,
    /// The widths of the characters, in a font that is not monospaced. (A
    /// column is as wide as a digit there, about.)
    pub advances: Option<&'static Advances>,
}

impl TextArea {
    fn flip(&self, x: f32) -> f32 {
        self.mirror.map_or(x, |m| m - x)
    }

    /// The top left corner of the caret at `pos`.
    pub fn place(&self, lay: &Layout, doc: &Document, pos: usize) -> egui::Pos2 {
        let (row, col) = screen_locate(lay, doc, pos, self.tab, self.mirror.is_some(), false);
        let mut at = self.origin + vec2(col as f32, row as f32) * self.cell;
        if let Some(a) = self.advances {
            at.x = self.origin.x + proportional::x_of(a, lay, doc, (row, col), self.tab);
        }
        pos2(self.flip(at.x), at.y)
    }

    /// The position at a place: the nearest one, or that of the character
    /// there (`cell`). And whether there is text at that place.
    pub fn position(
        &self,
        lay: &Layout,
        doc: &Document,
        at: egui::Pos2,
        cell: bool,
    ) -> (usize, bool) {
        let row = (at.y - self.origin.y) / self.cell.y;
        let last = lay.rows().saturating_sub(1);
        let x = self.flip(at.x) - self.origin.x;
        let col = match self.advances {
            Some(a) if x > 0.0 => {
                let row = (row.max(0.0) as usize).min(last);
                proportional::col_of(a, lay, doc, row, x, self.tab)
            }
            _ => x / self.cell.x,
        };
        let nearest = if cell { col } else { col + 0.5 };
        let (r, c) = (row.max(0.0) as usize, nearest.max(0.0) as usize);
        let pos = screen_pos_at(lay, doc, r.min(last), c, self.tab, self.mirror.is_some());
        let end = screen_locate(lay, doc, pos, self.tab, self.mirror.is_some(), false).1;
        let inside = row >= 0.0 && r <= last && col >= 0.0 && col <= end as f32 + 1.0;
        (pos, inside)
    }
}

/// Somebody else in a shared document (crate::collab).
#[derive(Debug, Clone, PartialEq)]
pub struct Peer {
    pub name: String,
    pub colour: Color32,
    /// Their selections in characters, anchor and caret, the main one
    /// first.
    pub sels: Vec<(usize, usize)>,
    /// The caret moved a moment ago: the name stands at it.
    pub named: bool,
}

/// Text offered at the caret, not yet in the document.
#[derive(Debug, Clone, PartialEq)]
pub struct Ghost {
    /// Where it goes, in characters.
    pub at: usize,
    /// The document revision it was made for: any other edit drops it.
    pub revision: u64,
    pub text: String,
    /// How many characters after the caret go when all of it is taken:
    /// closing brackets that `text` has in its middle.
    pub over: usize,
}

impl Ghost {
    /// Still offered: the document and the caret are where they were.
    pub fn live(&self, doc: &Document, view: &ViewState) -> bool {
        self.revision == doc.revision()
            && doc.sel.is_empty()
            && doc.sel.caret == self.at
            && !doc.has_multiple()
            && view.rect.is_none()
            && view.preedit.is_empty()
            && view.lsp.completion.is_none()
            && view.popups.list.is_none()
            && !self.text.is_empty()
    }

    /// How many characters Ctrl+Right takes: the spaces before the next
    /// word and the word, or one other character.
    pub fn next_word_len(&self) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        let mut n = 0;
        while n < chars.len() && (chars[n] == ' ' || chars[n] == '\t') {
            n += 1;
        }
        if n < chars.len() && chars[n] == '\n' {
            return n + 1;
        }
        let word = |c: char| c.is_alphanumeric() || c == '_';
        if n < chars.len() && word(chars[n]) {
            while n < chars.len() && word(chars[n]) {
                n += 1;
            }
        } else if n < chars.len() {
            n += 1;
        }
        n.max(1).min(chars.len())
    }
}

/// Puts the first `n` characters of the ghost text into the document as
/// one undo step; the rest stays offered. With the last of it go the
/// characters it takes the place of.
pub fn take_ghost(doc: &mut Document, view: &mut ViewState, n: usize) {
    let Some(g) = view.ghost.take() else {
        return;
    };
    let part: String = g.text.chars().take(n).collect();
    let rest: String = g.text.chars().skip(n).collect();
    let part = part.replace('\n', doc.eol.as_str());
    doc.begin_undo_group();
    if rest.is_empty() && g.over > 0 {
        let end = (g.at + g.over).min(doc.line_end(doc.line_of(g.at)));
        doc.replace_range(g.at, end, "");
        doc.set_caret(g.at, false);
    }
    doc.insert(&part);
    doc.end_undo_group();
    view.ghost_taken = true;
    view.desired_col = None;
    view.reveal_caret = true;
    if !rest.is_empty() {
        view.ghost = Some(Ghost {
            at: doc.sel.caret,
            revision: doc.revision(),
            text: rest,
            over: g.over,
        });
    }
}

/// A change of a stretch of the text, in characters; `text` has "\n" line
/// breaks.
#[derive(Debug, Clone, PartialEq)]
pub struct TextEdit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// A predicted edit, not yet in the document.
#[derive(Debug, Clone, PartialEq)]
pub struct NextEdit {
    pub edit: TextEdit,
    /// Those to offer after it, further on in the document.
    pub more: Vec<TextEdit>,
    /// The document revision and the caret it was made for: any other edit
    /// or move drops it.
    pub revision: u64,
    pub caret: usize,
}

impl NextEdit {
    pub fn live(&self, doc: &Document, view: &ViewState) -> bool {
        self.revision == doc.revision()
            && doc.sel.is_empty()
            && doc.sel.caret == self.caret
            && !doc.has_multiple()
            && !view.read_only
            && view.rect.is_none()
            && view.preedit.is_empty()
            && view.lsp.completion.is_none()
            && view.popups.list.is_none()
    }

    /// The caret is on one of the lines it changes: Tab makes it.
    pub fn at_caret(&self, doc: &Document) -> bool {
        let line = doc.line_of(self.caret);
        (doc.line_of(self.edit.start)..=doc.line_of(self.edit.end)).contains(&line)
    }
}

/// Tab on a predicted edit: goes to it, or makes it as one undo step when
/// the caret is there, and offers the one after it.
pub fn take_next_edit(doc: &mut Document, view: &mut ViewState) {
    let Some(mut n) = view.next_edit.take() else {
        return;
    };
    view.desired_col = None;
    view.reveal_caret = true;
    if !n.at_caret(doc) {
        doc.set_caret(n.edit.start, false);
        n.caret = doc.sel.caret;
        view.next_edit = Some(n);
        return;
    }
    let (start, end) = (n.edit.start, n.edit.end);
    let text = n.edit.text.replace('\n', doc.eol.as_str());
    let before = doc.len_chars();
    doc.begin_undo_group();
    doc.replace_range(start, end, &text);
    doc.end_undo_group();
    let after = doc.len_chars();
    if n.more.is_empty() {
        view.ask_next_edit = true;
        return;
    }
    for e in &mut n.more {
        if e.start >= end {
            e.start = e.start + after - before;
            e.end = e.end + after - before;
        }
    }
    n.edit = n.more.remove(0);
    n.revision = doc.revision();
    n.caret = doc.sel.caret;
    view.next_edit = Some(n);
}

/// Mark styles from this one up are a plugin's indicators (style
/// `PLUGIN_STYLE + n` is Scintilla indicator `n`).
pub const PLUGIN_STYLE: u8 = 64;

/// Scintilla's indicators and markers as plugins define them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginDecor {
    /// Indicator looks, by mark style.
    pub indicators: std::collections::HashMap<u8, IndicatorLook>,
    /// Markers, by line.
    pub lines: std::collections::BTreeMap<usize, LineLook>,
    /// Marker pictures, by [`crate::npp::sci::MarkerImage::key`].
    pub images: std::collections::HashMap<u64, std::sync::Arc<crate::npp::sci::MarkerImage>>,
    /// Annotations under lines (`SCI_ANNOTATIONSETTEXT`), by line.
    pub annotations: std::collections::BTreeMap<usize, AnnotationLook>,
    /// Annotations after the end of lines (`SCI_EOLANNOTATIONSETTEXT`).
    pub eol_annotations: std::collections::BTreeMap<usize, AnnotationLook>,
    /// The decorated ranges of NotepadEX plugins (crate::nexplugins), by
    /// where they start.
    pub ranges: Vec<RangeLook>,
}

impl PluginDecor {
    pub fn is_empty(&self) -> bool {
        self.indicators.is_empty()
            && self.lines.is_empty()
            && self.annotations.is_empty()
            && self.eol_annotations.is_empty()
            && self.ranges.is_empty()
    }

    /// The rows each annotated line has under it.
    pub fn annotation_rows(&self, room: NoteRoom) -> std::collections::BTreeMap<usize, usize> {
        self.annotations
            .iter()
            .map(|(&l, a)| (l, a.height(room)))
            .collect()
    }
}

/// A range of text a NotepadEX plugin decorated.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeLook {
    /// In chars.
    pub start: usize,
    pub end: usize,
    pub look: IndicatorLook,
    /// Shown while the pointer is on it.
    pub hover: Option<std::sync::Arc<str>>,
}

/// A piece of an annotation in one style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationRun {
    pub text: String,
    pub fore: Color32,
    /// The style's background, when the plugin gave it one.
    pub back: Option<Color32>,
}

/// An annotation as drawn: its rows, and how it shows
/// (`SCI_ANNOTATIONSETVISIBLE`: 1 standard, 2 boxed, 3 indented;
/// `SCI_EOLANNOTATIONSETVISIBLE`: 1 standard, 2 and up boxed).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AnnotationLook {
    /// Shared: the output of a cell can be long, and is handed over every
    /// frame.
    pub rows: std::sync::Arc<Vec<Vec<AnnotationRun>>>,
    pub visible: u32,
    /// Pictures between the rows, in the order they show.
    pub pictures: Vec<AnnotationPicture>,
    /// The row that is clicked to see more (or less) of the annotation.
    pub toggle: Option<usize>,
}

/// A picture in an annotation (a cell's plot), on rows of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct AnnotationPicture {
    /// The text row it is above (the number of rows: under them all).
    pub before: usize,
    /// Its own size, in points; it is scaled down to the room there is.
    pub size: egui::Vec2,
    /// None: not decoded yet, its place is kept.
    pub texture: Option<egui::TextureId>,
    /// Drawn on white: a see-through picture made for a light page.
    pub on_white: bool,
    /// Nothing to draw here: its owner puts something of this height, and
    /// as wide as the text area, in its place once the editor is drawn
    /// ([`NoteSpot`]).
    pub slot: Option<usize>,
}

/// The place of an [`AnnotationPicture::slot`] on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoteSpot {
    pub line: usize,
    pub slot: usize,
    pub rect: egui::Rect,
    pub clip: egui::Rect,
}

/// The height of a row and the width of the text area, in points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NoteRoom {
    pub row_h: f32,
    pub width: f32,
}

impl AnnotationPicture {
    /// The room above and below it.
    const GAP: f32 = 4.0;

    fn fitted(&self, room: NoteRoom) -> egui::Vec2 {
        if self.slot.is_some() {
            return vec2(room.width.max(32.0), self.size.y);
        }
        crate::live_images::fit(self.size, room.width)
    }

    fn rows(&self, room: NoteRoom) -> usize {
        ((self.fitted(room).y + 2.0 * Self::GAP) / room.row_h.max(1.0)).ceil() as usize
    }
}

impl AnnotationLook {
    /// The rows it takes, pictures included.
    pub fn height(&self, room: NoteRoom) -> usize {
        self.rows.len() + self.pictures.iter().map(|p| p.rows(room)).sum::<usize>()
    }

    /// Where text row `i` is, counted from the annotation's top.
    pub fn row_at(&self, i: usize, room: NoteRoom) -> usize {
        i + self
            .pictures
            .iter()
            .filter(|p| p.before <= i)
            .map(|p| p.rows(room))
            .sum::<usize>()
    }

    /// Where picture `n` starts, counted from the annotation's top.
    pub fn picture_at(&self, n: usize, room: NoteRoom) -> usize {
        self.pictures[n].before
            + self.pictures[..n]
                .iter()
                .map(|p| p.rows(room))
                .sum::<usize>()
    }
}

/// How an indicator is drawn (`SCI_INDICSETSTYLE`, `SCI_INDICSETFORE`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IndicatorLook {
    pub kind: IndicatorKind,
    pub colour: Color32,
}

/// The shapes of Scintilla's indicators, the ones drawn alike merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndicatorKind {
    Hidden,
    Underline,
    Squiggle,
    Dashes,
    Strike,
    Box,
    /// Filled, see through.
    Fill,
    /// The text in the colour (`INDIC_TEXTFORE`): drawn underlined here.
    TextFore,
}

impl IndicatorLook {
    /// The look of Scintilla indicator `style` (`INDIC_*`).
    pub fn of(style: u32, colour: Color32, alpha: u8) -> Self {
        let kind = match style {
            0 | 2 => IndicatorKind::Underline,
            1 | 11 | 13 => IndicatorKind::Squiggle,
            3 | 9 | 10 | 18 | 19 | 22 => IndicatorKind::Dashes,
            4 => IndicatorKind::Strike,
            5 => IndicatorKind::Hidden,
            6 | 12 => IndicatorKind::Box,
            17 => IndicatorKind::TextFore,
            _ => IndicatorKind::Fill,
        };
        let colour = if kind == IndicatorKind::Fill {
            Color32::from_rgba_unmultiplied(colour.r(), colour.g(), colour.b(), alpha.max(30))
        } else {
            colour
        };
        IndicatorLook { kind, colour }
    }
}

impl Default for IndicatorLook {
    /// Scintilla's indicators default to a red squiggle.
    fn default() -> Self {
        IndicatorLook {
            kind: IndicatorKind::Squiggle,
            colour: Color32::from_rgb(0xFF, 0x00, 0x00),
        }
    }
}

/// The markers on one line.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LineLook {
    /// `SC_MARK_BACKGROUND`: the line's background.
    pub background: Option<Color32>,
    /// `SC_MARK_UNDERLINE`: a line under the line.
    pub underline: Option<Color32>,
    /// The symbol in the margin, of the topmost marker that has one.
    pub symbol: Option<MarginSymbol>,
    /// The picture of that marker, when it is `SC_MARK_PIXMAP` or
    /// `SC_MARK_RGBAIMAGE`: a key of [`PluginDecor::images`].
    pub image: Option<u64>,
    /// View > Compare > Modern Look: a bar in the margin in place of the
    /// symbol, along all rows of the line (crate::compare::modernise).
    pub bar: Option<Color32>,
}

/// A marker's symbol in the bookmark margin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarginSymbol {
    /// `SC_MARK_*`.
    pub shape: u32,
    pub fore: Color32,
    pub back: Color32,
}

/// A column selection: two corners, as line and visual column. The
/// columns may lie beyond the end of a line (Scintilla's virtual space).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RectSel {
    pub anchor: (usize, usize),
    pub caret: (usize, usize),
}

impl RectSel {
    pub fn lines(&self) -> std::ops::RangeInclusive<usize> {
        self.anchor.0.min(self.caret.0)..=self.anchor.0.max(self.caret.0)
    }
    pub fn cols(&self) -> (usize, usize) {
        (
            self.anchor.1.min(self.caret.1),
            self.anchor.1.max(self.caret.1),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragMode {
    /// Plain drag: extends the selection.
    Stream,
    /// Alt+drag: a column selection.
    Column,
    /// Ctrl+drag (Multi-Editing): extends the selection it added.
    Add,
    /// A drag from a double click: extends the selection by words.
    Word,
    /// A drag from a triple click: extends the selection by lines.
    Line,
    /// A drag that starts in the selection moves it (Ctrl: copies it).
    Move,
}

/// A press of the mouse button on the text. The caret moves as the button
/// goes down, not when it comes back up a tenth of a second later.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Press {
    pub time: f64,
    pub at: egui::Pos2,
    /// 2 is a double click, 3 a triple one.
    pub count: u8,
    /// The button is still down.
    pub down: bool,
    /// Nothing happened yet: a drag from here means something else than a
    /// click does, so the release tells.
    pub waits: bool,
    /// The word or line it selected, which a drag extends.
    pub unit: (usize, usize),
    /// Where the text began on screen at the first click of the row.
    pub origin: egui::Pos2,
    /// Typewriter Mode: how far the text went to the middle since then. The
    /// next clicks of the row, and a drag from them, are about the text the
    /// first one was on, and not about what came under the pointer.
    pub moved: egui::Vec2,
}

impl Press {
    /// Which click of a row a press at `at` is, after the press `last`.
    fn count(last: Option<Press>, at: egui::Pos2, time: f64, delay: f64, dist: f32) -> u8 {
        match last {
            Some(l) if time - l.time < delay && l.at.distance(at) < dist => (l.count + 1).min(3),
            _ => 1,
        }
    }
}

/// What a layout was made from: document revision, fold revision, fold
/// levels revision, row width, tab width, wrap indent and how the
/// invisible characters show (their boxes take columns).
type LayoutKey = (
    u64,
    u64,
    u64,
    Option<usize>,
    usize,
    crate::editing_prefs::WrapIndent,
    u8,
    u64,
    Option<Fit>,
);

impl ViewState {
    /// `line` ends at `end`, in a font that is not monospaced.
    fn widen(&mut self, line: usize, end: f32) {
        if end > self.max_x {
            (self.max_x, self.widest) = (end, line);
        }
    }

    /// The visual rows of `doc`, made again only when it changed.
    pub fn layout(&mut self, doc: &Document, tab: usize) -> std::sync::Arc<Layout> {
        // (without folded lines the levels do not matter)
        let folded = !doc.folded_lines().is_empty();
        let levels = self.folds.as_ref().filter(|_| folded);
        let levels_rev = levels.map_or(u64::MAX, |f| f.0);
        let mut notes = self
            .plugin
            .as_ref()
            .map(|p| p.annotation_rows(self.note_room))
            .unwrap_or_default();
        // Live Markdown Editing: the rows of the pictures under their lines
        let rect = self.rect.map(|r| (*r.lines().start(), *r.lines().end()));
        let raw = self.live_md.as_mut().map(|l| {
            l.refresh(doc);
            l.raw(doc, rect)
        });
        if let Some(l) = &self.live_md {
            for (&line, &rows) in &l.image_rows {
                *notes.entry(line).or_default() += rows;
            }
        }
        // View > Compare: the gaps where only the other side has lines
        if let Some(c) = &self.compare {
            for (&line, &rows) in &c.decor.gaps {
                *notes.entry(line).or_default() += rows;
            }
        }
        // the lines a change that is offered would put there
        if let Some(p) = &self.proposal {
            for (line, rows) in p.rows(self.note_room.row_h) {
                *notes.entry(line).or_default() += rows;
            }
        }
        let notes_key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            notes.hash(&mut h);
            self.compare.as_ref().map(|c| &c.decor.hidden).hash(&mut h);
            raw.hash(&mut h);
            self.live_md.as_ref().map(|l| l.figures_laid).hash(&mut h);
            let face = self.live_md.as_ref().and_then(|l| l.face.as_ref());
            face.map(|f| f.key).hash(&mut h);
            h.finish()
        };
        let key = (
            doc.revision(),
            doc.fold_revision(),
            levels_rev,
            self.wrap_cols,
            tab,
            self.wrap_indent,
            Representations::current().bits(),
            notes_key,
            self.fit,
        );
        // Another thread wraps a long document, where there is one. (Live
        // Markdown Editing has only short ones.)
        let at_once = self.fold_wake.is_none() || raw.is_some() || cfg!(target_arch = "wasm32");
        let lay = match &self.layout {
            Some((k, lay)) if *k == key && lay.rows() >= doc.len_lines().min(1) => lay.clone(),
            old => {
                // the text alone changed: the other lines wrap as before
                let rows = |k: &LayoutKey| (k.3, k.4, k.5, k.6, k.8);
                let same = |k: &LayoutKey| rows(k) == rows(&key);
                let change = self
                    .layout_at
                    .as_ref()
                    .filter(|_| old.as_ref().is_some_and(|(k, _)| same(k)))
                    .and_then(|at| doc.change_since(at));
                // folds, annotations and the like changed, or another line
                // shows its source now (Live Markdown Editing)
                let still = self.layout_at.as_ref().is_some_and(|at| doc.is_state(at))
                    && old.as_ref().is_some_and(|(k, _)| same(k));
                let kept = match still || change.is_some() {
                    true => crate::wrap::Kept::Rows(change),
                    false => crate::wrap::Kept::Guess,
                };
                let old = self.layout.take().map(|(_, lay)| (lay, kept));
                let hidden = self.hidden_lines(doc);
                let live = self.live_md.as_mut().zip(raw).map(|(l, raw)| {
                    // what the last layout showed as it is, where it is now
                    let mut anew: Vec<(usize, usize)> = raw.clone();
                    let now = |l: usize| change.map_or(Some(l), |c| c.line_now(l));
                    for &(a, b) in &l.laid_raw {
                        let (x, y) = (now(a), now(b));
                        let (c0, c1) =
                            change.map_or((a, b), |c| (c.start_point.0, c.new_end_point.0));
                        anew.push((x.unwrap_or(c0), y.unwrap_or(c1)));
                    }
                    anew.extend(l.stale.take());
                    // (a heading takes a row more than its text)
                    for &line in l.blocks.tall() {
                        *notes.entry(line).or_default() += 1;
                    }
                    l.laid_raw = raw.clone();
                    (l.blocks.clone(), l.char_em, l.face.clone(), raw, anew)
                });
                let rows = live.as_ref().map(|(blocks, char_em, face, raw, anew)| {
                    let rows = crate::live_markdown::Rows {
                        blocks,
                        raw,
                        char_em: *char_em,
                        face: face.as_deref(),
                        fit: self.fit,
                    };
                    (rows, anew.as_slice())
                });
                let lay = std::sync::Arc::new(Layout::fitted(
                    old,
                    doc,
                    self.wrap_cols,
                    self.fit,
                    tab,
                    &hidden,
                    self.wrap_indent,
                    &notes,
                    rows.as_ref().map(|(r, anew)| (r, *anew)),
                    at_once,
                ));
                self.layout_at = Some(doc.text_state());
                self.layout = Some((key, lay.clone()));
                lay
            }
        };
        if !lay.is_guessed() {
            self.wrap_job = None;
            return lay;
        }
        self.wrap_the_rest(doc, tab, key, &notes, lay)
    }

    /// Follows the background to the rows of a long document, and wraps at
    /// once what is on screen until then.
    fn wrap_the_rest(
        &mut self,
        doc: &Document,
        tab: usize,
        key: LayoutKey,
        notes: &std::collections::BTreeMap<usize, usize>,
        mut lay: std::sync::Arc<Layout>,
    ) -> std::sync::Arc<Layout> {
        use crate::wrap::{How, Job, Kept};
        let (Some(width), Some(wake)) = (self.wrap_cols, self.fold_wake.clone()) else {
            return lay;
        };
        let indent = self.wrap_indent;
        let how = How {
            width,
            tab,
            indent,
            fit: self.fit,
        };
        // of another width or document: its thread ends by itself
        let follows = |at: &nex_core::TextState| doc.is_state(at) || doc.change_since(at).is_some();
        self.wrap_job
            .take_if(|j| (j.how, j.repr) != (how, key.6) || !follows(&j.at));
        if !self.wrap_waits {
            if let Some(made) = self.wrap_job.as_ref().and_then(|j| j.done()) {
                let at = self.wrap_job.take().expect("done").at;
                let new = std::sync::Arc::new(Layout::fitted(
                    Some((std::sync::Arc::new(made), Kept::Rows(doc.change_since(&at)))),
                    doc,
                    self.wrap_cols,
                    self.fit,
                    tab,
                    &self.hidden_lines(doc),
                    indent,
                    notes,
                    None,
                    false,
                ));
                self.keep_top(&lay, &new);
                lay = new;
            }
        }
        if lay.is_guessed() {
            if self.wrap_job.is_none() {
                self.wrap_job = Some(Job::start(doc, how, key.6, wake));
            }
            let mut at = vec![
                doc.line_of(doc.sel.caret.min(doc.len_chars())),
                lay.line_of_row(self.top_row as usize).0,
            ];
            at.extend(self.scroll_to_line);
            at.extend(self.follow_line);
            if let Some(new) = lay.look(doc, how, &at) {
                self.keep_top(&lay, &new);
                lay = new;
            }
        }
        self.layout = Some((key, lay.clone()));
        lay
    }

    /// The rows are those of `new` from now on: the first one on screen stays
    /// where it is.
    fn keep_top(&mut self, old: &Layout, new: &Layout) {
        let added = old.moved(new, self.top_row as usize);
        self.top_row += added as f32;
        self.rows_added += added;
    }

    /// Unfolds the folds and shows the hidden lines that hide `line`
    /// (Scintilla's EnsureVisible): the caret went there.
    pub fn ensure_visible(&mut self, doc: &mut Document, line: usize) {
        let folded = doc.folded_lines();
        if folded.is_empty() && doc.hidden_ranges().is_empty() {
            return;
        }
        if let Some((_, _, levels)) = &self.folds {
            for h in folded {
                if h < line && levels.last_child(h) >= line {
                    doc.set_folded(h, false);
                }
            }
        }
        if doc
            .hidden_ranges()
            .iter()
            .any(|(a, b)| (*a..=*b).contains(&line))
        {
            doc.show_hidden_near(line);
        }
    }

    /// The lines folds and View > Hide Lines leave out.
    pub fn hidden_lines(&self, doc: &Document) -> Vec<bool> {
        // a comparison lines up every line, or leaves out the same ones on
        // both sides
        if let Some(c) = &self.compare {
            return c.decor.hidden.clone();
        }
        let lines = doc.len_lines();
        let folded = doc.folded_lines();
        let mut hidden = match &self.folds {
            Some((_, _, levels)) if !folded.is_empty() => levels.hidden(&folded, lines),
            _ => Vec::new(),
        };
        for (a, b) in doc.hidden_ranges() {
            hidden.resize(lines, false);
            for h in hidden.iter_mut().take(b + 1).skip(a) {
                *h = true;
            }
        }
        // the lines around the hidden ones were deleted: one stays, or there
        // would be nothing to click on
        if !hidden.is_empty() && hidden.iter().all(|h| *h) {
            hidden[0] = false;
        }
        hidden
    }

    /// The fold levels of `doc` in `language`, made again when it changed.
    pub fn fold_levels(
        &mut self,
        doc: &Document,
        language: &'static nex_core::Language,
        udl: Option<&crate::udl::UserLang>,
    ) -> std::sync::Arc<crate::fold::Levels> {
        if self.busy && self.move_folds(doc) {
            return self.folds.as_ref().map(|f| f.2.clone()).unwrap_or_default();
        }
        // a language server's folding ranges, while they are current
        let server = self
            .lsp
            .folding
            .as_ref()
            .filter(|(rev, _)| *rev == doc.revision())
            .map(|(_, r)| r.clone());
        const SERVER: &str = "\u{0}language server";
        let key = if server.is_some() {
            SERVER
        } else {
            language.name
        };
        match &self.folds {
            Some((rev, name, levels)) if *rev == doc.revision() && *name == key => levels.clone(),
            _ if server.is_none() && self.fold_wake.is_some() && crate::fold::waits(doc) => {
                self.fold_later(doc, language, udl)
            }
            _ => {
                self.fold_job = None;
                let levels = std::sync::Arc::new(match server {
                    Some(mut r) => {
                        if language.name == "markdown" {
                            std::sync::Arc::make_mut(&mut r)
                                .retain(|&(line, _)| !crate::fold::heads_task(doc, line));
                        }
                        crate::fold::from_ranges(doc.len_lines(), &r)
                    }
                    None => crate::fold::levels(doc, language, udl),
                });
                self.folds = Some((doc.revision(), key, levels.clone()));
                self.folds_at = Some(doc.text_state());
                levels
            }
        }
    }

    /// The fold levels of a large document: those there are, moved along
    /// with the text, until new ones are made in the background.
    fn fold_later(
        &mut self,
        doc: &Document,
        language: &'static nex_core::Language,
        udl: Option<&crate::udl::UserLang>,
    ) -> std::sync::Arc<crate::fold::Levels> {
        if let Some(job) = self
            .fold_job
            .take_if(|j| j.of(doc, language.name).is_none())
        {
            // of another document or language: its thread ends by itself
            drop(job);
        }
        match self.fold_job.as_ref().and_then(|j| j.done()) {
            Some(levels) => {
                let at = self.fold_job.take().expect("done").at;
                let revision = at.revision();
                self.folds = Some((revision, language.name, std::sync::Arc::new(levels)));
                self.folds_at = Some(at);
            }
            None if self.fold_job.is_none() => {
                let wake = self.fold_wake.clone().expect("checked");
                self.fold_job = Some(crate::fold::Job::start(doc, language, udl, wake));
            }
            None => {}
        }
        if self.folds.as_ref().is_some_and(|f| f.1 != language.name) || !self.move_folds(doc) {
            self.folds = None;
            self.folds_at = None;
        }
        self.folds.as_ref().map(|f| f.2.clone()).unwrap_or_default()
    }

    /// Moves the fold levels along with the text. False when they are of
    /// another document.
    fn move_folds(&mut self, doc: &Document) -> bool {
        let (Some((_, _, levels)), Some(at)) = (&mut self.folds, &mut self.folds_at) else {
            return false;
        };
        if doc.is_state(at) {
            return true;
        }
        let Some(change) = doc.change_since(at) else {
            return false;
        };
        *at = doc.text_state();
        if change.old_end_point.0 != change.start_point.0
            || change.new_end_point.0 != change.start_point.0
        {
            let levels = std::sync::Arc::make_mut(levels);
            change.move_lines(&mut levels.level, |l| *l);
            change.move_lines(&mut levels.header, |_| false);
        }
        true
    }
}

#[derive(Debug, Clone, Copy)]
pub struct EditorSettings {
    pub font_size: f32,
    pub tab_width: usize,
    /// Preferences > Indentation: the document language's tab settings
    /// (`indent.size` is `tab_width`) and auto-indent.
    pub indent: crate::typing::Indent,
    pub auto_indent: crate::typing::AutoIndent,
    pub indent_kind: crate::typing::IndentKind,
    /// Preferences > Auto-Completion > Auto-Insert.
    pub pairs: crate::typing::AutoPairs,
    /// The pairs, strings and comments of the document's language.
    pub lang_pairs: crate::brackets::LangPairs,
    /// Preferences > Highlighting > Rainbow Brackets (off in a large file).
    pub rainbow: bool,
    /// Preferences > Delimiter: open and close characters of Ctrl+double
    /// click, and whether the selection may span lines.
    pub delimiters: (char, char, bool),
    /// View > Show Symbol: spaces and tabs / line endings.
    pub show_whitespace: bool,
    pub show_eol: bool,
    /// View > Show Symbol > Show Non-Printing Characters (NBSP, ZWSP...).
    pub show_npc: bool,
    /// View > Show Symbol > Show Control Characters & Unicode EOL.
    pub show_cc: bool,
    /// View > Show Symbol > Show Indent Guide.
    pub indent_guides: bool,
    /// View > Word wrap: long lines continue on the next row.
    pub word_wrap: bool,
    /// View > Word Wrap Column (and the file's `.editorconfig`
    /// `max_line_length`): where wrapped lines break, and a ruler there.
    pub wrap: crate::wrap_column::WrapColumn,
    /// View > Show Symbol > Show Wrap Symbol: a mark at the end of each
    /// row that continues on the next one.
    pub wrap_symbol: bool,
    /// Preferences > Editing 2 > Enable Multi-Editing (Ctrl+Mouse
    /// click/selection).
    pub multi_editing: bool,
    /// Preferences > Editing 2 > Enable Column Selection to
    /// Multi-Editing: after a column selection the carets move on their
    /// own lines instead of the column collapsing.
    pub column_to_multi: bool,
    /// Preferences > Editing 1, Editing 2 and Margins/Border/Edge.
    pub prefs: crate::editing_prefs::EditPrefs,
    pub colors: crate::theme::EditorColors,
    /// The Style Configurator's font: Default Style and Global override.
    pub font_style: crate::editor_font::Style,
    /// The font a Markdown document edited live has of its own
    /// (crate::doc_font).
    pub document_font: Option<u16>,
    /// A Markdown document: Tab and Shift+Tab move between the cells of
    /// its tables (crate::md_table).
    pub markdown_tables: bool,
    /// View > Sticky Scroll (crate::sticky).
    pub sticky_scroll: bool,
    /// Preferences > Background Image: the picture behind the text.
    pub backdrop: Option<crate::backdrop::Shown>,
    /// Plugins > Pixel Cats.
    pub cats: crate::pixel_cats::Options,
    /// Plugins > Power Mode Effects.
    pub power: crate::power_mode::Options,
    /// Preferences > Graphics > Show FPS counter on editor.
    pub fps_counter: bool,
    /// View > Minimap and Scroll Bar Marks (crate::minimap).
    pub minimap: bool,
    pub scroll_marks: bool,
    /// View > Typewriter Mode: the caret's line stays in the middle
    /// (crate::zen).
    pub typewriter: bool,
}

/// How the invisible characters show, as View > Show Symbol and
/// Preferences > Editing 2 have it: bits of [`Representations`]. Every
/// view lays out its text with the same settings, so they live here,
/// where [`char_cols`] can read them without threading them through
/// every caller.
static REPRESENTATIONS: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(Representations::default().bits());

/// How the control characters (C0, C1, DEL, Unicode line breaks) and the
/// non-printing characters show: in a box with their abbreviation or code
/// point (Scintilla's representations), which takes as many columns as
/// its text needs, or not at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Representations {
    /// View > Show Symbol > Show Control Characters & Unicode EOL.
    pub show_cc: bool,
    /// View > Show Symbol > Show Non-Printing Characters.
    pub show_npc: bool,
    /// Preferences > Editing 2 > Non-Printing Characters > Apply to C0,
    /// C1 & Unicode EOL.
    pub include_cc: bool,
    /// Preferences > Editing 2 > Non-Printing Characters > Codepoint.
    pub codepoint: bool,
}

impl Representations {
    pub const fn default() -> Self {
        Representations {
            show_cc: true,
            show_npc: false,
            include_cc: false,
            codepoint: false,
        }
    }

    pub const fn bits(self) -> u8 {
        self.show_cc as u8
            | (self.show_npc as u8) << 1
            | (self.include_cc as u8) << 2
            | (self.codepoint as u8) << 3
    }

    fn from_bits(b: u8) -> Self {
        Representations {
            show_cc: b & 1 != 0,
            show_npc: b & 2 != 0,
            include_cc: b & 4 != 0,
            codepoint: b & 8 != 0,
        }
    }

    /// The settings the views lay out their text with.
    pub fn current() -> Self {
        Self::from_bits(REPRESENTATIONS.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// Lays out the text of every view with `self` from now on.
    pub fn apply(self) {
        REPRESENTATIONS.store(self.bits(), std::sync::atomic::Ordering::Relaxed);
    }

    /// The text in the box `c` shows as, and whether it follows the
    /// non-printing characters' style (custom colour); `None` when `c`
    /// shows as itself or not at all.
    pub fn label(self, c: char) -> Option<(std::borrow::Cow<'static, str>, bool)> {
        let cc = if self.show_cc { control_name(c) } else { None };
        let npc = if self.show_npc && cc.is_none() {
            npc_name(c)
        } else {
            None
        };
        let styled = npc.is_some() || (cc.is_some() && self.include_cc);
        let name = cc.or(npc)?;
        Some(if styled && self.codepoint {
            (format!("U+{:04X}", c as u32).into(), styled)
        } else {
            (name.into(), styled)
        })
    }

    /// Columns the box of `c` takes: its text and one more for the
    /// padding around it, as Scintilla makes a representation's blob as
    /// wide as its text. `None` when `c` has no box.
    fn box_cols(self, c: char) -> Option<usize> {
        let cc = self.show_cc && control_name(c).is_some();
        let npc = !cc && self.show_npc && npc_name(c).is_some();
        if !cc && !npc {
            return None;
        }
        let len = if (npc || self.include_cc) && self.codepoint {
            2 + format!("{:04X}", c as u32).len()
        } else {
            control_name(c).or_else(|| npc_name(c))?.chars().count()
        };
        Some(len + 1)
    }
}

/// Columns `c` takes on screen when it is not a tab: two for the wide
/// and fullwidth characters of East Asian scripts (as Scintilla lays out
/// CJK text in a monospaced font), none for combining marks, one for the
/// rest. A control or non-printing character shown in a box takes the
/// columns of the box, so the text after it does not run into it; a
/// control character hidden by View > Show Symbol takes none, as Notepad++
/// shows it as a zero-width space.
pub fn char_cols(c: char) -> usize {
    if c.is_ascii() && !c.is_ascii_control() {
        return 1;
    }
    let repr = Representations::current();
    if let Some(n) = repr.box_cols(c) {
        return n;
    }
    if c.is_ascii() || c.is_control() {
        return if control_name(c).is_some() { 0 } else { 1 };
    }
    if crate::bidi::is_spacing_mark(c) {
        return 1;
    }
    match unicode_width::UnicodeWidthChar::width(c).unwrap_or(1) {
        // the letters of Tamil, Malayalam and the other scripts whose
        // glyphs are as wide as two columns of a monospaced font
        1 if crate::bidi::is_wide_script(c) => 2,
        n => n,
    }
}

/// The characters of a text with the columns they take: see [`columns`].
pub struct Columns<I: Iterator<Item = char>> {
    chars: std::iter::Peekable<I>,
    col: usize,
    tab: usize,
    clusters: nex_core::emoji::Clusters,
}

/// The characters of `text`, the first at column `col`, each with its
/// first column and the one after it: tabs go to the next tab stop, and
/// the characters of an emoji made of several (a skin tone, a flag, a
/// joined family) share the two columns of the first.
pub fn columns<I>(text: I, col: usize, tab: usize) -> Columns<I::IntoIter>
where
    I: IntoIterator<Item = char>,
{
    Columns {
        chars: text.into_iter().peekable(),
        col,
        tab: tab.max(1),
        clusters: Default::default(),
    }
}

impl<I: Iterator<Item = char>> Iterator for Columns<I> {
    type Item = (char, usize, usize);

    fn next(&mut self) -> Option<Self::Item> {
        let c = self.chars.next()?;
        let col = self.col;
        let joins = self.clusters.joins(c);
        let next = if c == '\t' {
            (col / self.tab + 1) * self.tab
        } else if !c.is_ascii() && Representations::current().box_cols(c).is_some() {
            // shown in a box of its own: the emoji falls apart
            self.clusters.reset();
            col + char_cols(c)
        } else if joins {
            col
        } else {
            let n = char_cols(c);
            let wide = n == 1
                && self
                    .chars
                    .peek()
                    .is_some_and(|&next| !next.is_ascii() && self.clusters.widened_by(next));
            col + n + usize::from(wide)
        };
        self.col = next;
        Some((c, col, next))
    }
}

/// The columns `text` takes when typed after `doc`'s text up to `caret`.
fn ghost_cols(doc: &Document, caret: usize, text: &str, tab: usize) -> usize {
    let line = doc.line_of(caret);
    let start = doc.line_start(line);
    if crate::long_line::is_long(doc, line) {
        let base = crate::long_line::col(doc, line, caret - start, tab);
        let end = columns(text.chars(), base, tab).last();
        return end.map_or(0, |(_, _, next)| next - base);
    }
    let mut before = doc.slice(start, caret);
    let base = col_of(&before, before.chars().count(), tab);
    before.push_str(text);
    col_of(&before, before.chars().count(), tab) - base
}

/// `text` as it shows from column `col` on: its tabs as spaces.
pub(crate) fn expand_tabs(col: usize, text: &str, tab: usize) -> String {
    let mut out = String::new();
    for (c, col, next) in columns(text.chars(), col, tab) {
        if c == '\t' {
            out.extend(std::iter::repeat_n(' ', next - col));
        } else {
            out.push(c);
        }
    }
    out
}

/// How many characters `line` begins with that surely take a column each:
/// printable ASCII, but for the last of them, which what follows may widen.
fn plain_start(line: &str) -> usize {
    let bytes = line.as_bytes();
    let plain = |b: &u8| (0x20..0x7f).contains(b);
    // whole blocks first: this is what makes a line of a megabyte cheap
    let (blocks, _) = bytes.as_chunks::<64>();
    let n = blocks
        .iter()
        .take_while(|b| b.iter().fold(true, |all, b| all & plain(b)));
    let n = n.count() * 64;
    let n = n + bytes[n..].iter().take_while(|b| plain(b)).count();
    if n == bytes.len() {
        n
    } else {
        n.saturating_sub(1)
    }
}

/// Visual column of char offset `offset` in `line`, expanding tabs and
/// counting wide characters as two columns.
pub fn col_of(line: &str, offset: usize, tab: usize) -> usize {
    let plain = plain_start(line);
    if offset <= plain {
        return offset;
    }
    columns(line[plain..].chars(), plain, tab)
        .take(offset - plain)
        .last()
        .map_or(plain, |(_, _, next)| next)
}

/// [`Layout::locate`] as drawn: the row of `pos` and the column the caret
/// there stands on, which a row holding Arabic or Hebrew moves
/// ([`crate::bidi::RowMap`]). With `cell` the column of the character at
/// `pos` instead (a brace's box).
fn screen_locate(
    lay: &Layout,
    doc: &Document,
    pos: usize,
    tab: usize,
    rtl: bool,
    cell: bool,
) -> (usize, usize) {
    let (row, col) = lay.locate(doc, pos, tab);
    let (line, seg) = lay.line_of_row(row);
    // a plugin can hide the line `pos` is in: its row shows another line
    if line != doc.line_of(pos) {
        return (row, col);
    }
    // (a very long line is shown in the order of its text)
    if crate::long_line::is_long(doc, line) {
        return (row, col);
    }
    let text = doc.line_text(line);
    if !rtl && text.is_ascii() {
        return (row, col);
    }
    let chars: Vec<char> = text.chars().collect();
    let (s0, s1) = lay.segment(line, seg, chars.len());
    match crate::bidi::RowMap::new(&chars, s0, s1, tab, rtl) {
        Some(m) => {
            let off = pos - doc.line_start(line);
            let vc = if cell { m.vcol(off) } else { m.caret_col(off) };
            (row, vc - m.c0() + lay.indent(line, seg))
        }
        None => (row, col),
    }
}

/// [`Layout::pos_at`] as drawn: the position whose caret stands nearest to
/// column `col` of `row`, in a row that holds Arabic or Hebrew too.
fn screen_pos_at(
    lay: &Layout,
    doc: &Document,
    row: usize,
    col: usize,
    tab: usize,
    rtl: bool,
) -> usize {
    let (line, seg) = lay.line_of_row(row);
    if crate::long_line::is_long(doc, line) {
        return lay.pos_at(doc, row, col, tab);
    }
    let text = doc.line_text(line);
    if !rtl && text.is_ascii() {
        return lay.pos_at(doc, row, col, tab);
    }
    let chars: Vec<char> = text.chars().collect();
    let (s0, s1) = lay.segment(line, seg, chars.len());
    let Some(m) = crate::bidi::RowMap::new(&chars, s0, s1, tab, rtl) else {
        return lay.pos_at(doc, row, col, tab);
    };
    let off = m.offset_at(col.saturating_sub(lay.indent(line, seg)) + m.c0());
    // a row that continues on the next one ends before its break
    let last = if seg + 1 < lay.row_count(line) {
        s1.saturating_sub(1).max(s0)
    } else {
        s1
    };
    doc.line_start(line) + off.clamp(s0, last)
}

/// Column of char offset `offset` in `line` as Notepad++ reports it (the
/// status bar's Col, `SCI_GETCOLUMN`): tabs expanded, every other
/// character one column, wide or not.
pub fn char_col_of(line: &str, offset: usize, tab: usize) -> usize {
    let mut col = 0;
    for c in line.chars().take(offset) {
        col = if c == '\t' {
            (col / tab + 1) * tab
        } else {
            col + 1
        };
    }
    col
}

/// Char offset in `line` nearest to visual column `col`.
pub fn offset_at_col(line: &str, col: usize, tab: usize) -> usize {
    let plain = plain_start(line);
    if col < plain {
        return col;
    }
    let rest = columns(line[plain..].chars(), plain, tab);
    let mut cells = rest.enumerate().map(|(i, c)| (plain + i, c));
    while let Some((i, (_, cur, next))) = cells.next() {
        if col < next {
            return if col - cur > (next - cur) / 2 {
                // after it, and after the marks and the rest of the emoji
                // that go with it
                i + 1 + cells.take_while(|(_, (_, a, b))| a == b).count()
            } else {
                i
            };
        }
    }
    line.chars().count()
}

/// Position on `line` at visual column `col`, or the line's end when the
/// line is shorter.
pub fn pos_at_col(doc: &Document, line: usize, col: usize, tab: usize) -> usize {
    doc.line_start(line) + crate::long_line::offset_at(doc, line, col, tab)
}

/// Line and visual column of `pos`.
pub fn line_col(doc: &Document, pos: usize, tab: usize) -> (usize, usize) {
    let line = doc.line_of(pos);
    let col = crate::long_line::col(doc, line, pos - doc.line_start(line), tab);
    (line, col)
}

/// Makes the selections of `doc` the lines of the column selection `r`,
/// the caret's line being the main one.
pub fn apply_rect(doc: &mut Document, r: &RectSel, tab: usize) {
    let lines: Vec<usize> = if r.anchor.0 <= r.caret.0 {
        r.lines().collect()
    } else {
        r.lines().rev().collect()
    };
    let mut main = None;
    let mut others = Vec::with_capacity(lines.len());
    for line in lines {
        let sel = Selection {
            anchor: pos_at_col(doc, line, r.anchor.1, tab),
            caret: pos_at_col(doc, line, r.caret.1, tab),
        };
        if line == r.caret.0 {
            main = Some(sel);
        } else {
            others.push(sel);
        }
    }
    if let Some(main) = main {
        doc.set_selections(main, others);
    }
}

/// Pads the lines of the column selection that end before its left edge
/// with spaces, so that typed or pasted text lines up on every line (the
/// virtual space of Scintilla made real). Call inside an undo group.
pub fn fill_rect(doc: &mut Document, r: &RectSel, tab: usize) {
    let left = r.cols().0;
    let short: Vec<(usize, usize)> = r
        .lines()
        .filter_map(|line| {
            let cols = crate::long_line::cols(doc, line, tab);
            (cols < left).then(|| (line, left - cols))
        })
        .collect();
    if short.is_empty() {
        return;
    }
    for (line, n) in short {
        let end = doc.line_end(line);
        doc.replace_range(end, end, &" ".repeat(n));
    }
    apply_rect(doc, r, tab);
}

/// After an edit made at every line of a column selection: the column
/// carries on as a thin one at the main caret, or ends when the edit
/// broke it up.
fn after_rect_edit(doc: &Document, view: &mut ViewState, tab: usize) {
    if let Some(r) = view.rect {
        let lines = r.lines().count();
        if doc.selections().len() == lines && !doc.any_selected() {
            let (_, col) = line_col(doc, doc.sel.caret, tab);
            view.rect = Some(RectSel {
                anchor: (r.anchor.0, col),
                caret: (r.caret.0, col),
            });
        } else {
            view.rect = None;
        }
    }
}

/// Alt+Shift+arrow keys: start or extend a column selection.
fn column_key(doc: &mut Document, view: &mut ViewState, key: Key, page: isize, tab: usize) -> bool {
    let mut r = view.rect.unwrap_or_else(|| RectSel {
        anchor: line_col(doc, doc.sel.anchor, tab),
        caret: line_col(doc, doc.sel.caret, tab),
    });
    let last = doc.len_lines() - 1;
    let (line, col) = &mut r.caret;
    match key {
        Key::ArrowLeft => *col = col.saturating_sub(1),
        Key::ArrowRight => *col += 1,
        Key::ArrowUp => *line = line.saturating_sub(1),
        Key::ArrowDown => *line = (*line + 1).min(last),
        Key::PageUp => *line = line.saturating_sub(page as usize),
        Key::PageDown => *line = (*line + page as usize).min(last),
        Key::Home => *col = 0,
        Key::End => {
            *col = crate::long_line::cols(doc, *line, tab);
        }
        _ => return false,
    }
    view.rect = Some(r);
    apply_rect(doc, &r, tab);
    view.desired_col = None;
    true
}

/// Handles one key press at every selection. Returns true when the key
/// was used.
pub fn handle_key_multi(
    doc: &mut Document,
    view: &mut ViewState,
    key: Key,
    m: Modifiers,
    page: isize,
    s: &EditorSettings,
) -> bool {
    let tab = s.tab_width.max(1);
    let ctrl = m.command || m.ctrl;
    if m.alt && m.shift && !ctrl {
        return column_key(doc, view, key, page, tab);
    }
    if key == Key::Escape && doc.has_multiple() {
        doc.clear_extra_selections();
        view.rect = None;
        return true;
    }
    if !doc.has_multiple() {
        view.rect = None;
        return handle_key(doc, view, key, m, page, s);
    }
    // commands of the whole document, run once
    if (ctrl && matches!(key, Key::A | Key::Z | Key::Y)) || key == Key::Insert {
        view.rect = None;
        return handle_key(doc, view, key, m, page, s);
    }
    let motion = matches!(
        key,
        Key::ArrowLeft
            | Key::ArrowRight
            | Key::ArrowUp
            | Key::ArrowDown
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
    );
    if motion {
        if view.rect.is_some() && !s.column_to_multi {
            // a column selection collapses to its main caret
            doc.clear_extra_selections();
            view.rect = None;
            return handle_key(doc, view, key, m, page, s);
        }
        view.rect = None;
    } else if !matches!(key, Key::Backspace | Key::Delete | Key::Enter | Key::Tab)
        && !(ctrl && key == Key::D)
    {
        return false; // not a key of the editor
    } else if matches!(key, Key::Enter | Key::Tab) {
        view.rect = None;
    } else if view.rect.is_some() {
        doc.begin_undo_group();
    }
    let mut used = false;
    // plain erasing: at all carets at once
    let erases = !ctrl && view.live_md.is_none() && !(key == Key::Delete && m.shift);
    let unindents = |d: &Document| {
        key == Key::Backspace
            && s.indent.backspace_unindents
            && d.selections()
                .iter()
                .any(|s| crate::typing::in_indent(d, *s))
    };
    if erases && !m.alt && matches!(key, Key::Backspace | Key::Delete) && !unindents(doc) {
        view.desired_col = None;
        doc.edit_selections(|d, s| {
            let range = match key {
                Key::Backspace => d.back_range(s),
                _ => d.forward_range(s),
            };
            (range, String::new())
        });
        used = true;
    } else {
        doc.for_each_selection(|d| {
            // each caret keeps its own column
            view.desired_col = None;
            used |= handle_key(d, view, key, m, page, s);
        });
    }
    if view.rect.is_some() {
        doc.end_undo_group();
        after_rect_edit(doc, view, tab);
    }
    used
}

/// Types `text` at every selection (overtyping when `overtype`).
pub fn type_multi(doc: &mut Document, view: &mut ViewState, text: &str, tab: usize) {
    let overtype = view.overtype;
    let rect = view.rect;
    if let Some(r) = rect {
        doc.begin_undo_group();
        fill_rect(doc, &r, tab);
    }
    let place = |d: &Document, s: nex_core::Selection| {
        if !overtype || !s.is_empty() {
            return s.start()..s.end();
        }
        // replace as many characters as are typed, but never the line ending
        let end = d.line_end(d.line_of(s.caret));
        s.caret..(s.caret + text.chars().count()).min(end)
    };
    if doc.has_multiple() {
        doc.edit_selections(|d, s| (place(d, s), text.to_string()));
    } else {
        if overtype && doc.sel.is_empty() {
            let over = place(doc, doc.sel);
            doc.select(over.start, over.end);
        }
        doc.type_text(text);
    }
    if rect.is_some() {
        doc.end_undo_group();
        after_rect_edit(doc, view, tab);
    }
    view.desired_col = None;
}

/// After one character was typed at a single caret: Auto-Insert and the
/// Advanced auto-indent of `{` and `}`.
fn after_typing(doc: &mut Document, view: &mut ViewState, text: &str, s: &EditorSettings) {
    let mut chars = text.chars();
    let (Some(ch), None) = (chars.next(), chars.next()) else {
        return;
    };
    if doc.has_multiple() || view.rect.is_some() || view.overtype {
        return;
    }
    let indent = crate::typing::Indent {
        size: s.tab_width.max(1),
        ..s.indent
    };
    doc.begin_undo_group();
    if matches!(ch, '{' | '}') {
        crate::typing::maintain_indent(doc, ch, s.auto_indent, s.indent_kind, indent);
    }
    if s.pairs.any() {
        crate::typing::auto_insert(doc, &mut view.pairs, ch, &s.pairs);
    }
    doc.end_undo_group();
}

/// Selects between the delimiters around `pos`; false when there are
/// none.
fn delimited_select(
    doc: &mut Document,
    view: &mut ViewState,
    pos: usize,
    s: &EditorSettings,
) -> bool {
    let (open, close, lines) = s.delimiters;
    match crate::typing::delimited(doc, pos, open, close, lines) {
        Some((a, b)) => {
            doc.clear_extra_selections();
            doc.select(a, b);
            view.rect = None;
            true
        }
        None => false,
    }
}

/// Pastes `text` at every selection; a column gets a line per caret.
pub fn paste_multi(doc: &mut Document, view: &mut ViewState, text: &str, tab: usize) {
    let rect = view.rect;
    if let Some(r) = rect {
        doc.begin_undo_group();
        fill_rect(doc, &r, tab);
    }
    doc.paste_multi(text);
    if rect.is_some() {
        doc.end_undo_group();
        after_rect_edit(doc, view, tab);
    }
    view.desired_col = None;
}

thread_local! {
    /// The text the last Copy/Cut Line without selection put on the
    /// clipboard: pasted, it goes in as whole lines, above the caret's.
    static LINE_CLIP: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The caret's line with its line ending, for Copy/Cut Line without
/// selection (Scintilla's `SCI_COPYALLOWLINE`).
fn caret_line_text(doc: &Document) -> (usize, usize, String) {
    let line = doc.line_of(doc.sel.caret);
    let (a, b) = (doc.line_start(line), doc.line_full_end(line));
    let mut text = doc.slice(a, b);
    if b == doc.line_end(line) {
        text.push_str(doc.eol.as_str());
    }
    (a, b, text)
}

/// What Copy puts on the clipboard: the selections, or with
/// `line_copy` and nothing selected the caret's line.
pub fn copy_text(doc: &Document, line_copy: bool) -> Option<String> {
    if doc.any_selected() {
        LINE_CLIP.with(|c| *c.borrow_mut() = None);
        return Some(doc.selections_text());
    }
    if !line_copy || doc.has_multiple() {
        return None;
    }
    let (_, _, text) = caret_line_text(doc);
    LINE_CLIP.with(|c| *c.borrow_mut() = Some(text.clone()));
    Some(text)
}

/// Pastes a line that Copy/Cut Line put on the clipboard above the
/// caret's line, as Scintilla does. False when `text` is not one.
fn paste_line(doc: &mut Document, text: &str) -> bool {
    let is_line = LINE_CLIP.with(|c| c.borrow().as_deref() == Some(text));
    if !is_line || doc.has_multiple() || !doc.sel.is_empty() {
        return false;
    }
    let caret = doc.sel.caret;
    let start = doc.line_start(doc.line_of(caret));
    doc.replace_range(start, start, text);
    doc.set_caret(caret + text.chars().count(), false);
    true
}

/// Control characters (C0) that typing may not put in the document
/// (Preferences > Editing 2 > Prevent control character typing).
fn strip_c0(text: &str) -> std::borrow::Cow<'_, str> {
    let bad = |c: char| (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r');
    if text.chars().any(bad) {
        text.chars().filter(|c| !bad(*c)).collect::<String>().into()
    } else {
        text.into()
    }
}

/// Cuts the caret's line (Copy/Cut Line without selection).
fn cut_line(doc: &mut Document, copy: impl FnOnce(String)) {
    let (a, b, text) = caret_line_text(doc);
    LINE_CLIP.with(|c| *c.borrow_mut() = Some(text.clone()));
    copy(text);
    // the last line has no ending of its own: the one before it goes
    let a = if b == doc.len_chars() && a > 0 && b == doc.line_end(doc.line_of(a)) {
        doc.line_end(doc.line_of(a) - 1)
    } else {
        a
    };
    doc.replace_range(a, b, "");
    doc.set_caret(a.min(doc.len_chars()), false);
}

/// Cuts every selection to `copy` (the clipboard); with `line_copy` and
/// nothing selected, the caret's line.
pub fn cut_multi(
    doc: &mut Document,
    view: &mut ViewState,
    tab: usize,
    line_copy: bool,
    copy: impl FnOnce(String),
) {
    if !doc.any_selected() {
        if line_copy && !doc.has_multiple() {
            cut_line(doc, copy);
        }
        return;
    }
    LINE_CLIP.with(|c| *c.borrow_mut() = None);
    copy(doc.selections_text());
    doc.for_each_selection(|d| {
        if !d.sel.is_empty() {
            d.insert("");
        }
    });
    after_rect_edit(doc, view, tab);
}

/// Leading of the numbers of the Column Editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leading {
    /// Left-aligned, padded with spaces after.
    None,
    Zeros,
    Spaces,
}

/// What Edit > Column Editor inserts.
#[derive(Debug, Clone, PartialEq)]
pub enum ColumnInsert {
    Text(String),
    Numbers {
        initial: u64,
        step: u64,
        repeat: u64,
        base: u32,
        upper: bool,
        lead: Leading,
    },
}

/// `n` in `base`, `width` wide with the given leading.
pub fn format_number(n: u64, base: u32, upper: bool, width: usize, lead: Leading) -> String {
    let digits = match base {
        2 => format!("{n:b}"),
        8 => format!("{n:o}"),
        16 if upper => format!("{n:X}"),
        16 => format!("{n:x}"),
        _ => n.to_string(),
    };
    match lead {
        Leading::None => format!("{digits:<width$}"),
        Leading::Zeros => format!("{digits:0>width$}"),
        Leading::Spaces => format!("{digits:>width$}"),
    }
}

impl ColumnInsert {
    /// The pieces for `count` lines or selections.
    fn pieces(&self, count: usize) -> Vec<String> {
        match self {
            ColumnInsert::Text(t) => vec![t.clone(); count],
            &ColumnInsert::Numbers {
                initial,
                step,
                repeat,
                base,
                upper,
                lead,
            } => {
                let repeat = repeat.max(1) as usize;
                let numbers: Vec<u64> = (0..count)
                    .map(|i| initial.wrapping_add((i / repeat) as u64 * step))
                    .collect();
                let width = |n: u64| format_number(n, base, upper, 0, Leading::None).len();
                let w = width(initial).max(numbers.last().map_or(0, |n| width(*n)));
                numbers
                    .into_iter()
                    .map(|n| format_number(n, base, upper, w, lead))
                    .collect()
            }
        }
    }
}

/// Edit > Column Editor: inserts text or a sequence of numbers at every
/// selection of a column or multiple selection, leaving each insertion
/// selected; with a single caret, in the caret's column on every line
/// from the caret's to the last.
pub fn column_insert(doc: &mut Document, view: &mut ViewState, what: &ColumnInsert, tab: usize) {
    doc.begin_undo_group();
    if doc.has_multiple() || view.rect.is_some() {
        if let Some(r) = view.rect {
            fill_rect(doc, &r, tab);
        }
        let count = doc.selections().len();
        let mut pieces = what.pieces(count);
        // the selections are visited from the last in the document
        doc.for_each_selection(|d| {
            let piece = pieces.pop().unwrap_or_default();
            let start = d.sel.start();
            d.insert(&piece);
            d.select(start, start + piece.chars().count());
        });
        if let Some(r) = view.rect {
            let left = r.cols().0;
            let piece = &what.pieces(1)[0];
            let width = col_of(piece, piece.chars().count(), tab);
            view.rect = Some(RectSel {
                anchor: (r.anchor.0, left),
                caret: (r.caret.0, left + width),
            });
        }
    } else {
        let caret = doc.sel.caret;
        let (first, col) = line_col(doc, caret, tab);
        let last = doc.len_lines() - 1;
        let pieces = what.pieces(last - first + 1);
        for (line, piece) in (first..last + 1).zip(pieces).rev() {
            let cols = crate::long_line::cols(doc, line, tab);
            let at = pos_at_col(doc, line, col, tab);
            let fill = " ".repeat(col.saturating_sub(cols));
            doc.replace_range(at, at, &format!("{fill}{piece}"));
        }
        doc.set_caret(caret, false);
    }
    doc.end_undo_group();
}

/// Validates a column selection against the document: commands that set
/// the selection on their own end it.
fn check_rect(doc: &Document, view: &mut ViewState) {
    if let Some(r) = view.rect {
        if doc.selections().len() != r.lines().count() || doc.line_of(doc.sel.caret) != r.caret.0 {
            view.rect = None;
        }
    }
}

fn move_vertical(doc: &mut Document, view: &mut ViewState, delta: isize, extend: bool, tab: usize) {
    // Up and down go by rows, so they step through a wrapped line.
    let lay = view.layout(doc, tab);
    let (row, col) = lay.locate(doc, doc.sel.caret, tab);
    let (known, want) = (view.desired_col, *view.desired_col.get_or_insert(col));
    // the rows of a plugin's annotation take no caret
    let last = lay.text_row(lay.rows() - 1, false);
    let target = (row as isize + delta).clamp(0, last as isize) as usize;
    let target = lay.text_row(target, delta > 0).min(last);
    let pos = if target == row && delta < 0 && row == 0 {
        0
    } else if target == row && delta > 0 && row == last {
        doc.len_chars()
    } else if let Some(a) = view.advances {
        // to what is nearest on screen
        let caret = doc.sel.caret;
        let x = view.desired_x.filter(|(of, _)| known == Some(*of));
        let x = x.map_or_else(
            || {
                let (_, col) = screen_locate(&lay, doc, caret, tab, view.rtl, false);
                let col = col + want.saturating_sub(lay.locate(doc, caret, tab).1);
                proportional::x_of(a, &lay, doc, (row, col), tab)
            },
            |(_, x)| x,
        );
        view.desired_x = Some((want, x));
        let col = proportional::col_of(a, &lay, doc, target, x, tab).round() as usize;
        screen_pos_at(&lay, doc, target, col, tab, view.rtl)
    } else {
        lay.pos_at(doc, target, want, tab)
    };
    let keep = view.desired_col;
    doc.set_caret(pos, extend);
    view.desired_col = keep;
}

/// Home key: toggles between the first non-blank character and column 0.
fn smart_home(doc: &Document) -> usize {
    let line = doc.line_of(doc.sel.caret);
    let start = doc.line_start(line);
    let indent = crate::long_line::head(doc, line)
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .count();
    if doc.sel.caret == start + indent {
        start
    } else {
        start + indent
    }
}

/// Keys that move or select without changing the text.
fn is_navigation(key: Key) -> bool {
    matches!(
        key,
        Key::ArrowLeft
            | Key::ArrowRight
            | Key::ArrowUp
            | Key::ArrowDown
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
            | Key::A
            | Key::C
            | Key::Insert
    )
}

/// Columns the caret stands past the end of its line (virtual space).
pub fn virtual_cols(doc: &Document, view: &ViewState) -> usize {
    match view.virtual_space {
        Some((pos, n))
            if !doc.has_multiple()
                && view.rect.is_none()
                && doc.sel.is_empty()
                && doc.sel.caret == pos =>
        {
            n
        }
        _ => 0,
    }
}

/// Before typing in virtual space: the blanks up to the caret.
fn fill_virtual(doc: &mut Document, view: &mut ViewState) {
    let n = virtual_cols(doc, view);
    view.virtual_space = None;
    if n > 0 {
        doc.insert(&" ".repeat(n));
    }
}

/// The keys that move the caret in virtual space (Preferences > Editing
/// 1 > Enable virtual space): Right goes on past the end of the line,
/// Left and Backspace come back, Up and Down keep the column. True when
/// the key was used.
fn virtual_key(
    doc: &mut Document,
    view: &mut ViewState,
    key: Key,
    m: Modifiers,
    page: isize,
    s: &EditorSettings,
) -> bool {
    let tab = s.tab_width.max(1);
    let v = virtual_cols(doc, view);
    let plain = !(m.shift || m.ctrl || m.command || m.alt);
    if !plain || doc.has_multiple() || view.rect.is_some() {
        view.virtual_space = None;
        return false;
    }
    let caret = doc.sel.caret;
    let at_end = doc.sel.is_empty() && caret == doc.line_end(doc.line_of(caret));
    match key {
        Key::ArrowRight if at_end => {
            view.virtual_space = Some((caret, v + 1));
            view.desired_col = None;
            true
        }
        Key::ArrowLeft | Key::Backspace if v > 0 => {
            view.virtual_space = Some((caret, v - 1));
            view.desired_col = None;
            true
        }
        Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown => {
            let lay = view.layout(doc, tab);
            let want = *view
                .desired_col
                .get_or_insert(lay.locate(doc, caret, tab).1 + v);
            handle_key(doc, view, key, m, page, s);
            let pos = doc.sel.caret;
            let lay = view.layout(doc, tab);
            let col = lay.locate(doc, pos, tab).1;
            view.virtual_space =
                (doc.sel.is_empty() && pos == doc.line_end(doc.line_of(pos)) && want > col)
                    .then(|| (pos, want - col));
            true
        }
        _ => {
            if is_navigation(key) || matches!(key, Key::Enter | Key::Delete | Key::Tab) {
                view.virtual_space = None;
            }
            false
        }
    }
}

/// Moves (or with `copy` copies) the selection to `to`, the end of a
/// drag of selected text.
fn drop_selection(doc: &mut Document, to: usize, copy: bool) {
    let (a, b) = (doc.sel.start(), doc.sel.end());
    if !copy && (a..=b).contains(&to) {
        doc.set_caret(to, false);
        return;
    }
    let text = doc.slice(a, b);
    let n = text.chars().count();
    doc.begin_undo_group();
    let at = if copy || to < a {
        if !copy {
            doc.replace_range(a, b, "");
        }
        doc.replace_range(to, to, &text);
        to
    } else {
        doc.replace_range(to, to, &text);
        doc.replace_range(a, b, "");
        to - n
    };
    doc.end_undo_group();
    doc.select(at, at + n);
}

/// Handles one key press. Returns true when the key was used.
pub fn handle_key(
    doc: &mut Document,
    view: &mut ViewState,
    key: Key,
    m: Modifiers,
    page: isize,
    s: &EditorSettings,
) -> bool {
    let tab = s.tab_width;
    let indent = crate::typing::Indent {
        size: tab.max(1),
        ..s.indent
    };
    let ctrl = m.command || m.ctrl;
    let shift = m.shift;
    if m.alt {
        return false;
    }
    let mut vertical = false;
    match key {
        Key::ArrowLeft => {
            let p = if ctrl {
                doc.word_left(doc.sel.caret)
            } else if !shift && !doc.sel.is_empty() {
                doc.sel.start()
            } else {
                doc.prev_pos(doc.sel.caret)
            };
            doc.set_caret(p, shift);
        }
        Key::ArrowRight => {
            let p = if ctrl {
                doc.word_right(doc.sel.caret)
            } else if !shift && !doc.sel.is_empty() {
                doc.sel.end()
            } else {
                doc.next_pos(doc.sel.caret)
            };
            doc.set_caret(p, shift);
        }
        Key::ArrowUp if !ctrl => {
            move_vertical(doc, view, -1, shift, tab);
            vertical = true;
        }
        Key::ArrowDown if !ctrl => {
            move_vertical(doc, view, 1, shift, tab);
            vertical = true;
        }
        Key::PageUp if !ctrl => {
            move_vertical(doc, view, -page, shift, tab);
            vertical = true;
        }
        Key::PageDown if !ctrl => {
            move_vertical(doc, view, page, shift, tab);
            vertical = true;
        }
        Key::Home => {
            let p = if ctrl { 0 } else { smart_home(doc) };
            doc.set_caret(p, shift);
        }
        Key::End => {
            let p = if ctrl {
                doc.len_chars()
            } else {
                doc.line_end(doc.line_of(doc.sel.caret))
            };
            doc.set_caret(p, shift);
        }
        Key::Backspace if !ctrl && view.live_md.is_some() && crate::md_format::backspace(doc) => {}
        Key::Backspace => {
            if ctrl && doc.sel.is_empty() {
                let p = doc.sel.caret;
                doc.replace_range(doc.word_left(p), p, "");
            } else {
                crate::typing::backspace(doc, indent);
            }
        }
        Key::Delete if !shift => {
            if ctrl && doc.sel.is_empty() {
                let p = doc.sel.caret;
                doc.replace_range(p, doc.word_right(p), "");
            } else {
                doc.delete_forward();
            }
        }
        // Markdown: lists and quotes go on, items move with what is in them
        Key::Enter
            if !ctrl && s.markdown_tables && {
                let md_table = crate::md_table::enter_key;
                (view.live_md.is_some() && !shift && md_table(doc))
                    || if shift {
                        crate::md_format::soft_enter(doc)
                    } else {
                        crate::md_format::enter(doc)
                    }
            } =>
        {
            view.pairs.clear();
        }
        Key::Enter if !ctrl => {
            view.pairs.clear();
            crate::typing::new_line(doc, s.auto_indent, s.indent_kind, indent);
        }
        Key::Tab if !ctrl && s.markdown_tables && crate::md_table::tab_key(doc, shift) => {}
        Key::Tab if !ctrl && s.markdown_tables && crate::md_format::tab_key(doc, shift) => {}
        Key::Tab if !ctrl => {
            let multi = doc.line_of(doc.sel.start()) != doc.line_of(doc.sel.end());
            if multi || shift {
                crate::typing::indent_lines(doc, shift, indent);
            } else {
                crate::typing::tab_key(doc, indent);
            }
        }
        Key::Insert if !ctrl && !shift => view.overtype = !view.overtype,
        Key::A if ctrl && !shift => doc.select_all(),
        // SCI_SELECTIONDUPLICATE: the selection, or the line without one
        Key::D if ctrl && !shift => {
            if doc.sel.is_empty() {
                let caret = doc.sel.caret;
                let line = doc.line_of(caret);
                let end = doc.line_end(line);
                let copy = format!("{}{}", doc.eol.as_str(), doc.line_text(line));
                doc.replace_range(end, end, &copy);
                doc.set_caret(caret, false);
            } else {
                let (sel, text) = (doc.sel, doc.selected_text());
                doc.replace_range(sel.end(), sel.end(), &text);
                doc.select(sel.anchor, sel.caret);
            }
        }
        Key::Z if ctrl && !shift => {
            doc.undo();
        }
        Key::Y if ctrl && !shift => {
            doc.redo();
        }
        Key::Z if ctrl && shift => {
            doc.redo();
        }
        _ => return false,
    }
    if !vertical {
        view.desired_col = None;
    }
    true
}

/// Width of a line's leading whitespace in columns; `None` for a line of
/// nothing but whitespace.
pub fn indent_cols(line: &str, tab: usize) -> Option<usize> {
    let lead = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
    (lead < line.chars().count()).then(|| col_of(line, lead, tab))
}

/// How far the indent guides of `line` reach, in columns. An empty line
/// continues the guides of its neighbours (Scintilla's "look both" mode),
/// so the guides of a block are not interrupted.
pub fn guide_extent(doc: &Document, line: usize, tab: usize) -> usize {
    if let Some(cols) = indent_cols(&crate::long_line::head(doc, line), tab) {
        return cols;
    }
    const REACH: usize = 200;
    let before = (line.saturating_sub(REACH)..line)
        .rev()
        .find_map(|l| indent_cols(&crate::long_line::head(doc, l), tab));
    let after = (line + 1..doc.len_lines().min(line + 1 + REACH))
        .find_map(|l| indent_cols(&crate::long_line::head(doc, l), tab));
    before.unwrap_or(0).max(after.unwrap_or(0))
}

/// The URL at `pos` when clickable links are on.
fn link_at(doc: &Document, pos: usize, style: crate::links::LinkStyle) -> Option<String> {
    if style == crate::links::LinkStyle::Off {
        return None;
    }
    let line = doc.line_of(pos);
    let (mut start, mut end) = (doc.line_start(line), doc.line_end(line));
    if crate::long_line::is_long(doc, line) {
        // as much of it as is looked at where it is drawn
        start = start.max(pos.saturating_sub(LONG_ROW));
        end = end.min(pos + LONG_ROW);
    }
    let col = pos - start;
    let chars: Vec<char> = doc.slice(start, end).chars().collect();
    crate::links::find(&chars)
        .into_iter()
        .find(|&(a, b)| a <= col && col < b)
        .map(|(a, b)| chars[a..b].iter().collect())
}

/// Shows the editor for `doc`, filling the available space.
pub fn show(
    ui: &mut Ui,
    doc: &mut Document,
    view: &mut ViewState,
    s: &EditorSettings,
    id: egui::Id,
    highlight: &mut crate::syntax::Highlighter,
    context_menu: impl FnOnce(&mut Ui, crate::grammar::Under),
) {
    let p = s.prefs;
    view.screen_rect = Some(ui.available_rect_before_wrap());
    if p.border == 0 && !p.edge_line {
        return show_editor(ui, doc, view, s, id, highlight, context_menu);
    }
    // Preferences > Margins/Border/Edge > Border Width: a gap around the
    // editor, and the line around it unless "No edge"
    let full = ui.available_rect_before_wrap();
    ui.painter().rect_filled(full, 0.0, ui.visuals().panel_fill);
    let mut inner = full.shrink(p.border as f32);
    if p.edge_line {
        let colour = ui.visuals().widgets.noninteractive.bg_stroke.color;
        ui.painter().rect_stroke(
            inner,
            0.0,
            Stroke::new(1.0, colour),
            egui::StrokeKind::Inside,
        );
        inner = inner.shrink(1.0);
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    show_editor(&mut child, doc, view, s, id, highlight, context_menu);
    ui.allocate_rect(full, Sense::hover());
}

/// Columns drawn beside those on screen, of a row longer than the window.
const MARGIN_COLS: usize = 64;
/// Rows longer than the window by this many columns are drawn in part.
const LONG_ROW: usize = 1000;

fn show_editor(
    ui: &mut Ui,
    doc: &mut Document,
    view: &mut ViewState,
    s: &EditorSettings,
    id: egui::Id,
    highlight: &mut crate::syntax::Highlighter,
    context_menu: impl FnOnce(&mut Ui, crate::grammar::Under),
) {
    use crate::editing_prefs::{CaretShape, FoldStyle, LineIndicator};
    let pf = s.prefs;
    let k = s.colors;
    // Live Markdown Editing in the document's own font: code beside it is on
    // the grid, which takes a monospaced font
    let on_grid;
    let mut s = s;
    if view.live_md.is_some() && s.document_font.is_some() {
        let font = s.font_style.font(s.font_size, false);
        if Advances::of(ui.ctx(), &font, &s.font_style).is_some() {
            let mut own = s.clone();
            own.font_style.custom = false;
            on_grid = own;
            s = &on_grid;
        }
    }
    let font = s.font_style.font(s.font_size, false);
    let (advance, row_h) = ui.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
    // In a font that is not monospaced each row says where its columns are
    // (crate::proportional); `char_w` is what indents and the columns past
    // the end of a line go by, `ch` what else is said in columns
    let advances = Advances::of(ui.ctx(), &font, &s.font_style);
    let char_w = match advances {
        Some(a) => a.space,
        None => s.font_style.column(ui, &font, advance),
    };
    let ch = advances.map_or(char_w, |a| a.digit);
    let other_font = view.advances != advances;
    if other_font {
        view.desired_x = None;
        view.advances = advances;
    }
    let grid = Grid {
        col: char_w,
        advance,
    };
    let font_h = row_h;
    let natural_h = row_h.ceil();
    // Live Markdown Editing: the document's own font
    if let Some(l) = view.live_md.as_mut() {
        let old = l.face.clone();
        let face = s
            .document_font
            .map(|slot| crate::doc_font::Face::new(ui.ctx(), slot, &font, char_w, old));
        l.set_face(face, doc);
    }
    let face = view.live_md.as_ref().and_then(|l| l.face.clone());
    let face_h = face.as_ref().map_or(0.0, |f| f.height);
    let row_h = s.font_style.row(row_h.max(face_h));
    // Preferences > Fonts > Line height: the text in the middle of its row
    let lead = ((row_h - natural_h) / 2.0).round();
    let face_lead = ((row_h - face_h.ceil()) / 2.0).round();
    let tab = s.tab_width.max(1);
    // the boxes of the control and non-printing characters take columns
    let repr = Representations {
        show_cc: s.show_cc,
        show_npc: s.show_npc,
        include_cc: pf.npc_include_cc,
        codepoint: pf.npc_codepoint,
    };
    repr.apply();
    // Disable advanced scrolling feature: no smooth scrolling
    if pf.plain_scrolling {
        ui.style_mut().scroll_animation = egui::style::ScrollAnimation::none();
    }

    let lines = doc.len_lines();
    // Line Number: as wide as the last line on screen needs (at least 3
    // digits), or with "Constant width" the last line of the document
    // (at least 4), as Notepad++ sizes it
    let digits = if pf.numbers_dynamic {
        // Live Markdown Editing: one width for the whole document, so that
        // a scroll past line 1000 does not wrap every line anew
        let widest = match view.live_md {
            Some(_) => lines,
            None => view.visible_lines.1.max(1),
        };
        widest.to_string().len().max(3)
    } else {
        lines.to_string().len().max(4)
    };
    // The margins of Notepad++: line numbers, bookmarks, change history
    // and folding, each of which the Margins page can leave out.
    let number_w = if pf.line_numbers {
        (digits as f32 * ch + 8.0).ceil()
    } else {
        0.0
    };
    let mark_w = if pf.bookmark_margin { 16.0 } else { 0.0 };
    let history_w = if pf.history_margin { 4.0 } else { 0.0 };
    let fold_w = if pf.fold_style == FoldStyle::None {
        0.0
    } else {
        14.0
    };
    // Git: the lines changed since the last commit, beside Change History
    // (none of them in Zen Mode)
    let git_marks = view.git.clone().filter(|_| !pf.zen);
    let wiki_links = view.wiki_links;
    let conflicts = view.conflicts.clone().filter(|c| !c.is_empty());
    let agent_lines = view.agent_lines.clone();
    let git_w = if git_marks.is_some() { 4.0 } else { 0.0 };
    // Tasks: a ▶ beside the lines that can run (tests, main)
    let run_marks = view.runnables.clone().filter(|_| !pf.zen);
    let test_marks = view.tests.clone().filter(|_| !pf.zen);
    let run_w = if run_marks.is_some() || test_marks.is_some() {
        14.0
    } else {
        0.0
    };
    // Test Explorer: which lines the tests ran
    let coverage = view.coverage.clone().filter(|_| !pf.zen);
    let cover_w = if coverage.is_some() { 6.0 } else { 0.0 };
    let cover_left = number_w + mark_w + history_w + git_w;
    let run_left = cover_left + cover_w;
    let fold_left = run_left + run_w;
    let gutter_w = fold_left + fold_w;

    let outer = ui.available_rect_before_wrap();
    // Padding: room between the margins and the text, and at the right;
    // in Distraction Free and Zen Mode a share of the width on both sides
    let free = if pf.distraction_free || pf.zen {
        (outer.width() / pf.distraction_free_div.max(3) as f32).floor()
    } else {
        0.0
    };
    let mut text_left = gutter_w + 2.0 + pf.padding_left as f32 + free;
    // the button beside a notebook's cell, and the edge of its box
    let cells = view.cells.clone();
    if cells.is_some() {
        text_left += crate::repl::fields::INDENT;
    }
    let pad_right = pf.padding_right as f32 + free;
    ui.painter().rect_filled(outer, 0.0, k.bg);
    let page_rows = ((outer.height() / row_h) as isize - 1).max(1);
    // Right of the text: the minimap, and the marks under the scroll bar
    let map_w = if s.minimap {
        crate::minimap::width(outer.width())
    } else {
        0.0
    };
    let strip_w = if s.scroll_marks {
        crate::minimap::STRIP
    } else {
        0.0
    };
    let side_w = map_w + strip_w;
    // Background Image: beside the margins and the scroll bars
    let bars = ui.spacing().scroll.allocated_width();
    let behind = Rect::from_min_max(
        outer.min + vec2(gutter_w, 0.0),
        outer.max - vec2(side_w + bars, bars),
    );
    let backdrop = s
        .backdrop
        .and_then(|b| b.within(behind, ui.pixels_per_point()));
    if let Some(b) = &backdrop {
        b.paint(ui.painter(), outer);
    }
    let cats = crate::pixel_cats::stage(&mut view.cats, ui.ctx(), s.cats.look, behind);
    if let Some(c) = &cats {
        c.paint(ui.painter(), outer);
    }
    // Word wrap: as many columns as fit beside the margins and the
    // vertical scroll bar.
    let room = outer.width()
        - text_left
        - pad_right
        - side_w
        - ui.spacing().scroll.allocated_width()
        - 4.0;
    view.text_cols = ((room / ch).floor() as usize).max(8);
    // View > Word Wrap Column: at a set column, bounded by the window
    view.wrap_cols = s.word_wrap.then(|| s.wrap.wrap_cols(view.text_cols));
    view.fit = advances.zip(view.wrap_cols).map(|(a, cols)| {
        // (all of the window, not only whole columns)
        let whole = cols == view.text_cols;
        let wide = if whole { room } else { cols as f32 * ch };
        Fit::new(a, wide.max(8.0 * ch))
    });
    // Center Wrapped Text: the margins stay at the left, and what stands
    // under the lines (notes, pictures) is no wider than they are
    let wide = view.wrap_cols.map_or(room, |cols| cols as f32 * ch);
    let center = s.wrap.center(room, wide);
    text_left += center;
    let room = if center > 0.0 { wide } else { room };
    view.wrap_indent = pf.wrap_indent;
    view.note_room = NoteRoom { row_h, width: room };
    view.wrap_waits = ui.input(|i| i.pointer.any_down());
    if let Some(l) = view.live_md.as_mut() {
        l.char_em = ch / font.size.max(1.0);
    }

    check_rect(doc, view);

    // ---- keyboard --------------------------------------------------------
    let had_focus = ui.memory(|m| m.has_focus(id));
    // a plugin's list and call tip stand in for NotepadEX's own
    if view.popups.list.is_some() {
        view.lsp.completion = None;
    }
    if view.popups.tip.is_some() {
        view.lsp.calltip = None;
    }
    let (in_front, pointer) = ui.input(|i| (i.focused, i.pointer.interact_pos()));
    if view.popups.focus(had_focus && in_front, pointer) && in_front {
        view.focus = true;
    }
    // Edit > Paste clicked in the menu or the toolbar: the click took the
    // keyboard from the editor, and the clipboard comes with the frame that
    // gives it back
    let pasted = view.focus && !had_focus;
    if view.focus {
        ui.memory_mut(|m| m.request_focus(id));
        view.focus = false;
    }
    if had_focus || pasted {
        crate::tab_order::keeps(ui.ctx(), id);
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    // Esc belongs to the editor, as in Scintilla: it
                    // closes the completion list or the call tip, or
                    // drops the extra selections. Left to egui, it takes
                    // the focus away instead, before the editor sees the
                    // key, and the list under the caret stays open. A
                    // list opens after this filter is set (the
                    // auto-completion runs after the editor), so it
                    // cannot depend on whether one is open now.
                    escape: true,
                },
            );
        });
        let mut events = ui.input(|i| i.events.clone());
        if view.popups.accept.is_none() && !view.popups.held.is_empty() {
            let new = std::mem::take(&mut events);
            events = std::mem::take(&mut view.popups.held);
            events.extend(new);
        } else if pasted {
            events.retain(|e| matches!(e, Event::Paste(_) | Event::PasteImage(_)));
        }
        let before = (
            doc.sel,
            doc.extra.len(),
            doc.len_chars(),
            doc.can_undo(),
            doc.can_redo(),
        );
        // Esc that closed the list or the tip: no one else sees it
        let mut dismissed = false;
        for ev in events {
            // an entry of a plugin's list was chosen: it is written first
            // (crate::npp, before the next frame)
            if view.popups.accept.is_some() {
                let input = matches!(
                    ev,
                    Event::Text(_) | Event::Key { .. } | Event::Ime(_) | Event::Paste(_)
                );
                if input || matches!(ev, Event::Cut | Event::Copy) {
                    view.popups.held.push(ev);
                }
                continue;
            }
            if view.read_only {
                // only reading: moving, selecting and copying
                match &ev {
                    Event::Text(_) | Event::Paste(_) | Event::Ime(_) => continue,
                    Event::Cut => {
                        if let Some(t) = copy_text(doc, pf.line_copy_cut) {
                            ui.ctx().copy_text(t);
                        }
                        continue;
                    }
                    Event::Key { key, .. } if !is_navigation(*key) && *key != Key::Escape => {
                        continue
                    }
                    _ => {}
                }
            }
            match ev {
                Event::Text(t) => {
                    let m = ui.input(|i| i.modifiers);
                    // Prevent control character (C0 code) typing into document
                    let t = if pf.no_input_c0 {
                        strip_c0(&t).into_owned()
                    } else {
                        t
                    };
                    if (!(m.ctrl || m.command) || m.alt) && !t.is_empty() {
                        if view.popups.fills_up(&t) {
                            view.popups.held.push(Event::Text(t));
                            continue;
                        }
                        // Live Markdown Editing: a `*` typed over selected
                        // text goes around it
                        if view.live_md.is_some()
                            && view.rect.is_none()
                            && crate::md_format::surround(doc, &t)
                        {
                            continue;
                        }
                        fill_virtual(doc, view);
                        let linked = crate::lsp_ui::linked_begin(doc, &view.lsp);
                        type_multi(doc, view, &t, tab);
                        after_typing(doc, view, &t, s);
                        crate::lsp_ui::linked_end(doc, &mut view.lsp, linked);
                        view.lsp.typed = t.chars().last();
                        view.popups.typed(doc, &t);
                    }
                }
                Event::Copy => {
                    if let Some(t) = copy_text(doc, pf.line_copy_cut) {
                        ui.ctx().copy_text(t);
                    }
                }
                Event::Cut => {
                    cut_multi(doc, view, tab, pf.line_copy_cut, |t| ui.ctx().copy_text(t))
                }
                // Text composed by an input method or an on-screen keyboard.
                Event::Ime(egui::ImeEvent::Commit(t)) => {
                    view.preedit.clear();
                    view.preedit_range = None;
                    if !t.is_empty() {
                        fill_virtual(doc, view);
                        let linked = crate::lsp_ui::linked_begin(doc, &view.lsp);
                        type_multi(doc, view, &t, tab);
                        // as typed characters are (SCN_CHARADDED)
                        after_typing(doc, view, &t, s);
                        crate::lsp_ui::linked_end(doc, &mut view.lsp, linked);
                        view.lsp.typed = t.chars().last();
                        view.popups.typed(doc, &t);
                    }
                }
                // an empty preedit: the input method was dismissed
                Event::Ime(egui::ImeEvent::Preedit {
                    text,
                    active_range_chars,
                }) => {
                    let n = text.chars().count();
                    view.preedit_range = active_range_chars
                        .filter(|r| r.start <= r.end && r.end <= n)
                        .or((!text.is_empty()).then_some(n..n));
                    view.preedit = text;
                }
                // an on-screen keyboard's or an input method's own editing
                Event::Ime(egui::ImeEvent::DeleteSurrounding {
                    before_chars,
                    after_chars,
                }) => {
                    if !doc.has_multiple() && view.rect.is_none() && doc.sel.is_empty() {
                        let caret = doc.sel.caret;
                        let line = doc.line_of(caret);
                        let a = caret.saturating_sub(before_chars).max(doc.line_start(line));
                        let b = (caret + after_chars).min(doc.line_end(line));
                        if b > a {
                            doc.replace_range(a, b, "");
                            doc.set_caret(a, false);
                        }
                    }
                }
                // a picture pasted into a note rendered live: saved next
                // to it and linked (crate::live_images)
                Event::PasteImage(image) if !view.read_only => {
                    if let Some(l) = view.live_md.as_mut() {
                        l.pasted.push(image);
                    } else {
                        // a screenshot pasted as its text (crate::ocr)
                        view.pasted_picture = Some(image);
                    }
                }
                Event::Paste(t) if view.paste_to_bookmarks => {
                    view.paste_to_bookmarks = false;
                    paste_to_bookmarked_lines(doc, &t);
                }
                Event::Paste(t) => {
                    // an address over selected text: a link of it
                    if s.markdown_tables && view.rect.is_none() && crate::md_format::paste(doc, &t)
                    {
                        continue;
                    }
                    fill_virtual(doc, view);
                    if !paste_line(doc, &t) {
                        paste_multi(doc, view, &t, tab)
                    }
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    let plain = !(modifiers.ctrl || modifiers.command || modifiers.alt);
                    let popup_use = view.popups.key(doc, key, modifiers);
                    if popup_use == crate::npp::popup::KeyUse::Used {
                        dismissed |= key == Key::Escape;
                        continue;
                    }
                    let ghost = view.ghost.as_ref().filter(|g| g.live(doc, view));
                    if let Some(g) = ghost {
                        // an AI completion at the caret
                        let word = (modifiers.ctrl || modifiers.command)
                            && !modifiers.alt
                            && !modifiers.shift
                            && key == Key::ArrowRight;
                        if key == Key::Tab && plain && !modifiers.shift {
                            let n = g.text.chars().count();
                            take_ghost(doc, view, n);
                            continue;
                        } else if word {
                            let n = g.next_word_len();
                            take_ghost(doc, view, n);
                            continue;
                        } else if key == Key::Escape && view.lsp.calltip.is_none() {
                            view.ghost = None;
                            view.ask_next_edit = true;
                            dismissed = true;
                            continue;
                        }
                    } else if view.next_edit.as_ref().is_some_and(|n| n.live(doc, view)) {
                        // a predicted edit
                        if key == Key::Tab && plain && !modifiers.shift {
                            take_next_edit(doc, view);
                            continue;
                        } else if key == Key::Escape && view.lsp.calltip.is_none() {
                            view.next_edit = None;
                            dismissed = true;
                            continue;
                        }
                    }
                    // from one place of a snippet to the next, or a short
                    // word that becomes one
                    if key == Key::Tab
                        && plain
                        && crate::snippets::tab_key(doc, view, modifiers.shift, s)
                    {
                        continue;
                    }
                    if key == Key::Escape
                        && (view.lsp.completion.is_some() || view.lsp.calltip.is_some())
                    {
                        // the list first, then the tip, one per press
                        if !view.lsp.close_completion() {
                            view.lsp.calltip = None;
                        }
                        dismissed = true;
                    } else if key == Key::Escape && view.snippets.session.is_some() {
                        view.snippets.session = None;
                        doc.clear_extra_selections();
                        dismissed = true;
                    } else if !(plain && crate::lsp_ui::completion_key(&mut view.lsp, key))
                        && !(pf.virtual_space
                            && virtual_key(doc, view, key, modifiers, page_rows, s))
                    {
                        let deletes = matches!(key, Key::Backspace | Key::Delete);
                        let linked = (deletes && modifiers.is_none())
                            .then(|| crate::lsp_ui::linked_begin(doc, &view.lsp))
                            .flatten();
                        let revision = doc.revision();
                        handle_key_multi(doc, view, key, modifiers, page_rows, s);
                        crate::lsp_ui::linked_end(doc, &mut view.lsp, linked);
                        if popup_use == crate::npp::popup::KeyUse::Deletes {
                            view.popups.deleted(doc);
                        }
                        // servers may format the line that ended
                        if key == Key::Enter && plain && doc.revision() != revision {
                            view.lsp.typed = Some('\n');
                        }
                    }
                }
                _ => {}
            }
        }
        if dismissed {
            ui.input_mut(|i| while i.consume_key(Modifiers::NONE, Key::Escape) {});
        }
        crate::snippets::check(doc, view);
        if before
            != (
                doc.sel,
                doc.extra.len(),
                doc.len_chars(),
                doc.can_undo(),
                doc.can_redo(),
            )
        {
            view.reveal_caret = true;
            view.ensure_visible(doc, doc.line_of(doc.sel.caret));
        }
    }

    // Live Markdown Editing: the pictures, formulas and diagrams, sized to
    // the text's width
    let live_rect = view.rect.map(|r| (*r.lines().start(), *r.lines().end()));
    let live_raw = match view.live_md.as_mut() {
        Some(l) => {
            l.refresh(doc);
            let raw = l.raw(doc, live_rect);
            l.measure(ui.ctx(), doc, &raw, row_h, room, font.size);
            raw
        }
        None => Vec::new(),
    };
    let lay = view.layout(doc, tab);
    if let Some(a) = advances.filter(|_| other_font) {
        // how far the text scrolls in this font, and not in the one before
        let line = view.widest.min(lines.saturating_sub(1));
        let cols = crate::long_line::cols(doc, line, tab);
        view.max_x = crate::long_line::x_at(doc, line, cols, tab, a) as f32;
    }
    let added = std::mem::take(&mut view.rows_added);
    let rows = lay.rows();
    // Typewriter Mode: the first and the last line reach the middle
    let middle = if s.typewriter {
        // (whole rows, so that the first one on screen is not cut off)
        ((outer.height() / row_h - 1.0) / 2.0).round().max(0.0) * row_h
    } else {
        0.0
    };
    // View > Compare: the gap above the first line
    let compared = view.compare.as_ref().map(|c| c.decor.clone());
    let proposal = view.proposal.clone();
    // (or the new lines there of a change that is offered)
    let put_in =
        compared.as_ref().map_or(0, |c| c.above) + proposal.as_ref().map_or(0, |p| p.above.len());
    let put_in = put_in as f32 * row_h;
    // The inline Find bar: the text can be scrolled out from under it, whole
    // rows (not in a comparison, whose sides scroll together)
    let find_room = match compared {
        Some(_) => 0.0,
        None => (view.find_cover.y / row_h).ceil() * row_h,
    };
    let gap = put_in + find_room;
    let above = middle + gap;
    // How far the text can be scrolled with this much of it shown: whole
    // rows, so that the last one is whole where it ends
    let end_at = |shown: f32| {
        let last = (rows - 1) as f32 * row_h;
        // Enable scrolling beyond last line: the last line can go up to the
        // top of the window
        if pf.scroll_beyond_last_line {
            above + last
        } else if s.typewriter {
            gap + last
        } else {
            let hidden = (above + last + row_h - shown) / row_h;
            (hidden - 0.01).ceil().max(0.0) * row_h
        }
    };
    // Live Markdown Editing: the heading the caret is in, on larger columns
    let live_band = view
        .live_md
        .as_ref()
        .filter(|_| view.rect.is_none() && !view.rtl)
        .and_then(|l| {
            let line = doc.line_of(doc.sel.caret);
            if !l.blocks.is_tall(line) || lay.row_count(line) != 1 {
                return None;
            }
            let (kind, text) = (l.blocks.kind(line), doc.line_text(line));
            let of = face.as_deref();
            let wrap = (view.wrap_cols, view.fit);
            let scale = crate::live_markdown::raw_scale(kind, &text, wrap, tab, of);
            if scale <= 1.0 {
                return None;
            }
            let family = of.map_or(&font, |f| &f.font).family.clone();
            let big = FontId::new(font.size * scale, family);
            let big_h = ui.fonts_mut(|f| f.row_height(&big));
            Some(LiveBand {
                line,
                row: lay.row_of_line(line),
                scale,
                // its text in the middle of its two rows, on the very pixel
                // where it is shown rendered (live_markdown::paint)
                dy: ((2.0 * row_h - big_h) / 2.0 - lead).max(0.0),
                font_h: big_h,
            })
        });
    let live_font = FontId::new(
        font.size * live_band.map_or(1.0, |b| b.scale),
        font.family.clone(),
    );
    let live_grid = match live_band {
        Some(b) => Grid {
            col: char_w * b.scale,
            advance: ui.fonts_mut(|f| f.glyph_width(&live_font, 'm')),
        },
        None => grid,
    };
    // the text stays where it is on screen when the mode begins or ends. In
    // the mode, the row in the middle stays there when the window grows or
    // shrinks; the caret's also when the lines wrap anew or are zoomed
    let last = view.typewriter;
    view.typewriter = Typewriter {
        above: middle,
        row_h,
        rows,
        held: last.held,
    };
    let began = middle > 0.0 && last.above == 0.0;
    let moved = if began || middle == 0.0 {
        middle - last.above
    } else {
        0.0
    };
    // (and when the inline Find bar comes or goes)
    let moved = moved + find_room - std::mem::replace(&mut view.find_room, find_room);
    if began || middle > 0.0 && last.held && last != view.typewriter {
        view.reveal_caret = true;
    }
    let live_blocks = view.live_md.as_ref().map(|l| l.blocks.clone());
    let ctx = ui.ctx().clone();
    let rows_look = RowsLook {
        ctx: &ctx,
        advances,
        font: &font,
        font_h,
        band: live_band.map(|b| (b, &live_font)),
        style: &s.font_style,
        fg: k.fg,
        tab,
        rtl: view.rtl,
        blocks: live_blocks.as_deref(),
        focused: ui.memory(|m| m.has_focus(id)),
    };
    let mut reveal = if view.reveal_caret {
        Some(screen_locate(
            &lay,
            doc,
            doc.sel.caret,
            tab,
            view.rtl,
            false,
        ))
    } else {
        None
    };
    view.reveal_caret = false;
    // Where the caret is that is brought into view. The text is scrolled that
    // far now, also when its line was never drawn
    let reveal_x = reveal.map(|(row, col)| {
        let line = lay.line_of_row(row).0;
        match advances {
            Some(a) => {
                let runs = highlight(doc, line, line + 1, &|line| {
                    // (what is around the caret)
                    let at = doc.sel.caret.saturating_sub(doc.line_start(line));
                    at.saturating_sub(LONG_ROW)..at + LONG_ROW
                });
                let runs = runs.first().map_or(&[][..], |r| &r[..]);
                let row_of = rows_look.row(doc, &lay, row, runs, (0.0, room), None);
                row_of.x(doc, line, col, (a, tab))
            }
            None => {
                // (that of the text in the document's own font)
                let own = view.live_md.as_ref().zip(face.as_ref());
                own.map_or(col as f32, |(l, f)| l.source_x(doc, doc.sel.caret, tab, f))
                    * live_band
                        .filter(|b| b.row == row)
                        .map_or(char_w, |b| char_w * b.scale)
            }
        }
    });
    if let Some((row, col)) = reveal.filter(|_| !lay.is_wrapped()) {
        let line = lay.line_of_row(row).0;
        view.max_cols = view.max_cols.max(col);
        view.widen(line, reveal_x.unwrap_or(0.0));
    }
    if let Some(p) = proposal.as_ref().filter(|_| !lay.is_wrapped()) {
        view.max_cols = view.max_cols.max(p.cols);
        view.max_x = view.max_x.max(p.cols as f32 * char_w);
    }
    let content_w = if lay.is_wrapped() {
        0.0 // fits the window: no horizontal scrolling
    } else {
        let widest = match advances {
            Some(_) => view.max_x,
            None => view.max_cols as f32 * char_w,
        };
        text_left + widest + 8.0 * ch + side_w
    };
    let scroll_to = view.scroll_to_line.take().map(|l| lay.row_of_line(l));
    // Sticky scroll: the caret is not brought under the lines that will be
    // pinned over it
    let sticky_levels = view
        .folds
        .as_ref()
        .map(|f| f.2.clone())
        .filter(|_| s.sticky_scroll);
    let sticky_max = crate::sticky::limit((outer.height() / row_h) as usize);
    let sticky_h = match (&sticky_levels, reveal) {
        (Some(levels), Some(_)) => {
            let line = doc.line_of(doc.sel.caret);
            let around = crate::sticky::blocks_around(doc, levels, line, &s.lang_pairs, tab);
            let above = around.iter().filter(|b| b.line < line).count();
            above.min(sticky_max) as f32 * row_h
        }
        _ => 0.0,
    };
    // nor under the inline Find bar
    let covered = |scrolled: f32| {
        let x = text_left + reveal_x.unwrap_or(0.0) - scrolled;
        find_room > 0.0 && x > outer.width() - side_w - view.find_cover.x - 2.0 * ch
    };

    let area = if lay.is_wrapped() {
        ScrollArea::vertical()
    } else {
        ScrollArea::both()
    };
    // Without an animation egui moves to a place only after it has laid the
    // next frame out. A key in that frame asks for the same way again, and
    // the text runs past the caret by as much, then back, for as long as each
    // frame has a key. Told here, it moves at once.
    // (nor while the lines on the way are not wrapped yet: the place moves)
    let glides =
        ui.style().scroll_animation != egui::style::ScrollAnimation::none() && !lay.is_guessed();
    let mut area = area
        .id_salt(id)
        .auto_shrink([false, false])
        .animated(glides)
        // the wheel is taken below, before the text is drawn
        .scroll_source(egui::scroll_area::ScrollSource {
            mouse_wheel: false,
            ..Default::default()
        });
    let area_id = ui.make_persistent_id(egui::IdSalt::new(id));
    let was = egui::scroll_area::State::load(ui.ctx(), area_id)
        .map_or(egui::Vec2::ZERO, |s| s.unclamped_offset());
    // what is seen of the text, as far as is known before it is drawn
    let page = match view.page {
        (of, page) if of == outer.size() => page,
        _ => outer.size(),
    };
    let mut to = was;
    // others changed lines above the first one shown (crate::collab): the
    // text on screen stays where it is
    let shift = std::mem::take(&mut view.shift_lines);
    let follow = view.follow_line.take().map(|l| lay.row_of_line(l));
    if let Some(row) = view.map.scroll_to.take() {
        to.y = above + row * row_h;
    } else if let Some(row) = follow {
        to.y = above + row as f32 * row_h;
    } else if added != 0 {
        // (counted from where this frame would be, not from the last one)
        to.y = above + view.top_row * row_h + moved + shift as f32 * row_h;
    } else if moved != 0.0 || shift != 0 && scroll_to.is_none() {
        to.y = view.scroll_top + moved + shift as f32 * row_h;
    }
    if let Some(left) = view.scroll_to_left.take().filter(|_| !lay.is_wrapped()) {
        to.x = left * ch;
    }
    // the two sides of a comparison scroll together
    if let Some(c) = &mut view.compare {
        let (place, next) = (c.scroll_to.take(), c.next.take());
        c.followed = place.is_some();
        // (a side that goes along does not go back to its caret)
        reveal = reveal.filter(|_| place.is_none());
        to = place.or(next).unwrap_or(to);
        c.before = was;
    }
    let told = to;
    // a place that is told is where the text is at once
    if to.y != was.y {
        view.glide = None;
    }
    let mut glide = None;
    if ui.rect_contains_pointer(outer) && ui.is_enabled() {
        let shown = vec2(view.text_cols as f32, (page.y / row_h).floor().max(1.0));
        let axes = [!lay.is_wrapped(), true];
        let steps = crate::scrolling::take(ui, axes, vec2(ch, row_h), shown);
        to.x += steps.by.x * ch;
        if steps.by.x != 0.0 && steps.notches {
            to.x = crate::scrolling::whole(to.x, ch);
        }
        if steps.by.y != 0.0 {
            let from = view.glide.take().unwrap_or(to.y);
            let there = from + steps.by.y * row_h;
            if glides && steps.notches {
                glide = Some(there);
            } else {
                to.y = there;
            }
        }
    }
    if let Some((row, _)) = reveal {
        let tall = match live_band.filter(|b| b.row == row) {
            Some(b) => b.dy + row_h * b.scale,
            None => row_h,
        };
        // sideways
        if !lay.is_wrapped() {
            let x = text_left + reveal_x.unwrap_or(0.0);
            let left = if x - 4.0 * ch < to.x + gutter_w {
                x - text_left - 4.0 * ch
            } else {
                x - 4.0 * ch
            };
            let right = x + 4.0 * ch + side_w;
            to.x = crate::scrolling::into_view(to.x, page.x, left.max(0.0), right);
        }
        // (not while the pointer selects: the text would run away under it)
        let centred = s.typewriter && view.drag.is_none();
        if scroll_to.is_none() {
            let from = crate::scrolling::whole(view.glide.unwrap_or(to.y), row_h);
            let rows = (page.y / row_h).floor().max(1.0) * row_h;
            let top = above + row as f32 * row_h;
            let bottom = top + (tall / row_h - 0.01).ceil() * row_h;
            let there = if centred {
                gap + row as f32 * row_h
            } else {
                let bar = if covered(to.x) { find_room } else { 0.0 };
                let top = (top - sticky_h.max(bar)).max(0.0);
                crate::scrolling::into_view(from, rows, top, bottom)
            };
            if there != from {
                glide = Some(there);
            }
        }
    }
    if let Some(row) = scroll_to {
        glide = Some(above + row as f32 * row_h);
    }
    // no further than the text goes: egui would draw one frame there
    let end = vec2((content_w - page.x).max(0.0), end_at(page.y.max(row_h)));
    if let Some(there) = glide {
        let there = there.clamp(0.0, end.y);
        if glides {
            view.glide = Some(there);
        } else {
            view.glide = None;
            to.y = there;
        }
    }
    if let Some(c) = view.compare.as_mut().filter(|_| to != told) {
        // both sides at once, in the next frame
        c.next = Some(vec2(to.x.clamp(0.0, end.x), to.y.clamp(0.0, end.y)));
        to = told;
        ui.ctx().request_repaint();
    }
    if to.x != was.x {
        area = area.horizontal_scroll_offset(to.x.clamp(0.0, end.x));
    }
    if to.y != was.y {
        area = area.vertical_scroll_offset(to.y.clamp(0.0, end.y));
    }
    if pf.zen {
        area = area.scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    }
    let shown = area.show_viewport(ui, |ui, viewport| {
        ui.set_min_size(vec2(
            content_w.max(viewport.width()),
            viewport.height() + end_at(viewport.height()),
        ));
        // on its way to a row with smooth scrolling, unless a finger or the
        // scroll bar takes it elsewhere
        let mut to_glide = 0.0;
        if let Some(there) = view.glide {
            to_glide = viewport.top() - there;
            let held = ui.input(|i| i.pointer.any_down()) && glide.is_none();
            // (it cannot get there when the text became shorter)
            let stuck = glide.is_none() && viewport.top() == view.scroll_top;
            if held || stuck || (viewport.top() - there).abs() < 1.0 {
                view.glide = None;
            } else if glide.is_some() {
                let by = vec2(0.0, viewport.top() - there);
                ui.scroll_with_delta(by);
            }
        }
        // Whole rows: what is scrolled of a part of one waits until it is
        // more than half of it
        let raw = viewport.top();
        let top = match view.glide {
            Some(_) => raw,
            None => crate::scrolling::whole(raw, row_h),
        };
        let viewport = viewport.translate(vec2(0.0, top - raw));
        view.scroll_top = top;
        if let Some(c) = &mut view.compare {
            c.top = top;
        }
        view.scroll_left = viewport.left() / ch;
        if s.typewriter {
            let row = screen_locate(&lay, doc, doc.sel.caret, tab, view.rtl, false).0;
            let there = gap + row as f32 * row_h;
            view.typewriter.held = (viewport.top() - there).abs() < 1.0;
        }
        let left = ui.min_rect().left();
        let origin = pos2(left, outer.top() - top + above);
        let viewport = viewport.translate(vec2(0.0, -above));
        let mut clip = ui.clip_rect();
        clip.max.x = clip.max.x.min(outer.right() - side_w);
        let corner = view.screen_rect.unwrap_or(outer).min.to_vec2();
        view.text_area = Some(TextArea {
            origin: origin + vec2(text_left, 0.0) - corner,
            cell: vec2(ch, row_h),
            margins: [number_w, mark_w, fold_w, fold_left - number_w - mark_w],
            mirror: (view.rtl).then(|| clip.left() + clip.right() - 2.0 * corner.x),
            tab,
            advances,
        });
        let painter = ui.painter().with_clip_rect(clip);
        // Edit > Text Direction RTL: everything drawn is mirrored at the end,
        // and the pointer is mirrored back here
        let rtl = view.rtl;
        let axis = clip.left() + clip.right();
        let flip = move |p: egui::Pos2| if rtl { pos2(axis - p.x, p.y) } else { p };
        // Live Markdown Editing: the rows that show their source in the
        // document's own font, whose letters are not on the grid
        let flowed: RefCell<HashMap<usize, std::rc::Rc<FlowRow>>> = Default::default();
        let flow_at = |row: usize| flowed.borrow().get(&row).cloned();
        let last_hits = view
            .live_md
            .as_ref()
            .filter(|l| l.face.is_some())
            .map(|l| l.hits.clone());
        let first_shape = ui
            .ctx()
            .graphics(|g| g.get(painter.layer_id()).map_or(0, |l| l.next_idx().0));

        let first = ((viewport.top() / row_h).floor().max(0.0) as usize).min(rows - 1);
        let last = ((viewport.bottom() / row_h).ceil() as usize).min(rows);
        view.visible_lines = (
            lay.line_of_row(first).0,
            lay.line_of_row(last.saturating_sub(1)).0 + 1,
        );
        // Preferences > Editing 1 > Show saved or committed text in partial opacity
        let seen = view.visible_lines.0..view.visible_lines.1;
        let fading = crate::faded_text::Seen::of(view.faded.as_ref(), doc, seen);
        // syntax highlighting of the lines on screen
        // the columns on screen, and some around them
        let seen_x = clip.left() - origin.x - text_left;
        let seen_x = (seen_x, seen_x + clip.width());
        let on_screen = |doc: &Document, line: usize| match advances {
            Some(_) => rows_look.seen(doc, line, seen_x),
            None => {
                let margin = MARGIN_COLS as f32;
                let from = (seen_x.0 / char_w - margin).max(0.0) as usize;
                let to = (seen_x.1 / char_w + margin).max(0.0) as usize;
                (from, to)
            }
        };
        // of a very long line, what is on screen of it (chars)
        let shown = |line: usize| {
            if lay.is_wrapped() {
                let (top, len) = (lay.row_of_line(line), crate::long_line::len(doc, line));
                let segs = lay.row_count(line).max(1);
                let from = first.saturating_sub(top).min(segs - 1);
                let to = (last.saturating_sub(top).max(1) - 1).min(segs - 1);
                lay.segment(line, from, len).0..lay.segment(line, to, len).1
            } else {
                let at = |col| crate::long_line::offset_at(doc, line, col, tab);
                let seen = on_screen(doc, line);
                at(seen.0)..at(seen.1)
            }
        };
        let mut colored = highlight(doc, view.visible_lines.0, view.visible_lines.1, &shown);
        let first_line = view.visible_lines.0;
        let view_first = first_line;
        view.map.pos = crate::minimap::ScrollPos {
            row: viewport.top().max(0.0) / row_h,
            page: outer.height() / row_h,
            max: ((end_at(ui.clip_rect().height()) - above) / row_h).max(0.0),
        };
        // the miniature here and the one in the Document Map panel
        let map_rect = Rect::from_min_max(
            pos2(outer.right() - side_w, outer.top()),
            pos2(outer.right() - strip_w, outer.bottom()),
        );
        let ppp = ui.ctx().pixels_per_point();
        let panel_h = view.map.panel_height.take();
        for area in [
            (map_w > 0.0).then_some(map_rect),
            panel_h.map(|h| Rect::from_min_size(pos2(0.0, 0.0), vec2(1.0, h))),
        ]
        .into_iter()
        .flatten()
        {
            let map = &mut view.map;
            map.cache.busy = view.busy;
            map.cache.refresh(doc, tab, view.visible_lines, &colored);
            let geo = crate::minimap::Geometry::new(area, map.pos, ppp);
            map.cache.fill(doc, tab, &lay, geo.rows(&lay), highlight);
        }
        // rainbow brackets: each bracket in the colour of its depth
        if s.rainbow && doc.len_chars() <= crate::brackets::MAX_CHARS {
            let (a, b) = view.visible_lines;
            let lines = view.rainbow.lines(doc, &s.lang_pairs, a, b);
            if lines.is_none() {
                ui.ctx().request_repaint();
            }
            let lines = lines.unwrap_or_default();
            colored.resize(lines.len().max(colored.len()), Vec::new());
            let colours = crate::brackets::palette(k.bg);
            for (runs, brackets) in colored.iter_mut().zip(&lines) {
                crate::brackets::paint(runs, brackets, &colours, k.bad_brace);
            }
        }
        if let (Some(face), Some(live)) = (&face, &view.live_md) {
            let by = Flow {
                doc,
                lay: &lay,
                blocks: &live.blocks,
                raw: &live_raw,
                face,
                gap: composing_gap(doc, view, &lay, tab, had_focus),
                tab,
                s,
                fading: &fading,
            };
            let mut line = view.visible_lines.0;
            while line < view.visible_lines.1 {
                let runs = colored.get(line - first_line).map_or(&[][..], |r| &r[..]);
                let scale = live_band
                    .filter(|b| b.line == line)
                    .map_or(1.0, |b| b.scale);
                let made = by.rows(ui, line, runs, scale, first..last);
                for (row, f) in made {
                    let wide = f.end() / (char_w * scale);
                    view.max_cols = view.max_cols.max(f.indent + wide.ceil() as usize);
                    flowed.borrow_mut().insert(row, std::rc::Rc::new(f));
                }
                line += 1;
            }
        }
        let row_at = |p: egui::Pos2| ((p.y - origin.y) / row_h).floor().max(0.0) as usize;
        // the rows laid out in this frame, in a font that is not monospaced
        let laid_out: RefCell<HashMap<usize, Arc<Row>>> = Default::default();
        let row_of = |doc: &Document, row: usize, gap: Option<proportional::Gap>| {
            if let Some(r) = laid_out.borrow().get(&row) {
                return r.clone();
            }
            let line = lay.line_of_row(row).0;
            let runs = line.checked_sub(view_first).and_then(|i| colored.get(i));
            let runs = runs.map_or(&[][..], |r| &r[..]);
            let r = Arc::new(rows_look.row(doc, &lay, row, runs, seen_x, gap));
            laid_out.borrow_mut().insert(row, r.clone());
            r
        };
        // where a column of a row is, from the left of the text
        let x_at = |doc: &Document, row: usize, col: usize| match advances {
            Some(a) => {
                let line = lay.line_of_row(row).0;
                row_of(doc, row, None).x(doc, line, col, (a, tab))
            }
            None => {
                if let Some(f) = flow_at(row) {
                    return f.indent as f32 * char_w + f.x(col.saturating_sub(f.indent));
                }
                let scale = live_band.filter(|b| b.row == row).map_or(1.0, |b| b.scale);
                col as f32 * (char_w * scale)
            }
        };
        // the column of a row whose left edge is nearest to `p`
        let nearest = |p: egui::Pos2, doc: &Document| {
            let row = row_at(p).min(rows - 1);
            let line = lay.line_of_row(row).0;
            // (it is as high as two)
            let row = live_band.filter(|b| b.line == line).map_or(row, |b| b.row);
            let x = p.x - origin.x - text_left;
            if let Some(f) = flow_at(row) {
                return f.indent + f.column_at(x - f.indent as f32 * char_w);
            }
            let col = match advances {
                Some(a) if x > 0.0 => row_of(doc, row, None).col(doc, line, x, (a, tab)),
                Some(_) => 0.0,
                None => {
                    x / live_band
                        .filter(|b| b.line == line)
                        .map_or(char_w, |b| char_w * b.scale)
                }
            };
            (col + 0.5).floor().max(0.0) as usize
        };
        // line and visual column under the pointer, past the line's end
        // too (where a column selection may reach)
        let cell = |p: egui::Pos2, doc: &Document| -> (usize, usize) {
            let (line, seg) = lay.line_of_row(row_at(p).min(rows - 1));
            let (s0, _) = lay.segment(line, seg, crate::long_line::len(doc, line));
            let col = nearest(p, doc);
            (
                line,
                crate::long_line::col(doc, line, s0, tab)
                    + col.saturating_sub(lay.indent(line, seg)),
            )
        };

        // ---- mouse -------------------------------------------------------
        let sense = if view.touch {
            // the scroll area takes the drag
            Sense::click()
        } else {
            Sense::click_and_drag()
        };
        let resp = ui.interact(clip, id, sense);
        if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.any_pressed()) {
            view.popups.cancel();
        }
        // the button went down on the text, in a quick click also up again
        // (a finger may be about to scroll: a tap counts when it ends)
        let pressed = !view.touch
            && (resp.is_pointer_button_down_on() || resp.clicked())
            && ui.input(|i| i.pointer.primary_pressed());
        let ended = resp.clicked() || resp.drag_stopped();
        if let Some(press) = &mut view.press {
            press.down &= !pressed && (resp.is_pointer_button_down_on() || ended);
        }
        // a press that moved the caret is about the text until it ends,
        // whatever is under the pointer by then
        let held = view.press.filter(|p| p.down);
        // View > Live Markdown Editing: the lines drawn rendered last frame
        let live_hits = view.live_md.as_ref().map(|l| l.hits.clone());
        let hit = |p: egui::Pos2, doc: &Document| -> usize {
            if let Some(pos) = live_hits
                .as_ref()
                .and_then(|h| crate::live_markdown::pos_at(h, doc, p - origin.to_vec2()))
            {
                return pos;
            }
            screen_pos_at(&lay, doc, row_at(p), nearest(p, doc), tab, rtl)
        };
        let in_margin = |p: egui::Pos2| p.x < clip.left() + gutter_w;
        let hover = resp.hover_pos().map(flip);
        // what the colour beside the line says (Test Explorer)
        let covered = hover
            .filter(|p| {
                let x = p.x - clip.left();
                x >= cover_left && x < cover_left + cover_w
            })
            .map(|p| lay.line_of_row(row_at(p).min(rows - 1)).0)
            .and_then(|l| coverage.as_ref()?.get(&l).copied());
        if let Some(c) = covered {
            resp.clone().on_hover_text_at_pointer(c.describe());
        }
        // the row under a cell's output that shows the rest of it
        let note_room = view.note_room;
        let notes = view.plugin.clone();
        let toggle_at = |p: egui::Pos2| -> Option<usize> {
            let row = row_at(p);
            if rtl || in_margin(p) || row >= rows || !lay.is_note_row(row) {
                return None;
            }
            let line = lay.line_of_row(row).0;
            let a = notes.as_ref()?.annotations.get(&line)?;
            let at = lay.row_of_line(line) + lay.row_count(line) + a.row_at(a.toggle?, note_room);
            (at == row).then_some(line)
        };
        let note_toggle = resp
            .interact_pointer_pos()
            .filter(|_| held.is_none())
            .map(flip)
            .and_then(toggle_at);
        if hover.is_some_and(|p| !in_margin(p)) {
            let ctrl = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
            let clickable = live_hits.as_ref().zip(hover).is_some_and(|(h, p)| {
                crate::live_markdown::hover_clickable(h, doc, p - origin.to_vec2(), ctrl)
            }) || hover.and_then(toggle_at).is_some();
            ui.ctx().set_cursor_icon(if clickable {
                egui::CursorIcon::PointingHand
            } else {
                egui::CursorIcon::Text
            });
        }
        // a task box ticks, and Ctrl+click opens a link, on a rendered line
        // (the press leaves the caret where it is, so the line stays
        // rendered until the click)
        let live_click = resp
            .interact_pointer_pos()
            .map(flip)
            .filter(|p| held.is_none() && !in_margin(*p))
            .zip(live_hits.as_ref())
            .and_then(|(p, h)| {
                let ctrl = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
                crate::live_markdown::click_at(h, doc, p - origin.to_vec2(), ctrl)
            });
        let margin_click = resp
            .interact_pointer_pos()
            .map(flip)
            .filter(|p| held.is_none() && in_margin(*p));
        if note_toggle.is_some() {
            // the caret stays where it is
            if resp.clicked() {
                view.note_clicked = note_toggle;
            }
        } else if let Some(click) = live_click.as_ref().filter(|_| resp.clicked()) {
            match *click {
                crate::live_markdown::Click::Link(ref url)
                    if crate::live_markdown::is_time(url) =>
                {
                    if let Some(l) = view.live_md.as_mut() {
                        l.play = Some(url.clone());
                    }
                }
                crate::live_markdown::Click::Link(ref url) => {
                    crate::netpath::open_link(ui.ctx(), url);
                }
                crate::live_markdown::Click::Note(pos) => view.wiki_clicked = Some(pos),
                crate::live_markdown::Click::Copy(pos) => {
                    let line = doc.line_of(pos);
                    let code = view.live_md.as_ref().and_then(|l| {
                        let (a, b) = l.blocks.code_around(line)?;
                        let closed = l.blocks.kind(b) == crate::live_markdown::Kind::FenceClose;
                        let end = if closed { b.max(a + 1) - 1 } else { b };
                        (end > a).then(|| doc.slice(doc.line_start(a + 1), doc.line_end(end)))
                    });
                    ui.ctx().copy_text(code.unwrap_or_default());
                }
                crate::live_markdown::Click::Task(pos) => {
                    if !view.read_only {
                        crate::todo::tick_in(doc, pos);
                    }
                }
            }
        } else if live_click.is_some() {
            // pressed on a task box or link: wait for the click
        } else if let Some(p) = margin_click {
            let line = lay.line_of_row(row_at(p).min(rows - 1)).0;
            if resp.clicked() && fold_w > 0.0 && p.x >= clip.left() + fold_left {
                // the fold margin: a click on a header folds or unfolds it,
                // one next to hidden lines shows them
                if !doc.show_hidden_near(line)
                    && view.folds.as_ref().is_some_and(|f| f.2.is_header(line))
                {
                    let folded = doc.is_folded(line);
                    doc.set_folded(line, !folded);
                }
            } else if resp.clicked()
                && run_w > 0.0
                && p.x >= clip.left() + run_left
                && (run_marks.as_ref().is_some_and(|m| m.contains(&line))
                    || test_marks.as_ref().is_some_and(|m| m.contains_key(&line)))
            {
                // the ▶ of a test or main function runs it
                view.runnable_clicked = Some(line);
            } else if resp.clicked()
                && p.x < clip.left() + number_w + mark_w
                && (ui.input(|i| i.modifiers.alt)
                    || (view.breakpoint_margin && (mark_w == 0.0 || p.x >= clip.left() + number_w)))
            {
                // the debugger's breakpoints: Alt+click in the line number
                // or bookmark margin, or a click there while the Debugger
                // is open; Shift edits the breakpoint
                view.breakpoint_clicked = Some((line, ui.input(|i| i.modifiers.shift)));
            } else if resp.clicked()
                && p.x >= clip.left() + number_w
                && p.x < clip.left() + number_w + mark_w
            {
                // a click in the bookmark margin toggles the line's bookmark
                doc.toggle_bookmark(line);
            }
        } else if let Some(p) = resp.interact_pointer_pos().map(flip) {
            let m = ui.input(|i| i.modifiers);
            let ctrl = m.command || m.ctrl;
            // Ctrl+click and Ctrl+drag add selections (Multi-Editing)
            let multi = s.multi_editing && ctrl && !m.alt && !view.touch;
            // which click of a row this one is, by its release
            let clicks = match () {
                _ if resp.triple_clicked() => 3,
                _ if resp.double_clicked() => 2,
                _ => u8::from(resp.clicked()),
            };
            let text_origin = origin;
            let link = |doc: &Document, view: &ViewState, pos: usize| {
                (view.wiki_links && crate::wiki::link_at(doc, pos).is_some())
                    || link_at(doc, pos, pf.links).is_some()
            };
            // where to act in this frame, and as which click
            let mut act = None;
            if pressed {
                let at = ui
                    .input(|i| i.pointer.press_origin())
                    .map(flip)
                    .unwrap_or(p);
                let time = ui.input(|i| i.time);
                let (delay, dist) = ui.ctx().options(|o| {
                    let o = &o.input_options;
                    (o.max_double_click_delay, o.max_click_dist)
                });
                let count = Press::count(view.press, at, time, delay, dist).max(clicks);
                let origin = match view.press {
                    Some(first) if s.typewriter && count > 1 => first.origin,
                    _ => text_origin,
                };
                let moved = text_origin - origin;
                let pos = hit(at + moved, doc);
                // a press in the selection may drag its text (unless
                // Preferences > Editing 1 disables it), one on a caret may
                // take it away and a double click on a link opens it
                let waits = match count {
                    1 if multi => doc
                        .selections()
                        .iter()
                        .any(|s| s.is_empty() && s.caret == pos),
                    1 => drags_text(doc, view, pos, m.alt || m.shift, pf.no_drag_drop),
                    2 => !multi && link(doc, view, pos),
                    _ => false,
                };
                view.press = Some(Press {
                    time,
                    at,
                    count,
                    down: true,
                    waits,
                    unit: (pos, pos),
                    origin,
                    // (where the text is once it has come to rest)
                    moved: match count {
                        1 => egui::Vec2::ZERO,
                        _ => moved + vec2(0.0, to_glide),
                    },
                });
                if !waits || !resp.is_pointer_button_down_on() {
                    act = Some((at, count));
                }
            } else if clicks > 0 {
                act = match held {
                    Some(h) if h.waits || clicks > h.count => Some((h.at, clicks.max(h.count))),
                    Some(_) => None,
                    None => Some((p, clicks)),
                };
                if view.touch {
                    // (a tap is told here for the first time)
                    let first = view.press.filter(|_| s.typewriter && clicks > 1);
                    let origin = first.map_or(text_origin, |f| f.origin);
                    let moved = text_origin - origin;
                    let pos = hit(p + moved, doc);
                    view.press = Some(Press {
                        time: ui.input(|i| i.time),
                        at: p,
                        count: clicks,
                        down: false,
                        waits: false,
                        unit: (pos, pos),
                        origin,
                        moved,
                    });
                }
            } else if resp.drag_started() && held.is_none_or(|h| h.waits) {
                // a drag starts where the button went down
                let at = ui.input(|i| i.pointer.press_origin()).map(flip);
                act = Some((held.map(|h| h.at).or(at).unwrap_or(p), 1));
            }
            if view.touch && resp.long_touched() {
                let (a, b) = doc.word_at(hit(p, doc));
                doc.select(a, b);
                view.rect = None;
            } else if let Some((at, count)) = act {
                let pos = match view.press {
                    // (the text may still be on its way to the middle)
                    Some(press) if s.typewriter && count > 1 => press.unit.0,
                    _ => hit(at, doc),
                };
                view.desired_col = None;
                view.lsp.close_completion();
                let mut unit = (pos, pos);
                if count == 3 {
                    unit = line_with_end(doc, pos);
                    doc.select(unit.0, unit.1);
                    view.rect = None;
                    view.drag = Some(DragMode::Line);
                } else if count == 2
                    && ctrl
                    && !m.alt
                    && !m.shift
                    && delimited_select(doc, view, pos, s)
                {
                    // Ctrl+double click: between the delimiters of
                    // Preferences > Delimiter
                    unit = (doc.sel.start(), doc.sel.end());
                    view.drag = Some(DragMode::Word);
                } else if count == 2
                    && !multi
                    && view.wiki_links
                    && crate::wiki::link_at(doc, pos).is_some()
                {
                    // a double-click on a [[link]] opens the note
                    view.wiki_clicked = Some(pos);
                } else if let Some(url) = (count == 2 && !multi)
                    .then(|| link_at(doc, pos, pf.links))
                    .flatten()
                {
                    // a double-click on a link opens it
                    crate::netpath::open_link(ui.ctx(), &url);
                } else if count == 2 {
                    let (a, b) = doc.word_at(pos);
                    unit = (a, b);
                    if multi {
                        // the word takes the place of the caret the first
                        // click added
                        let others = doc.extra.clone();
                        doc.set_selections(
                            Selection {
                                anchor: a,
                                caret: b,
                            },
                            others,
                        );
                        view.drag = Some(DragMode::Add);
                    } else {
                        doc.select(a, b);
                        view.rect = None;
                        view.drag = Some(DragMode::Word);
                    }
                } else if resp.drag_started()
                    && !multi
                    && drags_text(doc, view, pos, m.alt || m.shift, pf.no_drag_drop)
                {
                    // a drag that starts in the selection drags its text
                    view.drag = Some(DragMode::Move);
                    view.drop_at = Some(pos);
                } else if m.alt && !view.touch {
                    // Alt+click/drag: a column selection; Alt+Shift+click
                    // stretches the one there is
                    let corner = cell(at, doc);
                    let anchor = if m.shift {
                        view.rect
                            .map(|r| r.anchor)
                            .unwrap_or_else(|| line_col(doc, doc.sel.anchor, tab))
                    } else {
                        corner
                    };
                    let r = RectSel {
                        anchor,
                        caret: corner,
                    };
                    view.rect = Some(r);
                    apply_rect(doc, &r, tab);
                    view.drag = Some(DragMode::Column);
                } else if multi {
                    view.rect = None;
                    // a Ctrl+click on a caret takes it away
                    if resp.drag_started() || !doc.drop_selection_at(pos) {
                        doc.add_selection(Selection {
                            anchor: pos,
                            caret: pos,
                        });
                        view.drag = Some(DragMode::Add);
                    }
                } else {
                    view.rect = None;
                    doc.set_caret(pos, m.shift);
                    view.drag = Some(DragMode::Stream);
                    // Enable virtual space: a click past the end of a
                    // line puts the caret there
                    if pf.virtual_space && !m.shift {
                        let (_, col) = cell(at, doc);
                        let end = line_col(doc, pos, tab).1;
                        let at_end = pos == doc.line_end(doc.line_of(pos));
                        view.virtual_space = (at_end && col > end).then(|| (pos, col - end));
                    }
                }
                if let Some(press) = &mut view.press {
                    press.waits = false;
                    press.unit = unit;
                }
            }
            // Ctrl+click goes to the definition, as in zedex, when it does
            // not add a caret
            if clicks == 1 && ctrl && !m.alt && !s.multi_editing {
                view.lsp.definition_at = Some(doc.sel.caret);
            }
            // a click on an import that is not installed offers to install it
            if clicks == 1 && m.is_none() && doc.sel.is_empty() {
                let pos = doc.sel.caret;
                let mut missing = view.lsp.packages.shown();
                if missing.any(|s| s.start <= pos && pos < s.end) {
                    let at = resp.interact_pointer_pos();
                    view.lsp.package_clicked = at.map(|p| (pos, p));
                }
            }
            // a button held down without moving selects nothing
            if resp.dragged() && view.press.is_none_or(|h| !h.down || h.at != p) {
                let at = p + view.press.map_or(egui::Vec2::ZERO, |h| h.moved);
                let pos = hit(at, doc);
                let unit = view.press.map_or((pos, pos), |h| h.unit);
                let before = doc.sel.caret;
                match (view.drag, view.rect) {
                    (Some(DragMode::Column), Some(mut r)) => {
                        r.caret = cell(at, doc);
                        view.rect = Some(r);
                        apply_rect(doc, &r, tab);
                    }
                    (Some(DragMode::Move), _) => view.drop_at = Some(pos),
                    (Some(DragMode::Add), _) => {
                        let main = Selection {
                            anchor: doc.sel.anchor,
                            caret: pos,
                        };
                        let others = doc.extra.clone();
                        doc.set_selections(main, others);
                    }
                    (Some(mode @ (DragMode::Word | DragMode::Line)), _) => {
                        let (a, b) = match mode {
                            DragMode::Word => doc.word_at(pos),
                            _ => line_with_end(doc, pos),
                        };
                        if pos < unit.0 {
                            doc.select(unit.1, a);
                        } else if pos > unit.1 {
                            doc.select(unit.0, b);
                        } else {
                            doc.select(unit.0, unit.1);
                        }
                    }
                    _ => doc.set_caret(pos, true),
                }
                view.desired_col = None;
                if p.y < clip.top() || p.y > clip.bottom() {
                    view.reveal_caret = true;
                    if doc.sel.caret != before {
                        // (goes on while the pointer stays there)
                        ui.ctx().request_repaint();
                    }
                }
            }
        }
        if resp.drag_stopped() && view.drag == Some(DragMode::Move) {
            if let Some(to) = view.drop_at.take() {
                let m = ui.input(|i| i.modifiers);
                drop_selection(doc, to, m.ctrl || m.command);
            }
        }
        if ended && !resp.is_pointer_button_down_on() {
            // Typewriter Mode: where the caret was put goes to the middle as
            // the button comes up (while it is down, the text would run away
            // under a pointer that selects)
            if view.drag.take().is_some() && s.typewriter {
                view.reveal_caret = true;
                ui.ctx().request_repaint();
            }
            if let Some(press) = &mut view.press {
                press.down = false;
            }
        }
        // a right click outside the selection moves the caret there,
        // unless Preferences > Editing 1 keeps the selection
        if resp.secondary_clicked() && !pf.right_click_keeps_selection {
            if let Some(at) = resp
                .interact_pointer_pos()
                .map(flip)
                .filter(|p| !in_margin(*p))
            {
                let pos = hit(at, doc);
                let inside = doc
                    .selections()
                    .iter()
                    .any(|s| !s.is_empty() && s.start() <= pos && pos <= s.end());
                if !inside {
                    view.rect = None;
                    doc.set_caret(pos, false);
                }
            }
        }
        // the misspelt word right-clicked: its suggestions head the menu
        if resp.secondary_clicked() || resp.long_touched() {
            let at = resp
                .interact_pointer_pos()
                .map(flip)
                .filter(|p| !in_margin(*p))
                .map(|p| hit(p, doc));
            view.spell.context = at.and_then(|p| view.spell.word_at(doc, p));
            view.grammar.context = at.and_then(|p| view.grammar.issue_at(doc, p));
            view.deceptive.context = at.and_then(|p| view.deceptive.mark_at(doc, p));
        }
        let word = view.spell.context.clone();
        let issue = view.grammar.context.clone();
        let deceptive = view.deceptive.context.clone();
        resp.scroll_context_menu(|ui| {
            let under = crate::grammar::Under {
                word: word.as_ref(),
                issue: issue.as_ref(),
                deceptive: deceptive.as_ref(),
            };
            context_menu(ui, under)
        });
        if pressed || resp.clicked() || resp.drag_started() || resp.long_touched() {
            ui.memory_mut(|m| m.request_focus(id));
        }
        // screen readers: what they ask (moving the caret, typing), then
        // the text and the selection
        for request in crate::a11y::editor_requests(ui.ctx(), id, doc) {
            match request {
                crate::a11y::EditorRequest::Select { anchor, caret } => {
                    view.rect = None;
                    doc.select(anchor, caret);
                    view.reveal_caret |= s.typewriter;
                    ui.memory_mut(|m| m.request_focus(id));
                }
                crate::a11y::EditorRequest::Replace(text) if !view.read_only => {
                    view.rect = None;
                    doc.type_text(&text);
                }
                crate::a11y::EditorRequest::Replace(_) => {}
                crate::a11y::EditorRequest::Show { line } => {
                    let (a, b) = view.visible_lines;
                    if !(a..b).contains(&line) {
                        view.scroll_to_line = Some(line.saturating_sub((b - a) / 2));
                        ui.ctx().request_repaint();
                    }
                }
            }
        }
        let focused = ui.memory(|m| m.has_focus(id));
        let marks = crate::a11y::enabled(ui.ctx()).then(|| {
            let (a, b) = view.visible_lines;
            crate::line_notes::marks(view, doc, a..b)
        });
        crate::a11y::editor(
            ui,
            &resp,
            doc,
            view.visible_lines,
            &crate::a11y_text::Place {
                lay: &lay,
                origin: pos2(origin.x + text_left, origin.y),
                row_h,
                col_w: char_w,
                tab,
                advances,
                marks: marks.as_ref(),
            },
            view.headings.as_deref(),
            view.read_only,
        );
        // the clicks above may have moved the carets, or the text
        laid_out.borrow_mut().clear();
        let doc = &mut *doc;
        // where a column of a row is on screen, and how large its cell is
        let place_of = |doc: &Document, row: usize, col: usize| -> (egui::Pos2, f32, f32) {
            let x = x_at(doc, row, col);
            let w = x_at(doc, row, col + 1) - x;
            let (dy, h) = match live_band.filter(|b| b.row == row) {
                Some(b) => (b.dy, row_h * b.scale),
                None => (0.0, row_h),
            };
            let at = pos2(origin.x + text_left + x, origin.y + row as f32 * row_h + dy);
            (at, w, h)
        };
        let caret = doc.sel.caret;
        let caret_line = doc.line_of(caret);
        // the selected ranges in document order, for painting
        let ranges: Vec<(usize, usize)> = doc
            .selections_in_order()
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| (s.start(), s.end()))
            // (the colours of a change to it stand for it)
            .filter(|s| proposal.as_ref().is_none_or(|p| p.selection != *s))
            .collect();
        // a column selection is painted as a block, past line ends too
        let rect = view.rect.map(|r| (r.lines(), r.cols()));

        // ---- text, row by row --------------------------------------------
        let bookmarks = doc.bookmark_lines();
        let marks: Vec<(u8, usize, usize)> = if doc.has_marks() {
            let (lo, hi) = (
                doc.line_start(lay.line_of_row(first).0),
                doc.line_full_end(lay.line_of_row(last.saturating_sub(1).max(first)).0),
            );
            doc.marks_in(lo, hi + 1)
                .into_iter()
                .chain(view.extra_marks.iter().copied())
                .filter(|m| m.2 > lo && m.1 <= hi)
                .collect()
        } else {
            view.extra_marks.clone()
        };
        let plugin = view.plugin.clone();
        // the visible ranges NotepadEX plugins decorated
        let decorated: Vec<&RangeLook> = {
            let lo = doc.line_start(lay.line_of_row(first).0);
            let hi = doc.line_full_end(lay.line_of_row(last.saturating_sub(1).max(first)).0);
            let all = plugin.iter().flat_map(|p| &p.ranges);
            all.filter(|d| d.end > lo && d.start < hi).collect()
        };
        // the tip of the one under the pointer
        let pointer_on_text = resp.hover_pos().filter(|p| clip.contains(*p));
        let mut decor_tip: Option<std::sync::Arc<str>> = None;
        let plugin_line = |line: usize| plugin.as_ref().and_then(|p| p.lines.get(&line).copied());
        let mut guides = egui::Mesh::default();
        let ws = Stroke::new(1.0, k.whitespace);
        // rows that start a line: they get its number and bookmark
        let mut numbered: Vec<(f32, usize)> = Vec::new();
        // the lines on screen, each with where its rows are: the margin's
        // bars run along all of them, also when the first is scrolled away
        let mut barred: Vec<(egui::Rangef, usize)> = Vec::new();
        // Change History: changed lines, true once saved
        let changed = doc.changed_lines_in(view.visible_lines.0..view.visible_lines.1);
        let history_colour = |saved: bool| {
            if saved {
                Color32::from_rgb(0x00, 0xA0, 0x00)
            } else {
                Color32::from_rgb(0xFF, 0x80, 0x00)
            }
        };
        // the rows of the caret's line, for the Frame indicator
        let mut caret_rows: Option<Rect> = None;
        let edge_bg = pf.edge_background_column().map(usize::from);
        let mut row = first;
        // a change that is offered: how its new lines are written, and the
        // margin it colours
        let new_look = crate::proposal::Look {
            row_h,
            lead,
            font: font.clone(),
            ink: k.fg,
        };
        let new_margin = egui::Rangef::new(clip.left(), clip.left() + gutter_w);
        if let Some(p) = proposal.as_ref().filter(|p| !p.above.is_empty()) {
            let at = pos2(origin.x + text_left, origin.y - put_in);
            p.paint(&painter, &p.above, at, &new_look);
        } else if put_in > 0.0 {
            let gap = Rect::from_min_max(
                pos2(clip.left(), origin.y - put_in),
                pos2(clip.right(), origin.y),
            );
            if let Some(c) = &compared {
                c.paint_gap(&painter, gap, row_h, k.margin_fg);
            }
        }
        // a notebook's cells: the boxes on screen, under their text
        view.cell_spots.clear();
        if let Some(cells) = &cells {
            let clip = Rect::from_min_max(pos2(clip.left() + gutter_w, clip.top()), clip.max);
            let (lo, hi) = view.visible_lines;
            let from = cells.boxes.partition_point(|b| b.last < lo);
            // (the row of a marker is on screen before its box is)
            for b in cells.boxes[from..].iter().take_while(|b| b.first <= hi) {
                if b.last >= doc.len_lines() || lay.row_count(b.first) == 0 {
                    continue;
                }
                let top = lay.row_of_line(b.first) as f32 * row_h;
                let bottom = (lay.row_of_line(b.last) + lay.row_count(b.last)) as f32 * row_h;
                let r = Rect::from_min_max(
                    pos2(
                        origin.x + text_left - crate::repl::fields::EDGE,
                        origin.y + top - 1.0,
                    ),
                    pos2(clip.right() - 4.0 - center, origin.y + bottom + 1.0),
                );
                if r.width() < 8.0 {
                    continue;
                }
                painter.with_clip_rect(clip).rect_filled(r, 4.0, cells.fill);
                view.cell_spots.push(crate::repl::fields::FieldSpot {
                    field: *b,
                    rect: r,
                    clip,
                    row_h,
                    focused,
                });
            }
        }
        // advances of the glyphs not in ASCII, asked of the font once a frame
        let mut glyph_w: std::collections::HashMap<char, f32> = Default::default();
        // widths of the words the font shapes (Arabic, Indic), a frame long
        let mut word_w: std::collections::HashMap<(String, u32, egui::FontFamily), f32> =
            Default::default();
        if !focused {
            view.preedit.clear();
            view.preedit_range = None;
        }
        // Text an input method is composing stands in the line at the
        // caret, as Scintilla shows it: the rest of the caret's row moves
        // right to make room for it (row, caret column, columns it takes)
        let ime_gap = (!view.preedit.is_empty() && !rtl && view.rect.is_none()).then(|| {
            let (row, col) = lay.locate(doc, caret, tab);
            let n = view.preedit.chars().count();
            (
                row,
                col + virtual_cols(doc, view),
                col_of(&view.preedit, n, tab),
            )
        });
        let view_preedit = view.preedit.clone();
        // how wide a text is that is drawn in the line of the caret
        let wide_of = |text: &str| match advances {
            Some(_) => {
                let font = match live_band {
                    Some(b) if b.line == caret_line => &live_font,
                    _ => &font,
                };
                let shown = expand_tabs(0, text, tab);
                let galley = painter.layout_no_wrap(shown, font.clone(), k.fg);
                galley.size().x
            }
            None => 0.0,
        };
        // View > Live Markdown Editing: the lines no caret or selection is
        // on are drawn rendered
        let mut live_drawn: Vec<crate::live_markdown::Hit> = Vec::new();
        // (a click just now moved the carets: their rows are laid out in
        // the next frame, as is what the lines show)
        let live_wrap = (view.wrap_cols, view.fit);
        let live_em = view.live_md.as_ref().map_or(0.0, |l| l.char_em);
        // the block of code the pointer is on: Copy shows on its first line
        let live_code = live_blocks.as_ref().zip(hover).and_then(|(b, p)| {
            b.code_around(lay.line_of_row(row_at(p).min(rows - 1)).0)
                .map(|c| c.0)
        });
        // An AI completion's first line stands at the caret the same way;
        // its other lines are drawn over the lines below (see "ghost")
        let ghost = view
            .ghost
            .clone()
            .filter(|g| focused && !rtl && view.virtual_space.is_none() && g.live(doc, view));
        let ime_gap = ime_gap.or_else(|| {
            let g = ghost.as_ref()?;
            let (row, col) = lay.locate(doc, caret, tab);
            let first_line = g.text.split('\n').next().unwrap_or_default();
            Some((row, col, ghost_cols(doc, caret, first_line, tab)))
        });
        // (how wide that text is, in a font that is not monospaced)
        let gap_of = |row: usize| -> Option<proportional::Gap> {
            let (at, n) = ime_gap.filter(|g| g.0 == row).map(|g| (g.1, g.2))?;
            let text = match &ghost {
                Some(g) if view_preedit.is_empty() => g.text.split('\n').next().unwrap_or_default(),
                _ => &view_preedit,
            };
            Some((at, n, wide_of(text)))
        };
        // lines that are all committed or saved, in partial opacity: the
        // shapes they are
        let fades = |line: usize| {
            fading.line(doc.line_start(line), crate::long_line::len(doc, line)) == Fading::All
        };
        let mut faded_rows: Vec<std::ops::Range<usize>> = Vec::new();
        let mut faded_figures: Vec<std::ops::Range<usize>> = Vec::new();
        while row < last {
            let (line, first_seg) = lay.line_of_row(row);
            let line_row = lay.row_of_line(line);
            let segs = lay.row_count(line);
            // (a large heading takes a row more)
            let tall = live_blocks.as_ref().is_some_and(|b| b.is_tall(line)) as usize;
            let bar = [line_row, line_row + segs + tall].map(|r| origin.y + r as f32 * row_h);
            barred.push((egui::Rangef::new(bar[0], bar[1]), line));
            let start = doc.line_start(line);
            // Of a very long line only the piece that is drawn is read, for
            // each row (`piece` below); `text` and `chars` stay empty.
            // (Live Markdown Editing composes lines as a whole.)
            let long = live_blocks.is_none() && crate::long_line::is_long(doc, line);
            let text = if long {
                String::new()
            } else {
                doc.line_text(line)
            };
            let len = crate::long_line::len(doc, line);
            let fade = fading.line(start, len);
            let fade_from = (fade == Fading::All).then(|| crate::faded_text::next_shape(&painter));
            let line_col = |off: usize| match long {
                true => crate::long_line::col(doc, line, off, tab),
                false => col_of(&text, off, tab),
            };
            let line_offset = |col: usize| match long {
                true => crate::long_line::offset_at(doc, line, col, tab),
                false => offset_at_col(&text, col, tab),
            };
            let cols = line_col(len);
            view.max_cols = view.max_cols.max(cols);
            if let Some(a) = advances.filter(|_| !lay.is_wrapped()) {
                let end = row_of(doc, line_row, gap_of(line_row)).x(doc, line, cols, (a, tab));
                view.widen(line, end);
            }
            let on_screen = on_screen(doc, line);
            let chars: Vec<char> = text.chars().collect();
            let live = live_blocks.as_ref().map(|b| {
                use crate::live_markdown::{composed, Composed, Kind, Render};
                let kind = b.kind(line);
                let show = match kind {
                    _ if !crate::live_markdown::is_raw(&live_raw, line) => {
                        return composed(b, line, &text, live_wrap, live_em, tab, face.as_deref());
                    }
                    Kind::Code
                    | Kind::FrontMatter
                    | Kind::FenceOpen
                    | Kind::FenceClose
                    | Kind::Math => Render::CodeBand,
                    _ => Render::Source,
                };
                std::sync::Arc::new(Composed {
                    show,
                    breaks: Vec::new(),
                })
            });
            // a formula, a diagram or a picture stands in its place
            let live_over = live_blocks.as_ref().is_some_and(|b| {
                !crate::live_markdown::is_raw(&live_raw, line)
                    && (b
                        .figure_at(line)
                        .is_some_and(crate::live_markdown::figure_covers)
                        || view
                            .live_md
                            .as_ref()
                            .is_some_and(|l| l.pics.get(&line).is_some_and(|p| p.over)))
            });
            // the line of the caret keeps the look of its Markdown, on the
            // grid of its columns; a heading its size
            let live_source = live_blocks.as_ref().filter(|_| {
                live.as_ref()
                    .is_some_and(|l| l.show == crate::live_markdown::Render::Source)
            });
            let live_looks = live_source
                .filter(|_| len < 5_000)
                .map(|b| crate::live_markdown::source_looks(b.kind(line), &text));
            let band = live_band.filter(|b| b.line == line);
            // (all of its rows, for what fills them)
            let full_h = row_h * band.map_or(1.0, |_| 2.0);
            let band_top = band.map(|b| origin.y + b.row as f32 * row_h + b.dy);
            let char_w = band.map_or(char_w, |b| char_w * b.scale);
            let row_h = band.map_or(row_h, |b| row_h * b.scale);
            let (font, grid) = match band {
                Some(_) => (&live_font, live_grid),
                None => (&font, grid),
            };
            // one height for all of the text: an emoji or a bold word of
            // another font does not push the rest of its row down
            let font_h = band.map_or(font_h, |b| b.font_h);
            let level = |mut job: egui::text::LayoutJob| {
                for s in &mut job.sections {
                    s.format.line_height = Some(font_h);
                }
                job
            };

            // where the next row of the line starts (offset and column)
            let mut next_row = (0, 0);
            for seg in first_seg..segs {
                let r = line_row + seg;
                if r >= last {
                    break;
                }
                // (a line larger than its row has only one)
                let y = band_top.unwrap_or(origin.y + r as f32 * row_h);
                let row_top = y - band.map_or(0.0, |b| b.dy);
                let (s0, s1) = lay.segment(line, seg, len);
                let c0 = if s0 == next_row.0 {
                    next_row.1
                } else {
                    line_col(s0)
                };
                let c1 = if s1 == len {
                    cols
                } else if long {
                    line_col(s1)
                } else {
                    let row = columns(chars[s0..].iter().copied(), c0, tab);
                    row.take(s1 - s0).last().map_or(c0, |(_, _, next)| next)
                };
                next_row = (s1, c1);
                // rows after the first of a wrapped line may start further in
                let ind = lay.indent(line, seg) as f32 * char_w;
                // the room made for an input method's composition
                // (its column counted from the start of the line)
                let gap = ime_gap.filter(|g| g.0 == r);
                let gap = gap.map(|(r, at, n)| (r, at + c0 - lay.indent(line, seg).min(at), n));
                let shift = |col: usize| match gap {
                    Some((_, at, n)) if col >= at => n,
                    _ => 0,
                };
                let flow = flow_at(r);
                let laid = advances.map(|a| (row_of(doc, r, gap_of(r)), a));
                let x_of = |col: usize| {
                    let at = col - c0 + shift(col);
                    origin.x
                        + text_left
                        + match &laid {
                            Some((row, a)) => {
                                row.x(doc, line, at + lay.indent(line, seg), (a, tab))
                            }
                            None if flow.is_some() => ind + flow.as_ref().map_or(0.0, |f| f.x(at)),
                            None => ind + at as f32 * char_w,
                        }
                };
                // Arabic and Hebrew: the row in the order it is read
                // (crate::bidi), and the text of char offsets a..b on
                // screen, a piece for each run
                let order = (!long)
                    .then(|| crate::bidi::RowMap::new(&chars, s0, s1, tab, rtl))
                    .flatten();
                let vcol = |off: usize, col: usize| order.as_ref().map_or(col, |m| m.vcol(off));
                // A very long row is drawn only where it is on screen: from
                // char offset `w_at`, columns `w0` to `w1`
                let narrowed =
                    c1 - c0 > on_screen.1 - on_screen.0 + LONG_ROW && order.is_none() && !rtl;
                let (w_at, w0, w1) = if narrowed {
                    let at = line_offset(on_screen.0.clamp(c0, c1)).clamp(s0, s1);
                    (at, line_col(at), on_screen.1.clamp(c0, c1))
                } else if len > crate::syntax::LONG_LINE {
                    (s0, c0, c1)
                } else {
                    (0, c0, c1)
                };
                // the chars of the row that are drawn, and some around them
                // for what is found in the text (links)
                let w_chars = if narrowed {
                    w_at..line_offset(w1).clamp(w_at, s1)
                } else {
                    s0..s1
                };
                let near = if len > crate::syntax::LONG_LINE {
                    w_chars.start.saturating_sub(LONG_ROW)..(w_chars.end + LONG_ROW).min(len)
                } else {
                    0..len
                };
                // the text drawn, which starts at char `base` of the line, and
                // of a very long line the column of each of its chars
                let piece: Vec<char>;
                let mut piece_cols: Vec<usize> = Vec::new();
                let (chars, base): (&[char], usize) = if long {
                    let from = near.start;
                    piece = doc.slice(start + from, start + near.end).chars().collect();
                    let cells = columns(piece.iter().copied(), line_col(from), tab);
                    piece_cols.extend(cells.map(|(_, col, _)| col));
                    (&piece, from)
                } else {
                    (&chars, 0)
                };
                let col_at = |off: usize| {
                    let known = off.checked_sub(base).and_then(|i| piece_cols.get(i));
                    known.copied().unwrap_or_else(|| line_col(off))
                };
                let spans = |a: usize, b: usize| -> Vec<(f32, f32)> {
                    match &order {
                        Some(m) => m
                            .spans(a, b)
                            .into_iter()
                            .map(|(x0, x1)| (x_of(x0), x_of(x1)))
                            .collect(),
                        None => vec![(x_of(col_at(a)), x_of(col_at(b)))],
                    }
                };
                let last_seg = seg + 1 == segs;
                if seg == 0 {
                    numbered.push((y, line));
                }
                if let Some(live) = &live {
                    use crate::live_markdown::{Look, Render};
                    // what colours the whole line, along all of its rows, as
                    // below where the lines show their source
                    let mut fills: Vec<Color32> = Vec::new();
                    if seg == first_seg && (live_over || matches!(live.show, Render::Line(_))) {
                        let agent = agent_lines.binary_search(&line).is_ok();
                        fills.extend(agent.then(|| agent_tint(ui.visuals().dark_mode)));
                        fills.extend(
                            conflicts
                                .as_ref()
                                .and_then(|c| crate::git::conflict_colour(c, line)),
                        );
                        fills.extend(plugin_line(line).and_then(|l| l.background));
                    }
                    if live_over {
                        let top = origin.y + line_row as f32 * row_h;
                        let rows =
                            Rect::from_x_y_ranges(clip.x_range(), top..=top + segs as f32 * row_h);
                        for c in fills {
                            painter.rect_filled(rows, 0.0, c);
                        }
                        continue;
                    }
                    let live = &live.show;
                    let line_marks: Vec<(usize, usize, Color32)> = match live {
                        Render::Line(_) if seg == first_seg => marks
                            .iter()
                            .filter(|m| m.2 > start && m.1 < start + len)
                            .filter_map(|m| {
                                let colour = match m.0 < PLUGIN_STYLE {
                                    true => mark_colour(m.0),
                                    // the indicators that are behind the text,
                                    // as the changed words of a comparison
                                    false => {
                                        plugin
                                            .as_ref()
                                            .and_then(|p| p.indicators.get(&m.0))
                                            .filter(|i| i.kind == IndicatorKind::Fill)?
                                            .colour
                                    }
                                };
                                Some((m.1.saturating_sub(start), m.2 - start, colour))
                            })
                            .collect(),
                        _ => Vec::new(),
                    };
                    let look = Look {
                        painter: &painter,
                        origin,
                        x: origin.x + text_left,
                        y: origin.y + line_row as f32 * row_h,
                        rows: segs + tall,
                        row: line_row,
                        row_h,
                        lead: match (live, &face) {
                            (Render::Line(l), Some(_)) if !l.code_block => face_lead,
                            _ => lead,
                        },
                        char_w: ch,
                        free: advances.map(|_| s.font_style.spacing),
                        font,
                        face: face.as_deref(),
                        fg: k.fg,
                        bg: k.bg,
                        right: clip.right() - center,
                        marks: &line_marks,
                        fills: &fills,
                        hovered: live_code == Some(line),
                    };
                    match live {
                        Render::Line(l) => {
                            if seg == first_seg {
                                let mut l = std::borrow::Cow::Borrowed(l);
                                if let Fading::But(_) = fade {
                                    for c in &mut l.to_mut().chars {
                                        c.st.old = fade.fades(c.src);
                                    }
                                }
                                live_drawn
                                    .push(crate::live_markdown::paint(&look, &l, doc, start, len));
                            }
                            continue;
                        }
                        Render::CodeBand if seg == first_seg => {
                            crate::live_markdown::paint_band(&look, segs);
                        }
                        _ => {}
                    }
                }

                let by_agent = agent_lines.binary_search(&line).is_ok();
                if by_agent {
                    let c = agent_tint(ui.visuals().dark_mode);
                    painter.rect_filled(
                        Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), y + row_h)),
                        0.0,
                        c,
                    );
                }
                // merge conflicts: each side and the markers in a colour
                if let Some(c) = conflicts
                    .as_ref()
                    .and_then(|c| crate::git::conflict_colour(c, line))
                {
                    painter.rect_filled(
                        Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), y + row_h)),
                        0.0,
                        c,
                    );
                }
                if line == caret_line {
                    let band = Rect::from_min_max(
                        pos2(clip.left(), row_top),
                        pos2(clip.right(), row_top + full_h),
                    );
                    match pf.current_line {
                        LineIndicator::Highlight => {
                            let bg = if by_agent {
                                if ui.visuals().dark_mode {
                                    Color32::from_rgba_unmultiplied(30, 96, 44, 150)
                                } else {
                                    Color32::from_rgba_unmultiplied(46, 160, 67, 82)
                                }
                            } else {
                                k.current_line
                            };
                            painter.rect_filled(band, 0.0, bg);
                            // the picture goes on over it
                            if let Some(b) = backdrop.as_ref().filter(|_| bg.is_opaque()) {
                                b.paint(&painter, band);
                            }
                            if let Some(c) = cats.as_ref().filter(|_| bg.is_opaque()) {
                                c.paint(&painter, band);
                            }
                        }
                        LineIndicator::Frame(_) => {
                            caret_rows = Some(caret_rows.map_or(band, |r| r.union(band)));
                        }
                        LineIndicator::None => {}
                    }
                }
                // View > Compare: the line's change, its changed words and
                // the gap under it
                if let Some(c) = &compared {
                    let row =
                        Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), y + row_h));
                    if let Some(look) = c.lines.get(&line) {
                        let (tint, strong) = c.colours(look.kind);
                        painter.rect_filled(row, 0.0, tint);
                        for m in &look.marks {
                            for (x0, x1) in spans(m.start.min(len), m.end.min(len)) {
                                let r = Rect::from_min_max(
                                    pos2(x0, y),
                                    pos2(x1.max(x0 + 2.0), y + row_h),
                                );
                                painter.rect_filled(r, c.rounding(), strong);
                            }
                        }
                    }
                    if let Some(&n) = c.gaps.get(&line) {
                        let gap = row.translate(vec2(0.0, row_h));
                        let gap = gap.with_max_y(gap.top() + n as f32 * row_h);
                        c.paint_gap(&painter, gap, row_h, k.margin_fg);
                    }
                }
                // a change that is offered takes this line away
                if let Some((p, marks)) = proposal
                    .as_ref()
                    .and_then(|p| Some((p, p.removed.get(&line)?)))
                {
                    let (tint, strong) = p.colours(false);
                    let row =
                        Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), y + row_h));
                    painter.rect_filled(row, 0.0, tint);
                    for m in marks {
                        for (x0, x1) in spans(m.start.min(len), m.end.min(len)) {
                            let r = Rect::from_min_max(pos2(x0, y), pos2(x1, y + row_h));
                            painter.rect_filled(r, 1.0, strong);
                        }
                    }
                }
                // Vertical edge in Background mode: the text past the
                // column on the edge colour
                if let Some(edge) = edge_bg {
                    if c1 > edge.max(c0) {
                        painter.rect_filled(
                            Rect::from_min_max(
                                pos2(x_of(edge.max(c0)), y),
                                pos2(x_of(c1), y + row_h),
                            ),
                            0.0,
                            k.edge,
                        );
                    }
                }
                // code and ==highlights== of the line being edited
                if let Some(looks) = &live_looks {
                    let mut at = s0;
                    while at < s1 {
                        let l = looks[at];
                        let from = at;
                        while at < s1 && (looks[at].code, looks[at].mark) == (l.code, l.mark) {
                            at += 1;
                        }
                        let fill = match (l.mark, l.code) {
                            (true, _) => crate::live_markdown::mark_background(k.bg),
                            (_, true) => crate::live_markdown::code_band(k.fg, k.bg),
                            _ => continue,
                        };
                        for (x0, x1) in spans(from, at) {
                            let r = Rect::from_min_max(pos2(x0, y), pos2(x1, y + row_h));
                            painter.rect_filled(r, 2.0, fill);
                        }
                    }
                }
                // selected parts of the row, for the custom selection
                // foreground
                let mut selected: Vec<Rect> = Vec::new();
                // styled text: the Mark tab of Find and the token styles
                // (each row by itself, over the band of the caret's line there)
                if let Some(c) = plugin_line(line).and_then(|l| l.background) {
                    let row = Rect::from_x_y_ranges(clip.x_range(), row_top..=row_top + full_h);
                    painter.rect_filled(row, 0.0, c);
                }
                for &(style, m_a, m_b) in marks
                    .iter()
                    .filter(|m| m.2 > start + s0 && m.1 < start + s1)
                {
                    let a = m_a.saturating_sub(start).clamp(s0, s1);
                    let b = (m_b - start).clamp(s0, s1);
                    for (x0, x1) in spans(a, b).into_iter().filter(|(x0, x1)| x1 > x0) {
                        let r = Rect::from_min_max(pos2(x0, y), pos2(x1, y + row_h));
                        if style >= PLUGIN_STYLE {
                            let look = view
                                .plugin
                                .as_ref()
                                .and_then(|p| p.indicators.get(&style).copied())
                                .unwrap_or_default();
                            paint_indicator(&painter, r, look);
                        } else {
                            painter.rect_filled(r, 2.0, mark_colour(style));
                        }
                    }
                }
                let in_row = |d: &&&RangeLook| d.end > start + s0 && d.start < start + s1;
                for d in decorated.iter().filter(in_row) {
                    let a = d.start.saturating_sub(start).clamp(s0, s1);
                    let b = (d.end - start).clamp(s0, s1);
                    for (x0, x1) in spans(a, b).into_iter().filter(|(x0, x1)| x1 > x0) {
                        let r = Rect::from_min_max(pos2(x0, y), pos2(x1, y + row_h));
                        paint_indicator(&painter, r, d.look);
                        if d.hover.is_some() && pointer_on_text.is_some_and(|p| r.contains(p)) {
                            decor_tip = d.hover.clone();
                        }
                    }
                }
                if last_seg {
                    if let Some(c) = plugin_line(line).and_then(|l| l.underline) {
                        painter.hline(
                            clip.left()..=clip.right(),
                            y + row_h - 1.0,
                            Stroke::new(1.0, c),
                        );
                    }
                }
                // what the others in a shared document have selected
                for peer in &view.peers {
                    for &(from, to) in &peer.sels {
                        let (p_a, p_b) = (from.min(to), from.max(to));
                        if p_a == p_b || p_b < start + s0 || p_a > start + s1 {
                            continue;
                        }
                        let a = p_a.saturating_sub(start).clamp(s0, s1);
                        let b = (p_b - start).clamp(s0, s1);
                        let mut pieces = spans(a, b);
                        if last_seg && p_b > start + len {
                            let x = x_of(c1);
                            pieces.push((x, x + char_w));
                        }
                        for (x0, x1) in pieces {
                            painter.rect_filled(
                                Rect::from_min_max(pos2(x0, y), pos2(x1, y + row_h)),
                                0.0,
                                peer.colour.gamma_multiply(0.3),
                            );
                        }
                    }
                }
                match &rect {
                    Some((lines, (lo, hi))) if lines.contains(&line) => {
                        let a = (*lo).max(c0);
                        let b = if last_seg { *hi } else { (*hi).min(c1) };
                        if b > a {
                            let r = Rect::from_min_max(pos2(x_of(a), y), pos2(x_of(b), y + row_h));
                            painter.rect_filled(r, 0.0, k.selection);
                            selected.push(r);
                        }
                    }
                    _ => {
                        let from = ranges.partition_point(|r| r.1 < start + s0);
                        for &(sel_a, sel_b) in
                            ranges[from..].iter().take_while(|r| r.0 <= start + s1)
                        {
                            let a = sel_a.saturating_sub(start).clamp(s0, s1);
                            let b = (sel_b - start).clamp(s0, s1);
                            let mut pieces = spans(a, b);
                            if last_seg && sel_b > start + len {
                                // the line ending is selected too
                                let x = x_of(c1);
                                pieces.push((x, x + char_w));
                            }
                            for (x0, x1) in pieces {
                                let r = Rect::from_min_max(pos2(x0, y), pos2(x1, y + row_h));
                                painter.rect_filled(r, 0.0, k.selection);
                                selected.push(r);
                            }
                        }
                    }
                }
                if s.indent_guides && seg == 0 {
                    // a dotted line at every indent level inside the indent
                    let extent = guide_extent(doc, line, tab);
                    let mut col = tab;
                    while col < extent {
                        let x = x_of(col).round();
                        // Dots on whole pixels, in the same phase on every
                        // row. They go out as one mesh: the tessellator
                        // smooths shapes this small away.
                        let mut dot = y.round() + (y - origin.y).round() % 2.0;
                        while dot < y + row_h {
                            guides.add_colored_rect(
                                Rect::from_min_size(pos2(x, dot), vec2(1.0, 1.0)),
                                k.indent_guide,
                            );
                            dot += 2.0;
                        }
                        col += tab;
                    }
                }
                let secrets =
                    crate::conceal::in_doc(doc, start + w_chars.start..start + w_chars.end);
                let runs = line
                    .checked_sub(first_line)
                    .and_then(|i| colored.get(i))
                    .filter(|r| !r.is_empty());
                if let Some(f) = &flow {
                    let left = origin.x + text_left + ind;
                    let top = y + if band.is_some() { lead } else { face_lead };
                    painter.galley(pos2(left, top), f.galley.clone(), k.fg);
                    if pf.selected_fg {
                        for r in &selected {
                            let over = painter.with_clip_rect(r.intersect(clip));
                            over.rect_filled(*r, 0.0, k.selection);
                            over.galley_with_override_text_color(
                                pos2(left, top),
                                f.galley.clone(),
                                k.selected_fg,
                            );
                        }
                    }
                }
                // the marker of a notebook's cell, which its field stands for
                let unseen = cells.as_ref().is_some_and(|c| c.markers.contains(&line));
                if let Some((row, _)) = laid.as_ref().filter(|_| !unseen) {
                    let left = origin.x + text_left;
                    for (x, galley) in &row.text {
                        painter.galley(pos2(left + x, y + lead), galley.clone(), k.fg);
                    }
                    // Apply custom color to selected text foreground
                    for r in selected.iter().filter(|_| pf.selected_fg) {
                        let over = painter.with_clip_rect(r.intersect(clip));
                        over.rect_filled(*r, 0.0, k.selection);
                        for (x, galley) in &row.text {
                            let at = pos2(left + x, y + lead);
                            let ink = k.selected_fg;
                            over.galley_with_override_text_color(at, galley.clone(), ink);
                        }
                    }
                } else if c1 > c0 && !unseen && flow.is_none() {
                    let mut cells = row_cells(
                        chars,
                        base,
                        w_at,
                        runs.map_or(&[][..], |r| &r[..]),
                        tab,
                        w0,
                        w1,
                        k.fg,
                        &s.font_style,
                    );
                    let dress = Dress {
                        looks: live_looks.as_deref(),
                        secrets: &secrets,
                        order: order.as_ref(),
                        carets: (s.font_style.split_at_caret && focused).then_some(&*doc),
                        row: (start, s0, s1),
                        fg: k.fg,
                        style: &s.font_style,
                    };
                    dress.put_on(&mut cells);
                    if let Fading::But(_) = fade {
                        for c in cells.iter_mut().filter(|c| fade.fades(c.at)) {
                            c.paint.color =
                                c.paint.color.gamma_multiply(crate::faded_text::OPACITY);
                        }
                    }
                    for cell in &mut cells {
                        cell.col += shift(cell.col);
                    }
                    let mut width = |c: char| {
                        *glyph_w
                            .entry(c)
                            .or_insert_with(|| ui.fonts_mut(|f| f.glyph_width(font, c)))
                    };
                    let mut shape = |s: &str, f: &FontId| {
                        *word_w
                            .entry((s.to_string(), f.size.to_bits(), f.family.clone()))
                            .or_insert_with(|| {
                                ui.fonts_mut(|x| x.layout_no_wrap(s.to_string(), f.clone(), k.fg))
                                    .size()
                                    .x
                            })
                    };
                    let job = grid_job(
                        &cells,
                        (w0, w1),
                        rtl,
                        grid,
                        &mut width,
                        &mut shape,
                        font,
                        None,
                    );
                    let galley = painter.layout_job(level(job));
                    // mirrored as a whole below: placed so that its right
                    // edge lands on the left of the row's columns
                    let at = if rtl {
                        x_of(c1) - galley.size().x
                    } else {
                        // the cells carry the composition's room themselves
                        origin.x + text_left + ind + (w0 - c0) as f32 * char_w
                    };
                    painter.galley(pos2(at, y + lead), galley, k.fg);
                    // Live Markdown Editing, a font without a bold face:
                    // drawn twice, as the rendered lines are
                    if live_looks.is_some()
                        && cells.iter().any(|c| c.paint.bold)
                        && crate::editor_font::bold_of(font) == *font
                    {
                        let mut cells = cells.clone();
                        for c in cells.iter_mut().filter(|c| !c.paint.bold) {
                            c.paint.color = Color32::TRANSPARENT;
                        }
                        let job = grid_job(
                            &cells,
                            (w0, w1),
                            rtl,
                            grid,
                            &mut width,
                            &mut shape,
                            font,
                            None,
                        );
                        let again = painter.layout_job(level(job));
                        painter.galley(pos2(at + 0.6, y + lead), again, k.fg);
                    }
                    // Apply custom color to selected text foreground: the
                    // selected text in one colour, drawn over in its place
                    if pf.selected_fg && !selected.is_empty() {
                        let job = grid_job(
                            &cells,
                            (w0, w1),
                            rtl,
                            grid,
                            &mut width,
                            &mut shape,
                            font,
                            Some(k.selected_fg),
                        );
                        let galley = painter.layout_job(level(job));
                        for r in &selected {
                            let over = painter.with_clip_rect(r.intersect(clip));
                            over.rect_filled(*r, 0.0, k.selection);
                            over.galley(pos2(at, y + lead), galley.clone(), k.selected_fg);
                        }
                    }
                }
                // Change History > Show in the text: the changed lines
                // underlined in the colour of their state
                if pf.history_text && c1 > c0 {
                    if let Some(saved) = changed.get(&line) {
                        painter.rect_filled(
                            Rect::from_min_max(
                                pos2(x_of(c0), y + row_h - 2.0),
                                pos2(x_of(c1), y + row_h),
                            ),
                            0.0,
                            history_colour(*saved),
                        );
                    }
                }

                // Preferences > Cloud & Link: URLs underlined, boxed or
                // underlined under the pointer, as their style says
                if pf.links != crate::links::LinkStyle::Off && c1 > c0 {
                    let pointer = ui.input(|i| i.pointer.hover_pos());
                    let link = ui.visuals().hyperlink_color;
                    for (a, b) in crate::links::find(&chars[near.start - base..near.end - base]) {
                        let (a, b) = (a + near.start, b + near.start);
                        let (a, b) = (a.max(s0), b.min(s1));
                        if a >= b {
                            continue;
                        }
                        let (x0, x1) = spans(a, b)
                            .into_iter()
                            .reduce(|p, q| (p.0.min(q.0), p.1.max(q.1)))
                            .unwrap_or_default();
                        let r = Rect::from_min_max(pos2(x0, y), pos2(x1, y + row_h));
                        let hovered = pointer.is_some_and(|p| r.contains(p) && clip.contains(p));
                        if hovered {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if hovered && pf.links.boxed() {
                            painter.rect_stroke(
                                r,
                                0.0,
                                Stroke::new(1.0, link),
                                egui::StrokeKind::Inside,
                            );
                        } else if hovered || pf.links.underlined() {
                            painter.line_segment(
                                [
                                    pos2(r.left(), r.bottom() - 1.5),
                                    pos2(r.right(), r.bottom() - 1.5),
                                ],
                                Stroke::new(if hovered { 1.5 } else { 1.0 }, link),
                            );
                        }
                    }
                }

                // [[links]] between notes (crate::wiki): underlined
                if wiki_links && c1 > c0 && len > 3 {
                    let pointer = ui.input(|i| i.pointer.hover_pos());
                    let link = ui.visuals().hyperlink_color;
                    for l in crate::wiki::parse_line(&chars[near.start - base..near.end - base]) {
                        let (a, b) = (near.start + l.start, near.start + l.end);
                        let (a, b) = (a.max(s0), b.min(s1));
                        if a >= b {
                            continue;
                        }
                        let r = Rect::from_min_max(
                            pos2(x_of(col_at(a)), y),
                            pos2(x_of(col_at(b)), y + row_h),
                        );
                        let hovered = pointer.is_some_and(|p| r.contains(p) && clip.contains(p));
                        if hovered {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        painter.line_segment(
                            [
                                pos2(r.left(), r.bottom() - 1.5),
                                pos2(r.right(), r.bottom() - 1.5),
                            ],
                            Stroke::new(if hovered { 1.5 } else { 1.0 }, link),
                        );
                    }
                }

                // whitespace and line endings (View > Show Symbol)
                if s.show_whitespace {
                    let cells = columns(
                        chars[w_chars.start - base..w_chars.end - base]
                            .iter()
                            .copied(),
                        w0,
                        tab,
                    );
                    for (i, (c, col, next)) in cells.enumerate() {
                        let vc = vcol(w_chars.start + i, col);
                        let x = x_of(vc);
                        if c == ' ' {
                            painter.circle_filled(
                                pos2((x + x_of(vc + 1)) / 2.0, y + row_h / 2.0),
                                1.1,
                                k.whitespace,
                            );
                        } else if c == '\t' {
                            let x1 = x_of(vc + next - col) - 2.0;
                            let m = y + row_h / 2.0;
                            painter.line_segment([pos2(x + 2.0, m), pos2(x1, m)], ws);
                            painter.line_segment([pos2(x1 - 3.0, m - 3.0), pos2(x1, m)], ws);
                            painter.line_segment([pos2(x1 - 3.0, m + 3.0), pos2(x1, m)], ws);
                        }
                    }
                }
                // the abbreviations of invisible characters, in boxes
                if s.show_npc || s.show_cc {
                    let cells = columns(
                        chars[w_chars.start - base..w_chars.end - base]
                            .iter()
                            .copied(),
                        w0,
                        tab,
                    );
                    for (i, (c, col, next)) in cells.enumerate() {
                        // Preferences > Editing 2 > Non-Printing Characters:
                        // abbreviation or code point, and the colour; the
                        // control characters follow them only when asked
                        let at = start + w_chars.start + i;
                        if secrets.iter().any(|r| r.contains(&at)) {
                            continue;
                        }
                        if let Some((name, styled)) = repr.label(c) {
                            let colour = if styled && pf.npc_custom_color {
                                k.npc_custom
                            } else {
                                k.fg
                            };
                            // the box fills the columns laid out for it,
                            // its text centred and small enough to fit
                            let vc = vcol(w_chars.start + i, col);
                            let (x0, x1) = (x_of(vc), x_of(vc + next - col));
                            let (left, right) = (x0.min(x1), x0.max(x1));
                            let r = Rect::from_min_max(
                                pos2(left + 1.0, y + 2.0),
                                pos2(right - 1.0, y + row_h - 2.0),
                            );
                            let mut size = (s.font_size * 0.8).max(6.0);
                            let mut galley = painter.layout_no_wrap(
                                name.to_string(),
                                FontId::monospace(size),
                                k.bg,
                            );
                            let room = (r.width() - 2.0).max(1.0);
                            if galley.size().x > room {
                                size = (size * room / galley.size().x).max(4.0);
                                galley = painter.layout_no_wrap(
                                    name.to_string(),
                                    FontId::monospace(size),
                                    k.bg,
                                );
                            }
                            painter.rect_filled(r, 2.0, colour);
                            painter.galley(
                                pos2(
                                    r.center().x - galley.size().x / 2.0,
                                    r.center().y - galley.size().y / 2.0,
                                ),
                                galley,
                                k.bg,
                            );
                        }
                    }
                }
                if s.show_eol && last_seg {
                    let (a, b) = (doc.line_end(line), doc.line_full_end(line));
                    let label = match doc.slice(a, b).as_str() {
                        "\r\n" => "CRLF",
                        "\n" => "LF",
                        "\r" => "CR",
                        _ => "",
                    };
                    if !label.is_empty() {
                        let small = FontId::monospace((s.font_size * 0.7).max(7.0));
                        let x = x_of(c1) + 2.0;
                        // Preferences > Editing 2 > EOL (CRLF): a rounded
                        // box or plain text, in a custom colour if asked
                        if pf.eol_plain {
                            let colour = if pf.eol_custom_color {
                                k.eol_custom
                            } else {
                                k.whitespace
                            };
                            let galley = painter.layout_no_wrap(label.to_string(), small, colour);
                            let top = y + (row_h - galley.size().y) / 2.0;
                            painter.galley(pos2(x, top), galley, colour);
                        } else {
                            let box_colour = if pf.eol_custom_color {
                                k.eol_custom
                            } else {
                                Color32::from_rgb(0x60, 0x60, 0x60)
                            };
                            let ink = if pf.eol_custom_color {
                                k.bg
                            } else {
                                Color32::WHITE
                            };
                            let galley = painter.layout_no_wrap(label.to_string(), small, ink);
                            let r = Rect::from_min_size(
                                pos2(x, y + (row_h - galley.size().y) / 2.0 - 1.0),
                                galley.size() + egui::vec2(4.0, 2.0),
                            );
                            painter.rect_filled(r, 3.0, box_colour);
                            painter.galley(r.min + egui::vec2(2.0, 1.0), galley, ink);
                        }
                    }
                }
                if s.wrap_symbol && !last_seg {
                    // a bent arrow at the end of the row: "continues below"
                    let x = (x_of(c1) + 3.0).min(clip.right() - ch - 2.0);
                    let (top, bottom) = (y + row_h * 0.3, y + row_h * 0.7);
                    let right = x + ch * 0.8;
                    let stroke = Stroke::new(1.0, k.whitespace);
                    painter.line_segment([pos2(right, top), pos2(right, bottom)], stroke);
                    painter.line_segment([pos2(right, bottom), pos2(x, bottom)], stroke);
                    painter.line_segment([pos2(x, bottom), pos2(x + 3.0, bottom - 3.0)], stroke);
                    painter.line_segment([pos2(x, bottom), pos2(x + 3.0, bottom + 3.0)], stroke);
                }
            }
            if let Some(from) = fade_from {
                faded_rows.push(from..crate::faded_text::next_shape(&painter));
            }
            row = line_row + segs + lay.note_rows(line);
        }
        // the rows under a line that a change that is offered has there: the
        // last ones
        let offered_rows = |line: usize| {
            let rows = proposal.as_ref().map_or(0, |p| p.rows_under(line, row_h));
            rows.min(lay.note_rows(line))
        };
        // ---- a plugin's annotations: under lines, and after their ends ----
        let mut spots_under = Vec::new();
        if let Some(p) = plugin
            .as_ref()
            .filter(|p| !rtl && !(p.annotations.is_empty() && p.eol_annotations.is_empty()))
        {
            let lo = lay.line_of_row(first).0;
            let hi = lay.line_of_row(last.saturating_sub(1).max(first)).0;
            let tint = Color32::from_rgba_unmultiplied(k.fg.r(), k.fg.g(), k.fg.b(), 18);
            let right = clip.right();
            // pieces of one row from x: returns where the row ends
            let paint_runs = |x: f32, y: f32, runs: &[AnnotationRun]| -> f32 {
                let mut x = x;
                for run in runs {
                    let g = painter.layout_no_wrap(
                        run.text.replace('\t', "    "),
                        font.clone(),
                        run.fore,
                    );
                    let w = g.size().x;
                    if let Some(b) = run.back {
                        painter.rect_filled(
                            Rect::from_min_size(pos2(x, y), vec2(w, row_h)),
                            0.0,
                            b,
                        );
                    }
                    painter.galley(pos2(x, y + lead), g, run.fore);
                    x += w;
                }
                x
            };
            for (&line, a) in p.annotations.range(lo..=hi) {
                let rows = lay.note_rows(line) - offered_rows(line);
                if rows == 0 {
                    continue;
                }
                let top = lay.row_of_line(line) + lay.row_count(line);
                let text = crate::long_line::head(doc, line);
                // ANNOTATION_INDENTED: under the line's first character
                let ind = if a.visible == 3 {
                    let lead = text.chars().take_while(|c| *c == ' ' || *c == '\t').count();
                    col_of(&text, lead, tab) as f32 * char_w
                } else {
                    0.0
                };
                let x0 = origin.x + text_left + ind;
                let y0 = origin.y + top as f32 * row_h;
                for (n, pic) in a.pictures.iter().enumerate() {
                    let at = a.picture_at(n, note_room);
                    if top + at >= last || top + at + pic.rows(note_room) < first {
                        continue;
                    }
                    let r = Rect::from_min_size(
                        pos2(x0, y0 + at as f32 * row_h + AnnotationPicture::GAP),
                        pic.fitted(note_room),
                    );
                    if let Some(slot) = pic.slot {
                        spots_under.push(NoteSpot {
                            line,
                            slot,
                            rect: r,
                            clip: Rect::from_min_max(
                                pos2(clip.left() + gutter_w, clip.top()),
                                clip.max,
                            ),
                        });
                        continue;
                    }
                    if pic.on_white {
                        painter.rect_filled(r, 0.0, Color32::WHITE);
                    }
                    match pic.texture {
                        Some(t) => {
                            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                            painter.image(t, r, uv, Color32::WHITE);
                        }
                        None => {
                            painter.rect_filled(r, 0.0, tint);
                        }
                    }
                }
                let mut widest = x0;
                // a long output: only its rows on screen (a box is as wide
                // as the widest of all)
                let seen = if a.visible == 1 {
                    let taken = a.pictures.iter().map(|p| p.rows(note_room)).sum::<usize>();
                    first.saturating_sub(top + taken)..last.saturating_sub(top)
                } else {
                    0..rows
                };
                for (i, runs) in a.rows.iter().enumerate().take(seen.end).skip(seen.start) {
                    let at = a.row_at(i, note_room);
                    if at >= rows {
                        break;
                    }
                    let y = y0 + at as f32 * row_h;
                    if a.visible == 1 {
                        // ANNOTATION_STANDARD: the row in the style's background
                        let fill = runs.iter().find_map(|r| r.back).unwrap_or(tint);
                        painter.rect_filled(
                            Rect::from_min_max(pos2(x0, y), pos2(right, y + row_h)),
                            0.0,
                            fill,
                        );
                    }
                    let pad = if a.visible == 1 { 0.0 } else { char_w / 2.0 };
                    widest = widest.max(paint_runs(x0 + pad, y, runs) + pad);
                }
                if a.visible != 1 {
                    // ANNOTATION_BOXED and ANNOTATION_INDENTED: a box round it
                    let colour = a.rows.iter().flatten().next().map_or(k.fg, |r| r.fore);
                    painter.rect_stroke(
                        Rect::from_min_max(
                            pos2(x0, y0),
                            pos2(widest.max(x0 + char_w), y0 + rows as f32 * row_h),
                        )
                        .shrink(0.5),
                        0.0,
                        Stroke::new(1.0, colour),
                        egui::StrokeKind::Inside,
                    );
                }
            }
            for (&line, a) in p.eol_annotations.range(lo..=hi) {
                let segs = lay.row_count(line);
                if segs == 0 {
                    continue;
                }
                let len = crate::long_line::len(doc, line);
                let seg = segs - 1;
                let (s0, _) = lay.segment(line, seg, len);
                let cols = crate::long_line::cols(doc, line, tab)
                    - crate::long_line::col(doc, line, s0, tab)
                    + lay.indent(line, seg);
                let r = lay.row_of_line(line) + seg;
                if r < first || r >= last {
                    continue;
                }
                let y = origin.y + r as f32 * row_h;
                // two columns after the text, past the end-of-line mark
                let x0 = origin.x + text_left + x_at(doc, r, cols) + 2.0 * ch;
                let runs: Vec<AnnotationRun> = a.rows.iter().flatten().cloned().collect();
                let pad = char_w / 2.0;
                let end = paint_runs(x0 + pad, y, &runs) + pad;
                if a.visible >= 2 {
                    // EOLANNOTATION_BOXED and the shapes after it: a box
                    let colour = runs.first().map_or(k.fg, |r| r.fore);
                    let rounded = if a.visible >= 0x100 { row_h / 2.0 } else { 0.0 };
                    painter.rect_stroke(
                        Rect::from_min_max(pos2(x0, y), pos2(end, y + row_h)).shrink(0.5),
                        rounded,
                        Stroke::new(1.0, colour),
                        egui::StrokeKind::Inside,
                    );
                }
            }
        }
        view.note_spots = spots_under;
        // ---- the new lines of a change that is offered ----
        view.proposal_room = None;
        // the first of its rows under a line, when that is not folded away
        let new_rows_of = |line: usize| {
            let notes = lay.note_rows(line);
            let top = lay.row_of_line(line) + lay.row_count(line) + notes - offered_rows(line);
            (notes > 0).then_some(origin.y + top as f32 * row_h)
        };
        if let Some(p) = &proposal {
            for (&line, rows) in &p.under {
                if let Some(y) = new_rows_of(line) {
                    let at = pos2(origin.x + text_left, y);
                    p.paint(&painter, rows, at, &new_look);
                }
            }
            view.proposal_room = p.room.and_then(|(line, _)| {
                let rows = p.under.get(&line).map_or(0, Vec::len);
                Some(new_rows_of(line)? + rows as f32 * row_h)
            });
        }
        // ---- Live Markdown Editing: pictures under their lines ----
        let mut spots = Vec::new();
        if let Some(pics) = view.live_md.as_ref().map(|l| l.pics.clone()) {
            let lo = lay.line_of_row(first).0;
            let hi = lay.line_of_row(last.saturating_sub(1).max(first)).0;
            let font = FontId::proportional(font.size);
            for (&line, p) in pics.range(lo..=hi) {
                let notes = lay.note_rows(line) - offered_rows(line);
                if p.rows == 0 || notes + (p.over as usize) < p.rows {
                    continue;
                }
                // after a plugin's annotation, when the line has one
                let end = lay.row_of_line(line) + lay.row_count(line) + notes;
                let top = end.saturating_sub(p.rows);
                if top + p.rows < first || top >= last {
                    continue;
                }
                let at = pos2(origin.x + text_left, origin.y + top as f32 * row_h);
                crate::live_images::paint(&painter, at, p, &font, k.fg);
                spots.extend(p.placed.iter().map(|p| crate::live_images::Spot {
                    src: p.src.clone(),
                    rect: p.rect.translate(at.to_vec2()),
                }));
            }
        }
        // ---- and formulas and diagrams, in place of theirs ----
        if let Some(blocks) = &live_blocks {
            let lo = lay.line_of_row(first).0;
            let hi = lay.line_of_row(last.saturating_sub(1).max(first)).0;
            let figures = blocks.figures();
            let from = figures.partition_point(|f| f.last < lo);
            for f in figures[from..].iter().take_while(|f| f.first <= hi) {
                let raw = crate::live_markdown::is_raw(&live_raw, f.first);
                let at = if raw { f.last } else { f.first };
                let covers = crate::live_markdown::figure_covers(f);
                let n = lay.note_rows(at) - offered_rows(at);
                if (raw && n == 0) || (!raw && !covers) || lay.row_count(at) == 0 {
                    continue;
                }
                let top = lay.row_of_line(at) + if raw { lay.row_count(at) } else { 0 };
                let look = crate::live_markdown::Look {
                    painter: &painter,
                    origin,
                    x: origin.x + text_left,
                    y: origin.y + top as f32 * row_h,
                    rows: n + !raw as usize,
                    row: top,
                    row_h,
                    lead,
                    char_w: ch,
                    free: advances.map(|_| s.font_style.spacing),
                    font: &font,
                    face: None,
                    fg: k.fg,
                    bg: k.bg,
                    right: clip.right() - center,
                    marks: &[],
                    fills: &[],
                    hovered: false,
                };
                let room = view.note_room.width;
                let fade_from = (f.first..=f.last)
                    .all(fades)
                    .then(|| crate::faded_text::next_shape(&painter));
                crate::live_markdown::paint_figure(&painter, f, pos2(look.x, look.y), room, &look);
                if let Some(from) = fade_from {
                    faded_figures.push(from..crate::faded_text::next_shape(&painter));
                }
                if !raw {
                    let r = Rect::from_min_size(
                        pos2(look.x, look.y),
                        vec2(room, look.rows as f32 * row_h),
                    );
                    // a click goes into it: to its first line of text
                    let line = (f.first + 1).min(f.last);
                    live_drawn.push(crate::live_markdown::Hit::block(
                        ui.ctx(),
                        doc.revision(),
                        doc.line_start(line),
                        r.translate(-origin.to_vec2()),
                    ));
                }
            }
        }
        if let Some(l) = view.live_md.as_mut() {
            l.hits = std::sync::Arc::new(live_drawn);
            l.spots = spots;
            l.origin = origin;
            l.clip = Some(clip.with_min_x(clip.left() + gutter_w));
        }

        crate::faded_text::fade(&painter, &faded_rows, &faded_figures);

        if !guides.is_empty() {
            painter.add(guides);
        }
        // Current Line Indicator > Frame
        if let (Some(band), LineIndicator::Frame(w)) = (caret_rows, pf.current_line) {
            let band = Rect::from_min_max(pos2(clip.left() + gutter_w, band.top()), band.max);
            painter.rect_stroke(
                band,
                0.0,
                Stroke::new(w as f32, k.current_line),
                egui::StrokeKind::Inside,
            );
        }
        // Vertical Edge Settings: a line at each column
        if edge_bg.is_none() && !pf.zen {
            // and the ruler of View > Word Wrap Column, unless an edge is there
            let ruler = s.wrap.ruler_column().filter(|c| !pf.edges().contains(c));
            for &col in pf.edges().iter().chain(ruler.as_ref()) {
                let x = (origin.x + text_left + col as f32 * ch).round() + 0.5;
                if x > clip.left() + gutter_w && x < clip.right() {
                    painter.line_segment(
                        [pos2(x, clip.top()), pos2(x, clip.bottom())],
                        Stroke::new(1.0, k.edge),
                    );
                }
            }
        }

        // (also on a line drawn rendered in the document's own font, which the
        // caret comes to just now)
        let place_of = |doc: &Document, row: usize, col: usize| -> (egui::Pos2, f32, f32) {
            let place = place_of(doc, row, col);
            let hits = last_hits.as_ref().filter(|_| flow_at(row).is_none());
            let drawn = hits.and_then(|h| {
                let pos = lay.pos_at(doc, row, col, tab);
                crate::live_markdown::x_of(h, doc, pos)
            });
            match drawn {
                Some(x) => (pos2(origin.x + x, place.0.y), place.1, place.2),
                None => place,
            }
        };

        // Live Markdown Editing: where a range is on a line that does not
        // show its source on the plain grid
        let live_spans = |(a, b): (usize, usize)| -> Option<Vec<(f32, f32, f32)>> {
            let l = view.live_md.as_ref()?;
            let line = doc.line_of(a.min(doc.len_chars()));
            let start = doc.line_start(line);
            let top = lay.row_of_line(line);
            let line_rows = top..top + lay.row_count(line);
            if line_rows.clone().any(|r| flow_at(r).is_some()) {
                let spans = crate::lsp_ui::row_spans(doc, &lay, (a, b), tab, first..last);
                let mut out: Vec<(f32, f32, f32)> = spans
                    .into_iter()
                    .filter(|(r, ..)| line_rows.contains(r))
                    .map(|(r, from, to)| {
                        let (at, _, h) = place_of(doc, r, from);
                        (at.x, place_of(doc, r, to).0.x, at.y + h)
                    })
                    .collect();
                if a == b && out.is_empty() {
                    let (r, col) = lay.locate(doc, a, tab);
                    let (at, _, h) = place_of(doc, r, col);
                    out.push((at.x, at.x, at.y + h));
                }
                return Some(out);
            }
            if let Some(band) = live_band.filter(|b| b.line == line) {
                let col = |p| lay.locate(doc, p, tab).1;
                let (at, _, h) = place_of(doc, band.row, col(a));
                let end = place_of(doc, band.row, col(b.min(doc.line_end(line)))).0;
                return Some(vec![(at.x, end.x, at.y + h)]);
            }
            if crate::live_markdown::is_raw(&live_raw, line) {
                return None;
            }
            let covered = l.pics.get(&line).is_some_and(|p| p.over)
                || l.blocks
                    .figure_at(line)
                    .is_some_and(crate::live_markdown::figure_covers);
            if covered {
                return Some(Vec::new());
            }
            let mut v = crate::live_markdown::spans_of(&l.hits, doc.revision(), start, (a, b))?;
            for s in &mut v {
                (s.0, s.1, s.2) = (s.0 + origin.x, s.1 + origin.x, s.2 + origin.y);
            }
            Some(v)
        };
        // ---- language server: diagnostics and hover ----------------------
        if !(view.lsp.squiggles.is_empty() && view.lsp.colors.is_empty()) {
            crate::lsp_ui::paint_marks(
                &painter,
                doc,
                &lay,
                &view.lsp,
                tab,
                first..last,
                |row, col| origin.x + text_left + x_at(doc, row, col),
                |row| origin.y + row as f32 * row_h,
                (k.bg, k.fg),
            );
        }
        if view.lsp.underlined().next().is_some() {
            crate::lsp_ui::paint_squiggles(
                &painter,
                doc,
                &lay,
                &view.lsp,
                tab,
                first..last,
                |row, col| origin.x + text_left + x_at(doc, row, col),
                |row| origin.y + (row + 1) as f32 * row_h,
                live_spans,
            );
        }
        crate::snippets::paint(
            &painter,
            doc,
            &lay,
            view,
            tab,
            first..last,
            |row, col| origin.x + text_left + x_at(doc, row, col),
            |row| origin.y + row as f32 * row_h,
            k.fg,
            |range| live_spans(range).filter(|_| face.is_some()),
        );
        for (style, colour) in crate::grammar::colours() {
            if view.grammar.issues.is_empty() {
                break;
            }
            crate::lsp_ui::paint_waves(
                &painter,
                doc,
                &lay,
                view.grammar.marks(style),
                colour,
                tab,
                first..last,
                |row, col| origin.x + text_left + x_at(doc, row, col),
                |row| origin.y + (row + 1) as f32 * row_h,
                live_spans,
            );
        }
        if !view.spell.misses.is_empty() {
            crate::lsp_ui::paint_waves(
                &painter,
                doc,
                &lay,
                view.spell.misses.iter().copied(),
                crate::spell::SQUIGGLE,
                tab,
                first..last,
                |row, col| origin.x + text_left + x_at(doc, row, col),
                |row| origin.y + (row + 1) as f32 * row_h,
                live_spans,
            );
        }
        if !view.deceptive.marks.is_empty() {
            crate::deceptive::paint(
                &painter,
                doc,
                &lay,
                &view.deceptive,
                tab,
                first..last,
                |row, col| origin.x + text_left + x_at(doc, row, col),
                |row| origin.y + row as f32 * row_h,
                live_spans,
            );
        }
        if !view.lsp.virtual_text.is_empty() {
            crate::lsp_ui::paint_virtual_text(
                &painter,
                doc,
                &lay,
                &view.lsp,
                tab,
                first..last,
                |row, col| origin.x + text_left + x_at(doc, row, col),
                |row| origin.y + row as f32 * row_h,
                &font,
                k.fg.gamma_multiply(0.45),
            );
        }
        // ---- git: inline blame and the actions of merge conflicts ----------
        if !view.rtl {
            let small = FontId::new(font.size * 0.9, font.family.clone());
            let weak = k.fg.gamma_multiply(0.45);
            let end_of = |line: usize| {
                let (row, col) = lay.locate(doc, doc.line_end(line), tab);
                let (at, ..) = place_of(doc, row, col + 3);
                (row, at.x, at.y)
            };
            // (a conflict's first line has its actions there)
            let on_conflict = |l: usize| {
                let list = view.conflicts.as_ref();
                list.is_some_and(|c| c.iter().any(|c| c.start == l))
            };
            if let Some((line, text, tip)) = view.git_blame.clone().filter(|_| !pf.zen) {
                if line < doc.len_lines() && !on_conflict(line) {
                    let (row, mut x, y) = end_of(line);
                    // after an inlay hint or code lens of the line
                    if let Some((_, t)) = view.lsp.virtual_text.iter().find(|(l, _)| *l == line) {
                        x += (t.chars().count() + 2) as f32 * ch * 0.9;
                    }
                    if (first..last).contains(&row) {
                        let r = painter.text(
                            pos2(x, y + lead + font.size * 0.05),
                            Align2::LEFT_TOP,
                            text,
                            small.clone(),
                            weak,
                        );
                        ui.interact(r, id.with("git_blame"), egui::Sense::hover())
                            .on_hover_text(tip);
                    }
                }
            }
            if let Some(list) = &conflicts {
                for (i, c) in list.iter().enumerate() {
                    if c.start >= doc.len_lines() {
                        continue;
                    }
                    let (row, mut x, y) = end_of(c.start);
                    if !(first..last).contains(&row) {
                        continue;
                    }
                    for (n, how) in crate::git::conflicts::Resolve::ALL.into_iter().enumerate() {
                        if n > 0 {
                            let r = painter.text(
                                pos2(x, y),
                                Align2::LEFT_TOP,
                                "|",
                                small.clone(),
                                weak,
                            );
                            x = r.right() + char_w * 0.6;
                        }
                        let r = painter.text(
                            pos2(x, y + lead + font.size * 0.05),
                            Align2::LEFT_TOP,
                            how.label(),
                            small.clone(),
                            k.fg.gamma_multiply(0.7),
                        );
                        let resp = ui
                            .interact(r, id.with(("conflict", i, n)), egui::Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        crate::a11y::button(&resp, how.label());
                        if resp.hovered() {
                            painter.line_segment(
                                [r.left_bottom(), r.right_bottom()],
                                Stroke::new(1.0, k.fg.gamma_multiply(0.7)),
                            );
                        }
                        if resp.clicked() {
                            view.conflict_clicked = Some((i, how));
                        }
                        x = r.right() + char_w * 0.6;
                    }
                }
            }
        }
        match hover.filter(|p| !in_margin(*p)) {
            Some(p) if ui.input(|i| i.pointer.time_since_last_movement()) > 0.5 => {
                let pos = hit(p, doc);
                if view.lsp.hover_sent != Some(pos) {
                    view.lsp.hover_sent = Some(pos);
                    view.lsp.hover_at = Some(pos);
                }
                let remarks = view.grammar.tooltip(pos);
                let hidden = view.deceptive.tooltip(doc, pos);
                let texts = [hidden, crate::lsp_ui::tooltip_text(&view.lsp, pos), remarks];
                let text = texts.into_iter().flatten().collect::<Vec<_>>().join("\n\n");
                if !text.is_empty() {
                    resp.clone().on_hover_ui_at_pointer(|ui| {
                        ui.set_max_width(560.0);
                        ui.label(egui::RichText::new(text).monospace());
                    });
                }
            }
            Some(_) => {
                view.lsp.hover_sent = None;
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(550));
            }
            None => view.lsp.hover_sent = None,
        }
        if let Some(tip) = &decor_tip {
            resp.clone().on_hover_ui_at_pointer(|ui| {
                ui.set_max_width(480.0);
                ui.label(tip.as_ref());
            });
        }

        let in_code = |row: usize| {
            let kind =
                |b: &std::sync::Arc<crate::live_markdown::Blocks>| b.kind(lay.line_of_row(row).0);
            live_blocks
                .as_ref()
                .is_some_and(|b| crate::live_markdown::is_code(kind(b)))
        };
        // ---- matching braces ------------------------------------------------
        // (Preferences > Performance can turn it off in a large file)
        if let Some(brace) = doc.brace_near(caret).filter(|_| !pf.no_brace_match) {
            // looked for once: it can be megabytes away
            let key = (doc.lineage(), doc.revision(), brace);
            let known = view.brace_match.filter(|(k, _)| *k == key);
            let (_, other) = known.unwrap_or_else(|| (key, doc.matching_brace(brace)));
            view.brace_match = Some((key, other));
            // red for a matched pair, dark red for a brace without partner
            let colour = if other.is_some() {
                k.brace
            } else {
                k.bad_brace
            };
            for pos in [Some(brace), other].into_iter().flatten() {
                let (r, col) = screen_locate(&lay, doc, pos, tab, rtl, true);
                if !(first..last).contains(&r) {
                    continue;
                }
                let (at, char_w, row_h) = place_of(doc, r, col);
                let (x, y) = (at.x, at.y);
                let flow = flow_at(r);
                // (no brace of a line drawn rendered)
                if face.is_some() && flow.is_none() && !in_code(r) {
                    continue;
                }
                let own = flow_font(&flow, col, &face);
                let lead = own.as_ref().map_or(lead, |_| match flow.as_ref() {
                    Some(f) if f.scale == 1.0 => face_lead,
                    _ => lead,
                });
                let font = match live_band {
                    _ if own.is_some() => own.as_ref().unwrap_or(&font),
                    Some(b) if b.row == r => &live_font,
                    _ => &font,
                };
                let cell = Rect::from_min_size(at, egui::vec2(char_w, row_h));
                let bg = if doc.line_of(pos) == caret_line
                    && pf.current_line == LineIndicator::Highlight
                {
                    k.current_line
                } else {
                    k.bg
                };
                painter.rect_filled(cell, 0.0, bg);
                let ch = doc.slice(pos, pos + 1);
                // drawn twice, one pixel apart: the bold of the brace style
                painter.text(
                    pos2(x, y + lead),
                    Align2::LEFT_TOP,
                    &ch,
                    font.clone(),
                    colour,
                );
                painter.text(
                    pos2(x + 0.6, y + lead),
                    Align2::LEFT_TOP,
                    &ch,
                    font.clone(),
                    colour,
                );
            }
        }

        // ---- caret -------------------------------------------------------
        let (caret_row, caret_col) = screen_locate(&lay, doc, caret, tab, rtl, false);
        let (caret_at, _, caret_h) = place_of(doc, caret_row, caret_col);
        // where the text goes that an input method composes
        let virtual_n = virtual_cols(doc, view);
        let compose_x = place_of(doc, caret_row, caret_col + virtual_n).0.x;
        let (caret_x, caret_y) = (caret_at.x, caret_at.y);
        view.text_rect = Some(clip);
        view.caret_rect = Some(Rect::from_min_max(
            pos2(caret_x, caret_y),
            pos2(caret_x + 1.0, caret_y + caret_h),
        ))
        .filter(|r| clip.intersects(*r));
        if focused {
            // Tell the platform that text is being edited here and where
            // the caret is: input methods open next to it, and a phone
            // shows its keyboard.
            // while composing, the input method's own caret in the
            // composition: its candidate list opens under the clause
            let x = match &view.preedit_range {
                Some(r) if !view.preedit.is_empty() => {
                    let cols = col_of(&view.preedit, r.end, tab);
                    let before: String = view.preedit.chars().take(r.end).collect();
                    let scale = live_band.filter(|b| b.row == caret_row);
                    let w = scale.map_or(char_w, |b| char_w * b.scale);
                    compose_x + advances.map_or(cols as f32 * w, |_| wide_of(&before))
                }
                _ => caret_x,
            };
            let cursor = Rect::from_min_max(pos2(x, caret_y), pos2(x + 1.0, caret_y + caret_h));
            ui.output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput {
                    purpose: egui::IMEPurpose::Normal,
                    rect: clip,
                    cursor_rect: cursor.intersect(clip),
                    should_interrupt_composition: false,
                });
            });
        }
        // while composing, the composition shows the input method's caret
        if focused && view.preedit.is_empty() {
            // every caret, the main one included; in a column selection
            // they stand in its column, past short lines too
            // (row, column, and the character a block caret covers)
            let block =
                view.vim_block || matches!(pf.caret, CaretShape::Block | CaretShape::BlockAfter);
            let carets: Vec<(usize, usize, Option<usize>)> = match view.rect {
                Some(r) => r
                    .lines()
                    .map(|line| {
                        let pos = pos_at_col(doc, line, r.caret.1, tab);
                        let (row, col) = screen_locate(&lay, doc, pos, tab, rtl, false);
                        let (_, at) = line_col(doc, pos, tab);
                        (row, col + r.caret.1.saturating_sub(at), None)
                    })
                    .collect(),
                None => doc
                    .selections()
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        // "Block" covers the last selected character when
                        // the selection ends at the caret, "Block After"
                        // the one after it
                        let inside = (view.vim_block || pf.caret == CaretShape::Block)
                            && !s.is_empty()
                            && s.caret > s.anchor;
                        let pos = if inside { s.caret - 1 } else { s.caret };
                        let (row, col) = screen_locate(&lay, doc, pos, tab, rtl, block);
                        // the main caret may stand in virtual space
                        let extra = if i == 0 { virtual_n } else { 0 };
                        (row, col + extra, (extra == 0).then_some(pos))
                    })
                    .collect(),
            };
            // Caret Settings > Blink rate: on for half the period, off for
            // the other half; the slowest end does not blink
            let now = ui.input(|i| i.time);
            let half = match crate::motion::off() {
                true => 0,
                false => pf.blink_ms as u64,
            };
            let (on, left) = blink(view, (doc.revision(), doc.sel.caret), now, half);
            if let Some(left) = left {
                // drawn again when it turns on or off, not in between: an
                // idle window should cost nothing
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(left + 1));
            }
            for (row, col, under) in carets {
                if !on || !(first..last).contains(&row) {
                    continue;
                }
                let (at, char_w, row_h) = place_of(doc, row, col);
                let (x, y) = (at.x.round(), at.y);
                let flow = flow_at(row);
                let own = flow_font(&flow, col, &face);
                let lead = own.as_ref().map_or(lead, |_| match flow.as_ref() {
                    Some(f) if f.scale == 1.0 => face_lead,
                    _ => lead,
                });
                let font = match live_band {
                    _ if own.is_some() => own.as_ref().unwrap_or(&font),
                    Some(b) if b.row == row => &live_font,
                    _ => &font,
                };
                // the character the caret is on, and the columns it takes
                let ch = under
                    .filter(|p| *p < doc.line_end(doc.line_of(*p)))
                    .map(|p| doc.slice(p, doc.next_pos(p)));
                let cell_w = match ch.as_deref() {
                    None | Some("\t") => char_w,
                    Some(c) => {
                        let cols = col_of(c, usize::MAX, tab).max(1);
                        x_at(doc, row, col + cols) - x_at(doc, row, col)
                    }
                };
                if view.overtype {
                    // overtype shows a bar under the character
                    painter.line_segment(
                        [pos2(x, y + row_h - 1.0), pos2(x + cell_w, y + row_h - 1.0)],
                        Stroke::new(2.0, k.caret),
                    );
                } else if block {
                    // the character in the background colour on the caret's
                    painter.rect_filled(
                        Rect::from_min_size(pos2(x, y), vec2(cell_w, row_h)),
                        0.0,
                        k.caret,
                    );
                    if let Some(ch) = ch.filter(|c| c != "\t") {
                        painter.text(
                            pos2(x + cell_w / 2.0, y + lead),
                            Align2::CENTER_TOP,
                            &ch,
                            crate::editor_font::emoji_of(font)
                                .filter(|_| egui::epaint::text::has_emoji_presentation(&ch))
                                .unwrap_or_else(|| font.clone()),
                            k.bg,
                        );
                    }
                } else if let CaretShape::Line(w @ 1..) = pf.caret {
                    let w = w as f32;
                    painter.rect_filled(
                        Rect::from_min_size(pos2(x - (w / 2.0).floor(), y), vec2(w, row_h)),
                        0.0,
                        k.caret,
                    );
                }
            }
            // where dragged text would go
            if let (Some(DragMode::Move), Some(to)) = (view.drag, view.drop_at) {
                let (row, col) = screen_locate(&lay, doc, to, tab, rtl, false);
                if (first..last).contains(&row) {
                    let (at, _, row_h) = place_of(doc, row, col);
                    let (x, y) = (at.x.round(), at.y);
                    painter
                        .line_segment([pos2(x, y), pos2(x, y + row_h)], Stroke::new(1.0, k.caret));
                }
            }
        }

        // ---- the others in a shared document ------------------------------
        let pointer = ui.input(|i| i.pointer.hover_pos()).map(flip);
        for peer in &view.peers {
            for (i, &(_, at)) in peer.sels.iter().enumerate() {
                let at = at.min(doc.len_chars());
                let (row, col) = screen_locate(&lay, doc, at, tab, rtl, false);
                if !(first..last).contains(&row) {
                    continue;
                }
                let (at, _, row_h) = place_of(doc, row, col);
                let (x, y) = (at.x.round(), at.y);
                if x < clip.left() + gutter_w {
                    continue;
                }
                let bar = Rect::from_min_size(pos2(x - 1.0, y), vec2(2.0, row_h));
                painter.rect_filled(bar, 0.0, peer.colour);
                // the name, for a moment after they moved and under the
                // mouse; else a small flag
                let near = pointer.is_some_and(|p| bar.expand(6.0).contains(p));
                if i > 0 || !(peer.named || near) {
                    let flag = Rect::from_min_size(pos2(x - 2.0, y), vec2(4.0, 4.0));
                    painter.rect_filled(flag, 1.0, peer.colour);
                    continue;
                }
                let ink = if peer.colour.intensity() > 0.55 {
                    Color32::BLACK
                } else {
                    Color32::WHITE
                };
                let name =
                    painter.layout_no_wrap(peer.name.clone(), FontId::proportional(11.0), ink);
                let size = name.size() + vec2(8.0, 2.0);
                // above the caret; under it on the first row
                let top = if y - size.y >= clip.top() {
                    y - size.y
                } else {
                    y + row_h
                };
                let tag = Rect::from_min_size(pos2(x - 1.0, top), size);
                painter.rect_filled(tag, 2.0, peer.colour);
                painter.galley(tag.min + vec2(4.0, 1.0), name, ink);
            }
        }

        // ---- input method composition -----------------------------------
        // What is being composed, in the room made for it at the caret:
        // underlined, the clause being converted with a thick line, and the
        // input method's caret
        if focused && !view.preedit.is_empty() && (first..last).contains(&caret_row) {
            let row_h = caret_h;
            let (font, grid) = match live_band {
                Some(b) if b.row == caret_row => (&live_font, live_grid),
                _ => (&font, grid),
            };
            let char_w = grid.col;
            let chars: Vec<char> = view.preedit.chars().collect();
            let cols = col_of(&view.preedit, chars.len(), tab);
            let cells = row_cells(&chars, 0, 0, &[], tab, 0, cols, k.fg, &s.font_style);
            let mut width = |c: char| ui.fonts_mut(|f| f.glyph_width(font, c));
            let mut shape = |s: &str, f: &FontId| {
                ui.fonts_mut(|x| x.layout_no_wrap(s.to_string(), f.clone(), k.fg))
                    .size()
                    .x
            };
            let laid = rows_look.look(caret_row).map(|l| {
                let l = proportional::Look { rtl: false, ..l };
                (Row::new(&l, &cells, (0, cols), None), l.advances)
            });
            let text = match &laid {
                Some((row, _)) => row.text.clone(),
                None => {
                    let job = grid_job(
                        &cells,
                        (0, cols),
                        false,
                        grid,
                        &mut width,
                        &mut shape,
                        font,
                        None,
                    );
                    vec![(0.0, painter.layout_job(job))]
                }
            };
            let left = compose_x;
            let x_at = |n: usize| {
                let col = col_of(&view.preedit, n, tab);
                left + match &laid {
                    Some((row, a)) => row.x(doc, 0, col, (a, tab)),
                    None => col as f32 * char_w,
                }
            };
            let r = Rect::from_min_max(
                pos2(left, caret_y),
                pos2(x_at(chars.len()), caret_y + row_h),
            );
            if rtl || view.rect.is_some() {
                // no room was made: over the text
                painter.rect_filled(r, 0.0, k.bg);
            }
            for (x, galley) in text {
                painter.galley(r.min + vec2(x, lead), galley, k.fg);
            }
            let under = r.bottom() - 1.0;
            painter.line_segment(
                [pos2(r.left(), under), pos2(r.right(), under)],
                Stroke::new(1.0, k.fg),
            );
            if let Some(range) = view.preedit_range.clone() {
                if range.end > range.start {
                    painter.line_segment(
                        [pos2(x_at(range.start), under), pos2(x_at(range.end), under)],
                        Stroke::new(2.5, k.fg),
                    );
                }
                let x = x_at(range.end).round();
                painter.line_segment(
                    [pos2(x, r.top()), pos2(x, r.bottom())],
                    Stroke::new(1.0, k.caret),
                );
            }
        }

        // ---- AI completion (crate::ai_complete) ---------------------------
        // grey text at the caret, in the room made for its first line; the
        // lines after it over the text below, on the editor's background
        if let Some(g) = &ghost {
            if (first..last).contains(&caret_row) {
                let grey = k.fg.gamma_multiply(0.5);
                let line = doc.line_of(caret);
                let before = crate::long_line::col(doc, line, caret - doc.line_start(line), tab);
                let mut lines = g.text.split('\n');
                let first_line = lines.next().unwrap_or_default();
                let shown = expand_tabs(before, first_line, tab);
                if g.over > 0 {
                    // what it takes the place of is not shown twice
                    let over = doc.slice(caret, caret + g.over);
                    let cols = expand_tabs(before, &over, tab).chars().count();
                    let (x, end) = match advances {
                        Some(_) => {
                            let x = caret_x + wide_of(&shown);
                            (x, x + wide_of(&expand_tabs(before, &over, tab)))
                        }
                        None => {
                            let x = caret_x + shown.chars().count() as f32 * char_w;
                            (x, x + cols as f32 * char_w)
                        }
                    };
                    let r = Rect::from_min_max(pos2(x, caret_y), pos2(end, caret_y + caret_h))
                        .intersect(clip);
                    painter.rect_filled(r, 0.0, k.bg);
                    if pf.current_line == LineIndicator::Highlight {
                        painter.rect_filled(r, 0.0, k.current_line);
                    }
                }
                if !shown.is_empty() {
                    painter.text(
                        pos2(caret_x, caret_y + lead),
                        Align2::LEFT_TOP,
                        shown,
                        match live_band {
                            Some(b) if b.row == caret_row => live_font.clone(),
                            _ => font.clone(),
                        },
                        grey,
                    );
                }
                let rest: Vec<String> = lines.map(|l| expand_tabs(0, l, tab)).collect();
                if !rest.is_empty() {
                    let left = origin.x + text_left;
                    let top = caret_y + caret_h;
                    let wide = |l: &String| match advances {
                        Some(_) => wide_of(l),
                        None => l.chars().count() as f32 * char_w,
                    };
                    let widest = rest.iter().map(wide).fold(0.0, f32::max);
                    let r = Rect::from_min_size(
                        pos2(left - 2.0, top),
                        vec2(widest + 2.0 * ch + 4.0, rest.len() as f32 * row_h),
                    )
                    .intersect(clip);
                    painter.rect_filled(r, 2.0, k.bg);
                    painter.line_segment(
                        [pos2(r.left(), r.top()), pos2(r.left(), r.bottom())],
                        Stroke::new(2.0, grey),
                    );
                    for (n, l) in rest.iter().enumerate() {
                        painter.text(
                            pos2(left, top + n as f32 * row_h + lead),
                            Align2::LEFT_TOP,
                            l,
                            font.clone(),
                            grey,
                        );
                    }
                }
            }
        }

        // ---- the predicted next edit (crate::ai_complete) ----------------
        // what goes away on red, the lines as they become in a green box
        // beside or under it, and the key that takes it
        let next = view
            .next_edit
            .clone()
            .filter(|n| ghost.is_none() && focused && !rtl && n.live(doc, view));
        if let Some(n) = &next {
            let (from, to) = (n.edit.start, n.edit.end);
            let (from_line, to_line) = (doc.line_of(from), doc.line_of(to));
            let red = Color32::from_rgba_unmultiplied(225, 60, 60, 70);
            let green = Color32::from_rgb(46, 160, 87);
            let small = FontId::proportional((row_h * 0.6).clamp(9.0, 13.0));
            let chip = |at: egui::Pos2, text: String| {
                let ink = painter.layout_no_wrap(text, small.clone(), Color32::WHITE);
                let r = Rect::from_min_size(at, ink.size() + vec2(10.0, 4.0));
                // inside the text area, also when the line is long
                let r = r.translate(vec2((clip.right() - 4.0 - r.right()).min(0.0), 0.0));
                painter.rect_filled(r, 3.0, Color32::from_rgb(36, 125, 68));
                painter.galley(r.min + vec2(5.0, 2.0), ink, Color32::WHITE);
            };
            let (first_row, _) = screen_locate(&lay, doc, from, tab, rtl, false);
            let (last_row, _) = screen_locate(&lay, doc, to, tab, rtl, false);
            // on screen whole, the partly shown rows at the edges aside
            let above = origin.y + (first_row as f32 + 0.5) * row_h < clip.top();
            let below = origin.y + (first_row as f32 + 0.5) * row_h > clip.bottom();
            if above || below {
                let text = format!(
                    "{} Tab: next edit in line {}",
                    if above { '\u{25B2}' } else { '\u{25BC}' },
                    from_line + 1
                );
                let y = match above {
                    true => clip.top() + 6.0,
                    false => clip.bottom() - small.size - 14.0,
                };
                chip(pos2(clip.center().x - 60.0, y), text);
            } else {
                for line in from_line..=to_line {
                    let a = from.max(doc.line_start(line));
                    let b = to.min(doc.line_end(line));
                    if a >= b {
                        continue;
                    }
                    let (r0, c0) = screen_locate(&lay, doc, a, tab, rtl, false);
                    let (r1, c1) = screen_locate(&lay, doc, b, tab, rtl, false);
                    for row in (r0..=r1).filter(|r| (first..last).contains(r)) {
                        let (p, _, tall) = place_of(doc, row, if row == r0 { c0 } else { 0 });
                        let right = match row == r1 {
                            true => place_of(doc, row, c1).0.x,
                            false => clip.right(),
                        };
                        let r = Rect::from_min_max(p, pos2(right, p.y + tall));
                        painter.rect_filled(r, 2.0, red);
                    }
                }
                // the lines as they become
                let head = doc.slice(doc.line_start(from_line), from);
                let tail = doc.slice(to, doc.line_end(to_line));
                let whole = format!("{head}{}{tail}", n.edit.text);
                let mut lines: Vec<String> =
                    whole.split('\n').map(|l| expand_tabs(0, l, tab)).collect();
                // whole lines put in or taken out: not the line after them
                if n.edit.text.ends_with('\n') || (n.edit.text.is_empty() && to_line > from_line) {
                    lines.pop();
                }
                let hint = if n.at_caret(doc) {
                    "Tab"
                } else {
                    "Tab: go there"
                };
                let (end_row, end_col) =
                    screen_locate(&lay, doc, doc.line_end(to_line), tab, rtl, false);
                let (end_at, _, _) = place_of(doc, end_row, end_col);
                if lines.is_empty() {
                    chip(end_at + vec2(char_w, 1.0), format!("{hint} (delete)"));
                } else {
                    let single = lines.len() == 1;
                    let indent = |l: &str| l.chars().take_while(|c| *c == ' ').count();
                    let shared = lines
                        .iter()
                        .filter(|l| !l.trim().is_empty())
                        .map(|l| indent(l))
                        .min()
                        .unwrap_or(0);
                    let texts: Vec<String> = lines
                        .iter()
                        .map(|l| l.chars().skip(shared).collect())
                        .collect();
                    let galleys: Vec<_> = texts
                        .iter()
                        .map(|l| painter.layout_no_wrap(l.clone(), font.clone(), k.fg))
                        .collect();
                    let wide = galleys.iter().map(|g| g.size().x).fold(char_w, f32::max);
                    let size = vec2(wide + 8.0, texts.len() as f32 * row_h);
                    // a single line stands beside the old one if there is room
                    let beside = pos2(end_at.x + 2.0 * char_w, end_at.y);
                    let chip_w = 90.0;
                    let at = if single && beside.x + size.x + chip_w < clip.right() {
                        beside
                    } else {
                        let left = origin.x + text_left + shared as f32 * char_w - 4.0;
                        // lines put in before a line stand over it
                        let row = match from == to && n.edit.text.ends_with('\n') {
                            true => first_row,
                            false => last_row.max(end_row) + 1,
                        };
                        let y = origin.y + row as f32 * row_h;
                        // no room under the last line on screen: above
                        if y + size.y > clip.bottom()
                            && first_row as f32 * row_h + origin.y - size.y > clip.top()
                        {
                            pos2(left, origin.y + first_row as f32 * row_h - size.y)
                        } else {
                            pos2(left, y)
                        }
                    };
                    let r = Rect::from_min_size(at, size);
                    painter.rect_filled(r, 3.0, k.bg);
                    painter.rect_filled(r, 3.0, green.gamma_multiply(0.18));
                    // what is new in a single line
                    if single && !n.edit.text.is_empty() {
                        let head = expand_tabs(0, &head, tab);
                        let c0 = head.chars().count().saturating_sub(shared);
                        let c1 = c0
                            + expand_tabs(col_of(&head, usize::MAX, tab), &n.edit.text, tab)
                                .chars()
                                .count();
                        let g = &galleys[0];
                        let x = |c: usize| {
                            let c = egui::text::CCursor::new(c);
                            r.left() + 4.0 + g.pos_from_cursor(c).left()
                        };
                        let part = Rect::from_x_y_ranges(x(c0)..=x(c1), r.y_range());
                        painter.rect_filled(part, 2.0, green.gamma_multiply(0.35));
                    }
                    painter.rect_stroke(r, 3.0, Stroke::new(1.0, green), egui::StrokeKind::Inside);
                    for (i, g) in galleys.into_iter().enumerate() {
                        painter.galley(at + vec2(4.0, i as f32 * row_h + lead), g, k.fg);
                    }
                    chip(pos2(r.right() + 4.0, r.top() + 1.0), hint.to_string());
                }
            }
        }

        // ---- completion list (language server) ---------------------------
        if let Some(list) = view.lsp.completion.as_ref() {
            let (row, col) = screen_locate(&lay, doc, list.word_start.min(caret), tab, rtl, false);
            let (at, _, tall) = place_of(doc, row, col);
            let (x, y) = (at.x - 22.0, at.y + tall);
            if (first..last).contains(&row) {
                let at = pos2(x.max(clip.left()), y);
                if let Some(i) = crate::lsp_ui::completion_popup(ui, list, at, &font) {
                    view.lsp.accept = Some(i);
                }
            }
        }

        // ---- what a Notepad++ plugin opened -------------------------------
        let place = |pos: usize| {
            let (row, col) = screen_locate(&lay, doc, pos.min(doc.len_chars()), tab, rtl, false);
            let (at, _, tall) = place_of(doc, row, col);
            (first..last)
                .contains(&row)
                .then_some((at.x, egui::Rangef::new(at.y, at.y + tall)))
        };
        let popups = &mut view.popups;
        if let Some((x, row)) = popups.list.as_ref().and_then(|l| place(l.word_start)) {
            crate::npp::popup::draw_list(ui, popups, doc, x, row, &font, ch, id);
        }
        if let Some((x, row)) = popups.tip.as_ref().and_then(|t| place(t.at)) {
            crate::npp::popup::draw_tip(ui, popups, x, row, &font, ch, id);
        }
        if popups.waiting() {
            ui.ctx().request_repaint();
        }

        // ---- function parameters hint -------------------------------------
        if let Some(tip) = view.lsp.calltip.as_ref() {
            let (row, col) =
                screen_locate(&lay, doc, tip.open.min(doc.len_chars()), tab, rtl, false);
            if (first..last).contains(&row) {
                let (at, _, tall) = place_of(doc, row, col);
                let x = at.x.max(clip.left() + gutter_w);
                let y = at.y + tall + 2.0;
                let n = tip.signatures.len();
                let text = if n > 1 {
                    format!(
                        "\u{25B2} {} of {} \u{25BC} {}",
                        tip.current + 1,
                        n,
                        tip.signatures[tip.current]
                    )
                } else {
                    tip.signatures[tip.current].clone()
                };
                // the parameter the caret is in, in bold blue
                let skip = text.chars().count() - tip.signatures[tip.current].chars().count();
                let galley = match tip.param {
                    Some((a, b)) if b > a => {
                        use egui::text::{LayoutJob, TextFormat};
                        let mut job = LayoutJob::default();
                        let chars: Vec<char> = text.chars().collect();
                        let (a, b) = ((a + skip).min(chars.len()), (b + skip).min(chars.len()));
                        let plain = TextFormat::simple(font.clone(), Color32::from_gray(0x20));
                        let strong =
                            TextFormat::simple(font.clone(), Color32::from_rgb(0x00, 0x40, 0xC0));
                        let part = |x: usize, y: usize| chars[x..y].iter().collect::<String>();
                        job.append(&part(0, a), 0.0, plain.clone());
                        job.append(&part(a, b), 0.0, strong);
                        job.append(&part(b, chars.len()), 0.0, plain);
                        painter.layout_job(job)
                    }
                    _ => painter.layout_no_wrap(text, font.clone(), Color32::from_gray(0x20)),
                };
                let r = Rect::from_min_size(pos2(x, y), galley.size() + vec2(8.0, 4.0));
                painter.rect_filled(r, 0.0, Color32::from_rgb(0xFF, 0xFF, 0xE1));
                painter.rect_stroke(
                    r,
                    0.0,
                    Stroke::new(1.0, Color32::from_gray(0x60)),
                    egui::StrokeKind::Inside,
                );
                painter.galley(r.min + vec2(4.0, 2.0), galley, Color32::from_gray(0x20));
            }
        }

        // ---- margins (stay put while scrolling horizontally) -------------
        let gx = clip.left();
        painter.rect_filled(
            Rect::from_min_max(pos2(gx, clip.top()), pos2(gx + fold_left, clip.bottom())),
            0.0,
            k.margin_bg,
        );
        if fold_w > 0.0 {
            painter.rect_filled(
                Rect::from_min_max(
                    pos2(gx + fold_left, clip.top()),
                    pos2(gx + gutter_w, clip.bottom()),
                ),
                0.0,
                k.fold_margin,
            );
        }
        let levels = view
            .folds
            .as_ref()
            .map(|f| f.2.clone())
            .filter(|_| fold_w > 0.0);
        let folded = doc.folded_lines();
        let hidden_ranges = doc.hidden_ranges();
        if let Some(levels) = &levels {
            let rows: Vec<(f32, usize, f32)> = numbered
                .iter()
                .map(|&(y, line)| (y, line, lay.row_count(line).max(1) as f32 * row_h))
                .collect();
            let margin = crate::fold_margin::Margin {
                left: gx + fold_left,
                width: fold_w,
                row_h,
                style: pf.fold_style,
                fg: k.fold_fg,
                fill: k.fold_fill,
                active: k.fold_active,
                text_left: gx + gutter_w,
                right: clip.right(),
                fold_line: k.margin_fg,
            };
            crate::fold_margin::paint(
                &painter,
                &margin,
                levels,
                &rows,
                &folded,
                &hidden_ranges,
                doc.line_of(doc.sel.caret),
            );
        }
        if let Some(p) = &proposal {
            let margin_look = crate::proposal::Look {
                ink: k.margin_fg,
                ..new_look.clone()
            };
            let (x, top) = (new_margin, origin.y - put_in);
            p.paint_margin(&painter, &p.above, x, top, &margin_look);
            for (&line, rows) in &p.under {
                if let Some(y) = new_rows_of(line) {
                    p.paint_margin(&painter, rows, x, y, &margin_look);
                }
            }
            for line in lay.line_of_row(first).0..=lay.line_of_row(last.max(1) - 1).0 {
                if p.removed.contains_key(&line) {
                    let y = origin.y + lay.row_of_line(line) as f32 * row_h;
                    let end = y + lay.row_count(line) as f32 * row_h;
                    let band = Rect::from_x_y_ranges(x, y..=end);
                    painter.rect_filled(band, 0.0, p.colours(false).0);
                }
            }
        }
        // View > Compare > Modern Look: a plugin's changed lines, along all
        // rows of a wrapped one
        if let Some(p) = plugin
            .as_ref()
            .filter(|p| p.lines.values().any(|l| l.bar.is_some()))
        {
            let seen = lay.line_of_row(first).0..=lay.line_of_row(last.max(1) - 1).0;
            for (&line, look) in p.lines.range(seen) {
                let Some(bar) = look.bar.filter(|_| lay.row_count(line) > 0) else {
                    continue;
                };
                let y = origin.y + lay.row_of_line(line) as f32 * row_h;
                // (a heading of a rendered note has a row more)
                let tall = live_blocks.as_ref().is_some_and(|b| b.is_tall(line));
                let rows = y..=y + (lay.row_count(line) + tall as usize) as f32 * row_h;
                if let Some(tint) = look.background {
                    painter.rect_filled(Rect::from_x_y_ranges(new_margin, rows.clone()), 0.0, tint);
                }
                let x = gx + number_w + 2.0;
                painter.rect_filled(Rect::from_x_y_ranges(x..=x + 3.0, rows), 0.0, bar);
            }
        }
        // the bars, along all rows of a wrapped line
        use crate::git::LineMark;
        let git_x = gx + number_w + mark_w + history_w;
        let git_mark = |line: usize| git_marks.as_ref().and_then(|m| m.get(&line)).copied();
        for (rows, line) in barred {
            let bar = |x: f32, w: f32, colour: Color32| {
                let r = Rect::from_x_y_ranges(x..=x + w - 1.0, rows);
                painter.rect_filled(r, 0.0, colour);
            };
            // Change History: orange until saved, then green
            if let Some(saved) = changed.get(&line).filter(|_| history_w > 0.0) {
                bar(gx + number_w + mark_w, history_w, history_colour(*saved));
            }
            // Git: green added, blue modified
            match git_mark(line) {
                Some(LineMark::Added) => bar(git_x, git_w, Color32::from_rgb(0x2E, 0xA0, 0x43)),
                Some(LineMark::Modified) => bar(git_x, git_w, Color32::from_rgb(0x3B, 0x82, 0xD6)),
                Some(LineMark::Deleted) | None => {}
            }
            // Coverage: green ran, red did not, yellow in part
            if let Some(c) = coverage.as_ref().and_then(|m| m.get(&line)) {
                bar(gx + cover_left, cover_w, c.colour());
            }
        }
        for (y, line) in numbered {
            // View > Hide Lines: arrows on the lines around hidden ones
            for &(a, b) in &hidden_ranges {
                let colour = Color32::from_rgb(0x00, 0x80, 0xFF);
                if a > 0 && line == a - 1 {
                    let x = gx + number_w + 2.0;
                    painter.add(egui::Shape::convex_polygon(
                        vec![
                            pos2(x, y + row_h - 6.0),
                            pos2(x + 12.0, y + row_h - 6.0),
                            pos2(x + 6.0, y + row_h - 1.0),
                        ],
                        colour,
                        Stroke::NONE,
                    ));
                }
                if line == b + 1 {
                    let x = gx + number_w + 2.0;
                    painter.add(egui::Shape::convex_polygon(
                        vec![
                            pos2(x, y + 6.0),
                            pos2(x + 6.0, y + 1.0),
                            pos2(x + 12.0, y + 6.0),
                        ],
                        colour,
                        Stroke::NONE,
                    ));
                }
            }
            // Git: a red wedge where lines went
            if git_mark(line) == Some(LineMark::Deleted) {
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        pos2(git_x, y - 3.0),
                        pos2(git_x + git_w + 1.0, y),
                        pos2(git_x, y + 3.0),
                    ],
                    Color32::from_rgb(0xD0, 0x40, 0x40),
                    Stroke::NONE,
                ));
            }
            let test = test_marks
                .as_ref()
                .and_then(|m| m.get(&line).copied())
                .unwrap_or_default();
            if test != crate::test_explorer::Status::None {
                crate::test_explorer::paint_status(
                    &painter,
                    pos2(gx + run_left + 7.0, y + row_h / 2.0),
                    (row_h / 2.0 - 2.0).clamp(3.0, 6.0),
                    test,
                    k.margin_fg,
                );
            } else if run_marks.as_ref().is_some_and(|m| m.contains(&line))
                || test_marks.as_ref().is_some_and(|m| m.contains_key(&line))
            {
                let x = gx + run_left + 3.0;
                let mid = y + row_h / 2.0;
                let h = (row_h / 2.0 - 2.0).clamp(3.0, 5.0);
                painter.add(egui::Shape::convex_polygon(
                    vec![pos2(x, mid - h), pos2(x + h * 1.7, mid), pos2(x, mid + h)],
                    Color32::from_rgb(0x2E, 0xA0, 0x43),
                    Stroke::NONE,
                ));
            }
            if number_w > 0.0 {
                painter.text(
                    pos2(gx + number_w - 4.0, y + lead),
                    Align2::RIGHT_TOP,
                    (line + 1).to_string(),
                    font.clone(),
                    k.margin_fg,
                );
            }
            if let Some(look) = plugin_line(line) {
                let x = if mark_w > 0.0 { gx + number_w } else { gx };
                let r = Rect::from_min_size(pos2(x, y), vec2(16.0, row_h));
                let image = look
                    .image
                    .and_then(|k| plugin.as_ref().and_then(|p| p.images.get(&k)));
                match (image, look.symbol) {
                    (Some(img), _) => paint_marker_image(&painter, r, img),
                    (None, Some(sym)) => paint_margin_symbol(&painter, r, sym),
                    _ => {}
                }
            }
            if mark_w > 0.0 && bookmarks.contains(&line) {
                let c = pos2(gx + number_w + 8.0, y + row_h / 2.0);
                let r = (row_h / 2.0 - 2.0).min(6.0);
                painter.circle_filled(c, r, BOOKMARK);
                painter.circle_filled(
                    c + egui::vec2(-r * 0.3, -r * 0.3),
                    r * 0.3,
                    Color32::from_rgb(0xC8, 0xD8, 0xFF),
                );
                painter.circle_stroke(c, r, Stroke::new(1.0, Color32::from_rgb(0x20, 0x30, 0x90)));
            }
        }
        // ---- sticky scroll: the headers of the blocks around the top -----
        if let Some(levels) = &sticky_levels {
            let pins = crate::sticky::pins(
                doc,
                levels,
                &lay,
                viewport.top(),
                row_h,
                sticky_max,
                &s.lang_pairs,
                tab,
            );
            // a notebook's buttons are not over them
            let pinned = pins.iter().map(|p| p.y + row_h).fold(0.0, f32::max);
            for c in &mut view.cell_spots {
                c.clip.min.y = c.clip.min.y.max(origin.y + viewport.top() + pinned);
            }
            let width = clip.width();
            // the innermost first: the end of its block pushes it under
            // the others
            for (n, pin) in pins.iter().enumerate().rev() {
                let r = Rect::from_min_size(
                    pos2(clip.left(), origin.y + viewport.top() + pin.y),
                    vec2(width, row_h),
                );
                let resp = ui
                    .interact(r.intersect(clip), id.with(("sticky", n)), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let text = crate::long_line::head(doc, pin.line);
                crate::a11y::button(&resp, text.trim());
                let bg = if resp.hovered() { k.current_line } else { k.bg };
                painter.rect_filled(r, 0.0, bg);
                let chars: Vec<char> = text.chars().collect();
                let (s0, s1) = lay.segment(pin.line, 0, chars.len());
                let (c0, c1) = (col_of(&text, s0, tab), col_of(&text, s1, tab));
                let runs = highlight(doc, pin.line, pin.line + 1, &|_| {
                    0..crate::syntax::LONG_LINE
                });
                let mut cells = row_cells(
                    &chars,
                    0,
                    0,
                    runs.first().map_or(&[][..], |r| &r[..]),
                    tab,
                    c0,
                    c1,
                    k.fg,
                    &s.font_style,
                );
                if let Some(m) = crate::bidi::RowMap::new(&chars, s0, s1, tab, rtl) {
                    for cell in &mut cells {
                        if let Some(p) = m.place(cell.at) {
                            cell.col = p.vcol + cell.col - p.lcol;
                            cell.rtl = p.rtl;
                            if p.rtl {
                                cell.c = crate::bidi::mirrored(cell.c);
                            }
                        }
                    }
                    cells.sort_by_key(|c| c.col);
                }
                let x = origin.x + text_left;
                let at = |x: f32| pos2(x, r.top() + lead);
                if let Some(l) = rows_look.look(usize::MAX) {
                    let row = Row::new(&l, &cells, (c0, c1), None);
                    for (dx, galley) in row.text {
                        painter.galley(at(x + dx), galley, k.fg);
                    }
                } else {
                    let mut glyph = |c: char| ui.fonts_mut(|f| f.glyph_width(&font, c));
                    let mut shape = |t: &str, f: &FontId| {
                        ui.fonts_mut(|x| x.layout_no_wrap(t.to_string(), f.clone(), k.fg))
                            .size()
                            .x
                    };
                    let job = grid_job(
                        &cells,
                        (c0, c1),
                        rtl,
                        grid,
                        &mut glyph,
                        &mut shape,
                        &font,
                        None,
                    );
                    let galley = painter.layout_job(job);
                    let mut x = x;
                    if rtl {
                        x += (c1 - c0) as f32 * char_w - galley.size().x;
                    }
                    painter.galley(at(x), galley, k.fg);
                }
                // its line number, over the margins
                let margin = Rect::from_min_size(r.min, vec2(fold_left, row_h));
                painter.rect_filled(margin, 0.0, k.margin_bg);
                let fold = Rect::from_min_size(margin.right_top(), vec2(fold_w, row_h));
                painter.rect_filled(fold, 0.0, k.fold_margin);
                if number_w > 0.0 {
                    painter.text(
                        pos2(gx + number_w - 4.0, r.top() + lead),
                        Align2::RIGHT_TOP,
                        (pin.line + 1).to_string(),
                        font.clone(),
                        k.margin_fg,
                    );
                }
                if resp.clicked() {
                    let lead = chars.iter().take_while(|c| c.is_whitespace()).count();
                    view.rect = None;
                    view.virtual_space = None;
                    view.desired_col = None;
                    doc.set_caret(doc.line_start(pin.line) + lead, false);
                    view.reveal_caret = true;
                    view.focus = true;
                    ui.ctx().request_repaint();
                }
            }
            if let Some(pin) = pins.last() {
                // a line under them, fading out over the text
                let y = (origin.y + viewport.top() + pin.y + row_h)
                    .max(origin.y + viewport.top() + (pins.len() - 1) as f32 * row_h);
                for (i, a) in [0.28, 0.12, 0.05].into_iter().enumerate() {
                    painter.rect_filled(
                        Rect::from_min_size(pos2(clip.left(), y + i as f32), vec2(width, 1.0)),
                        0.0,
                        k.fg.gamma_multiply(a),
                    );
                }
            }
        }
        if rtl {
            let layer = painter.layer_id();
            ui.ctx().graphics_mut(|g| {
                let list = g.entry(layer);
                let end = list.next_idx().0;
                for i in first_shape..end {
                    list.mutate_shape(egui::layers::ShapeIdx(i), |c| mirror(&mut c.shape, axis));
                }
            });
        }

        // (for what asks where the text is until the next frame)
        if let Some(a) = advances {
            proportional::keep(a, &lay, doc, laid_out.take());
        }

        // ---- Pixel Cats, where all of the above left room ----------------
        if let (Some(stage), Some(state)) = (&cats, view.cats.as_deref_mut()) {
            let picture = backdrop.as_ref().map(|b| b.texture());
            crate::pixel_cats::show(state, stage, &painter, s.cats, first_shape, picture);
        }

        // ---- Power Mode: over the text, which it shakes -------------------
        if s.power.on {
            let mut caret = view.caret_rect;
            if let Some(r) = caret.as_mut().filter(|_| rtl) {
                *r = Rect::from_x_y_ranges(axis - r.max.x..=axis - r.min.x, r.y_range());
            }
            let power = &mut view.power;
            let above = if s.fps_counter {
                crate::frame_rate::COUNTER_HEIGHT
            } else {
                0.0
            };
            crate::power_mode::show(power, s.power, &painter, doc, caret, first_shape, above);
        } else if view.power.is_some() {
            view.power = None;
        }
        if s.fps_counter {
            let corner = painter.clip_rect().right_top();
            crate::frame_rate::counter(&painter, corner, k.fg, k.bg);
        }

        // ---- the minimap and the marks along the scroll bar --------------
        if side_w > 0.0 {
            let marks = crate::minimap::marks(doc, view);
            let map = &mut view.map;
            if map_w > 0.0 {
                let geo = crate::minimap::Geometry::new(map_rect, map.pos, ppp);
                let resp = ui.interact(map_rect, id.with("minimap"), Sense::click_and_drag());
                crate::a11y::button(&resp, crate::minimap::TITLE);
                crate::minimap::paint(
                    ui.painter(),
                    &geo,
                    doc,
                    &lay,
                    &map.cache,
                    &marks,
                    &k,
                    tab,
                    resp.hovered() || map.drag.is_some(),
                );
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
                }
                if let Some(row) = geo.interact(&resp, map.pos, &mut map.drag) {
                    map.scroll_to = Some(row);
                    ui.ctx().request_repaint();
                }
                let on = [s.sticky_scroll, s.minimap, s.scroll_marks];
                resp.scroll_context_menu(|ui| {
                    if let Some(id) = crate::minimap::context_menu(ui, on) {
                        map.command = Some(id);
                        ui.close();
                    }
                });
            }
            if strip_w > 0.0 {
                let strip = Rect::from_min_max(
                    pos2(outer.right() - strip_w, outer.top()),
                    outer.right_bottom(),
                );
                let shown = ui.clip_rect().height();
                let total = (shown + end_at(shown)).max(outer.height()) / row_h;
                crate::minimap::paint_strip(ui.painter(), strip, &marks, &lay, total, map.pos, &k);
            }
        }
    });
    if let Some(c) = &mut view.compare {
        c.scrolled = c.next.unwrap_or(shown.state.clamped_offset());
    }
    let page = shown.inner_rect.size();
    if reveal.is_some() && page != view.page.1 {
        // a scroll bar came, maybe over the caret
        view.reveal_caret = true;
        ui.ctx().request_repaint();
    }
    view.page = (outer.size(), page);
    let top = shown.state.clamped_offset().y;
    let top = match view.glide {
        Some(_) => top,
        None => crate::scrolling::whole(top, row_h),
    };
    view.top_row = (top - above) / row_h;
    // (the scroll bar was dragged to lines that are not wrapped yet)
    if lay.guesses(view.visible_lines.0, view.visible_lines.1) {
        ui.ctx().request_repaint();
    }
}

/// Scintilla's mnemonics of the C0 and C1 control characters and of the
/// Unicode line breaks.
pub fn control_name(c: char) -> Option<&'static str> {
    const C0: [&str; 32] = [
        "NUL", "SOH", "STX", "ETX", "EOT", "ENQ", "ACK", "BEL", "BS", "HT", "LF", "VT", "FF", "CR",
        "SO", "SI", "DLE", "DC1", "DC2", "DC3", "DC4", "NAK", "SYN", "ETB", "CAN", "EM", "SUB",
        "ESC", "FS", "GS", "RS", "US",
    ];
    const C1: [&str; 32] = [
        "PAD", "HOP", "BPH", "NBH", "IND", "NEL", "SSA", "ESA", "HTS", "HTJ", "VTS", "PLD", "PLU",
        "RI", "SS2", "SS3", "DCS", "PU1", "PU2", "STS", "CCH", "MW", "SPA", "EPA", "SOS", "SGCI",
        "SCI", "CSI", "ST", "OSC", "PM", "APC",
    ];
    match c as u32 {
        0x09 | 0x0A | 0x0D => None,
        n @ 0..=0x1F => Some(C0[n as usize]),
        0x7F => Some("DEL"),
        n @ 0x80..=0x9F => Some(C1[(n - 0x80) as usize]),
        0x2028 => Some("LS"),
        0x2029 => Some("PS"),
        _ => None,
    }
}

/// Notepad++'s abbreviations of the non-printing characters.
pub fn npc_name(c: char) -> Option<&'static str> {
    Some(match c as u32 {
        0x00A0 => "NBSP",
        0x00AD => "SHY",
        0x061C => "ALM",
        0x180E => "MVS",
        0x2000 => "NQSP",
        0x2001 => "MQSP",
        0x2002 => "ENSP",
        0x2003 => "EMSP",
        0x2004 => "3/MSP",
        0x2005 => "4/MSP",
        0x2006 => "6/MSP",
        0x2007 => "FSP",
        0x2008 => "PSP",
        0x2009 => "THSP",
        0x200A => "HSP",
        0x200B => "ZWSP",
        0x200C => "ZWNJ",
        0x200D => "ZWJ",
        0x200E => "LRM",
        0x200F => "RLM",
        0x202A => "LRE",
        0x202B => "RLE",
        0x202C => "PDF",
        0x202D => "LRO",
        0x202E => "RLO",
        0x202F => "NNBSP",
        0x205F => "MMSP",
        0x2060 => "WJ",
        0x2066 => "LRI",
        0x2067 => "RLI",
        0x2068 => "FSI",
        0x2069 => "PDI",
        0x3000 => "IDSP",
        0xFEFF => "ZWNBSP",
        _ => return None,
    })
}

/// Mirrors a shape about the vertical line `x = axis / 2` (text keeps its
/// direction: its run is placed at the mirrored side).
fn mirror(shape: &mut egui::Shape, axis: f32) {
    use egui::Shape;
    let m = |p: &mut egui::Pos2| p.x = axis - p.x;
    match shape {
        Shape::Vec(v) => v.iter_mut().for_each(|s| mirror(s, axis)),
        Shape::Circle(c) => m(&mut c.center),
        Shape::Ellipse(e) => m(&mut e.center),
        Shape::LineSegment { points, .. } => points.iter_mut().for_each(m),
        Shape::Path(p) => p.points.iter_mut().for_each(m),
        Shape::Rect(r) => {
            r.rect = Rect::from_min_max(
                pos2(axis - r.rect.max.x, r.rect.min.y),
                pos2(axis - r.rect.min.x, r.rect.max.y),
            );
        }
        Shape::Text(t) => {
            let w = t.galley.rect.width();
            t.pos.x = axis - t.pos.x - w;
        }
        Shape::Mesh(mesh) => {
            std::sync::Arc::make_mut(mesh)
                .vertices
                .iter_mut()
                .for_each(|v| m(&mut v.pos));
        }
        _ => {}
    }
}

/// Asks the platform for the clipboard content; it arrives as a paste
/// event on the next frame.
/// A character of a row on the editor's grid: its first column, the
/// columns it takes (a tab is spaces, one column each) and its paint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub col: usize,
    pub cols: usize,
    pub c: char,
    pub paint: crate::syntax::Paint,
    /// the char offset in the line it shows
    pub at: usize,
    /// drawn right to left (Arabic, Hebrew): a word of it is shaped as
    /// one, the font placing its glyphs from the right
    rtl: bool,
    /// drawn as a character of its own, not in a ligature (the caret is
    /// on it: [`split_ligature`])
    pub alone: bool,
    /// Room without text: of a tab, or (a space) of a box or what is hidden.
    pub blank: Option<char>,
}

/// What a row's cells look like besides their colours.
struct Dress<'a> {
    /// Live Markdown Editing: the look of each character of the line.
    looks: Option<&'a [crate::live_markdown::St]>,
    /// The passwords and keys that are hidden (positions).
    secrets: &'a [std::ops::Range<usize>],
    /// The order it is read in, with Arabic or Hebrew in it.
    order: Option<&'a crate::bidi::RowMap>,
    /// The ligatures at the carets of this document are taken apart.
    carets: Option<&'a Document>,
    /// The position its line starts at, and its chars in the line.
    row: (usize, usize, usize),
    fg: Color32,
    style: &'a crate::editor_font::Style,
}

impl Dress<'_> {
    fn put_on(&self, cells: &mut Vec<Cell>) {
        let (start, s0, s1) = self.row;
        if let Some(looks) = self.looks {
            for c in cells.iter_mut() {
                let Some(l) = looks.get(c.at) else { continue };
                c.paint.bold |= l.bold;
                c.paint.italic |= l.italic;
                // as it is drawn rendered
                if l.bold || l.italic {
                    c.paint.color = self.fg;
                }
                if l.dim {
                    c.paint.color = self.fg.gamma_multiply(0.45);
                    c.paint.bold &= self.style.force_bold == Some(true);
                }
            }
        }
        // View > Hide Passwords and Keys: dots in their place
        // (a mark on a letter goes with it)
        for r in self.secrets {
            let within = |c: &Cell| r.contains(&(start + c.at));
            cells.retain(|c| c.cols > 0 || !within(c));
            for c in cells.iter_mut().filter(|c| within(c)) {
                c.c = crate::conceal::DOT;
                c.blank = None;
                c.paint = crate::syntax::Paint {
                    color: self.fg,
                    bold: false,
                    italic: false,
                    underline: false,
                };
            }
        }
        if let Some(doc) = self.carets {
            for sel in doc.selections() {
                let at = sel.caret;
                if (start + s0..=start + s1).contains(&at) {
                    split_ligature(cells, at - start);
                }
            }
        }
        if let Some(m) = self.order {
            // in the order they are read; a bracket of right-to-left text
            // drawn mirrored
            for cell in cells.iter_mut() {
                if let Some(p) = m.place(cell.at) {
                    cell.col = p.vcol + cell.col - p.lcol;
                    cell.rtl = p.rtl;
                    if p.rtl {
                        cell.c = crate::bidi::mirrored(cell.c);
                    }
                }
            }
            cells.sort_by_key(|c| c.col);
        }
    }
}

/// What the rows on screen are laid out with in a font that is not
/// monospaced ([`crate::proportional`]).
struct RowsLook<'a> {
    ctx: &'a egui::Context,
    advances: Option<&'static Advances>,
    font: &'a FontId,
    font_h: f32,
    /// The heading that is larger, and its font.
    band: Option<(LiveBand, &'a FontId)>,
    style: &'a crate::editor_font::Style,
    fg: Color32,
    tab: usize,
    rtl: bool,
    /// Live Markdown Editing.
    blocks: Option<&'a crate::live_blocks::Blocks>,
    focused: bool,
}

impl RowsLook<'_> {
    /// The look of the text of `row`; `None` in a monospaced font.
    fn look(&self, row: usize) -> Option<proportional::Look<'_>> {
        let band = self.band.filter(|(b, _)| b.row == row);
        Some(proportional::Look {
            ctx: self.ctx,
            advances: self.advances?,
            font: band.map_or(self.font, |(_, font)| font),
            scale: band.map_or(1.0, |(b, _)| b.scale),
            font_h: band.map_or(self.font_h, |(b, _)| b.font_h),
            spacing: self.style.spacing,
            tab: self.tab,
            rtl: self.rtl,
        })
    }

    /// The columns of `line` between two places, from the left of the text,
    /// and some around them; all of a line that is not much longer.
    fn seen(&self, doc: &Document, line: usize, x: (f32, f32)) -> (usize, usize) {
        let cols = crate::long_line::cols(doc, line, self.tab);
        let Some(a) = self.advances.filter(|_| cols > LONG_ROW) else {
            return (0, cols);
        };
        let scale = self.band.map_or(1.0, |(b, _)| match b.line == line {
            true => b.scale,
            false => 1.0,
        });
        let margin = MARGIN_COLS as f32 * a.digit;
        let at = |x: f32| {
            let x = f64::from((x / scale).max(0.0));
            crate::long_line::col_at(doc, line, x, self.tab, a) as usize
        };
        (at(x.0 - margin).min(cols), at(x.1 + margin).min(cols))
    }

    /// Lays out `row`, whose line has the colours `runs`. `x`: what of a very
    /// long row is on screen. `gap`: the room for text that is composed at a
    /// column of the row.
    fn row(
        &self,
        doc: &Document,
        lay: &Layout,
        row: usize,
        runs: &[crate::syntax::Run],
        x: (f32, f32),
        gap: Option<proportional::Gap>,
    ) -> Row {
        use crate::long_line;
        let Some(look) = self.look(row) else {
            return Row::default();
        };
        let tab = self.tab;
        let (line, seg) = lay.line_of_row(row);
        let start = doc.line_start(line);
        let len = long_line::len(doc, line);
        let (s0, s1) = lay.segment(line, seg, len);
        let c0 = long_line::col(doc, line, s0, tab);
        let c1 = long_line::col(doc, line, s1, tab);
        let long = long_line::is_long(doc, line);
        let seen = self.seen(doc, line, x);
        let mut chars: Vec<char> = Vec::new();
        let mut order = None;
        if !long {
            chars.extend(doc.line_text(line).chars());
            order = crate::bidi::RowMap::new(&chars, s0, s1, tab, self.rtl);
        }
        // (as the painter tells the rows it draws in part)
        let part = c1 - c0 > seen.1 - seen.0 + LONG_ROW && order.is_none() && !self.rtl;
        let (from, w0, w1) = if part {
            let col = seen.0.clamp(c0, c1);
            let at = long_line::offset_at(doc, line, col, tab).clamp(s0, s1);
            (at, long_line::col(doc, line, at, tab), seen.1.clamp(c0, c1))
        } else {
            (s0, c0, c1)
        };
        let to = match part {
            true => long_line::offset_at(doc, line, w1, tab).clamp(from, s1),
            false => s1,
        };
        let base = if long { from } else { 0 };
        if long {
            chars.extend(doc.slice(start + from, start + to).chars());
        }
        let mut cells = row_cells(&chars, base, from, runs, tab, w0, w1, self.fg, self.style);
        let secrets = crate::conceal::in_doc(doc, start + from..start + to);
        // (code shows as it is)
        use crate::live_markdown::Kind;
        let looks = self
            .blocks
            .filter(|_| !long && len < 5_000)
            .map(|b| b.kind(line))
            .filter(|k| {
                !matches!(
                    k,
                    Kind::Code
                        | Kind::FrontMatter
                        | Kind::FenceOpen
                        | Kind::FenceClose
                        | Kind::Math
                )
            })
            .map(|k| crate::live_markdown::source_looks(k, &doc.line_text(line)));
        let dress = Dress {
            looks: looks.as_deref(),
            secrets: &secrets,
            order: order.as_ref(),
            carets: (self.style.split_at_caret && self.focused).then_some(doc),
            row: (start, s0, s1),
            fg: self.fg,
            style: self.style,
        };
        dress.put_on(&mut cells);
        let indent = lay.indent(line, seg);
        // (its column counted from the start of the line)
        let gap = gap.map(|(at, n, wide)| (at + c0 - indent.min(at), n, wide));
        if let Some((at, n, _)) = gap {
            for c in cells.iter_mut().filter(|c| c.col >= at) {
                c.col += n;
            }
        }
        if part {
            let x = long_line::x_at(doc, line, w0, tab, look.advances) as f32;
            return Row::part(&look, &cells, (w0, w1), x * look.scale);
        }
        Row::new(&look, &cells, (c0, c1), gap).indented(indent)
    }
}

/// The font of column `col` of a row set in the document's own font.
fn flow_font(
    flow: &Option<std::rc::Rc<FlowRow>>,
    col: usize,
    face: &Option<std::sync::Arc<crate::doc_font::Face>>,
) -> Option<FontId> {
    let (flow, face) = (flow.as_ref()?, face.as_ref()?);
    Some(face.font(flow.cut(col.saturating_sub(flow.indent)), flow.scale))
}

/// The room an input method's composition or an AI completion takes at the
/// caret: its row, the column it starts at and the columns it has.
fn composing_gap(
    doc: &Document,
    view: &ViewState,
    lay: &Layout,
    tab: usize,
    focused: bool,
) -> Option<(usize, usize, usize)> {
    let caret = doc.sel.caret;
    if !focused || view.rtl {
        return None;
    }
    let (row, col) = lay.locate(doc, caret, tab);
    if !view.preedit.is_empty() && view.rect.is_none() {
        let n = view.preedit.chars().count();
        let cols = col_of(&view.preedit, n, tab);
        return Some((row, col + virtual_cols(doc, view), cols));
    }
    let g = view.ghost.as_ref()?;
    if view.virtual_space.is_some() || !g.live(doc, view) {
        return None;
    }
    let first_line = g.text.split('\n').next().unwrap_or_default();
    Some((row, col, ghost_cols(doc, caret, first_line, tab)))
}

/// Live Markdown Editing: what sets the lines that show their source in the
/// document's own font.
struct Flow<'a> {
    doc: &'a Document,
    lay: &'a Layout,
    blocks: &'a crate::live_markdown::Blocks,
    raw: &'a [(usize, usize)],
    face: &'a crate::doc_font::Face,
    gap: Option<(usize, usize, usize)>,
    tab: usize,
    s: &'a EditorSettings,
    fading: &'a crate::faded_text::Seen,
}

impl Flow<'_> {
    /// The rows of `line` among `seen`, in the colours of `runs`. None for a
    /// line that is drawn rendered, and for those on the editor's grid: code,
    /// and text with letters that go from right to left.
    fn rows(
        &self,
        ui: &Ui,
        line: usize,
        runs: &[crate::syntax::Run],
        scale: f32,
        seen: std::ops::Range<usize>,
    ) -> Vec<(usize, FlowRow)> {
        use crate::doc_font::{Cut, Place, Writer};
        use crate::live_markdown as live;
        let kind = self.blocks.kind(line);
        if !live::is_raw(self.raw, line) || live::is_code(kind) {
            return Vec::new();
        }
        let (doc, lay, tab, k) = (self.doc, self.lay, self.tab, self.s.colors);
        let text = doc.line_text(line);
        let chars: Vec<char> = text.chars().collect();
        let looks = live::source_looks(kind, &text);
        let grid = live::source_grid(kind, &text);
        let start = doc.line_start(line);
        // (a line that is all old is faded once it is drawn)
        let fade = self.fading.line(start, chars.len());
        let top = lay.row_of_line(line);
        let mut out = Vec::new();
        // (rounded to pixels, as that of the line drawn rendered)
        let big = self.face.font(Cut::default(), scale);
        let height = Some(ui.fonts_mut(|f| f.row_height(&big)));
        for seg in 0..lay.row_count(line) {
            let row = top + seg;
            if !seen.contains(&row) {
                continue;
            }
            let (s0, s1) = lay.segment(line, seg, chars.len());
            if crate::bidi::RowMap::new(&chars, s0, s1, tab, false).is_some() {
                continue;
            }
            let (c0, c1) = (col_of(&text, s0, tab), col_of(&text, s1, tab));
            let mut cells = row_cells(&chars, 0, 0, runs, tab, c0, c1, k.fg, &self.s.font_style);
            // (row_cells also gives what stands before the row's first char)
            cells.retain(|c| (s0..s1).contains(&c.at));
            let secrets = crate::conceal::in_doc(doc, start + s0..start + s1);
            let gap = self.gap.filter(|g| g.0 == row);
            let indent = lay.indent(line, seg);
            let mut w = Writer::new(self.face, scale);
            let mut places = Vec::with_capacity(cells.len());
            // where the next character stands when nothing is in between
            let mut next = 0;
            for c in &cells {
                let look = looks.get(c.at).copied().unwrap_or_default();
                let hidden = secrets.iter().any(|r| r.contains(&(start + c.at)));
                if hidden && c.cols == 0 {
                    continue;
                }
                let mut cut = look.source_cut();
                let mut paint = c.paint;
                if look.bold || look.italic {
                    paint.color = k.fg;
                }
                if look.dim {
                    paint.color = k.fg.gamma_multiply(0.45);
                }
                let mut sign = c.c;
                if hidden {
                    (sign, cut) = (crate::conceal::DOT, Cut::default());
                    paint.color = k.fg;
                }
                if fade != Fading::All && fade.fades(c.at) {
                    paint.color = paint.color.gamma_multiply(crate::faded_text::OPACITY);
                }
                let mut col = c.col - c0;
                if let Some((_, at, n)) = gap {
                    // (the gap's column counts from the row's left)
                    if col + indent >= at {
                        col += n;
                    }
                }
                let mut format = egui::TextFormat::simple(FontId::default(), paint.color);
                format.line_height = height;
                format.italics = look.italic && !hidden;
                if paint.underline && !hidden {
                    format.underline = Stroke::new(1.0, paint.color);
                }
                if c.cols == 0 {
                    w.join(sign, cut, format);
                    places.push((col, 0, cut));
                    continue;
                }
                if col > next {
                    w.skip((col - next) as f32);
                }
                next = col + c.cols;
                // tabs, boxed signs and the line's markers keep to the grid
                let own = chars[c.at];
                let on_grid = c.at < grid || own == '\t' || sign != own;
                match (on_grid, c.at < grid && seg == 0 && gap.is_none()) {
                    (true, true) => w.put(sign, cut, format, Some(Place::Cell(col as f32))),
                    (true, false) => w.put_wide(sign, cut, format, c.cols as f32),
                    _ => w.put(sign, cut, format, None),
                }
                places.push((col, c.cols, cut));
            }
            // (it measures on its own: not while the fonts are taken)
            let job = w.finish();
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let f = FlowRow::new(galley, &places, indent, self.face, scale);
            out.push((row, f));
        }
        out
    }
}

/// Live Markdown Editing: the line of the caret when it is a heading, drawn
/// on larger columns.
#[derive(Clone, Copy, Debug)]
struct LiveBand {
    line: usize,
    row: usize,
    /// How much larger than the text.
    scale: f32,
    /// The room above it, in its two rows.
    dy: f32,
    /// The height of its font.
    font_h: f32,
}

/// The widths of the grid the text is drawn on.
#[derive(Clone, Copy, Debug)]
struct Grid {
    /// A column.
    col: f32,
    /// A character of the font, which the column may round to whole
    /// pixels ([`crate::editor_font::Style::column`]).
    advance: f32,
}

impl From<f32> for Grid {
    /// Columns just as wide as the font's characters.
    fn from(w: f32) -> Grid {
        Grid { col: w, advance: w }
    }
}

/// Takes apart the ligature at char offset `caret` of the line: the signs
/// around the caret (`!==`), or the two letters it stands between, are
/// drawn one by one while it is there.
fn split_ligature(cells: &mut [Cell], caret: usize) {
    let Some(i) = cells.iter().position(|c| c.at >= caret) else {
        // at the end of the row
        if let Some(last) = cells.last().map(|c| c.at) {
            if last + 1 == caret {
                let from = cells.iter().rposition(|c| !c.c.is_ascii_punctuation());
                let from = from.map_or(0, |i| i + 1);
                cells[from..].iter_mut().for_each(|c| c.alone = true);
            }
        }
        return;
    };
    let sign = |c: &Cell| c.c.is_ascii_punctuation();
    let mut from = i.saturating_sub(1);
    let mut to = (i + 1).min(cells.len());
    if cells[from..to].iter().any(sign) {
        while from > 0 && sign(&cells[from - 1]) {
            from -= 1;
        }
        while to < cells.len() && sign(&cells[to]) {
            to += 1;
        }
    }
    cells[from..to].iter_mut().for_each(|c| c.alone = true);
}

/// The cells of columns `c0..c1` of a line (`chars`, which are those from
/// its char `base` on), read from its char
/// `from` on (0, or the one at column `c0`), in the colours of
/// `runs` (char ranges of the line) and the rest in `fg`, bold, italic
/// and underlined as `font` has them.
#[allow(clippy::too_many_arguments)]
fn row_cells(
    chars: &[char],
    base: usize,
    from: usize,
    runs: &[crate::syntax::Run],
    tab: usize,
    c0: usize,
    c1: usize,
    fg: Color32,
    font: &crate::editor_font::Style,
) -> Vec<Cell> {
    let plain = font.plain(fg);
    let mut out = Vec::new();
    let mut ri = 0;
    let start = if from == 0 { 0 } else { c0 };
    let cells = columns(chars[from - base..].iter().copied(), start, tab)
        .enumerate()
        .map(|(i, c)| (from + i, c));
    for (i, (c, col, next)) in cells {
        // a combining mark at the end of the row still goes with its letter
        if col > c1 || (col == c1 && next > col) {
            break;
        }
        if next > c0 || (next == col && col >= c0) {
            while ri < runs.len() && runs[ri].end <= i {
                ri += 1;
            }
            let paint = match runs.get(ri) {
                Some(r) if r.start <= i => font.apply(r.paint),
                _ => plain,
            };
            if c == '\t' {
                for at in col.max(c0)..next.min(c1) {
                    out.push(Cell {
                        col: at,
                        cols: 1,
                        c: ' ',
                        paint,
                        at: i,
                        rtl: false,
                        alone: false,
                        blank: Some('\t'),
                    });
                }
            } else if control_name(c).is_some() || Representations::current().label(c).is_some() {
                // a box is drawn over its columns, or nothing when hidden
                if next > col {
                    out.push(Cell {
                        col,
                        cols: next - col,
                        c: ' ',
                        paint,
                        at: i,
                        rtl: false,
                        alone: false,
                        blank: Some(' '),
                    });
                }
            } else {
                out.push(Cell {
                    col,
                    cols: next - col,
                    c,
                    paint,
                    at: i,
                    rtl: false,
                    alone: false,
                    blank: None,
                });
            }
        }
    }
    out
}

/// `cells` (columns `c0..c1`) as one layout job whose glyphs sit on the
/// editor's grid of `char_w` wide columns, whatever the width of the font
/// that draws them: a wide character centred in its two columns. The
/// caret, clicks and selections all go by columns, so text drawn from a
/// fallback font (Japanese, Chinese, Korean, emoji) must not drift from
/// them. With `rtl` the characters go in reverse order, the first on the
/// right; the job is then mirrored as a whole. `width` gives the advance
/// of a glyph; `colour` draws every cell in one colour.
#[allow(clippy::too_many_arguments)]
fn grid_job(
    cells: &[Cell],
    (c0, c1): (usize, usize),
    rtl: bool,
    grid: impl Into<Grid>,
    mut width: impl FnMut(char) -> f32,
    mut shape: impl FnMut(&str, &FontId) -> f32,
    font: &FontId,
    colour: Option<Color32>,
) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, LayoutSection, TextFormat};
    // a run of text: its paint, the space before it, and the scale of its
    // font (below 1 for a glyph wider than its columns)
    type Run = (crate::syntax::Paint, f32, f32);
    let Grid {
        col: char_w,
        advance,
    } = grid.into();
    // what the columns add to the font's characters (or take from them)
    let spacing = char_w - advance;
    let mut job = LayoutJob::default();
    let mut text = String::new();
    let mut current: Option<Run> = None;
    let bold = crate::editor_font::bold_of(font);
    let emoji = crate::editor_font::emoji_of(font);
    // characters of the font are spaced out to the columns; a word or an
    // emoji is as wide as the font makes it
    let flush = |job: &mut LayoutJob, text: &mut String, cur: Option<Run>, kind: Kind| {
        let Some((p, leading, scale)) = cur else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let colour = colour.unwrap_or(p.color);
        let mut font = match (&emoji, kind) {
            (Some(e), Kind::Emoji) => e.clone(),
            _ if p.bold => bold.clone(),
            _ => font.clone(),
        };
        font.size *= scale;
        let mut format = TextFormat::simple(font, colour);
        format.italics = p.italic && kind != Kind::Emoji;
        if kind == Kind::Grid {
            format.extra_letter_spacing = spacing;
        }
        if p.underline {
            format.underline = Stroke::new(1.0, colour);
        }
        // a section of its own each time, never joined to the one before:
        // the font makes ligatures within a section only
        let from = job.text.len();
        job.text.push_str(text);
        job.sections.push(LayoutSection {
            leading_space: leading,
            ..LayoutSection::new(from.into()..job.text.len().into(), format)
        });
        text.clear();
    };
    // where the next glyph lands when nothing moves it
    let mut x = 0.0f32;
    let order: Vec<&Cell> = if rtl {
        cells.iter().rev().collect()
    } else {
        cells.iter().collect()
    };
    let mut k = 0;
    let mut split = false;
    while k < order.len() {
        // An emoji (of one character or several): drawn in colour, as
        // large as its columns let it be
        if let Some((n, base, s)) = emoji_cluster(&order[k..]) {
            let first = if rtl {
                c1.saturating_sub(base.col + base.cols)
            } else {
                base.col.saturating_sub(c0)
            };
            let room = base.cols as f32 * char_w;
            let natural = shape(&s, emoji.as_ref().unwrap_or(font));
            let scale = if room > 0.0 && natural > room + 0.01 {
                room / natural
            } else {
                1.0
            };
            let glyph = natural * scale;
            let gap = first as f32 * char_w + (room - glyph) / 2.0 - x;
            flush(&mut job, &mut text, current, Kind::Grid);
            text.push_str(&s);
            flush(
                &mut job,
                &mut text,
                Some((base.paint, gap, scale)),
                Kind::Emoji,
            );
            current = None;
            x += gap + glyph;
            k += n;
            continue;
        }
        // A word of Arabic, Hebrew or an Indic script: shaped by the font
        // as one, in the order of the text, and fitted to its columns
        if let Some(word) = shaped_word(&order[k..]) {
            let n = word.len();
            // the columns of its letters (a mark sits on one of them)
            let spaced = || word.iter().filter(|c| c.cols > 0);
            let lo = spaced().map(|c| c.col).min().unwrap_or(word[0].col);
            let hi = spaced().map(|c| c.col + c.cols).max().unwrap_or(lo);
            let mut letters = word;
            letters.sort_by_key(|c| c.at);
            let s: String = letters.iter().map(|c| c.c).collect();
            let paint = letters
                .iter()
                .find(|c| c.cols > 0)
                .unwrap_or(&letters[0])
                .paint;
            let first = if rtl {
                c1.saturating_sub(hi)
            } else {
                lo.saturating_sub(c0)
            };
            let room = (hi - lo) as f32 * char_w;
            let natural = shape(&s, if paint.bold { &bold } else { font });
            // (marks without a letter have no columns to be fitted to)
            let scale = if room > 0.0 && natural > room + 0.5 {
                room / natural
            } else {
                1.0
            };
            let glyphs = natural * scale;
            let want = first as f32 * char_w + (room - glyphs) / 2.0;
            let gap = want - x;
            flush(&mut job, &mut text, current, Kind::Grid);
            text.push_str(&s);
            flush(&mut job, &mut text, Some((paint, gap, scale)), Kind::Word);
            current = None;
            x += gap + glyphs;
            k += n;
            continue;
        }
        let cell = order[k];
        k += 1;
        let first = if rtl {
            c1.saturating_sub(cell.col + cell.cols)
        } else {
            cell.col.saturating_sub(c0)
        };
        if cell.cols == 0 && !text.is_empty() {
            // a mark on the letter before it takes no room
            text.push(cell.c);
            continue;
        }
        let room = cell.cols as f32 * char_w;
        let natural = if cell.c.is_ascii() {
            advance
        } else {
            width(cell.c)
        };
        // A glyph wider than its columns (a fallback font's symbol, an
        // ambiguous-width character drawn wide) is drawn smaller to fit
        // them, else it pushes every character after it off the grid.
        let scale = if cell.cols > 0 && natural > room.max(advance) + 0.5 {
            room / natural
        } else {
            1.0
        };
        let glyph = natural * scale;
        // the font's own characters start where their column does, on a
        // whole pixel; others are centred in their columns
        let own = cell.cols == 1 && (natural - advance).abs() < 0.01;
        let within = if own { 0.0 } else { (room - glyph) / 2.0 };
        // egui puts the spacing before every character but the first
        let lands = if job.text.is_empty() && text.is_empty() {
            x
        } else {
            x + spacing
        };
        let want = first as f32 * char_w + within;
        let gap = if cell.cols == 0 { 0.0 } else { want - lands };
        let same = matches!(current, Some((p, _, sc)) if p == cell.paint && sc == scale);
        if !same || gap.abs() > 0.01 || scale < 1.0 || cell.alone || split {
            flush(&mut job, &mut text, current, Kind::Grid);
            // no more than rounding: nothing to move
            let gap = if gap.abs() > 0.001 { gap } else { 0.0 };
            current = Some((cell.paint, gap, scale));
        }
        split = cell.alone;
        text.push(cell.c);
        if cell.cols > 0 {
            x = want + glyph;
        }
    }
    flush(&mut job, &mut text, current, Kind::Grid);
    job
}

/// How a run of [`grid_job`] is laid out.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Characters of the font, a column (or two) each.
    Grid,
    /// A word shaped as one ([`shaped_word`]).
    Word,
    /// One emoji ([`emoji_cluster`]).
    Emoji,
}

/// The emoji at the start of `cells` (in the order they are drawn): how
/// many cells it has, its first character's cell (which has its columns)
/// and its text. `None` when there is none, or it is to be drawn as text
/// (☎, or ☎ with a text variation selector).
pub fn emoji_cluster<'a>(cells: &[&'a Cell]) -> Option<(usize, &'a Cell, String)> {
    let first = cells.first()?;
    // right to left the parts come before the character they go with
    let lead = cells.iter().take_while(|c| c.cols == 0).count();
    let base = *cells.get(lead)?;
    if (base.c.is_ascii() && cells.len() == 1) || (lead > 0 && first.at < base.at) {
        return None;
    }
    let mut parts: Vec<&Cell> = if lead > 0 {
        cells[..=lead].to_vec()
    } else {
        let marks = cells[1..].iter().take_while(|c| c.cols == 0).count();
        cells[..=marks].to_vec()
    };
    parts.sort_by_key(|c| c.at);
    // all of it must be the one emoji
    let mut w = nex_core::emoji::Clusters::default();
    w.joins(base.c);
    if !parts[1..].iter().all(|c| w.joins(c.c)) {
        return None;
    }
    let s: String = parts.iter().map(|c| c.c).collect();
    egui::epaint::text::has_emoji_presentation(&s).then_some((parts.len(), base, s))
}

/// The cells at the start of `cells` (in the order they are drawn) that
/// make one word for the font to shape: letters of one script that joins
/// or combines ([`crate::bidi::shaping_script`]), with their marks and
/// joiners, side by side on screen and running the same way. `None` when
/// the first cell starts no such word.
pub fn shaped_word<'a>(cells: &[&'a Cell]) -> Option<Vec<&'a Cell>> {
    let first = cells.first()?;
    crate::bidi::shaping_script(first.c)?;
    let (mut lo, mut hi) = (first.col, first.col + first.cols);
    let mut script = crate::bidi::shaping_script(first.c).filter(|&s| s != 0);
    let mut n = 1;
    for c in &cells[1..] {
        let Some(s) = crate::bidi::shaping_script(c.c) else {
            break;
        };
        if c.rtl != first.rtl || (s != 0 && script.is_some_and(|w| w != s)) {
            break;
        }
        let beside = if c.cols == 0 {
            // a mark is drawn on its letter, which may come next (right
            // to left, the letter after its marks)
            c.col + 2 >= lo && c.col <= hi
        } else {
            c.col == hi || c.col + c.cols == lo
        };
        if !beside {
            break;
        }
        if c.cols > 0 {
            lo = lo.min(c.col);
            hi = hi.max(c.col + c.cols);
        }
        if s != 0 {
            script = Some(s);
        }
        n += 1;
    }
    script?;
    Some(cells[..n].to_vec())
}

/// Styles of [`ViewState::extra_marks`].
pub const SMART_STYLE: u8 = 6;
pub const TAG_MATCH_STYLE: u8 = 7;
pub const TAG_ATTR_STYLE: u8 = 8;
/// "Highlight all matches" of Find and Replace (crate::inline_find).
pub const FOUND_STYLE: u8 = 9;
/// Where "Find in selection" of the inline bar searches.
pub const SCOPE_STYLE: u8 = 10;

/// The colours of the styles (`stylers.model.xml`: Find Mark Style, Mark
/// Style 1 to 5), see through.
pub fn mark_colour(style: u8) -> Color32 {
    let (r, g, b) = match style {
        0 => (0xFF, 0x00, 0x00),
        1 => (0x00, 0xFF, 0xFF),
        2 => (0xFF, 0x80, 0x00),
        3 => (0xFF, 0xFF, 0x00),
        4 => (0x80, 0x00, 0xFF),
        5 => (0x00, 0x80, 0x00),
        // Tags match highlighting, Tags attribute
        TAG_MATCH_STYLE => (0x80, 0x00, 0xFF),
        TAG_ATTR_STYLE => (0xFF, 0xFF, 0x00),
        // the colour of these hits beside the scroll bar
        FOUND_STYLE => (0xF0, 0x80, 0x10),
        SCOPE_STYLE => return Color32::from_rgba_unmultiplied(0x80, 0x80, 0x80, 75),
        // Smart Highlighting
        _ => (0x00, 0xFF, 0x00),
    };
    Color32::from_rgba_unmultiplied(r, g, b, 110)
}

/// Behind the lines an agent wrote.
fn agent_tint(dark: bool) -> Color32 {
    Color32::from_rgba_unmultiplied(46, 160, 67, if dark { 54 } else { 38 })
}

/// Draws a plugin's indicator over `r`, the marked text of one row.
fn paint_indicator(painter: &egui::Painter, r: Rect, look: IndicatorLook) {
    let c = look.colour;
    let bottom = r.bottom() - 1.5;
    match look.kind {
        IndicatorKind::Hidden => {}
        IndicatorKind::Underline | IndicatorKind::TextFore => {
            painter.hline(r.x_range(), bottom, Stroke::new(1.0, c));
        }
        IndicatorKind::Squiggle => {
            let mut points = Vec::new();
            let mut x = r.left();
            let mut up = false;
            while x <= r.right() {
                points.push(pos2(x, if up { bottom - 2.0 } else { bottom }));
                up = !up;
                x += 2.0;
            }
            if points.len() > 1 {
                painter.add(egui::Shape::line(points, Stroke::new(1.0, c)));
            }
        }
        IndicatorKind::Dashes => {
            let mut x = r.left();
            while x < r.right() {
                painter.hline(x..=(x + 2.0).min(r.right()), bottom, Stroke::new(1.0, c));
                x += 4.0;
            }
        }
        IndicatorKind::Strike => {
            painter.hline(r.x_range(), r.center().y, Stroke::new(1.0, c));
        }
        IndicatorKind::Box => {
            painter.rect_stroke(
                r.shrink(0.5),
                0.0,
                Stroke::new(1.0, c),
                egui::StrokeKind::Inside,
            );
        }
        IndicatorKind::Fill => {
            painter.rect_filled(r, 1.0, c);
        }
    }
}

/// Draws a plugin's marker picture (`SC_MARK_PIXMAP`, `SC_MARK_RGBAIMAGE`)
/// centred in the margin cell `r`, at its size (its scale for RGBA
/// images), made smaller only when the row is too short for it.
fn paint_marker_image(painter: &egui::Painter, r: Rect, img: &crate::npp::sci::MarkerImage) {
    let scale = img.scale.max(1) as f32 / 100.0;
    let mut size = vec2(img.width as f32, img.height as f32) / scale;
    let fit = (r.height() / size.y)
        .min(r.width().max(16.0) / size.x)
        .min(1.0);
    size *= fit;
    paint_picture(painter, Rect::from_center_size(r.center(), size), img);
}

/// Draws a plugin's picture over `rect`.
pub fn paint_picture(painter: &egui::Painter, rect: Rect, img: &crate::npp::sci::MarkerImage) {
    let ctx = painter.ctx();
    let id = egui::Id::unique(("npp_marker_image", img.key(), crate::textures::resets()));
    let tex = match ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        Some(t) => t,
        None => {
            let pixels =
                egui::ColorImage::from_rgba_unmultiplied([img.width, img.height], &img.rgba);
            let t = ctx.load_texture(
                format!("npp-marker-{:x}", img.key()),
                pixels,
                egui::TextureOptions::LINEAR,
            );
            ctx.data_mut(|d| d.insert_temp(id, t.clone()));
            t
        }
    };
    painter.image(
        tex.id(),
        rect,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

/// Draws a plugin's marker symbol in the margin cell `r`.
fn paint_margin_symbol(painter: &egui::Painter, r: Rect, sym: MarginSymbol) {
    let c = r.center();
    let h = (r.height() / 2.0 - 2.0).clamp(2.0, 6.0);
    let line = Stroke::new(1.0, sym.fore);
    match sym.shape {
        // SC_MARK_CIRCLE
        0 => {
            painter.circle_filled(c, h, sym.back);
            painter.circle_stroke(c, h, line);
        }
        // SC_MARK_ARROW, SC_MARK_SHORTARROW
        2 | 4 => {
            let pts = vec![
                pos2(c.x - h / 2.0, c.y - h),
                pos2(c.x + h / 2.0, c.y),
                pos2(c.x - h / 2.0, c.y + h),
            ];
            painter.add(egui::Shape::convex_polygon(pts, sym.back, line));
        }
        // SC_MARK_ARROWDOWN
        6 => {
            let pts = vec![
                pos2(c.x - h, c.y - h / 2.0),
                pos2(c.x + h, c.y - h / 2.0),
                pos2(c.x, c.y + h / 2.0),
            ];
            painter.add(egui::Shape::convex_polygon(pts, sym.back, line));
        }
        // SC_MARK_CIRCLEPLUS, SC_MARK_CIRCLEMINUS
        19 | 20 => {
            painter.circle_filled(c, h, sym.back);
            let mark = Stroke::new(1.5, sym.fore);
            let w = h * 0.55;
            painter.hline(c.x - w..=c.x + w, c.y, mark);
            if sym.shape == 19 {
                painter.vline(c.x, c.y - w..=c.y + w, mark);
            }
        }
        // SC_MARK_MINUS, SC_MARK_PLUS
        7 | 8 => {
            painter.hline(c.x - h..=c.x + h, c.y, Stroke::new(2.0, sym.back));
            if sym.shape == 8 {
                painter.vline(c.x, c.y - h..=c.y + h, Stroke::new(2.0, sym.back));
            }
        }
        // SC_MARK_EMPTY, SC_MARK_BACKGROUND, SC_MARK_AVAILABLE, SC_MARK_UNDERLINE
        5 | 22 | 28 | 29 => {}
        // SC_MARK_FULLRECT
        26 => {
            painter.rect_filled(r, 0.0, sym.back);
        }
        // SC_MARK_LEFTRECT, SC_MARK_BAR
        27 | 33 => {
            painter.rect_filled(
                Rect::from_min_size(r.min, vec2(4.0, r.height())),
                0.0,
                sym.back,
            );
        }
        // the rest, images too: a box in the marker's colours
        _ => {
            let b = Rect::from_center_size(c, vec2(h * 2.0, h * 2.0));
            painter.rect_filled(b, 2.0, sym.back);
            painter.rect_stroke(b, 2.0, line, egui::StrokeKind::Inside);
        }
    }
}

/// Replaces every bookmarked line with `text` (`pasteToMarkedLines`).
pub fn paste_to_bookmarked_lines(doc: &mut Document, text: &str) {
    let lines: Vec<usize> = doc.bookmarks().collect();
    doc.begin_undo_group();
    for &line in lines.iter().rev() {
        let (a, b) = (doc.line_start(line), doc.line_end(line));
        doc.replace_range(a, b, text);
    }
    doc.end_undo_group();
}

pub fn request_paste(ctx: &egui::Context) {
    ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
}

/// The line of `pos` with its line end.
fn line_with_end(doc: &Document, pos: usize) -> (usize, usize) {
    let line = doc.line_of(pos);
    let end = if line + 1 < doc.len_lines() {
        doc.line_start(line + 1)
    } else {
        doc.len_chars()
    };
    (doc.line_start(line), end)
}

/// Whether a drag from `pos` drags the selected text; `modified` is with
/// Alt or Shift, `off` a preference.
fn drags_text(doc: &Document, view: &ViewState, pos: usize, modified: bool, off: bool) -> bool {
    !(off || modified || view.touch)
        && view.rect.is_none()
        && !doc.has_multiple()
        && !doc.sel.is_empty()
        && doc.sel.start() < pos
        && pos < doc.sel.end()
}

/// Whether the caret is on at `now` (in seconds), and the milliseconds until
/// that changes. It is on for `half` ms and off for as long, 0 is always on.
/// `caret` is the document's revision and the caret in it: one that types or
/// moves starts anew, so that it is seen while it does.
fn blink(view: &mut ViewState, caret: (u64, usize), now: f64, half: u64) -> (bool, Option<u64>) {
    if view.blink.0 != Some(caret) {
        view.blink = (Some(caret), now);
    }
    if half == 0 {
        return (true, None);
    }
    let t = ((now - view.blink.1).max(0.0) * 1000.0) as u64;
    (t % (2 * half) < half, Some(half - t % half))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caret_that_moves_does_not_blink() {
        let mut view = ViewState::default();
        let mut at = |caret, now| blink(&mut view, caret, now, 600);
        assert_eq!(at((1, 5), 10.0), (true, Some(600)));
        assert_eq!(at((1, 5), 10.75), (false, Some(450)));
        // typed, then moved, while it was off
        assert_eq!(at((2, 6), 10.75), (true, Some(600)));
        assert_eq!(at((2, 6), 11.5), (false, Some(450)));
        assert_eq!(at((2, 5), 11.5), (true, Some(600)));
        assert_eq!(at((2, 5), 12.75), (true, Some(550)));
        assert_eq!(blink(&mut view, (2, 5), 20.0, 0), (true, None));
    }

    fn settings() -> EditorSettings {
        EditorSettings {
            font_size: 12.0,
            document_font: None,
            tab_width: 4,
            indent: Default::default(),
            auto_indent: Default::default(),
            indent_kind: Default::default(),
            pairs: Default::default(),
            lang_pairs: Default::default(),
            rainbow: false,
            delimiters: ('(', ')', false),
            show_whitespace: false,
            show_npc: false,
            show_cc: true,
            show_eol: false,
            indent_guides: false,
            word_wrap: false,
            wrap: Default::default(),
            wrap_symbol: false,
            multi_editing: true,
            column_to_multi: true,
            prefs: Default::default(),
            colors: crate::theme::Theme::new(crate::theme::Mode::Light).editor,
            font_style: Default::default(),
            markdown_tables: false,
            sticky_scroll: false,
            backdrop: None,
            cats: Default::default(),
            fps_counter: false,
            power: Default::default(),
            minimap: false,
            scroll_marks: false,
            typewriter: false,
        }
    }

    /// The quick way over plain text finds the columns that going through
    /// the characters one by one finds.
    #[test]
    fn columns_of_plain_text_are_found_quickly() {
        let plain = "abcdefghij".repeat(20);
        let lines = [
            String::new(),
            plain.clone(),
            format!("{plain}\tx\ty"),
            format!("{plain}漢字 e\u{301}!{plain}"),
            format!("\t{plain}"),
            format!("{}\u{301}x", "a".repeat(64)),
        ];
        for line in &lines {
            let count = line.chars().count();
            let cells: Vec<_> = columns(line.chars(), 0, 4).collect();
            assert_eq!(cells.len(), count);
            for offset in 0..=count {
                let col = offset.checked_sub(1).map_or(0, |i| cells[i].2);
                assert_eq!(col_of(line, offset, 4), col, "{offset} in {line:?}");
                // back at the same column, if not at the same character
                let back = offset_at_col(line, col, 4);
                assert_eq!(col_of(line, back, 4), col, "{offset} in {line:?}");
            }
        }
    }

    #[test]
    fn a_predicted_edit_is_gone_to_and_then_made() {
        let mut doc = Document::from_bytes(b"total\r\na\r\ncount\r\nb\r\ncount");
        doc.set_caret(5, false);
        let edit = |start: usize, text: &str| TextEdit {
            start,
            end: start + 5,
            text: text.into(),
        };
        let mut view = ViewState {
            next_edit: Some(NextEdit {
                edit: edit(10, "x\ntotal"),
                more: vec![edit(20, "total")],
                revision: doc.revision(),
                caret: 5,
            }),
            ..Default::default()
        };
        assert!(view.next_edit.as_ref().unwrap().live(&doc, &view));
        // Tab: there
        take_next_edit(&mut doc, &mut view);
        assert_eq!(doc.sel.caret, 10);
        let n = view.next_edit.clone().unwrap();
        assert!(n.live(&doc, &view) && n.at_caret(&doc));
        // Tab: made, with the document's line breaks, and the next offered
        take_next_edit(&mut doc, &mut view);
        assert_eq!(doc.text(), "total\r\na\r\nx\r\ntotal\r\nb\r\ncount");
        let n = view.next_edit.clone().unwrap();
        assert!(n.live(&doc, &view) && !n.at_caret(&doc) && !view.ask_next_edit);
        take_next_edit(&mut doc, &mut view);
        take_next_edit(&mut doc, &mut view);
        assert_eq!(doc.text(), "total\r\na\r\nx\r\ntotal\r\nb\r\ntotal");
        assert!(view.next_edit.is_none() && view.ask_next_edit);
        doc.undo();
        assert!(doc.text().ends_with("count"));
        // a moved caret drops it
        let n = NextEdit {
            edit: edit(0, "count"),
            more: Vec::new(),
            revision: doc.revision(),
            caret: 1,
        };
        assert!(!n.live(&doc, &view));
    }

    #[test]
    fn ghost_text_is_taken_in_parts() {
        let mut doc = Document::from_bytes(b"let x = ");
        doc.eol = nex_core::Eol::Unix;
        doc.set_caret(8, false);
        let mut view = ViewState {
            ghost: Some(Ghost {
                at: 8,
                revision: doc.revision(),
                text: "foo_bar(1);\nnext".into(),
                over: 0,
            }),
            ..Default::default()
        };
        assert!(view.ghost.as_ref().unwrap().live(&doc, &view));
        // Ctrl+Right: the next word
        let n = view.ghost.as_ref().unwrap().next_word_len();
        take_ghost(&mut doc, &mut view, n);
        assert_eq!(doc.text(), "let x = foo_bar");
        let g = view.ghost.clone().unwrap();
        assert!(g.live(&doc, &view) && g.text == "(1);\nnext");
        // Tab: the rest, one undo step
        take_ghost(&mut doc, &mut view, g.text.chars().count());
        assert_eq!(doc.text(), "let x = foo_bar(1);\nnext");
        assert!(view.ghost.is_none());
        doc.undo();
        assert_eq!(doc.text(), "let x = foo_bar");
        // a moved caret: no longer offered
        let g = Ghost {
            at: 3,
            revision: doc.revision(),
            text: "x".into(),
            over: 0,
        };
        assert!(!g.live(&doc, &view));
        // brackets after the caret that the completion has in its middle
        let mut doc = Document::from_bytes(b"if ()\nend");
        doc.set_caret(4, false);
        view.ghost = Some(Ghost {
            at: 4,
            revision: doc.revision(),
            text: "x) {".into(),
            over: 1,
        });
        take_ghost(&mut doc, &mut view, 1);
        assert_eq!(doc.text(), "if (x)\nend");
        take_ghost(&mut doc, &mut view, 3);
        assert_eq!(doc.text(), "if (x) {\nend");
        doc.undo();
        assert_eq!(doc.text(), "if (x)\nend");
    }

    #[test]
    fn copy_and_cut_line_without_selection() {
        let mut doc = Document::from_bytes(b"one\ntwo\nthree");
        doc.set_caret(5, false); // in "two"
        assert_eq!(copy_text(&doc, false), None);
        assert_eq!(copy_text(&doc, true).as_deref(), Some("two\n"));
        // pasted, the copied line goes in above the caret's line
        assert!(paste_line(&mut doc, "two\n"));
        assert_eq!(doc.text(), "one\ntwo\ntwo\nthree");
        let mut view = ViewState::default();
        let mut cut = String::new();
        doc.set_caret(doc.len_chars(), false); // on "three", the last line
        cut_multi(&mut doc, &mut view, 4, true, |t| cut = t);
        assert_eq!(cut, "three\n");
        assert_eq!(doc.text(), "one\ntwo\ntwo");
    }

    #[test]
    fn control_characters_are_not_typed() {
        assert_eq!(strip_c0("a\u{1}b\tc"), "ab\tc");
        assert_eq!(strip_c0("plain"), "plain");
    }

    #[test]
    fn dragged_text_moves_or_copies() {
        let mut doc = Document::from_bytes(b"abc def ghi");
        doc.select(0, 3);
        drop_selection(&mut doc, 8, false);
        assert_eq!(doc.text(), " def abcghi");
        assert_eq!(doc.selected_text(), "abc");
        doc.select(1, 4); // "def"
        drop_selection(&mut doc, 0, true);
        assert_eq!(doc.text(), "def def abcghi");
        // dropped inside itself: only the caret moves
        doc.select(0, 3);
        drop_selection(&mut doc, 2, false);
        assert_eq!(doc.text(), "def def abcghi");
        assert!(doc.sel.is_empty());
    }

    #[test]
    fn virtual_space_keys() {
        let mut s = settings();
        s.prefs.virtual_space = true;
        let mut doc = Document::from_bytes(b"ab\nabcdef");
        let mut view = ViewState::default();
        doc.set_caret(2, false); // end of "ab"
        let none = Modifiers::NONE;
        assert!(virtual_key(
            &mut doc,
            &mut view,
            Key::ArrowRight,
            none,
            10,
            &s
        ));
        assert!(virtual_key(
            &mut doc,
            &mut view,
            Key::ArrowRight,
            none,
            10,
            &s
        ));
        assert_eq!(virtual_cols(&doc, &view), 2);
        // down keeps the column: 4 on the longer line
        assert!(virtual_key(
            &mut doc,
            &mut view,
            Key::ArrowDown,
            none,
            10,
            &s
        ));
        assert_eq!(doc.sel.caret, 3 + 4);
        assert!(virtual_key(&mut doc, &mut view, Key::ArrowUp, none, 10, &s));
        assert_eq!((doc.sel.caret, virtual_cols(&doc, &view)), (2, 2));
        // typing there fills the gap with blanks
        fill_virtual(&mut doc, &mut view);
        doc.insert("x");
        assert_eq!(doc.line_text(0), "ab  x");
    }

    #[test]
    fn typing_in_a_column_fills_short_lines() {
        let mut doc = Document::from_bytes(b"abcdef\nab\nabcdef");
        let mut view = ViewState::default();
        // Alt+drag from line 1 column 4 to line 3 column 4
        let r = RectSel {
            anchor: (0, 4),
            caret: (2, 4),
        };
        apply_rect(&mut doc, &r, 4);
        view.rect = Some(r);
        assert_eq!(doc.selections().len(), 3);
        type_multi(&mut doc, &mut view, "|", 4);
        assert_eq!(doc.text(), "abcd|ef\nab  |\nabcd|ef");
        // the column carries on after what was typed
        assert_eq!(view.rect.map(|r| r.cols()), Some((5, 5)));
        type_multi(&mut doc, &mut view, "+", 4);
        assert_eq!(doc.text(), "abcd|+ef\nab  |+\nabcd|+ef");
        // one undo takes back one keystroke on every line
        doc.undo();
        assert_eq!(doc.text(), "abcd|ef\nab  |\nabcd|ef");
        doc.undo();
        assert_eq!(doc.text(), "abcdef\nab\nabcdef");
    }

    #[test]
    fn column_selection_copies_and_cuts_by_line() {
        let mut doc = Document::from_bytes(b"12345\n67890\nabcde");
        doc.eol = nex_core::Eol::Unix;
        let mut view = ViewState::default();
        let r = RectSel {
            anchor: (0, 1),
            caret: (2, 3),
        };
        apply_rect(&mut doc, &r, 4);
        view.rect = Some(r);
        assert_eq!(doc.selections_text(), "23\n78\nbc");
        let mut copied = String::new();
        cut_multi(&mut doc, &mut view, 4, true, |t| copied = t);
        assert_eq!(copied, "23\n78\nbc");
        assert_eq!(doc.text(), "145\n690\nade");
        // pasting it back gives every line its piece
        paste_multi(&mut doc, &mut view, &copied, 4);
        assert_eq!(doc.text(), "12345\n67890\nabcde");
    }

    #[test]
    fn keys_move_every_caret() {
        let s = settings();
        let mut doc = Document::from_bytes(b"one\ntwo\nsix");
        let mut view = ViewState::default();
        doc.set_selections(
            Selection {
                anchor: 0,
                caret: 0,
            },
            vec![
                Selection {
                    anchor: 4,
                    caret: 4,
                },
                Selection {
                    anchor: 8,
                    caret: 8,
                },
            ],
        );
        handle_key_multi(&mut doc, &mut view, Key::End, Modifiers::NONE, 10, &s);
        type_multi(&mut doc, &mut view, ";", 4);
        assert_eq!(doc.text(), "one;\ntwo;\nsix;");
        handle_key_multi(&mut doc, &mut view, Key::Backspace, Modifiers::NONE, 10, &s);
        assert_eq!(doc.text(), "one\ntwo\nsix");
        // Esc keeps only the main caret
        handle_key_multi(&mut doc, &mut view, Key::Escape, Modifiers::NONE, 10, &s);
        assert!(!doc.has_multiple());
        // Alt+Shift+Down twice: a column of carets
        let alt_shift = Modifiers {
            alt: true,
            shift: true,
            ..Modifiers::NONE
        };
        doc.set_caret(1, false);
        handle_key_multi(&mut doc, &mut view, Key::ArrowDown, alt_shift, 10, &s);
        handle_key_multi(&mut doc, &mut view, Key::ArrowDown, alt_shift, 10, &s);
        handle_key_multi(&mut doc, &mut view, Key::ArrowRight, alt_shift, 10, &s);
        assert_eq!(
            doc.selections_text(),
            format!("n{0}w{0}i", doc.eol.as_str())
        );
        // the key events of typed letters and of Ctrl+C leave it alone
        handle_key_multi(&mut doc, &mut view, Key::X, Modifiers::NONE, 10, &s);
        handle_key_multi(&mut doc, &mut view, Key::C, Modifiers::COMMAND, 10, &s);
        assert!(view.rect.is_some());
        type_multi(&mut doc, &mut view, "_", 4);
        assert_eq!(doc.text(), "o_e\nt_o\ns_x");
        // without Column Selection to Multi-Editing an arrow key ends it
        let single = EditorSettings {
            column_to_multi: false,
            ..s
        };
        handle_key_multi(
            &mut doc,
            &mut view,
            Key::ArrowLeft,
            Modifiers::NONE,
            10,
            &single,
        );
        assert!(!doc.has_multiple());
    }

    #[test]
    fn column_editor_numbers_and_text() {
        assert_eq!(format_number(5, 10, false, 3, Leading::Zeros), "005");
        assert_eq!(format_number(5, 10, false, 3, Leading::Spaces), "  5");
        assert_eq!(format_number(5, 10, false, 3, Leading::None), "5  ");
        assert_eq!(format_number(255, 16, true, 2, Leading::None), "FF");
        assert_eq!(format_number(5, 2, false, 0, Leading::None), "101");

        // single caret: from its line down, in its column
        let mut doc = Document::from_bytes(b"a\nbb\n\nc");
        let mut view = ViewState::default();
        doc.set_caret(1, false);
        let numbers = ColumnInsert::Numbers {
            initial: 8,
            step: 1,
            repeat: 1,
            base: 10,
            upper: false,
            lead: Leading::Zeros,
        };
        column_insert(&mut doc, &mut view, &numbers, 4);
        assert_eq!(doc.text(), "a08\nb09b\n 10\nc11");
        doc.undo();
        assert_eq!(doc.text(), "a\nbb\n\nc");

        // a column: each line gets its piece, selected
        let r = RectSel {
            anchor: (0, 1),
            caret: (3, 1),
        };
        apply_rect(&mut doc, &r, 4);
        view.rect = Some(r);
        let repeat = ColumnInsert::Numbers {
            initial: 1,
            step: 2,
            repeat: 2,
            base: 10,
            upper: false,
            lead: Leading::None,
        };
        column_insert(&mut doc, &mut view, &repeat, 4);
        assert_eq!(doc.text(), "a1\nb1b\n 3\nc3");
        assert_eq!(doc.selections().len(), 4);
        column_insert(&mut doc, &mut view, &ColumnInsert::Text("x".into()), 4);
        assert_eq!(doc.text(), "ax\nbxb\n x\ncx");
    }

    #[test]
    fn control_character_boxes_take_their_width() {
        // the defaults: control characters in boxes, NPCs as themselves
        assert_eq!(char_cols('\u{3}'), 4); // ETX
        assert_eq!(char_cols('\u{8}'), 3); // BS
        assert_eq!(char_cols('\u{a0}'), 1); // NBSP shows as a space
                                            // the text after a box starts after it, and a click on its right
                                            // half lands after it
        let line = "a\u{1b}b";
        assert_eq!(col_of(line, 2, 4), 5);
        assert_eq!(offset_at_col(line, 5, 4), 2);
        assert_eq!(offset_at_col(line, 2, 4), 1);
        assert_eq!(offset_at_col(line, 4, 4), 2);
        let all = Representations {
            show_cc: true,
            show_npc: true,
            include_cc: true,
            codepoint: true,
        };
        assert_eq!(all.box_cols('\u{0}'), Some(7)); // U+0000
        assert_eq!(all.box_cols('\u{a0}'), Some(7)); // U+00A0
        assert_eq!(all.label('\u{1d}').unwrap().0, "U+001D");
        let hidden = Representations {
            show_cc: false,
            ..Representations::default()
        };
        assert_eq!(hidden.box_cols('\u{0}'), None);
        assert_eq!(hidden.label('\u{0}'), None);
        assert_eq!(Representations::default().label('\u{14}').unwrap().0, "DC4");
    }

    #[test]
    fn wide_characters_take_two_columns() {
        // "日本語 abc": three wide characters, a space and ASCII
        let line = "日本語 abc";
        assert_eq!(char_cols('日'), 2);
        assert_eq!(char_cols('ｱ'), 1); // halfwidth katakana
        assert_eq!(char_cols('\u{301}'), 0); // combining acute accent
        assert_eq!(col_of(line, 0, 4), 0);
        assert_eq!(col_of(line, 1, 4), 2);
        assert_eq!(col_of(line, 3, 4), 6);
        assert_eq!(col_of(line, 4, 4), 7);
        // a tab after a wide character goes to the next tab stop
        assert_eq!(col_of("日\tx", 2, 4), 4);
        // clicks: the column before a character's middle is before it
        assert_eq!(offset_at_col(line, 0, 4), 0);
        assert_eq!(offset_at_col(line, 2, 4), 1);
        assert_eq!(offset_at_col(line, 4, 4), 2);
        assert_eq!(offset_at_col(line, 7, 4), 4);
        assert_eq!(offset_at_col(line, 99, 4), 7);
        for off in 0..=line.chars().count() {
            assert_eq!(offset_at_col(line, col_of(line, off, 4), 4), off);
        }
        // the status bar counts characters, as Notepad++ does
        assert_eq!(char_col_of(line, 4, 4), 4);
        assert_eq!(char_col_of("日\tx", 2, 4), 4);
    }

    #[test]
    fn wide_glyphs_sit_on_the_grid() {
        let chars: Vec<char> = "a日b".chars().collect();
        let cells = row_cells(
            &chars,
            0,
            0,
            &[],
            4,
            0,
            4,
            Color32::WHITE,
            &Default::default(),
        );
        let cols: Vec<_> = cells.iter().map(|c| (c.col, c.cols, c.c)).collect();
        assert_eq!(cols, vec![(0, 1, 'a'), (1, 2, '日'), (3, 1, 'b')]);
        let font = FontId::monospace(10.0);
        // a fallback font draws 日 16 wide on a grid of 6
        let job = grid_job(
            &cells,
            (0, 4),
            false,
            6.0,
            |_| 16.0,
            |_: &str, _: &FontId| 0.0,
            &font,
            None,
        );
        let parts: Vec<(String, f32)> = job
            .sections
            .iter()
            .map(|s| {
                (
                    job.text[s.byte_range.start.0..s.byte_range.end.0].to_string(),
                    s.leading_space,
                )
            })
            .collect();
        // 日 is wider than its 12: drawn smaller to fit them, so that b
        // still lands on column 3
        assert_eq!(
            parts,
            vec![
                ("a".to_string(), 0.0),
                ("日".to_string(), 0.0),
                ("b".to_string(), 0.0)
            ]
        );
        assert_eq!(job.sections[1].format.font_id.size, 10.0 * 12.0 / 16.0);
        assert_eq!(job.sections[2].format.font_id.size, 10.0);
        // a narrower glyph (10) is centred in its two columns, and b lands
        // on column 3 (18)
        let job = grid_job(
            &cells,
            (0, 4),
            false,
            6.0,
            |_| 10.0,
            |_: &str, _: &FontId| 0.0,
            &font,
            None,
        );
        let parts: Vec<(String, f32)> = job
            .sections
            .iter()
            .map(|s| {
                (
                    job.text[s.byte_range.start.0..s.byte_range.end.0].to_string(),
                    s.leading_space,
                )
            })
            .collect();
        assert_eq!(
            parts,
            vec![
                ("a".to_string(), 0.0),
                ("日".to_string(), 1.0),
                ("b".to_string(), 1.0)
            ]
        );
        // right to left: the last character first, from column 4 back
        let job = grid_job(
            &cells,
            (0, 4),
            true,
            6.0,
            |_| 10.0,
            |_: &str, _: &FontId| 0.0,
            &font,
            None,
        );
        let parts: Vec<(String, f32)> = job
            .sections
            .iter()
            .map(|s| {
                (
                    job.text[s.byte_range.start.0..s.byte_range.end.0].to_string(),
                    s.leading_space,
                )
            })
            .collect();
        assert_eq!(
            parts,
            vec![
                ("b".to_string(), 0.0),
                ("日".to_string(), 1.0),
                ("a".to_string(), 1.0)
            ]
        );
    }

    /// The sections of a layout job: text and the room before it.
    fn job_parts(job: &egui::text::LayoutJob) -> Vec<(String, f32)> {
        job.sections
            .iter()
            .map(|s| {
                (
                    job.text[s.byte_range.start.0..s.byte_range.end.0].to_string(),
                    s.leading_space,
                )
            })
            .collect()
    }

    #[test]
    fn words_that_join_are_shaped_as_one() {
        let font = FontId::monospace(10.0);
        // Devanagari: a conjunct (ksha) and a vowel sign go to the font
        // together, in the order of the text, centred in their columns
        let chars: Vec<char> = "a क्षि b".chars().collect();
        let cells = row_cells(
            &chars,
            0,
            0,
            &[],
            4,
            0,
            8,
            Color32::WHITE,
            &Default::default(),
        );
        let job = grid_job(
            &cells,
            (0, 8),
            false,
            6.0,
            |_| 6.0,
            |s: &str, _: &FontId| s.chars().count() as f32 * 3.0,
            &font,
            None,
        );
        let parts = job_parts(&job);
        assert_eq!(parts[1].0, "क्षि");
        // "a " ends at 12; the word, 4 * 3 = 12 wide, is centred in the
        // columns its letters take
        let cols: usize = cells[2..cells.len() - 2].iter().map(|c| c.cols).sum();
        assert_eq!(parts[1].1, (cols as f32 * 6.0 - 12.0) / 2.0);
        assert_eq!(parts[2].0, " b");

        // Arabic in a left-to-right line: the word reads right to left,
        // so the screen order of its cells is reversed, but the font gets
        // it in the order of the text to join its letters
        let line: Vec<char> = "x سلام".chars().collect();
        let map = crate::bidi::RowMap::new(&line, 0, line.len(), 4, false).unwrap();
        let mut cells = row_cells(
            &line,
            0,
            0,
            &[],
            4,
            0,
            6,
            Color32::WHITE,
            &Default::default(),
        );
        for cell in &mut cells {
            let p = map.place(cell.at).unwrap();
            cell.col = p.vcol;
            cell.rtl = p.rtl;
        }
        cells.sort_by_key(|c| c.col);
        let job = grid_job(
            &cells,
            (0, 6),
            false,
            6.0,
            |_| 6.0,
            |_: &str, _: &FontId| 12.0,
            &font,
            None,
        );
        let parts = job_parts(&job);
        assert_eq!(parts.last().unwrap().0, "سلام");
        // four columns (24) and 12 wide: centred, 6 to each side
        assert_eq!(parts.last().unwrap().1, 6.0);

        // Devanagari under Text Direction RTL: drawn from the right, the
        // viramas still go to the font with their consonants, one word
        let line: Vec<char> = "क्षत्रिय".chars().collect();
        let map = crate::bidi::RowMap::new(&line, 0, line.len(), 4, true).unwrap();
        let mut cells = row_cells(
            &line,
            0,
            0,
            &[],
            4,
            0,
            8,
            Color32::WHITE,
            &Default::default(),
        );
        for cell in &mut cells {
            let p = map.place(cell.at).unwrap();
            cell.col = p.vcol + cell.col - p.lcol;
            cell.rtl = p.rtl;
        }
        cells.sort_by_key(|c| c.col);
        let job = grid_job(
            &cells,
            (0, 6),
            true,
            6.0,
            |_| 6.0,
            |_: &str, _: &FontId| 30.0,
            &font,
            None,
        );
        let parts = job_parts(&job);
        assert_eq!(parts, vec![("क्षत्रिय".to_string(), 3.0)]);
    }

    #[test]
    fn marks_without_a_letter_keep_their_size() {
        // Hebrew points at the start of a line: no columns to fit them to
        let chars: Vec<char> = "\u{05B0}\u{05B1}".chars().collect();
        let cells = row_cells(
            &chars,
            0,
            0,
            &[],
            4,
            0,
            1,
            Color32::WHITE,
            &Default::default(),
        );
        assert!(cells.iter().all(|c| c.cols == 0));
        let job = grid_job(
            &cells,
            (0, 1),
            true,
            6.0,
            |_| 6.0,
            |_: &str, _: &FontId| 5.0,
            &FontId::monospace(10.0),
            None,
        );
        assert!(!job.sections.is_empty());
        assert!(job.sections.iter().all(|s| s.format.font_id.size == 10.0));
    }

    #[test]
    fn an_emoji_of_several_characters_takes_two_columns() {
        for e in [
            "😀",
            "👩\u{200D}💻",
            "👍🏽",
            "🇸🇰",
            "❤\u{FE0F}",
            "1\u{FE0F}\u{20E3}",
        ] {
            let n = e.chars().count();
            let line = format!("a{e}b");
            let col = |off| col_of(&line, off, 4);
            assert_eq!((col(1), col(1 + n), col(2 + n)), (1, 3, 4), "{e}");
            // a click lands before or after it, never inside
            for (c, off) in [(1, 1), (2, 1), (3, 1 + n), (4, 2 + n)] {
                assert_eq!(offset_at_col(&line, c, 4), off, "{e} at {c}");
            }
            let chars: Vec<char> = line.chars().collect();
            let cells = row_cells(
                &chars,
                0,
                0,
                &[],
                4,
                0,
                4,
                Color32::WHITE,
                &Default::default(),
            );
            let job = grid_job(
                &cells,
                (0, 4),
                false,
                6.0,
                |_| 6.0,
                |s: &str, _: &FontId| {
                    assert_eq!(s, e);
                    16.0
                },
                &FontId::monospace(10.0),
                None,
            );
            // drawn as one, made to fit
            let parts = job_parts(&job);
            assert_eq!(parts.len(), 3, "{e}");
            assert_eq!(parts[1].0, e);
            let size = job.sections[1].format.font_id.size;
            assert!((size - 7.5).abs() < 1e-3);
            assert!(parts.iter().all(|p| p.1.abs() < 1e-3), "{e}: {parts:?}");
        }
        // symbols of the text stay text
        assert_eq!(col_of("❤b", 1, 4), 1);
    }

    /// Where each character of `line` is drawn, on columns `col` wide.
    fn drawn_at(line: &str, col: f32, scale: f32) -> Vec<(char, f32)> {
        let ctx = egui::Context::default();
        let mut out = Vec::new();
        let input = egui::RawInput {
            viewports: std::iter::once((
                egui::ViewportId::ROOT,
                egui::ViewportInfo {
                    native_pixels_per_point: Some(scale),
                    ..Default::default()
                },
            ))
            .collect(),
            ..Default::default()
        };
        let mut o = ctx.run_ui(input, |ui| {
            let font = FontId::monospace(13.0);
            let advance = ui.fonts_mut(|f| f.glyph_width(&font, 'm'));
            let chars: Vec<char> = line.chars().collect();
            let n = col_of(line, chars.len(), 4);
            let cells = row_cells(
                &chars,
                0,
                0,
                &[],
                4,
                0,
                n,
                Color32::WHITE,
                &Default::default(),
            );
            let job = grid_job(
                &cells,
                (0, n),
                false,
                Grid { col, advance },
                |c| ui.fonts_mut(|f| f.glyph_width(&font, c)),
                |s: &str, f: &FontId| {
                    let g = ui
                        .fonts_mut(|x| x.layout_no_wrap(s.to_string(), f.clone(), Color32::WHITE));
                    g.size().x
                },
                &font,
                None,
            );
            let galley = ui.painter().layout_job(job);
            out = galley.rows[0]
                .glyphs
                .iter()
                .map(|g| (g.chr, g.pos.x))
                .collect();
        });
        o.textures_delta.clear();
        out
    }

    #[test]
    fn characters_stand_on_their_columns_at_every_scale() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            // wider and narrower than the font's own 7.8 points
            for px in [7.0f32, 8.0, 9.0, 12.0, 16.0] {
                let col = px / scale;
                if (col - 7.8).abs() * scale > 1.0 {
                    continue;
                }
                let line = "let x = é != ж;\t// a =>= b 1234567890 (end) of a longer line";
                for (i, (c, x)) in drawn_at(line, col, scale).into_iter().enumerate() {
                    // the tab after 15 characters is one space
                    let want = i as f32 * col;
                    assert!((x - want).abs() < 0.02, "{c:?} {i} at {x}, not {want}");
                }
            }
        }
    }

    #[test]
    fn a_ligature_comes_apart_at_the_caret() {
        let chars: Vec<char> = "a !== b".chars().collect();
        let split = |caret: usize| -> Vec<String> {
            let mut cells = row_cells(
                &chars,
                0,
                0,
                &[],
                4,
                0,
                7,
                Color32::WHITE,
                &Default::default(),
            );
            split_ligature(&mut cells, caret);
            let job = grid_job(
                &cells,
                (0, 7),
                false,
                6.0,
                |_| 6.0,
                |_: &str, _: &FontId| 0.0,
                &FontId::monospace(10.0),
                None,
            );
            job_parts(&job).into_iter().map(|p| p.0).collect()
        };
        for caret in 2..=5 {
            let parts = split(caret);
            for sign in ["!", "="] {
                assert!(parts.iter().any(|p| p == sign), "{caret}: {parts:?}");
            }
            assert!(
                !parts.iter().any(|p| p.contains("==")),
                "{caret}: {parts:?}"
            );
        }
        assert!(split(0).iter().any(|p| p.contains("!==")));
        assert!(split(7).iter().any(|p| p.contains("!==")));
    }

    #[test]
    fn wrapped_wide_text_breaks_by_columns() {
        // ten wide characters in rows of 8 columns: four a row
        let text = "あいうえおかきくけこ";
        assert_eq!(crate::wrap::breaks(text, 8, 4), vec![4, 8]);
    }

    #[test]
    fn indent_guides_follow_the_block() {
        assert_eq!(indent_cols("    x", 4), Some(4));
        assert_eq!(indent_cols("\t  x", 4), Some(6));
        assert_eq!(indent_cols("x", 4), Some(0));
        assert_eq!(indent_cols("   ", 4), None);
        assert_eq!(indent_cols("", 4), None);

        let doc = Document::from_bytes(b"a {\n        b\n\n    c\n}\n");
        assert_eq!(guide_extent(&doc, 0, 4), 0);
        assert_eq!(guide_extent(&doc, 1, 4), 8);
        // the empty line takes the deeper of its neighbours
        assert_eq!(guide_extent(&doc, 2, 4), 8);
        assert_eq!(guide_extent(&doc, 3, 4), 4);
        assert_eq!(guide_extent(&doc, 5, 4), 0);
    }

    /// Esc with the word completion list open closes the list, keeps the
    /// editor focused and is not seen by anything drawn after it.
    #[test]
    fn escape_closes_completion_list() {
        use crate::lsp_ui::{CallTip, CompletionEntry, CompletionList};
        let ctx = egui::Context::default();
        let mut doc = Document::from_bytes(b"hello help he");
        doc.set_caret(doc.len_chars(), false);
        let mut view = ViewState {
            focus: true,
            ..Default::default()
        };
        let s = settings();
        let id = egui::Id::unique("editor");
        let frame = |doc: &mut Document, view: &mut ViewState, escape: bool| {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0))),
                ..Default::default()
            };
            if escape {
                input.events.push(Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                });
            }
            let mut leaked = false;
            let mut out = ctx.run_ui(input, |ui| {
                let mut highlight =
                    |_: &Document, _: usize, _: usize, _: &crate::syntax::Shown| Vec::new();
                show(ui, doc, view, &s, id, &mut highlight, |_, _| {});
                leaked = ui.input(|i| i.key_pressed(Key::Escape));
            });
            out.textures_delta.clear();
            leaked
        };
        let list = || CompletionList {
            entries: ["hello", "help"]
                .into_iter()
                .map(|w| CompletionEntry {
                    label: w.into(),
                    detail: None,
                    kind: None,
                    styled: None,
                    deprecated: false,
                })
                .collect(),
            selected: 0,
            word_start: 11,
            local: true,
            doc: None,
        };
        frame(&mut doc, &mut view, false);
        frame(&mut doc, &mut view, false);
        assert!(ctx.memory(|m| m.has_focus(id)));
        // the list opens after the editor drew (as the auto-completion
        // does), and Esc comes in the very next frame
        view.lsp.completion = Some(list());
        view.lsp.calltip = Some(CallTip {
            signatures: vec!["help(a)".into()],
            ..Default::default()
        });
        assert!(!frame(&mut doc, &mut view, true), "Esc leaked");
        assert!(view.lsp.completion.is_none());
        assert!(view.lsp.calltip.is_some(), "one press closes the list only");
        assert!(ctx.memory(|m| m.has_focus(id)), "the editor lost focus");
        assert!(!frame(&mut doc, &mut view, true));
        assert!(view.lsp.calltip.is_none());
        assert_eq!(doc.text(), "hello help he");
        assert!(ctx.memory(|m| m.has_focus(id)));
    }

    /// Draws `doc` in a window of 800 by 400 points.
    fn draw(
        ctx: &egui::Context,
        doc: &mut Document,
        view: &mut ViewState,
        s: &EditorSettings,
        time: f64,
        events: Vec<Event>,
    ) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 400.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let mut highlight =
                |_: &Document, _: usize, _: usize, _: &crate::syntax::Shown| Vec::new();
            let id = egui::Id::unique("sticky test");
            show(ui, doc, view, s, id, &mut highlight, |_, _| {});
        });
        out.textures_delta.clear();
    }

    /// A function of 200 lines in an impl block.
    fn nested() -> (Document, ViewState) {
        let body = "        call();\n".repeat(200);
        let text = format!("impl A {{\n    fn f() {{\n{body}    }}\n}}\n");
        let mut doc = Document::new();
        doc.insert(&text);
        let levels = crate::fold::levels_of(nex_core::LangType::RUST, &text);
        let view = ViewState {
            folds: Some((doc.revision(), "Rust", std::sync::Arc::new(levels))),
            ..Default::default()
        };
        (doc, view)
    }

    #[test]
    fn the_caret_stays_below_pinned_lines() {
        let mut s = settings();
        s.sticky_scroll = true;
        s.prefs.plain_scrolling = true;
        let (mut doc, mut view) = nested();
        let ctx = egui::Context::default();
        let mut time = 0.0;
        for line in [150, 100, 60] {
            // up to a line above the screen
            doc.set_caret(doc.line_start(line), false);
            view.reveal_caret = true;
            for _ in 0..4 {
                time += 0.5;
                draw(&ctx, &mut doc, &mut view, &s, time, Vec::new());
            }
            let caret = view.caret_rect.expect("on screen");
            let top = view.text_rect.unwrap().top();
            let row_h = caret.height();
            // `impl A` and `fn f` are pinned over the text
            assert!(
                caret.top() >= top + 2.0 * row_h - 0.5,
                "line {line}: {caret:?}"
            );
        }
        // a click on the second pinned line goes to it
        let row_h = view.caret_rect.unwrap().height();
        let top = view.text_rect.unwrap().top();
        let at = pos2(200.0, top + 1.5 * row_h);
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for e in [Event::PointerMoved(at), button(true), button(false)] {
            time += 0.05;
            draw(&ctx, &mut doc, &mut view, &s, time, vec![e]);
        }
        assert_eq!(doc.sel.caret, doc.line_start(1) + 4);
        assert!(doc.sel.is_empty());
    }

    #[test]
    fn a_click_in_the_minimap_scrolls_and_leaves_the_caret() {
        let mut s = settings();
        s.minimap = true;
        s.scroll_marks = true;
        let (mut doc, mut view) = nested();
        doc.set_caret(0, false);
        let ctx = egui::Context::default();
        draw(&ctx, &mut doc, &mut view, &s, 0.0, Vec::new());
        // the text ends where the minimap begins
        let side = crate::minimap::width(800.0) + crate::minimap::STRIP;
        assert!(view.text_rect.unwrap().right() <= 800.0 - side);
        let at = pos2(800.0 - side + 20.0, 300.0);
        let press = Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        };
        draw(
            &ctx,
            &mut doc,
            &mut view,
            &s,
            0.1,
            vec![Event::PointerMoved(at)],
        );
        draw(&ctx, &mut doc, &mut view, &s, 0.2, vec![press]);
        for i in 0..3 {
            draw(
                &ctx,
                &mut doc,
                &mut view,
                &s,
                0.3 + i as f64 * 0.1,
                Vec::new(),
            );
        }
        assert!(view.visible_lines.0 > 50, "{:?}", view.visible_lines);
        assert_eq!(doc.sel.caret, 0);
    }

    /// Presses, moves and releases the mouse, one frame each.
    struct Mouse {
        ctx: egui::Context,
        doc: Document,
        view: ViewState,
        s: EditorSettings,
        time: f64,
    }

    impl Mouse {
        fn new(text: &str) -> Self {
            let mut doc = Document::new();
            doc.insert(text);
            doc.set_caret(0, false);
            let mut m = Mouse {
                ctx: egui::Context::default(),
                doc,
                view: ViewState::default(),
                s: settings(),
                time: 0.0,
            };
            m.frame(0.0, Vec::new());
            m.frame(0.05, Vec::new());
            m
        }

        fn frame(&mut self, after: f64, events: Vec<Event>) {
            self.time += after;
            let Mouse {
                ctx,
                doc,
                view,
                s,
                time,
            } = self;
            draw(ctx, doc, view, s, *time, events);
        }

        /// The middle of a row at a column (a little right of its edge).
        fn at(&self, row: usize, col: usize) -> egui::Pos2 {
            let caret = self.view.caret_rect.expect("the caret is on screen");
            let text = self.view.text_rect.unwrap();
            let w = self
                .ctx
                .fonts_mut(|f| f.glyph_width(&FontId::monospace(self.s.font_size), 'a'));
            let (line, c) = line_col(&self.doc, self.doc.sel.caret, 4);
            pos2(
                caret.left() + (col as f32 - c as f32) * w + 1.0,
                (caret.center().y + (row as f32 - line as f32) * caret.height())
                    .max(text.top() + 1.0),
            )
        }

        fn button(&mut self, after: f64, at: egui::Pos2, pressed: bool, modifiers: Modifiers) {
            let e = Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            };
            let keys = Event::ModifiersChanged(modifiers);
            self.frame(after, vec![keys, Event::PointerMoved(at), e]);
        }
    }

    const NONE: Modifiers = Modifiers::NONE;

    #[test]
    fn the_caret_moves_as_the_button_goes_down() {
        let mut m = Mouse::new("alpha beta gamma\ndelta epsilon\nzeta\n");
        // within a word, further on in the line, on other lines
        for (row, col, pos) in [(0, 2, 2), (0, 4, 4), (0, 12, 12), (2, 1, 32), (1, 6, 23)] {
            let at = m.at(row, col);
            m.frame(1.0, vec![Event::PointerMoved(at)]);
            m.button(0.05, at, true, NONE);
            assert_eq!((m.doc.sel.anchor, m.doc.sel.caret), (pos, pos));
            // it shows there in that very frame
            let shown = m.view.caret_rect.unwrap();
            assert!((shown.left() - at.x).abs() < 2.5, "{shown:?} {at:?}");
            assert!(shown.y_range().contains(at.y));
            m.button(0.1, at, false, NONE);
            assert_eq!((m.doc.sel.anchor, m.doc.sel.caret), (pos, pos));
        }
    }

    #[test]
    fn a_second_press_selects_the_word_and_a_third_the_line() {
        let mut m = Mouse::new("alpha beta gamma\ndelta epsilon\n");
        let sel = |m: &Mouse| (m.doc.sel.anchor, m.doc.sel.caret);
        let at = m.at(0, 7);
        m.button(1.0, at, true, NONE);
        m.button(0.05, at, false, NONE);
        m.button(0.1, at, true, NONE);
        assert_eq!(sel(&m), (6, 10));
        m.button(0.05, at, false, NONE);
        assert_eq!(sel(&m), (6, 10));
        m.button(0.1, at, true, NONE);
        assert_eq!(sel(&m), (0, 17));
        m.button(0.05, at, false, NONE);
        assert_eq!(sel(&m), (0, 17));
        // a drag from the second press goes on by words, both ways
        let at = pos2(at.x, at.y);
        m.button(1.0, at, true, NONE);
        m.button(0.05, at, false, NONE);
        m.button(0.1, at, true, NONE);
        let to = pos2(at.x + 60.0, at.y);
        m.frame(0.05, vec![Event::PointerMoved(to)]);
        assert_eq!(sel(&m).0, 6);
        assert_eq!(sel(&m).1, 16);
        let to = pos2(at.x - 40.0, at.y);
        m.frame(0.05, vec![Event::PointerMoved(to)]);
        assert_eq!(sel(&m), (10, 0));
        m.button(0.05, to, false, NONE);
        assert_eq!(sel(&m), (10, 0));
    }

    #[test]
    fn a_press_in_the_selection_waits_for_a_drag() {
        let mut m = Mouse::new("alpha beta gamma\n");
        let inside = m.at(0, 8);
        let after = m.at(0, 16);
        let sel = |m: &Mouse| (m.doc.sel.anchor, m.doc.sel.caret);
        m.doc.select(6, 10);
        m.button(1.0, inside, true, NONE);
        assert_eq!(sel(&m), (6, 10));
        m.button(0.1, inside, false, NONE);
        assert_eq!(sel(&m), (8, 8));
        m.doc.select(6, 10);
        m.button(1.0, inside, true, NONE);
        m.frame(0.05, vec![Event::PointerMoved(after)]);
        m.button(0.05, after, false, NONE);
        assert_eq!(m.doc.text(), "alpha  gammabeta\n");
    }

    #[test]
    fn drags_and_modified_presses() {
        let mut m = Mouse::new("alpha beta gamma\ndelta epsilon\n");
        let sel = |m: &Mouse| (m.doc.sel.anchor, m.doc.sel.caret);
        let (a, b, c) = (m.at(0, 2), m.at(0, 12), m.at(1, 3));
        m.button(1.0, a, true, NONE);
        // held without moving, it selects nothing
        m.frame(1.0, Vec::new());
        assert_eq!(sel(&m), (2, 2));
        m.frame(0.05, vec![Event::PointerMoved(b)]);
        assert_eq!(sel(&m), (2, 12));
        m.button(0.05, b, false, NONE);
        assert_eq!(sel(&m), (2, 12));
        // Shift extends on the press
        m.button(1.0, c, true, Modifiers::SHIFT);
        assert_eq!(sel(&m), (2, 20));
        m.button(0.1, c, false, Modifiers::SHIFT);
        assert_eq!(sel(&m), (2, 20));
    }

    #[test]
    fn ctrl_presses_add_and_take_away_carets() {
        let mut m = Mouse::new("alpha beta gamma\ndelta epsilon\n");
        m.s.multi_editing = true;
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        let at = m.at(1, 3);
        let ctrl_frame = |m: &mut Mouse, after, down| {
            m.frame(0.0, vec![Event::PointerMoved(at)]);
            m.button(after, at, down, ctrl);
        };
        ctrl_frame(&mut m, 1.0, true);
        assert_eq!(m.doc.selections().len(), 2);
        ctrl_frame(&mut m, 0.1, false);
        assert_eq!(m.doc.selections().len(), 2);
        ctrl_frame(&mut m, 1.0, true);
        assert_eq!(m.doc.selections().len(), 2);
        ctrl_frame(&mut m, 0.1, false);
        assert_eq!(m.doc.selections().len(), 1);
        assert_eq!(m.doc.sel.caret, 0);
    }
}
