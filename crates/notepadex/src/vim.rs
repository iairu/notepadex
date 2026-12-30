//! Vim mode (Preferences > Keymap > Vim Mode): modal editing in the
//! editor. Normal, Insert, Replace, Visual, Visual Line and Visual Block
//! modes, counts, registers, operators with motions and text objects,
//! `.` repeat, macros (`q`, `@`), marks, `/` and `?` search and the `:`
//! command line (`:w`, `:q`, `:s`, `:g`, `:normal`, `:sort`...).
//!
//! The engine ([`Vim`]) works on a [`Document`] alone, so it is the same
//! on Windows, macOS, Linux and in the web app. [`frame`] feeds it the
//! keys of the focused editor before the editor and the menu shortcuts
//! see them: keys Vim does not use (Ctrl+S, F3, Alt+...) go on as usual.

use nex_core::{Document, Selection};
use std::collections::HashMap;

/// A key as Vim sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VKey {
    Char(char),
    Esc,
    Enter,
    Backspace,
    Delete,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Ctrl(char),
}

use VKey::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    Replace,
    Visual,
    VisualLine,
    VisualBlock,
}

impl Mode {
    pub fn is_visual(self) -> bool {
        matches!(self, Mode::Visual | Mode::VisualLine | Mode::VisualBlock)
    }
    pub fn is_insert(self) -> bool {
        matches!(self, Mode::Insert | Mode::Replace)
    }
}

/// What the engine needs to know about the editor around the document.
#[derive(Clone, Debug)]
pub struct Env {
    /// Rows that fit in the editor (Ctrl+F, Ctrl+D).
    pub page_rows: usize,
    /// First line shown and the line after the last one (H, M, L, zz).
    pub visible: (usize, usize),
    /// Edit > Read-Only: no changes.
    pub read_only: bool,
    /// One level of indentation (a tab, or spaces) for `>` and `<`.
    pub indent_unit: String,
    pub tab_width: usize,
    /// The system clipboard's text, when the unnamed register uses it.
    pub clipboard: Option<String>,
}

impl Default for Env {
    fn default() -> Self {
        Env {
            page_rows: 30,
            visible: (0, 30),
            read_only: false,
            indent_unit: "    ".into(),
            tab_width: 4,
            clipboard: None,
        }
    }
}

/// What a key asks of the editor around the document.
#[derive(Default, Debug)]
pub struct Effects {
    /// Command-line commands the engine leaves to the app (`:w`, `:q`...).
    pub ex: Vec<String>,
    /// Text for the system clipboard.
    pub copy: Option<String>,
    /// A message for the status bar.
    pub message: Option<String>,
    /// Scroll so that this line is the first one shown.
    pub scroll_top: Option<usize>,
    /// The caret moved or the text changed: show the caret.
    pub moved: bool,
    /// Overtype on (Replace mode) or off.
    pub overtype: Option<bool>,
    /// Close the completion list and call tip.
    pub dismiss: bool,
    /// Menu and NotepadEX commands to run (Helix's space and goto modes).
    pub commands: Vec<i32>,
}

