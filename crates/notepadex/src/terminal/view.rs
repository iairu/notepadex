//! One terminal on screen: its text and pictures, the keys and the mouse,
//! the search, the links, and the marks of the commands beside the text.

use super::links::{candidates, resolve, Target};
use super::paste::Question;
use super::screen::{Line, Pos, Screen};
use super::session::{Session, Size};
use super::*;
use crate::shells::Shell;
use crate::theme::Theme;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui};
use std::path::PathBuf;

/// The most matches the search lists.
const MAX_HITS: usize = 10_000;
/// The room for the marks of the commands, left of a shell's text.
const GUTTER: f32 = 14.0;
const PAD: f32 = 4.0;
/// The size of the text, and how much smaller and larger zooming makes it.
const TEXT_SIZE: f32 = 13.0;
pub const ZOOM: std::ops::RangeInclusive<i32> = -7..=20;

/// What a terminal asks of the panel.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// It was clicked: type in it.
    Activate,
    /// Type in the one next to it (an arrow key).
    Go(egui::Key),
    /// A command of View > Terminal.
    Run(i32),
    /// Ctrl+wheel or a zoom key: make the text of the terminals so many
    /// points larger, or as it was (0).
    Zoom(i32),
    /// The shell ended: start it again.
    Again,
    OpenUrl(String),
    OpenPath {
        path: PathBuf,
        line: Option<usize>,
        column: Option<usize>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Hit {
    start: Pos,
    end: Pos,
}

/// What the hits were found for.
#[derive(Debug, Clone, PartialEq)]
struct FindKey {
    query: String,
    case: bool,
    regex: bool,
    revision: u64,
}

/// Search in the terminal and its history.
#[derive(Default)]
struct Find {
    open: bool,
    /// Give the field the keyboard on the next frame.
    focus: bool,
    query: String,
    case: bool,
    regex: bool,
    error: bool,
    hits: Vec<Hit>,
    at: usize,
    done: Option<FindKey>,
    /// Not searched again before, while output comes in.
    next: f64,
}

/// A link under the pointer.
#[derive(Debug, Clone)]
struct Hover {
    pos: Pos,
    revision: u64,
    /// The characters it is on, and what it opens.
    found: Option<(Vec<(Pos, u16)>, Act)>,
}

pub struct Pane {
    pub session: Session,
    /// The shell it runs; none for a task.
    pub shell: Option<Shell>,
    find: Find,
    /// The selection: where it began, and the end that moves.
    sel: Option<(Pos, Pos)>,
    hover: Option<Hover>,
    /// Part of a row the wheel has turned.
    wheel: f32,
    /// Part of a step of zoom Ctrl+wheel has turned.
    zoom_wheel: f32,
    /// The link the menu was opened on.
    menu_link: Option<Act>,
    /// Pasted text that waits for an answer.
    asking: Option<Question>,
    /// Frames in which it asks for the keyboard again after the answer: egui
    /// gives it to nothing under a window that was open the frame before.
    regain: u8,
    /// Other terminals are beside it.
    pub beside: bool,
    /// Something was typed in it, or pasted.
    pub used: bool,
}

/// The 16 ANSI colours, as VS Code's terminal has them.
fn ansi(i: u8, dark: bool) -> Color32 {
    const DARK: [u32; 16] = [
        0x000000, 0xCD3131, 0x0DBC79, 0xE5E510, 0x2472C8, 0xBC3FBC, 0x11A8CD, 0xE5E5E5, 0x666666,
        0xF14C4C, 0x23D18B, 0xF5F543, 0x3B8EEA, 0xD670D6, 0x29B8DB, 0xFFFFFF,
    ];
    const LIGHT: [u32; 16] = [
        0x000000, 0xCD3131, 0x00BC00, 0x949800, 0x0451A5, 0xBC05BC, 0x0598BC, 0x555555, 0x666666,
        0xCD3131, 0x14CE14, 0xB5BA00, 0x0451A5, 0xBC05BC, 0x0598BC, 0xA5A5A5,
    ];
    let c = if dark { DARK } else { LIGHT }[i as usize & 15];
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// An xterm 256-colour index.
fn indexed(i: u8, dark: bool) -> Color32 {
    match i {
        0..=15 => ansi(i, dark),
        16..=231 => {
            let i = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Color32::from_rgb(level(i / 36), level(i / 6 % 6), level(i % 6))
        }
        _ => {
            let v = 8 + (i - 232) * 10;
            Color32::from_rgb(v, v, v)
        }
    }
}

fn colour(c: vt100::Color, default: Color32, dark: bool) -> Color32 {
    match c {
        vt100::Color::Default => default,
        vt100::Color::Idx(i) => indexed(i, dark),
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
    }
}

/// The bytes a key sends to the shell.
pub fn key_bytes(key: egui::Key, m: egui::Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    use egui::Key;
    let csi = |s: &str| Some(format!("\x1b[{s}").into_bytes());
    let cursor = |c: char| {
        // with Ctrl or Shift: xterm's modified arrows
        let modifier = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.ctrl);
        if modifier > 1 {
            Some(format!("\x1b[1;{modifier}{c}").into_bytes())
        } else if app_cursor {
            Some(format!("\x1bO{c}").into_bytes())
        } else {
            Some(format!("\x1b[{c}").into_bytes())
        }
    };
    if m.ctrl && !m.alt {
        // Ctrl+letter: the control character
        let name = key.name();
        if name.len() == 1 {
            let c = name.as_bytes()[0].to_ascii_uppercase();
            if c.is_ascii_uppercase() {
                return Some(vec![c - b'@']);
            }
        }
        match key {
            Key::OpenBracket => return Some(vec![0x1b]),
            Key::Backslash => return Some(vec![0x1c]),
            Key::CloseBracket => return Some(vec![0x1d]),
            Key::Space => return Some(vec![0]),
            _ => {}
        }
    }
    match key {
        Key::Enter => Some(b"\r".to_vec()),
        Key::Backspace => Some(if m.ctrl { vec![0x08] } else { vec![0x7f] }),
        Key::Tab if m.shift => csi("Z"),
        Key::Tab => Some(b"\t".to_vec()),
        Key::Escape => Some(vec![0x1b]),
        Key::ArrowUp => cursor('A'),
        Key::ArrowDown => cursor('B'),
        Key::ArrowRight => cursor('C'),
        Key::ArrowLeft => cursor('D'),
        Key::Home => cursor('H'),
        Key::End => cursor('F'),
        Key::Insert => csi("2~"),
        Key::Delete => csi("3~"),
        Key::PageUp => csi("5~"),
        Key::PageDown => csi("6~"),
        Key::F1 => Some(b"\x1bOP".to_vec()),
        Key::F2 => Some(b"\x1bOQ".to_vec()),
        Key::F3 => Some(b"\x1bOR".to_vec()),
        Key::F4 => Some(b"\x1bOS".to_vec()),
        Key::F5 => csi("15~"),
        Key::F6 => csi("17~"),
        Key::F7 => csi("18~"),
        Key::F8 => csi("19~"),
        Key::F9 => csi("20~"),
        Key::F10 => csi("21~"),
        Key::F11 => csi("23~"),
        Key::F12 => csi("24~"),
        _ => None,
    }
}

/// The matches of `query` in `lines`; none and an error for a wrong
/// regular expression.
fn search(lines: &[Line], query: &str, case: bool, regex: bool) -> Result<Vec<Hit>, ()> {
    let mut pattern = if regex {
        query.to_string()
    } else {
        fancy_regex::escape(query).into_owned()
    };
    if !case {
        pattern.insert_str(0, "(?i)");
    }
    let re = fancy_regex::Regex::new(&pattern).map_err(|_| ())?;
    let mut hits = Vec::new();
    for line in lines {
        let text = line.text();
        // the characters, by where their bytes start
        let mut chars = text.char_indices().map(|c| c.0).enumerate().peekable();
        let mut char_at = |byte: usize| {
            while let Some((i, b)) = chars.peek().copied() {
                if b >= byte {
                    return i;
                }
                chars.next();
            }
            line.chars.len()
        };
        for m in re.find_iter(&text) {
            // too much backtracking: the rest of the line is left out
            let Ok(m) = m else { break };
            if m.start() == m.end() {
                continue;
            }
            let a = char_at(m.start());
            let b = char_at(m.end());
            hits.push(Hit {
                start: line.at[a],
                end: line.end_of(b),
            });
        }
    }
    if hits.len() > MAX_HITS {
        // the latest ones
        hits.drain(..hits.len() - MAX_HITS);
    }
    Ok(hits)
}

/// The columns of `row` between two places, on a screen `cols` wide.
fn span(row: u64, a: Pos, b: Pos, cols: u16) -> Option<(u16, u16)> {
    if row < a.0 || row > b.0 {
        return None;
    }
    let from = if row == a.0 { a.1 } else { 0 };
    let to = if row == b.0 { b.1.min(cols) } else { cols };
    (from < to).then_some((from, to))
}

/// A time a command took: `40 ms`, `2.5 s`, `2 min 5 s`.
fn took(d: std::time::Duration) -> String {
    let s = d.as_secs_f64();
    if s < 1.0 {
        format!("{} ms", d.as_millis())
    } else if s < 60.0 {
        format!("{s:.1} s")
    } else if s < 3600.0 {
        crate::said!("{} min {} s", s as u64 / 60, s as u64 % 60)
    } else {
        crate::said!("{} h {} min", s as u64 / 3600, s as u64 / 60 % 60)
    }
}

/// The step of a View > Zoom command.
fn zoom_step(id: i32) -> i32 {
    use crate::resources::cmd::{IDM_VIEW_ZOOMIN, IDM_VIEW_ZOOMOUT};
    match id {
        IDM_VIEW_ZOOMIN => 1,
        IDM_VIEW_ZOOMOUT => -1,
        _ => 0,
    }
}

/// The editor's zoom keys, and Ctrl+0 as in other terminals.
fn zoom_keys(ctx: &egui::Context) -> Vec<i32> {
    let mut steps: Vec<i32> = crate::app::editor_zoom_keys(ctx)
        .into_iter()
        .map(zoom_step)
        .collect();
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Num0)) {
        steps.push(0);
    }
    steps
}

