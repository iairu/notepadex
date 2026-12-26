//! Beyond Notepad++: Edit > Markdown. Formatting for Markdown documents, as
//! in Obsidian and Typora: bold, italic, headings, lists, tasks, quotes,
//! links, code, math, callouts, footnotes and a table of contents, each a
//! command of the menu, the command palette and the formatting bar
//! (crate::md_bar).
//!
//! Every command toggles: used on text that is formatted already, it takes
//! the formatting away. While Live Markdown Editing is on, the keys every
//! other Markdown editor has work in a Markdown document ([`KEYS`]);
//! elsewhere they stay what they are in Notepad++.
//!
//! Typing helps too: Enter goes on with a list, a task list or a quote (and
//! ends it on an empty item), Tab and Shift+Tab move an item with what is
//! under it, numbered lists count themselves, and an address pasted over
//! selected text makes a link of it.

use crate::app::App;
use egui::{Key, KeyboardShortcut, Modifiers};
use nex_core::Document;

pub const CMD_BOLD: i32 = 906_000;
pub const CMD_ITALIC: i32 = 906_001;
pub const CMD_STRIKE: i32 = 906_002;
pub const CMD_HIGHLIGHT: i32 = 906_003;
pub const CMD_CODE: i32 = 906_004;
pub const CMD_MATH: i32 = 906_005;
pub const CMD_CLEAR: i32 = 906_006;
pub const CMD_LINK: i32 = 906_007;
pub const CMD_WIKI_LINK: i32 = 906_008;
pub const CMD_PICTURE: i32 = 906_009;
pub const CMD_PARAGRAPH: i32 = 906_010;
/// Heading 1; the ids after it are Heading 2 to Heading 6.
pub const CMD_HEADING: i32 = 906_011;
pub const CMD_HEADING_UP: i32 = 906_017;
pub const CMD_HEADING_DOWN: i32 = 906_018;
pub const CMD_BULLETS: i32 = 906_019;
pub const CMD_NUMBERS: i32 = 906_020;
pub const CMD_TASKS: i32 = 906_021;
pub const CMD_QUOTE: i32 = 906_022;
pub const CMD_RENUMBER: i32 = 906_023;
pub const CMD_CODE_BLOCK: i32 = 906_024;
pub const CMD_MATH_BLOCK: i32 = 906_025;
pub const CMD_DIAGRAM: i32 = 906_026;
pub const CMD_CALLOUT: i32 = 906_027;
pub const CMD_RULE: i32 = 906_028;
pub const CMD_FOOTNOTE: i32 = 906_029;
pub const CMD_CONTENTS: i32 = 906_030;
const LAST: i32 = CMD_CONTENTS;

pub const SUBMENU: &str = "Markdown";

/// Edit > Markdown; 0 is a separator.
pub const MENU: &[(&str, i32)] = &[
    ("Bold", CMD_BOLD),
    ("Italic", CMD_ITALIC),
    ("Strikethrough", CMD_STRIKE),
    ("Highlight", CMD_HIGHLIGHT),
    ("Inline Code", CMD_CODE),
    ("Inline Math", CMD_MATH),
    ("Clear Formatting", CMD_CLEAR),
    ("", 0),
    ("Insert Link", CMD_LINK),
    ("Insert Note Link", CMD_WIKI_LINK),
    ("Insert Picture", CMD_PICTURE),
    (crate::ink::TITLE, crate::ink::CMD_HANDWRITING),
    #[cfg(not(target_arch = "wasm32"))]
    (
        crate::note_audio::RECORD_TITLE,
        crate::note_audio::CMD_RECORD,
    ),
    #[cfg(not(target_arch = "wasm32"))]
    (crate::note_audio::PLAY_TITLE, crate::note_audio::CMD_PLAY),
    #[cfg(not(target_arch = "wasm32"))]
    (
        crate::note_audio::TRANSCRIBE_TITLE,
        crate::note_audio::CMD_TRANSCRIBE,
    ),
    ("", 0),
    ("Paragraph", CMD_PARAGRAPH),
    ("Heading 1", CMD_HEADING),
    ("Heading 2", CMD_HEADING + 1),
    ("Heading 3", CMD_HEADING + 2),
    ("Heading 4", CMD_HEADING + 3),
    ("Heading 5", CMD_HEADING + 4),
    ("Heading 6", CMD_HEADING + 5),
    ("Promote Heading", CMD_HEADING_UP),
    ("Demote Heading", CMD_HEADING_DOWN),
    ("", 0),
    ("Bulleted List", CMD_BULLETS),
    ("Numbered List", CMD_NUMBERS),
    ("Task List", CMD_TASKS),
    ("Quote", CMD_QUOTE),
    ("Renumber List", CMD_RENUMBER),
    ("", 0),
    ("Code Block", CMD_CODE_BLOCK),
    ("Math Block", CMD_MATH_BLOCK),
    ("Mermaid Diagram", CMD_DIAGRAM),
    ("Callout", CMD_CALLOUT),
    ("Horizontal Rule", CMD_RULE),
    ("Footnote", CMD_FOOTNOTE),
    ("Insert or Update Table of Contents", CMD_CONTENTS),
];

pub fn handles(id: i32) -> bool {
    (CMD_BOLD..=LAST).contains(&id)
}

pub fn palette_entries() -> Vec<(String, i32)> {
    MENU.iter()
        .filter(|(_, id)| *id != 0)
        .map(|(t, id)| (format!("{SUBMENU}: {t}"), *id))
        .collect()
}

/// The submenus Markdown and Markdown Table (Edit, and the context menu of
/// a document shown live); the command clicked. `key`: the shortcut to
/// write beside a command.
pub fn submenus(ui: &mut egui::Ui, key: &dyn Fn(i32) -> Option<String>) -> Option<i32> {
    use crate::scroll_menu::UiExt as _;
    let mut clicked = None;
    for (title, menu) in [
        (SUBMENU, MENU),
        (crate::md_table::SUBMENU, crate::md_table::MENU),
    ] {
        ui.scroll_menu_button(title, |ui| {
            for &(title, id) in menu {
                if id == 0 {
                    ui.separator();
                    continue;
                }
                let mut button = egui::Button::new(title);
                if let Some(s) = key(id) {
                    button = button.shortcut_text(s);
                }
                if ui.add(button).clicked() {
                    clicked = Some(id);
                }
            }
        });
    }
    clicked
}

/// The keys of a Markdown document while Live Markdown Editing is on. In
/// Notepad++ they go to the matching brace, split lines, comment a line and
/// find styled text, which such a document has little use for.
pub const KEYS: &[(i32, Modifiers, Key)] = &[
    (CMD_BOLD, Modifiers::CTRL, Key::B),
    (CMD_ITALIC, Modifiers::CTRL, Key::I),
    (CMD_LINK, Modifiers::CTRL, Key::K),
    (CMD_CODE, Modifiers::CTRL, Key::E),
    (CMD_HEADING, Modifiers::CTRL, Key::Num1),
    (CMD_HEADING + 1, Modifiers::CTRL, Key::Num2),
    (CMD_HEADING + 2, Modifiers::CTRL, Key::Num3),
    (CMD_HEADING + 3, Modifiers::CTRL, Key::Num4),
    (CMD_HEADING + 4, Modifiers::CTRL, Key::Num5),
    (CMD_HEADING + 5, Modifiers::CTRL, Key::Num6),
];

/// The key `id` has while Live Markdown Editing is on, as it is written in
/// the menu.
pub fn live_key(id: i32) -> Option<String> {
    KEYS.iter()
        .find(|k| k.0 == id)
        .map(|&(_, m, k)| crate::shortcuts::label(&KeyboardShortcut::new(m, k)))
}

/// Whether the active editor shows a Markdown document rendered live.
pub fn live(app: &App) -> bool {
    !app.tabs.is_empty()
        && app.tabs[app.active.min(app.tabs.len() - 1)]
            .view
            .live_md
            .is_some()
}

