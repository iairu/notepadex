//! Code folding (View > Fold All, Unfold All, Collapse/Expand Level,
//! Fold/Unfold Current Level, the fold margin) and View > Hide Lines.
//!
//! Like Scintilla, every line gets a fold level: the nesting depth at its
//! start. A line is a fold header when the next lines go deeper; its fold
//! holds the lines after it that are deeper than it. The levels come from
//! braces for the C family, from tags for markup, from the folder
//! keywords of a User Defined Language, and from indentation for the rest
//! (Python, YAML, ...).

use crate::app::App;
use crate::resources::cmd::*;
use nex_core::{Document, LangType, Language};

/// The fold levels of a document.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Levels {
    /// Depth at the start of each line.
    pub level: Vec<u32>,
    /// Lines that head a fold.
    pub header: Vec<bool>,
}

/// Fold levels from a language server's folding ranges (the first and
/// last line of each): the first line heads a fold of the lines after it,
/// up to the last.
pub fn from_ranges(lines: usize, ranges: &[(usize, usize)]) -> Levels {
    let mut diff = vec![0i64; lines + 1];
    let mut header = vec![false; lines];
    for &(a, b) in ranges {
        let b = b.min(lines.saturating_sub(1));
        if b <= a {
            continue;
        }
        header[a] = true;
        diff[a + 1] += 1;
        diff[b + 1] -= 1;
    }
    let mut level = Vec::with_capacity(lines);
    let mut depth = 0i64;
    for d in diff.iter().take(lines) {
        depth += d;
        level.push(depth.max(0) as u32);
    }
    Levels { level, header }
}

impl Levels {
    pub fn is_header(&self, line: usize) -> bool {
        self.header.get(line).copied().unwrap_or(false)
    }

    /// The last line of the fold `line` heads.
    pub fn last_child(&self, line: usize) -> usize {
        let Some(&base) = self.level.get(line) else {
            return line;
        };
        let mut end = line;
        while end + 1 < self.level.len() && self.level[end + 1] > base {
            end += 1;
        }
        end
    }

    /// The header of the innermost fold that holds `line` (or that it heads).
    pub fn parent(&self, line: usize) -> Option<usize> {
        if self.is_header(line) {
            return Some(line);
        }
        let mut h = line;
        while h > 0 {
            h -= 1;
            if self.is_header(h) && self.last_child(h) >= line {
                return Some(h);
            }
        }
        None
    }

    /// The lines that folds hide: lines inside a folded header's fold.
    pub fn hidden(&self, folded: &std::collections::BTreeSet<usize>, lines: usize) -> Vec<bool> {
        let mut out = vec![false; lines];
        let mut skip_to = 0;
        for &h in folded {
            if h < skip_to || !self.is_header(h) {
                continue;
            }
            let end = self.last_child(h).min(lines.saturating_sub(1));
            for v in out.iter_mut().take(end + 1).skip(h + 1) {
                *v = true;
            }
            skip_to = end + 1;
        }
        out
    }
}

/// How a language folds.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Method {
    Braces,
    Tags,
    Indent,
}

fn method(lang: &Language) -> Method {
    use LangType::*;
    use Method::*;
    match lang.lang_type {
        XML | HTML | ASP | JSP => Tags,
        PYTHON | YAML | NIM | COFFEESCRIPT | MAKEFILE | TEXT | INI | PROPS | GDSCRIPT | HASKELL
        | DIFF | FORTRAN | FORTRAN_77 | VB | BATCH | LUA | RUBY | SQL | MSSQL | PASCAL | ADA
        | BASH | CMAKE | MATLAB | VHDL | VERILOG | COBOL | ASM => Indent,
        _ => Braces,
    }
}

/// The fold levels of `doc` in `lang`; `udl` is the User Defined
/// Language when the document is in one.
pub fn levels(doc: &Document, lang: &Language, udl: Option<&crate::udl::UserLang>) -> Levels {
    let text = doc.text();
    let depth = match udl {
        Some(l) => udl_depths(l, &text),
        None => match method(lang) {
            Method::Braces => brace_depths(&text),
            Method::Tags => tag_depths(&text),
            Method::Indent => return indent_levels(&text),
        },
    };
    from_depths(&depth)
}