impl Pane {
    pub fn new(session: Session, shell: Option<Shell>) -> Pane {
        Pane {
            session,
            shell,
            find: Find::default(),
            sel: None,
            hover: None,
            wheel: 0.0,
            zoom_wheel: 0.0,
            menu_link: None,
            asking: None,
            regain: 0,
            beside: false,
            used: false,
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection()?;
        let text = self.session.screen().text_between(a, b);
        (!text.is_empty()).then_some(text)
    }

    /// The selection in order, unless it is empty.
    fn selection(&self) -> Option<(Pos, Pos)> {
        let (a, b) = self.sel?;
        (a != b).then_some((a.min(b), a.max(b)))
    }

    /// The output of the last command that ended.
    pub fn last_output(&self) -> Option<String> {
        let mut s = self.session.screen();
        let i = s.marks.iter().rposition(|m| m.end.is_some())?;
        s.output_of(i)
    }

    /// Scrolls to the command before (or after) the one at the top.
    pub fn step_command(&mut self, next: bool) -> bool {
        let mut s = self.session.screen();
        let back = s.vt().scrollback() > 0;
        let here = s.view_top();
        let to = if next {
            s.marks.iter().map(|m| m.prompt).find(|r| *r > here)
        } else {
            s.marks.iter().rev().map(|m| m.prompt).find(|r| *r < here)
        };
        match to {
            Some(_) if next && !back => false,
            Some(row) => {
                s.show_row(row, 0);
                true
            }
            None if next && back => {
                s.vt_mut().set_scrollback(0);
                true
            }
            None => false,
        }
    }

    /// Opens the search, for the selected text.
    pub fn open_find(&mut self, ctx: &egui::Context) {
        if let Some(text) = self.selected_text().filter(|t| !t.contains('\n')) {
            self.find.query = text;
        }
        self.find.open = true;
        self.find.focus = true;
        self.find.done = None;
        ctx.request_repaint();
    }

    /// Finds again when the query or the text changed.
    fn find_again(&mut self, now: f64, ctx: &egui::Context) {
        let f = &mut self.find;
        let mut s = self.session.screen();
        let key = FindKey {
            query: f.query.clone(),
            case: f.case,
            regex: f.regex,
            revision: s.revision,
        };
        if f.done.as_ref() == Some(&key) {
            return;
        }
        let typed = f
            .done
            .as_ref()
            .is_none_or(|d| (&d.query, d.case, d.regex) != (&key.query, key.case, key.regex));
        if !typed && now < f.next {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(f.next - now));
            return;
        }
        f.next = now + 0.25;
        let current = f.hits.get(f.at).copied().filter(|_| !typed);
        f.error = false;
        f.hits = if key.query.is_empty() {
            Vec::new()
        } else {
            match search(&s.all_lines(), &key.query, key.case, key.regex) {
                Ok(h) => h,
                Err(()) => {
                    f.error = true;
                    Vec::new()
                }
            }
        };
        f.done = Some(key);
        f.at = match current {
            Some(c) => f
                .hits
                .partition_point(|h| h.start < c.start)
                .min(f.hits.len().saturating_sub(1)),
            // the last one in sight or above
            None => {
                let bottom = s.view_top() + s.vt().size().0.get() as u64;
                f.hits
                    .partition_point(|h| h.start.0 < bottom)
                    .saturating_sub(1)
            }
        };
        if typed {
            if let Some(h) = f.hits.get(f.at) {
                show_hit(&mut s, *h);
            }
        }
    }