/// Before the shortcuts: takes [`KEYS`] in a document shown live. A key
/// the Shortcut Mapper gave another command stays that command's, and Vim
/// and Helix modes keep all of theirs.
pub fn take_keys(app: &App, ctx: &egui::Context, commands: &mut Vec<i32>) {
    if !live(app)
        || ctx.text_edit_focused()
        || crate::vim::enabled(app)
        || crate::helix::enabled(app)
        || !ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))
        })
    {
        return;
    }
    for &(id, _, key) in KEYS {
        let ours = |e: &egui::Event| {
            matches!(e, egui::Event::Key { key: k, pressed: true, modifiers: m, .. }
                if *k == key && (m.ctrl || m.command) && !m.shift && !m.alt)
        };
        // (its default is looked up only when it is pressed)
        if !ctx.input(|i| i.events.iter().any(ours)) || remapped(app, key) {
            continue;
        }
        ctx.input_mut(|i| i.events.retain(|e| !ours(e)));
        commands.push(id);
    }
}

/// Whether the Shortcut Mapper gave Ctrl+`key` to a command that does not
/// have it by default.
fn remapped(app: &App, key: Key) -> bool {
    let is_key = |s: &KeyboardShortcut| {
        let m = s.modifiers;
        s.logical_key == key && (m.ctrl || m.command) && !m.shift && !m.alt
    };
    let mut on_key = app.shortcuts.iter().filter(|(s, _)| is_key(s)).peekable();
    if on_key.peek().is_none() {
        return false;
    }
    let commands = crate::shortcuts::menu_commands();
    on_key.any(|(_, id)| {
        !commands
            .iter()
            .any(|(c, k, _)| c == id && k.as_ref().is_some_and(is_key))
    })
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    let tab = app.tab();
    if tab.view.read_only {
        app.notify(ctx, "The document is read-only");
        return;
    }
    let result = run_on(&mut tab.doc, id);
    tab.view.reveal_caret = true;
    tab.view.focus = true;
    if let Err(msg) = result {
        app.notify(ctx, msg);
    }
}

/// Runs a command on the document; what stood in the way, if something did.
pub fn run_on(doc: &mut Document, id: i32) -> Result<(), &'static str> {
    doc.begin_undo_group();
    let mut result = Ok(());
    match id {
        CMD_BOLD => doc.for_each_selection(|d| toggle_inline(d, Mark::Bold)),
        CMD_ITALIC => doc.for_each_selection(|d| toggle_inline(d, Mark::Italic)),
        CMD_STRIKE => doc.for_each_selection(|d| toggle_inline(d, Mark::Strike)),
        CMD_HIGHLIGHT => doc.for_each_selection(|d| toggle_inline(d, Mark::Highlight)),
        CMD_CODE => doc.for_each_selection(|d| toggle_inline(d, Mark::Code)),
        CMD_MATH => doc.for_each_selection(|d| toggle_inline(d, Mark::Math)),
        CMD_CLEAR => doc.for_each_selection(clear),
        CMD_LINK => link(doc, "[", "](", ")"),
        CMD_PICTURE => link(doc, "![", "](", ")"),
        CMD_WIKI_LINK => wiki_link(doc),
        CMD_PARAGRAPH => set_heading(doc, 0),
        CMD_HEADING_UP | CMD_HEADING_DOWN => shift_heading(doc, id == CMD_HEADING_UP),
        CMD_BULLETS => set_list(doc, Some(Item::Bullet)),
        CMD_NUMBERS => set_list(doc, Some(Item::Number)),
        CMD_TASKS => set_list(doc, Some(Item::Task)),
        CMD_QUOTE => quote(doc),
        CMD_RENUMBER => {
            if !renumber(doc, doc.line_of(doc.sel.caret)) {
                result = Err("The caret is not in a numbered list");
            }
        }
        CMD_CODE_BLOCK => fence(doc, "```", "```", ""),
        CMD_MATH_BLOCK => fence(doc, "$$", "$$", ""),
        CMD_DIAGRAM => fence(
            doc,
            "```mermaid",
            "```",
            "flowchart LR\n    A[Start] --> B[End]",
        ),
        CMD_CALLOUT => callout(doc),
        CMD_RULE => {
            place_block(doc, "---");
        }
        CMD_FOOTNOTE => footnote(doc),
        CMD_CONTENTS => {
            if !contents(doc) {
                result = Err("The document has no headings");
            }
        }
        id if (CMD_HEADING..CMD_HEADING + 6).contains(&id) => {
            set_heading(doc, (id - CMD_HEADING + 1) as usize)
        }
        _ => {}
    }
    doc.end_undo_group();
    result
}

// ---- formatting in a line -------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Strike,
    Highlight,
    Code,
    Math,
}

impl Mark {
    fn text(self) -> &'static str {
        match self {
            Mark::Bold => "**",
            Mark::Italic => "*",
            Mark::Strike => "~~",
            Mark::Highlight => "==",
            Mark::Code => "`",
            Mark::Math => "$",
        }
    }
}

/// A formatted stretch of a line, in chars: with its markers, and what is
/// between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub mark: Mark,
    pub outer: (usize, usize),
    pub inner: (usize, usize),
}

/// The formatted stretches of `line`.
pub fn spans(line: &str) -> Vec<Span> {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    let mut out = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let start = Lead::of(line).content;
    let content: String = chars[start..].iter().collect();
    // byte offset -> char offset of the line
    let at = |b: usize| start + content[..b].chars().count();
    let mut plain = vec![true; chars.len()];
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH;
    for (event, range) in Parser::new_ext(&content, options).into_offset_iter() {
        let (a, b) = (at(range.start), at(range.end));
        let (mark, n) = match event {
            Event::Start(Tag::Strong) => (Mark::Bold, 2),
            Event::Start(Tag::Emphasis) => (Mark::Italic, 1),
            Event::Start(Tag::Strikethrough) => (
                Mark::Strike,
                if chars.get(a + 1) == Some(&'~') { 2 } else { 1 },
            ),
            Event::Code(_) => {
                plain[a..b].fill(false);
                let n = chars[a..b].iter().take_while(|c| **c == '`').count();
                (Mark::Code, n)
            }
            Event::InlineMath(_) => {
                plain[a..b].fill(false);
                (Mark::Math, 1)
            }
            _ => continue,
        };
        if b >= a + 2 * n {
            out.push(Span {
                mark,
                outer: (a, b),
                inner: (a + n, b - n),
            });
        }
    }
    for (a, b) in highlights(&chars, |i| plain[i] && i >= start) {
        out.push(Span {
            mark: Mark::Highlight,
            outer: (a, b),
            inner: (a + 2, b - 2),
        });
    }
    out
}

/// The `==highlighted==` stretches of `chars`, their markers included,
/// where `plain` says a char is text and not code.
pub fn highlights(chars: &[char], plain: impl Fn(usize) -> bool) -> Vec<(usize, usize)> {
    let marker = |i: usize| {
        chars.get(i) == Some(&'=')
            && chars.get(i + 1) == Some(&'=')
            && plain(i)
            && chars.get(i + 2) != Some(&'=')
            && (i == 0 || chars[i - 1] != '=')
    };
    let mut out = Vec::new();
    let mut open: Option<usize> = None;
    let mut i = 0;
    while i + 1 < chars.len() {
        if !marker(i) {
            i += 1;
            continue;
        }
        match open {
            Some(a) if !chars[i - 1].is_whitespace() => {
                out.push((a, i + 2));
                open = None;
            }
            _ => {
                let opens = chars.get(i + 2).is_some_and(|c| !c.is_whitespace());
                open = opens.then_some(i);
            }
        }
        i += 2;
    }
    out
}