#[derive(Clone, Debug, PartialEq)]
struct Reg {
    text: String,
    linewise: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Delete,
    Change,
    Yank,
    Indent,
    Outdent,
    Lower,
    Upper,
    Toggle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordFwd(bool),
    WordBack(bool),
    WordEnd(bool),
    WordEndBack(bool),
    LineStart,
    FirstNonBlank,
    LineEnd,
    LastNonBlank,
    /// G: the line of the count, else the last.
    Goto,
    /// gg: the line of the count, else the first.
    GotoFirst,
    Column,
    NextLine,
    PrevLine,
    CurLine,
    ParaFwd,
    ParaBack,
    Match,
    ScreenTop,
    ScreenMid,
    ScreenBottom,
    Find(char, char),
    RepeatFind(bool),
    SearchNext(bool),
    Star(bool),
    Mark(char, bool),
    HalfDown,
    HalfUp,
    PageDown,
    PageUp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Exclusive,
    Inclusive,
    Linewise,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Motion(Motion),
    Object(char, bool),
    /// dd, cc, yy, >>...
    Lines,
    /// d/pattern: the operator goes to the match (forward or not).
    Search(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cmd {
    Move(Motion),
    Operate(Op, Target),
    /// Any other command: its key, and the key after it (r{c}, m{c}...).
    Act(VKey, Option<VKey>),
    /// z commands, g commands without a motion.
    G(char),
    Z(char),
}

#[derive(Debug, PartialEq)]
enum Parsed {
    Incomplete,
    Invalid,
    Done {
        reg: Option<char>,
        count: Option<usize>,
        cmd: Cmd,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RangeKind {
    Char,
    Line,
    Block,
}

/// The text an operator works on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Range {
    pub(crate) start: usize,
    pub(crate) end: usize,
    kind: RangeKind,
    /// Lines (all kinds) and columns (blocks, inclusive).
    l1: usize,
    l2: usize,
    c1: usize,
    c2: usize,
}

/// The Vim engine.
#[derive(Default)]
pub struct Vim {
    pub mode: Mode,
    pending: Vec<VKey>,
    /// The command line being typed: `:`, `/` or `?`, and its text.
    pub cmdline: Option<(char, String)>,
    /// The operator a `/` search goes with (d/foo).
    cmdline_op: Option<(Option<char>, Option<usize>, Op)>,
    cmdline_hist: usize,
    anchor: usize,
    cursor: usize,
    last_visual: Option<(Mode, usize, usize)>,
    /// The selection the engine showed last, to notice the mouse's.
    shown: Option<(Selection, usize)>,
    desired: Option<usize>,
    regs: HashMap<char, Reg>,
    last_search: Option<(String, bool)>,
    last_find: Option<(char, char)>,
    last_sub: Option<(String, String, String)>,
    marks: HashMap<char, usize>,
    last_change: Vec<VKey>,
    change: Option<Vec<VKey>>,
    insert_count: usize,
    insert_keys: Vec<VKey>,
    insert_at: Option<usize>,
    recording: Option<(char, Vec<VKey>)>,
    last_macro: Option<char>,
    history: Vec<String>,
    replaying: usize,
    /// Settings (`:set ignorecase`, Preferences > Keymap).
    pub ignorecase: bool,
    pub smartcase: bool,
    /// The unnamed register is the system clipboard.
    pub use_clipboard: bool,
    last_copied: Option<String>,
    /// Text typed in Insert mode while a block is being inserted in.
    block_insert: Option<(usize, usize, usize)>,
}

const WAIT: &str = "\u{1}";

impl Vim {
    pub fn new() -> Self {
        Vim {
            ignorecase: true,
            smartcase: true,
            ..Default::default()
        }
    }

    /// The mode for the conditions of shortcuts (shortcuts/when.rs).
    pub fn context(&self) -> &'static str {
        if self.cmdline.is_some() {
            return "command";
        }
        if !self.pending.is_empty() {
            return "waiting";
        }
        match self.mode {
            Mode::Normal => "normal",
            Mode::Insert => "insert",
            Mode::Replace => "replace",
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock => "visual",
        }
    }

    /// The text of the mode for the status bar ("-- INSERT --"), with the
    /// command line and the keys of a command being typed.
    pub fn status(&self) -> String {
        if let Some((c, text)) = &self.cmdline {
            return format!("{c}{text}");
        }
        let mode = match self.mode {
            Mode::Normal => "",
            Mode::Insert => "-- INSERT --",
            Mode::Replace => "-- REPLACE --",
            Mode::Visual => "-- VISUAL --",
            Mode::VisualLine => "-- VISUAL LINE --",
            Mode::VisualBlock => "-- VISUAL BLOCK --",
        };
        let mut s = if self.mode == Mode::Normal {
            "NORMAL".to_string()
        } else {
            mode.to_string()
        };
        if let Some((r, _)) = &self.recording {
            s.push_str(&format!("  recording @{r}"));
        }
        if !self.pending.is_empty() {
            s.push_str("  ");
            s.push_str(&keys_text(&self.pending));
        }
        s
    }

    /// The keys of a command being typed (the which-key popup's).
    pub fn pending_keys(&self) -> &[VKey] {
        &self.pending
    }

    /// Whether the caret is a block (Normal, Visual) rather than a bar.
    pub fn block_caret(&self) -> bool {
        !self.mode.is_insert() && self.cmdline.is_none()
    }

    /// Back to Normal mode, forgetting a command being typed (another tab
    /// was chosen, Vim mode turned on).
    pub fn reset(&mut self, doc: &mut Document) {
        self.pending.clear();
        self.cmdline = None;
        self.cmdline_op = None;
        self.change = None;
        self.block_insert = None;
        self.mode = Mode::Normal;
        let c = doc.sel.caret;
        if !doc.sel.is_empty() || doc.has_multiple() {
            doc.set_caret(c, false);
        }
        self.clamp(doc);
        self.shown = Some((doc.sel, doc.revision() as usize));
    }

    /// Whether the engine wants this Ctrl key in the current mode
    /// (`ctrl_keys`: Preferences > Keymap > "Let Vim use Ctrl keys").
    pub fn wants_ctrl(&self, c: char, ctrl_keys: bool) -> bool {
        if c == '[' {
            return true;
        }
        if self.cmdline.is_some() {
            return matches!(c, 'u' | 'w' | 'h');
        }
        if !ctrl_keys {
            return false;
        }
        match self.mode {
            Mode::Insert | Mode::Replace => matches!(c, 'w' | 'u' | 'h' | 't' | 'd'),
            _ => matches!(
                c,
                'r' | 'd' | 'u' | 'f' | 'b' | 'e' | 'y' | 'v' | 'q' | 'a' | 'x'
            ),
        }
    }

    /// Before the keys of a frame: takes up a selection someone else made
    /// (the mouse, Select All, Find) and keeps the caret on a character.
    pub fn sync(&mut self, doc: &mut Document) {
        let now = (doc.sel, doc.revision() as usize);
        if self.shown == Some(now) {
            return;
        }
        match self.mode {
            Mode::Insert | Mode::Replace => {}
            Mode::Normal => {
                if !doc.sel.is_empty() && !doc.has_multiple() {
                    self.mode = Mode::Visual;
                    self.take_selection(doc);
                } else if !doc.has_multiple() {
                    self.clamp(doc);
                }
            }
            _ => {
                if doc.sel.is_empty() || doc.has_multiple() {
                    self.mode = Mode::Normal;
                    self.clamp(doc);
                } else {
                    self.mode = Mode::Visual;
                    self.take_selection(doc);
                }
            }
        }
        self.shown = Some((doc.sel, doc.revision() as usize));
    }

    fn take_selection(&mut self, doc: &mut Document) {
        let s = doc.sel;
        if s.caret > s.anchor {
            self.anchor = s.anchor;
            self.cursor = doc.prev_pos(s.caret);
        } else {
            self.anchor = doc.prev_pos(s.anchor);
            self.cursor = s.caret;
        }
        self.show(doc);
    }

    /// Feeds one key. `live`: the editor types the text of Insert mode
    /// (false while repeating with `.` or playing a macro, when the
    /// engine types it). Returns whether the key was used; a key not used
    /// goes on to the editor.
    pub fn feed(
        &mut self,
        doc: &mut Document,
        key: VKey,
        live: bool,
        env: &Env,
        fx: &mut Effects,
    ) -> bool {
        if self.replaying == 0 {
            if let Some((_, keys)) = &mut self.recording {
                keys.push(key);
            }
        }
        if self.cmdline.is_some() {
            self.cmdline_key(doc, key, env, fx);
            self.after(doc, fx);
            return true;
        }
        if self.mode.is_insert() {
            return self.insert_key(doc, key, live, env, fx);
        }
        self.pending.push(key);
        let keys = self.pending.clone();
        let parsed = self.parse(&keys);
        match parsed {
            Parsed::Incomplete => {}
            Parsed::Invalid => {
                self.pending.clear();
            }
            Parsed::Done { reg, count, cmd } => {
                self.pending.clear();
                let before = doc.revision();
                let mode_before = self.mode;
                doc.begin_undo_group();
                self.run(doc, reg, count, cmd, &keys, env, fx);
                doc.end_undo_group();
                // the keys of a change, for `.`
                if self.replaying == 0 && !is_repeat(&keys) {
                    if self.mode.is_insert() && !mode_before.is_insert() {
                        let mut k = keys.clone();
                        if mode_before.is_visual() {
                            k = visual_replay(mode_before, &self.last_visual, doc, k);
                        }
                        self.change = Some(k);
                    } else if doc.revision() != before {
                        let mut k = keys.clone();
                        if mode_before.is_visual() {
                            k = visual_replay(mode_before, &self.last_visual, doc, k);
                        }
                        self.last_change = k;
                    }
                }
            }
        }
        self.after(doc, fx);
        true
    }

    /// After a key: the selection Visual mode shows, the caret on a
    /// character in Normal mode.
    fn after(&mut self, doc: &mut Document, fx: &mut Effects) {
        let before = doc.sel;
        match self.mode {
            Mode::Normal => {
                if !doc.has_multiple() {
                    self.clamp(doc);
                }
            }
            m if m.is_visual() => self.show(doc),
            _ => {}
        }
        if doc.sel != before {
            fx.moved = true;
        }
        self.shown = Some((doc.sel, doc.revision() as usize));
    }

    /// The caret on a character of its line, not after the last one.
    fn clamp(&mut self, doc: &mut Document) {
        let c = doc.sel.caret;
        let line = doc.line_of(c);
        let (s, e) = (doc.line_start(line), doc.line_end(line));
        let max = if e > s { e - 1 } else { s };
        let p = c.clamp(s, max);
        if p != c || !doc.sel.is_empty() {
            doc.set_caret(p, false);
        }
    }

    /// Shows the Visual selection in the document.
    fn show(&mut self, doc: &mut Document) {
        let len = doc.len_chars();
        let (a, c) = (self.anchor.min(len), self.cursor.min(len));
        match self.mode {
            Mode::Visual => {
                if c >= a {
                    doc.select(a, next_char(doc, c));
                } else {
                    doc.select(next_char(doc, a), c);
                }
            }
            Mode::VisualLine => {
                let (la, lc) = (doc.line_of(a), doc.line_of(c));
                if lc >= la {
                    doc.select(doc.line_start(la), doc.line_full_end(lc));
                } else {
                    doc.select(doc.line_full_end(la), doc.line_start(lc));
                }
            }
            Mode::VisualBlock => {
                let r = self.block_range(doc);
                let mut sels = Vec::new();
                for l in r.l1..=r.l2 {
                    let s = doc.line_start(l);
                    let n = doc.line_end(l) - s;
                    if r.c1 > n && l != doc.line_of(c) {
                        continue;
                    }
                    let (x, y) = (s + r.c1.min(n), s + (r.c2 + 1).min(n));
                    sels.push((l, x, y));
                }
                let cur_line = doc.line_of(c);
                let ccol = c - doc.line_start(cur_line);
                let acol = a - doc.line_start(doc.line_of(a));
                let mut main = None;
                let mut others = Vec::new();
                for (l, x, y) in sels {
                    let sel = if ccol >= acol {
                        Selection {
                            anchor: x,
                            caret: y,
                        }
                    } else {
                        Selection {
                            anchor: y,
                            caret: x,
                        }
                    };
                    if l == cur_line {
                        main = Some(sel);
                    } else {
                        others.push(sel);
                    }
                }
                let main = main.unwrap_or(Selection {
                    anchor: c,
                    caret: c,
                });
                doc.set_selections(main, others);
            }
            _ => {}
        }
    }

    // ----- parsing -----------------------------------------------------

    fn parse(&self, keys: &[VKey]) -> Parsed {
        let mut i = 0;
        let mut reg = None;
        let mut count: Option<usize> = None;
        let visual = self.mode.is_visual();
        loop {
            match keys.get(i) {
                None => return Parsed::Incomplete,
                Some(Char('"')) => match keys.get(i + 1) {
                    None => return Parsed::Incomplete,
                    Some(Char(r)) if is_reg(*r) => {
                        reg = Some(*r);
                        i += 2;
                    }
                    _ => return Parsed::Invalid,
                },
                Some(Char(d)) if d.is_ascii_digit() && (*d != '0' || count.is_some()) => {
                    count =
                        Some(count.unwrap_or(0).saturating_mul(10) + (*d as usize - '0' as usize));
                    i += 1;
                }
                _ => break,
            }
        }
        let k = keys[i];
        let rest = &keys[i + 1..];
        let done = |cmd| Parsed::Done { reg, count, cmd };
        // operators
        let op = match k {
            Char('d') => Some((Op::Delete, 1)),
            Char('c') => Some((Op::Change, 1)),
            Char('y') => Some((Op::Yank, 1)),
            Char('>') => Some((Op::Indent, 1)),
            Char('<') => Some((Op::Outdent, 1)),
            Char('g') => match rest.first() {
                None => return Parsed::Incomplete,
                Some(Char('u')) => Some((Op::Lower, 2)),
                Some(Char('U')) => Some((Op::Upper, 2)),
                Some(Char('~')) => Some((Op::Toggle, 2)),
                _ => None,
            },
            _ => None,
        };
        if let Some((op, n)) = op {
            if visual {
                return done(Cmd::Operate(op, Target::Lines));
            }
            let after = &keys[i + n..];
            return match self.parse_target(op, &keys[i..i + n], after) {
                Ok((t, c2)) => Parsed::Done {
                    reg,
                    count: mul(count, c2),
                    cmd: Cmd::Operate(op, t),
                },
                Err(p) => p,
            };
        }
        if visual {
            if let Char(o @ ('i' | 'a')) = k {
                return match rest.first() {
                    None => Parsed::Incomplete,
                    Some(Char(c)) if is_object(*c) => {
                        done(Cmd::Operate(Op::Yank, Target::Object(*c, o == 'i')))
                    }
                    _ => Parsed::Invalid,
                };
            }
        }
        match parse_motion(keys, i) {
            Ok(Some((m, _))) => return done(Cmd::Move(m)),
            Ok(None) => {}
            Err(p) => return p,
        }
        match k {
            Char('g') => match rest.first() {
                None => Parsed::Incomplete,
                Some(Char(c)) => done(Cmd::G(*c)),
                _ => Parsed::Invalid,
            },
            Char('z') => match rest.first() {
                None => Parsed::Incomplete,
                Some(Char(c)) => done(Cmd::Z(*c)),
                Some(Enter) => done(Cmd::Z('\n')),
                _ => Parsed::Invalid,
            },
            Char('Z') => match rest.first() {
                None => Parsed::Incomplete,
                Some(Char(c @ ('Z' | 'Q'))) => done(Cmd::Act(Char('Z'), Some(Char(*c)))),
                _ => Parsed::Invalid,
            },
            Char('r') | Char('m') | Char('q') | Char('@') => {
                if k == Char('q') && self.recording.is_some() {
                    return done(Cmd::Act(k, None));
                }
                match rest.first() {
                    None => Parsed::Incomplete,
                    Some(x) => done(Cmd::Act(k, Some(*x))),
                }
            }
            _ => done(Cmd::Act(k, None)),
        }
    }

    /// What an operator works on: a motion, a text object or its own
    /// key again (dd).
    fn parse_target(
        &self,
        op: Op,
        op_keys: &[VKey],
        keys: &[VKey],
    ) -> Result<(Target, Option<usize>), Parsed> {
        let mut i = 0;
        let mut count: Option<usize> = None;
        while let Some(Char(d)) = keys.get(i) {
            if d.is_ascii_digit() && (*d != '0' || count.is_some()) {
                count = Some(count.unwrap_or(0) * 10 + (*d as usize - '0' as usize));
                i += 1;
            } else {
                break;
            }
        }
        let Some(k) = keys.get(i) else {
            return Err(Parsed::Incomplete);
        };
        // dd, cc, yy, >>, <<, g~~, guu, gUU (and gugu, gUgU)
        let last = *op_keys.last().unwrap();
        if *k == last && (op_keys.len() == 1 || i + 1 == keys.len()) {
            return Ok((Target::Lines, count));
        }
        if op_keys.len() == 2 && keys[i..].starts_with(op_keys) {
            return Ok((Target::Lines, count));
        }
        if op_keys.len() == 2 && keys.len() == i + 1 && *k == Char('g') {
            return Err(Parsed::Incomplete);
        }
        let _ = op;
        if let Char(c @ ('/' | '?')) = k {
            return Ok((Target::Search(*c == '/'), count));
        }
        if let Char(o @ ('i' | 'a')) = k {
            return match keys.get(i + 1) {
                None => Err(Parsed::Incomplete),
                Some(Char(c)) if is_object(*c) => Ok((Target::Object(*c, *o == 'i'), count)),
                _ => Err(Parsed::Invalid),
            };
        }
        match parse_motion(keys, i) {
            Ok(Some((m, _))) => Ok((Target::Motion(m), count)),
            Ok(None) => Err(Parsed::Invalid),
            Err(p) => Err(p),
        }
    }

    // ----- running ------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn run(
        &mut self,
        doc: &mut Document,
        reg: Option<char>,
        count: Option<usize>,
        cmd: Cmd,
        keys: &[VKey],
        env: &Env,
        fx: &mut Effects,
    ) {
        let n = count.unwrap_or(1).max(1);
        let visual = self.mode.is_visual();
        match cmd {
            Cmd::Move(m) => {
                let from = if visual { self.cursor } else { doc.sel.caret };
                if matches!(m, Motion::SearchNext(_) | Motion::Star(_))
                    || matches!(m, Motion::Mark(..))
                    || matches!(m, Motion::Goto | Motion::GotoFirst)
                {
                    self.marks.insert('\'', from);
                }
                match m {
                    Motion::HalfDown | Motion::HalfUp | Motion::PageDown | Motion::PageUp => {
                        let rows = match m {
                            Motion::HalfDown | Motion::HalfUp => (env.page_rows / 2).max(1),
                            _ => env.page_rows.saturating_sub(2).max(1),
                        };
                        let down = matches!(m, Motion::HalfDown | Motion::PageDown);
                        let top = env.visible.0;
                        let last = doc.len_lines().saturating_sub(1);
                        fx.scroll_top = Some(if down {
                            (top + rows).min(last)
                        } else {
                            top.saturating_sub(rows)
                        });
                    }
                    _ => {}
                }
                let Some((p, _)) = self.motion(doc, m, count, from, env, fx, None) else {
                    return;
                };
                if !matches!(m, Motion::Up | Motion::Down) {
                    self.desired = None;
                }
                if visual {
                    self.cursor = p;
                } else {
                    doc.set_caret(p, false);
                }
            }
            Cmd::Operate(op, target) => {
                if visual {
                    if let Target::Object(c, inner) = target {
                        self.visual_object(doc, c, inner, n);
                        return;
                    }
                    let r = self.visual_range(doc);
                    self.leave_visual(doc);
                    self.operate(doc, reg, op, r, n, env, fx, true);
                    return;
                }
                let from = doc.sel.caret;
                if let Target::Search(fwd) = target {
                    self.cmdline = Some((if fwd { '/' } else { '?' }, String::new()));
                    self.cmdline_hist = self.history.len();
                    self.cmdline_op = Some((reg, count, op));
                    return;
                }
                let r = match target {
                    Target::Search(_) => None,
                    Target::Lines => {
                        let l1 = doc.line_of(from);
                        let l2 = (l1 + n - 1).min(doc.len_lines() - 1);
                        Some(line_range(doc, l1, l2))
                    }
                    Target::Object(c, inner) => object(doc, from, c, inner, n),
                    Target::Motion(m) => {
                        self.marks.insert('\'', from);
                        self.motion_range(doc, op, m, count, from, env, fx)
                    }
                };
                if let Some(r) = r {
                    let k = if matches!(target, Target::Lines)
                        && matches!(op, Op::Indent | Op::Outdent)
                    {
                        1
                    } else {
                        n
                    };
                    let _ = k;
                    self.operate(doc, reg, op, r, 1, env, fx, false);
                }
            }
            Cmd::G(c) => self.g_command(doc, c, n, count, env, fx),
            Cmd::Z(c) => {
                let line = doc.line_of(if visual { self.cursor } else { doc.sel.caret });
                let rows = env.visible.1.saturating_sub(env.visible.0).max(1);
                let top = match c {
                    't' | '\n' => line,
                    'z' | '.' => line.saturating_sub(rows / 2),
                    'b' | '-' => (line + 1).saturating_sub(rows),
                    _ => return,
                };
                fx.scroll_top = Some(top);
                if matches!(c, '\n' | '.' | '-') {
                    let p = first_non_blank(doc, line);
                    doc.set_caret(p, false);
                }
            }
            Cmd::Act(k, arg) => {
                if visual {
                    self.visual_act(doc, reg, count, k, arg, env, fx);
                } else {
                    self.act(doc, reg, count, k, arg, keys, env, fx);
                }
            }
        }
    }

    /// Where a motion goes from `from`, and how it takes the text between.
    #[allow(clippy::too_many_arguments)]
    fn motion(
        &mut self,
        doc: &mut Document,
        m: Motion,
        count: Option<usize>,
        from: usize,
        env: &Env,
        fx: &mut Effects,
        op: Option<Op>,
    ) -> Option<(usize, Kind)> {
        let n = count.unwrap_or(1).max(1);
        let (line, col) = lc(doc, from);
        let lines = doc.len_lines();
        let last = lines - 1;
        let lw = |l: usize| first_non_blank(doc, l);
        Some(match m {
            Motion::Left => {
                let s = doc.line_start(line);
                (from.saturating_sub(n).max(s), Kind::Exclusive)
            }
            Motion::Right => {
                let e = doc.line_end(line);
                // an operator takes up to the end of the line
                let max = if op.is_some() || self.mode.is_visual() {
                    e
                } else {
                    e.saturating_sub(1).max(doc.line_start(line))
                };
                ((from + n).min(max), Kind::Exclusive)
            }
            Motion::Up | Motion::Down => {
                let to = if m == Motion::Up {
                    line.checked_sub(n)?
                } else {
                    if line + 1 > last {
                        return None;
                    }
                    (line + n).min(last)
                };
                let want = *self.desired.get_or_insert(col);
                (
                    pos_at(doc, to, want, op.is_some() || self.mode.is_visual()),
                    Kind::Linewise,
                )
            }
            Motion::WordFwd(big) => {
                let mut p = (line, col);
                for i in 0..n {
                    let q = word_fwd(doc, p, big);
                    // cw / dw on the last word of a line stop at its end
                    if op.is_some() && i == n - 1 && q.0 > p.0 {
                        let e = doc.line_end(p.0) - doc.line_start(p.0);
                        p = (p.0, e);
                        if p.1 == 0 && i == 0 && e == 0 {
                            p = q;
                        }
                        break;
                    }
                    p = q;
                }
                (at(doc, p), Kind::Exclusive)
            }
            Motion::WordBack(big) => {
                let mut p = (line, col);
                for _ in 0..n {
                    p = word_back(doc, p, big);
                }
                (at(doc, p), Kind::Exclusive)
            }
            Motion::WordEnd(big) => {
                let mut p = (line, col);
                for _ in 0..n {
                    p = word_end(doc, p, big);
                }
                (at(doc, p), Kind::Inclusive)
            }
            Motion::WordEndBack(big) => {
                let mut p = (line, col);
                for _ in 0..n {
                    p = word_end_back(doc, p, big);
                }
                (at(doc, p), Kind::Inclusive)
            }
            Motion::LineStart => (doc.line_start(line), Kind::Exclusive),
            Motion::FirstNonBlank => (lw(line), Kind::Exclusive),
            Motion::LineEnd => {
                let l = (line + n - 1).min(last);
                self.desired = Some(usize::MAX);
                let e = doc.line_end(l);
                let p = if op.is_some() || self.mode.is_visual() {
                    e
                } else {
                    e.saturating_sub(1).max(doc.line_start(l))
                };
                let p = if op.is_some() {
                    p.saturating_sub(1)
                        .max(doc.line_start(l))
                        .max(if e > doc.line_start(l) { 0 } else { p })
                } else {
                    p
                };
                return Some((
                    p,
                    if e > doc.line_start(l) {
                        Kind::Inclusive
                    } else {
                        Kind::Exclusive
                    },
                ));
            }
            Motion::LastNonBlank => {
                let l = (line + n - 1).min(last);
                let t: Vec<char> = doc.line_text(l).chars().collect();
                let mut c = t.len();
                while c > 0 && t[c - 1].is_whitespace() {
                    c -= 1;
                }
                (doc.line_start(l) + c.saturating_sub(1), Kind::Inclusive)
            }
            Motion::Goto => {
                let l = count.map(|c| c.saturating_sub(1).min(last)).unwrap_or(last);
                (lw(l), Kind::Linewise)
            }
            Motion::GotoFirst => {
                let l = count.map(|c| c.saturating_sub(1).min(last)).unwrap_or(0);
                (lw(l), Kind::Linewise)
            }
            Motion::Column => {
                let len = doc.line_end(line) - doc.line_start(line);
                (
                    doc.line_start(line) + (n - 1).min(len.saturating_sub(1)),
                    Kind::Exclusive,
                )
            }
            Motion::NextLine => {
                if line == last {
                    return None;
                }
                (lw((line + n).min(last)), Kind::Linewise)
            }
            Motion::PrevLine => (lw(line.checked_sub(n)?), Kind::Linewise),
            Motion::CurLine => (lw((line + n - 1).min(last)), Kind::Linewise),
            Motion::ParaFwd => {
                let mut l = line;
                for _ in 0..n {
                    while l < last && is_blank_line(doc, l) {
                        l += 1;
                    }
                    while l < last && !is_blank_line(doc, l) {
                        l += 1;
                    }
                }
                if l == last && !is_blank_line(doc, l) {
                    (doc.line_end(l), Kind::Exclusive)
                } else {
                    (doc.line_start(l), Kind::Exclusive)
                }
            }
            Motion::ParaBack => {
                let mut l = line;
                for _ in 0..n {
                    while l > 0 && is_blank_line(doc, l) {
                        l -= 1;
                    }
                    while l > 0 && !is_blank_line(doc, l) {
                        l -= 1;
                    }
                }
                (doc.line_start(l), Kind::Exclusive)
            }
            Motion::Match => {
                if let Some(c) = count {
                    // 50%: that far through the file
                    let l = ((c.min(100) * lines).div_ceil(100)).saturating_sub(1);
                    return Some((lw(l), Kind::Linewise));
                }
                let t: Vec<char> = doc.line_text(line).chars().collect();
                let s = doc.line_start(line);
                let b = (col..t.len()).find(|&i| "()[]{}".contains(t[i]))?;
                (doc.matching_brace(s + b)?, Kind::Inclusive)
            }
            Motion::ScreenTop | Motion::ScreenMid | Motion::ScreenBottom => {
                let (top, end) = env.visible;
                let bottom = end.saturating_sub(1).min(last).max(top);
                let l = match m {
                    Motion::ScreenTop => (top + n - 1).min(bottom),
                    Motion::ScreenBottom => bottom.saturating_sub(n - 1).max(top),
                    _ => (top + bottom) / 2,
                };
                (lw(l), Kind::Linewise)
            }
            Motion::Find(kind, ch) => {
                self.last_find = Some((kind, ch));
                (
                    find_in_line(doc, from, kind, ch, n, false)?,
                    find_kind(kind),
                )
            }
            Motion::RepeatFind(reverse) => {
                let (kind, ch) = self.last_find?;
                let kind = if reverse { flip(kind) } else { kind };
                (find_in_line(doc, from, kind, ch, n, true)?, find_kind(kind))
            }
            Motion::SearchNext(reverse) => {
                let Some((pat, fwd)) = self.last_search.clone() else {
                    fx.message = Some("E35: No previous regular expression".into());
                    return None;
                };
                let fwd = fwd != reverse;
                let mut p = from;
                for _ in 0..n {
                    p = self.search(doc, &pat, fwd, p, fx)?;
                }
                (p, Kind::Exclusive)
            }
            Motion::Star(fwd) => {
                let t: Vec<char> = doc.line_text(line).chars().collect();
                let mut c = col;
                while c < t.len() && !is_word(t[c]) {
                    c += 1;
                }
                if c >= t.len() {
                    fx.message = Some("E348: No string under cursor".into());
                    return None;
                }
                let (mut a, mut b) = (c, c);
                while a > 0 && is_word(t[a - 1]) {
                    a -= 1;
                }
                while b < t.len() && is_word(t[b]) {
                    b += 1;
                }
                let word: String = t[a..b].iter().collect();
                let pat = format!("\\<{}\\>", vim_escape(&word));
                self.last_search = Some((pat.clone(), fwd));
                self.history_push(format!("/{pat}"));
                let start = doc.line_start(line) + a;
                let mut p = start;
                for _ in 0..n {
                    p = self.search(doc, &pat, fwd, p, fx)?;
                }
                (p, Kind::Exclusive)
            }
            Motion::Mark(c, exact) => {
                let p = match c {
                    '[' | ']' | '<' | '>' | '\'' | '`' => {
                        self.marks.get(&if c == '`' { '\'' } else { c }).copied()
                    }
                    _ => self.marks.get(&c).copied(),
                };
                let Some(p) = p else {
                    fx.message = Some("E20: Mark not set".into());
                    return None;
                };
                let p = p.min(doc.len_chars());
                if exact {
                    (p, Kind::Exclusive)
                } else {
                    (lw(doc.line_of(p)), Kind::Linewise)
                }
            }
            Motion::HalfDown | Motion::PageDown => {
                let rows = if m == Motion::HalfDown {
                    (env.page_rows / 2).max(1)
                } else {
                    env.page_rows.saturating_sub(2).max(1)
                };
                if line == last {
                    return None;
                }
                (lw((line + rows * n).min(last)), Kind::Linewise)
            }
            Motion::HalfUp | Motion::PageUp => {
                let rows = if m == Motion::HalfUp {
                    (env.page_rows / 2).max(1)
                } else {
                    env.page_rows.saturating_sub(2).max(1)
                };
                if line == 0 {
                    return None;
                }
                (lw(line.saturating_sub(rows * n)), Kind::Linewise)
            }
        })
    }

    /// The text an operator with a motion works on.
    #[allow(clippy::too_many_arguments)]
    fn motion_range(
        &mut self,
        doc: &mut Document,
        op: Op,
        m: Motion,
        count: Option<usize>,
        from: usize,
        env: &Env,
        fx: &mut Effects,
    ) -> Option<Range> {
        // cw on a word: to its end, as ce
        let m = match (op, m) {
            (Op::Change, Motion::WordFwd(big)) => {
                let c = char_at(doc, from);
                if c.is_some_and(|c| !c.is_whitespace()) {
                    let n = count.unwrap_or(1);
                    let mut p = lc(doc, from);
                    for i in 0..n {
                        // on the last char of a word, ce would go to the next one
                        let (l, col) = p;
                        let t: Vec<char> = doc.line_text(l).chars().collect();
                        let at_end =
                            col + 1 >= t.len() || class(t[col + 1], big) != class(t[col], big);
                        if i == 0 && at_end {
                            p = (l, col);
                        } else {
                            p = word_end(doc, if i == 0 { p } else { (p.0, p.1) }, big);
                        }
                        if i > 0 || !at_end {
                            continue;
                        }
                    }
                    let to = at(doc, p);
                    return Some(char_range(doc, from, next_char(doc, to)));
                }
                m
            }
            _ => m,
        };
        let (to, kind) = self.motion(doc, m, count, from, env, fx, Some(op))?;
        Some(match kind {
            Kind::Linewise => {
                let (a, b) = (doc.line_of(from.min(to)), doc.line_of(from.max(to)));
                line_range(doc, a, b)
            }
            Kind::Inclusive => {
                let (a, b) = (from.min(to), from.max(to));
                char_range(
                    doc,
                    a,
                    next_char(doc, b).min(doc.line_full_end(doc.line_of(b))),
                )
            }
            Kind::Exclusive => {
                let (a, b) = (from.min(to), from.max(to));
                // an exclusive motion that ends at the start of a line
                // leaves that line ending out (dw at the end of a line)
                char_range(doc, a, b)
            }
        })
    }

    /// The text Visual mode selects.
    fn visual_range(&self, doc: &Document) -> Range {
        let (a, c) = (
            self.anchor.min(doc.len_chars()),
            self.cursor.min(doc.len_chars()),
        );
        match self.mode {
            Mode::VisualLine => line_range(doc, doc.line_of(a.min(c)), doc.line_of(a.max(c))),
            Mode::VisualBlock => self.block_range(doc),
            _ => {
                let (s, e) = (a.min(c), a.max(c));
                char_range(doc, s, next_char(doc, e))
            }
        }
    }

    fn block_range(&self, doc: &Document) -> Range {
        let (a, c) = (
            self.anchor.min(doc.len_chars()),
            self.cursor.min(doc.len_chars()),
        );
        let (la, ca) = lc(doc, a);
        let (lcur, ccur) = lc(doc, c);
        let (l1, l2) = (la.min(lcur), la.max(lcur));
        let (c1, mut c2) = (ca.min(ccur), ca.max(ccur));
        if self.desired == Some(usize::MAX) {
            c2 = usize::MAX / 2;
        }
        Range {
            start: doc.line_start(l1),
            end: doc.line_end(l2),
            kind: RangeKind::Block,
            l1,
            l2,
            c1,
            c2,
        }
    }

    fn leave_visual(&mut self, doc: &mut Document) {
        self.last_visual = Some((self.mode, self.anchor, self.cursor));
        let (a, c) = (self.anchor.min(self.cursor), self.anchor.max(self.cursor));
        self.marks.insert('<', a);
        self.marks.insert('>', c);
        self.mode = Mode::Normal;
        let p = doc.sel.caret;
        doc.set_caret(p, false);
    }

    /// Runs an operator on a range.
    #[allow(clippy::too_many_arguments)]
    fn operate(
        &mut self,
        doc: &mut Document,
        reg: Option<char>,
        op: Op,
        r: Range,
        n: usize,
        env: &Env,
        fx: &mut Effects,
        visual: bool,
    ) {
        if env.read_only && op != Op::Yank {
            fx.message = Some("E21: Cannot make changes, 'modifiable' is off".into());
            return;
        }
        self.marks.insert('[', r.start);
        self.marks.insert(']', r.end.saturating_sub(1));
        match op {
            Op::Yank => {
                let text = self.range_text(doc, &r);
                self.store(reg, text, r.kind == RangeKind::Line, true, fx);
                let p = match r.kind {
                    RangeKind::Line if !visual => {
                        let cur = doc.sel.caret;
                        if doc.line_of(cur) > r.l1 {
                            pos_at(doc, r.l1, cur - doc.line_start(doc.line_of(cur)), false)
                        } else {
                            cur
                        }
                    }
                    RangeKind::Line => doc.line_start(r.l1),
                    RangeKind::Block => doc.line_start(r.l1) + r.c1,
                    RangeKind::Char => r.start,
                };
                doc.set_caret(p, false);
                let lines = r.l2 - r.l1 + 1;
                if lines > 2 {
                    fx.message = Some(crate::said!("{lines} lines yanked"));
                }
            }
            Op::Delete | Op::Change => {
                let text = self.range_text(doc, &r);
                let linewise = r.kind == RangeKind::Line;
                self.store(reg, text, linewise, false, fx);
                match r.kind {
                    RangeKind::Char => {
                        doc.replace_range(r.start, r.end, "");
                        doc.set_caret(r.start, false);
                        if op == Op::Change {
                            self.enter_insert(doc, Mode::Insert, 1, fx);
                        }
                    }
                    RangeKind::Line => {
                        if op == Op::Change {
                            // cc keeps the indentation of the first line
                            let s = doc.line_start(r.l1);
                            let indent = leading_ws(doc, r.l1);
                            let e = doc.line_end(r.l2);
                            doc.replace_range(s + indent, e, "");
                            doc.set_caret(s + indent, false);
                            self.enter_insert(doc, Mode::Insert, 1, fx);
                        } else {
                            delete_lines(doc, r.l1, r.l2);
                            let l = r.l1.min(doc.len_lines() - 1);
                            let p = first_non_blank(doc, l);
                            doc.set_caret(p, false);
                            let lines = r.l2 - r.l1 + 1;
                            if lines > 2 {
                                fx.message = Some(crate::said!("{lines} fewer lines"));
                            }
                        }
                    }
                    RangeKind::Block => {
                        for l in (r.l1..=r.l2).rev() {
                            let s = doc.line_start(l);
                            let len = doc.line_end(l) - s;
                            if r.c1 < len {
                                doc.replace_range(s + r.c1, s + (r.c2 + 1).min(len), "");
                            }
                        }
                        let p = doc.line_start(r.l1)
                            + r.c1.min(doc.line_end(r.l1) - doc.line_start(r.l1));
                        doc.set_caret(p, false);
                        if op == Op::Change {
                            self.block_carets(doc, r.l1, r.l2, r.c1, false);
                            self.enter_insert_keep(doc, Mode::Insert, fx);
                        }
                    }
                }
            }
            Op::Indent | Op::Outdent => {
                let times = n.max(1);
                for l in r.l1..=r.l2 {
                    for _ in 0..times {
                        shift_line(doc, l, op == Op::Indent, env);
                    }
                }
                let p = first_non_blank(doc, r.l1);
                doc.set_caret(p, false);
                let lines = r.l2 - r.l1 + 1;
                if lines > 2 {
                    let dir = if op == Op::Indent { '>' } else { '<' };
                    fx.message = Some(format!("{lines} lines {dir}ed 1 time"));
                }
            }
            Op::Lower | Op::Upper | Op::Toggle => {
                let f = |s: &str| -> String {
                    match op {
                        Op::Lower => s.to_lowercase(),
                        Op::Upper => s.to_uppercase(),
                        _ => s.chars().map(toggle_case).collect(),
                    }
                };
                match r.kind {
                    RangeKind::Block => {
                        for l in r.l1..=r.l2 {
                            let s = doc.line_start(l);
                            let len = doc.line_end(l) - s;
                            if r.c1 < len {
                                let (a, b) = (s + r.c1, s + (r.c2 + 1).min(len));
                                let t = doc.slice(a, b);
                                let u = f(&t);
                                if u != t {
                                    doc.replace_range(a, b, &u);
                                }
                            }
                        }
                    }
                    _ => {
                        let t = doc.slice(r.start, r.end);
                        let u = f(&t);
                        if u != t {
                            doc.replace_range(r.start, r.end, &u);
                        }
                    }
                }
                let p = match r.kind {
                    RangeKind::Block => doc.line_start(r.l1) + r.c1,
                    RangeKind::Line if !visual => {
                        doc.sel.caret.min(doc.len_chars()).max(r.start).min(r.start)
                    }
                    _ => r.start,
                };
                doc.set_caret(p, false);
            }
        }
    }

    fn range_text(&self, doc: &Document, r: &Range) -> String {
        match r.kind {
            RangeKind::Char => norm(&doc.slice(r.start, r.end)),
            RangeKind::Line => {
                let mut t = norm(&doc.slice(doc.line_start(r.l1), doc.line_end(r.l2)));
                t.push('\n');
                t
            }
            RangeKind::Block => {
                let mut out = Vec::new();
                for l in r.l1..=r.l2 {
                    let t: Vec<char> = doc.line_text(l).chars().collect();
                    let a = r.c1.min(t.len());
                    let b = (r.c2 + 1).min(t.len());
                    out.push(t[a..b.max(a)].iter().collect::<String>());
                }
                out.join("\n")
            }
        }
    }

    /// Puts yanked or deleted text in a register (and the clipboard).
    fn store(
        &mut self,
        reg: Option<char>,
        text: String,
        linewise: bool,
        yank: bool,
        fx: &mut Effects,
    ) {
        if reg == Some('_') {
            return;
        }
        let r = Reg {
            text: text.clone(),
            linewise,
        };
        match reg {
            Some(c) if c.is_ascii_uppercase() => {
                let e = self.regs.entry(c.to_ascii_lowercase()).or_insert(Reg {
                    text: String::new(),
                    linewise,
                });
                if e.linewise && !linewise {
                    e.text.push_str(&text);
                    e.text.push('\n');
                } else {
                    e.text.push_str(&text);
                }
                let r = e.clone();
                self.regs.insert('"', r);
                return;
            }
            Some(c @ ('+' | '*')) => {
                self.copy(fx, &r);
                self.regs.insert(c, r.clone());
                self.regs.insert('"', r);
                return;
            }
            Some(c) => {
                self.regs.insert(c, r.clone());
            }
            None => {
                if yank {
                    self.regs.insert('0', r.clone());
                } else if linewise || text.contains('\n') {
                    for i in (1..9).rev() {
                        let from = char::from_digit(i, 10).unwrap();
                        let to = char::from_digit(i + 1, 10).unwrap();
                        if let Some(v) = self.regs.get(&from).cloned() {
                            self.regs.insert(to, v);
                        }
                    }
                    self.regs.insert('1', r.clone());
                } else {
                    self.regs.insert('-', r.clone());
                }
                if self.use_clipboard {
                    self.copy(fx, &r);
                }
            }
        }
        self.regs.insert('"', r);
    }

    fn copy(&mut self, fx: &mut Effects, r: &Reg) {
        fx.copy = Some(r.text.clone());
        self.last_copied = Some(r.text.clone());
    }

    /// The text of a register for a put.
    fn register(&self, reg: Option<char>, env: &Env) -> Option<Reg> {
        let from_clipboard = |t: &String| Reg {
            linewise: t.ends_with('\n'),
            text: norm(t),
        };
        match reg {
            Some(c @ ('+' | '*')) => env
                .clipboard
                .as_ref()
                .map(from_clipboard)
                .or_else(|| self.regs.get(&c).cloned())
                .or_else(|| self.regs.get(&'"').cloned()),
            Some(c) => self.regs.get(&c.to_ascii_lowercase()).cloned(),
            None => {
                if self.use_clipboard {
                    if let Some(t) = &env.clipboard {
                        if self.last_copied.as_ref().map(|c| norm(c)) != Some(norm(t)) {
                            return Some(from_clipboard(t));
                        }
                    }
                }
                self.regs.get(&'"').cloned()
            }
        }
    }

    fn enter_insert(&mut self, doc: &mut Document, mode: Mode, count: usize, fx: &mut Effects) {
        self.mode = mode;
        self.insert_count = count.max(1);
        self.insert_keys.clear();
        if mode == Mode::Replace {
            fx.overtype = Some(true);
        }
        let c = doc.sel.caret;
        if !doc.has_multiple() {
            doc.set_caret(c, false);
        }
    }

    /// Insert mode with the carets as they are (a block's).
    fn enter_insert_keep(&mut self, _doc: &mut Document, mode: Mode, _fx: &mut Effects) {
        self.mode = mode;
        self.insert_count = 1;
        self.insert_keys.clear();
    }

    /// One caret on each line of a block, at column `col` (past the end
    /// of short lines only when `pad`).
    fn block_carets(&mut self, doc: &mut Document, l1: usize, l2: usize, col: usize, pad: bool) {
        // pad short lines with spaces so the carets stand in the column
        if pad {
            for l in l1..=l2 {
                let len = doc.line_end(l) - doc.line_start(l);
                if len < col {
                    let e = doc.line_end(l);
                    doc.replace_range(e, e, &" ".repeat(col - len));
                }
            }
        }
        let mut sels = Vec::new();
        for l in l1..=l2 {
            let s = doc.line_start(l);
            let len = doc.line_end(l) - s;
            if !pad && len < col && l != l1 {
                continue;
            }
            let p = s + col.min(len);
            sels.push(Selection {
                anchor: p,
                caret: p,
            });
        }
        if sels.is_empty() {
            return;
        }
        let main = sels.remove(0);
        doc.set_selections(main, sels);
        self.block_insert = Some((l1, l2, col));
    }

    /// A key in Insert or Replace mode.
    fn insert_key(
        &mut self,
        doc: &mut Document,
        key: VKey,
        live: bool,
        env: &Env,
        fx: &mut Effects,
    ) -> bool {
        if matches!(key, Esc | Ctrl('[')) {
            self.leave_insert(doc, env, fx);
            self.after(doc, fx);
            return true;
        }
        if let Some(c) = self.change.as_mut() {
            c.push(key);
        }
        self.insert_keys.push(key);
        match key {
            Ctrl('w') | Ctrl('u') | Ctrl('h') | Ctrl('t') | Ctrl('d') => {
                let p = doc.sel.caret;
                let line = doc.line_of(p);
                let s = doc.line_start(line);
                match key {
                    Ctrl('w') => {
                        let (l, c) = lc(doc, p);
                        let q = if c == 0 {
                            doc.prev_pos(p)
                        } else {
                            at(doc, word_back(doc, (l, c), false)).max(s)
                        };
                        doc.replace_range(q, p, "");
                    }
                    Ctrl('u') => {
                        let ind = s + leading_ws(doc, line);
                        let q = if p > ind { ind } else { s };
                        doc.replace_range(q, p, "");
                    }
                    Ctrl('h') => doc.delete_back(),
                    _ => {
                        let before = doc.line_end(line) - s;
                        shift_line(doc, line, key == Ctrl('t'), env);
                        let after = doc.line_end(line) - s;
                        let np = (p as isize + after as isize - before as isize).max(s as isize)
                            as usize;
                        doc.set_caret(np, false);
                    }
                }
                fx.moved = true;
                return true;
            }
            _ => {}
        }
        if live {
            return false;
        }
        // typed by the engine (repeat, macros)
        type_key(doc, key, self.mode == Mode::Replace);
        true
    }

    fn leave_insert(&mut self, doc: &mut Document, env: &Env, fx: &mut Effects) {
        // 3ix<Esc>: the text twice more
        if self.insert_count > 1 && self.replaying == 0 {
            let keys = self.insert_keys.clone();
            let replace = self.mode == Mode::Replace;
            for _ in 1..self.insert_count {
                for k in &keys {
                    type_key(doc, *k, replace);
                }
            }
        }
        let _ = env;
        if let Some(mut c) = self.change.take() {
            c.push(Esc);
            if self.replaying == 0 {
                self.last_change = c;
            }
        }
        if self.mode == Mode::Replace {
            fx.overtype = Some(false);
        }
        fx.dismiss = true;
        self.block_insert = None;
        self.mode = Mode::Normal;
        let p = doc.sel.caret;
        self.insert_at = Some(p);
        self.marks.insert('^', p);
        let s = doc.line_start(doc.line_of(p));
        let q = if p > s { doc.prev_pos(p) } else { p };
        doc.set_caret(q, false);
    }

    /// The other commands of Normal mode.
    #[allow(clippy::too_many_arguments)]
    fn act(
        &mut self,
        doc: &mut Document,
        reg: Option<char>,
        count: Option<usize>,
        k: VKey,
        arg: Option<VKey>,
        keys: &[VKey],
        env: &Env,
        fx: &mut Effects,
    ) {
        let n = count.unwrap_or(1).max(1);
        let p = doc.sel.caret;
        let (line, col) = lc(doc, p);
        let changes = matches!(
            k,
            Char(
                'x' | 'X'
                    | 's'
                    | 'S'
                    | 'r'
                    | '~'
                    | 'J'
                    | 'p'
                    | 'P'
                    | 'o'
                    | 'O'
                    | 'i'
                    | 'a'
                    | 'I'
                    | 'A'
                    | 'D'
                    | 'C'
                    | 'R'
                    | '&'
                    | 'u'
            ) | Delete
                | Ctrl('r' | 'a' | 'x')
        );
        if env.read_only && changes {
            fx.message = Some("E21: Cannot make changes, 'modifiable' is off".into());
            return;
        }
        match k {
            Char('x') | Delete => {
                let e = doc.line_end(line);
                if p < e {
                    let to = (p + n).min(e);
                    self.operate(
                        doc,
                        reg,
                        Op::Delete,
                        char_range(doc, p, to),
                        1,
                        env,
                        fx,
                        false,
                    );
                }
            }
            Char('X') => {
                let s = doc.line_start(line);
                if p > s {
                    let from = p.saturating_sub(n).max(s);
                    self.operate(
                        doc,
                        reg,
                        Op::Delete,
                        char_range(doc, from, p),
                        1,
                        env,
                        fx,
                        false,
                    );
                }
            }
            Char('s') => {
                let e = doc.line_end(line);
                let to = (p + n).min(e);
                self.operate(
                    doc,
                    reg,
                    Op::Change,
                    char_range(doc, p, to),
                    1,
                    env,
                    fx,
                    false,
                );
            }
            Char('S') => {
                let l2 = (line + n - 1).min(doc.len_lines() - 1);
                self.operate(
                    doc,
                    reg,
                    Op::Change,
                    line_range(doc, line, l2),
                    1,
                    env,
                    fx,
                    false,
                );
            }
            Char('D') | Char('C') => {
                let l2 = (line + n - 1).min(doc.len_lines() - 1);
                let e = doc.line_end(l2);
                let op = if k == Char('D') {
                    Op::Delete
                } else {
                    Op::Change
                };
                self.operate(doc, reg, op, char_range(doc, p, e), 1, env, fx, false);
                if op == Op::Delete {
                    self.clamp(doc);
                }
            }
            Char('Y') => {
                let l2 = (line + n - 1).min(doc.len_lines() - 1);
                self.operate(
                    doc,
                    reg,
                    Op::Yank,
                    line_range(doc, line, l2),
                    1,
                    env,
                    fx,
                    false,
                );
            }
            Char('r') => {
                let Some(arg) = arg else { return };
                let e = doc.line_end(line);
                if p + n > e {
                    return;
                }
                match arg {
                    Char(c) => {
                        doc.replace_range(p, p + n, &c.to_string().repeat(n));
                        doc.set_caret(p + n - 1, false);
                    }
                    Enter => {
                        doc.replace_range(p, p + n, doc.eol.as_str());
                        let l = line + 1;
                        doc.set_caret(doc.line_start(l), false);
                    }
                    _ => {}
                }
            }
            Char('~') => {
                let e = doc.line_end(line);
                let to = (p + n).min(e);
                if p < to {
                    let t = doc.slice(p, to);
                    let u: String = t.chars().map(toggle_case).collect();
                    doc.replace_range(p, to, &u);
                    doc.set_caret(to.min(e.saturating_sub(1).max(doc.line_start(line))), false);
                }
            }
            Char('J') => self.join(doc, line, n.max(2), true),
            Char('p') | Char('P') => self.put(doc, reg, n, k == Char('p'), false, env, fx),
            Char('u') => {
                // outside the group the command runs in
                doc.end_undo_group();
                for _ in 0..n {
                    if !doc.undo() {
                        fx.message = Some("Already at oldest change".into());
                        break;
                    }
                }
                doc.begin_undo_group();
                let c = doc.sel.start();
                doc.set_caret(c, false);
            }
            Ctrl('r') => {
                doc.end_undo_group();
                for _ in 0..n {
                    if !doc.redo() {
                        fx.message = Some("Already at newest change".into());
                        break;
                    }
                }
                doc.begin_undo_group();
                let c = doc.sel.start();
                doc.set_caret(c, false);
            }
            Char('.') => {
                let mut keys = self.last_change.clone();
                if keys.is_empty() {
                    return;
                }
                if let Some(c) = count {
                    keys = with_count(&keys, c);
                }
                self.replay(doc, &keys, env, fx);
            }
            Char('i') | INSERT_KEY => {
                self.enter_insert(doc, Mode::Insert, n, fx);
            }
            Char('a') => {
                let e = doc.line_end(line);
                if p < e {
                    doc.set_caret(p + 1, false);
                }
                self.enter_insert(doc, Mode::Insert, n, fx);
            }
            Char('I') => {
                let q = first_non_blank(doc, line);
                doc.set_caret(q, false);
                self.enter_insert(doc, Mode::Insert, n, fx);
            }
            Char('A') => {
                let e = doc.line_end(line);
                doc.set_caret(e, false);
                self.enter_insert(doc, Mode::Insert, n, fx);
            }
            Char('o') | Char('O') => {
                let indent = doc.slice(
                    doc.line_start(line),
                    doc.line_start(line) + leading_ws(doc, line),
                );
                let eol = doc.eol.as_str().to_string();
                if k == Char('o') {
                    let e = doc.line_end(line);
                    doc.replace_range(e, e, &format!("{eol}{indent}"));
                    let q = doc.line_start(line + 1) + indent.chars().count();
                    doc.set_caret(q, false);
                } else {
                    let s = doc.line_start(line);
                    doc.replace_range(s, s, &format!("{indent}{eol}"));
                    let q = s + indent.chars().count();
                    doc.set_caret(q, false);
                }
                self.enter_insert(doc, Mode::Insert, 1, fx);
            }
            Char('R') => self.enter_insert(doc, Mode::Replace, n, fx),
            Char('v') | Char('V') | Ctrl('v') | Ctrl('q') => {
                self.mode = match k {
                    Char('v') => Mode::Visual,
                    Char('V') => Mode::VisualLine,
                    _ => Mode::VisualBlock,
                };
                self.anchor = p;
                self.cursor = p;
                self.desired = None;
            }
            Char(':') => {
                self.cmdline = Some((':', String::new()));
                self.cmdline_hist = self.history.len();
            }
            Char('/') | Char('?') => {
                let c = if k == Char('/') { '/' } else { '?' };
                self.cmdline = Some((c, String::new()));
                self.cmdline_hist = self.history.len();
            }
            Char('m') => {
                if let Some(Char(c)) = arg {
                    if c.is_ascii_alphabetic() || c == '\'' || c == '`' {
                        self.marks.insert(if c == '`' { '\'' } else { c }, p);
                    }
                }
            }
            Char('q') => match (&self.recording, arg) {
                (Some(_), _) => {
                    let (r, mut keys) = self.recording.take().unwrap();
                    // the q that stopped it
                    keys.pop();
                    self.regs.insert(
                        r,
                        Reg {
                            text: keys_to_string(&keys),
                            linewise: false,
                        },
                    );
                }
                (None, Some(Char(c))) if c.is_ascii_alphanumeric() || c == '"' => {
                    let r = c.to_ascii_lowercase();
                    self.recording = Some((r, Vec::new()));
                }
                _ => {}
            },
            Char('@') => {
                let Some(Char(c)) = arg else { return };
                let r = if c == '@' {
                    match self.last_macro {
                        Some(r) => r,
                        None => return,
                    }
                } else if c == ':' {
                    if let Some(last) = self
                        .history
                        .iter()
                        .rev()
                        .find(|h| h.starts_with(':'))
                        .cloned()
                    {
                        for _ in 0..n {
                            self.ex(doc, &last[1..], env, fx);
                        }
                    }
                    return;
                } else {
                    c.to_ascii_lowercase()
                };
                self.last_macro = Some(r);
                let Some(reg) = self.regs.get(&r).cloned() else {
                    return;
                };
                let keys = string_to_keys(&reg.text);
                for _ in 0..n {
                    self.replay(doc, &keys, env, fx);
                }
            }
            Char('&') => {
                if let Some((pat, rep, _)) = self.last_sub.clone() {
                    self.substitute(doc, line, line, &pat, &rep, "", env, fx);
                }
            }
            Char('Z') => match arg {
                Some(Char('Z')) => fx.ex.push("x".into()),
                Some(Char('Q')) => fx.ex.push("q!".into()),
                _ => {}
            },
            Ctrl('e') | Ctrl('y') => {
                let top = env.visible.0;
                let last = doc.len_lines().saturating_sub(1);
                let rows = env.visible.1.saturating_sub(env.visible.0).max(1);
                let t = if k == Ctrl('e') {
                    (top + n).min(last)
                } else {
                    top.saturating_sub(n)
                };
                fx.scroll_top = Some(t);
                // keep the caret on the screen
                let bottom = t + rows.saturating_sub(1);
                if line < t {
                    doc.set_caret(pos_at(doc, t, col, false), false);
                } else if line > bottom {
                    doc.set_caret(pos_at(doc, bottom.min(last), col, false), false);
                }
            }
            Ctrl('a') | Ctrl('x') => {
                let delta = if k == Ctrl('a') {
                    n as i64
                } else {
                    -(n as i64)
                };
                self.increment(doc, line, col, delta);
            }
            Esc | Ctrl('[') => {
                if doc.has_multiple() {
                    let c = doc.sel.caret;
                    doc.set_caret(c, false);
                }
                fx.dismiss = true;
            }
            Enter => {
                if let Some((p, _)) = self.motion(doc, Motion::NextLine, count, p, env, fx, None) {
                    doc.set_caret(p, false);
                }
            }
            _ => {
                let _ = keys;
            }
        }
    }

    /// The g commands that are not operators or motions.
    fn g_command(
        &mut self,
        doc: &mut Document,
        c: char,
        n: usize,
        count: Option<usize>,
        env: &Env,
        fx: &mut Effects,
    ) {
        let _ = count;
        let visual = self.mode.is_visual();
        let p = if visual { self.cursor } else { doc.sel.caret };
        match c {
            'v' => {
                if let Some((m, a, cur)) = self.last_visual {
                    self.mode = m;
                    self.anchor = a.min(doc.len_chars());
                    self.cursor = cur.min(doc.len_chars());
                }
            }
            'i' => {
                let q = self
                    .marks
                    .get(&'^')
                    .copied()
                    .unwrap_or(p)
                    .min(doc.len_chars());
                doc.set_caret(q, false);
                if !env.read_only {
                    self.enter_insert(doc, Mode::Insert, n, fx);
                }
            }
            'I' => {
                let s = doc.line_start(doc.line_of(p));
                doc.set_caret(s, false);
                if !env.read_only {
                    self.enter_insert(doc, Mode::Insert, n, fx);
                }
            }
            'J' => {
                if !env.read_only {
                    let line = doc.line_of(p);
                    self.join(doc, line, n.max(2), false)
                }
            }
            'p' | 'P' => {
                if !env.read_only {
                    self.put(doc, None, n, c == 'p', true, env, fx)
                }
            }
            't' => fx.ex.push("tabnext".into()),
            'T' => fx.ex.push("tabprevious".into()),
            _ => {}
        }
    }

    /// The commands of Visual mode besides motions and operators.
    #[allow(clippy::too_many_arguments)]
    fn visual_act(
        &mut self,
        doc: &mut Document,
        reg: Option<char>,
        count: Option<usize>,
        k: VKey,
        arg: Option<VKey>,
        env: &Env,
        fx: &mut Effects,
    ) {
        let n = count.unwrap_or(1).max(1);
        let edits = matches!(
            k,
            Char(
                'x' | 'X'
                    | 'D'
                    | 's'
                    | 'S'
                    | 'C'
                    | 'R'
                    | 'r'
                    | 'J'
                    | 'p'
                    | 'P'
                    | 'u'
                    | 'U'
                    | '~'
                    | 'I'
                    | 'A'
            ) | Delete
        );
        if env.read_only && edits {
            fx.message = Some("E21: Cannot make changes, 'modifiable' is off".into());
            return;
        }
        let mode = self.mode;
        match k {
            Esc | Ctrl('[') | Ctrl('c') => {
                self.leave_visual(doc);
                let c = self.cursor.min(doc.len_chars());
                doc.set_caret(c, false);
            }
            Char('v') | Char('V') | Ctrl('v') | Ctrl('q') => {
                let m = match k {
                    Char('v') => Mode::Visual,
                    Char('V') => Mode::VisualLine,
                    _ => Mode::VisualBlock,
                };
                if m == self.mode {
                    self.leave_visual(doc);
                    let c = self.cursor.min(doc.len_chars());
                    doc.set_caret(c, false);
                } else {
                    self.mode = m;
                }
            }
            Char('o') => std::mem::swap(&mut self.anchor, &mut self.cursor),
            Char('O') if mode == Mode::VisualBlock => {
                let (la, ca) = lc(doc, self.anchor);
                let (lc_, cc) = lc(doc, self.cursor);
                self.anchor = pos_at(doc, la, cc, true);
                self.cursor = pos_at(doc, lc_, ca, true);
            }
            Char('O') => std::mem::swap(&mut self.anchor, &mut self.cursor),
            Char('x') | Delete => self.visual_op(doc, reg, Op::Delete, n, env, fx),
            Char('X') | Char('D') => {
                if mode == Mode::VisualBlock && k == Char('D') {
                    self.desired = Some(usize::MAX);
                } else {
                    self.mode = Mode::VisualLine;
                }
                self.visual_op(doc, reg, Op::Delete, n, env, fx)
            }
            Char('s') => self.visual_op(doc, reg, Op::Change, n, env, fx),
            Char('S') | Char('R') => {
                self.mode = Mode::VisualLine;
                self.visual_op(doc, reg, Op::Change, n, env, fx)
            }
            Char('C') => {
                if mode == Mode::VisualBlock {
                    self.desired = Some(usize::MAX);
                } else {
                    self.mode = Mode::VisualLine;
                }
                self.visual_op(doc, reg, Op::Change, n, env, fx)
            }
            Char('Y') => {
                if mode != Mode::VisualBlock {
                    self.mode = Mode::VisualLine;
                }
                self.visual_op(doc, reg, Op::Yank, n, env, fx)
            }
            Char('u') => self.visual_op(doc, reg, Op::Lower, n, env, fx),
            Char('U') => self.visual_op(doc, reg, Op::Upper, n, env, fx),
            Char('~') => self.visual_op(doc, reg, Op::Toggle, n, env, fx),
            Char('J') => {
                let r = self.visual_range(doc);
                self.leave_visual(doc);
                self.join(doc, r.l1, (r.l2 - r.l1 + 1).max(2), true);
            }
            Char('r') => {
                let Some(Char(c)) = arg else { return };
                let r = self.visual_range(doc);
                self.leave_visual(doc);
                let rep = |t: String| -> String {
                    t.chars()
                        .map(|x| if x == '\n' || x == '\r' { x } else { c })
                        .collect()
                };
                match r.kind {
                    RangeKind::Block => {
                        for l in r.l1..=r.l2 {
                            let s = doc.line_start(l);
                            let len = doc.line_end(l) - s;
                            if r.c1 < len {
                                let (a, b) = (s + r.c1, s + (r.c2 + 1).min(len));
                                let t = rep(doc.slice(a, b));
                                doc.replace_range(a, b, &t);
                            }
                        }
                    }
                    _ => {
                        let (a, b) = match r.kind {
                            RangeKind::Line => (doc.line_start(r.l1), doc.line_end(r.l2)),
                            _ => (r.start, r.end),
                        };
                        let t = rep(doc.slice(a, b));
                        doc.replace_range(a, b, &t);
                    }
                }
                let s = match r.kind {
                    RangeKind::Block => doc.line_start(r.l1) + r.c1,
                    RangeKind::Line => doc.line_start(r.l1),
                    RangeKind::Char => r.start,
                };
                doc.set_caret(s, false);
            }
            Char('p') | Char('P') => {
                let Some(text) = self.register(reg, env) else {
                    return;
                };
                let r = self.visual_range(doc);
                self.leave_visual(doc);
                // the replaced text goes to the unnamed register (p), not (P)
                if k == Char('p') {
                    let old = self.range_text(doc, &r);
                    self.store(None, old, r.kind == RangeKind::Line, false, fx);
                }
                let saved = self.regs.get(&'"').cloned();
                match r.kind {
                    RangeKind::Line => {
                        delete_lines(doc, r.l1, r.l2);
                        let mut t = text.text.clone();
                        if !text.linewise {
                            t.push('\n');
                        }
                        insert_lines_before(doc, r.l1, &t.repeat(n));
                        let p = first_non_blank(doc, r.l1);
                        doc.set_caret(p, false);
                    }
                    _ => {
                        let (a, b) = (r.start, r.end);
                        if r.kind == RangeKind::Block {
                            for l in (r.l1..=r.l2).rev() {
                                let s = doc.line_start(l);
                                let len = doc.line_end(l) - s;
                                if r.c1 < len {
                                    doc.replace_range(s + r.c1, s + (r.c2 + 1).min(len), "");
                                }
                            }
                            let s = doc.line_start(r.l1) + r.c1;
                            doc.set_caret(s, false);
                        } else {
                            doc.replace_range(a, b, "");
                            doc.set_caret(a, false);
                        }
                        let at_ = doc.sel.caret;
                        if text.linewise {
                            let eol = doc.eol.as_str().to_string();
                            let t = to_doc(&text.text.repeat(n), &eol);
                            doc.replace_range(
                                at_,
                                at_,
                                &format!("{eol}{}", t.trim_end_matches(['\n', '\r'])),
                            );
                            let l = doc.line_of(at_) + 1;
                            doc.set_caret(first_non_blank(doc, l), false);
                        } else {
                            let eol = doc.eol.as_str().to_string();
                            let t = to_doc(&text.text.repeat(n), &eol);
                            doc.replace_range(at_, at_, &t);
                            let e = at_ + t.chars().count();
                            doc.set_caret(e.saturating_sub(1).max(at_), false);
                        }
                    }
                }
                if k == Char('P') {
                    if let Some(s) = saved {
                        self.regs.insert('"', s);
                    }
                }
            }
            Char('I') | Char('A') if mode == Mode::VisualBlock => {
                let r = self.block_range(doc);
                self.leave_visual(doc);
                let col = if k == Char('I') {
                    r.c1
                } else {
                    r.c2.saturating_add(1)
                };
                if k == Char('A') && self.desired == Some(usize::MAX) {
                    // $A: at the end of every line
                    let mut sels = Vec::new();
                    for l in r.l1..=r.l2 {
                        let e = doc.line_end(l);
                        sels.push(Selection {
                            anchor: e,
                            caret: e,
                        });
                    }
                    let main = sels.remove(0);
                    doc.set_selections(main, sels);
                } else {
                    self.block_carets(doc, r.l1, r.l2, col, k == Char('A'));
                }
                self.enter_insert_keep(doc, Mode::Insert, fx);
                self.change = None;
            }
            Char('I') | Char('A') => {
                let r = self.visual_range(doc);
                self.leave_visual(doc);
                let p = if k == Char('I') {
                    match r.kind {
                        RangeKind::Line => first_non_blank(doc, r.l1),
                        _ => r.start,
                    }
                } else {
                    match r.kind {
                        RangeKind::Line => doc.line_end(r.l2),
                        _ => r.end,
                    }
                };
                doc.set_caret(p, false);
                self.enter_insert(doc, Mode::Insert, 1, fx);
            }
            Char(':') => {
                self.leave_visual(doc);
                let c = self.cursor.min(doc.len_chars());
                doc.set_caret(c, false);
                self.cmdline = Some((':', "'<,'>".into()));
                self.cmdline_hist = self.history.len();
            }
            Char('/') | Char('?') => {
                self.cmdline = Some((if k == Char('/') { '/' } else { '?' }, String::new()));
                self.cmdline_hist = self.history.len();
            }
            Char('g') => {}
            Ctrl('a') | Ctrl('x') => {
                let r = self.visual_range(doc);
                self.leave_visual(doc);
                let delta = if k == Ctrl('a') {
                    n as i64
                } else {
                    -(n as i64)
                };
                for l in r.l1..=r.l2 {
                    let c = if r.kind == RangeKind::Line {
                        0
                    } else if l == r.l1 {
                        r.start - doc.line_start(l)
                    } else {
                        0
                    };
                    self.increment(doc, l, c, delta);
                }
                doc.set_caret(doc.line_start(r.l1), false);
            }
            _ => {}
        }
    }

    fn visual_op(
        &mut self,
        doc: &mut Document,
        reg: Option<char>,
        op: Op,
        n: usize,
        env: &Env,
        fx: &mut Effects,
    ) {
        let r = self.visual_range(doc);
        self.leave_visual(doc);
        self.operate(doc, reg, op, r, n, env, fx, true);
    }

    /// iw, a(... in Visual mode: the selection grows to the object.
    fn visual_object(&mut self, doc: &mut Document, c: char, inner: bool, n: usize) {
        let Some(r) = object(doc, self.cursor, c, inner, n) else {
            return;
        };
        if r.kind == RangeKind::Line {
            self.mode = Mode::VisualLine;
            self.anchor = doc.line_start(r.l1);
            self.cursor = doc.line_start(r.l2);
        } else {
            if self.mode == Mode::VisualLine {
                self.mode = Mode::Visual;
            }
            if self.anchor == self.cursor || self.anchor > r.start {
                self.anchor = r.start;
            }
            self.cursor = r.end.saturating_sub(1).max(r.start);
        }
    }

    /// p and P (gp, gP: the caret after the text).
    #[allow(clippy::too_many_arguments)]
    fn put(
        &mut self,
        doc: &mut Document,
        reg: Option<char>,
        n: usize,
        after: bool,
        gp: bool,
        env: &Env,
        fx: &mut Effects,
    ) {
        let Some(r) = self.register(reg, env) else {
            fx.message = Some(format!("E353: Nothing in register {}", reg.unwrap_or('"')));
            return;
        };
        let eol = doc.eol.as_str().to_string();
        let p = doc.sel.caret;
        let line = doc.line_of(p);
        if r.linewise {
            let text = r.text.repeat(n);
            let at_line = if after { line + 1 } else { line };
            insert_lines_before(doc, at_line, &text);
            let count = text.matches('\n').count();
            let q = if gp {
                doc.line_start((at_line + count).min(doc.len_lines() - 1))
            } else {
                first_non_blank(doc, at_line.min(doc.len_lines() - 1))
            };
            doc.set_caret(q, false);
        } else {
            let text = to_doc(&r.text.repeat(n), &eol);
            let e = doc.line_end(line);
            let at_ = if after && p < e { p + 1 } else { p };
            doc.replace_range(at_, at_, &text);
            let len = text.chars().count();
            let q = if gp {
                at_ + len
            } else {
                (at_ + len).saturating_sub(1).max(at_)
            };
            doc.set_caret(q, false);
        }
    }

    /// J: joins `n` lines from `line`, with a space between when `spaces`.
    fn join(&mut self, doc: &mut Document, line: usize, n: usize, spaces: bool) {
        let mut caret = doc.sel.caret;
        for _ in 1..n {
            if line + 1 >= doc.len_lines() {
                break;
            }
            let e = doc.line_end(line);
            let next = line + 1;
            let ns = doc.line_start(next);
            let ind = leading_ws(doc, next);
            let rest = doc.line_text(next);
            let rest = rest.trim_start();
            let cur = doc.line_text(line);
            let sep = if !spaces
                || rest.is_empty()
                || rest.starts_with(')')
                || cur.is_empty()
                || cur.ends_with(' ')
                || cur.ends_with('\t')
            {
                ""
            } else {
                " "
            };
            doc.replace_range(e, ns + if spaces { ind } else { 0 }, sep);
            caret = e;
        }
        doc.set_caret(caret, false);
    }

    /// Ctrl+A, Ctrl+X: adds `delta` to the number at or after column `col`.
    fn increment(&mut self, doc: &mut Document, line: usize, col: usize, delta: i64) {
        let t: Vec<char> = doc.line_text(line).chars().collect();
        let s = doc.line_start(line);
        // the number the caret is on, or the next one
        let mut i = col.min(t.len());
        while i > 0
            && t.get(i).is_some_and(|c| c.is_ascii_hexdigit())
            && t[i - 1].is_ascii_alphanumeric()
        {
            i -= 1;
        }
        let start = (i..t.len()).find(|&j| t[j].is_ascii_digit());
        let Some(mut a) = start else { return };
        // 0x hex
        if t[a] == '0'
            && t.get(a + 1).is_some_and(|c| *c == 'x' || *c == 'X')
            && t.get(a + 2).is_some_and(|c| c.is_ascii_hexdigit())
        {
            let mut b = a + 2;
            while b < t.len() && t[b].is_ascii_hexdigit() {
                b += 1;
            }
            let digits: String = t[a + 2..b].iter().collect();
            let Ok(v) = i64::from_str_radix(&digits, 16) else {
                return;
            };
            let upper = digits.chars().any(|c| c.is_ascii_uppercase());
            let nv = v.wrapping_add(delta).max(0);
            let mut out = format!("{:0width$x}", nv, width = digits.len());
            if upper {
                out = out.to_uppercase();
            }
            doc.replace_range(s + a + 2, s + b, &out);
            doc.set_caret(s + a + 2 + out.len() - 1, false);
            return;
        }
        let mut b = a;
        while b < t.len() && t[b].is_ascii_digit() {
            b += 1;
        }
        if a > 0 && t[a - 1] == '-' {
            a -= 1;
        }
        let digits: String = t[a..b].iter().collect();
        let Ok(v) = digits.parse::<i64>() else { return };
        let out = v.saturating_add(delta).to_string();
        doc.replace_range(s + a, s + b, &out);
        doc.set_caret(s + a + out.chars().count() - 1, false);
    }

    /// Plays keys (`.`, macros, `:normal`) without the editor.
    fn replay(&mut self, doc: &mut Document, keys: &[VKey], env: &Env, fx: &mut Effects) {
        if self.replaying > 20 {
            return;
        }
        self.replaying += 1;
        for k in keys {
            self.feed(doc, *k, false, env, fx);
        }
        self.replaying -= 1;
    }

    // ----- search ----------------------------------------------------------

    /// The next match of the Vim pattern `pat` from `from` (wrapping around).
    fn search(
        &self,
        doc: &Document,
        pat: &str,
        fwd: bool,
        from: usize,
        fx: &mut Effects,
    ) -> Option<usize> {
        let re = match self.regex(pat) {
            Ok(r) => r,
            Err(e) => {
                fx.message = Some(format!("E486: Pattern not found: {pat} ({e})"));
                return None;
            }
        };
        let text = doc.text();
        let mut starts = Vec::new();
        let mut at_ = 0;
        while at_ <= text.len() {
            match re.find_from_pos(&text, at_) {
                Ok(Some(m)) => {
                    starts.push(m.start());
                    at_ = if m.end() > m.start() {
                        m.end()
                    } else {
                        next_boundary(&text, m.start())
                    };
                }
                _ => break,
            }
            if starts.len() > 1_000_000 {
                break;
            }
        }
        if starts.is_empty() {
            fx.message = Some(format!("E486: Pattern not found: {pat}"));
            return None;
        }
        let to_char = |b: usize| text[..b].chars().count();
        let positions: Vec<usize> = {
            // byte offsets to chars, in one pass
            let mut out = Vec::with_capacity(starts.len());
            let mut chars = 0;
            let mut last = 0;
            for s in &starts {
                chars += text[last..*s].chars().count();
                last = *s;
                out.push(chars);
            }
            out
        };
        let _ = to_char;
        let found = if fwd {
            positions.iter().find(|&&p| p > from).copied().or_else(|| {
                fx.message = Some("search hit BOTTOM, continuing at TOP".into());
                positions.first().copied()
            })
        } else {
            positions
                .iter()
                .rev()
                .find(|&&p| p < from)
                .copied()
                .or_else(|| {
                    fx.message = Some("search hit TOP, continuing at BOTTOM".into());
                    positions.last().copied()
                })
        };
        found
    }

    fn regex(&self, pat: &str) -> Result<fancy_regex::Regex, String> {
        let (body, mut icase) = translate_pattern(pat);
        if icase.is_none() && self.ignorecase {
            let upper = self.smartcase && pat.chars().any(|c| c.is_uppercase());
            icase = Some(!upper);
        }
        let src = if icase == Some(true) {
            format!("(?im){body}")
        } else {
            format!("(?m){body}")
        };
        fancy_regex::Regex::new(&src).map_err(|e| e.to_string())
    }

    fn history_push(&mut self, s: String) {
        if s.len() > 1 {
            self.history.retain(|h| *h != s);
            self.history.push(s);
            if self.history.len() > 100 {
                self.history.remove(0);
            }
        }
    }

    // ----- the command line --------------------------------------------------

    fn cmdline_key(&mut self, doc: &mut Document, key: VKey, env: &Env, fx: &mut Effects) {
        let Some((kind, mut text)) = self.cmdline.take() else {
            return;
        };
        match key {
            Esc | Ctrl('[') | Ctrl('c') => {
                self.cmdline_op = None;
                return;
            }
            Backspace | Ctrl('h') => {
                if text.pop().is_none() {
                    self.cmdline_op = None;
                    return;
                }
            }
            Ctrl('u') => text.clear(),
            Ctrl('w') => {
                let t = text.trim_end_matches(|c: char| !c.is_alphanumeric());
                let t = t.trim_end_matches(|c: char| c.is_alphanumeric());
                text = t.to_string();
            }
            Up | Down => {
                let same: Vec<usize> = self
                    .history
                    .iter()
                    .enumerate()
                    .filter(|(_, h)| {
                        h.starts_with(match kind {
                            ':' => ':',
                            _ => '/',
                        })
                    })
                    .map(|(i, _)| i)
                    .collect();
                let cur = same
                    .iter()
                    .position(|&i| i >= self.cmdline_hist)
                    .unwrap_or(same.len());
                let next = if key == Up {
                    cur.checked_sub(1)
                } else {
                    Some(cur + 1)
                };
                match next.and_then(|i| same.get(i).map(|&h| (i, h))) {
                    Some((_, h)) => {
                        self.cmdline_hist = h;
                        text = self.history[h][1..].to_string();
                    }
                    None if key == Down => {
                        self.cmdline_hist = self.history.len();
                        text.clear();
                    }
                    None => {}
                }
            }
            Char(c) => text.push(c),
            Tab => text.push('\t'),
            Enter => {
                self.run_cmdline(doc, kind, &text, env, fx);
                return;
            }
            _ => {}
        }
        self.cmdline = Some((kind, text));
    }

    /// Adds text to the command line (a paste).
    pub fn cmdline_paste(&mut self, t: &str) {
        if let Some((_, text)) = &mut self.cmdline {
            text.push_str(&t.replace(['\r', '\n'], " "));
        }
    }

    fn run_cmdline(
        &mut self,
        doc: &mut Document,
        kind: char,
        text: &str,
        env: &Env,
        fx: &mut Effects,
    ) {
        match kind {
            ':' => {
                self.history_push(format!(":{text}"));
                if self.replaying == 0 {
                    // `.` does not repeat a command line, @: does
                }
                doc.begin_undo_group();
                self.ex(doc, text, env, fx);
                doc.end_undo_group();
                if self.mode.is_visual() {
                    self.mode = Mode::Normal;
                }
            }
            _ => {
                let fwd = kind == '/';
                let pat = if text.is_empty() {
                    match &self.last_search {
                        Some((p, _)) => p.clone(),
                        None => {
                            fx.message = Some("E35: No previous regular expression".into());
                            return;
                        }
                    }
                } else {
                    text.to_string()
                };
                // an offset (/foo/e) is not supported: the pattern alone
                self.last_search = Some((pat.clone(), fwd));
                self.history_push(format!("/{pat}"));
                let visual = self.mode.is_visual();
                let from = if visual { self.cursor } else { doc.sel.caret };
                let Some(to) = self.search(doc, &pat, fwd, from, fx) else {
                    self.cmdline_op = None;
                    return;
                };
                self.marks.insert('\'', from);
                if let Some((reg, _count, op)) = self.cmdline_op.take() {
                    let (a, b) = (from.min(to), from.max(to));
                    doc.begin_undo_group();
                    self.operate(doc, reg, op, char_range(doc, a, b), 1, env, fx, false);
                    doc.end_undo_group();
                } else if visual {
                    self.cursor = to;
                } else {
                    doc.set_caret(to, false);
                }
            }
        }
    }

    /// Runs an Ex command (what follows the `:`).
    pub fn ex(&mut self, doc: &mut Document, text: &str, env: &Env, fx: &mut Effects) {
        let text = text.trim_start_matches([' ', ':']);
        if text.is_empty() {
            return;
        }
        let cur = doc.line_of(if self.mode.is_visual() {
            self.cursor
        } else {
            doc.sel.caret
        });
        let last = doc.len_lines() - 1;
        let (range, rest) = match parse_range(text, cur, last, &self.marks, doc) {
            Ok(r) => r,
            Err(e) => {
                fx.message = Some(e);
                return;
            }
        };
        let rest = rest.trim_start();
        // a line number alone: go there
        if rest.is_empty() {
            if let Some((_, l2)) = range {
                self.marks.insert('\'', doc.sel.caret);
                let p = first_non_blank(doc, l2.min(last));
                doc.set_caret(p, false);
            }
            return;
        }
        let name_len = if rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            rest.find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(rest.len())
        } else {
            rest.chars().next().map(|c| c.len_utf8()).unwrap_or(0)
        };
        let (name, mut args) = rest.split_at(name_len);
        let bang = args.starts_with('!');
        if bang {
            args = &args[1..];
        }
        let args = args.trim();
        let (l1, l2) = range.unwrap_or((cur, cur));
        let (l1, l2) = (l1.min(l2).min(last), l1.max(l2).min(last));
        let changes = matches!(
            name,
            "s" | "su"
                | "substitute"
                | "d"
                | "de"
                | "del"
                | "delete"
                | ">"
                | "<"
                | "j"
                | "join"
                | "norm"
                | "normal"
                | "sor"
                | "sort"
                | "g"
                | "global"
                | "v"
                | "vglobal"
                | "m"
                | "move"
                | "t"
                | "co"
                | "copy"
                | "u"
                | "undo"
                | "red"
                | "redo"
        );
        if env.read_only && changes {
            fx.message = Some("E21: Cannot make changes, 'modifiable' is off".into());
            return;
        }
        match name {
            "s" | "su" | "substitute" | "&" => {
                let (pat, rep, flags) = if name == "&"
                    || args.is_empty()
                    || args.starts_with(|c: char| c.is_ascii_alphabetic() || c == '&')
                {
                    match self.last_sub.clone() {
                        Some((p, r, f)) => {
                            let extra = args.trim_start_matches('&');
                            (
                                p,
                                r,
                                if extra.is_empty() && args.starts_with('&') {
                                    f
                                } else {
                                    extra.to_string()
                                },
                            )
                        }
                        None => {
                            fx.message = Some("E35: No previous regular expression".into());
                            return;
                        }
                    }
                } else {
                    let (p, r, f) = split_sub(args);
                    let p = if p.is_empty() {
                        match &self.last_search {
                            Some((s, _)) => s.clone(),
                            None => {
                                fx.message = Some("E35: No previous regular expression".into());
                                return;
                            }
                        }
                    } else {
                        p
                    };
                    (p, r, f)
                };
                self.last_sub = Some((pat.clone(), rep.clone(), flags.clone()));
                self.last_search = Some((pat.clone(), true));
                self.substitute(doc, l1, l2, &pat, &rep, &flags, env, fx);
            }
            "d" | "de" | "del" | "delete" => {
                let reg = args.chars().next().filter(|c| is_reg(*c));
                let r = line_range(doc, l1, l2);
                self.operate(doc, reg, Op::Delete, r, 1, env, fx, false);
            }
            "y" | "ya" | "yank" => {
                let reg = args.chars().next().filter(|c| is_reg(*c));
                let r = line_range(doc, l1, l2);
                let caret = doc.sel.caret;
                self.operate(doc, reg, Op::Yank, r, 1, env, fx, true);
                doc.set_caret(caret, false);
            }
            ">" | "<" => {
                let times = 1 + args.chars().filter(|c| c.to_string() == name).count();
                let op = if name == ">" { Op::Indent } else { Op::Outdent };
                self.operate(
                    doc,
                    None,
                    op,
                    line_range(doc, l1, l2),
                    times,
                    env,
                    fx,
                    false,
                );
            }
            "j" | "join" => {
                let n = if range.is_some() && l2 > l1 {
                    l2 - l1 + 1
                } else {
                    2
                };
                self.join(doc, l1, n, !bang);
            }
            "m" | "move" | "t" | "co" | "copy" => {
                let Ok((Some((_, to)), _)) =
                    parse_range(args, cur, last, &self.marks, doc).map(|(r, s)| (r, s.to_string()))
                else {
                    fx.message = Some("E14: Invalid address".into());
                    return;
                };
                let text = self.range_text(doc, &line_range(doc, l1, l2));
                let target_after = if args.trim() == "0" { None } else { Some(to) };
                if matches!(name, "m" | "move") {
                    if let Some(t) = target_after {
                        if t >= l1 && t < l2 {
                            fx.message =
                                Some("E134: Cannot move a range of lines into itself".into());
                            return;
                        }
                    }
                    delete_lines(doc, l1, l2);
                    let n = l2 - l1 + 1;
                    let dest = match target_after {
                        None => 0,
                        Some(t) if t > l2 => t + 1 - n,
                        Some(t) => t + 1,
                    };
                    insert_lines_before(doc, dest, &text);
                    let p = first_non_blank(doc, dest + n - 1);
                    doc.set_caret(p, false);
                } else {
                    let dest = target_after.map_or(0, |t| t + 1);
                    insert_lines_before(doc, dest, &text);
                    let n = l2 - l1 + 1;
                    let p = first_non_blank(doc, dest + n - 1);
                    doc.set_caret(p, false);
                }
            }
            "norm" | "normal" => {
                let keys = string_to_keys(args);
                let lines: Vec<usize> = if range.is_some() {
                    (l1..=l2).collect()
                } else {
                    vec![cur]
                };
                // from the last line up, so earlier lines stay where they are
                let anchors: Vec<usize> = lines.iter().map(|&l| doc.line_start(l)).collect();
                let _ = anchors;
                let mut offset: isize = 0;
                for &l in &lines {
                    let line = (l as isize + offset).max(0) as usize;
                    if line >= doc.len_lines() {
                        break;
                    }
                    let before = doc.len_lines() as isize;
                    self.mode = Mode::Normal;
                    let s = doc.line_start(line);
                    doc.set_caret(s, false);
                    self.replay(doc, &keys, env, fx);
                    if self.mode.is_insert() {
                        self.feed(doc, Esc, false, env, fx);
                    }
                    if self.mode.is_visual() {
                        self.leave_visual(doc);
                    }
                    self.cmdline = None;
                    self.pending.clear();
                    offset += doc.len_lines() as isize - before;
                }
            }
            "g" | "global" | "v" | "vglobal" => {
                let invert = bang || name.starts_with('v');
                let Some(delim) = args.chars().next() else {
                    fx.message = Some("E35: No previous regular expression".into());
                    return;
                };
                let body = &args[delim.len_utf8()..];
                let (pat, cmd) = match find_unescaped(body, delim) {
                    Some(i) => (&body[..i], body[i + delim.len_utf8()..].trim()),
                    None => (body, ""),
                };
                let pat = if pat.is_empty() {
                    self.last_search
                        .as_ref()
                        .map(|s| s.0.clone())
                        .unwrap_or_default()
                } else {
                    pat.to_string()
                };
                let re = match self.regex(&pat) {
                    Ok(r) => r,
                    Err(e) => {
                        fx.message = Some(e);
                        return;
                    }
                };
                self.last_search = Some((pat.clone(), true));
                let (g1, g2) = if range.is_some() { (l1, l2) } else { (0, last) };
                let lines: Vec<usize> = (g1..=g2)
                    .filter(|&l| re.is_match(&doc.line_text(l)).unwrap_or(false) != invert)
                    .collect();
                let cmd = if cmd.is_empty() { "p" } else { cmd };
                if cmd == "p" || cmd == "print" {
                    fx.message = Some(crate::said!("{} matching lines", lines.len()));
                    return;
                }
                for &l in lines.iter().rev() {
                    if l >= doc.len_lines() {
                        continue;
                    }
                    let line_cmd = format!("{}{}", l + 1, cmd);
                    self.ex(doc, &line_cmd, env, fx);
                }
            }
            "sor" | "sort" => {
                let (a, b) = if range.is_some() { (l1, l2) } else { (0, last) };
                let mut lines: Vec<String> = (a..=b).map(|l| doc.line_text(l)).collect();
                let icase = args.contains('i');
                let numeric = args.contains('n');
                let unique = args.contains('u');
                if numeric {
                    let num = |s: &str| -> f64 {
                        let t: String = s
                            .chars()
                            .skip_while(|c| !c.is_ascii_digit() && *c != '-')
                            .take_while(|c| c.is_ascii_digit() || *c == '-' || *c == '.')
                            .collect();
                        t.parse().unwrap_or(f64::MIN)
                    };
                    lines.sort_by(|x, y| {
                        num(x)
                            .partial_cmp(&num(y))
                            .unwrap_or(std::cmp::Ordering::Equal)
                    });
                } else if icase {
                    lines.sort_by_key(|s| s.to_lowercase());
                } else {
                    lines.sort();
                }
                if bang {
                    lines.reverse();
                }
                if unique {
                    lines.dedup_by(|x, y| {
                        if icase {
                            x.eq_ignore_ascii_case(y)
                        } else {
                            x == y
                        }
                    });
                }
                let eol = doc.eol.as_str();
                let s = doc.line_start(a);
                let e = doc.line_end(b);
                doc.replace_range(s, e, &lines.join(eol));
                doc.set_caret(s, false);
            }
            "u" | "un" | "undo" => fx.ex.push("undo".into()),
            "red" | "redo" => fx.ex.push("redo".into()),
            "noh" | "nohlsearch" => {}
            "ma" | "mark" | "k" => {
                if let Some(c) = args.chars().next().filter(|c| c.is_ascii_alphabetic()) {
                    let p = doc.line_start(l2);
                    self.marks.insert(c, p);
                }
            }
            "se" | "set" => {
                for opt in args.split_whitespace() {
                    match opt {
                        "ic" | "ignorecase" => self.ignorecase = true,
                        "noic" | "noignorecase" => self.ignorecase = false,
                        "scs" | "smartcase" => self.smartcase = true,
                        "noscs" | "nosmartcase" => self.smartcase = false,
                        _ => fx.ex.push(format!("set {opt}")),
                    }
                }
            }
            "reg" | "registers" | "di" | "display" => {
                let mut names: Vec<&char> = self.regs.keys().collect();
                names.sort();
                let list: Vec<String> = names
                    .iter()
                    .map(|c| {
                        let t: String = self.regs[c].text.chars().take(20).collect();
                        format!("\"{c} {}", t.replace('\n', "^J"))
                    })
                    .collect();
                fx.message = Some(if list.is_empty() {
                    crate::native_lang::ui("No registers").into_owned()
                } else {
                    list.join("   ")
                });
            }
            _ => {
                let mut cmd = String::from(name);
                if bang {
                    cmd.push('!');
                }
                if !args.is_empty() {
                    cmd.push(' ');
                    cmd.push_str(args);
                }
                fx.ex.push(cmd);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn substitute(
        &mut self,
        doc: &mut Document,
        l1: usize,
        l2: usize,
        pat: &str,
        rep: &str,
        flags: &str,
        env: &Env,
        fx: &mut Effects,
    ) {
        let _ = env;
        let mut this = Vim {
            ignorecase: self.ignorecase,
            smartcase: self.smartcase,
            ..Default::default()
        };
        if flags.contains('i') {
            this.ignorecase = true;
            this.smartcase = false;
        }
        if flags.contains('I') {
            this.ignorecase = false;
        }
        let re = match this.regex(pat) {
            Ok(r) => r,
            Err(e) => {
                fx.message = Some(format!("E486: Pattern not found: {pat} ({e})"));
                return;
            }
        };
        let all = flags.contains('g');
        let eol = doc.eol.as_str().to_string();
        let rep = translate_replacement(rep, &eol);
        let mut count = 0;
        let mut last_line = None;
        for l in (l1..=l2.min(doc.len_lines() - 1)).rev() {
            let t = doc.line_text(l);
            let new = if all {
                re.replace_all(&t, rep.as_str())
            } else {
                re.replace(&t, rep.as_str())
            };
            if new != t {
                let n = if all {
                    re.find_iter(&t).filter(|m| m.is_ok()).count()
                } else {
                    1
                };
                count += n;
                let s = doc.line_start(l);
                let e = doc.line_end(l);
                doc.replace_range(s, e, &new);
                if last_line.is_none() {
                    last_line = Some(l);
                }
            }
        }
        match last_line {
            Some(l) => {
                let p = first_non_blank(doc, l);
                doc.set_caret(p, false);
                if count > 1 {
                    fx.message = Some(crate::said!("{count} substitutions"));
                }
            }
            None => fx.message = Some(format!("E486: Pattern not found: {pat}")),
        }
    }

    /// Records the operator of a `/` typed after it (d/foo).
    fn _unused(&self) {}
}

// The Insert key: `i`.
pub(crate) const INSERT_KEY: VKey = VKey::Char('\u{0}');

// ----- motions on lines ----------------------------------------------------

fn lc(doc: &Document, pos: usize) -> (usize, usize) {
    let l = doc.line_of(pos);
    (l, pos - doc.line_start(l))
}

fn at(doc: &Document, p: (usize, usize)) -> usize {
    let s = doc.line_start(p.0);
    let e = doc.line_end(p.0);
    (s + p.1).min(e)
}

fn char_at(doc: &Document, pos: usize) -> Option<char> {
    let (l, c) = lc(doc, pos);
    doc.line_text(l).chars().nth(c)
}

fn next_char(doc: &Document, pos: usize) -> usize {
    doc.next_pos(pos)
}

/// The position in `line` at column `col` (the last character at most;
/// the end of the line when `past`).
fn pos_at(doc: &Document, line: usize, col: usize, past: bool) -> usize {
    let s = doc.line_start(line);
    let e = doc.line_end(line);
    let max = if past || e == s { e } else { e - 1 };
    (s + col.min(usize::MAX - s)).min(max)
}

fn first_non_blank(doc: &Document, line: usize) -> usize {
    let s = doc.line_start(line);
    let t: Vec<char> = doc.line_text(line).chars().collect();
    if t.is_empty() {
        return s;
    }
    let i = t
        .iter()
        .position(|c| !c.is_whitespace())
        .unwrap_or(t.len() - 1);
    s + i
}

fn leading_ws(doc: &Document, line: usize) -> usize {
    doc.line_text(line)
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .count()
}

fn is_blank_line(doc: &Document, line: usize) -> bool {
    doc.line_start(line) == doc.line_end(line)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// 0 blank, 1 word, 2 punctuation (WORDs: 1 for every non-blank).
fn class(c: char, big: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if big || is_word(c) {
        1
    } else {
        2
    }
}

/// A cursor over the text by (line, column); the column after the last
/// character is the line's ending.
struct Walk<'a> {
    doc: &'a Document,
    line: usize,
    col: usize,
    text: Vec<char>,
}

impl<'a> Walk<'a> {
    fn new(doc: &'a Document, p: (usize, usize)) -> Self {
        let text: Vec<char> = doc.line_text(p.0).chars().collect();
        Walk {
            doc,
            line: p.0,
            col: p.1.min(text.len()),
            text,
        }
    }
    /// The character here; '\n' at the end of a line.
    fn ch(&self) -> char {
        self.text.get(self.col).copied().unwrap_or('\n')
    }
    fn empty_line(&self) -> bool {
        self.text.is_empty()
    }
    fn fwd(&mut self) -> bool {
        if self.col < self.text.len() {
            self.col += 1;
            true
        } else if self.line + 1 < self.doc.len_lines() {
            self.line += 1;
            self.col = 0;
            self.text = self.doc.line_text(self.line).chars().collect();
            true
        } else {
            false
        }
    }
    fn back(&mut self) -> bool {
        if self.col > 0 {
            self.col -= 1;
            true
        } else if self.line > 0 {
            self.line -= 1;
            self.text = self.doc.line_text(self.line).chars().collect();
            self.col = self.text.len();
            true
        } else {
            false
        }
    }
    fn pos(&self) -> (usize, usize) {
        (self.line, self.col)
    }
    fn at_end(&self) -> bool {
        self.col >= self.text.len() && self.line + 1 >= self.doc.len_lines()
    }
}

fn word_fwd(doc: &Document, p: (usize, usize), big: bool) -> (usize, usize) {
    let mut w = Walk::new(doc, p);
    let start = w.pos();
    let c = w.ch();
    if c != '\n' {
        let k = class(c, big);
        if k != 0 {
            while w.ch() != '\n' && class(w.ch(), big) == k {
                w.fwd();
            }
        }
    }
    loop {
        let c = w.ch();
        if c == '\n' {
            if w.empty_line() && w.pos() != start {
                break;
            }
            if w.at_end() || !w.fwd() {
                break;
            }
        } else if c.is_whitespace() {
            w.fwd();
        } else {
            break;
        }
    }
    w.pos()
}

fn word_end(doc: &Document, p: (usize, usize), big: bool) -> (usize, usize) {
    let mut w = Walk::new(doc, p);
    if !w.fwd() {
        return w.pos();
    }
    while w.ch() == '\n' || w.ch().is_whitespace() {
        if !w.fwd() {
            return w.pos();
        }
    }
    let k = class(w.ch(), big);
    loop {
        let next = w.text.get(w.col + 1).copied();
        match next {
            Some(n) if class(n, big) == k => w.col += 1,
            _ => break,
        }
    }
    w.pos()
}

fn word_back(doc: &Document, p: (usize, usize), big: bool) -> (usize, usize) {
    let mut w = Walk::new(doc, p);
    if !w.back() {
        return w.pos();
    }
    loop {
        let c = w.ch();
        if c == '\n' {
            if w.empty_line() {
                return w.pos();
            }
            if !w.back() {
                return w.pos();
            }
        } else if c.is_whitespace() {
            if !w.back() {
                return w.pos();
            }
        } else {
            break;
        }
    }
    let k = class(w.ch(), big);
    while w.col > 0 && class(w.text[w.col - 1], big) == k {
        w.col -= 1;
    }
    w.pos()
}

fn word_end_back(doc: &Document, p: (usize, usize), big: bool) -> (usize, usize) {
    let mut w = Walk::new(doc, p);
    let c = w.ch();
    if c != '\n' && !c.is_whitespace() {
        let k = class(c, big);
        while w.col > 0 && class(w.text[w.col - 1], big) == k {
            w.col -= 1;
        }
    }
    if !w.back() {
        return w.pos();
    }
    loop {
        let c = w.ch();
        if c == '\n' {
            if w.empty_line() {
                return w.pos();
            }
            if !w.back() {
                return w.pos();
            }
        } else if c.is_whitespace() {
            if !w.back() {
                return w.pos();
            }
        } else {
            return w.pos();
        }
    }
}

fn find_in_line(
    doc: &Document,
    from: usize,
    kind: char,
    ch: char,
    n: usize,
    repeat: bool,
) -> Option<usize> {
    let (line, col) = lc(doc, from);
    let t: Vec<char> = doc.line_text(line).chars().collect();
    let s = doc.line_start(line);
    let mut c = col;
    for i in 0..n {
        match kind {
            'f' | 't' => {
                // t repeated with ; skips the character right before
                let skip = if kind == 't' && (repeat || i > 0) {
                    2
                } else {
                    1
                };
                let from = c + skip;
                let found = (from.min(t.len())..t.len()).find(|&j| t[j] == ch)?;
                c = if kind == 't' { found - 1 } else { found };
            }
            _ => {
                let skip = if kind == 'T' && (repeat || i > 0) {
                    2
                } else {
                    1
                };
                let upto = c.checked_sub(skip - 1)?;
                let found = (0..upto).rev().find(|&j| t[j] == ch)?;
                c = if kind == 'T' { found + 1 } else { found };
            }
        }
    }
    Some(s + c)
}

fn find_kind(kind: char) -> Kind {
    if kind == 'f' || kind == 't' {
        Kind::Inclusive
    } else {
        Kind::Exclusive
    }
}

fn flip(kind: char) -> char {
    match kind {
        'f' => 'F',
        'F' => 'f',
        't' => 'T',
        _ => 't',
    }
}

// ----- ranges and text objects ---------------------------------------------

fn char_range(doc: &Document, a: usize, b: usize) -> Range {
    Range {
        start: a,
        end: b,
        kind: RangeKind::Char,
        l1: doc.line_of(a),
        l2: doc.line_of(b.max(a)),
        c1: 0,
        c2: 0,
    }
}

fn line_range(doc: &Document, l1: usize, l2: usize) -> Range {
    Range {
        start: doc.line_start(l1),
        end: doc.line_full_end(l2),
        kind: RangeKind::Line,
        l1,
        l2,
        c1: 0,
        c2: 0,
    }
}

fn is_object(c: char) -> bool {
    "wWsp\"'`()b[]{}B<>t".contains(c)
}

/// The text object `c` (iw, a", i(...) around `pos`.
pub(crate) fn object(doc: &Document, pos: usize, c: char, inner: bool, n: usize) -> Option<Range> {
    let (line, col) = lc(doc, pos);
    match c {
        'w' | 'W' => {
            let big = c == 'W';
            let t: Vec<char> = doc.line_text(line).chars().collect();
            if t.is_empty() {
                return Some(char_range(doc, doc.line_start(line), doc.line_start(line)));
            }
            let s = doc.line_start(line);
            let mut a = col.min(t.len() - 1);
            let mut b = a;
            let k = class(t[a], big);
            for i in 0..n {
                if i == 0 {
                    while a > 0 && class(t[a - 1], big) == k {
                        a -= 1;
                    }
                }
                let k2 = if i == 0 {
                    k
                } else {
                    class(t[b.min(t.len() - 1)], big)
                };
                while b < t.len() && class(t[b], big) == k2 {
                    b += 1;
                }
                if !inner {
                    // aw: the white space after (or before, at the end)
                    if k != 0 && b < t.len() && t[b].is_whitespace() {
                        while b < t.len() && t[b].is_whitespace() {
                            b += 1;
                        }
                    } else if k != 0 {
                        while a > 0 && t[a - 1].is_whitespace() {
                            a -= 1;
                        }
                    } else {
                        let k3 = t.get(b).map(|c| class(*c, big));
                        while b < t.len() && Some(class(t[b], big)) == k3 {
                            b += 1;
                        }
                    }
                }
                if b >= t.len() {
                    break;
                }
            }
            Some(char_range(doc, s + a, s + b))
        }
        'p' => {
            let last = doc.len_lines() - 1;
            let blank = is_blank_line(doc, line);
            let mut l1 = line;
            while l1 > 0 && is_blank_line(doc, l1 - 1) == blank {
                l1 -= 1;
            }
            let mut l2 = line;
            for i in 0..n {
                if i > 0 && l2 < last {
                    l2 += 1;
                }
                let b = is_blank_line(doc, l2);
                while l2 < last && is_blank_line(doc, l2 + 1) == b {
                    l2 += 1;
                }
                if !inner && l2 < last {
                    let b2 = is_blank_line(doc, l2 + 1);
                    l2 += 1;
                    while l2 < last && is_blank_line(doc, l2 + 1) == b2 {
                        l2 += 1;
                    }
                }
            }
            Some(line_range(doc, l1, l2))
        }
        's' => object(doc, pos, 'p', inner, n).map(|mut r| {
            // a sentence: approximated by the paragraph's text
            r.kind = RangeKind::Char;
            r.end = doc.line_end(r.l2);
            r
        }),
        '"' | '\'' | '`' => {
            let t: Vec<char> = doc.line_text(line).chars().collect();
            let s = doc.line_start(line);
            let quotes: Vec<usize> = (0..t.len())
                .filter(|&i| t[i] == c && (i == 0 || t[i - 1] != '\\'))
                .collect();
            // the pair around the caret, else the next pair
            let mut pair = None;
            for w in quotes.chunks(2) {
                if w.len() == 2 && w[0] <= col && col <= w[1] {
                    pair = Some((w[0], w[1]));
                    break;
                }
            }
            if pair.is_none() {
                for w in quotes.windows(2) {
                    if w[0] <= col && col <= w[1] {
                        pair = Some((w[0], w[1]));
                        break;
                    }
                }
            }
            if pair.is_none() {
                let i = quotes.iter().position(|&q| q > col)?;
                if i + 1 < quotes.len() {
                    pair = Some((quotes[i], quotes[i + 1]));
                }
            }
            let (a, b) = pair?;
            if inner {
                Some(char_range(doc, s + a + 1, s + b))
            } else {
                let mut e = b + 1;
                let mut st = a;
                if e < t.len() && t[e].is_whitespace() {
                    while e < t.len() && t[e].is_whitespace() {
                        e += 1;
                    }
                } else {
                    while st > 0 && t[st - 1].is_whitespace() {
                        st -= 1;
                    }
                }
                Some(char_range(doc, s + st, s + e))
            }
        }
        't' => tag_object(doc, pos, inner),
        _ => {
            let (open, close) = match c {
                '(' | ')' | 'b' => ('(', ')'),
                '[' | ']' => ('[', ']'),
                '{' | '}' | 'B' => ('{', '}'),
                '<' | '>' => ('<', '>'),
                _ => return None,
            };
            let text: Vec<char> = doc.text().chars().collect();
            let mut a = pos.min(text.len());
            let mut found = None;
            for _ in 0..n {
                // the open bracket before (or at) the caret that is not closed
                let mut depth = 0i32;
                let mut i = a as isize;
                if found.is_some() {
                    i -= 1;
                }
                if (i as usize) < text.len() && text[i as usize] == close && found.is_none() {
                    i -= 1;
                    // on the closing bracket: its own pair
                    let mut d = 0;
                    let mut j = i;
                    let mut res = None;
                    while j >= 0 {
                        let ch = text[j as usize];
                        if ch == close {
                            d += 1;
                        } else if ch == open {
                            if d == 0 {
                                res = Some(j as usize);
                                break;
                            }
                            d -= 1;
                        }
                        j -= 1;
                    }
                    let o = res?;
                    found = Some((o, pos));
                    a = o;
                    continue;
                }
                let mut o = None;
                while i >= 0 {
                    let ch = text[i as usize];
                    if ch == close && (i as usize) != a {
                        depth += 1;
                    } else if ch == open {
                        if depth == 0 {
                            o = Some(i as usize);
                            break;
                        }
                        depth -= 1;
                    }
                    i -= 1;
                }
                let o = o?;
                let mut d = 0;
                let mut j = o + 1;
                let mut cl = None;
                while j < text.len() {
                    let ch = text[j];
                    if ch == open {
                        d += 1;
                    } else if ch == close {
                        if d == 0 {
                            cl = Some(j);
                            break;
                        }
                        d -= 1;
                    }
                    j += 1;
                }
                found = Some((o, cl?));
                a = o;
            }
            let (o, cl) = found?;
            if inner {
                // a block on lines of its own: the lines between
                let (mut s, mut e) = (o + 1, cl);
                let ol = doc.line_of(o);
                let cll = doc.line_of(cl);
                if cll > ol + 1
                    && doc.line_end(ol) == o + 1
                    && doc.line_text(cll)[..].trim_start().starts_with(close)
                {
                    s = doc.line_start(ol + 1);
                    e = doc.line_full_end(cll - 1);
                    let mut r = line_range(doc, ol + 1, cll - 1);
                    r.start = s;
                    r.end = e;
                    return Some(r);
                }
                if s > e {
                    s = e;
                }
                Some(char_range(doc, s, e))
            } else {
                Some(char_range(doc, o, cl + 1))
            }
        }
    }
}

/// it / at: the XML or HTML element around the caret.
fn tag_object(doc: &Document, pos: usize, inner: bool) -> Option<Range> {
    let text = doc.text();
    let chars: Vec<char> = text.chars().collect();
    let re = fancy_regex::Regex::new(r"<(/?)([A-Za-z][\w:.-]*)[^<>]*?(/?)>").ok()?;
    // the tags, by char position
    let mut tags: Vec<(usize, usize, bool, String)> = Vec::new();
    let mut byte_to_char = Vec::with_capacity(text.len() + 1);
    let mut ci = 0;
    for (i, ch) in text.char_indices() {
        while byte_to_char.len() < i {
            byte_to_char.push(ci);
        }
        byte_to_char.push(ci);
        ci += 1;
        let _ = ch;
    }
    while byte_to_char.len() <= text.len() {
        byte_to_char.push(ci);
    }
    for m in re.captures_iter(&text).flatten() {
        let whole = m.get(0)?;
        if m.get(3).is_some_and(|x| !x.as_str().is_empty()) {
            continue;
        }
        let closing = m.get(1).is_some_and(|x| !x.as_str().is_empty());
        tags.push((
            byte_to_char[whole.start()],
            byte_to_char[whole.end()],
            closing,
            m.get(2)?.as_str().to_string(),
        ));
    }
    // pair them with a stack
    let mut stack: Vec<usize> = Vec::new();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (i, t) in tags.iter().enumerate() {
        if !t.2 {
            stack.push(i);
        } else if let Some(k) = stack.iter().rposition(|&j| tags[j].3 == t.3) {
            let j = stack[k];
            stack.truncate(k);
            pairs.push((j, i));
        }
    }
    let best = pairs
        .iter()
        .filter(|(o, c)| tags[*o].0 <= pos && pos < tags[*c].1)
        .min_by_key(|(o, c)| tags[*c].1 - tags[*o].0)?;
    let (o, c) = (&tags[best.0], &tags[best.1]);
    let _ = chars;
    if inner {
        Some(char_range(doc, o.1, c.0))
    } else {
        Some(char_range(doc, o.0, c.1))
    }
}

// ----- editing helpers -----------------------------------------------------

/// Deletes whole lines `l1..=l2`, line endings included.
fn delete_lines(doc: &mut Document, l1: usize, l2: usize) {
    let last = doc.len_lines() - 1;
    if l2 >= last && l1 > 0 {
        // the last lines: the line ending before them goes
        let s = doc.line_end(l1 - 1);
        doc.replace_range(s, doc.len_chars(), "");
    } else {
        doc.replace_range(doc.line_start(l1), doc.line_full_end(l2), "");
    }
}

/// Inserts `text` (lines that end with "\n") before line `line` (after
/// the last line when it is past it).
fn insert_lines_before(doc: &mut Document, line: usize, text: &str) {
    let eol = doc.eol.as_str().to_string();
    let body = to_doc(text, &eol);
    if line >= doc.len_lines() {
        let end = doc.len_chars();
        let body = body.strip_suffix(eol.as_str()).unwrap_or(&body).to_string();
        doc.replace_range(end, end, &format!("{eol}{body}"));
    } else {
        let s = doc.line_start(line);
        doc.replace_range(s, s, &body);
    }
}

/// Indents line `line` by one level, or takes one level away.
fn shift_line(doc: &mut Document, line: usize, indent: bool, env: &Env) {
    let s = doc.line_start(line);
    if indent {
        if doc.line_end(line) > s {
            doc.replace_range(s, s, &env.indent_unit);
        }
    } else {
        let t: Vec<char> = doc.line_text(line).chars().collect();
        let n = if t.first() == Some(&'\t') {
            1
        } else {
            t.iter()
                .take(env.tab_width.max(1))
                .take_while(|c| **c == ' ')
                .count()
        };
        if n > 0 {
            doc.replace_range(s, s + n, "");
        }
    }
}

/// Types one key the way the editor would (for `.` and macros).
fn type_key(doc: &mut Document, key: VKey, replace: bool) {
    match key {
        Char(c) => {
            if replace && doc.sel.is_empty() {
                let p = doc.sel.caret;
                let e = doc.line_end(doc.line_of(p));
                if p < e {
                    doc.select(p, p + 1);
                }
            }
            doc.for_each_selection(|d| d.type_text(&c.to_string()));
        }
        Tab => doc.for_each_selection(|d| d.type_text("\t")),
        Enter => doc.for_each_selection(|d| d.new_line(true)),
        Backspace => doc.for_each_selection(|d| d.delete_back()),
        Delete => doc.for_each_selection(|d| d.delete_forward()),
        Left => {
            let p = doc.prev_pos(doc.sel.caret);
            doc.set_caret(p, false);
        }
        Right => {
            let p = doc.next_pos(doc.sel.caret);
            doc.set_caret(p, false);
        }
        Home => {
            let p = doc.line_start(doc.line_of(doc.sel.caret));
            doc.set_caret(p, false);
        }
        End => {
            let p = doc.line_end(doc.line_of(doc.sel.caret));
            doc.set_caret(p, false);
        }
        _ => {}
    }
}

fn toggle_case(c: char) -> char {
    if c.is_uppercase() {
        c.to_lowercase().next().unwrap_or(c)
    } else {
        c.to_uppercase().next().unwrap_or(c)
    }
}

/// Text with "\n" line breaks.
fn norm(t: &str) -> String {
    t.replace("\r\n", "\n").replace('\r', "\n")
}

/// Text with the document's line breaks.
fn to_doc(t: &str, eol: &str) -> String {
    if eol == "\n" {
        t.to_string()
    } else {
        t.replace('\n', eol)
    }
}

// ----- keys ----------------------------------------------------------------

fn is_reg(c: char) -> bool {
    c.is_ascii_alphanumeric() || "\"-+*_0".contains(c)
}

fn mul(a: Option<usize>, b: Option<usize>) -> Option<usize> {
    match (a, b) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(1).saturating_mul(b.unwrap_or(1))),
    }
}

/// The motion at `keys[i]`: Ok(None) when the key is not a motion.
fn parse_motion(keys: &[VKey], i: usize) -> Result<Option<(Motion, usize)>, Parsed> {
    let k = keys[i];
    let next = keys.get(i + 1).copied();
    let one = |m| Ok(Some((m, 1)));
    match k {
        Char('h') | Left | Backspace | Ctrl('h') => one(Motion::Left),
        Char('l') | Right | Char(' ') => one(Motion::Right),
        Char('j') | Down | Ctrl('n') | Ctrl('j') => one(Motion::Down),
        Char('k') | Up | Ctrl('p') => one(Motion::Up),
        Char('w') => one(Motion::WordFwd(false)),
        Char('W') => one(Motion::WordFwd(true)),
        Char('b') => one(Motion::WordBack(false)),
        Char('B') => one(Motion::WordBack(true)),
        Char('e') => one(Motion::WordEnd(false)),
        Char('E') => one(Motion::WordEnd(true)),
        Char('0') | Home => one(Motion::LineStart),
        Char('^') => one(Motion::FirstNonBlank),
        Char('$') | End => one(Motion::LineEnd),
        Char('G') => one(Motion::Goto),
        Char('|') => one(Motion::Column),
        Char('+') => one(Motion::NextLine),
        Char('-') => one(Motion::PrevLine),
        Char('_') => one(Motion::CurLine),
        Char('}') => one(Motion::ParaFwd),
        Char('{') => one(Motion::ParaBack),
        Char('%') => one(Motion::Match),
        Char('H') => one(Motion::ScreenTop),
        Char('M') => one(Motion::ScreenMid),
        Char('L') => one(Motion::ScreenBottom),
        Char(';') => one(Motion::RepeatFind(false)),
        Char(',') => one(Motion::RepeatFind(true)),
        Char('n') => one(Motion::SearchNext(false)),
        Char('N') => one(Motion::SearchNext(true)),
        Char('*') => one(Motion::Star(true)),
        Char('#') => one(Motion::Star(false)),
        Ctrl('d') => one(Motion::HalfDown),
        Ctrl('u') => one(Motion::HalfUp),
        Ctrl('f') | PageDown => one(Motion::PageDown),
        Ctrl('b') | PageUp => one(Motion::PageUp),
        Char(c @ ('f' | 'F' | 't' | 'T')) => match next {
            None => Err(Parsed::Incomplete),
            Some(Char(x)) => Ok(Some((Motion::Find(c, x), 2))),
            Some(Tab) => Ok(Some((Motion::Find(c, '\t'), 2))),
            _ => Err(Parsed::Invalid),
        },
        Char(c @ ('\'' | '`')) => match next {
            None => Err(Parsed::Incomplete),
            Some(Char(x)) => Ok(Some((Motion::Mark(x, c == '`'), 2))),
            _ => Err(Parsed::Invalid),
        },
        Char('g') => match next {
            None => Err(Parsed::Incomplete),
            Some(Char('g')) => Ok(Some((Motion::GotoFirst, 2))),
            Some(Char('e')) => Ok(Some((Motion::WordEndBack(false), 2))),
            Some(Char('E')) => Ok(Some((Motion::WordEndBack(true), 2))),
            Some(Char('_')) => Ok(Some((Motion::LastNonBlank, 2))),
            Some(Char('j')) | Some(Down) => Ok(Some((Motion::Down, 2))),
            Some(Char('k')) | Some(Up) => Ok(Some((Motion::Up, 2))),
            Some(Char('0')) => Ok(Some((Motion::LineStart, 2))),
            Some(Char('$')) => Ok(Some((Motion::LineEnd, 2))),
            Some(Char('^')) => Ok(Some((Motion::FirstNonBlank, 2))),
            Some(Char('m')) => Ok(Some((Motion::LineStart, 2))),
            _ => Ok(None),
        },
        _ => Ok(None),
    }
}

fn is_repeat(keys: &[VKey]) -> bool {
    let k: Vec<&VKey> = keys
        .iter()
        .filter(|k| !matches!(k, Char('0'..='9')))
        .collect();
    matches!(
        k.as_slice(),
        [Char('.')] | [Char('u')] | [Ctrl('r')] | [Char('@'), _]
    )
}

/// The keys of a `.` with another count.
fn with_count(keys: &[VKey], count: usize) -> Vec<VKey> {
    let mut i = 0;
    // a register first
    let mut out = Vec::new();
    if keys.first() == Some(&Char('"')) && keys.len() > 1 {
        out.extend_from_slice(&keys[..2]);
        i = 2;
    }
    while let Some(Char(d)) = keys.get(i) {
        if d.is_ascii_digit() && *d != '0' || (d.is_ascii_digit() && i > 0 && out.len() < i) {
            i += 1;
        } else {
            break;
        }
    }
    out.extend(count.to_string().chars().map(Char));
    out.extend_from_slice(&keys[i..]);
    out
}

/// The keys that redo a change made in Visual mode: the same size of
/// selection from the caret, then the operator.
fn visual_replay(
    mode: Mode,
    last: &Option<(Mode, usize, usize)>,
    doc: &Document,
    keys: Vec<VKey>,
) -> Vec<VKey> {
    let Some((_, a, c)) = last else { return keys };
    let (s, e) = ((*a).min(*c), (*a).max(*c));
    let (l1, c1) = lc(doc, s.min(doc.len_chars()));
    let (l2, c2) = lc(doc, e.min(doc.len_chars()));
    let mut out = Vec::new();
    let lines = l2.saturating_sub(l1);
    match mode {
        Mode::VisualLine => {
            out.push(Char('V'));
            if lines > 0 {
                out.extend(lines.to_string().chars().map(Char));
                out.push(Char('j'));
            }
        }
        Mode::VisualBlock => {
            out.push(Ctrl('v'));
            if lines > 0 {
                out.extend(lines.to_string().chars().map(Char));
                out.push(Char('j'));
            }
            let w = c2.abs_diff(c1);
            if w > 0 {
                out.extend(w.to_string().chars().map(Char));
                out.push(Char('l'));
            }
        }
        _ => {
            out.push(Char('v'));
            if lines > 0 {
                out.extend(lines.to_string().chars().map(Char));
                out.push(Char('j'));
                out.push(Char('0'));
                if c2 > 0 {
                    out.extend(c2.to_string().chars().map(Char));
                    out.push(Char('l'));
                }
            } else if e > s {
                out.extend((e - s).to_string().chars().map(Char));
                out.push(Char('l'));
            }
        }
    }
    out.extend(keys);
    out
}

/// Keys as text (macros live in registers as text, as in Vim).
fn keys_to_string(keys: &[VKey]) -> String {
    let mut s = String::new();
    for k in keys {
        match k {
            Char('<') => s.push_str("<lt>"),
            Char(c) => s.push(*c),
            Esc => s.push_str("<Esc>"),
            Enter => s.push_str("<CR>"),
            Backspace => s.push_str("<BS>"),
            Delete => s.push_str("<Del>"),
            Tab => s.push_str("<Tab>"),
            Left => s.push_str("<Left>"),
            Right => s.push_str("<Right>"),
            Up => s.push_str("<Up>"),
            Down => s.push_str("<Down>"),
            Home => s.push_str("<Home>"),
            End => s.push_str("<End>"),
            PageUp => s.push_str("<PageUp>"),
            PageDown => s.push_str("<PageDown>"),
            Ctrl(c) => s.push_str(&format!("<C-{c}>")),
        }
    }
    s
}

fn keys_text(keys: &[VKey]) -> String {
    let s = keys_to_string(keys);
    s.replace("<lt>", "<")
}

/// Text to keys: `<Esc>`, `<CR>`, `<C-x>`... name special keys.
fn string_to_keys(s: &str) -> Vec<VKey> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if c == '<' {
            if let Some(end) = rest.find('>') {
                let name = &rest[1..end];
                let key = match name.to_ascii_lowercase().as_str() {
                    "esc" => Some(Esc),
                    "cr" | "enter" | "return" => Some(Enter),
                    "bs" => Some(Backspace),
                    "del" => Some(Delete),
                    "tab" => Some(Tab),
                    "left" => Some(Left),
                    "right" => Some(Right),
                    "up" => Some(Up),
                    "down" => Some(Down),
                    "home" => Some(Home),
                    "end" => Some(End),
                    "pageup" => Some(PageUp),
                    "pagedown" => Some(PageDown),
                    "lt" => Some(Char('<')),
                    "space" => Some(Char(' ')),
                    n if n.starts_with("c-") && n.chars().count() == 3 => {
                        n.chars().nth(2).map(Ctrl)
                    }
                    _ => None,
                };
                if let Some(k) = key {
                    out.push(k);
                    rest = &rest[end + 1..];
                    continue;
                }
            }
        }
        out.push(match c {
            '\n' | '\r' => Enter,
            '\t' => Tab,
            '\u{1b}' => Esc,
            c => Char(c),
        });
        rest = &rest[c.len_utf8()..];
    }
    out
}