    /// To the match before (`older`) or after.
    fn step_hit(&mut self, older: bool) {
        let f = &mut self.find;
        let n = f.hits.len();
        if n == 0 {
            return;
        }
        f.at = if older {
            (f.at + n - 1) % n
        } else {
            (f.at + 1) % n
        };
        show_hit(&mut self.session.screen(), f.hits[f.at]);
    }

    /// The search field, over the top right corner.
    fn find_ui(&mut self, ui: &mut Ui, area: Rect, t: &Theme, acts: &mut Vec<Act>) {
        let ctx = ui.ctx().clone();
        let w = 330.0f32.min(area.width() - 8.0);
        let bar = Rect::from_min_size(
            pos2(area.right() - w - 8.0, area.top() + 2.0),
            vec2(w, 28.0),
        );
        // it keeps the clicks from the text under it
        let back = ui.interact(bar, find_id().with("bar"), Sense::click_and_drag());
        crate::a11y::hidden(&back);
        ui.painter().rect_filled(bar, 3.0, t.dialog_bg);
        ui.painter()
            .rect_stroke(bar, 3.0, Stroke::new(1.0, t.edge), egui::StrokeKind::Inside);
        let mut x = bar.right() - 4.0;
        let mut button = |ui: &mut Ui, key: &str, label: &str, tip: &str, on: bool| {
            let r = Rect::from_min_size(pos2(x - 22.0, bar.top() + 4.0), vec2(22.0, 20.0));
            x -= 23.0;
            let resp = ui.interact(r, find_id().with(key), Sense::click());
            crate::a11y::button(&resp, tip);
            if on {
                ui.painter().rect_filled(r, 2.0, t.selection);
            } else if resp.hovered() {
                ui.painter().rect_filled(r, 2.0, t.hot_bg);
            }
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(12.0),
                t.text,
            );
            resp.on_hover_text(tip).clicked()
        };
        let mut close = button(ui, "close", "✕", "Close (Esc)", false);
        let down = button(ui, "down", "↓", "Next match (Shift+Enter)", false);
        let up = button(ui, "up", "↑", "Previous match (Enter)", false);
        if button(ui, "regex", ".*", "Regular expression", self.find.regex) {
            self.find.regex = !self.find.regex;
        }
        if button(ui, "case", "Aa", "Match case", self.find.case) {
            self.find.case = !self.find.case;
        }
        let count = if self.find.query.is_empty() {
            String::new()
        } else if self.find.error {
            crate::native_lang::ui("Invalid").into_owned()
        } else if self.find.hits.is_empty() {
            crate::native_lang::ui("No results").into_owned()
        } else {
            format!("{} of {}", self.find.at + 1, self.find.hits.len())
        };
        let field = Rect::from_min_max(
            pos2(bar.left() + 4.0, bar.top() + 4.0),
            pos2(x - 72.0, bar.bottom() - 4.0),
        );
        ui.painter().text(
            pos2(x - 4.0, bar.center().y),
            Align2::RIGHT_CENTER,
            count,
            FontId::proportional(11.0),
            if self.find.error { t.error } else { t.dim_text },
        );
        // Enter goes through the matches, and keeps the field
        let has = ui.memory(|m| m.has_focus(find_id()));
        let (mut older, mut newer) = (up, down);
        if has {
            ui.input_mut(|i| {
                if i.consume_key(egui::Modifiers::SHIFT, egui::Key::Enter) {
                    newer = true;
                }
                if i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) {
                    older = true;
                }
                if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
                    close = true;
                }
            });
        }
        let edit = egui::TextEdit::singleline(&mut self.find.query)
            .id(find_id())
            .hint_text("Find in terminal")
            .font(FontId::proportional(12.0));
        let resp = ui.put(field, edit);
        crate::a11y::rename(&resp, "Find in terminal");
        if std::mem::take(&mut self.find.focus) {
            resp.request_focus();
            if let Some(mut state) = egui::TextEdit::load_state(&ctx, find_id()) {
                let end = self.find.query.chars().count();
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(end),
                    )));
                state.store(&ctx, find_id());
            }
        }
        if older || newer {
            self.step_hit(!newer);
        }
        if close {
            self.find.open = false;
            self.find.hits.clear();
            self.find.done = None;
            acts.push(Act::Activate);
        }
    }

    /// What is under the pointer: a link of the program, a web address, or
    /// a file that is there.
    fn find_link(&self, pos: Pos, folders: &[PathBuf]) -> Option<(Vec<(Pos, u16)>, Act)> {
        // the files of a server are not here
        #[cfg(not(target_arch = "wasm32"))]
        let remote = self.session.is_elsewhere()
            || self.shell.as_ref().is_some_and(super::desktop::is_remote);
        #[cfg(target_arch = "wasm32")]
        let remote = true;
        let home =
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
        let mut bases: Vec<PathBuf> = self.session.cwd().into_iter().collect();
        bases.extend(folders.iter().cloned());
        let open = |path: &str, line, column| {
            if remote {
                return None;
            }
            resolve(path, &bases, home.as_deref()).map(|path| Act::OpenPath { path, line, column })
        };
        let mut s = self.session.screen();
        if let Some(l) = s.link_at(pos) {
            let act = match super::stream::file_url_path(&l.url) {
                Some(p) => open(&p, None, None)?,
                None => {
                    // only what a browser or a mail program opens
                    let scheme = l.url.split(':').next().unwrap_or("").to_lowercase();
                    if !matches!(scheme.as_str(), "http" | "https" | "ftp" | "mailto") {
                        return None;
                    }
                    Act::OpenUrl(l.url)
                }
            };
            let cols = s.vt().size().1.get();
            let spans = (l.start.0..=l.end.0)
                .filter_map(|r| span(r, l.start, l.end, cols).map(|(a, b)| ((r, a), b)))
                .collect();
            return Some((spans, act));
        }
        let line = s.line_at(pos.0)?;
        drop(s);
        let i = line.index_at(pos)?;
        candidates(&line.text(), i).into_iter().find_map(|c| {
            let act = match c.target {
                Target::Url(u) => match super::stream::file_url_path(&u) {
                    Some(p) => open(&p, None, None)?,
                    None => Act::OpenUrl(u),
                },
                Target::Path { path, line, column } => open(&path, line, column)?,
            };
            let mut spans: Vec<(Pos, u16)> = Vec::new();
            for k in c.range {
                let (r, col) = line.at[k];
                let end = line.end_of(k + 1).1;
                match spans.last_mut() {
                    Some((p, e)) if p.0 == r => *e = end,
                    _ => spans.push(((r, col), end)),
                }
            }
            Some((spans, act))
        })
    }

    /// Pastes `text`, or asks first when it is risky.
    fn paste(&mut self, text: &str) {
        let bracketed = self.session.screen().vt().bracketed_paste();
        #[cfg(not(target_arch = "wasm32"))]
        let warn = crate::settings_json::terminal().warn_before_paste;
        #[cfg(target_arch = "wasm32")]
        let warn = true;
        if warn && !self.session.exited() {
            let q = Question::new(text);
            if q.risky(bracketed) {
                self.asking = Some(q);
                return;
            }
        }
        self.send_paste(text);
    }

    fn send_paste(&mut self, text: &str) {
        let bracketed = self.session.screen().vt().bracketed_paste();
        self.session.write(&super::paste::bytes(text, bracketed));
        self.used = true;
        self.sel = None;
        self.session.screen().vt_mut().set_scrollback(0);
    }

    /// The question about text that waits.
    fn paste_ui(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let bracketed = self.session.screen().vt().bracketed_paste();
        let Some(q) = &mut self.asking else {
            if self.regain > 0 {
                self.regain -= 1;
                acts.push(Act::Activate);
            }
            return;
        };
        let Some(answer) = q.ui(ctx, bracketed) else {
            return;
        };
        let text = q.answered(answer);
        self.asking = None;
        if let Some(text) = text {
            self.send_paste(&text);
        }
        self.regain = 2;
        acts.push(Act::Activate);
    }

    /// The keys typed and text pasted.
    fn keys(&mut self, ui: &Ui, rows: u16, acts: &mut Vec<Act>) {
        if self.asking.is_some() {
            return;
        }
        let app_cursor = self.session.screen().vt().application_cursor();
        let ended = self.shell.is_some() && self.session.exited();
        let mac = crate::shortcuts::mac::on();
        let mut typed = false;
        for ev in ui.input(|i| i.events.clone()) {
            match ev {
                egui::Event::Text(text) => {
                    self.session.write(text.as_bytes());
                    typed = true;
                }
                egui::Event::Paste(text) => {
                    self.paste(&text);
                    if self.asking.is_some() {
                        // the keys after it are not for the program
                        return;
                    }
                }
                // Ctrl+C and Ctrl+X reach egui as Copy and Cut: with text
                // selected Ctrl+C copies it, else it stops the program (on a
                // Mac these are Cmd's, and Control goes to the shell as a key)
                egui::Event::Copy => {
                    if let Some(text) = self.selected_text() {
                        ui.ctx().copy_text(text);
                        self.sel = None;
                    } else if !mac {
                        self.session.write(&[0x03]);
                        typed = true;
                    }
                }
                egui::Event::Cut if mac => {}
                egui::Event::Cut => {
                    self.session.write(&[0x18]);
                    typed = true;
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers: m,
                    ..
                } => {
                    use egui::Key;
                    // Shift+PageUp/PageDown scroll the history
                    if m.shift && matches!(key, Key::PageUp | Key::PageDown) {
                        let mut s = self.session.screen();
                        let back = s.vt().scrollback();
                        let page = rows as usize;
                        s.vt_mut().set_scrollback(if key == Key::PageUp {
                            back + page
                        } else {
                            back.saturating_sub(page)
                        });
                        continue;
                    }
                    if (m.ctrl || m.command) && m.shift && !m.alt {
                        let own = match key {
                            Key::F => Some(CMD_TERMINAL_FIND),
                            Key::D => Some(CMD_TERMINAL_SPLIT_RIGHT),
                            Key::E => Some(CMD_TERMINAL_SPLIT_DOWN),
                            Key::W => Some(CMD_TERMINAL_CLOSE),
                            Key::ArrowUp => Some(CMD_TERMINAL_PREV_COMMAND),
                            Key::ArrowDown => Some(CMD_TERMINAL_NEXT_COMMAND),
                            _ => None,
                        };
                        if let Some(id) = own {
                            acts.push(Act::Run(id));
                            continue;
                        }
                        if key == Key::C {
                            if let Some(text) = self.selected_text() {
                                ui.ctx().copy_text(text);
                            }
                            continue;
                        }
                        if key == Key::V {
                            if let Some(text) = crate::platform::clipboard_text() {
                                self.paste(&text);
                                if self.asking.is_some() {
                                    return;
                                }
                            }
                            continue;
                        }
                    }
                    if m.alt
                        && !m.ctrl
                        && !m.shift
                        && matches!(
                            key,
                            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown
                        )
                        && self.beside
                    {
                        acts.push(Act::Go(key));
                        continue;
                    }
                    if ended && key == Key::Enter {
                        acts.push(Act::Again);
                        continue;
                    }
                    if let Some(bytes) = key_bytes(key, m, app_cursor) {
                        self.session.write(&bytes);
                        typed = true;
                    }
                }
                _ => {}
            }
        }
        if typed {
            self.used = true;
            self.sel = None;
            self.session.screen().vt_mut().set_scrollback(0);
        }
    }

    /// The word or path at `pos`, for a double-click.
    fn word_at(&self, pos: Pos) -> Option<(Pos, Pos)> {
        let line = self.session.screen().line_at(pos.0)?;
        let i = line.index_at(pos)?;
        let part = |c: char| c.is_alphanumeric() || "_-./\\~:@%+".contains(c);
        if !part(line.chars[i]) {
            return Some((line.at[i], line.end_of(i + 1)));
        }
        let a = line.chars[..i]
            .iter()
            .rposition(|c| !part(*c))
            .map_or(0, |k| k + 1);
        let b = line.chars[i..]
            .iter()
            .position(|c| !part(*c))
            .map_or(line.chars.len(), |k| i + k);
        Some((line.at[a], line.end_of(b)))
    }

    /// Draws the terminal in `body` and takes its keys when it is the
    /// `active` one, its text `zoom` points larger than usual. Returns the
    /// size it has, and what it asks for.
    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        body: Rect,
        active: bool,
        id: egui::Id,
        t: &Theme,
        folders: &[PathBuf],
        zoom: i32,
    ) -> (Size, Vec<Act>) {
        let ctx = ui.ctx().clone();
        let mut acts = Vec::new();
        let dark = t.is_dark();
        let (fg, bg) = (t.text, t.ctrl_bg);
        let text_size = TEXT_SIZE + zoom as f32;
        let mut font = FontId::monospace(text_size);
        let (mut cw, mut rh) = ui.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
        let left = if self.shell.is_some() { GUTTER } else { PAD };
        let ppp = ctx.pixels_per_point();
        let elsewhere = self.session.is_elsewhere();
        if elsewhere {
            // it has the size of the other window: smaller letters make it
            // fit into this one
            let Size { rows, cols, .. } = self.session.size();
            let fit = ((body.width() - left - PAD) / (cw * cols as f32))
                .min((body.height() - 2.0 * PAD) / (rh * rows as f32));
            if fit < 1.0 {
                font.size = (text_size * fit).floor().max(6.0);
                (cw, rh) = ui.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
            }
        }
        let own = Size {
            rows: (((body.height() - 2.0 * PAD) / rh).floor() as u16).max(1),
            cols: (((body.width() - left - PAD) / cw).floor() as u16).max(2),
            cell: (cw * ppp, rh * ppp),
        };
        let size = if elsewhere {
            Size {
                cell: own.cell,
                ..self.session.size()
            }
        } else {
            own
        };
        let resp = ui.interact(body, id, Sense::click_and_drag());
        if resp.clicked() || resp.drag_started() || resp.secondary_clicked() {
            if active {
                ui.memory_mut(|m| m.request_focus(id));
            } else {
                acts.push(Act::Activate);
            }
        }
        let focused = active && ui.memory(|m| m.has_focus(id));
        if focused {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    egui::EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                )
            });
        }
        if self.session.resize(size) {
            self.sel = None;
            self.hover = None;
        }
        // the zoom keys, also while the search has the keyboard
        if focused || active && self.find.open && ui.memory(|m| m.has_focus(find_id())) {
            acts.extend(zoom_keys(&ctx).into_iter().map(Act::Zoom));
        }
        if focused {
            self.keys(ui, size.rows, &mut acts);
        }
        if self.find.open {
            self.find_again(ui.input(|i| i.time), &ctx);
        }
        // the mouse wheel scrolls the history, and zooms with Ctrl
        if resp.contains_pointer() {
            let mut steps = Vec::new();
            let turned = self.zoom_wheel + crate::app::wheel_turned(ui);
            self.zoom_wheel = crate::app::wheel_zoom_steps(turned, &mut steps);
            acts.extend(steps.into_iter().map(zoom_step).map(Act::Zoom));
            self.wheel += crate::autoscroll::wheel(ui, [false, true]).y / rh;
            let lines = self.wheel.trunc();
            self.wheel -= lines;
            if lines != 0.0 {
                let mut s = self.session.screen();
                let back = s.vt().scrollback() as i64 + lines as i64;
                s.vt_mut().set_scrollback(back.max(0) as usize);
            }
        }
        let origin = body.min + vec2(left, PAD);
        let (view_top, first, alt) = {
            let s = self.session.screen();
            (s.view_top(), s.first(), s.vt().alternate_screen())
        };
        // the cell at a point of the window; a selection's end is between
        // two cells
        let cell_at = |p: egui::Pos2, between: bool| -> Pos {
            let r = ((p.y - origin.y) / rh)
                .floor()
                .clamp(0.0, size.rows as f32 - 1.0);
            let c = (p.x - origin.x) / cw + if between { 0.5 } else { 0.0 };
            let c = c.floor().clamp(0.0, size.cols as f32);
            (view_top + r as u64, c as u16)
        };
        let command_key = ui.input(|i| i.modifiers.command);
        // the link under the pointer
        let pointer = resp
            .hover_pos()
            .filter(|p| p.x >= origin.x && !resp.dragged());
        match pointer {
            Some(p) => {
                let pos = cell_at(p, false);
                let revision = self.session.screen().revision;
                let same = self
                    .hover
                    .as_ref()
                    .is_some_and(|h| h.pos == pos && h.revision == revision);
                if !same {
                    let found = self.find_link(pos, folders);
                    self.hover = Some(Hover {
                        pos,
                        revision,
                        found,
                    });
                }
            }
            None => self.hover = None,
        }
        let link = self.hover.as_ref().and_then(|h| h.found.clone());
        if let Some((_, act)) = &link {
            if command_key {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                if resp.clicked() {
                    acts.push(act.clone());
                }
            }
            let what = match act {
                Act::OpenPath { path, line, .. } => match line {
                    Some(l) => format!("{}, line {l}", path.display()),
                    None => path.display().to_string(),
                },
                Act::OpenUrl(u) => u.clone(),
                _ => String::new(),
            };
            let key = crate::shortcuts::shown("Ctrl");
            resp.clone()
                .on_hover_text_at_pointer(format!("{key}+Click to open {what}"));
        } else if pointer.is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::Text);
        }
        // the mouse selects
        if resp.triple_clicked() {
            if let Some(line) = resp
                .interact_pointer_pos()
                .and_then(|p| self.session.screen().line_at(cell_at(p, false).0))
            {
                self.sel = line.at.first().map(|a| (*a, line.end_of(line.chars.len())));
            }
        } else if resp.double_clicked() {
            self.sel = resp
                .interact_pointer_pos()
                .and_then(|p| self.word_at(cell_at(p, false)));
        } else if resp.clicked() {
            self.sel = None;
        }
        if resp.drag_started_by(egui::PointerButton::Primary) {
            if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
                let at = cell_at(p, true);
                self.sel = Some((at, at));
            }
        } else if resp.dragged_by(egui::PointerButton::Primary) {
            if let (Some(p), Some(sel)) = (resp.interact_pointer_pos(), &mut self.sel) {
                sel.1 = cell_at(p, true);
                // past the edge: on through the history
                let by = if p.y < body.top() {
                    1
                } else if p.y > body.bottom() {
                    -1
                } else {
                    0
                };
                if by != 0 {
                    let mut s = self.session.screen();
                    let back = s.vt().scrollback() as i64 + by;
                    s.vt_mut().set_scrollback(back.max(0) as usize);
                    ctx.request_repaint();
                }
            }
        }
        if self.sel.is_some_and(|(a, b)| a.0 < first || b.0 < first) {
            self.sel = None;
        }

        let painter = ui.painter_at(body);
        painter.rect_filled(body, 0.0, bg);
        // Preferences > Background Image: behind the text and its colours
        if let Some(b) = crate::backdrop::terminal(&ctx).and_then(|b| b.within(body, ppp)) {
            b.paint(&painter, body);
        }
        let selection = self.selection();
        let hits = &self.find.hits;
        let (current, open) = (self.find.at, self.find.open);
        let a11y = crate::a11y::enabled(&ctx);
        let mut screen = self.session.screen();
        // as it is after the keys and the wheel
        let view_top = screen.view_top();
        let vt = screen.vt();
        let scrolled = vt.scrollback() > 0;
        let (srows, scols) = (vt.size().0.get(), vt.size().1.get());
        let cells = |row: u16, from: u16, to: u16| {
            Rect::from_min_size(
                pos2(origin.x + from as f32 * cw, origin.y + row as f32 * rh),
                vec2((to - from) as f32 * cw, rh),
            )
        };
        let hits_from = hits.partition_point(|h| h.end.0 < view_top);
        for r in 0..srows {
            let abs = view_top + r as u64;
            let y = origin.y + r as f32 * rh;
            let mut job = egui::text::LayoutJob::default();
            let mut c = 0;
            while c < scols {
                let Some(cell) = vt.cell(r, c) else {
                    break;
                };
                if cell.is_wide_continuation() {
                    c += 1;
                    continue;
                }
                let mut f = colour(cell.fgcolor(), fg, dark);
                let mut b = colour(cell.bgcolor(), bg, dark);
                if cell.inverse() {
                    std::mem::swap(&mut f, &mut b);
                }
                if cell.bold() {
                    if let vt100::Color::Idx(i @ 0..=7) = cell.fgcolor() {
                        f = ansi(i + 8, dark);
                    }
                }
                if cell.dim() {
                    f = f.gamma_multiply(0.6);
                }
                if b != bg {
                    let width = if cell.is_wide() { 2 } else { 1 };
                    painter.rect_filled(cells(r, c, c + width), 0.0, b);
                }
                let text = if cell.has_contents() {
                    cell.contents()
                } else {
                    " "
                };
                job.append(
                    text,
                    0.0,
                    egui::TextFormat {
                        font_id: font.clone(),
                        color: f,
                        italics: cell.italic(),
                        underline: if cell.underline() {
                            Stroke::new(1.0, f)
                        } else {
                            Stroke::NONE
                        },
                        ..Default::default()
                    },
                );
                c += 1;
            }
            if let Some((a, b)) = selection.and_then(|(a, b)| span(abs, a, b, scols)) {
                painter.rect_filled(cells(r, a, b), 0.0, t.editor.selection);
            }
            if open {
                for (i, h) in hits.iter().enumerate().skip(hits_from) {
                    if h.start.0 > abs {
                        break;
                    }
                    if let Some((a, b)) = span(abs, h.start, h.end, scols) {
                        let r = cells(r, a, b);
                        painter.rect_filled(r, 0.0, HIT.gamma_multiply(0.35));
                        if i == current {
                            painter.rect_filled(r, 0.0, HIT.gamma_multiply(0.35));
                            painter.rect_stroke(
                                r,
                                0.0,
                                Stroke::new(1.0, HIT),
                                egui::StrokeKind::Inside,
                            );
                        }
                    }
                }
            }
            // each cell at its own column, whatever the font does with
            // characters it lacks
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            painter.galley(pos2(origin.x, y), galley, fg);
        }
        if let Some((spans, _)) = &link {
            for ((row, a), b) in spans {
                if (view_top..view_top + srows as u64).contains(row) {
                    let r = cells((row - view_top) as u16, *a, *b);
                    painter.hline(r.x_range(), r.bottom() - 1.0, Stroke::new(1.0, t.link));
                }
            }
        }
        let (crow, ccol) = vt.cursor_position();
        let cursor = (!vt.hide_cursor() && !scrolled).then_some((crow, ccol.min(scols - 1)));
        if let Some((r, c)) = cursor {
            let r = cells(r, c, c + 1);
            if focused {
                painter.rect_filled(r, 0.0, fg.gamma_multiply(0.6));
            } else {
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, fg), egui::StrokeKind::Inside);
            }
        }
        // the pictures, over the rows kept free for them
        let base = if alt { 0 } else { view_top };
        // see textures::Seen
        let lost = screen.seen.lost();
        for p in &mut screen.pictures {
            if lost {
                p.texture = None;
            }
            if p.row >= base + srows as u64 || p.row + p.rows as u64 <= base {
                continue;
            }
            let image = &p.image;
            let texture = p.texture.get_or_insert_with(|| {
                ctx.load_texture(
                    "terminal picture",
                    image.clone(),
                    egui::TextureOptions::LINEAR,
                )
            });
            let y = origin.y + (p.row as f64 - base as f64) as f32 * rh;
            let r = Rect::from_min_size(
                pos2(origin.x + p.col as f32 * cw, y),
                vec2(p.size.0 / ppp, p.size.1 / ppp),
            );
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(texture.id(), r, uv, Color32::WHITE);
        }
        // how far back it is, and where the matches are
        let total = screen.vt().scrollback_len() + srows as usize;
        if !alt && total > srows as usize && (scrolled || resp.hovered() || open) {
            let track = Rect::from_min_max(pos2(body.right() - 5.0, body.top()), body.max);
            let y = |row: u64| track.top() + track.height() * (row - first) as f32 / total as f32;
            let thumb = Rect::from_min_max(
                pos2(track.left(), y(view_top)),
                pos2(track.right(), y(view_top + srows as u64)),
            );
            painter.rect_filled(thumb, 2.0, t.dim_text.gamma_multiply(0.4));
            if open {
                let mut last = f32::MIN;
                for h in hits.iter().filter(|h| h.start.0 >= first) {
                    let at = y(h.start.0);
                    if at - last >= 1.0 {
                        painter.hline(track.x_range(), at, Stroke::new(1.5, HIT));
                        last = at;
                    }
                }
            }
        }
        // screen readers: the rows on screen, and the cursor in them
        if a11y {
            let lines: Vec<String> = screen.vt().rows(0, scols).collect();
            crate::a11y::read_only_text(
                ui,
                &resp,
                egui::Role::Terminal,
                "Terminal",
                &lines,
                cursor.map(|(r, c)| (r as usize, c as usize)),
                origin,
                &font,
            );
        }
        let marks: Vec<(usize, u16)> = if alt || self.shell.is_none() {
            Vec::new()
        } else {
            screen
                .marks
                .iter()
                .enumerate()
                .filter(|(_, m)| {
                    !m.pending() && (view_top..view_top + srows as u64).contains(&m.prompt)
                })
                .map(|(i, m)| (i, (m.prompt - view_top) as u16))
                .collect()
        };
        drop(screen);
        for (i, row) in marks {
            self.mark_ui(ui, i, cells(row, 0, 1), body.left(), id, t, &mut acts);
        }
        if self.session.exited() {
            let code = self.session.exit_code();
            let ended = match (&self.shell, code) {
                (None, Some(code)) => format!(
                    "The task ended with exit code {code}. Run > Rerun Last Task runs it again."
                ),
                (None, None) => "The task has ended.".to_string(),
                (Some(_), Some(code)) if code != 0 => format!(
                    "The shell has ended with exit code {code}. Press Enter to start it again."
                ),
                _ => "The shell has ended. Press Enter to start it again.".to_string(),
            };
            painter.text(
                body.right_bottom() - vec2(8.0, 6.0),
                Align2::RIGHT_BOTTOM,
                ended,
                FontId::proportional(12.0),
                t.dim_text,
            );
        }
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Terminal, true, "Terminal"));
        self.menu(&resp, &link, &mut acts);
        self.paste_ui(&ctx, &mut acts);
        // one field at a time: that of the terminal typed in
        if self.find.open && active {
            self.find_ui(ui, body, t, &mut acts);
        }
        (size, acts)
    }

    /// The menu of a right-click.
    fn menu(
        &mut self,
        resp: &egui::Response,
        link: &Option<(Vec<(Pos, u16)>, Act)>,
        acts: &mut Vec<Act>,
    ) {
        if resp.secondary_clicked() {
            self.menu_link = link.as_ref().map(|l| l.1.clone());
        }
        resp.context_menu(|ui| {
            if let Some(act) = self.menu_link.clone() {
                if ui.button("Open Link").clicked() {
                    acts.push(act);
                    ui.close();
                }
                ui.separator();
            }
            let selected = self.selection().is_some();
            if ui
                .add_enabled(selected, egui::Button::new("Copy"))
                .clicked()
            {
                if let Some(text) = self.selected_text() {
                    ui.ctx().copy_text(text);
                }
                ui.close();
            }
            if ui.button("Paste").clicked() {
                if let Some(text) = crate::platform::clipboard_text() {
                    self.paste(&text);
                }
                acts.push(Act::Activate);
                ui.close();
            }
            ui.separator();
            for (label, id) in [
                ("Find in Terminal", CMD_TERMINAL_FIND),
                ("Copy Last Command Output", CMD_TERMINAL_COPY_OUTPUT),
            ] {
                if ui.button(label).clicked() {
                    acts.push(Act::Activate);
                    acts.push(Act::Run(id));
                    ui.close();
                }
            }
            if self.session.is_elsewhere() {
                return;
            }
            ui.separator();
            for (label, id) in [
                ("Split Terminal Right", CMD_TERMINAL_SPLIT_RIGHT),
                ("Split Terminal Down", CMD_TERMINAL_SPLIT_DOWN),
                ("Close Terminal", CMD_TERMINAL_CLOSE),
            ] {
                if ui.button(label).clicked() {
                    acts.push(Act::Activate);
                    acts.push(Act::Run(id));
                    ui.close();
                }
            }
        });
    }

    /// The mark beside a command: a dot when it did well, a cross when it
    /// failed, a ring while it runs. A click offers what can be done.
    #[allow(clippy::too_many_arguments)]
    fn mark_ui(
        &mut self,
        ui: &mut Ui,
        i: usize,
        cell: Rect,
        left: f32,
        id: egui::Id,
        t: &Theme,
        acts: &mut Vec<Act>,
    ) {
        let Some(m) = self.session.screen().marks.get(i).cloned() else {
            return;
        };
        let r = Rect::from_min_max(pos2(left, cell.top()), pos2(cell.left(), cell.bottom()));
        let resp = ui.interact(r, id.with(("mark", m.prompt)), Sense::click());
        let c = pos2(left + GUTTER / 2.0, r.center().y);
        let dark = t.is_dark();
        let painter = ui.painter();
        let result = if m.end.is_none() {
            painter.circle_stroke(c, 3.0, Stroke::new(1.0, t.dim_text));
            crate::native_lang::ui("Running").into_owned()
        } else if m.failed() {
            let s = Stroke::new(1.5, ansi(9, dark));
            painter.line_segment([c - vec2(3.0, 3.0), c + vec2(3.0, 3.0)], s);
            painter.line_segment([c + vec2(-3.0, 3.0), c + vec2(3.0, -3.0)], s);
            format!("Failed with exit code {}", m.exit.unwrap_or_default())
        } else if m.exit.is_some() {
            painter.circle_filled(c, 3.0, ansi(2, dark));
            crate::native_lang::ui("Succeeded").into_owned()
        } else {
            // the Command Prompt does not say how it went
            painter.circle_filled(c, 3.0, t.dim_text);
            crate::native_lang::ui("Ended").into_owned()
        };
        if resp.hovered() {
            painter.rect_stroke(
                r,
                2.0,
                Stroke::new(1.0, t.hot_edge),
                egui::StrokeKind::Inside,
            );
        }
        crate::a11y::button(&resp, &format!("{}: {result}", m.command));
        let mut tip = format!("{}\n{result}", m.command);
        if let Some(d) = m.took {
            tip.push_str(&format!(" in {}", took(d)));
        }
        if let Some(d) = &m.cwd {
            tip.push_str(&format!("\n{d}"));
        }
        tip.push_str("\nClick for more");
        let resp = resp.on_hover_text(tip);
        egui::Popup::menu(&resp).show(|ui| {
            if ui.button("Copy Command").clicked() {
                ui.ctx().copy_text(m.command.clone());
                ui.close();
            }
            if ui.button("Copy Output").clicked() {
                if let Some(text) = self.session.screen().output_of(i) {
                    ui.ctx().copy_text(text);
                }
                ui.close();
            }
            if ui.button("Select Output").clicked() {
                self.sel = m
                    .output
                    .map(|o| ((o, 0), (m.end.unwrap_or(u64::MAX).max(o), 0)));
                ui.close();
            }
            ui.separator();
            if ui
                .button("Type Command Again")
                .on_hover_text("Puts the command at the prompt; Enter runs it")
                .clicked()
            {
                // a line break would run it, or what follows it
                let line: String = m
                    .command
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect();
                self.session.write(line.as_bytes());
                acts.push(Act::Activate);
                ui.close();
            }
        });
    }
}