/// Bold, italic and the like for the selection, or for the word at the
/// caret. Several lines are formatted one by one.
fn toggle_inline(doc: &mut Document, mark: Mark) {
    let (from, to) = (doc.sel.start(), doc.sel.end());
    let (first, last) = (doc.line_of(from), doc.line_of(to));
    if first == last {
        toggle_in_line(doc, mark, first, from, to, None);
        return;
    }
    // on when a line of them is not formatted yet
    let parts: Vec<(usize, usize, usize)> = (first..=last)
        .filter_map(|l| {
            let start = doc.line_start(l);
            let text = doc.line_text(l);
            let content = start + Lead::of(&text).content;
            let a = from.max(content);
            let b = to.min(start + text.trim_end().chars().count());
            (a < b).then_some((l, a, b))
        })
        .collect();
    let on = parts
        .iter()
        .any(|&(l, a, b)| span_around(doc, mark, l, a, b).is_none());
    let (len, end) = (doc.len_chars(), to);
    for &(l, a, b) in parts.iter().rev() {
        toggle_in_line(doc, mark, l, a, b, Some(on));
    }
    let end = (end + doc.len_chars()).saturating_sub(len);
    doc.select(from, end.max(from));
}

/// The stretch of `mark` that `a..b` of the document lies in, or is.
fn span_around(doc: &Document, mark: Mark, line: usize, a: usize, b: usize) -> Option<Span> {
    let start = doc.line_start(line);
    let (a, b) = (a - start, b - start);
    spans(&doc.line_text(line))
        .into_iter()
        .filter(|s| s.mark == mark)
        .find(|s| s.outer.0 <= a && b <= s.outer.1)
}

fn toggle_in_line(
    doc: &mut Document,
    mark: Mark,
    line: usize,
    a: usize,
    b: usize,
    want: Option<bool>,
) {
    let start = doc.line_start(line);
    let around = span_around(doc, mark, line, a, b);
    if let Some(s) = around {
        if want == Some(true) {
            return;
        }
        let (open, close) = (s.inner.0 - s.outer.0, s.outer.1 - s.inner.1);
        doc.replace_range(start + s.inner.1, start + s.outer.1, "");
        doc.replace_range(start + s.outer.0, start + s.inner.0, "");
        let back = |p: usize| {
            let p = p - start;
            let p = p.clamp(s.inner.0, s.inner.1);
            start + p - open
        };
        let _ = close;
        doc.select(back(a), back(b));
        return;
    }
    if want == Some(false) {
        return;
    }
    let m = mark.text();
    let n = m.chars().count();
    if a == b {
        // `**|**`, just opened: closed again
        let before = doc.slice(a.saturating_sub(n).max(start), a);
        let after = doc.slice(a, (a + n).min(doc.line_end(line)));
        let ch = m.chars().next();
        let more = doc.slice(a + n, (a + n + 1).min(doc.line_end(line)));
        if before == m && after == m && more.chars().next() != ch {
            doc.replace_range(a - n, a + n, "");
            doc.set_caret(a - n, false);
            return;
        }
        let (wa, wb) = doc.word_at(a);
        let word = doc.slice(wa, wb);
        let in_word = wa <= a && a <= wb && word.chars().any(char::is_alphanumeric);
        if in_word && wa >= start {
            doc.replace_range(wb, wb, m);
            doc.replace_range(wa, wa, m);
            doc.set_caret(a + n, false);
        } else {
            doc.replace_range(a, a, &format!("{m}{m}"));
            doc.set_caret(a + n, false);
        }
        return;
    }
    // markers next to a space format nothing: they go inside of it
    let text: Vec<char> = doc.slice(a, b).chars().collect();
    let lead = text.iter().take_while(|c| c.is_whitespace()).count();
    let trail = text.iter().rev().take_while(|c| c.is_whitespace()).count();
    if lead == text.len() {
        return;
    }
    let (a, b) = (a + lead, b - trail);
    doc.replace_range(b, b, m);
    doc.replace_range(a, a, m);
    doc.select(a + n, b + n);
}

/// Takes the bold, italic, code... of the selection (or the word at the
/// caret) away.
fn clear(doc: &mut Document) {
    let (from, to) = (doc.sel.start(), doc.sel.end());
    let (first, last) = (doc.line_of(from), doc.line_of(to));
    let mut shorter_before = 0;
    let mut shorter = 0;
    for l in (first..=last).rev() {
        let start = doc.line_start(l);
        let (a, b) = (from.max(start) - start, to.min(doc.line_end(l)) - start);
        let mut cuts: Vec<(usize, usize)> = spans(&doc.line_text(l))
            .into_iter()
            .filter(|s| s.outer.0 <= b && a <= s.outer.1)
            .flat_map(|s| [(s.outer.0, s.inner.0), (s.inner.1, s.outer.1)])
            .collect();
        cuts.sort_unstable();
        for (x, y) in cuts.into_iter().rev() {
            doc.replace_range(start + x, start + y, "");
            shorter += y - x;
            if start + y <= from {
                shorter_before += y - x;
            } else if start + x < from {
                shorter_before += from - start - x;
            }
        }
    }
    let a = from - shorter_before;
    let b = to.saturating_sub(shorter).max(a);
    doc.select(a, b.min(doc.len_chars()));
}

/// Whether `text` is an address to link to.
pub fn is_address(text: &str) -> bool {
    let t = text.trim();
    let scheme = ["http://", "https://", "mailto:", "file://", "ftp://"];
    !t.is_empty()
        && !t.contains(char::is_whitespace)
        && scheme.iter().any(|s| {
            t.len() > s.len() && t.get(..s.len()).is_some_and(|x| x.eq_ignore_ascii_case(s))
        })
}

/// `[text](address)` around the selection, the caret where the address (or
/// the text) goes. On a link already: its address is selected.
fn link(doc: &mut Document, open: &str, middle: &str, close: &str) {
    let (a, b) = (doc.sel.start(), doc.sel.end());
    let line = doc.line_of(a);
    let start = doc.line_start(line);
    if let Some((x, y)) = address_at(&doc.line_text(line), a - start, b.max(a) - start) {
        doc.select(start + x, start + y);
        return;
    }
    let mut a = a;
    let mut b = b;
    if a == b && open == "[" {
        let (wa, wb) = doc.word_at(a);
        if doc.slice(wa, wb).chars().any(char::is_alphanumeric) {
            (a, b) = (wa, wb);
        }
    }
    let text = doc.slice(a, b);
    let n = open.chars().count();
    if is_address(&text) {
        doc.replace_range(a, b, &format!("{open}{middle}{}{close}", text.trim()));
        doc.set_caret(a + n, false);
        return;
    }
    let text = text.replace(['\r', '\n'], " ");
    let len = text.chars().count();
    doc.replace_range(a, b, &format!("{open}{text}{middle}{close}"));
    let caret = if len == 0 {
        a + n
    } else {
        a + n + len + middle.chars().count()
    };
    doc.set_caret(caret, false);
}

/// Where the address of the link around `a..b` of `line` is, in chars.
fn address_at(line: &str, a: usize, b: usize) -> Option<(usize, usize)> {
    use pulldown_cmark::{Event, Parser, Tag};
    let at = |byte: usize| line[..byte].chars().count();
    for (event, r) in Parser::new(line).into_offset_iter() {
        if !matches!(event, Event::Start(Tag::Link { .. } | Tag::Image { .. })) {
            continue;
        }
        let (x, y) = (at(r.start), at(r.end));
        if x <= a && b <= y && (x < a || b < y || a < b) {
            let text = &line[r.clone()];
            let open = text.rfind("](")?;
            let from = at(r.start + open + 2);
            return (from < y).then_some((from, y - 1));
        }
    }
    None
}

fn wiki_link(doc: &mut Document) {
    let (a, b) = (doc.sel.start(), doc.sel.end());
    let text = doc.slice(a, b).replace(['\r', '\n'], " ");
    let len = text.chars().count();
    doc.replace_range(a, b, &format!("[[{text}]]"));
    doc.set_caret(if len == 0 { a + 2 } else { a + len + 4 }, false);
}

