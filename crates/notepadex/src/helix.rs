//! Helix mode (Preferences > Keymap > Enable Helix mode): selection-first
//! modal editing as the Helix editor does it. A motion selects (`w` the
//! next word, `x` the line) and an action works on the selection (`d`,
//! `c`, `y`, `p`...). Several selections are several cursors: `C` adds
//! one below, `s` selects the matches of a pattern inside the selections
//! and Insert mode types at all of them.
//!
//! Like Vim mode (vim.rs) the engine ([`Helix`]) works on a [`Document`]
//! alone, so it is the same on every platform and in the web app, and
//! [`frame`] gives it the keys of the focused editor before the shortcuts
//! see them. The space, goto (`g`), match (`m`) and view (`z`) modes show
//! their keys in the which-key popup (which_key.rs).

use crate::vim::{Effects, Env, VKey};
use nex_core::{Document, Selection};
use VKey::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    Select,
}

/// A table of the which-key popup: key, what it does.
pub type Hints = &'static [(&'static str, &'static str)];

/// The Helix engine.
#[derive(Default)]
pub struct Helix {
    pub mode: Mode,
    /// The keys of a command being typed (`g`, `mi`, space...).
    pending: Vec<VKey>,
    count: Option<usize>,
    /// The prompt being typed: `:` command, `/` `?` search, `s` select,
    /// `S` split, `K` keep, `k` remove (Alt+K); and its text.
    pub prompt: Option<(char, String)>,
    /// The yank register: one text per selection, in document order.
    reg: Vec<String>,
    last_search: Option<String>,
    last_find: Option<(char, char)>,
    /// The column `j` and `k` keep.
    desired: Option<usize>,
    /// The unnamed register is the system clipboard.
    pub use_clipboard: bool,
    last_copied: Option<String>,
}

impl Helix {
    pub fn new() -> Self {
        Helix::default()
    }