// ----- patterns and command-line ranges --------------------------------------

/// A Vim pattern ("magic") as a Rust regular expression, and `\c` / `\C`.
fn translate_pattern(pat: &str) -> (String, Option<bool>) {
    let mut out = String::new();
    let mut icase = None;
    let mut very_magic = false;
    let chars: Vec<char> = pat.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            let n = chars[i + 1];
            i += 2;
            match n {
                'c' => icase = Some(true),
                'C' => icase = Some(false),
                'v' => very_magic = true,
                'V' | 'm' | 'M' => very_magic = false,
                '<' | '>' => out.push_str("\\b"),
                '(' | ')' | '|' | '{' | '}' | '+' | '?' | '=' if !very_magic => {
                    out.push(if n == '=' { '?' } else { n })
                }
                '(' | ')' | '|' | '{' | '}' | '+' | '?' | '=' => {
                    out.push('\\');
                    out.push(n);
                }
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'd' | 'D' | 's' | 'S' | 'w' | 'W' | 'b' | 'B' | '.' | '*' | '[' | ']' | '\\'
                | '/' | '^' | '$' | '-' => {
                    if n == '/' {
                        out.push('/');
                    } else {
                        out.push('\\');
                        out.push(n);
                    }
                }
                'a' => out.push_str("[A-Za-z]"),
                'l' => out.push_str("[a-z]"),
                'u' => out.push_str("[A-Z]"),
                'x' => out.push_str("[0-9A-Fa-f]"),
                'h' => out.push_str("[A-Za-z_]"),
                'k' | 'i' | 'f' | 'p' => out.push_str("\\S"),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
            continue;
        }
        i += 1;
        match c {
            '(' | ')' | '|' | '{' | '}' | '+' | '?' if !very_magic => {
                out.push('\\');
                out.push(c);
            }
            '<' | '>' if very_magic => out.push_str("\\b"),
            '=' if very_magic => out.push('?'),
            '~' => out.push('~'),
            c => out.push(c),
        }
    }
    (out, icase)
}