// ---- the start of a line --------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Bullet,
    Number,
    Task,
}

/// What a line starts with: quote markers, the indent, a list marker, a
/// task box, a heading's `#`s. All in chars.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lead {
    /// `> > `, as it is written.
    pub quote: String,
    pub indent: String,
    /// `-`, `*`, `+`, `1.` or `1)`; empty for a task without one.
    pub marker: String,
    pub task: Option<bool>,
    pub heading: usize,
    /// Where the list item's own text starts (after the marker and its
    /// space, before a task box).
    pub item: usize,
    /// Where the text starts, after all of it.
    pub content: usize,
}

impl Lead {
    pub fn of(line: &str) -> Lead {
        let c: Vec<char> = line.chars().collect();
        let mut l = Lead::default();
        let mut i = 0;
        let blanks = |i: usize| {
            c[i.min(c.len())..]
                .iter()
                .take_while(|c| matches!(c, ' ' | '\t'))
                .count()
        };
        loop {
            let n = blanks(i);
            if n > 3 || c.get(i + n) != Some(&'>') {
                break;
            }
            let mut end = i + n + 1;
            if c.get(end) == Some(&' ') {
                end += 1;
            }
            l.quote.extend(&c[i..end]);
            i = end;
        }
        let n = blanks(i);
        l.indent = c[i..i + n].iter().collect();
        i += n;
        let digits = c[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        let marker = if matches!(c.get(i), Some('-' | '*' | '+')) {
            1
        } else if (1..=9).contains(&digits) && matches!(c.get(i + digits), Some('.' | ')')) {
            digits + 1
        } else {
            0
        };
        // a rule (`- - -`, `***`) is no list
        let rule = {
            let t: Vec<char> = c[i..].iter().copied().filter(|c| *c != ' ').collect();
            t.len() >= 3 && matches!(t[0], '-' | '*' | '_') && t.iter().all(|x| *x == t[0])
        };
        if marker > 0 && !rule && matches!(c.get(i + marker), None | Some(' ' | '\t')) {
            l.marker = c[i..i + marker].iter().collect();
            i += marker;
            i += blanks(i).min(4);
            l.item = i;
            if c.get(i) == Some(&'[')
                && matches!(c.get(i + 1), Some(' ' | 'x' | 'X'))
                && c.get(i + 2) == Some(&']')
                && matches!(c.get(i + 3), None | Some(' '))
            {
                l.task = Some(c[i + 1] != ' ');
                i += 3;
                i += blanks(i).min(1);
            }
        } else {
            l.item = i;
            let rest: String = c[i..].iter().take(4).collect();
            if nex_convert::tasks::starts_with_box(&rest) {
                l.task = Some(c[i + 1] != ' ');
                i += 3;
                i += blanks(i).min(1);
            }
        }
        let hashes = c[i..].iter().take_while(|c| **c == '#').count();
        if (1..=6).contains(&hashes) && matches!(c.get(i + hashes), None | Some(' ')) {
            l.heading = hashes;
            i += hashes;
            i += blanks(i);
        }
        l.content = i.min(c.len());
        l
    }

    fn number(&self) -> Option<u64> {
        let digits = self.marker.trim_end_matches(['.', ')']);
        (digits.len() < self.marker.len())
            .then(|| digits.parse().ok())
            .flatten()
    }

    /// A list item, or a task without a list marker.
    pub fn is_item(&self) -> bool {
        !self.marker.is_empty() || self.task.is_some()
    }

    fn kind(&self) -> Option<Item> {
        if !self.is_item() {
            None
        } else if self.task.is_some() {
            Some(Item::Task)
        } else if self.number().is_some() {
            Some(Item::Number)
        } else {
            Some(Item::Bullet)
        }
    }

    /// The command that made the line an item.
    pub fn list_command(&self) -> Option<i32> {
        Some(match self.kind()? {
            Item::Task => CMD_TASKS,
            Item::Number => CMD_NUMBERS,
            Item::Bullet => CMD_BULLETS,
        })
    }

    /// The chars before the list marker.
    fn before_marker(&self) -> usize {
        self.quote.chars().count() + self.indent.chars().count()
    }

    fn indent_cols(&self) -> usize {
        self.indent
            .chars()
            .fold(0, |n, c| if c == '\t' { n / 4 * 4 + 4 } else { n + 1 })
    }

    /// The columns what is under the item is indented by.
    fn inner_cols(&self) -> usize {
        self.indent_cols() + self.marker.chars().count().max(1) + 1
    }
}

/// The lines of the selection; one that ends at the start of a line leaves
/// that line out.
fn selected_lines(doc: &Document) -> std::ops::RangeInclusive<usize> {
    let first = doc.line_of(doc.sel.start());
    let mut last = doc.line_of(doc.sel.end());
    if last > first && doc.sel.end() == doc.line_start(last) {
        last -= 1;
    }
    first..=last
}

/// Rewrites the first `cut` chars of lines, keeping the caret and the
/// selection on the text they are on.
fn change_leads(doc: &mut Document, changes: Vec<(usize, usize, usize, String)>) {
    let (mut anchor, mut caret) = (doc.sel.anchor, doc.sel.caret);
    for (line, from, to, new) in changes.into_iter().rev() {
        let start = doc.line_start(line);
        let (a, b) = (start + from, start + to);
        if doc.slice(a, b) == new {
            continue;
        }
        let n = new.chars().count();
        for p in [&mut anchor, &mut caret] {
            if *p >= b {
                *p = *p - (b - a) + n;
            } else if *p > a {
                *p = a + n;
            }
        }
        doc.replace_range(a, b, &new);
    }
    let len = doc.len_chars();
    doc.select(anchor.min(len), caret.min(len));
}

fn set_heading(doc: &mut Document, level: usize) {
    let lines: Vec<(usize, Lead, bool)> = leads(doc);
    let only = lines.len() == 1;
    let same = lines
        .iter()
        .filter(|(_, _, blank)| only || !blank)
        .all(|(_, l, _)| l.heading == level);
    let level = if same && level > 0 { 0 } else { level };
    let changes = lines
        .into_iter()
        .filter(|(_, _, blank)| only || !blank)
        .map(|(n, l, _)| {
            let text = doc.line_text(n);
            // the `#`s and the space after them
            let from = heading_start(&text, &l);
            let new = if level > 0 {
                format!("{} ", "#".repeat(level))
            } else {
                String::new()
            };
            (n, from, l.content, new)
        })
        .collect();
    change_leads(doc, changes);
}

/// Where the `#`s of a heading are, or go.
fn heading_start(text: &str, l: &Lead) -> usize {
    if l.heading == 0 {
        return l.content;
    }
    let c: Vec<char> = text.chars().collect();
    let hash = c[..l.content].iter().rposition(|c| *c == '#').unwrap_or(0);
    hash + 1 - l.heading
}

fn shift_heading(doc: &mut Document, up: bool) {
    let changes = leads(doc)
        .into_iter()
        .filter(|(_, _, blank)| !blank)
        .filter_map(|(n, l, _)| {
            let level = if up {
                // from a paragraph there is nothing to promote
                l.heading.checked_sub(1).filter(|l| *l > 0)?
            } else {
                (l.heading + 1).min(6)
            };
            let from = heading_start(&doc.line_text(n), &l);
            Some((n, from, l.content, format!("{} ", "#".repeat(level))))
        })
        .collect();
    change_leads(doc, changes);
}

/// The selected lines, what each starts with and whether it is blank.
fn leads(doc: &Document) -> Vec<(usize, Lead, bool)> {
    selected_lines(doc)
        .map(|n| {
            let text = doc.line_text(n);
            let blank = text.trim().is_empty();
            (n, Lead::of(&text), blank)
        })
        .collect()
}

/// Makes list items of the selected lines, or plain text of them again
/// when they all are.
fn set_list(doc: &mut Document, kind: Option<Item>) {
    let lines = leads(doc);
    let only = lines.len() == 1;
    let same = lines
        .iter()
        .filter(|(_, _, blank)| !blank || only)
        .all(|(_, l, _)| l.kind() == kind);
    let kind = if same { None } else { kind };
    // goes on counting from the item above
    let first = *selected_lines(doc).start();
    let mut counts: Vec<(usize, u64)> = Vec::new();
    if kind == Some(Item::Number) && first > 0 {
        let above = Lead::of(&doc.line_text(first - 1));
        if let Some(n) = above.number() {
            counts.push((above.indent_cols(), n));
        }
    }
    let mut changes = Vec::new();
    for (n, l, blank) in lines {
        if blank && !only {
            continue;
        }
        let marker = match kind {
            None => String::new(),
            Some(Item::Bullet) => "- ".into(),
            Some(Item::Task) => format!("- [{}] ", if l.task == Some(true) { 'x' } else { ' ' }),
            Some(Item::Number) => {
                let cols = l.indent_cols();
                counts.retain(|(c, _)| *c <= cols);
                match counts.last_mut() {
                    Some((c, k)) if *c == cols => {
                        *k += 1;
                        format!("{k}. ")
                    }
                    _ => {
                        counts.push((cols, 1));
                        "1. ".into()
                    }
                }
            }
        };
        let end = if !l.is_item() {
            l.before_marker()
        } else if l.heading > 0 {
            heading_start(&doc.line_text(n), &l)
        } else {
            l.content
        };
        changes.push((n, l.before_marker(), end, marker));
    }
    change_leads(doc, changes);
}

fn quote(doc: &mut Document) {
    let lines = leads(doc);
    let off = lines.iter().all(|(_, l, _)| !l.quote.is_empty());
    let changes = lines
        .into_iter()
        .map(|(n, l, _)| {
            if off {
                // the outermost marker
                let marks = l.quote.chars().take_while(|c| *c != '>').count() + 1;
                let space = l.quote.chars().nth(marks) == Some(' ');
                (n, 0, marks + space as usize, String::new())
            } else {
                (n, 0, 0, "> ".to_string())
            }
        })
        .collect();
    change_leads(doc, changes);
}

// ---- numbered lists -------------------------------------------------------

/// Counts the numbered list around `line` anew, at the depth of its item:
/// from the number of the first one on. False when there is none.
pub fn renumber(doc: &mut Document, line: usize) -> bool {
    /// Lists longer than this are left as they are.
    const MOST: usize = 5_000;
    let own = Lead::of(&doc.line_text(line));
    if own.number().is_none() {
        return false;
    }
    let cols = own.indent_cols();
    // an item of the same list, something inside of one, or its end
    let same = |l: &Lead| l.quote == own.quote && l.indent_cols() == cols && l.number().is_some();
    let inside = |text: &str, l: &Lead| {
        text.trim().is_empty() || (l.quote == own.quote && l.indent_cols() > cols)
    };
    let mut first = line;
    let mut at = line;
    while at > 0 && line - at < MOST {
        at -= 1;
        let text = doc.line_text(at);
        let l = Lead::of(&text);
        if same(&l) {
            first = at;
        } else if !inside(&text, &l) {
            break;
        }
    }
    let mut number = Lead::of(&doc.line_text(first)).number().unwrap_or(1);
    let mut changes = Vec::new();
    let mut blanks = 0;
    for n in first..doc.len_lines().min(first + MOST) {
        let text = doc.line_text(n);
        let l = Lead::of(&text);
        if text.trim().is_empty() {
            blanks += 1;
            if blanks > 1 {
                break;
            }
            continue;
        }
        blanks = 0;
        if same(&l) {
            let from = l.before_marker();
            let digits = l.marker.chars().count() - 1;
            changes.push((n, from, from + digits, number.to_string()));
            number += 1;
        } else if !inside(&text, &l) {
            break;
        }
    }
    change_leads(doc, changes);
    true
}

// ---- typing ---------------------------------------------------------------

/// Whether `line` is in fenced code: the fences above it, counted.
fn in_code(doc: &Document, line: usize) -> bool {
    const FAR: usize = 3_000;
    let from = line.saturating_sub(FAR);
    let mut open: Option<(char, usize)> = None;
    for l in from..line {
        let text = doc.line_text(l);
        let t = text.trim_start_matches(['>', ' ']);
        let c = t.chars().next().unwrap_or(' ');
        if c != '`' && c != '~' {
            continue;
        }
        let n = t.chars().take_while(|x| *x == c).count();
        if n < 3 {
            continue;
        }
        match open {
            None if !(c == '`' && t[n..].contains('`')) => open = Some((c, n)),
            Some((o, m)) if o == c && n >= m && t[n..].trim().is_empty() => open = None,
            _ => {}
        }
    }
    open.is_some()
}

/// The Enter key in a list or a quote: the next item, with its marker. On
/// an empty item the list ends, one level at a time. False when the caret
/// is somewhere else, for the usual new line.
pub fn enter(doc: &mut Document) -> bool {
    if doc.has_multiple() || !doc.sel.is_empty() {
        return false;
    }
    let caret = doc.sel.caret;
    let line = doc.line_of(caret);
    let text = doc.line_text(line);
    let l = Lead::of(&text);
    let col = caret - doc.line_start(line);
    if (!l.is_item() && l.quote.is_empty()) || col < l.item.max(1) || in_code(doc, line) {
        return false;
    }
    let start = doc.line_start(line);
    let len = text.chars().count();
    doc.begin_undo_group();
    let nothing = text.chars().skip(l.content).all(char::is_whitespace) && l.heading == 0;
    if nothing {
        if l.is_item() && !l.indent.is_empty() && move_item(doc, true) {
            // out of the inner list first
        } else {
            // the marker goes; of a quote, its last one
            let keep = if !l.is_item() {
                let q: Vec<char> = l.quote.trim_end().chars().collect();
                q.iter().rposition(|c| *c == '>').unwrap_or(0)
            } else {
                l.quote.chars().count()
            };
            doc.replace_range(start + keep, start + len, "");
            doc.set_caret(start + keep, false);
        }
        doc.end_undo_group();
        return true;
    }
    let marker = if !l.is_item() {
        String::new()
    } else if l.marker.is_empty() {
        "[ ] ".to_string()
    } else {
        let sign = l.marker.chars().last().unwrap_or('.');
        let next = match l.number() {
            Some(n) => format!("{}{sign}", n + 1),
            None => l.marker.clone(),
        };
        let gap: String = text
            .chars()
            .skip(l.before_marker() + l.marker.chars().count())
            .take_while(|c| matches!(c, ' ' | '\t'))
            .collect();
        let gap = if gap.is_empty() { " ".into() } else { gap };
        let task = if l.task.is_some() { "[ ] " } else { "" };
        format!("{next}{gap}{task}")
    };
    // the spaces at the split go
    let after = text.chars().skip(col).take_while(|c| *c == ' ').count();
    let eol = doc.eol.as_str();
    let new = format!("{eol}{}{}{marker}", l.quote, l.indent);
    doc.replace_range(caret, caret + after, &new);
    let at = doc.line_start(line + 1) + l.before_marker() + marker.chars().count();
    doc.set_caret(at, false);
    if l.number().is_some() {
        renumber(doc, line + 1);
    }
    doc.end_undo_group();
    true
}

/// Shift+Enter in a list item: a new line of the same item, without a
/// marker.
pub fn soft_enter(doc: &mut Document) -> bool {
    if doc.has_multiple() || !doc.sel.is_empty() {
        return false;
    }
    let caret = doc.sel.caret;
    let line = doc.line_of(caret);
    let l = Lead::of(&doc.line_text(line));
    if !l.is_item() || caret - doc.line_start(line) < l.item || in_code(doc, line) {
        return false;
    }
    let eol = doc.eol.as_str();
    let pad = " ".repeat(l.marker.chars().count().max(1) + 1);
    doc.begin_undo_group();
    let text = format!("{eol}{}{}{pad}", l.quote, l.indent);
    doc.insert(&text);
    doc.end_undo_group();
    true
}

/// Tab and Shift+Tab in a list item: it and what is under it go a level in
/// or out. False when the caret is not in an item.
pub fn tab_key(doc: &mut Document, back: bool) -> bool {
    if doc.has_multiple() || !doc.sel.is_empty() {
        return false;
    }
    let line = doc.line_of(doc.sel.caret);
    if !Lead::of(&doc.line_text(line)).is_item() || in_code(doc, line) {
        return false;
    }
    doc.begin_undo_group();
    let moved = move_item(doc, back);
    doc.end_undo_group();
    // an item that can go no further stays where it is: a tab inside of
    // its text would be no help
    moved || !back
}

/// Moves the item at the caret a level out or in, with what is under it.
fn move_item(doc: &mut Document, out: bool) -> bool {
    let line = doc.line_of(doc.sel.caret);
    let own = Lead::of(&doc.line_text(line));
    let cols = own.indent_cols();
    // the item above that this one is under, or would be
    let mut target = None;
    for n in (0..line).rev().take(2_000) {
        let text = doc.line_text(n);
        if text.trim().is_empty() {
            continue;
        }
        let l = Lead::of(&text);
        if l.quote != own.quote || (!l.is_item() && l.indent_cols() == 0) {
            break;
        }
        if !l.is_item() {
            continue;
        }
        let c = l.indent_cols();
        if out && c < cols {
            target = Some((c, l.number()));
            break;
        }
        if !out && c <= cols {
            // under the item above, unless it is there already
            target = (l.inner_cols() > cols).then_some((l.inner_cols(), None));
            break;
        }
    }
    let (to, _) = match target {
        Some(t) => t,
        None if out && cols > 0 => (0, None),
        None => return false,
    };
    let quote = own.quote.chars().count();
    let mut changes = Vec::new();
    for n in line..doc.len_lines() {
        let text = doc.line_text(n);
        let l = Lead::of(&text);
        if n > line
            && (l.quote != own.quote || (!text.trim().is_empty() && l.indent_cols() <= cols))
        {
            break;
        }
        if text.trim().is_empty() && n > line {
            continue;
        }
        let new = (l.indent_cols() + to).saturating_sub(cols);
        changes.push((n, quote, quote + l.indent.chars().count(), " ".repeat(new)));
    }
    let after = changes.last().map_or(line, |c| c.0) + 1;
    change_leads(doc, changes);
    if own.number().is_some() {
        // in a list of its own it starts at 1
        let first = !(0..line)
            .rev()
            .take(2_000)
            .map(|n| doc.line_text(n))
            .take_while(|t| !t.trim().is_empty())
            .map(|t| Lead::of(&t))
            .take_while(|l| l.indent_cols() >= to)
            .any(|l| l.indent_cols() == to && l.number().is_some());
        if first {
            let l = Lead::of(&doc.line_text(line));
            let a = l.before_marker();
            let digits = l.marker.chars().count() - 1;
            change_leads(doc, vec![(line, a, a + digits, "1".into())]);
        }
        renumber(doc, line);
        // the items it left behind
        if after < doc.len_lines() {
            renumber_left(doc, line, after, cols);
        }
    }
    true
}

/// After an item moved away: the list it was in counts on.
fn renumber_left(doc: &mut Document, line: usize, after: usize, cols: usize) {
    let near = [line.checked_sub(1), Some(after)];
    for n in near.into_iter().flatten() {
        let l = Lead::of(&doc.line_text(n));
        if l.indent_cols() == cols && l.number().is_some() {
            renumber(doc, n);
            return;
        }
    }
}

/// Backspace right after the marker of an item takes the marker away, not
/// its space alone.
pub fn backspace(doc: &mut Document) -> bool {
    if doc.has_multiple() || !doc.sel.is_empty() {
        return false;
    }
    let caret = doc.sel.caret;
    let line = doc.line_of(caret);
    let l = Lead::of(&doc.line_text(line));
    let start = doc.line_start(line);
    if !l.is_item() || l.heading > 0 || caret - start != l.content || in_code(doc, line) {
        return false;
    }
    let from = if l.task.is_some() {
        l.item
    } else {
        l.before_marker()
    };
    doc.begin_undo_group();
    doc.replace_range(start + from, caret, "");
    doc.set_caret(start + from, false);
    doc.end_undo_group();
    true
}

/// A marker typed over selected text goes around it.
pub fn surround(doc: &mut Document, typed: &str) -> bool {
    let mut chars = typed.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return false;
    };
    let close = match c {
        '*' | '_' | '`' | '~' | '=' | '$' => c,
        '[' => ']',
        _ => return false,
    };
    if doc
        .selections()
        .iter()
        .any(|s| s.is_empty() || doc.line_of(s.start()) != doc.line_of(s.end()))
        || in_code(doc, doc.line_of(doc.sel.caret))
    {
        return false;
    }
    doc.begin_undo_group();
    doc.for_each_selection(|d| {
        let (a, b) = (d.sel.start(), d.sel.end());
        d.replace_range(b, b, &close.to_string());
        d.replace_range(a, a, &c.to_string());
        d.select(a + 1, b + 1);
    });
    doc.end_undo_group();
    true
}