    /// The mode for the conditions of shortcuts (shortcuts/when.rs).
    pub fn context(&self) -> &'static str {
        if self.prompt.is_some() {
            return "command";
        }
        if !self.pending.is_empty() {
            return "waiting";
        }
        match self.mode {
            Mode::Normal => "helix_normal",
            Mode::Insert => "insert",
            Mode::Select => "helix_select",
        }
    }

    /// The mode for the status bar ("NOR", "INS", "SEL"), the prompt and
    /// the keys being typed.
    pub fn status(&self) -> String {
        if let Some((c, text)) = &self.prompt {
            let label = match c {
                's' => "select:".to_string(),
                'S' => "split:".to_string(),
                'K' => "keep:".to_string(),
                'k' => "remove:".to_string(),
                c => c.to_string(),
            };
            return format!("{label}{text}");
        }
        let mut s = match self.mode {
            Mode::Normal => "NOR",
            Mode::Insert => "INS",
            Mode::Select => "SEL",
        }
        .to_string();
        if self.count.is_some() || !self.pending.is_empty() {
            s.push_str("  ");
            if let Some(n) = self.count {
                s.push_str(&n.to_string());
            }
            for k in &self.pending {
                s.push_str(&key_text(*k));
            }
        }
        s
    }

    /// Whether the caret is a block (Normal, Select) rather than a bar.
    pub fn block_caret(&self) -> bool {
        self.mode != Mode::Insert && self.prompt.is_none()
    }

    /// Back to Normal mode, forgetting a command being typed.
    pub fn reset(&mut self) {
        self.mode = Mode::Normal;
        self.pending.clear();
        self.count = None;
        self.prompt = None;
    }

    /// Whether the engine wants this Ctrl key (`ctrl_keys`: Preferences >
    /// Keymap > "Let Vim and Helix use Ctrl keys").
    pub fn wants_ctrl(&self, c: char, ctrl_keys: bool) -> bool {
        if c == '[' {
            return true;
        }
        if self.prompt.is_some() {
            return matches!(c, 'u' | 'w' | 'h' | 'c');
        }
        if self.mode == Mode::Insert || !ctrl_keys {
            return false;
        }
        matches!(c, 'u' | 'd' | 'b' | 'f' | 'o' | 'i')
    }

    /// The which-key popup's table for the command being typed.
    pub fn hints(&self) -> Option<(&'static str, Hints)> {
        if self.prompt.is_some() || self.mode == Mode::Insert {
            return None;
        }
        match self.pending.as_slice() {
            [Char('g')] => Some(("Goto", GOTO)),
            [Char(' ')] => Some(("Space", SPACE)),
            [Char('m')] => Some(("Match", MATCH)),
            [Char('m'), Char('i' | 'a')] => Some(("Text object", OBJECTS)),
            [Char('m'), Char('s' | 'd')] | [Char('m'), Char('r'), ..] => {
                Some(("Surround", SURROUND))
            }
            [Char('z')] => Some(("View", VIEW)),
            _ => None,
        }
    }

    /// Feeds one key; `alt`: Alt was down. Returns whether the key was
    /// used; a key not used goes on to the editor (Insert mode's text).
    pub fn feed(
        &mut self,
        doc: &mut Document,
        key: VKey,
        alt: bool,
        env: &Env,
        fx: &mut Effects,
    ) -> bool {
        if self.prompt.is_some() {
            self.prompt_key(doc, key, fx);
            return true;
        }
        if self.mode == Mode::Insert {
            if matches!(key, Esc | Ctrl('[') | Ctrl('c')) {
                self.mode = Mode::Normal;
                fx.dismiss = true;
                fx.moved = true;
                return true;
            }
            return false;
        }
        if key == Esc || key == Ctrl('[') {
            if self.pending.is_empty() && self.count.is_none() {
                self.mode = Mode::Normal;
            }
            self.pending.clear();
            self.count = None;
            return true;
        }
        if !self.pending.is_empty() {
            self.pending.push(key);
            let keys = self.pending.clone();
            if self.prefixed(doc, &keys, env, fx) {
                self.pending.clear();
                self.count = None;
            }
            return true;
        }
        if let Char(c @ '0'..='9') = key {
            if !alt && (c != '0' || self.count.is_some()) {
                let d = c as usize - '0' as usize;
                self.count = Some(self.count.unwrap_or(0).saturating_mul(10).saturating_add(d));
                return true;
            }
        }
        let before = doc.revision();
        self.command(doc, key, alt, env, fx);
        if doc.revision() != before {
            fx.moved = true;
        }
        if self.pending.is_empty() {
            self.count = None;
        }
        true
    }

    fn n(&self) -> usize {
        self.count.unwrap_or(1).max(1)
    }

    fn extend(&self) -> bool {
        self.mode == Mode::Select
    }

    /// A command of one key.
    fn command(&mut self, doc: &mut Document, key: VKey, alt: bool, env: &Env, fx: &mut Effects) {
        let n = self.n();
        let ext = self.extend();
        fx.moved = true;
        if !matches!(key, Char('j' | 'k') | Down | Up) {
            self.desired = None;
        }
        match (key, alt) {
            (Char('h'), false) | (Left, _) => move_chars(doc, n, false, ext),
            (Char('l'), false) | (Right, _) => move_chars(doc, n, true, ext),
            (Char('j'), false) | (Down, _) => self.move_lines(doc, n as isize, ext),
            (Char('k'), false) | (Up, _) => self.move_lines(doc, -(n as isize), ext),
            (Home, _) => goto_in_line(doc, LinePlace::Start, ext),
            (End, _) => goto_in_line(doc, LinePlace::End, ext),
            (PageDown, _) | (Ctrl('f'), _) => self.move_lines(doc, env.page_rows as isize, ext),
            (PageUp, _) | (Ctrl('b'), _) => self.move_lines(doc, -(env.page_rows as isize), ext),
            (Ctrl('d'), _) => self.move_lines(doc, (env.page_rows / 2).max(1) as isize, ext),
            (Ctrl('u'), _) => self.move_lines(doc, -((env.page_rows / 2).max(1) as isize), ext),
            (Ctrl('o'), _) => fx.commands.push(crate::navigation::CMD_GO_BACK),
            (Ctrl('i'), _) => fx.commands.push(crate::navigation::CMD_GO_FORWARD),
            (Char(c @ ('w' | 'W' | 'b' | 'B' | 'e' | 'E')), false) => {
                word_motion(doc, c, n, ext);
            }
            (Char('x'), false) => select_lines(doc, n),
            (Char('X'), false) => {
                map_sels(doc, |d, s| {
                    let (a, b) = span(d, s);
                    let l1 = d.line_of(a);
                    let l2 = d.line_of(b.saturating_sub(1).max(a));
                    Selection {
                        anchor: d.line_start(l1),
                        caret: d.line_full_end(l2),
                    }
                });
            }
            (Char('%'), false) => doc.select_all(),
            (Char(';'), false) => map_sels(doc, |d, s| cursor(head(d, s))),
            (Char(';'), true) => map_sels(doc, |d, s| make(d, head(d, s), tail(d, s))),
            (Char(':'), true) => map_sels(doc, |d, s| {
                let (t, h) = (tail(d, s), head(d, s));
                if h < t {
                    make(d, h, t)
                } else {
                    s
                }
            }),
            (Char(','), false) => doc.clear_extra_selections(),
            (Char(','), true) => {
                doc.drop_main_selection();
            }
            (Char('C'), false) => copy_selection(doc, n, true),
            (Char('C'), true) => copy_selection(doc, n, false),
            (Char('s'), true) => split_lines(doc),
            (Char('v'), false) => {
                self.mode = if ext { Mode::Normal } else { Mode::Select };
            }
            (Char('G'), false) => {
                let line = self.count.map(|c| c - 1).unwrap_or(doc.len_lines() - 1);
                goto_line(doc, line, ext);
            }
            // actions
            (Char('d'), _) | (Delete, false) => {
                if !env.read_only {
                    if !alt {
                        self.yank(doc, fx);
                    }
                    delete_spans(doc);
                }
            }
            (Char('c'), _) => {
                if !env.read_only {
                    if !alt {
                        self.yank(doc, fx);
                    }
                    delete_spans(doc);
                    self.mode = Mode::Insert;
                }
            }
            (Char('y'), false) => {
                self.yank(doc, fx);
                let count = doc.selections().len();
                fx.message = Some(if count == 1 {
                    "yanked 1 selection".into()
                } else {
                    crate::said!("yanked {count} selections")
                });
                fx.moved = false;
            }
            (Char(c @ ('p' | 'P' | 'R')), false) => {
                if !env.read_only {
                    self.take_clipboard(env);
                    let reg = self.reg.clone();
                    for _ in 0..n.min(100) {
                        paste(doc, &reg, c);
                    }
                }
            }
            (Char(c @ ('i' | 'a' | 'I' | 'A')), false) => {
                map_sels(doc, |d, s| {
                    let (a, b) = span(d, s);
                    match c {
                        'i' => cursor(a),
                        'a' => cursor(b),
                        'I' => cursor(first_non_blank(d, d.line_of(head(d, s)))),
                        _ => cursor(d.line_end(d.line_of(head(d, s)))),
                    }
                });
                if !env.read_only {
                    self.mode = Mode::Insert;
                }
            }
            (Char(c @ ('o' | 'O')), false) => {
                if !env.read_only {
                    open_line(doc, c == 'o');
                    self.mode = Mode::Insert;
                }
            }
            (Char('u'), false) => {
                if doc.undo() {
                    collapse(doc);
                }
            }
            (Char('U'), false) => {
                if doc.redo() {
                    collapse(doc);
                }
            }
            (Char('~'), false) if !env.read_only => case_spans(doc, Case::Toggle),
            (Char('`'), false) if !env.read_only => case_spans(doc, Case::Lower),
            (Char('`'), true) if !env.read_only => case_spans(doc, Case::Upper),
            (Char(c @ ('>' | '<')), false) if !env.read_only => {
                for _ in 0..n.min(50) {
                    indent_spans(doc, c == '>', env);
                }
            }
            (Char('J'), false) if !env.read_only => join_lines(doc),
            (Char('*'), false) => {
                let t = doc.slice(span(doc, doc.sel).0, span(doc, doc.sel).1);
                if !t.is_empty() {
                    let pat = fancy_regex::escape(&t).into_owned();
                    fx.message = Some(format!("register '/' set to '{pat}'"));
                    self.last_search = Some(pat);
                }
                fx.moved = false;
            }
            (Char(c @ ('n' | 'N')), false) => {
                if let Some(pat) = self.last_search.clone() {
                    for _ in 0..n {
                        self.search(doc, &pat, c == 'n', ext, fx);
                    }
                }
            }
            (Char(c @ ('/' | '?' | ':' | 's' | 'S' | 'K')), false) => {
                self.prompt = Some((c, String::new()));
                fx.moved = false;
            }
            (Char('K'), true) => {
                self.prompt = Some(('k', String::new()));
                fx.moved = false;
            }
            (Char('.'), true) => {
                if let Some((kind, c)) = self.last_find {
                    for _ in 0..n {
                        find_char(doc, kind, c, ext);
                    }
                }
            }
            (Char(c @ ('g' | 'm' | ' ' | 'z' | 'f' | 't' | 'F' | 'T' | 'r')), false) => {
                self.pending.push(Char(c));
                fx.moved = false;
            }
            _ => fx.moved = false,
        }
    }

    /// The second (or later) key of `g`, `m`, space, `z`, `f`...: true
    /// when the command is complete (done or not valid).
    fn prefixed(&mut self, doc: &mut Document, keys: &[VKey], env: &Env, fx: &mut Effects) -> bool {
        let ext = self.extend();
        let n = self.n();
        let Some(&Char(first)) = keys.first() else {
            return true;
        };
        let second = keys.get(1).copied();
        let ro = env.read_only;
        let before = doc.revision();
        fx.moved = true;
        let done = match (first, second) {
            ('f' | 't' | 'F' | 'T', Some(Char(c))) => {
                self.last_find = Some((first, c));
                for _ in 0..n {
                    find_char(doc, first, c, ext);
                }
                true
            }
            ('r', Some(Char(c))) => {
                if !ro {
                    replace_chars(doc, c);
                }
                true
            }
            ('r', Some(Enter)) => {
                if !ro {
                    let eol = doc.eol.as_str().to_string();
                    replace_with(doc, |_| eol.clone());
                }
                true
            }
            ('g', Some(Char(c))) => {
                self.goto(doc, c, ext, fx);
                true
            }
            ('z', Some(Char(c))) => {
                let line = doc.line_of(head(doc, doc.sel));
                let rows = env.page_rows.max(1);
                fx.scroll_top = match c {
                    'z' | 'c' => Some(line.saturating_sub(rows / 2)),
                    't' => Some(line),
                    'b' => Some(line.saturating_sub(rows.saturating_sub(1))),
                    _ => None,
                };
                fx.moved = false;
                true
            }
            (' ', Some(Char(c))) => {
                self.space(doc, c, env, fx);
                true
            }
            ('m', Some(Char('m'))) => {
                map_sels(doc, |d, s| {
                    let h = head(d, s);
                    match d.matching_brace(h) {
                        Some(m) if ext => make(d, tail(d, s), m),
                        Some(m) => cursor(m),
                        None => s,
                    }
                });
                true
            }
            ('m', Some(Char('i' | 'a'))) => match keys.get(2) {
                None => false,
                Some(&Char(c)) => {
                    let inner = second == Some(Char('i'));
                    select_object(doc, c, inner, n);
                    true
                }
                Some(_) => true,
            },
            ('m', Some(Char('s'))) => match keys.get(2) {
                None => false,
                Some(&Char(c)) => {
                    if !ro {
                        surround_add(doc, c);
                    }
                    true
                }
                Some(_) => true,
            },
            ('m', Some(Char('d'))) => match keys.get(2) {
                None => false,
                Some(&Char(c)) => {
                    if !ro {
                        surround_replace(doc, c, None);
                    }
                    true
                }
                Some(_) => true,
            },
            ('m', Some(Char('r'))) => match (keys.get(2), keys.get(3)) {
                (None, _) | (Some(Char(_)), None) => false,
                (Some(&Char(from)), Some(&Char(to))) => {
                    if !ro {
                        surround_replace(doc, from, Some(to));
                    }
                    true
                }
                _ => true,
            },
            _ => true,
        };
        if doc.revision() != before {
            fx.moved = true;
        }
        if !done {
            fx.moved = false;
        }
        done
    }

    fn goto(&mut self, doc: &mut Document, c: char, ext: bool, fx: &mut Effects) {
        use crate::lsp::*;
        use crate::resources::cmd;
        match c {
            'g' => goto_line(doc, self.count.map(|c| c - 1).unwrap_or(0), ext),
            'e' => goto_line(doc, doc.len_lines() - 1, ext),
            'h' => goto_in_line(doc, LinePlace::Start, ext),
            'l' => goto_in_line(doc, LinePlace::End, ext),
            's' => goto_in_line(doc, LinePlace::FirstNonBlank, ext),
            'd' => fx.commands.push(CMD_LSP_DEFINITION),
            'D' => fx.commands.push(CMD_LSP_DECLARATION),
            'y' => fx.commands.push(CMD_LSP_TYPE_DEFINITION),
            'i' => fx.commands.push(CMD_LSP_IMPLEMENTATION),
            'r' => fx.commands.push(CMD_LSP_REFERENCES),
            'n' => fx.commands.push(cmd::IDM_VIEW_TAB_NEXT),
            'p' => fx.commands.push(cmd::IDM_VIEW_TAB_PREV),
            'a' => fx.commands.push(crate::navigation::CMD_GO_BACK),
            _ => fx.moved = false,
        }
    }

    fn space(&mut self, doc: &mut Document, c: char, env: &Env, fx: &mut Effects) {
        use crate::lsp::*;
        use crate::resources::cmd;
        fx.moved = false;
        let id = match c {
            'f' => crate::file_finder::CMD_GO_TO_FILE,
            'b' => cmd::IDM_WINDOW_WINDOWS,
            's' => CMD_LSP_DOCUMENT_SYMBOLS,
            'S' => CMD_LSP_WORKSPACE_SYMBOLS,
            'd' => CMD_LSP_PROBLEMS,
            'r' => CMD_LSP_RENAME,
            'a' => CMD_LSP_CODE_ACTIONS,
            '/' => cmd::IDM_SEARCH_FINDINFILES,
            'c' => cmd::IDM_EDIT_BLOCK_COMMENT,
            'e' => cmd::IDM_VIEW_FILEBROWSER,
            'g' => crate::git::CMD_GIT_PANEL,
            't' => crate::terminal::CMD_TERMINAL,
            '?' => crate::keymap::CMD_COMMAND_PALETTE,
            'y' => {
                let text = self.selections_text(doc);
                fx.copy = Some(text.clone());
                self.last_copied = Some(text);
                fx.message = Some("yanked to the clipboard".into());
                return;
            }
            'p' | 'P' | 'R' => {
                if env.read_only {
                    return;
                }
                if let Some(t) = &env.clipboard {
                    let reg = vec![norm(t)];
                    paste(doc, &reg, c);
                    fx.moved = true;
                }
                return;
            }
            _ => return,
        };
        fx.commands.push(id);
    }

    /// The text of every selection (a cursor: its character), in order.
    fn spans_text(&self, doc: &Document) -> Vec<String> {
        doc.selections_in_order()
            .iter()
            .map(|s| {
                let (a, b) = span(doc, *s);
                norm(&doc.slice(a, b))
            })
            .collect()
    }

    fn selections_text(&self, doc: &Document) -> String {
        self.spans_text(doc)
            .join("\n")
            .replace('\n', doc.eol.as_str())
    }

    fn yank(&mut self, doc: &Document, fx: &mut Effects) {
        self.reg = self.spans_text(doc);
        if self.use_clipboard {
            let text = self.selections_text(doc);
            fx.copy = Some(text.clone());
            self.last_copied = Some(text);
        }
    }

    /// The clipboard, when it holds text yanked elsewhere.
    fn take_clipboard(&mut self, env: &Env) {
        if !self.use_clipboard {
            return;
        }
        if let Some(c) = &env.clipboard {
            if self.last_copied.as_ref() != Some(c) {
                self.reg = vec![norm(c)];
                self.last_copied = Some(c.clone());
            }
        }
    }

    fn move_lines(&mut self, doc: &mut Document, by: isize, ext: bool) {
        let desired = self.desired;
        let mut main_col = None;
        map_sels(doc, |d, s| {
            let h = head(d, s);
            let line = d.line_of(h);
            let col = desired.unwrap_or(h - d.line_start(line));
            main_col.get_or_insert(col);
            let last = d.len_lines() as isize - 1;
            let to = (line as isize + by).clamp(0, last) as usize;
            let p = (d.line_start(to) + col).min(d.line_end(to));
            if ext {
                make(d, tail(d, s), p)
            } else {
                cursor(p)
            }
        });
        if self.desired.is_none() {
            let h = head(doc, doc.sel);
            self.desired = Some(h - doc.line_start(doc.line_of(h)));
        }
    }

    fn search(&mut self, doc: &mut Document, pat: &str, fwd: bool, ext: bool, fx: &mut Effects) {
        let Some(re) = regex(pat) else {
            fx.message = Some(crate::said!("invalid regex: {pat}"));
            return;
        };
        let text = doc.text();
        let from = if fwd {
            span(doc, doc.sel).1
        } else {
            span(doc, doc.sel).0
        };
        let matches = find_all(&text, &re);
        if matches.is_empty() {
            fx.message = Some(format!("no match for '{pat}'"));
            return;
        }
        let found = if fwd {
            matches
                .iter()
                .find(|m| m.0 >= from && m.1 > m.0)
                .or_else(|| {
                    fx.message =
                        Some(crate::native_lang::ui("wrapped around document").into_owned());
                    matches.first()
                })
        } else {
            matches.iter().rev().find(|m| m.0 < from).or_else(|| {
                fx.message = Some(crate::native_lang::ui("wrapped around document").into_owned());
                matches.last()
            })
        };
        let Some(&(a, b)) = found else {
            return;
        };
        let sel = Selection {
            anchor: a,
            caret: b,
        };
        if ext {
            let mut others = doc.extra.clone();
            others.push(doc.sel);
            doc.set_selections(sel, others);
        } else {
            doc.set_selections(sel, Vec::new());
        }
    }

    // ----- the prompt ----------------------------------------------------------

    fn prompt_key(&mut self, doc: &mut Document, key: VKey, fx: &mut Effects) {
        let Some((kind, mut text)) = self.prompt.take() else {
            return;
        };
        match key {
            Esc | Ctrl('[') | Ctrl('c') => return,
            Backspace | Ctrl('h') => {
                if text.pop().is_none() {
                    return;
                }
            }
            Ctrl('u') => text.clear(),
            Ctrl('w') => {
                let t = text.trim_end_matches(|c: char| !c.is_alphanumeric());
                let t = t.trim_end_matches(|c: char| c.is_alphanumeric());
                text = t.to_string();
            }
            Enter => {
                self.run_prompt(doc, kind, &text, fx);
                return;
            }
            Char(c) => text.push(c),
            Tab => text.push('\t'),
            _ => {}
        }
        self.prompt = Some((kind, text));
    }

    /// Pasted text goes into the prompt.
    pub fn prompt_paste(&mut self, t: &str) {
        if let Some((_, text)) = &mut self.prompt {
            text.push_str(t.lines().next().unwrap_or(""));
        }
    }

    fn run_prompt(&mut self, doc: &mut Document, kind: char, text: &str, fx: &mut Effects) {
        fx.moved = true;
        match kind {
            ':' => {
                if let Some(ex) = ex_command(text) {
                    fx.ex.push(ex);
                } else if let Ok(line) = text.trim().parse::<usize>() {
                    goto_line(doc, line.saturating_sub(1), self.extend());
                } else if !text.trim().is_empty() {
                    fx.message = Some(format!("no such command: '{}'", text.trim()));
                }
            }
            '/' | '?' => {
                let pat = if text.is_empty() {
                    match self.last_search.clone() {
                        Some(p) => p,
                        None => return,
                    }
                } else {
                    text.to_string()
                };
                self.last_search = Some(pat.clone());
                let ext = self.extend();
                self.search(doc, &pat, kind == '/', ext, fx);
            }
            's' | 'S' | 'K' | 'k' => {
                if text.is_empty() {
                    return;
                }
                let Some(re) = regex(text) else {
                    fx.message = Some(crate::said!("invalid regex: {text}"));
                    return;
                };
                if !select_regex(doc, &re, kind) {
                    fx.message =
                        Some(crate::native_lang::ui("no selections remaining").into_owned());
                }
            }
            _ => {}
        }
    }
}