/// A Vim replacement (`&`, `\1`, `\r`, `\u`...) for the regex crate.
fn translate_replacement(rep: &str, eol: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = rep.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            '\\' if i < chars.len() => {
                let n = chars[i];
                i += 1;
                match n {
                    '0'..='9' => out.push_str(&format!("${{{n}}}")),
                    'n' => out.push('\0'),
                    'r' => out.push_str(eol),
                    't' => out.push('\t'),
                    '&' => out.push('&'),
                    '\\' => out.push('\\'),
                    other => out.push(other),
                }
            }
            '&' => out.push_str("${0}"),
            '$' => out.push_str("$$"),
            '~' => out.push('~'),
            c => out.push(c),
        }
    }
    out
}

fn find_unescaped(s: &str, delim: char) -> Option<usize> {
    let mut esc = false;
    for (i, c) in s.char_indices() {
        if esc {
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == delim {
            return Some(i);
        }
    }
    None
}

/// `/pat/rep/flags` (any delimiter).
fn split_sub(args: &str) -> (String, String, String) {
    let Some(delim) = args.chars().next() else {
        return Default::default();
    };
    let body = &args[delim.len_utf8()..];
    let (pat, rest) = match find_unescaped(body, delim) {
        Some(i) => (&body[..i], &body[i + delim.len_utf8()..]),
        None => (body, ""),
    };
    let (rep, flags) = match find_unescaped(rest, delim) {
        Some(i) => (&rest[..i], &rest[i + delim.len_utf8()..]),
        None => (rest, ""),
    };
    let unescape = |s: &str| {
        if delim == '/' {
            s.to_string()
        } else {
            s.replace(&format!("\\{delim}"), &delim.to_string())
        }
    };
    (unescape(pat), unescape(rep), flags.trim().to_string())
}

/// The line range at the start of a command (`%`, `.`, `$`, `'<,'>`,
/// `3,7`, `.,+2`), and the rest.
type Parsed2<'a> = Result<(Option<(usize, usize)>, &'a str), String>;