/// An address pasted over selected text: the text becomes its link.
pub fn paste(doc: &mut Document, text: &str) -> bool {
    if doc.has_multiple() || doc.sel.is_empty() || !is_address(text) {
        return false;
    }
    let (a, b) = (doc.sel.start(), doc.sel.end());
    let line = doc.line_of(a);
    let label = doc.slice(a, b);
    if line != doc.line_of(b) || is_address(&label) || label.trim().is_empty() || in_code(doc, line)
    {
        return false;
    }
    // over a part of a link (its address): what was pasted, as it is
    let start = doc.line_start(line);
    if address_at(&doc.line_text(line), a - start, b - start).is_some() {
        return false;
    }
    let new = format!("[{label}]({})", text.trim());
    doc.begin_undo_group();
    doc.replace_range(a, b, &new);
    doc.set_caret(a + new.chars().count(), false);
    doc.end_undo_group();
    true
}

// ---- blocks ---------------------------------------------------------------

/// Puts `text` (lines ended by `\n`) on lines of its own at the caret,
/// with blank lines around it. The line it starts on.
fn place_block(doc: &mut Document, text: &str) -> usize {
    let eol = doc.eol.as_str().to_string();
    let line = doc.line_of(doc.sel.end());
    let blank = |doc: &Document, l: usize| doc.line_text(l).trim().is_empty();
    let on_blank = blank(doc, line);
    let mut new = String::new();
    let mut first = line;
    if !on_blank {
        new.push('\n');
        first += 1;
    }
    if !on_blank || (line > 0 && !blank(doc, line - 1)) {
        new.push('\n');
        first += 1;
    }
    new.push_str(text);
    if line + 1 >= doc.len_lines() || !blank(doc, line + 1) {
        new.push('\n');
    }
    let (a, b) = if on_blank {
        (doc.line_start(line), doc.line_end(line))
    } else {
        (doc.line_end(line), doc.line_end(line))
    };
    doc.replace_range(a, b, &new.replace('\n', &eol));
    let last = first + text.matches('\n').count();
    let caret = if last + 1 < doc.len_lines() {
        doc.line_start(last + 1)
    } else {
        doc.line_end(last)
    };
    doc.set_caret(caret, false);
    first
}