// ----- selections ------------------------------------------------------------

/// The character a selection's head stands on (the last selected one of a
/// forward selection).
fn head(doc: &Document, s: Selection) -> usize {
    if s.caret > s.anchor {
        doc.prev_pos(s.caret)
    } else {
        s.caret
    }
}

/// The other end of a selection, as a character.
fn tail(doc: &Document, s: Selection) -> usize {
    if s.anchor > s.caret {
        doc.prev_pos(s.anchor)
    } else {
        s.anchor
    }
}

fn cursor(p: usize) -> Selection {
    Selection {
        anchor: p,
        caret: p,
    }
}

/// The selection from character `anchor` to character `head`, both in it.
fn make(doc: &Document, anchor: usize, head: usize) -> Selection {
    if anchor == head {
        cursor(head)
    } else if head > anchor {
        Selection {
            anchor,
            caret: doc.next_pos(head),
        }
    } else {
        Selection {
            anchor: doc.next_pos(anchor),
            caret: head,
        }
    }
}

/// The characters a selection covers: a cursor covers the one under it.
fn span(doc: &Document, s: Selection) -> (usize, usize) {
    if s.is_empty() {
        (s.caret, doc.next_pos(s.caret))
    } else {
        (s.start(), s.end())
    }
}

/// Changes every selection with `f`.
fn map_sels(doc: &mut Document, mut f: impl FnMut(&Document, Selection) -> Selection) {
    let main = f(doc, doc.sel);
    let others: Vec<Selection> = doc.extra.clone().into_iter().map(|s| f(doc, s)).collect();
    doc.set_selections(main, others);
}