fn parse_range<'a>(
    text: &'a str,
    cur: usize,
    last: usize,
    marks: &HashMap<char, usize>,
    doc: &Document,
) -> Parsed2<'a> {
    if let Some(rest) = text.strip_prefix('%') {
        return Ok((Some((0, last)), rest));
    }
    let (a, rest) = parse_addr(text, cur, last, marks, doc)?;
    let Some(a) = a else {
        return Ok((None, text));
    };
    let rest_t = rest.trim_start();
    if let Some(r) = rest_t
        .strip_prefix(',')
        .or_else(|| rest_t.strip_prefix(';'))
    {
        let (b, rest2) = parse_addr(r, cur, last, marks, doc)?;
        return Ok((Some((a, b.unwrap_or(a))), rest2));
    }
    Ok((Some((a, a)), rest))
}

fn parse_addr<'a>(
    text: &'a str,
    cur: usize,
    last: usize,
    marks: &HashMap<char, usize>,
    doc: &Document,
) -> Result<(Option<usize>, &'a str), String> {
    let t = text.trim_start();
    let mut chars = t.char_indices().peekable();
    let (base, mut rest): (Option<i64>, &str) = match chars.peek().map(|(_, c)| *c) {
        Some('.') => (Some(cur as i64), &t[1..]),
        Some('$') => (Some(last as i64), &t[1..]),
        Some('\'') => {
            let m = t[1..].chars().next().ok_or("E20: Mark not set")?;
            let p = marks.get(&m).ok_or("E20: Mark not set")?;
            (
                Some(doc.line_of((*p).min(doc.len_chars())) as i64),
                &t[1 + m.len_utf8()..],
            )
        }
        Some(c) if c.is_ascii_digit() => {
            let end = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
            let n: i64 = t[..end].parse().unwrap_or(1);
            (Some((n - 1).max(0)), &t[end..])
        }
        Some('+') | Some('-') => (Some(cur as i64), t),
        _ => (None, t),
    };
    let Some(mut v) = base else {
        return Ok((None, text));
    };
    // +n / -n offsets
    loop {
        let r = rest.trim_start();
        let sign = match r.chars().next() {
            Some('+') => 1,
            Some('-') => -1,
            _ => break,
        };
        let digits_end = r[1..]
            .find(|c: char| !c.is_ascii_digit())
            .map(|i| i + 1)
            .unwrap_or(r.len());
        let n: i64 = if digits_end > 1 {
            r[1..digits_end].parse().unwrap_or(1)
        } else {
            1
        };
        v += sign * n;
        rest = &r[digits_end..];
    }
    Ok((Some(v.clamp(0, last as i64) as usize), rest))
}