/// The selected lines between `open` and `close`, or `sample` between them.
fn fence(doc: &mut Document, open: &str, close: &str, sample: &str) {
    let eol = doc.eol.as_str().to_string();
    if doc.sel.is_empty() {
        let first = place_block(doc, &format!("{open}\n{sample}\n{close}"));
        let start = doc.line_start(first + 1);
        doc.select(start, start + sample.chars().count());
        return;
    }
    let lines = selected_lines(doc);
    let (a, b) = (doc.line_start(*lines.start()), doc.line_end(*lines.end()));
    let above = doc.line_text(*lines.start());
    let below = doc.line_text(*lines.end());
    if above.trim().starts_with(open) && below.trim() == close && lines.start() < lines.end() {
        // fenced already: the fences go
        let from = doc.line_start(lines.start() + 1);
        let to = doc.line_start(*lines.end());
        let inner = doc.slice(from, to);
        let inner = inner.trim_end_matches(['\r', '\n']);
        doc.replace_range(a, b, inner);
        doc.select(a, a + inner.chars().count());
        return;
    }
    // longer than any fence in the text
    let text = doc.slice(a, b);
    let (mut open, mut close) = (open.to_string(), close.to_string());
    while close.starts_with('`') && text.contains(close.as_str()) {
        open.insert(0, '`');
        close.push('`');
    }
    doc.replace_range(a, b, &format!("{open}{eol}{text}{eol}{close}"));
    // after the opening fence: a language can be typed
    doc.set_caret(a + open.chars().count(), false);
}