/// Every selection a cursor at its caret.
fn collapse(doc: &mut Document) {
    map_sels(doc, |_, s| cursor(s.caret));
}

/// 0 blank, 1 word, 2 punctuation, 3 line break (WORDs: 1 for every
/// other character).
fn class(c: char, big: bool) -> u8 {
    if c == '\n' || c == '\r' || c == '\0' {
        3
    } else if c.is_whitespace() {
        0
    } else if big || c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

fn move_chars(doc: &mut Document, n: usize, right: bool, ext: bool) {
    map_sels(doc, |d, s| {
        let mut h = head(d, s);
        for _ in 0..n {
            let line = d.line_of(h);
            h = if right {
                if h < d.line_end(line) {
                    d.next_pos(h)
                } else if line + 1 < d.len_lines() {
                    d.line_start(line + 1)
                } else {
                    h
                }
            } else {
                d.prev_pos(h)
            };
        }
        if ext {
            make(d, tail(d, s), h)
        } else {
            cursor(h)
        }
    });
}

/// `w`, `b`, `e` and their WORD forms: the next word as a new selection
/// (Select mode: the head moves to it).
fn word_motion(doc: &mut Document, c: char, n: usize, ext: bool) {
    let big = c.is_uppercase();
    let fwd = !matches!(c, 'b' | 'B');
    let to_end = matches!(c, 'e' | 'E');
    map_sels(doc, |d, s| {
        let len = d.len_chars();
        let cls = |p: usize| class(d.char_at(p), big);
        let mut anchor = tail(d, s);
        let mut h = head(d, s);
        for _ in 0..n {
            let mut p = h;
            if fwd {
                if p + 1 < len && cls(p) != cls(p + 1) {
                    p += 1;
                }
                while p < len && cls(p) == 3 {
                    p += 1;
                }
                let start = p;
                if to_end {
                    while p < len && cls(p) == 0 {
                        p += 1;
                    }
                    let k = cls(p);
                    while p < len && cls(p) == k && k != 3 {
                        p += 1;
                    }
                } else {
                    let k = cls(p);
                    while p < len && cls(p) == k && k != 3 {
                        p += 1;
                    }
                    while p < len && cls(p) == 0 {
                        p += 1;
                    }
                }
                if p == start {
                    break;
                }
                anchor = start;
                h = p - 1;
            } else {
                if p > 0 && cls(p) != cls(p - 1) {
                    p -= 1;
                }
                let start = p;
                while p > 0 && matches!(cls(p), 0 | 3) {
                    p -= 1;
                }
                let k = cls(p);
                while p > 0 && cls(p - 1) == k {
                    p -= 1;
                }
                if p == start && start == h {
                    break;
                }
                anchor = start;
                h = p;
            }
        }
        if ext {
            make(d, tail(d, s), h)
        } else {
            make(d, anchor, h)
        }
    });
}

/// `x`: the lines of each selection; again, one line more.
fn select_lines(doc: &mut Document, n: usize) {
    map_sels(doc, |d, s| {
        let (a, b) = span(d, s);
        let l1 = d.line_of(a);
        let mut l2 = d.line_of(b.saturating_sub(1).max(a));
        let whole = !s.is_empty() && a == d.line_start(l1) && b == d.line_full_end(l2);
        let more = if whole { n } else { n - 1 };
        l2 = (l2 + more).min(d.len_lines() - 1);
        Selection {
            anchor: d.line_start(l1),
            caret: d.line_full_end(l2),
        }
    });
}

#[derive(Clone, Copy)]
enum LinePlace {
    Start,
    End,
    FirstNonBlank,
}

fn first_non_blank(doc: &Document, line: usize) -> usize {
    let s = doc.line_start(line);
    let n = doc
        .line_text(line)
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .count();
    (s + n).min(doc.line_end(line))
}

fn goto_in_line(doc: &mut Document, place: LinePlace, ext: bool) {
    map_sels(doc, |d, s| {
        let line = d.line_of(head(d, s));
        let p = match place {
            LinePlace::Start => d.line_start(line),
            LinePlace::End => {
                let e = d.line_end(line);
                if e > d.line_start(line) {
                    d.prev_pos(e)
                } else {
                    e
                }
            }
            LinePlace::FirstNonBlank => first_non_blank(d, line),
        };
        if ext {
            make(d, tail(d, s), p)
        } else {
            cursor(p)
        }
    });
}

fn goto_line(doc: &mut Document, line: usize, ext: bool) {
    let line = line.min(doc.len_lines() - 1);
    let p = first_non_blank(doc, line);
    if ext {
        let s = doc.sel;
        let t = tail(doc, s);
        doc.set_selections(make(doc, t, p), Vec::new());
    } else {
        doc.set_selections(cursor(p), Vec::new());
    }
}

/// `f`, `t`, `F`, `T`: to the next (previous) `c`, on any line.
fn find_char(doc: &mut Document, kind: char, c: char, ext: bool) {
    map_sels(doc, |d, s| {
        let h = head(d, s);
        let len = d.len_chars();
        let fwd = kind.is_lowercase();
        let till = kind == 't' || kind == 'T';
        let mut p = h;
        let found = if fwd {
            // `t` right before a `c` moves on to the next one
            p += if till { 2 } else { 1 };
            while p < len && d.char_at(p) != c {
                p += 1;
            }
            (p < len).then(|| if till { p - 1 } else { p })
        } else {
            let skip = if till { 2 } else { 1 };
            if p < skip {
                None
            } else {
                p -= skip;
                loop {
                    if d.char_at(p) == c {
                        break Some(if till { p + 1 } else { p });
                    }
                    if p == 0 {
                        break None;
                    }
                    p -= 1;
                }
            }
        };
        match found {
            Some(to) if ext => make(d, tail(d, s), to),
            Some(to) => make(d, h, to),
            None => s,
        }
    });
}

/// `C` (Alt+C): a cursor or selection like the main one on the next
/// (previous) line.
fn copy_selection(doc: &mut Document, n: usize, below: bool) {
    for _ in 0..n {
        let s = doc.sel;
        let (t, h) = (tail(doc, s), head(doc, s));
        let (lt, lh) = (doc.line_of(t), doc.line_of(h));
        let (ct, ch) = (t - doc.line_start(lt), h - doc.line_start(lh));
        let last = doc.len_lines() - 1;
        let shift = lh.max(lt) - lh.min(lt) + 1;
        let (nt, nh) = if below {
            if lt.max(lh) + shift > last {
                return;
            }
            (lt + shift, lh + shift)
        } else {
            if lt.min(lh) < shift {
                return;
            }
            (lt - shift, lh - shift)
        };
        let pt = (doc.line_start(nt) + ct).min(doc.line_end(nt));
        let ph = (doc.line_start(nh) + ch).min(doc.line_end(nh));
        let sel = make(doc, pt, ph);
        doc.add_selection(sel);
    }
}

/// Alt+S: each selection split into its lines.
fn split_lines(doc: &mut Document) {
    let mut out = Vec::new();
    for s in doc.selections_in_order() {
        let (a, b) = span(doc, s);
        let (l1, l2) = (doc.line_of(a), doc.line_of(b.saturating_sub(1).max(a)));
        if l1 == l2 {
            out.push(s);
            continue;
        }
        for l in l1..=l2 {
            let x = if l == l1 { a } else { doc.line_start(l) };
            let y = if l == l2 { b } else { doc.line_end(l) };
            if y > x {
                out.push(Selection {
                    anchor: x,
                    caret: y,
                });
            }
        }
    }
    set_all(doc, out);
}

/// Replaces every selection; the last one becomes the main one.
fn set_all(doc: &mut Document, mut sels: Vec<Selection>) {
    if let Some(main) = sels.pop() {
        doc.set_selections(main, sels);
    }
}

/// `s`, `S`, `K` and Alt+K (`k`) with pattern `re`. Returns false when no
/// selection would be left (the selections then stay as they were).
fn select_regex(doc: &mut Document, re: &fancy_regex::Regex, kind: char) -> bool {
    let mut out = Vec::new();
    for s in doc.selections_in_order() {
        let (a, b) = span(doc, s);
        let text = doc.slice(a, b);
        match kind {
            'K' | 'k' => {
                let hit = re.is_match(&text).unwrap_or(false);
                if hit == (kind == 'K') {
                    out.push(s);
                }
            }
            _ => {
                let found = find_all(&text, re);
                if kind == 's' {
                    out.extend(found.iter().filter(|m| m.1 > m.0).map(|m| Selection {
                        anchor: a + m.0,
                        caret: a + m.1,
                    }));
                } else {
                    let mut at = 0;
                    let total = b - a;
                    for m in found.iter().filter(|m| m.1 > m.0) {
                        if m.0 > at {
                            out.push(Selection {
                                anchor: a + at,
                                caret: a + m.0,
                            });
                        }
                        at = m.1;
                    }
                    if total > at {
                        out.push(Selection {
                            anchor: a + at,
                            caret: b,
                        });
                    }
                }
            }
        }
    }
    if out.is_empty() {
        return false;
    }
    set_all(doc, out);
    true
}

/// The matches of `re` in `text`, as char ranges.
fn find_all(text: &str, re: &fancy_regex::Regex) -> Vec<(usize, usize)> {
    let mut bytes = Vec::new();
    for m in re.find_iter(text).flatten() {
        bytes.push((m.start(), m.end()));
    }
    // byte offsets to chars, in one pass
    let mut out = Vec::with_capacity(bytes.len());
    let (mut chars, mut last) = (0usize, 0usize);
    let mut to_char = |b: usize| {
        chars += text[last..b].chars().count();
        last = b;
        chars
    };
    for (s, e) in bytes {
        let a = to_char(s);
        let b = to_char(e);
        out.push((a, b));
    }
    out
}

/// Case-insensitive unless the pattern has a capital (smart case), and
/// `^` `$` at every line.
fn regex(pat: &str) -> Option<fancy_regex::Regex> {
    let icase = !pat.chars().any(|c| c.is_uppercase());
    let src = if icase {
        format!("(?im){pat}")
    } else {
        format!("(?m){pat}")
    };
    fancy_regex::Regex::new(&src).ok()
}

// ----- edits -----------------------------------------------------------------

fn norm(t: &str) -> String {
    t.replace("\r\n", "\n").replace('\r', "\n")
}

/// Deletes what every selection covers.
fn delete_spans(doc: &mut Document) {
    doc.for_each_selection(|d| {
        let (a, b) = span(d, d.sel);
        d.replace_range(a, b, "");
        d.sel = cursor(a.min(d.len_chars()));
    });
}

/// Replaces what every selection covers with `f(text)`, selecting the
/// result.
fn replace_with(doc: &mut Document, mut f: impl FnMut(&str) -> String) {
    doc.for_each_selection(|d| {
        let (a, b) = span(d, d.sel);
        let new = f(&d.slice(a, b));
        let n = new.chars().count();
        d.replace_range(a, b, &new);
        d.sel = if n == 0 {
            cursor(a)
        } else {
            Selection {
                anchor: a,
                caret: a + n,
            }
        };
    });
}

/// `p` (after), `P` (before), `R` (in place of the selection): each
/// selection gets its own text when there are as many as selections.
fn paste(doc: &mut Document, reg: &[String], kind: char) {
    if reg.is_empty() {
        return;
    }
    let count = doc.selections().len();
    let eol = doc.eol.as_str().to_string();
    let texts: Vec<String> = if reg.len() == count {
        reg.iter().map(|t| t.replace('\n', &eol)).collect()
    } else {
        vec![reg.join("\n").replace('\n', &eol); count]
    };
    // for_each_selection goes from the last selection to the first
    let mut i = count;
    doc.for_each_selection(|d| {
        i -= 1;
        let text = &texts[i.min(texts.len() - 1)];
        let (a, b) = span(d, d.sel);
        let n = text.chars().count();
        let at = match kind {
            'P' => a,
            'R' => {
                d.replace_range(a, b, "");
                a
            }
            // a whole line goes on the next line
            _ if text.ends_with(&eol) && !d.slice(a, b).ends_with(&eol) => {
                d.line_full_end(d.line_of(b.saturating_sub(1).max(a)))
            }
            _ => b.min(d.len_chars()),
        };
        d.replace_range(at, at, text);
        d.sel = if n == 0 {
            cursor(at)
        } else {
            Selection {
                anchor: at,
                caret: at + n,
            }
        };
    });
}

fn open_line(doc: &mut Document, below: bool) {
    let eol = doc.eol.as_str().to_string();
    doc.for_each_selection(|d| {
        let (a, b) = span(d, d.sel);
        let line = if below {
            d.line_of(b.saturating_sub(1).max(a))
        } else {
            d.line_of(a)
        };
        let indent: String = d
            .line_text(line)
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        if below {
            let e = d.line_end(line);
            d.replace_range(e, e, &format!("{eol}{indent}"));
            d.sel = cursor(e + eol.chars().count() + indent.chars().count());
        } else {
            let s = d.line_start(line);
            d.replace_range(s, s, &format!("{indent}{eol}"));
            d.sel = cursor(s + indent.chars().count());
        }
    });
}

fn replace_chars(doc: &mut Document, c: char) {
    replace_with(doc, |t| {
        t.chars()
            .map(|x| if x == '\n' || x == '\r' { x } else { c })
            .collect()
    });
}

#[derive(Clone, Copy)]
enum Case {
    Toggle,
    Lower,
    Upper,
}

fn case_spans(doc: &mut Document, case: Case) {
    replace_with(doc, |t| match case {
        Case::Lower => t.to_lowercase(),
        Case::Upper => t.to_uppercase(),
        Case::Toggle => t
            .chars()
            .flat_map(|c| {
                if c.is_uppercase() {
                    c.to_lowercase().collect::<Vec<_>>()
                } else {
                    c.to_uppercase().collect::<Vec<_>>()
                }
            })
            .collect(),
    });
}

/// `>` and `<`: the lines of every selection one level in or out.
fn indent_spans(doc: &mut Document, indent: bool, env: &Env) {
    let mut lines: Vec<usize> = Vec::new();
    for s in doc.selections_in_order() {
        let (a, b) = span(doc, s);
        let (l1, l2) = (doc.line_of(a), doc.line_of(b.saturating_sub(1).max(a)));
        lines.extend(l1..=l2);
    }
    lines.sort_unstable();
    lines.dedup();
    let (main, others) = (doc.sel, doc.extra.clone());
    doc.begin_undo_group();
    // from the last line up, so the earlier positions stay
    let mut shifts: Vec<(usize, isize)> = Vec::new();
    for &l in lines.iter().rev() {
        let s = doc.line_start(l);
        if indent {
            if doc.line_end(l) == s {
                continue;
            }
            doc.replace_range(s, s, &env.indent_unit);
            shifts.push((s, env.indent_unit.chars().count() as isize));
        } else {
            let text = doc.line_text(l);
            let n = if text.starts_with('\t') {
                1
            } else {
                text.chars()
                    .take(env.tab_width.max(1))
                    .take_while(|c| *c == ' ')
                    .count()
            };
            if n > 0 {
                doc.replace_range(s, s + n, "");
                shifts.push((s, -(n as isize)));
            }
        }
    }
    doc.end_undo_group();
    let moved = |p: usize| {
        let mut q = p as isize;
        for &(at, by) in &shifts {
            if p >= at {
                q += by.max(at as isize - p as isize);
            }
        }
        q.max(0) as usize
    };
    let fix = |s: Selection| Selection {
        anchor: moved(s.anchor),
        caret: moved(s.caret),
    };
    let others = others.into_iter().map(fix).collect();
    doc.set_selections(fix(main), others);
}

/// `J`: the lines of every selection joined with spaces (a selection on
/// one line joins the next).
fn join_lines(doc: &mut Document) {
    doc.for_each_selection(|d| {
        let (a, b) = span(d, d.sel);
        let l1 = d.line_of(a);
        let mut l2 = d.line_of(b.saturating_sub(1).max(a));
        if l2 == l1 {
            l2 = l1 + 1;
        }
        if l2 >= d.len_lines() {
            return;
        }
        let start = d.line_start(l1);
        let end = d.line_end(l2);
        let joined: Vec<String> = (l1..=l2)
            .enumerate()
            .map(|(i, l)| {
                let t = d.line_text(l);
                if i == 0 {
                    t.trim_end().to_string()
                } else {
                    t.trim().to_string()
                }
            })
            .collect();
        let text = joined
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        d.replace_range(start, end, &text);
        d.sel = cursor(start + d.line_text(l1).chars().count().min(text.chars().count()));
    });
}

/// `mi` and `ma`: the text object `c` around every head (Vim's objects:
/// w W p ( [ { < " ' ` t).
fn select_object(doc: &mut Document, c: char, inner: bool, n: usize) {
    let c = match c {
        'm' => '(',
        c => c,
    };
    map_sels(doc, |d, s| {
        match crate::vim::object(d, head(d, s), c, inner, n) {
            Some(r) if r.end > r.start => Selection {
                anchor: r.start,
                caret: r.end,
            },
            _ => s,
        }
    });
}

fn pair(c: char) -> (char, char) {
    match c {
        '(' | ')' | 'b' => ('(', ')'),
        '[' | ']' => ('[', ']'),
        '{' | '}' | 'B' => ('{', '}'),
        '<' | '>' => ('<', '>'),
        c => (c, c),
    }
}

/// `ms`: every selection between the pair of `c`.
fn surround_add(doc: &mut Document, c: char) {
    let (open, close) = pair(c);
    replace_with(doc, |t| format!("{open}{t}{close}"));
}

/// `md` (to: None) and `mr`: the pair of `c` around every head taken away
/// or replaced by the pair of `to`.
fn surround_replace(doc: &mut Document, c: char, to: Option<char>) {
    let (open, _) = pair(c);
    doc.for_each_selection(|d| {
        let h = head(d, d.sel);
        let Some(r) = crate::vim::object(d, h, open, false, 1) else {
            return;
        };
        if r.end < r.start + 2 {
            return;
        }
        // an "a" object of quotes takes in the blanks after it
        let mut end = r.end;
        let (o, cl) = pair(open);
        while end > r.start + 1 && d.char_at(end - 1) != cl {
            end -= 1;
        }
        if d.char_at(r.start) != o {
            return;
        }
        let (no, nc) = match to {
            Some(t) => {
                let (a, b) = pair(t);
                (a.to_string(), b.to_string())
            }
            None => (String::new(), String::new()),
        };
        d.begin_undo_group();
        d.replace_range(end - 1, end, &nc);
        d.replace_range(r.start, r.start + 1, &no);
        d.end_undo_group();
        d.sel = cursor(r.start);
    });
}

/// Helix's command names as the Vim ones the app runs (vim::run_ex).
fn ex_command(text: &str) -> Option<String> {
    let text = text.trim();
    let (head, arg) = match text.split_once(' ') {
        Some((h, a)) => (h, a.trim()),
        None => (text, ""),
    };
    let bang = if head.ends_with('!') { "!" } else { "" };
    let name = match head.trim_end_matches('!') {
        "w" | "write" => "w",
        "q" | "quit" => "q",
        "wq" | "x" | "write-quit" => "wq",
        "qa" | "quit-all" => "qa",
        "wa" | "write-all" => "wa",
        "wqa" | "xa" | "write-quit-all" => "wqa",
        "o" | "open" | "e" | "edit" => "e",
        "n" | "new" => "new",
        "vs" | "vsplit" | "hs" | "hsplit" | "sp" | "split" => "vs",
        "bc" | "bclose" | "buffer-close" => "bd",
        "bn" | "bnext" | "buffer-next" => "bn",
        "bp" | "bprev" | "buffer-previous" => "bp",
        "rl" | "reload" => "e",
        "u" | "undo" => "undo",
        "r" | "redo" => "redo",
        "set" => "set",
        "h" | "help" => "h",
        _ => return None,
    };
    let name = if head.trim_end_matches('!') == "rl" || head.trim_end_matches('!') == "reload" {
        "e!"
    } else {
        name
    };
    let bang = if name.ends_with('!') { "" } else { bang };
    Some(if arg.is_empty() {
        format!("{name}{bang}")
    } else {
        format!("{name}{bang} {arg}")
    })
}

fn key_text(k: VKey) -> String {
    match k {
        Char(' ') => "space ".into(),
        Char(c) => c.to_string(),
        Ctrl(c) => format!("C-{c}"),
        Esc => "<esc>".into(),
        Enter => "<ret>".into(),
        _ => String::new(),
    }
}

// ----- the which-key tables ----------------------------------------------------

const GOTO: Hints = &[
    ("g", "Go to the first line (or line N)"),
    ("e", "Go to the last line"),
    ("h", "Go to the line start"),
    ("l", "Go to the line end"),
    ("s", "Go to the first non-blank"),
    ("d", "Go to definition"),
    ("D", "Go to declaration"),
    ("y", "Go to type definition"),
    ("i", "Go to implementation"),
    ("r", "Go to references"),
    ("n", "Next tab"),
    ("p", "Previous tab"),
    ("a", "Go back"),
];

const SPACE: Hints = &[
    ("f", "Go to file"),
    ("b", "Open tabs"),
    ("s", "Document symbols"),
    ("S", "Workspace symbols"),
    ("d", "Problems"),
    ("r", "Rename symbol"),
    ("a", "Code actions"),
    ("/", "Find in files"),
    ("c", "Toggle comment"),
    ("e", "Explorer"),
    ("g", "Git"),
    ("t", "Terminal"),
    ("y", "Yank to the clipboard"),
    ("p", "Paste the clipboard after"),
    ("P", "Paste the clipboard before"),
    ("R", "Replace with the clipboard"),
    ("?", "Command palette"),
];

const MATCH: Hints = &[
    ("m", "Go to the matching bracket"),
    ("i", "Select inside a text object"),
    ("a", "Select around a text object"),
    ("s", "Surround the selections"),
    ("r", "Replace the surrounding pair"),
    ("d", "Delete the surrounding pair"),
];

const OBJECTS: Hints = &[
    ("w", "Word"),
    ("W", "WORD"),
    ("p", "Paragraph"),
    ("( [ { <", "Brackets"),
    ("m", "The closest brackets"),
    ("\" ' `", "Quotes"),
    ("t", "Tag"),
];

const SURROUND: Hints = &[
    ("( [ { <", "Brackets"),
    ("\" ' `", "Quotes"),
    ("any", "That character on both sides"),
];

const VIEW: Hints = &[
    ("z / c", "Center the line"),
    ("t", "Line at the top"),
    ("b", "Line at the bottom"),
];

// ----- the app ------------------------------------------------------------------

use crate::app::App;

/// Preferences > Keymap > Enable Helix mode.
pub const HELIX_ENABLE: &str = "IDC_CHECK_HELIX_ENABLE";

pub fn enabled(app: &App) -> bool {
    app.dialogs
        .preference_page(crate::keymap::PAGE)
        .checked(HELIX_ENABLE)
}

/// The mode or the prompt, for the status bar.
pub fn status_text(app: &App) -> Option<String> {
    (enabled(app) && !app.tabs.is_empty()).then(|| app.helix.status())
}

/// Every frame, before the menu shortcuts: the keys of the focused editor
/// go to Helix first. Keys it does not use stay for the shortcuts and the
/// editor.
pub fn frame(app: &mut App, ctx: &egui::Context, commands: &mut Vec<i32>) {
    if !enabled(app) || app.tabs.is_empty() {
        app.helix_tab = None;
        if app.helix.mode != Mode::Normal || app.helix.prompt.is_some() {
            app.helix.reset();
        }
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    let doc_index = crate::views::document_index(app, index);
    if crate::image_view::shows(app, doc_index)
        || crate::hex_view::shows(app, doc_index)
        || crate::huge_view::shows(app, doc_index)
        || crate::log_viewer::shows(app, doc_index)
        || crate::csv_view::shows(app, index)
        || crate::pdf_view::shows(app, doc_index)
    {
        return;
    }
    let tab_id = app.tabs[index].id;
    let focused = ctx.memory(|m| m.has_focus(egui::Id::unique(("editor", tab_id))));
    let page = app.dialogs.preference_page(crate::keymap::PAGE);
    let ctrl_keys = page.checked(crate::vim::VIM_CTRL);
    app.helix.use_clipboard = page.checked(crate::vim::VIM_CLIPBOARD);
    let (indent, tab_width) = crate::lang_prefs::active_indent_and_tab(app);
    let indent_unit = if indent.spaces {
        " ".repeat(indent.size.max(1))
    } else {
        "\t".to_string()
    };
    let view = &app.tabs[index].view;
    let visible = view.visible_lines;
    let mut env = Env {
        page_rows: visible.1.saturating_sub(visible.0).max(1),
        visible,
        read_only: view.read_only,
        indent_unit,
        tab_width,
        clipboard: None,
    };
    if app.helix_tab != Some(tab_id) {
        app.helix.reset();
    }
    app.helix_tab = Some(tab_id);
    let mut fx = Effects::default();
    if focused {
        let helix = &mut app.helix;
        let doc = &mut app.tabs[doc_index].doc;
        let events = ctx.input_mut(|i| std::mem::take(&mut i.events));
        let wants_clipboard = helix.mode != Mode::Insert
            && events
                .iter()
                .any(|e| matches!(e, egui::Event::Text(t) if t.contains(['p', 'P', 'R'])));
        if wants_clipboard {
            env.clipboard = crate::platform::clipboard_text();
        }
        let mut kept = Vec::with_capacity(events.len());
        let caret = doc.sel.caret;
        for ev in events {
            feed_event(helix, doc, ev, ctrl_keys, &env, &mut fx, &mut kept);
        }
        // (Ctrl+D scrolls, and moves it too)
        fx.moved |= fx.scroll_top.is_some() && doc.sel.caret != caret;
        ctx.input_mut(|i| {
            kept.append(&mut i.events);
            i.events = kept;
        });
    }
    let block = app.helix.block_caret();
    let (view, doc) = crate::vim::view_and_doc(app, index, doc_index);
    view.vim_block = block;
    if let Some(t) = fx.scroll_top {
        view.scroll_to_line = Some(t);
    }
    if fx.moved {
        view.reveal_caret = true;
        let line = doc.line_of(doc.sel.caret);
        view.ensure_visible(doc, line);
    }
    if fx.dismiss {
        view.lsp.close_completion();
        view.lsp.calltip = None;
        view.snippets.session = None;
        view.popups.cancel();
    }
    if let Some(t) = fx.copy.take() {
        ctx.copy_text(t);
    }
    if let Some(m) = fx.message.take() {
        app.notify(ctx, m);
    }
    commands.append(&mut fx.commands);
    for e in std::mem::take(&mut fx.ex) {
        crate::vim::run_ex(app, ctx, &e, commands);
    }
}

/// The character of a key pressed with Alt (Alt+; is ';').
fn alt_char(key: egui::Key, shift: bool) -> Option<char> {
    use egui::Key as K;
    let c = match key {
        K::Semicolon => ';',
        K::Colon => ':',
        K::Comma => ',',
        K::Period => '.',
        K::Backtick => '`',
        k => {
            let name = k.name();
            let mut chars = name.chars();
            let c = chars.next()?;
            if chars.next().is_some() || !c.is_ascii_alphabetic() {
                return None;
            }
            c.to_ascii_lowercase()
        }
    };
    Some(match (c, shift) {
        (';', true) => ':',
        (c, true) => c.to_ascii_uppercase(),
        (c, false) => c,
    })
}

/// One input event in Helix mode: used, or kept for the editor.
fn feed_event(
    helix: &mut Helix,
    doc: &mut Document,
    ev: egui::Event,
    ctrl_keys: bool,
    env: &Env,
    fx: &mut Effects,
    kept: &mut Vec<egui::Event>,
) {
    use egui::Event as E;
    let typing = |h: &Helix| h.mode == Mode::Insert && h.prompt.is_none();
    match &ev {
        E::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => {
            if modifiers.alt && !modifiers.ctrl {
                if !typing(helix) {
                    if let Some(c) = alt_char(*key, modifiers.shift) {
                        if helix.feed(doc, Char(c), true, env, fx) {
                            return;
                        }
                    }
                }
                kept.push(ev);
                return;
            }
            if modifiers.ctrl {
                if let Some(c) = crate::vim::ctrl_char(*key) {
                    if helix.wants_ctrl(c, ctrl_keys) {
                        helix.feed(doc, Ctrl(c), false, env, fx);
                        return;
                    }
                }
                kept.push(ev);
                return;
            }
            if modifiers.command {
                kept.push(ev);
                return;
            }
            match crate::vim::special(*key) {
                Some(k) if k == crate::vim::INSERT_KEY => {
                    if !typing(helix) {
                        helix.feed(doc, Char('i'), false, env, fx);
                    } else {
                        kept.push(ev);
                    }
                }
                Some(k) => {
                    if !helix.feed(doc, k, false, env, fx) {
                        kept.push(ev);
                    }
                }
                None if crate::vim::is_function_key(*key) => kept.push(ev),
                None if typing(helix) => kept.push(ev),
                // Space comes as text too; letters come as text
                None => {}
            }
        }
        E::Text(t) | E::Ime(egui::ImeEvent::Commit(t)) => {
            if typing(helix) {
                kept.push(ev);
                return;
            }
            let mut chars = t.chars();
            for c in chars.by_ref() {
                helix.feed(doc, Char(c), false, env, fx);
                if typing(helix) {
                    break;
                }
            }
            let rest: String = chars.collect();
            if !rest.is_empty() {
                kept.push(E::Text(rest));
            }
        }
        E::Ime(_) if !typing(helix) => {}
        E::Paste(t) => {
            if helix.prompt.is_some() {
                helix.prompt_paste(t);
            } else if typing(helix) {
                kept.push(ev);
            } else if !env.read_only {
                // Ctrl+V outside Insert mode: the clipboard before the selections
                paste(doc, &[norm(t)], 'P');
                fx.moved = true;
            }
        }
        // copying and cutting work on the selections as usual
        _ => kept.push(ev),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> Document {
        Document::from_bytes(text.as_bytes())
    }

    fn keys(h: &mut Helix, d: &mut Document, s: &str) {
        let env = Env::default();
        let mut fx = Effects::default();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            let k = match c {
                '\u{1b}' => Esc,
                '\n' => Enter,
                '^' => Ctrl(chars.next().unwrap()),
                '\u{2325}' => {
                    // ⌥x: Alt+x
                    let c = chars.next().unwrap();
                    h.feed(d, Char(c), true, &env, &mut fx);
                    continue;
                }
                c => Char(c),
            };
            if !h.feed(d, k, false, &env, &mut fx) {
                if let Char(c) = k {
                    d.for_each_selection(|d| d.type_text(&c.to_string()));
                }
            }
        }
    }

    fn sel(d: &Document) -> String {
        let (a, b) = span(d, d.sel);
        d.slice(a, b)
    }

    #[test]
    fn words_select() {
        let mut d = doc("one two three");
        let mut h = Helix::new();
        keys(&mut h, &mut d, "w");
        assert_eq!(sel(&d), "one ");
        keys(&mut h, &mut d, "w");
        assert_eq!(sel(&d), "two ");
        keys(&mut h, &mut d, "e");
        assert_eq!(sel(&d), "three");
        keys(&mut h, &mut d, "b");
        assert_eq!(sel(&d), "three");
        keys(&mut h, &mut d, "d");
        assert_eq!(d.text(), "one two ");
        keys(&mut h, &mut d, "u");
        assert_eq!(d.text(), "one two three");
    }

    #[test]
    fn lines_and_change() {
        let mut d = doc("a\nb\nc");
        let mut h = Helix::new();
        keys(&mut h, &mut d, "x");
        assert_eq!(sel(&d), "a\n");
        keys(&mut h, &mut d, "x");
        assert_eq!(sel(&d), "a\nb\n");
        keys(&mut h, &mut d, "y;p");
        // `;` leaves the cursor on the line break of b
        assert_eq!(d.text(), "a\nb\na\nb\nc");
        let mut d = doc("foo bar");
        let mut h = Helix::new();
        keys(&mut h, &mut d, "ecbaz\u{1b}");
        assert_eq!(d.text(), "baz bar");
        assert_eq!(h.mode, Mode::Normal);
    }

    #[test]
    fn multiple_cursors() {
        let mut d = doc("x1\nx2\nx3");
        let mut h = Helix::new();
        keys(&mut h, &mut d, "CC");
        assert_eq!(d.selections().len(), 3);
        keys(&mut h, &mut d, "d");
        assert_eq!(d.text(), "1\n2\n3");
        keys(&mut h, &mut d, ",");
        assert_eq!(d.selections().len(), 1);
        let mut d = doc("a1 b2 a3");
        let mut h = Helix::new();
        keys(&mut h, &mut d, "%sa\\d\n");
        assert_eq!(d.selections().len(), 2);
        keys(&mut h, &mut d, "~");
        assert_eq!(d.text(), "A1 b2 A3");
    }

    #[test]
    fn match_mode() {
        let mut d = doc("f(a, b) x");
        let mut h = Helix::new();
        keys(&mut h, &mut d, "lll");
        keys(&mut h, &mut d, "mi(");
        assert_eq!(sel(&d), "a, b");
        keys(&mut h, &mut d, "ma(");
        assert_eq!(sel(&d), "(a, b)");
        keys(&mut h, &mut d, "mr([");
        assert_eq!(d.text(), "f[a, b] x");
        let mut d = doc("word");
        let mut h = Helix::new();
        keys(&mut h, &mut d, "miwms\"");
        assert_eq!(d.text(), "\"word\"");
    }

    #[test]
    fn find_goto_and_select_mode() {
        let mut d = doc("abc,def,ghi\nline2");
        let mut h = Helix::new();
        keys(&mut h, &mut d, "f,");
        assert_eq!(sel(&d), "abc,");
        keys(&mut h, &mut d, "gl");
        assert_eq!(head(&d, d.sel), 10);
        keys(&mut h, &mut d, "ge");
        assert_eq!(d.line_of(d.sel.caret), 1);
        keys(&mut h, &mut d, "ggvll");
        assert_eq!(sel(&d), "abc");
        assert_eq!(h.status(), "SEL");
        keys(&mut h, &mut d, "\u{1b}");
        assert_eq!(h.mode, Mode::Normal);
        assert!(h.hints().is_none());
        keys(&mut h, &mut d, " ");
        assert!(h.hints().is_some());
        keys(&mut h, &mut d, "\u{1b}");
    }

    #[test]
    fn search_and_split() {
        let mut d = doc("foo bar foo");
        let mut h = Helix::new();
        keys(&mut h, &mut d, "/foo\n");
        assert_eq!((d.sel.start(), d.sel.end()), (8, 11));
        keys(&mut h, &mut d, "n");
        assert_eq!((d.sel.start(), d.sel.end()), (0, 3));
        let mut d = doc("a\nb\nc");
        let mut h = Helix::new();
        keys(&mut h, &mut d, "%\u{2325}s");
        assert_eq!(d.selections().len(), 3);
        keys(&mut h, &mut d, "i-\u{1b}");
        assert_eq!(d.text(), "-a\n-b\n-c");
    }

    #[test]
    fn indent_join_and_open() {
        let mut d = doc("a\nb");
        let mut h = Helix::new();
        keys(&mut h, &mut d, "%>");
        assert_eq!(d.text(), "    a\n    b");
        keys(&mut h, &mut d, "<");
        assert_eq!(d.text(), "a\nb");
        keys(&mut h, &mut d, ";ggJ");
        assert_eq!(d.text(), "a b");
        keys(&mut h, &mut d, "oc\u{1b}");
        assert_eq!(d.text(), "a b\nc");
    }

    #[test]
    fn ex_names() {
        assert_eq!(ex_command("w").as_deref(), Some("w"));
        assert_eq!(ex_command("q!").as_deref(), Some("q!"));
        assert_eq!(ex_command("open a.txt").as_deref(), Some("e a.txt"));
        assert_eq!(ex_command("reload").as_deref(), Some("e!"));
        assert_eq!(ex_command("bogus"), None);
    }
}