fn vim_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "\\/.*$^~[]".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn next_boundary(s: &str, i: usize) -> usize {
    let mut j = i + 1;
    while j < s.len() && !s.is_char_boundary(j) {
        j += 1;
    }
    j
}

#[allow(dead_code)]
const _WAIT: &str = WAIT;

// ----- the app ------------------------------------------------------------------

use crate::app::App;
use crate::resources::cmd;

/// Preferences > Keymap (NotepadEX's own page, see keymap.rs).
pub const PAGE: &str = crate::keymap::PAGE;
pub const VIM_ENABLE: &str = "IDC_CHECK_VIM_ENABLE";
pub const VIM_CTRL: &str = "IDC_CHECK_VIM_CTRLKEYS";
pub const VIM_CLIPBOARD: &str = "IDC_CHECK_VIM_CLIPBOARD";
pub const VIM_SMARTCASE: &str = "IDC_CHECK_VIM_SMARTCASE";

/// Preferences > Keymap > Enable Vim mode.
pub fn enabled(app: &App) -> bool {
    // Helix mode takes its place when both are on
    let page = app.dialogs.preference_page(PAGE);
    page.checked(VIM_ENABLE) && !page.checked(crate::helix::HELIX_ENABLE)
}

/// The mode or the command line, for the status bar.
pub fn status_text(app: &App) -> Option<String> {
    (enabled(app) && !app.tabs.is_empty()).then(|| app.vim.status())
}

