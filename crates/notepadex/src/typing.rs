//! What the editor does around typing, as Preferences sets it up:
//! Indentation (tab size, tabs or spaces, Backspace unindents, auto-indent
//! None/Basic/Advanced) and Auto-Completion > Auto-Insert (brackets,
//! quotes, matched pairs and html/xml close tags). The logic follows
//! Notepad++'s `maintainIndentation` and `AutoCompletion::insertMatchedChars`
//! and Scintilla's Tab and Backspace keys.

use nex_core::{Document, Selection};

/// Preferences > Indentation > Auto-indent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AutoIndent {
    None,
    /// The new line takes the indent of the line above.
    Basic,
    /// Also indents after `{` (and `if (...)` without braces) or a
    /// Python `:`, and aligns a typed `}` with its `{`.
    #[default]
    Advanced,
}

/// How Advanced auto-indent treats a language (`maintainIndentation`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IndentKind {
    #[default]
    Other,
    /// Braces; `if (...)`, `for (...)`, `while (...)` and `else` lines
    /// without braces indent the next line.
    CLike,
    /// Braces only: Perl, Rust, PowerShell, JSON, JSON5.
    Braces,
    Python,
}

impl IndentKind {
    pub fn of(lang: nex_core::LangType) -> IndentKind {
        use nex_core::LangType as L;
        match lang {
            L::PERL | L::RUST | L::POWERSHELL | L::JSON | L::JSON5 => IndentKind::Braces,
            L::C
            | L::CPP
            | L::JAVA
            | L::CS
            | L::OBJC
            | L::PHP
            | L::JS_EMBEDDED
            | L::JAVASCRIPT
            | L::JSP
            | L::CSS
            | L::TYPESCRIPT
            | L::GOLANG
            | L::SWIFT => IndentKind::CLike,
            L::PYTHON => IndentKind::Python,
            _ => IndentKind::Other,
        }
    }
}

/// Preferences > Auto-Completion > Auto-Insert.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AutoPairs {
    pub parentheses: bool,
    pub brackets: bool,
    pub curly: bool,
    pub double_quotes: bool,
    pub quotes: bool,
    /// html/xml close tag: `Some(true)` in an HTML document, `Some(false)`
    /// in XML, `None` when off or in another language.
    pub close_tag: Option<bool>,
    /// The three "Matched pair" fields: open and close characters.
    pub custom: [Option<(char, char)>; 3],
    /// "Language's own pairs": the pairs of the document's language
    /// (crate::brackets). The five checkboxes above still turn theirs
    /// off; a language closes none of them it has no pair for, and
    /// closes its own others (JavaScript's backtick). `None` when off:
    /// the checkboxes alone, as in Notepad++.
    pub language: Option<&'static [(char, char)]>,
}

impl AutoPairs {
    pub fn any(&self) -> bool {
        self.parentheses
            || self.brackets
            || self.curly
            || self.double_quotes
            || self.quotes
            || self.close_tag.is_some()
            || self.custom.iter().any(Option::is_some)
            || self
                .language
                .is_some_and(|l| l.iter().any(|p| !builtin_pair(p.0)))
    }

    /// The language lets `open` be closed (always, without its pairs).
    fn language_allows(&self, open: char) -> bool {
        self.language
            .is_none_or(|l| l.iter().any(|(o, _)| *o == open))
    }

    /// A pair of the language that none of the checkboxes stands for.
    fn language_extra(&self, ch: char, by_close: bool) -> Option<(char, char)> {
        self.language?
            .iter()
            .copied()
            .filter(|(o, _)| !builtin_pair(*o))
            .find(|(o, c)| if by_close { *c == ch } else { *o == ch })
    }
}

/// One of the pairs of Auto-Insert's checkboxes.
fn builtin_pair(open: char) -> bool {
    matches!(open, '(' | '[' | '{' | '"' | '\'')
}

/// The indentation settings of a document's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Indent {
    /// Tab width and indent size (one setting in Notepad++).
    pub size: usize,
    /// "Space character(s)" instead of "Tab character".
    pub spaces: bool,
    /// "Backspace key unindents instead of removing single space".
    pub backspace_unindents: bool,
}