/// Levels from (depth at line start, depth at line end) pairs.
fn from_depths(depth: &[(i32, i32)]) -> Levels {
    let level: Vec<u32> = depth.iter().map(|d| d.0.max(0) as u32).collect();
    let header = depth.iter().map(|d| d.1 > d.0.max(0)).collect();
    Levels { level, header }
}

/// Depths from `{` and `}` outside strings and comments (`//`, `/* */`
/// and `#` lines are left alone as comments only where they are ones).
fn brace_depths(text: &str) -> Vec<(i32, i32)> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0i32;
    let mut i = 0;
    let mut block_comment = false;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '\n' {
            out.push((start, depth));
            start = depth;
            i += 1;
            continue;
        }
        if block_comment {
            if c == '*' && next == Some('/') {
                block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        match c {
            '/' if next == Some('/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '/' if next == Some('*') => {
                block_comment = true;
                i += 2;
                continue;
            }
            '"' | '`' => {
                i += 1;
                while i < chars.len() && chars[i] != c && (c == '`' || chars[i] != '\n') {
                    if chars[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            // a char literal ('x', '\n'), not a Rust lifetime ('a)
            '\'' if next == Some('\\') || chars.get(i + 2) == Some(&'\'') => {
                i += 1;
                while i < chars.len() && chars[i] != '\'' && chars[i] != '\n' {
                    if chars[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    out.push((start, depth));
    out
}

/// Depths from opening and closing tags (`<a>`, `</a>`; `<a/>`,
/// `<!-- -->`, `<?...?>` and HTML's void elements do not nest).
fn tag_depths(text: &str) -> Vec<(i32, i32)> {
    const VOID: [&str; 16] = [
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
        "source", "track", "wbr", "!doctype", "keygen",
    ];
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let (mut depth, mut start) = (0i32, 0i32);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            out.push((start, depth));
            start = depth;
            i += 1;
            continue;
        }
        if c == '<' {
            let rest: String = chars[i..chars.len().min(i + 4)].iter().collect();
            if rest.starts_with("<!--") {
                // a comment folds too when it spans lines
                depth += 1;
                i += 4;
                while i < chars.len() {
                    if chars[i] == '\n' {
                        out.push((start, depth));
                        start = depth;
                    } else if chars[i] == '-'
                        && chars.get(i + 1) == Some(&'-')
                        && chars.get(i + 2) == Some(&'>')
                    {
                        i += 3;
                        break;
                    }
                    i += 1;
                }
                depth -= 1;
                continue;
            }
            let close = chars.get(i + 1) == Some(&'/');
            let name_start = i + 1 + close as usize;
            let mut j = name_start;
            while j < chars.len() && !chars[j].is_whitespace() && !matches!(chars[j], '>' | '/') {
                j += 1;
            }
            let name: String = chars[name_start..j]
                .iter()
                .collect::<String>()
                .to_lowercase();
            let is_tag = name
                .chars()
                .next()
                .is_some_and(|f| f.is_alphabetic() || f == '!');
            // to the end of the tag, keeping track of the lines it spans
            let mut self_closing = false;
            let mut k = j;
            let mut quote: Option<char> = None;
            while k < chars.len() {
                let d = chars[k];
                if d == '\n' {
                    break;
                }
                match quote {
                    Some(q) if d == q => quote = None,
                    Some(_) => {}
                    None if d == '"' || d == '\'' => quote = Some(d),
                    None if d == '>' => {
                        self_closing = k > 0 && chars[k - 1] == '/';
                        break;
                    }
                    None => {}
                }
                k += 1;
            }
            if is_tag && !name.starts_with('?') {
                if close {
                    depth -= 1;
                } else if !self_closing && !VOID.contains(&name.as_str()) && name != "!" {
                    depth += 1;
                }
            }
            i = j.max(i + 1);
            continue;
        }
        i += 1;
    }
    out.push((start, depth));
    out
}

/// Levels from indentation: a line is a header when the next line with
/// text is indented deeper. Blank lines take the level of the next line
/// with text, so a fold ends at its last line with text.
fn indent_levels(text: &str) -> Levels {
    let lines: Vec<&str> = text.split('\n').collect();
    let indent: Vec<Option<usize>> = lines
        .iter()
        .map(|l| {
            let l = l.trim_end_matches('\r');
            if l.trim().is_empty() {
                None
            } else {
                Some(
                    l.chars()
                        .take_while(|c| c.is_whitespace())
                        .map(|c| if c == '\t' { 4 } else { 1 })
                        .sum(),
                )
            }
        })
        .collect();
    // depth of each line with text: the number of enclosing indents
    let mut stack: Vec<usize> = Vec::new();
    let mut depth = vec![0u32; lines.len()];
    for (i, ind) in indent.iter().enumerate() {
        if let Some(ind) = *ind {
            while stack.last().is_some_and(|&s| s >= ind) {
                stack.pop();
            }
            depth[i] = stack.len() as u32;
            stack.push(ind);
        }
    }
    // blank lines: the depth of the next line with text
    let mut next = 0u32;
    for i in (0..lines.len()).rev() {
        if indent[i].is_none() {
            depth[i] = next;
        } else {
            next = depth[i];
        }
    }
    let header = (0..lines.len())
        .map(|i| {
            indent[i].is_some()
                && (i + 1..lines.len())
                    .find(|&j| indent[j].is_some())
                    .is_some_and(|j| depth[j] > depth[i])
        })
        .collect();
    Levels {
        level: depth,
        header,
    }
}

/// Depths from the "Folders in code 1/2" keywords of a UDL.
fn udl_depths(l: &crate::udl::UserLang, text: &str) -> Vec<(i32, i32)> {
    let (open, close) = crate::udl::folders(l);
    let styles = crate::udl::styles_of(l, text);
    let folder = crate::udl::folder_styles();
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let (mut depth, mut start) = (0i32, 0i32);
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\n' {
            out.push((start, depth));
            start = depth;
            i += 1;
            continue;
        }
        if folder.contains(&(styles[i] as usize)) {
            let mut j = i;
            while j < chars.len() && styles[j] == styles[i] && chars[j] != '\n' {
                j += 1;
            }
            let mut word: String = chars[i..j].iter().collect();
            if l.case_ignored {
                word = word.to_lowercase();
            }
            let word = word.trim();
            if open.iter().any(|o| o == word) {
                depth += 1;
            } else if close.iter().any(|c| c == word) {
                depth -= 1;
            }
            i = j;
            continue;
        }
        i += 1;
    }
    out.push((start, depth));
    out
}

// ----- the commands -----------------------------------------------------------

/// The fold levels of the current document, made again when it changed.
pub fn current_levels(app: &mut App) -> std::sync::Arc<Levels> {
    let index = app.active.min(app.tabs.len() - 1);
    let language = crate::lsp::language_of(app, index);
    let udl = language
        .name
        .strip_prefix("udl:")
        .and_then(|n| app.udl.get(n).cloned());
    let tab = &mut app.tabs[index];
    tab.view.fold_levels(&tab.doc, language, udl.as_ref())
}

/// The fold commands of the View menu. False for any other command.
pub fn run(app: &mut App, id: i32) -> bool {
    match id {
        IDM_VIEW_FOLDALL | IDM_VIEW_UNFOLDALL => {
            let levels = current_levels(app);
            let doc = &mut app.tab().doc;
            if id == IDM_VIEW_UNFOLDALL {
                doc.clear_folds();
            } else {
                for line in 0..levels.header.len() {
                    if levels.is_header(line) {
                        doc.set_folded(line, true);
                    }
                }
                caret_to_visible(doc, &levels);
            }
        }
        IDM_VIEW_FOLD_CURRENT | IDM_VIEW_UNFOLD_CURRENT => {
            let levels = current_levels(app);
            // Preferences > Editing 1 > Make current level folding/unfolding
            // commands toggleable: either one folds an open level and
            // unfolds a folded one
            let toggle = crate::editing_prefs::read(&app.dialogs).fold_toggle;
            let doc = &mut app.tab().doc;
            let line = doc.line_of(doc.sel.caret);
            if let Some(h) = levels.parent(line) {
                let fold = if toggle {
                    !doc.is_folded(h)
                } else {
                    id == IDM_VIEW_FOLD_CURRENT
                };
                doc.set_folded(h, fold);
                if fold {
                    let at = doc.line_start(h);
                    doc.set_caret(at, false);
                }
            }
        }
        IDM_VIEW_FOLD_1..=IDM_VIEW_FOLD_8 | IDM_VIEW_UNFOLD_1..=IDM_VIEW_UNFOLD_8 => {
            let fold = id <= IDM_VIEW_FOLD_8;
            let level = (id
                - if fold {
                    IDM_VIEW_FOLD_1
                } else {
                    IDM_VIEW_UNFOLD_1
                }) as u32;
            let levels = current_levels(app);
            let doc = &mut app.tab().doc;
            for line in 0..levels.header.len() {
                if levels.is_header(line) && levels.level[line] == level {
                    doc.set_folded(line, fold);
                }
            }
            if fold {
                caret_to_visible(doc, &levels);
            }
        }
        IDM_VIEW_HIDELINES => {
            let doc = &mut app.tab().doc;
            let (a, b) = (
                doc.sel.anchor.min(doc.sel.caret),
                doc.sel.anchor.max(doc.sel.caret),
            );
            let (first, mut last) = (doc.line_of(a), doc.line_of(b));
            // a selection that ends at a line start leaves that line out
            if last > first && doc.line_start(last) == b {
                last -= 1;
            }
            doc.hide_lines(first, last);
            // the caret goes to the line after the hidden ones (or before)
            let to = if last + 1 < doc.len_lines() {
                doc.line_start(last + 1)
            } else {
                doc.line_end(first.saturating_sub(1))
            };
            doc.set_caret(to, false);
        }
        _ => return false,
    }
    true
}

/// Moves the caret out of a fold that hides it, to the fold's header.
fn caret_to_visible(doc: &mut Document, levels: &Levels) {
    let line = doc.line_of(doc.sel.caret);
    let hidden = levels.hidden(&doc.folded_lines(), doc.len_lines());
    if hidden.get(line).copied().unwrap_or(false) {
        let mut h = line;
        while h > 0 && hidden[h] {
            h -= 1;
        }
        let at = doc.line_start(h);
        doc.set_caret(at, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_ranges() {
        let l = from_ranges(6, &[(0, 4), (1, 2), (5, 9)]);
        assert_eq!(l.level, [0, 1, 2, 1, 1, 0]);
        assert!(l.is_header(0) && l.is_header(1) && !l.is_header(5));
        assert_eq!(l.last_child(0), 4);
        assert_eq!(l.last_child(1), 2);
    }

    #[test]
    fn braces() {
        let doc = Document::from_bytes(
            b"fn a() {\n  if x {\n    y();\n  } else {\n    z();\n  }\n}\n// {\nb",
        );
        let lv = levels(&doc, nex_core::lang::by_name("rust").unwrap(), None);
        assert_eq!(lv.level[..7], [0, 1, 2, 2, 2, 2, 1]);
        assert!(lv.is_header(0) && lv.is_header(1) && !lv.is_header(3));
        assert!(!lv.is_header(7));
        assert_eq!(lv.last_child(0), 6);
        assert_eq!(lv.last_child(1), 5);
        assert_eq!(lv.parent(4), Some(1));
        let folded = [1].into_iter().collect();
        let hidden = lv.hidden(&folded, 9);
        assert_eq!(
            hidden,
            [false, false, true, true, true, true, false, false, false]
        );
    }

    #[test]
    fn indentation() {
        let doc = Document::from_bytes(b"def f():\n    a\n\n    b\n\nx = 1\n");
        let lv = levels(&doc, nex_core::lang::by_name("python").unwrap(), None);
        assert!(lv.is_header(0));
        assert_eq!(lv.last_child(0), 3);
        assert!(!lv.is_header(1));
    }

    #[test]
    fn tags() {
        let doc = Document::from_bytes(b"<a>\n  <b/>\n  <c>\n  </c>\n</a>\n");
        let lv = levels(&doc, nex_core::lang::by_name("xml").unwrap(), None);
        assert!(lv.is_header(0) && lv.is_header(2) && !lv.is_header(1));
        assert_eq!(lv.last_child(0), 4);
        assert_eq!(lv.last_child(2), 3);
    }
}