/// The view of tab `index` and the document it shows (a clone shows its
/// twin's).
pub(crate) fn view_and_doc(
    app: &mut App,
    index: usize,
    doc_index: usize,
) -> (&mut crate::editor::ViewState, &mut Document) {
    if index == doc_index {
        let t = &mut app.tabs[index];
        return (&mut t.view, &mut t.doc);
    }
    if index < doc_index {
        let (l, r) = app.tabs.split_at_mut(doc_index);
        (&mut l[index].view, &mut r[0].doc)
    } else {
        let (l, r) = app.tabs.split_at_mut(index);
        (&mut r[0].view, &mut l[doc_index].doc)
    }
}

pub(crate) fn special(key: egui::Key) -> Option<VKey> {
    use egui::Key as K;
    Some(match key {
        K::Escape => Esc,
        K::Enter => Enter,
        K::Backspace => Backspace,
        K::Delete => Delete,
        K::Tab => Tab,
        K::ArrowLeft => Left,
        K::ArrowRight => Right,
        K::ArrowUp => Up,
        K::ArrowDown => Down,
        K::Home => Home,
        K::End => End,
        K::PageUp => PageUp,
        K::PageDown => PageDown,
        K::Insert => INSERT_KEY,
        _ => return None,
    })
}

/// The letter of a Ctrl key (Ctrl+R: 'r'; Ctrl+[: '[').
pub(crate) fn ctrl_char(key: egui::Key) -> Option<char> {
    let name = key.name();
    let mut chars = name.chars();
    let c = chars.next()?;
    if chars.next().is_none() && c.is_ascii_alphabetic() {
        return Some(c.to_ascii_lowercase());
    }
    match key {
        egui::Key::OpenBracket => Some('['),
        _ => None,
    }
}

pub(crate) fn is_function_key(key: egui::Key) -> bool {
    key.name().starts_with('F')
        && key.name().len() > 1
        && key.name()[1..].chars().all(|c| c.is_ascii_digit())
}