impl Default for Indent {
    fn default() -> Self {
        Indent {
            size: 4,
            spaces: false,
            backspace_unindents: false,
        }
    }
}

/// Width of `line`'s leading whitespace in columns.
pub fn line_indent(doc: &Document, line: usize, tab: usize) -> usize {
    let text = doc.line_text(line);
    let lead = text.chars().take_while(|c| *c == ' ' || *c == '\t').count();
    crate::editor::col_of(&text, lead, tab.max(1))
}

/// End of `line`'s leading whitespace.
fn indent_end(doc: &Document, line: usize) -> usize {
    let lead = doc
        .line_text(line)
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .count();
    doc.line_start(line) + lead
}

/// Whitespace `cols` columns wide: tabs then spaces, or only spaces.
pub fn indent_text(cols: usize, ind: Indent) -> String {
    let tab = ind.size.max(1);
    if ind.spaces {
        " ".repeat(cols)
    } else {
        format!("{}{}", "\t".repeat(cols / tab), " ".repeat(cols % tab))
    }
}

/// Sets the indent of `line` to `cols` columns and keeps the selection
/// where it was in the text (`ScintillaEditView::setLineIndent`).
pub fn set_line_indent(doc: &mut Document, line: usize, cols: usize, ind: Indent) {
    let sel = doc.sel;
    let start = doc.line_start(line);
    let before = indent_end(doc, line);
    let text = indent_text(cols, ind);
    if doc.slice(start, before) == text {
        return;
    }
    doc.replace_range(start, before, &text);
    let after = start + text.chars().count();
    let moved = |p: usize| {
        if after > before {
            if p >= before {
                p + (after - before)
            } else {
                p
            }
        } else if p >= before {
            p - (before - after)
        } else if p >= after {
            after
        } else {
            p
        }
    };
    doc.sel = Selection {
        anchor: moved(sel.anchor),
        caret: moved(sel.caret),
    };
}

/// The nearest line above `line` that is not empty (whitespace counts as
/// text, as Scintilla's line length does).
fn non_empty_above(doc: &Document, line: usize) -> Option<usize> {
    (0..line)
        .rev()
        .find(|&l| doc.line_end(l) > doc.line_start(l))
}

/// `((else[ \t]+)?if|for|while)[ \t]*[(].*[)][ \t]*|else[ \t]*` found in
/// the line and reaching its end (`isConditionExprLine`).
fn is_condition_line(text: &str) -> bool {
    static RE: std::sync::OnceLock<fancy_regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        fancy_regex::Regex::new(r"((else[ \t]+)?if|for|while)[ \t]*[(].*[)][ \t]*$|else[ \t]*$")
            .expect("a valid expression")
    });
    re.is_match(text).unwrap_or(false)
}

/// The Enter key: a line break, then the new line's indent.
pub fn new_line(doc: &mut Document, mode: AutoIndent, kind: IndentKind, ind: Indent) {
    doc.begin_undo_group();
    let eol = doc.eol.as_str();
    doc.insert(eol);
    maintain_indent(doc, '\n', mode, kind, ind);
    doc.end_undo_group();
}