fn callout(doc: &mut Document) {
    if doc.sel.is_empty() {
        let first = place_block(doc, "> [!note] Title\n> ");
        let at = doc.line_start(first) + 10;
        doc.select(at, at + 5);
        return;
    }
    let lines = selected_lines(doc);
    let first = *lines.start();
    let eol = doc.eol.as_str().to_string();
    for l in lines.rev() {
        let s = doc.line_start(l);
        doc.replace_range(s, s, "> ");
    }
    let s = doc.line_start(first);
    doc.replace_range(s, s, &format!("> [!note] Title{eol}"));
    doc.select(s + 10, s + 15);
}

/// `[^1]` at the caret and its text at the end of the document, where the
/// caret goes.
fn footnote(doc: &mut Document) {
    let text = doc.text();
    let mut n = 1;
    while text.contains(&format!("[^{n}]")) {
        n += 1;
    }
    let eol = doc.eol.as_str().to_string();
    let caret = doc.sel.end();
    doc.replace_range(caret, caret, &format!("[^{n}]"));
    let len = doc.len_chars();
    let last = doc.len_lines() - 1;
    let mut lead = String::new();
    if !doc.line_text(last).trim().is_empty() {
        lead.push_str(&eol);
    }
    // the notes stand together, a blank line before the first
    let above = (0..=last)
        .rev()
        .map(|l| doc.line_text(l))
        .find(|t| !t.trim().is_empty())
        .unwrap_or_default();
    if !(above.starts_with("[^") && above.contains("]:")) {
        lead.push_str(&eol);
    }
    doc.replace_range(len, len, &format!("{lead}[^{n}]: "));
    let end = doc.len_chars();
    doc.set_caret(end, false);
}

const CONTENTS_OPEN: &str = "<!-- toc -->";
const CONTENTS_CLOSE: &str = "<!-- /toc -->";

/// GitHub's anchor of a heading.
fn anchor(title: &str) -> String {
    title
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' => Some(c),
            c if c.is_alphanumeric() => Some(c),
            _ => None,
        })
        .collect()
}