/// The colour of matches.
const HIT: Color32 = Color32::from_rgb(0xE8, 0x9A, 0x1C);

/// Scrolls to a match, unless it is in sight.
fn show_hit(s: &mut Screen, h: Hit) {
    let height = s.vt().size().0.get() as u64;
    let top = s.view_top();
    // the search field covers the first rows
    if h.start.0 < top + 2 || h.end.0 >= top + height {
        s.show_row(h.start.0, height / 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let none = egui::Modifiers::NONE;
        assert_eq!(
            key_bytes(egui::Key::Enter, none, false),
            Some(b"\r".to_vec())
        );
        assert_eq!(
            key_bytes(egui::Key::ArrowUp, none, false),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            key_bytes(egui::Key::ArrowUp, none, true),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(
            key_bytes(egui::Key::C, egui::Modifiers::CTRL, false),
            Some(vec![3])
        );
        assert_eq!(
            key_bytes(egui::Key::ArrowLeft, egui::Modifiers::CTRL, false),
            Some(b"\x1b[1;5D".to_vec())
        );
        assert_eq!(indexed(196, true), Color32::from_rgb(255, 0, 0));
    }

    #[test]
    fn searches_across_wrapped_rows() {
        let mut s = Screen::new(5, 10);
        s.feed("one two ERROR here\r\n漢 error\r\n".as_bytes());
        let lines = s.all_lines();
        let hits = search(&lines, "error", false, false).unwrap();
        assert_eq!(
            hits,
            [
                Hit {
                    start: (0, 8),
                    end: (1, 3)
                },
                Hit {
                    start: (2, 3),
                    end: (2, 8)
                }
            ]
        );
        assert_eq!(search(&lines, "error", true, false).unwrap().len(), 1);
        assert_eq!(search(&lines, r"\bt\w+", false, true).unwrap().len(), 1);
        assert_eq!(search(&lines, "t.o", false, false).unwrap().len(), 0);
        assert!(search(&lines, "(", false, true).is_err());
        assert_eq!(span(0, (0, 8), (1, 3), 10), Some((8, 10)));
        assert_eq!(span(1, (0, 8), (1, 3), 10), Some((0, 3)));
        assert_eq!(span(2, (0, 8), (1, 3), 10), None);
    }

    #[test]
    fn times() {
        let s = std::time::Duration::from_secs;
        assert_eq!(took(s(2)), "2.0 s");
        assert_eq!(took(s(125)), "2 min 5 s");
        assert_eq!(took(s(7260)), "2 h 1 min");
    }
}