/// Notepad++'s `maintainIndentation` after `ch` was typed (`'\n'` for a
/// new line).
pub fn maintain_indent(
    doc: &mut Document,
    ch: char,
    mode: AutoIndent,
    kind: IndentKind,
    ind: Indent,
) {
    if mode == AutoIndent::None {
        return;
    }
    let tab = ind.size.max(1);
    let cur = doc.line_of(doc.sel.caret);
    let empty = |doc: &Document, l: usize| doc.line_end(l) == doc.line_start(l);
    if ch == '\n' {
        // Enter on an empty line changes nothing
        if cur == 0 || empty(doc, cur - 1) {
            return;
        }
    }
    let prev = non_empty_above(doc, cur);
    let prev_indent = prev.map_or(0, |l| line_indent(doc, l, tab));
    let kind = if mode == AutoIndent::Basic {
        IndentKind::Other
    } else {
        kind
    };
    match kind {
        IndentKind::CLike | IndentKind::Braces => {
            if ch == '\n' {
                let caret = doc.sel.caret;
                // the character before the line break
                let before = doc.line_end(cur - 1);
                let prev_char = doc.slice(before.saturating_sub(1), before).chars().next();
                let next_char = doc.slice(caret, caret + 1).chars().next();
                if prev_char == Some('{') {
                    if next_char == Some('}') {
                        // `{|}`: the brace goes on a line of its own
                        let sel = doc.sel;
                        let eol = doc.eol.as_str();
                        doc.replace_range(caret, caret, eol);
                        doc.sel = sel;
                        set_line_indent(doc, cur + 1, prev_indent, ind);
                    }
                    set_line_indent(doc, cur, prev_indent + tab, ind);
                } else if next_char == Some('{') || kind == IndentKind::Braces {
                    set_line_indent(doc, cur, prev_indent, ind);
                } else if prev.is_some_and(|l| is_condition_line(&doc.line_text(l))) {
                    set_line_indent(doc, cur, prev_indent + tab, ind);
                } else if prev_indent > 0 {
                    let after_condition = prev
                        .filter(|l| *l > 0)
                        .is_some_and(|l| is_condition_line(&doc.line_text(l - 1)));
                    let cols = if after_condition {
                        prev_indent.saturating_sub(tab)
                    } else {
                        prev_indent
                    };
                    set_line_indent(doc, cur, cols, ind);
                }
            } else if ch == '{' {
                // only when nothing but whitespace is before the `{`
                let caret = doc.sel.caret;
                let before = doc.slice(doc.line_start(cur), caret.saturating_sub(1));
                if before.chars().any(|c| c != ' ' && c != '\t') {
                    return;
                }
                let mut cols = prev_indent;
                if let Some(l) = prev {
                    // a line that is nothing but `{...` adds a level
                    let text = doc.line_text(l);
                    if text.trim_start_matches([' ', '\t']).starts_with('{') {
                        cols += tab;
                    }
                }
                set_line_indent(doc, cur, cols, ind);
            } else if ch == '}' {
                let caret = doc.sel.caret;
                let Some(open) = caret
                    .checked_sub(1)
                    .and_then(|close| matching_open_brace(doc, close))
                else {
                    return;
                };
                let open_line = doc.line_of(open);
                if open_line == cur {
                    return;
                }
                let cols = line_indent(doc, open_line, tab);
                set_line_indent(doc, cur, cols, ind);
            }
        }
        IndentKind::Python => {
            if ch == '\n' {
                let colon = prev.is_some_and(|l| ends_with_colon(&doc.line_text(l)));
                if colon {
                    set_line_indent(doc, cur, prev_indent + tab, ind);
                } else if prev_indent > 0 {
                    set_line_indent(doc, cur, prev_indent, ind);
                }
            }
        }
        IndentKind::Other => {
            if ch == '\n' && prev_indent > 0 {
                set_line_indent(doc, cur, prev_indent, ind);
            }
        }
    }
}

/// `:[ \t]*(#|$)` outside strings and comments: the line opens a block.
fn ends_with_colon(line: &str) -> bool {
    let mut quote: Option<char> = None;
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    let mut last_colon_ok = false;
    while i < chars.len() {
        let c = chars[i];
        match quote {
            Some(q) => {
                if c == '\\' {
                    i += 1;
                } else if c == q {
                    quote = None;
                }
                last_colon_ok = false;
            }
            None => match c {
                '#' => break,
                '\'' | '"' => {
                    quote = Some(c);
                    last_colon_ok = false;
                }
                ':' => last_colon_ok = true,
                ' ' | '\t' => {}
                _ => last_colon_ok = false,
            },
        }
        i += 1;
    }
    last_colon_ok
}