/// A list of links to the headings, at the caret or in place of the one
/// that is there. The document's title (its only first-level heading) is
/// left out. False without headings.
fn contents(doc: &mut Document) -> bool {
    let blocks = crate::live_markdown::Blocks::scan(doc);
    let lines: Vec<String> = (0..doc.len_lines()).map(|l| doc.line_text(l)).collect();
    let open = lines.iter().position(|l| l.trim() == CONTENTS_OPEN);
    let close = open.and_then(|o| {
        let n = lines[o..].iter().position(|l| l.trim() == CONTENTS_CLOSE);
        n.map(|n| o + n)
    });
    let mut heads: Vec<(usize, String)> = Vec::new();
    for (n, text) in lines.iter().enumerate() {
        let Some(level) = blocks.heading(n, text) else {
            continue;
        };
        let title = crate::live_markdown::plain_text(blocks.kind(n), text);
        if !title.trim().is_empty() {
            heads.push((level as usize, title.trim().to_string()));
        }
    }
    let mut used: std::collections::HashMap<String, usize> = Default::default();
    let mut heads: Vec<(usize, String, String)> = heads
        .into_iter()
        .map(|(level, title)| {
            let a = anchor(&title);
            let n = used.entry(a.clone()).or_insert(0);
            let own = if *n == 0 { a } else { format!("{a}-{n}") };
            *n += 1;
            (level, title, own)
        })
        .collect();
    if heads.iter().filter(|h| h.0 == 1).count() == 1 && heads.len() > 1 {
        heads.retain(|h| h.0 != 1);
    }
    let Some(top) = heads.iter().map(|h| h.0).min() else {
        return false;
    };
    let list: Vec<String> = heads
        .iter()
        .map(|(level, title, a)| {
            let title = title.replace('[', "\\[").replace(']', "\\]");
            format!("{}- [{title}](#{a})", "  ".repeat(level - top))
        })
        .collect();
    let text = format!("{CONTENTS_OPEN}\n{}\n{CONTENTS_CLOSE}", list.join("\n"));
    match (open, close) {
        (Some(o), Some(c)) => {
            let caret = doc.sel.caret;
            let (a, b) = (doc.line_start(o), doc.line_end(c));
            let new = text.replace('\n', doc.eol.as_str());
            if doc.slice(a, b) != new {
                doc.replace_range(a, b, &new);
                let n = new.chars().count();
                let caret = if caret >= b {
                    caret - (b - a) + n
                } else {
                    caret.min(a + n)
                };
                doc.set_caret(caret, false);
            }
        }
        _ => {
            place_block(doc, &text);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A document with the caret at `|`, or the selection between two.
    fn doc(text: &str) -> Document {
        let marks: Vec<usize> = text
            .chars()
            .enumerate()
            .filter(|(_, c)| *c == '|')
            .map(|(i, _)| i)
            .collect();
        let mut d = Document::from_bytes(text.replace('|', "").as_bytes());
        d.eol = nex_core::Eol::Unix;
        match marks[..] {
            [a] => d.set_caret(a, false),
            [a, b] => d.select(a, b - 1),
            _ => panic!("no caret in {text:?}"),
        }
        d
    }

    fn shown(d: &Document) -> String {
        let mut c: Vec<char> = d.text().chars().collect();
        if !d.sel.is_empty() {
            c.insert(d.sel.end(), '|');
        }
        c.insert(d.sel.start(), '|');
        c.into_iter().collect()
    }

    #[track_caller]
    fn check(id: i32, before: &str, after: &str) {
        let mut d = doc(before);
        let _ = run_on(&mut d, id);
        assert_eq!(shown(&d), after, "{before:?}");
        // one step back
        if d.text() != before.replace('|', "") {
            assert!(d.undo());
            assert_eq!(d.text(), before.replace('|', ""), "undone");
        }
    }

    #[test]
    fn inline_formatting_toggles() {
        check(CMD_BOLD, "a |word| b", "a **|word|** b");
        check(CMD_BOLD, "a **|word|** b", "a |word| b");
        check(CMD_BOLD, "a |**word**| b", "a |word| b");
        // the word at the caret, and a longer stretch the caret is in
        check(CMD_BOLD, "a wo|rd b", "a **wo|rd** b");
        check(CMD_BOLD, "a **two wo|rds** b", "a two wo|rds b");
        check(CMD_BOLD, "a | b", "a **|** b");
        check(CMD_BOLD, "a **|** b", "a | b");
        // spaces stay outside
        check(CMD_ITALIC, "a| word |b", "a *|word|* b");
        // bold and italic together, apart
        check(CMD_ITALIC, "**|word|**", "***|word|***");
        check(CMD_ITALIC, "***|word|***", "**|word|**");
        check(CMD_BOLD, "***|word|***", "*|word|*");
        check(CMD_CODE, "|x|", "`|x|`");
        check(CMD_STRIKE, "|x|", "~~|x|~~");
        check(CMD_HIGHLIGHT, "|x|", "==|x|==");
        check(CMD_HIGHLIGHT, "a ==x |y== b", "a x |y b");
        check(CMD_MATH, "|x|", "$|x|$");
    }

    #[test]
    fn several_lines_are_formatted_one_by_one() {
        check(CMD_BOLD, "|- one\n\n- two|", "|- **one**\n\n- **two**|");
        check(CMD_BOLD, "|- **one**\n- **two**|", "|- one\n- two|");
        check(CMD_BOLD, "|**one**\ntwo|", "|**one**\n**two**|");
    }

    #[test]
    fn formatting_goes() {
        check(CMD_CLEAR, "|a **b** *c* `d`|", "|a b c d|");
        check(CMD_CLEAR, "a **b|c**", "a b|c");
    }

    #[test]
    fn headings() {
        check(CMD_HEADING + 1, "ti|tle", "## ti|tle");
        check(CMD_HEADING + 1, "## ti|tle", "ti|tle");
        check(CMD_HEADING, "## ti|tle", "# ti|tle");
        check(CMD_PARAGRAPH, "### ti|tle", "ti|tle");
        check(CMD_HEADING, "|", "# |");
        check(CMD_HEADING_UP, "## a|", "# a|");
        check(CMD_HEADING_UP, "# a|", "# a|");
        check(CMD_HEADING_DOWN, "a|", "# a|");
        check(CMD_HEADING, "> - a|", "> - # a|");
    }

    #[test]
    fn lists_and_quotes() {
        check(CMD_BULLETS, "|a\nb|", "- |a\n- b|");
        check(CMD_BULLETS, "- a|", "a|");
        check(
            CMD_NUMBERS,
            "|a\n  b\n  c\nd|",
            "1. |a\n  1. b\n  2. c\n2. d|",
        );
        check(CMD_NUMBERS, "- a|", "1. a|");
        check(CMD_NUMBERS, "3. x\na|", "3. x\n4. a|");
        check(CMD_TASKS, "- a|", "- [ ] a|");
        check(CMD_TASKS, "- [x] a|", "a|");
        check(CMD_TASKS, "[x] a|", "a|");
        check(CMD_BULLETS, "[ ] a|", "- a|");
        check(CMD_BULLETS, "- [ ] a|", "- a|");
        check(CMD_QUOTE, "|a\nb|", "> |a\n> b|");
        check(CMD_QUOTE, "|> a\n> b|", "|a\nb|");
        check(
            CMD_RENUMBER,
            "1. a\n1. b|\n   - x\n\n7. c\n\n\n9. d",
            "1. a\n2. b|\n   - x\n\n3. c\n\n\n9. d",
        );
    }

    #[test]
    fn links() {
        check(CMD_LINK, "see |this| x", "see [this](|) x");
        check(CMD_LINK, "see th|is x", "see [this](|) x");
        check(CMD_LINK, "|https://e.com|", "[|](https://e.com)");
        check(
            CMD_LINK,
            "a [te|xt](http://e.com) b",
            "a [text](|http://e.com|) b",
        );
        check(CMD_PICTURE, "|", "![|]()");
        check(CMD_WIKI_LINK, "|Note|", "[[Note]]|");
        let mut d = doc("see |this| x");
        assert!(paste(&mut d, "https://e.com\n"));
        assert_eq!(shown(&d), "see [this](https://e.com)| x");
        let mut d = doc("see |this| x");
        assert!(!paste(&mut d, "not a link"));
        let mut d = doc("[a](|http://x.com|)");
        assert!(!paste(&mut d, "https://e.com"));
    }

    #[test]
    fn blocks() {
        check(CMD_CODE_BLOCK, "a\n|", "a\n\n```\n|\n```\n");
        check(CMD_CODE_BLOCK, "|let x;|\nb", "```|\nlet x;\n```\nb");
        check(CMD_CODE_BLOCK, "|```\nx\n```|", "|x|");
        check(CMD_RULE, "a|\nb", "a\n\n---\n|\nb");
        check(CMD_CALLOUT, "|", "> [!note] |Title|\n> \n");
        check(CMD_CALLOUT, "|text|", "> [!note] |Title|\n> text");
        check(CMD_FOOTNOTE, "a|\n", "a[^1]\n\n[^1]: |");
        check(
            CMD_FOOTNOTE,
            "a[^1] b|\n\n[^1]: x",
            "a[^1] b[^2]\n\n[^1]: x\n[^2]: |",
        );
    }

    #[test]
    fn table_of_contents() {
        let text = "# Doc\n\n|\n\n## One `a`\n\n```\n# no\n```\n\n### Two\n\n## One a\n";
        let mut d = doc(text);
        run_on(&mut d, CMD_CONTENTS).unwrap();
        let toc =
            "<!-- toc -->\n- [One a](#one-a)\n  - [Two](#two)\n- [One a](#one-a-1)\n<!-- /toc -->";
        assert!(d.text().contains(toc), "{}", d.text());
        let once = d.text();
        run_on(&mut d, CMD_CONTENTS).unwrap();
        assert_eq!(d.text(), once);
        assert!(run_on(&mut doc("text|"), CMD_CONTENTS).is_err());
    }

    #[track_caller]
    fn key(f: impl Fn(&mut Document) -> bool, before: &str, after: Option<&str>) {
        let mut d = doc(before);
        assert_eq!(f(&mut d), after.is_some(), "{before:?}");
        assert_eq!(shown(&d), after.unwrap_or(before), "{before:?}");
    }

    #[test]
    fn enter_goes_on_with_lists() {
        key(enter, "- a|", Some("- a\n- |"));
        key(enter, "- a| b", Some("- a\n- |b"));
        key(enter, "* [x] a|", Some("* [x] a\n* [ ] |"));
        key(enter, "[x] a|", Some("[x] a\n[ ] |"));
        key(enter, "[x] a\n[ ] |", Some("[x] a\n|"));
        key(enter, "1. a|\n2. b", Some("1. a\n2. |\n3. b"));
        key(enter, "  9) a|", Some("  9) a\n  10) |"));
        key(enter, "> a|", Some("> a\n> |"));
        key(enter, "> - a|", Some("> - a\n> - |"));
        // an empty item ends the list, a level at a time
        key(enter, "- a\n- |", Some("- a\n|"));
        key(enter, "- a\n  - |", Some("- a\n- |"));
        key(enter, "- a\n- [ ] |", Some("- a\n|"));
        key(enter, "> a\n> |", Some("> a\n|"));
        // elsewhere: the usual new line
        key(enter, "text|", None);
        key(enter, "|- a", None);
        key(enter, "```\n- a|", None);
        key(enter, "- - -|", None);
    }

    #[test]
    fn tab_moves_items() {
        let tab = |d: &mut Document| tab_key(d, false);
        let back = |d: &mut Document| tab_key(d, true);
        key(
            tab,
            "- a\n- b|\n  - c\n- d",
            Some("- a\n  - b|\n    - c\n- d"),
        );
        key(tab, "1. a\n2. b|\n3. c", Some("1. a\n   1. b|\n2. c"));
        key(back, "1. a\n   1. b|\n2. c", Some("1. a\n2. b|\n3. c"));
        key(back, "- a\n  - b|", Some("- a\n- b|"));
        // the first item has nothing to go under
        key(tab, "- a|", Some("- a|"));
        key(tab, "text|", None);
    }

    #[test]
    fn backspace_and_surround() {
        key(backspace, "- |a", Some("|a"));
        key(backspace, "- [ ] |a", Some("- |a"));
        key(backspace, "- a|", None);
        key(|d| surround(d, "*"), "a |b| c", Some("a *|b|* c"));
        key(|d| surround(d, "["), "a |b| c", Some("a [|b|] c"));
        key(|d| surround(d, "x"), "a |b| c", None);
        key(|d| surround(d, "*"), "a| c", None);
    }
}