/// Every frame, before the menu shortcuts: the keys of the focused editor
/// go to Vim first. Keys it does not use stay for the shortcuts and the
/// editor.
pub fn frame(app: &mut App, ctx: &egui::Context, commands: &mut Vec<i32>) {
    let on = enabled(app);
    for t in app.tabs.iter_mut() {
        t.view.vim_block = false;
    }
    if !on || app.tabs.is_empty() {
        app.vim_tab = None;
        if app.vim.mode != Mode::Normal || app.vim.cmdline.is_some() {
            app.vim = Vim {
                ..std::mem::take(&mut app.vim)
            };
            app.vim.mode = Mode::Normal;
            app.vim.cmdline = None;
        }
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    let doc_index = crate::views::document_index(app, index);
    if crate::image_view::shows(app, doc_index)
        || crate::hex_view::shows(app, doc_index)
        || crate::huge_view::shows(app, doc_index)
        || crate::log_viewer::shows(app, doc_index)
        || crate::pdf_view::shows(app, doc_index)
        || crate::canvas::shows(app, doc_index)
        || crate::umlet::shows(app, doc_index)
        || crate::diagram::shows(app, doc_index)
        || crate::kanban::shows(app, doc_index)
        || crate::csv_view::shows(app, index)
    {
        return;
    }
    let tab_id = app.tabs[index].id;
    let focused = ctx.memory(|m| m.has_focus(egui::Id::unique(("editor", tab_id))));
    let page = app.dialogs.preference_page(PAGE);
    let ctrl_keys = page.checked(VIM_CTRL);
    app.vim.use_clipboard = page.checked(VIM_CLIPBOARD);
    let smart = page.checked(VIM_SMARTCASE);
    if app.vim.smartcase != smart && app.vim.ignorecase == app.vim.smartcase {
        app.vim.ignorecase = smart;
        app.vim.smartcase = smart;
    }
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
    let new_tab = app.vim_tab != Some(tab_id);
    app.vim_tab = Some(tab_id);
    let mut fx = Effects::default();
    {
        let vim = &mut app.vim;
        let doc = &mut app.tabs[doc_index].doc;
        if new_tab {
            vim.reset(doc);
        }
        if focused {
            vim.sync(doc);
            // the clipboard only when a key may put from it
            let events = ctx.input_mut(|i| std::mem::take(&mut i.events));
            let wants_clipboard = vim.use_clipboard
                && events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Text(t) if t.contains(['p', 'P'])));
            if wants_clipboard {
                env.clipboard = crate::platform::clipboard_text();
            }
            let mut kept = Vec::with_capacity(events.len());
            let caret = doc.sel.caret;
            for ev in events {
                feed_event(vim, doc, ev, ctrl_keys, &mut env, &mut fx, &mut kept);
            }
            // (`z.` and Ctrl+D scroll, and move it too)
            fx.moved |= fx.scroll_top.is_some() && doc.sel.caret != caret;
            ctx.input_mut(|i| {
                kept.append(&mut i.events);
                i.events = kept;
            });
        }
    }
    let block = app.vim.block_caret();
    let (view, doc) = view_and_doc(app, index, doc_index);
    view.vim_block = block;
    if let Some(t) = fx.scroll_top {
        view.scroll_to_line = Some(t);
    }
    if fx.moved {
        view.reveal_caret = true;
        let line = doc.line_of(doc.sel.caret);
        view.ensure_visible(doc, line);
    }
    if let Some(o) = fx.overtype {
        view.overtype = o;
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
    for e in std::mem::take(&mut fx.ex) {
        run_ex(app, ctx, &e, commands);
    }
}

/// One input event in Vim mode: used, or kept for the editor.
fn feed_event(
    vim: &mut Vim,
    doc: &mut Document,
    ev: egui::Event,
    ctrl_keys: bool,
    env: &mut Env,
    fx: &mut Effects,
    kept: &mut Vec<egui::Event>,
) {
    use egui::Event as E;
    let typing = |vim: &Vim| vim.mode.is_insert() && vim.cmdline.is_none();
    match &ev {
        E::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => {
            if modifiers.alt {
                kept.push(ev);
                return;
            }
            if modifiers.ctrl {
                if let Some(c) = ctrl_char(*key) {
                    if vim.wants_ctrl(c, ctrl_keys) {
                        vim.feed(doc, Ctrl(c), true, env, fx);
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
            match special(*key) {
                Some(k) if typing(vim) && k == INSERT_KEY => kept.push(ev),
                Some(k) => {
                    if !vim.feed(doc, k, true, env, fx) {
                        kept.push(ev);
                    }
                }
                // F3, F5...: the shortcuts'
                None if is_function_key(*key) => kept.push(ev),
                // letters come as text
                None if typing(vim) => kept.push(ev),
                None => {}
            }
        }
        E::Text(t) | E::Ime(egui::ImeEvent::Commit(t)) => {
            if typing(vim) {
                for c in t.chars() {
                    vim.feed(doc, Char(c), true, env, fx);
                }
                kept.push(ev);
                return;
            }
            let mut chars = t.chars();
            for c in chars.by_ref() {
                vim.feed(doc, Char(c), true, env, fx);
                if typing(vim) {
                    break;
                }
            }
            let rest: String = chars.collect();
            if !rest.is_empty() {
                for c in rest.chars() {
                    vim.feed(doc, Char(c), true, env, fx);
                }
                kept.push(E::Text(rest));
            }
        }
        E::Ime(_) if !typing(vim) => {}
        E::Paste(t) => {
            if vim.cmdline.is_some() {
                vim.cmdline_paste(t);
            } else if typing(vim) {
                kept.push(ev);
            } else {
                // Ctrl+V in Normal mode: the clipboard before the caret
                env.clipboard = Some(t.clone());
                for k in [Char('"'), Char('+'), Char('P')] {
                    vim.feed(doc, k, true, env, fx);
                }
            }
        }
        _ => kept.push(ev),
    }
}

/// The command-line commands the engine leaves to the app.
pub(crate) fn run_ex(app: &mut App, ctx: &egui::Context, text: &str, commands: &mut Vec<i32>) {
    let (head, arg) = match text.split_once(' ') {
        Some((h, a)) => (h, a.trim()),
        None => (text, ""),
    };
    let bang = head.ends_with('!');
    let name = head.trim_end_matches('!');
    let dirty = app.tab().doc.is_dirty();
    match name {
        "w" | "write" | "up" | "update" => {
            if !arg.is_empty() {
                commands.push(cmd::IDM_FILE_SAVEAS);
            } else {
                commands.push(cmd::IDM_FILE_SAVE);
            }
        }
        "wa" | "wall" => commands.push(cmd::IDM_FILE_SAVEALL),
        "q" | "quit" | "clo" | "close" | "bd" | "bdelete" | "bw" | "bwipeout" | "tabc"
        | "tabclose" => {
            if dirty && !bang {
                app.notify(ctx, "E37: No write since last change (add ! to override)");
                return;
            }
            if bang {
                let i = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
                app.tabs[i].doc.mark_clean();
            }
            commands.push(cmd::IDM_FILE_CLOSE);
        }
        "qa" | "qall" | "quita" | "quitall" | "cq" => commands.push(cmd::IDM_FILE_EXIT),
        "wq" | "x" | "xi" | "xit" | "exi" | "exit" => {
            if name == "wq" || dirty {
                commands.push(cmd::IDM_FILE_SAVE);
            }
            commands.push(cmd::IDM_FILE_CLOSE);
        }
        "wqa" | "wqall" | "xa" | "xall" => {
            commands.push(cmd::IDM_FILE_SAVEALL);
            commands.push(cmd::IDM_FILE_EXIT);
        }
        "e" | "edit" | "tabe" | "tabedit" | "sp" | "split" | "vs" | "vsplit" | "new" | "vne"
        | "vnew" | "ene" | "enew" | "tabnew"
            if !arg.is_empty() =>
        {
            let base = app
                .tab()
                .doc
                .path
                .as_ref()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()));
            let path = std::path::PathBuf::from(arg);
            let path = match base {
                Some(b) if path.is_relative() => b.join(path),
                _ => path,
            };
            app.open_path(&path);
        }
        "e" | "edit" => {
            if bang {
                let i = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
                app.tabs[i].doc.mark_clean();
            }
            commands.push(cmd::IDM_FILE_RELOAD);
        }
        "ene" | "enew" | "new" | "vne" | "vnew" | "tabnew" | "tabe" | "tabedit" => {
            commands.push(cmd::IDM_FILE_NEW)
        }
        "sp" | "split" | "vs" | "vsplit" => commands.push(cmd::IDM_VIEW_CLONE_TO_ANOTHER_VIEW),
        "bn" | "bnext" | "tabn" | "tabnext" => commands.push(cmd::IDM_VIEW_TAB_NEXT),
        "bp" | "bprevious" | "bprev" | "bN" | "bNext" | "tabp" | "tabprevious" | "tabN"
        | "tabNext" => commands.push(cmd::IDM_VIEW_TAB_PREV),
        "sav" | "saveas" => commands.push(cmd::IDM_FILE_SAVEAS),
        "undo" => commands.push(cmd::IDM_EDIT_UNDO),
        "redo" => commands.push(cmd::IDM_EDIT_REDO),
        "set" | "se" => match arg {
            "wrap" | "nowrap" => {
                if app.settings.word_wrap != (arg == "wrap") {
                    commands.push(cmd::IDM_VIEW_WRAP);
                }
            }
            "list" | "nolist" | "list!" => commands.push(cmd::IDM_VIEW_ALL_CHARACTERS),
            _ => app.notify(ctx, format!("E518: Unknown option: {arg}")),
        },
        "h" | "help" => app.notify(ctx, "Vim mode: Preferences > Keymap turns it on and off."),
        _ => app.notify(ctx, format!("E492: Not an editor command: {text}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `keys` on `text` with the caret at `caret`; the text and the
    /// caret after.
    fn run(text: &str, caret: usize, keys: &str) -> (String, usize, Vim) {
        let mut doc = Document::from_bytes(text.as_bytes());
        // a text without line breaks takes the platform's line ending;
        // the tests write "\n" wherever they run
        if !text.contains('\r') {
            doc.eol = nex_core::Eol::Unix;
        }
        doc.set_caret(caret, false);
        let mut vim = Vim::new();
        let env = Env::default();
        let mut fx = Effects::default();
        vim.reset(&mut doc);
        for k in string_to_keys(keys) {
            vim.feed(&mut doc, k, false, &env, &mut fx);
        }
        (doc.text(), doc.sel.caret, vim)
    }

    fn text(t: &str, caret: usize, keys: &str) -> String {
        run(t, caret, keys).0
    }

    fn caret(t: &str, c: usize, keys: &str) -> usize {
        run(t, c, keys).1
    }

    #[test]
    fn motions() {
        let t = "foo bar.baz  qux\n  second line\n\nlast";
        assert_eq!(caret(t, 0, "w"), 4);
        assert_eq!(caret(t, 0, "2w"), 7);
        assert_eq!(caret(t, 0, "W"), 4);
        assert_eq!(caret(t, 0, "2W"), 13);
        assert_eq!(caret(t, 0, "e"), 2);
        assert_eq!(caret(t, 4, "e"), 6);
        assert_eq!(caret(t, 13, "b"), 8);
        assert_eq!(caret(t, 0, "$"), 15);
        assert_eq!(caret(t, 5, "0"), 0);
        assert_eq!(caret(t, 0, "j^"), 19);
        assert_eq!(caret(t, 0, "j"), 17);
        assert_eq!(caret(t, 0, "G"), 32);
        assert_eq!(caret(t, 32, "gg"), 0);
        assert_eq!(caret(t, 0, "2G"), 19);
        assert_eq!(caret(t, 0, "fz"), 10);
        assert_eq!(caret(t, 0, "tz"), 9);
        assert_eq!(caret(t, 0, "fa;"), 9);
        assert_eq!(caret(t, 0, "}"), 31);
        // w over an empty line stops on it
        assert_eq!(caret(t, 26, "w"), 31);
    }

    #[test]
    fn operators() {
        assert_eq!(text("foo bar baz", 0, "dw"), "bar baz");
        assert_eq!(text("foo bar baz", 0, "d2w"), "baz");
        assert_eq!(text("foo bar baz", 0, "2dw"), "baz");
        assert_eq!(text("foo bar baz", 0, "cwxx<Esc>"), "xx bar baz");
        assert_eq!(text("foo bar baz", 4, "D"), "foo ");
        assert_eq!(text("foo bar baz", 4, "d$"), "foo ");
        assert_eq!(text("foo bar baz", 0, "de"), " bar baz");
        assert_eq!(text("foo bar baz", 0, "dfr"), " baz");
        assert_eq!(text("a\nb\nc\nd", 0, "dd"), "b\nc\nd");
        assert_eq!(text("a\nb\nc\nd", 0, "2dd"), "c\nd");
        assert_eq!(text("a\nb\nc\nd", 0, "dj"), "c\nd");
        assert_eq!(text("a\nb\nc\nd", 6, "dd"), "a\nb\nc");
        assert_eq!(text("a\nb\nc\nd", 2, "dG"), "a");
        assert_eq!(text("a\nb", 0, "yyp"), "a\na\nb");
        assert_eq!(text("a\nb", 0, "yyP"), "a\na\nb");
        assert_eq!(text("a\nb", 2, "yyp"), "a\nb\nb");
        assert_eq!(text("abc", 0, "xp"), "bac");
        assert_eq!(text("abc", 0, "3x"), "");
        assert_eq!(text("abc", 0, "~~"), "ABc");
        assert_eq!(text("abc", 0, "rx"), "xbc");
        assert_eq!(text("a\n  b", 0, "J"), "a b");
        assert_eq!(text("abc", 0, ">>"), "    abc");
        assert_eq!(text("    abc", 0, "<<"), "abc");
        assert_eq!(text("foo bar", 0, "gUiw"), "FOO bar");
        assert_eq!(text("  foo\nbar", 0, "ccx<Esc>"), "  x\nbar");
        assert_eq!(text("x 9 y", 0, "<C-a>"), "x 10 y");
        assert_eq!(text("x -1 y", 0, "3<C-x>"), "x -4 y");
    }

    #[test]
    fn text_objects() {
        assert_eq!(text("f(a, (b), c) d", 6, "di("), "f(a, (), c) d");
        assert_eq!(text("f(a, b) d", 3, "di("), "f() d");
        assert_eq!(text("f(a, b) d", 3, "da("), "f d");
        assert_eq!(text("x \"hello there\" y", 5, "di\""), "x \"\" y");
        assert_eq!(text("x \"hello there\" y", 5, "ci\"ok<Esc>"), "x \"ok\" y");
        assert_eq!(text("foo bar baz", 5, "daw"), "foo baz");
        assert_eq!(text("foo bar baz", 5, "diw"), "foo  baz");
        assert_eq!(text("<a><b>x</b></a>", 6, "dit"), "<a><b></b></a>");
        assert_eq!(text("<a><b>x</b></a>", 6, "dat"), "<a></a>");
        assert_eq!(text("a\nb\n\nc", 0, "dap"), "c");
    }

    #[test]
    fn insert_and_repeat() {
        assert_eq!(text("abc", 0, "ix<Esc>"), "xabc");
        assert_eq!(text("abc", 0, "ax<Esc>"), "axbc");
        assert_eq!(text("abc", 1, "Ax<Esc>"), "abcx");
        assert_eq!(text("  abc", 4, "Ix<Esc>"), "  xabc");
        assert_eq!(text("abc", 0, "ox<Esc>"), "abc\nx");
        assert_eq!(text("abc", 0, "Ox<Esc>"), "x\nabc");
        assert_eq!(text("abc", 0, "3ix<Esc>"), "xxxabc");
        assert_eq!(text("a b c", 0, "dw."), "c");
        assert_eq!(text("a\nb\nc", 0, "Ax<Esc>j."), "ax\nbx\nc");
        assert_eq!(text("abc", 0, "xu"), "abc");
        assert_eq!(text("abc", 0, "xu<C-r>"), "bc");
        assert_eq!(text("abc", 0, "Rxy<Esc>"), "xyc");
    }

    #[test]
    fn visual() {
        assert_eq!(text("foo bar baz", 0, "vld"), "o bar baz");
        assert_eq!(text("foo bar baz", 0, "veld"), "bar baz");
        assert_eq!(text("a\nb\nc", 0, "Vjd"), "c");
        assert_eq!(text("a\nb\nc", 0, "VjU"), "A\nB\nc");
        assert_eq!(text("abc\ndef\nghi", 0, "<C-v>jld"), "c\nf\nghi");
        assert_eq!(text("abc\ndef", 0, "<C-q>jIx<Esc>"), "xabc\nxdef");
        assert_eq!(text("foo bar", 4, "viwy0P"), "barfoo bar");
        assert_eq!(text("foo bar", 0, "yiwwviwp"), "foo foo");
        assert_eq!(text("a\nb\nc", 0, "Vj>"), "    a\n    b\nc");
        let (_, _, v) = run("abc", 0, "v");
        assert_eq!(v.mode, Mode::Visual);
    }

    #[test]
    fn registers_and_macros() {
        assert_eq!(text("a\nb", 0, "\"ayyj\"ap"), "a\nb\na");
        assert_eq!(text("1\n2\n3", 0, "qaA!<Esc>jq2@a"), "1!\n2!\n3!");
        assert_eq!(text("abc", 0, "\"_xp"), "bc");
    }

    #[test]
    fn search_and_ex() {
        let t = "one two\nthree two\nfour";
        assert_eq!(caret(t, 0, "/two<CR>"), 4);
        assert_eq!(caret(t, 0, "/two<CR>n"), 14);
        assert_eq!(caret(t, 0, "/two<CR>nn"), 4);
        assert_eq!(caret(t, 0, "*"), 0);
        assert_eq!(caret(t, 4, "*"), 14);
        assert_eq!(caret(t, 14, "#"), 4);
        assert_eq!(caret(t, 0, ":3<CR>"), 18);
        assert_eq!(text(t, 0, ":%s/two/2/<CR>"), "one 2\nthree 2\nfour");
        assert_eq!(text("a a\na", 0, ":s/a/b/g<CR>"), "b b\na");
        assert_eq!(
            text("foo bar", 0, ":s/\\(foo\\) \\(bar\\)/\\2 \\1/<CR>"),
            "bar foo"
        );
        assert_eq!(text("x1\ny\nx2", 0, ":g/x/d<CR>"), "y");
        assert_eq!(text("x1\ny\nx2", 0, ":v/x/d<CR>"), "x1\nx2");
        assert_eq!(text("c\nb\na", 0, ":sort<CR>"), "a\nb\nc");
        assert_eq!(text("a\nb", 0, ":%norm Ax<CR>"), "ax\nbx");
        assert_eq!(text("a\nb\nc", 0, ":2d<CR>"), "a\nc");
        assert_eq!(text("a\nb\nc", 0, ":1m$<CR>"), "b\nc\na");
        assert_eq!(text("a\nb\nc", 0, "Vj:s/$/;/<CR>"), "a;\nb;\nc");
        assert_eq!(text("foo bar", 0, "d/bar<CR>"), "bar");
        let mut doc = Document::from_bytes(b"x");
        let mut vim = Vim::new();
        let mut fx = Effects::default();
        vim.ex(&mut doc, "wq", &Env::default(), &mut fx);
        assert_eq!(fx.ex, vec!["wq".to_string()]);
    }

    #[test]
    fn status_and_ctrl() {
        let (_, _, v) = run("abc", 0, "i");
        assert_eq!(v.status(), "-- INSERT --");
        assert!(v.wants_ctrl('[', false));
        assert!(!v.wants_ctrl('r', false));
        let n = Vim::new();
        assert!(n.wants_ctrl('r', true));
        assert!(!n.wants_ctrl('s', true));
    }

    #[test]
    fn crlf_lines() {
        assert_eq!(text("a\r\nb\r\nc", 0, "dd"), "b\r\nc");
        assert_eq!(text("a\r\nb", 0, "yyp"), "a\r\na\r\nb");
        assert_eq!(caret("ab\r\ncd", 0, "j"), 4);
    }
}