/// The `{` that the `}` at `close` closes, looking back at most 50,000
/// characters.
fn matching_open_brace(doc: &Document, close: usize) -> Option<usize> {
    let from = close.saturating_sub(50_000);
    let text: Vec<char> = doc.slice(from, close).chars().collect();
    let mut depth = 0usize;
    for (i, c) in text.iter().enumerate().rev() {
        match c {
            '}' => depth += 1,
            '{' if depth == 0 => return Some(from + i),
            '{' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The Tab key without a selection over several lines: in the indent it
/// indents the line a level; elsewhere a tab, or spaces to the next tab
/// stop (Scintilla's `tabIndents` and `useTabs`).
pub fn tab_key(doc: &mut Document, ind: Indent) {
    let tab = ind.size.max(1);
    let caret = doc.sel.caret;
    let line = doc.line_of(caret);
    if doc.sel.is_empty() && caret <= indent_end(doc, line) {
        let cols = line_indent(doc, line, tab);
        set_line_indent(doc, line, cols - cols % tab + tab, ind);
        let end = indent_end(doc, line);
        doc.set_caret(end, false);
        return;
    }
    if !ind.spaces {
        doc.type_text("\t");
        return;
    }
    let start = doc.sel.start();
    let l = doc.line_of(start);
    let col = crate::editor::col_of(&doc.line_text(l), start - doc.line_start(l), tab);
    doc.type_text(&" ".repeat(tab - col % tab));
}

/// Indents (or unindents) every selected line by one level.
pub fn indent_lines(doc: &mut Document, outdent: bool, ind: Indent) {
    let tab = ind.size.max(1);
    let first = doc.line_of(doc.sel.start());
    let mut last = doc.line_of(doc.sel.end());
    if last > first && doc.sel.end() == doc.line_start(last) {
        last -= 1;
    }
    let sel = doc.sel;
    doc.begin_undo_group();
    for line in first..=last {
        if !outdent && doc.line_end(line) == doc.line_start(line) {
            continue;
        }
        let cols = line_indent(doc, line, tab);
        let new = if outdent {
            let step = if cols.is_multiple_of(tab) {
                tab
            } else {
                cols % tab
            };
            cols.saturating_sub(step)
        } else {
            cols - cols % tab + tab
        };
        set_line_indent(doc, line, new, ind);
    }
    doc.end_undo_group();
    if first == last && sel.is_empty() {
        // Shift+Tab on one line keeps the caret in the text
        return;
    }
    let a = doc.line_start(first);
    let b = if last + 1 < doc.len_lines() {
        doc.line_start(last + 1)
    } else {
        doc.len_chars()
    };
    doc.select(a, b);
}

/// Whether `sel` is a caret after some of the indent of its line, and before
/// its text.
pub fn in_indent(doc: &Document, sel: nex_core::Selection) -> bool {
    let line = doc.line_of(sel.caret);
    sel.is_empty() && sel.caret > doc.line_start(line) && sel.caret <= indent_end(doc, line)
}

/// The Backspace key: with "Backspace key unindents" and the caret in
/// the indent, the line loses one level of indent.
pub fn backspace(doc: &mut Document, ind: Indent) {
    let caret = doc.sel.caret;
    if ind.backspace_unindents && doc.sel.is_empty() {
        let tab = ind.size.max(1);
        let line = doc.line_of(caret);
        let start = doc.line_start(line);
        if caret > start && caret <= indent_end(doc, line) {
            let cols = line_indent(doc, line, tab);
            let step = if cols.is_multiple_of(tab) {
                tab
            } else {
                cols % tab
            };
            doc.begin_undo_group();
            set_line_indent(doc, line, cols.saturating_sub(step), ind);
            doc.end_undo_group();
            let end = indent_end(doc, line);
            doc.set_caret(end, false);
            return;
        }
    }
    doc.delete_back();
}

/// The characters typed and closed by Auto-Insert, and where (Notepad++'s
/// `InsertedMatchedChars`): typing the closing character right before its
/// inserted twin steps over it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InsertedPairs(Vec<(char, usize)>);

impl InsertedPairs {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    fn remove_invalid(&mut self, doc: &Document, ch: char, pos: usize) {
        if ch == '\n' || ch == '\r' {
            self.0.clear();
            return;
        }
        let line = doc.line_of(pos.min(doc.len_chars()));
        self.0
            .retain(|(_, p)| *p < pos && doc.line_of((*p).min(doc.len_chars())) == line);
    }

    fn add(&mut self, doc: &Document, ch: char, pos: usize) {
        self.remove_invalid(doc, ch, pos);
        self.0.push((ch, pos));
    }

    /// Where the `end` inserted for `start` waits after `at`, if only
    /// spaces come before it on the line.
    fn search(&mut self, doc: &Document, start: char, end: char, at: usize) -> Option<usize> {
        let line = doc.line_of(at);
        for i in (0..self.0.len()).rev() {
            let (c, p) = self.0[i];
            if c != start {
                continue;
            }
            self.0.remove(i);
            if p >= at || doc.line_of(p) != line {
                continue;
            }
            let rest = doc.slice(at, doc.line_end(line));
            let skipped = rest.chars().take_while(|c| *c == ' ').count();
            return (rest.chars().nth(skipped) == Some(end)).then_some(at + skipped);
        }
        None
    }
}

fn blank(c: Option<char>) -> bool {
    matches!(c, None | Some(' ' | '\t' | '\n' | '\r'))
}

/// Auto-Insert after `ch` was typed at a single caret: closes brackets,
/// quotes, matched pairs and tags, or steps over a closing character it
/// inserted before.
pub fn auto_insert(doc: &mut Document, pairs: &mut InsertedPairs, ch: char, conf: &AutoPairs) {
    let caret = doc.sel.caret;
    if caret == 0 {
        return;
    }
    let prev = caret
        .checked_sub(2)
        .and_then(|p| doc.slice(p, p + 1).chars().next());
    let next = doc.slice(caret, caret + 1).chars().next();
    let prev_blank = blank(prev);
    let next_blank = blank(next);
    let next_close = matches!(next, Some(')' | ']' | '}'));
    let sandwich = matches!(
        (prev, next),
        (Some('('), Some(')')) | (Some('['), Some(']')) | (Some('{'), Some('}'))
    );
    let insert = |doc: &mut Document, text: &str| {
        let sel = doc.sel;
        doc.replace_range(caret, caret, text);
        doc.sel = sel;
    };
    // the user's own pairs first
    for (open, close) in conf.custom.iter().flatten() {
        if *open == ch && next_blank {
            insert(doc, &close.to_string());
            return;
        }
    }
    let mut close: Option<String> = None;
    // a quote of the language's own (`) acts as " and ' do
    let extra = conf.language_extra(ch, false);
    let extra_close = conf.language_extra(ch, true).filter(|(o, c)| o != c);
    match ch {
        '(' | '[' | '{' => {
            let (on, closing) = match ch {
                '(' => (conf.parentheses, ')'),
                '[' => (conf.brackets, ']'),
                _ => (conf.curly, '}'),
            };
            if on && conf.language_allows(ch) && (next_blank || next_close) {
                close = Some(closing.to_string());
                pairs.add(doc, ch, caret - 1);
            }
        }
        _ if matches!(ch, '"' | '\'') || extra.is_some_and(|(o, c)| o == c) => {
            let on = match ch {
                '"' => conf.double_quotes && conf.language_allows(ch),
                '\'' => conf.quotes && conf.language_allows(ch),
                _ => true,
            };
            if on {
                if let Some(at) = pairs.search(doc, ch, ch, caret) {
                    doc.replace_range(at, at + 1, "");
                    doc.set_caret(at, false);
                    return;
                }
                let around = |o: char, c: char| {
                    (prev == Some(o) && next_blank) || (prev_blank && next == Some(c))
                };
                if (prev_blank && next_blank)
                    || sandwich
                    || around('(', ')')
                    || around('[', ']')
                    || around('{', '}')
                {
                    close = Some(ch.to_string());
                    pairs.add(doc, ch, caret - 1);
                }
            }
        }
        _ if extra_close.is_some() => {
            let (open, _) = extra_close.unwrap_or_default();
            if let Some(at) = pairs.search(doc, open, ch, caret) {
                doc.replace_range(at, at + 1, "");
                doc.set_caret(at, false);
            }
            return;
        }
        '>' => {
            if let Some(html) = conf.close_tag {
                close = close_tag(doc, caret, html);
            }
        }
        ')' | ']' | '}' => {
            let (on, open) = match ch {
                ')' => (conf.parentheses, '('),
                ']' => (conf.brackets, '['),
                _ => (conf.curly, '{'),
            };
            if on {
                if let Some(at) = pairs.search(doc, open, ch, caret) {
                    doc.replace_range(at, at + 1, "");
                    doc.set_caret(at, false);
                }
            }
            return;
        }
        // a bracket of the language's own (`<` of a language that pairs it)
        _ if extra.is_some() => {
            let (open, closing) = extra.unwrap_or_default();
            if next_blank || next_close {
                close = Some(closing.to_string());
                pairs.add(doc, open, caret - 1);
            }
        }
        _ => pairs.remove_invalid(doc, ch, caret - 1),
    }
    if let Some(text) = close {
        insert(doc, &text);
    }
}

/// HTML elements without a close tag.
const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "meta", "param",
    "source", "track", "wbr", "!doctype",
];

/// The close tag for the tag a `>` just ended (`AutoCompletion::getCloseTag`).
fn close_tag(doc: &Document, caret: usize, html: bool) -> Option<String> {
    let from = caret.saturating_sub(2000);
    let before: Vec<char> = doc.slice(from, caret).chars().collect();
    let n = before.len();
    if n < 2 {
        return None;
    }
    let prev = before[n - 2];
    // "-->" and "<toto/>" are ignored
    if prev == '/' || (prev == '-' && n >= 3 && before[n - 3] == '-') {
        return None;
    }
    if html && in_script(doc, caret) {
        return None;
    }
    // the nearest "<", with no other ">" (outside quotes) after it
    let mut quote = None;
    let mut open = None;
    for i in (0..n - 1).rev() {
        let c = before[i];
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => match c {
                '"' | '\'' => quote = Some(c),
                '>' => return None,
                '<' => {
                    open = Some(i);
                    break;
                }
                _ => {}
            },
        }
    }
    let open = open?;
    let head: String = before[open..n - 1]
        .iter()
        .take_while(|c| !c.is_whitespace() && **c != '>')
        .collect();
    if head.chars().count() < 2 {
        return None;
    }
    let name = &head[1..];
    if name.starts_with('/') || name.starts_with('?') || head.starts_with("<!--") {
        return None;
    }
    if html {
        let lower = name.to_lowercase();
        if VOID_ELEMENTS.iter().any(|v| lower.starts_with(v)) {
            return None;
        }
    }
    Some(format!("</{name}>"))
}

/// Is `pos` inside a `<script>` or `<style>` element (code, not markup)?
fn in_script(doc: &Document, pos: usize) -> bool {
    let from = pos.saturating_sub(100_000);
    let text = doc.slice(from, pos).to_lowercase();
    ["script", "style"].iter().any(|tag| {
        let open = text.rfind(&format!("<{tag}"));
        let close = text.rfind(&format!("</{tag}"));
        match (open, close) {
            (Some(o), Some(c)) => o > c && text[o..].contains('>'),
            (Some(o), None) => text[o..].contains('>'),
            _ => false,
        }
    })
}

/// Ctrl+double click: the text between the nearest delimiters around
/// `pos` (Preferences > Delimiter), on its line or, with "Allow on
/// several lines", in the whole document. The range inside the
/// delimiters.
pub fn delimited(
    doc: &Document,
    pos: usize,
    open: char,
    close: char,
    several_lines: bool,
) -> Option<(usize, usize)> {
    let (base, text): (usize, Vec<char>) = if several_lines {
        (0, doc.slice(0, doc.len_chars()).chars().collect())
    } else {
        let line = doc.line_of(pos);
        let start = doc.line_start(line);
        (
            start,
            doc.slice(start, doc.line_end(line)).chars().collect(),
        )
    };
    let click = pos - base;
    let (mut left, mut right) = (None, None);
    if open == close {
        // the nearest ones; a `"` after a backslash does not count
        let counts = |i: usize| !(open == '"' && i > 0 && text[i - 1] == '\\');
        if click >= text.len() {
            return None;
        }
        left = (0..=click).rev().find(|&i| text[i] == open && counts(i));
        left?;
        right = (click..text.len()).find(|&i| text[i] == close && counts(i));
    } else {
        // the innermost matched pair around the click
        let mut stack = Vec::new();
        for (i, c) in text.iter().enumerate() {
            if *c == open {
                stack.push(i);
            } else if *c == close {
                if let Some(l) = stack.pop() {
                    if l <= click && i >= click && left.is_none_or(|left| l > left) {
                        left = Some(l);
                        right = Some(i);
                    }
                }
            }
        }
    }
    Some((base + left? + 1, base + right?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str, caret: usize) -> Document {
        let mut d = Document::from_bytes(text.as_bytes());
        d.eol = nex_core::Eol::Unix;
        d.set_caret(caret, false);
        d
    }

    fn spaces(size: usize) -> Indent {
        Indent {
            size,
            spaces: true,
            backspace_unindents: true,
        }
    }

    #[test]
    fn enter_after_brace_indents_and_splits() {
        let mut d = doc("if (a) {}", 8);
        new_line(&mut d, AutoIndent::Advanced, IndentKind::CLike, spaces(4));
        assert_eq!(d.text(), "if (a) {\n    \n}");
        assert_eq!(d.sel.caret, 13);
    }

    #[test]
    fn braceless_condition_indents_one_line() {
        let mut d = doc("    if (a)", 10);
        new_line(&mut d, AutoIndent::Advanced, IndentKind::CLike, spaces(4));
        assert_eq!(d.text(), "    if (a)\n        ");
        d.type_text("b();");
        let end = d.len_chars();
        d.set_caret(end, false);
        new_line(&mut d, AutoIndent::Advanced, IndentKind::CLike, spaces(4));
        assert_eq!(d.text(), "    if (a)\n        b();\n    ");
    }

    #[test]
    fn closing_brace_aligns_with_its_open() {
        let mut d = doc("fn x() {\n        ", 17);
        d.type_text("}");
        maintain_indent(
            &mut d,
            '}',
            AutoIndent::Advanced,
            IndentKind::Braces,
            spaces(4),
        );
        assert_eq!(d.text(), "fn x() {\n}");
    }

    #[test]
    fn python_colon_and_basic_mode() {
        let mut d = doc("def f(x):  # c", 14);
        new_line(&mut d, AutoIndent::Advanced, IndentKind::Python, spaces(4));
        assert_eq!(d.text(), "def f(x):  # c\n    ");
        let mut d = doc("  a {", 5);
        new_line(&mut d, AutoIndent::Basic, IndentKind::CLike, spaces(4));
        assert_eq!(d.text(), "  a {\n  ");
        let mut d = doc("  a {", 5);
        new_line(&mut d, AutoIndent::None, IndentKind::CLike, spaces(4));
        assert_eq!(d.text(), "  a {\n");
    }

    #[test]
    fn tabs_or_spaces() {
        let tabs = Indent {
            size: 4,
            spaces: false,
            backspace_unindents: false,
        };
        let mut d = doc("  {", 3);
        new_line(&mut d, AutoIndent::Advanced, IndentKind::CLike, tabs);
        assert_eq!(d.text(), "  {\n\t  ");
        let mut d = doc("ab", 2);
        tab_key(&mut d, spaces(4));
        assert_eq!(d.text(), "ab  ");
        let mut d = doc("ab", 2);
        tab_key(&mut d, tabs);
        assert_eq!(d.text(), "ab\t");
        // in the indent: a level more
        let mut d = doc("  x", 1);
        tab_key(&mut d, spaces(4));
        assert_eq!((d.text().as_str(), d.sel.caret), ("    x", 4));
    }

    #[test]
    fn backspace_unindents() {
        let mut d = doc("        x", 8);
        backspace(&mut d, spaces(4));
        assert_eq!((d.text().as_str(), d.sel.caret), ("    x", 4));
        let mut d = doc("      x", 6);
        backspace(&mut d, spaces(4));
        assert_eq!(d.text(), "    x");
        let mut d = doc("    x", 4);
        let mut off = spaces(4);
        off.backspace_unindents = false;
        backspace(&mut d, off);
        assert_eq!(d.text(), "   x");
    }

    #[test]
    fn shift_tab_and_tab_on_lines() {
        let mut d = doc("a\n  b\n", 0);
        d.select(0, 6);
        indent_lines(&mut d, false, spaces(4));
        assert_eq!(d.text(), "    a\n    b\n");
        d.select(0, d.len_chars());
        indent_lines(&mut d, true, spaces(4));
        assert_eq!(d.text(), "a\nb\n");
    }

    fn typed(text: &str, caret: usize, keys: &str, conf: &AutoPairs) -> (String, usize) {
        let mut d = doc(text, caret);
        let mut pairs = InsertedPairs::default();
        for c in keys.chars() {
            d.type_text(&c.to_string());
            auto_insert(&mut d, &mut pairs, c, conf);
        }
        (d.text(), d.sel.caret)
    }

    #[test]
    fn brackets_and_quotes() {
        let all = AutoPairs {
            parentheses: true,
            brackets: true,
            curly: true,
            double_quotes: true,
            quotes: true,
            close_tag: None,
            custom: [Some(('<', '>')), None, None],
            language: None,
        };
        assert_eq!(typed("", 0, "(", &all), ("()".into(), 1));
        // typing the close steps over the inserted one
        assert_eq!(typed("", 0, "(a)", &all), ("(a)".into(), 3));
        assert_eq!(typed("", 0, "f(\"x\")", &all), ("f(\"x\")".into(), 6));
        // no pair before a word
        assert_eq!(typed("x", 0, "(", &all), ("(x".into(), 1));
        assert_eq!(typed("", 0, "it's", &all), ("it's".into(), 4));
        assert_eq!(typed("", 0, "<", &all), ("<>".into(), 1));
        let none = AutoPairs::default();
        assert_eq!(typed("", 0, "(", &none), ("(".into(), 1));
    }

    #[test]
    fn language_pairs() {
        let lang = |name: &str| {
            crate::brackets::of(nex_core::lang::by_name(name).unwrap(), None, false).pairs
        };
        let base = AutoPairs {
            parentheses: true,
            brackets: true,
            curly: true,
            double_quotes: true,
            quotes: true,
            ..Default::default()
        };
        // Rust: a ' starts a lifetime, not a string
        let rust = AutoPairs {
            language: Some(lang("rust")),
            ..base
        };
        assert_eq!(typed("", 0, "'", &rust).0, "'");
        assert_eq!(typed("", 0, "(", &rust).0, "()");
        assert_eq!(typed("", 0, "'", &base).0, "''");
        // JavaScript: template strings close and are stepped over
        let js = AutoPairs {
            language: Some(lang("javascript.js")),
            ..base
        };
        assert!(js.any());
        assert_eq!(typed("", 0, "`", &js), ("``".into(), 1));
        assert_eq!(typed("", 0, "`a`", &js), ("`a`".into(), 3));
        assert_eq!(typed("", 0, "`", &base).0, "`");
        // the checkboxes still turn a pair off
        let no_paren = AutoPairs {
            parentheses: false,
            ..js
        };
        assert_eq!(typed("", 0, "(", &no_paren).0, "(");
        // an extension's own bracket pair
        let angle: &'static [(char, char)] = &[('<', '>'), ('(', ')')];
        let ext = AutoPairs {
            language: Some(angle),
            ..base
        };
        assert_eq!(typed("", 0, "<a>", &ext), ("<a>".into(), 3));
        assert_eq!(typed("", 0, "\"", &ext).0, "\"");
    }

    #[test]
    fn close_tags() {
        let html = AutoPairs {
            close_tag: Some(true),
            ..Default::default()
        };
        assert_eq!(
            typed("", 0, "<div class=\"a>b\">", &html).0,
            "<div class=\"a>b\"></div>"
        );
        assert_eq!(typed("", 0, "<br>", &html).0, "<br>");
        assert_eq!(typed("", 0, "<a/>", &html).0, "<a/>");
        assert_eq!(typed("", 0, "</p>", &html).0, "</p>");
        assert_eq!(typed("", 0, "<!-- x -->", &html).0, "<!-- x -->");
        let xml = AutoPairs {
            close_tag: Some(false),
            ..Default::default()
        };
        assert_eq!(typed("", 0, "<br>", &xml).0, "<br></br>");
        assert_eq!(
            typed("<script>", 8, "if (a<b) x>", &html).0,
            "<script>if (a<b) x>"
        );
    }

    #[test]
    fn delimiters() {
        let d = doc("(size_t i = f(); i < n; i++)", 0);
        assert_eq!(delimited(&d, 3, '(', ')', false), Some((1, 27)));
        assert_eq!(delimited(&d, 14, '(', ')', false), Some((14, 14)));
        let d = doc("say \"a \\\" b\" ok", 0);
        assert_eq!(delimited(&d, 7, '"', '"', false), Some((5, 11)));
        let d = doc("(a\nb)", 0);
        assert_eq!(delimited(&d, 1, '(', ')', false), None);
        assert_eq!(delimited(&d, 1, '(', ')', true), Some((1, 4)));
    }
}
