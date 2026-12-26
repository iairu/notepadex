//! The screen of a terminal and what programs say about it: the commands
//! run (shell integration, `OSC 133` and VS Code's `OSC 633`), the folder
//! the shell is in, links (`OSC 8`) and pictures. vt100 draws the text.
//!
//! Rows are counted from the first one the terminal ever had, so a mark
//! keeps its row while the output scrolls, until the row leaves the
//! history.

use super::pictures::{Iterm, Kitty, KittyStore, Picture};
use super::stream::{file_url_path, percent_decode, unescape_633, Piece, Splitter};
#[cfg(not(target_arch = "wasm32"))]
use crate::build_errors::Reader;
use std::num::NonZeroU16;
use std::sync::Arc;
use std::time::Duration;
use unicode_width::UnicodeWidthChar as _;
use web_time::Instant;

/// The rows kept above the screen.
pub const HISTORY: usize = 5000;
/// The rows that leave the screen are read for errors by so many.
#[cfg(not(target_arch = "wasm32"))]
const READ_ROWS: u64 = 500;
const MAX_MARKS: usize = 2000;
const MAX_LINKS: usize = 4000;
const MAX_PICTURES: usize = 200;
const MAX_PICTURE_BYTES: usize = 256 << 20;

/// A row (from the first one ever) and a column.
pub type Pos = (u64, u16);

/// A command run at the prompt.
#[derive(Debug, Clone)]
pub struct Mark {
    /// The first row of its prompt.
    pub prompt: u64,
    /// Where the command is typed.
    input: Option<Pos>,
    pub command: String,
    /// The first row of its output, once it runs.
    pub output: Option<u64>,
    /// The row after its output, once it ended.
    pub end: Option<u64>,
    pub exit: Option<i32>,
    started: Option<Instant>,
    pub took: Option<Duration>,
    pub cwd: Option<String>,
}

impl Mark {
    /// Typed, or about to be: it has not run.
    pub fn pending(&self) -> bool {
        self.output.is_none()
    }

    pub fn failed(&self) -> bool {
        self.exit.is_some_and(|c| c != 0)
    }
}

/// A link a program wrote with `OSC 8`.
#[derive(Debug, Clone)]
pub struct Link {
    pub start: Pos,
    pub end: Pos,
    pub url: String,
    /// The text it was on, to tell when something else is there now.
    text: String,
}

/// A picture on the screen.
pub struct Shown {
    /// Its first row: from the first ever, or of the full-screen program's
    /// screen.
    pub row: u64,
    pub col: u16,
    pub cols: u16,
    pub rows: u16,
    /// In pixels.
    pub size: (f32, f32),
    pub alt: bool,
    pub image: Arc<egui::ColorImage>,
    pub texture: Option<egui::TextureHandle>,
    kitty: Option<(u32, u32)>,
}

/// Answers the questions programs ask the terminal (where the cursor
/// is), keeps the title they set, and counts the rows that are gone.
#[derive(Default)]
pub struct Replies {
    pending: Vec<u8>,
    title: String,
    gone: u64,
    /// A character cell in pixels.
    cell: (f32, f32),
}

impl vt100::Callbacks for Replies {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        i1: Option<u8>,
        _i2: Option<u8>,
        params: &[&[u16]],
        c: char,
    ) {
        let first = params.first().and_then(|p| p.first()).copied();
        // DSR: report the cursor position, or that all is well
        if c == 'n' && i1.is_none() {
            match first {
                Some(6) => {
                    let (r, col) = screen.cursor_position();
                    self.pending
                        .extend(format!("\x1b[{};{}R", r + 1, col + 1).into_bytes());
                }
                Some(5) => self.pending.extend(b"\x1b[0n"),
                _ => {}
            }
        }
        // DA: a VT220 that shows Sixel pictures (4) and colours (22)
        if c == 'c' && i1.is_none() {
            self.pending.extend(b"\x1b[?62;4;22c");
        }
        // the size of the screen and of a cell, which programs that show
        // pictures ask for
        if c == 't' && i1.is_none() {
            let (rows, cols) = screen.size();
            let (rows, cols) = (rows.get(), cols.get());
            let (w, h) = self.cell;
            let answer = match first {
                Some(14) => format!(
                    "\x1b[4;{};{}t",
                    (h * rows as f32) as u32,
                    (w * cols as f32) as u32
                ),
                Some(16) => format!("\x1b[6;{};{}t", h as u32, w as u32),
                Some(18) => format!("\x1b[8;{rows};{cols}t"),
                _ => return,
            };
            self.pending.extend(answer.into_bytes());
        }
    }

    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        self.title = String::from_utf8_lossy(title).into_owned();
    }

    fn on_scroll(&mut self, _: vt100::capture::RowContents<'_>, alternate_screen: bool) {
        if !alternate_screen {
            self.gone += 1;
        }
    }
}

/// A line of text over the rows it wraps on.
#[derive(Debug, Default)]
pub struct Line {
    /// Its first row.
    pub row: u64,
    pub chars: Vec<char>,
    /// Where each character is.
    pub at: Vec<Pos>,
}

impl Line {
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    /// The character at `pos`, if there is one.
    pub fn index_at(&self, pos: Pos) -> Option<usize> {
        let i = self.at.partition_point(|p| *p <= pos).checked_sub(1)?;
        let (row, col) = self.at[i];
        let width = self.chars[i].width().unwrap_or(1).max(1) as u16;
        (row == pos.0 && pos.1 < col + width).then_some(i)
    }

    /// Where its text ends.
    fn end(&self) -> Pos {
        if self.chars.is_empty() {
            (self.row, 0)
        } else {
            self.end_of(self.chars.len())
        }
    }

    /// Where the character before index `end` ends.
    pub fn end_of(&self, end: usize) -> Pos {
        match end.checked_sub(1).and_then(|i| self.at.get(i)) {
            Some(&(r, c)) => (r, c + self.chars[end - 1].width().unwrap_or(1) as u16),
            None => (0, 0),
        }
    }
}

pub struct Screen {
    parser: vt100::Parser<Replies>,
    splitter: Splitter,
    iterm: Iterm,
    kitty: KittyStore,
    pub marks: Vec<Mark>,
    pub pictures: Vec<Shown>,
    pub seen: crate::textures::Seen,
    pub links: Vec<Link>,
    open_link: Option<(String, Pos)>,
    /// The folder the shell says it is in.
    pub cwd: Option<String>,
    /// Goes up with all that is written.
    pub revision: u64,
    /// Looks for a task's errors (crate::build_errors) in the rows that
    /// left the screen, and the first row it has not read.
    #[cfg(not(target_arch = "wasm32"))]
    errors: Option<(u64, Reader)>,
}

fn nz(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v.max(1)).expect("not zero")
}

/// What draws the screen as it is now on another one, for those who watch
/// it from elsewhere. What scrolled out of it is left out.
pub fn snapshot(screen: &mut Screen) -> Vec<u8> {
    let title: String = screen.title().chars().filter(|c| !c.is_control()).collect();
    let vt = screen.vt_mut();
    let back = vt.scrollback();
    vt.set_scrollback(0);
    let mut out = String::from("\x1bc");
    if vt.alternate_screen() {
        out.push_str("\x1b[?1049h");
    }
    out.push_str(&vt.state_formatted());
    vt.set_scrollback(back);
    out.push_str(&format!("\x1b]2;{title}\x07"));
    out.into_bytes()
}

impl Screen {
    pub fn new(rows: u16, cols: u16) -> Screen {
        Screen {
            parser: vt100::Parser::new_with_callbacks(
                nz(rows),
                nz(cols),
                HISTORY,
                Replies {
                    cell: (8.0, 16.0),
                    ..Default::default()
                },
            ),
            splitter: Splitter::default(),
            iterm: Iterm::default(),
            kitty: KittyStore::default(),
            marks: Vec::new(),
            pictures: Vec::new(),
            seen: Default::default(),
            links: Vec::new(),
            open_link: None,
            cwd: None,
            revision: 0,
            #[cfg(not(target_arch = "wasm32"))]
            errors: None,
        }
    }

    pub fn vt(&self) -> &vt100::Screen {
        self.parser.screen()
    }

    pub fn vt_mut(&mut self) -> &mut vt100::Screen {
        self.parser.screen_mut()
    }

    pub fn title(&self) -> &str {
        &self.parser.callbacks().title
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.revision += 1;
        let (_, old) = self.vt().size();
        if old.get() != cols && !self.alt() {
            self.reflow(rows, cols);
            return;
        }
        // the screen goes back to the end of the history: keep the place
        let back = self.vt().scrollback();
        self.parser.set_size(nz(rows), nz(cols));
        self.vt_mut().set_scrollback(back);
    }

    /// Another width: the lines wrap anew (vt100 would cut them off). All
    /// the text is written again into a new screen, and what is noted by
    /// its row moves along.
    fn reflow(&mut self, rows: u16, cols: u16) {
        let back = self.vt().scrollback();
        let view = (self.view_top(), 0);
        let cursor = self.cursor();
        let mut old = self.all_lines();
        // the empty rows under the text and the cursor
        while old
            .last()
            .is_some_and(|l| l.chars.is_empty() && l.row > cursor.0)
        {
            old.pop();
        }
        let mut text = String::new();
        let mut state = vt100::capture::BasicFormattedCaptureState::new();
        let _ = self.vt().write_contents_formatted_basic(
            &mut text,
            vt100::capture::BasicFormattedCaptureRange::Full(&mut state),
        );
        let text = text
            .split('\n')
            .take(old.len())
            .collect::<Vec<_>>()
            .join("\r\n");
        let mut after = self.vt().input_mode_formatted();
        after.push_str(&self.vt().attributes_formatted());
        if self.vt().hide_cursor() {
            after.push_str("\x1b[?25l");
        }
        let replies = std::mem::take(self.parser.callbacks_mut());
        self.parser = vt100::Parser::new_with_callbacks(nz(rows), nz(cols), HISTORY, replies);
        self.parser.process(text.as_bytes());

        let new = self.all_lines();
        let end = self.cursor().0;
        let last = new.iter().rposition(|l| l.row <= end).unwrap_or(0);
        let place = |p: Pos| -> Pos {
            let Some(i) = old.partition_point(|l| l.row <= p.0).checked_sub(1) else {
                return p;
            };
            // lines are lost at the top when the history is full
            let Some(to) = (last + i + 1)
                .checked_sub(old.len())
                .and_then(|k| new.get(k))
            else {
                return (0, 0);
            };
            let from = &old[i];
            let k = from.at.partition_point(|a| *a < p);
            if let Some(at) = to.at.get(k) {
                return *at;
            }
            // past the text of the line
            let (r, c) = to.end();
            let (er, ec) = from.end();
            if p.0 > er {
                (r + p.0 - er, p.1.min(cols - 1))
            } else {
                (r, (c + p.1.saturating_sub(ec)).min(cols))
            }
        };
        let row = |r: u64| place((r, 0)).0;
        for m in &mut self.marks {
            m.prompt = row(m.prompt);
            m.input = m.input.map(place);
            m.output = m.output.map(row);
            m.end = m.end.map(row);
        }
        for l in &mut self.links {
            l.start = place(l.start);
            l.end = place(l.end);
        }
        for p in &mut self.pictures {
            p.row = row(p.row);
        }
        if let Some((_, at)) = &mut self.open_link {
            *at = place(*at);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((next, _)) = &mut self.errors {
            *next = row(*next);
        }
        let cursor = place(cursor);
        let top = place(view).0;
        let r = cursor.0.saturating_sub(self.top()) + 1;
        after.push_str(&format!("\x1b[{r};{}H", cursor.1 + 1));
        self.parser.process(after.as_bytes());
        if back > 0 {
            self.show_row(top, 0);
        }
        self.tidy();
    }

    pub fn set_cell(&mut self, w: f32, h: f32) {
        self.parser.callbacks_mut().cell = (w.max(1.0), h.max(1.0));
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn cell(&self) -> (f32, f32) {
        self.parser.callbacks().cell
    }

    fn alt(&self) -> bool {
        self.vt().alternate_screen()
    }

    /// The first row still kept.
    pub fn first(&self) -> u64 {
        self.parser.callbacks().gone
    }

    /// The row at the top of the screen, when not scrolled back.
    pub fn top(&self) -> u64 {
        self.first() + self.vt().scrollback_len() as u64
    }

    /// The row shown at the top.
    pub fn view_top(&self) -> u64 {
        self.top() - self.vt().scrollback() as u64
    }

    /// Scrolls so that `row` is `above` rows under the top.
    pub fn show_row(&mut self, row: u64, above: u64) {
        let back = self.top().saturating_sub(row.saturating_sub(above));
        self.vt_mut().set_scrollback(back as usize);
    }

    fn cursor(&self) -> Pos {
        let (r, c) = self.vt().cursor_position();
        (self.top() + r as u64, c)
    }

    /// Takes in what a program wrote; returns what to answer it.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.revision += 1;
        for piece in self.splitter.feed(bytes) {
            match piece {
                Piece::Text(t) => self.parser.process(&t),
                Piece::Osc(b) => self.osc(&b),
                Piece::Apc(b) => {
                    if let Some(body) = b.strip_prefix(b"G") {
                        let (what, answer) = self.kitty.command(body);
                        match what {
                            Some(Kitty::Show(p)) => self.place(p, true, false),
                            Some(Kitty::Delete { id, placement }) => {
                                self.pictures.retain(|s| match (s.kitty, id) {
                                    (None, _) => true,
                                    (Some(_), None) => false,
                                    (Some((i, p)), Some(id)) => {
                                        i != id || (placement != 0 && p != placement)
                                    }
                                })
                            }
                            None => {}
                        }
                        if let Some(a) = answer {
                            self.parser.callbacks_mut().pending.extend(a);
                        }
                    }
                }
                Piece::Dcs(b) => {
                    if let Some(p) = super::pictures::sixel(&b) {
                        self.place(p, false, true);
                    }
                }
                Piece::Erase(mode) => self.erased(mode),
                Piece::Reset => {
                    self.marks.clear();
                    self.pictures.clear();
                    self.links.clear();
                    self.open_link = None;
                }
            }
        }
        self.tidy();
        #[cfg(not(target_arch = "wasm32"))]
        self.read_errors(READ_ROWS);
        std::mem::take(&mut self.parser.callbacks_mut().pending)
    }

    /// Forgets what is on rows that are gone, and pictures written over.
    fn tidy(&mut self) {
        let first = self.first();
        let alt = self.alt();
        self.pictures
            .retain(|p| p.alt && alt || !p.alt && p.row + p.rows as u64 > first);
        if !alt {
            self.marks.retain(|m| m.prompt >= first);
            self.links.retain(|l| l.start.0 >= first);
        }
        if self.marks.len() > MAX_MARKS {
            self.marks.drain(..self.marks.len() - MAX_MARKS);
        }
        if self.links.len() > MAX_LINKS {
            self.links.drain(..self.links.len() - MAX_LINKS);
        }
        let mut bytes: usize = self
            .pictures
            .iter()
            .map(|p| p.image.pixels().len() * 4)
            .sum();
        while self.pictures.len() > MAX_PICTURES || bytes > MAX_PICTURE_BYTES {
            bytes -= self.pictures.remove(0).image.pixels().len() * 4;
        }
        if self.pictures.iter().any(|p| p.kitty.is_none()) {
            let base = if alt { 0 } else { self.view_top() };
            let vt = self.parser.screen();
            let height = vt.size().0.get() as u64;
            self.pictures.retain(|p| {
                if p.kitty.is_some() {
                    return true;
                }
                let from = p.row.max(base);
                let to = (p.row + p.rows as u64).min(base + height);
                !(from..to).any(|r| {
                    (p.col..p.col + p.cols).any(|c| {
                        vt.cell((r - base) as u16, c)
                            .is_some_and(|cell| cell.has_contents())
                    })
                })
            });
        }
    }

    fn erased(&mut self, mode: u8) {
        let (row, col) = self.cursor();
        let from = match mode {
            0 if col == 0 => row,
            0 => row + 1,
            2 => self.top(),
            _ => return,
        };
        if self.alt() {
            let from = from - self.top();
            self.pictures.retain(|p| !p.alt || p.row < from);
            return;
        }
        self.pictures
            .retain(|p| p.alt || p.row + p.rows as u64 <= from);
        self.marks.retain(|m| m.prompt < from);
        self.links.retain(|l| l.end.0 < from);
        for m in &mut self.marks {
            if let Some(e) = &mut m.end {
                *e = (*e).min(from);
            }
        }
    }

    // ----- shell integration ----------------------------------------------

    fn osc(&mut self, b: &[u8]) {
        if let Some(body) = b.strip_prefix(b"1337;") {
            if let Some(p) = self.iterm.osc(body) {
                self.place(p, false, false);
            } else if let Some(d) = body.strip_prefix(b"CurrentDir=") {
                self.cwd = Some(String::from_utf8_lossy(d).into_owned());
            }
            return;
        }
        let text = String::from_utf8_lossy(b).into_owned();
        let (n, rest) = text.split_once(';').unwrap_or((&text, ""));
        match n {
            "7" => {
                if let Some(p) = file_url_path(rest) {
                    self.cwd = Some(p);
                }
            }
            "8" => self.link(rest),
            // ConEmu's, which Windows Terminal takes too
            "9" => {
                if let Some(p) = rest.strip_prefix("9;") {
                    self.cwd = Some(p.trim_matches('"').to_string());
                }
            }
            "133" | "633" if !self.alt() => self.mark(rest),
            _ => {}
        }
    }

    fn mark(&mut self, rest: &str) {
        let (what, args) = rest.split_once(';').unwrap_or((rest, ""));
        let here = self.cursor();
        match what {
            // the prompt; drawn again (a resize, Ctrl+L) it is the same one
            "A" => {
                if self.marks.last().is_some_and(Mark::pending) {
                    self.marks.pop();
                }
                // a command that never said it ended
                if let Some(m) = self.marks.last_mut() {
                    m.end.get_or_insert(here.0);
                }
                self.marks.push(Mark {
                    prompt: here.0,
                    input: None,
                    command: String::new(),
                    output: None,
                    end: None,
                    exit: None,
                    started: None,
                    took: None,
                    cwd: None,
                });
            }
            "B" => {
                if let Some(m) = self.marks.last_mut().filter(|m| m.pending()) {
                    m.input = Some(here);
                }
            }
            "E" => {
                let command = unescape_633(args.split(';').next().unwrap_or(""));
                if let Some(m) = self.marks.last_mut().filter(|m| m.pending()) {
                    m.command = command;
                }
            }
            "C" => {
                let given = args
                    .split(';')
                    .find_map(|a| a.strip_prefix("cmdline_url="))
                    .map(percent_decode);
                self.runs(given, here);
            }
            "D" => {
                let exit = args.split(';').next().and_then(|c| c.parse().ok());
                // a shell that does not say when a command starts (the
                // Command Prompt): there was one if something is typed
                if let Some(input) = self
                    .marks
                    .last()
                    .filter(|m| m.pending())
                    .and_then(|m| m.input)
                {
                    let typed = self.typed(input, (input.0, u16::MAX));
                    if typed.is_empty() || here.0 <= input.0 {
                        return;
                    }
                    self.runs(Some(typed), (input.0 + 1, 0));
                    if let Some(m) = self.marks.last_mut() {
                        m.started = None;
                    }
                }
                if let Some(m) = self
                    .marks
                    .last_mut()
                    .filter(|m| !m.pending() && m.end.is_none())
                {
                    m.end = Some(here.0 + u64::from(here.1 > 0));
                    m.exit = exit;
                    m.took = m.started.map(|s| s.elapsed());
                }
            }
            "P" => {
                if let Some(d) = args.strip_prefix("Cwd=") {
                    self.cwd = Some(unescape_633(d));
                }
            }
            _ => {}
        }
    }

    /// The command at the prompt runs now, its output from `here`.
    fn runs(&mut self, given: Option<String>, here: Pos) {
        let Some((input, known)) = self
            .marks
            .last()
            .filter(|m| m.pending())
            .map(|m| (m.input, !m.command.is_empty()))
        else {
            return;
        };
        let command = given.or_else(|| {
            (!known)
                .then_some(input)
                .flatten()
                .map(|i| self.typed(i, here))
        });
        let cwd = self.cwd.clone();
        if let Some(m) = self.marks.last_mut() {
            if let Some(c) = command {
                m.command = c;
            }
            m.output = Some(here.0 + u64::from(here.1 > 0));
            m.started = Some(Instant::now());
            m.cwd = cwd;
        }
    }

    /// The text from `a` up to `b`, as a command.
    fn typed(&mut self, a: Pos, b: Pos) -> String {
        self.text_between(a, b).trim().to_string()
    }

    fn link(&mut self, rest: &str) {
        let here = self.cursor();
        if self.alt() {
            self.open_link = None;
            return;
        }
        if let Some((url, start)) = self.open_link.take() {
            if here > start {
                let text = self.text_between(start, here);
                self.links.push(Link {
                    start,
                    end: here,
                    url,
                    text,
                });
            }
        }
        if let Some((_, url)) = rest.split_once(';') {
            if !url.is_empty() {
                self.open_link = Some((url.to_string(), here));
            }
        }
    }

    /// The `OSC 8` link at `pos`, if its text is still there.
    pub fn link_at(&mut self, pos: Pos) -> Option<Link> {
        let l = self
            .links
            .iter()
            .rev()
            .find(|l| l.start <= pos && pos < l.end)?
            .clone();
        (self.text_between(l.start, l.end) == l.text).then_some(l)
    }

    // ----- pictures --------------------------------------------------------

    /// Shows a picture at the cursor and moves the cursor past it: to its
    /// right on its last row, or under it.
    fn place(&mut self, p: Picture, kitty: bool, under: bool) {
        let (rows, cols) = self.vt().size();
        let (rows, cols) = (rows.get(), cols.get());
        let (_, col) = self.vt().cursor_position();
        let col = col.min(cols - 1);
        let cell = self.parser.callbacks().cell;
        let size = p.show.size(p.size.0, p.size.1, cell, cols - col, rows);
        let wide = ((size.0 / cell.0 - 0.01).ceil() as u16).clamp(1, cols - col);
        let high = ((size.1 / cell.1 - 0.01).ceil() as u16).max(1);
        let alt = self.alt();
        let row = if p.show.keep_cursor {
            self.cursor().0
        } else {
            // the rows it takes, emptied, scrolling as text would
            let mut room = Vec::new();
            for r in 0..high {
                if !kitty {
                    room.extend(format!("\x1b[{wide}X").into_bytes());
                }
                if r + 1 < high {
                    room.push(b'\n');
                }
            }
            self.parser.process(&room);
            (self.cursor().0 + 1).saturating_sub(high as u64)
        };
        let row = if alt {
            row.saturating_sub(self.top())
        } else {
            row
        };
        if !p.show.keep_cursor {
            if under {
                self.parser.process(b"\r\n");
            } else {
                self.parser.process(format!("\x1b[{wide}C").as_bytes());
            }
        }
        let ids = kitty.then_some((p.show.id, p.show.placement));
        // the same showing moves; another picture in the same place wins
        self.pictures.retain(|s| {
            let same = ids.is_some_and(|(i, n)| i != 0 && n != 0) && s.kitty == ids;
            !same && !(ids.is_none() && s.alt == alt && (s.row, s.col) == (row, col))
        });
        self.pictures.push(Shown {
            row,
            col,
            cols: wide,
            rows: high,
            size,
            alt,
            image: Arc::new(p.image),
            texture: None,
            kitty: ids,
        });
    }

    // ----- the errors of a task ------------------------------------------------

    #[cfg(not(target_arch = "wasm32"))]
    /// Has `reader` look for errors in all that is written.
    pub fn look_for_errors(&mut self, reader: Reader) {
        self.errors = Some((self.first(), reader));
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// Reads the rows that left the screen, once there are `rows` of them:
    /// what is on the screen can still change.
    fn read_errors(&mut self, rows: u64) {
        let top = self.top();
        let Some((next, mut reader)) = self.errors.take() else {
            return;
        };
        // a terminal that was reset starts again
        let mut next = next.min(top).max(self.first());
        if !self.alt() && top - next >= rows {
            // a line that goes on on the screen waits
            let goes_on = self.rows(top - 1, top).first().is_some_and(|r| r.1);
            let mut lines = self.lines(next, top);
            next = top;
            if goes_on {
                next = lines.pop().map_or(top, |l| l.row);
            }
            lines.iter().for_each(|l| reader.push(&l.text()));
        }
        self.errors = Some((next, reader));
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// The errors in all that is written so far; `None` while a
    /// full-screen program runs.
    pub fn errors(&mut self) -> Option<Reader> {
        if self.alt() {
            return None;
        }
        self.read_errors(1);
        let (next, reader) = self.errors.as_ref()?;
        let (next, mut reader) = (*next, reader.clone());
        let end = self.top() + self.vt().size().0.get() as u64;
        for l in self.lines(next, end) {
            reader.push(&l.text());
        }
        Some(reader)
    }

    // ----- text --------------------------------------------------------------

    /// The rows from `from` up to `to`: their text, and whether each goes
    /// on on the next one.
    pub fn rows(&mut self, from: u64, to: u64) -> Vec<(String, bool)> {
        let (height, width) = self.vt().size();
        let (height, width) = (height.get() as u64, width.get());
        let top = self.top();
        let from = from.max(self.first());
        let to = to.min(top + height);
        let vt = self.parser.screen_mut();
        let back = vt.scrollback();
        let mut out = Vec::new();
        let mut row = from;
        while row < to {
            // a page that starts at the row
            let offset = top.saturating_sub(row);
            vt.set_scrollback(offset as usize);
            let skip = row - (top - offset);
            let n = (height - skip).min(to - row);
            out.extend(
                vt.rows(0, width)
                    .enumerate()
                    .skip(skip as usize)
                    .take(n as usize)
                    .map(|(r, t)| (t, vt.row_wrapped(r as u16))),
            );
            row += n;
        }
        vt.set_scrollback(back);
        out
    }

    /// Those rows as lines, the wrapped ones put together.
    pub fn lines(&mut self, from: u64, to: u64) -> Vec<Line> {
        let from = from.max(self.first());
        let mut out = Vec::new();
        let mut line = Line::default();
        let mut on = false;
        for (i, (text, wrapped)) in self.rows(from, to).into_iter().enumerate() {
            let row = from + i as u64;
            if !on {
                line.row = row;
            }
            on = wrapped;
            let mut col = 0u16;
            for c in text.chars() {
                let w = c.width().unwrap_or(0) as u16;
                line.chars.push(c);
                line.at
                    .push((row, if w == 0 { col.saturating_sub(1) } else { col }));
                col += w;
            }
            if !wrapped {
                out.push(std::mem::take(&mut line));
            }
        }
        if !line.chars.is_empty() {
            out.push(line);
        }
        out
    }

    /// All the lines there are.
    pub fn all_lines(&mut self) -> Vec<Line> {
        let height = self.vt().size().0.get() as u64;
        self.lines(self.first(), self.top() + height)
    }

    /// The line `row` is a part of.
    pub fn line_at(&mut self, row: u64) -> Option<Line> {
        // as many wrapped rows as a long command line or link may have
        const REACH: u64 = 20;
        self.lines(row.saturating_sub(REACH), row + REACH)
            .into_iter()
            .find(|l| l.at.iter().any(|p| p.0 == row))
    }

    /// The text from `a` up to `b`, without the spaces at the ends of
    /// lines.
    pub fn text_between(&mut self, a: Pos, b: Pos) -> String {
        let lines = self.lines(a.0, b.0 + 1);
        let texts: Vec<String> = lines
            .iter()
            .map(|l| {
                let s: String = l
                    .chars
                    .iter()
                    .zip(&l.at)
                    .filter(|(_, p)| **p >= a && **p < b)
                    .map(|(c, _)| c)
                    .collect();
                s.trim_end().to_string()
            })
            .collect();
        texts.join("\n")
    }

    /// What command `i` wrote.
    pub fn output_of(&mut self, i: usize) -> Option<String> {
        let m = self.marks.get(i)?;
        let from = m.output?;
        let to = m.end.unwrap_or_else(|| self.cursor().0 + 1);
        if to <= from {
            return Some(String::new());
        }
        let text = self.text_between((from, 0), (to - 1, u16::MAX));
        Some(text.trim_end().to_string())
    }

    /// The last rows with their colours, to be written again into another
    /// terminal; none while a full-screen program runs.
    pub fn saved(&mut self, rows: usize) -> Option<String> {
        if self.alt() {
            return None;
        }
        let mut all = String::new();
        let mut state = vt100::capture::BasicFormattedCaptureState::new();
        self.vt()
            .write_contents_formatted_basic(
                &mut all,
                vt100::capture::BasicFormattedCaptureRange::Full(&mut state),
            )
            .ok()?;
        // the empty rows under the prompt
        let mut lines: Vec<&str> = all.split('\n').collect();
        // the prompt that waits is shown anew by the next shell
        if let Some(m) = self.marks.last().filter(|m| m.pending()) {
            let to = m.prompt;
            let first = self.first();
            let keep = self.rows(first, to).iter().filter(|r| !r.1).count();
            lines.truncate(keep);
        }
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        let from = lines.len().saturating_sub(rows);
        Some(lines[from..].join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(text: &str) -> Screen {
        let mut s = Screen::new(5, 20);
        s.feed(text.as_bytes());
        s
    }

    const PROMPT: &str = "\x1b]633;P;Cwd=/tmp\x07\x1b]133;A\x07$ \x1b]133;B\x07";

    #[test]
    fn marks_each_command_with_its_result() {
        let mut s = screen(PROMPT);
        s.feed(b"ls\r\n\x1b]133;C\x07a.txt\r\nb.txt\r\n\x1b]133;D;0\x07");
        s.feed(PROMPT.as_bytes());
        s.feed(b"false\r\n\x1b]133;C\x07\x1b]133;D;1\x07");
        s.feed(PROMPT.as_bytes());
        assert_eq!(s.marks.len(), 3);
        assert_eq!(s.marks[0].command, "ls");
        assert_eq!(s.marks[0].exit, Some(0));
        assert_eq!(s.marks[0].cwd.as_deref(), Some("/tmp"));
        assert_eq!(s.output_of(0).as_deref(), Some("a.txt\nb.txt"));
        assert_eq!(s.marks[1].command, "false");
        assert!(s.marks[1].failed());
        assert_eq!(s.output_of(1).as_deref(), Some(""));
        assert!(s.marks[2].pending());
        // Enter alone, and the prompt drawn again: no command
        s.feed(b"\r\n");
        s.feed(PROMPT.as_bytes());
        s.feed(PROMPT.as_bytes());
        assert_eq!(s.marks.len(), 3);
        // the rows it is on, though all of it has scrolled away
        for _ in 0..30 {
            s.feed(b"\r\nmore");
        }
        assert_eq!(s.output_of(0).as_deref(), Some("a.txt\nb.txt"));
        s.feed(b"\x1b[H\x1b[2J\x1b[3J");
        assert!(s.marks.is_empty(), "{:?}", s.marks);
    }

    #[test]
    fn a_shell_that_only_marks_its_prompt() {
        let prompt = "\x1b]133;D\x1b\\\x1b]133;A\x1b\\C:\\>\x1b]133;B\x1b\\";
        let mut s = screen(prompt);
        s.feed(b"dir\r\nfiles\r\n");
        s.feed(prompt.as_bytes());
        s.feed(b"\r\n");
        s.feed(prompt.as_bytes());
        assert_eq!(s.marks.len(), 2);
        assert_eq!(s.marks[0].command, "dir");
        assert_eq!(s.marks[0].exit, None);
        assert_eq!(s.output_of(0).as_deref(), Some("files"));
    }

    #[test]
    fn rows_keep_their_number_when_the_history_is_full() {
        let mut s = screen(PROMPT);
        for i in 0..HISTORY + 50 {
            s.feed(format!("{i}\r\n").as_bytes());
        }
        assert!(s.marks.is_empty());
        assert!(s.first() > 0);
        let row = s.first() + 7;
        let text = s.rows(row, row + 1)[0].0.clone();
        s.feed(b"x\r\ny\r\n");
        assert_eq!(s.rows(row, row + 1)[0].0, text);
        s.show_row(row, 0);
        assert_eq!(s.view_top(), row);
        // it stays there while more is written, and when resized
        s.feed(b"z\r\n");
        assert_eq!(s.view_top(), row);
    }

    #[test]
    fn wrapped_rows_are_one_line() {
        let mut s = screen("0123456789012345678901234\r\n漢字x");
        let l = s.line_at(1).unwrap();
        assert_eq!(l.text(), "0123456789012345678901234");
        assert_eq!(l.at[22], (1, 2));
        assert_eq!(l.index_at((1, 2)), Some(22));
        assert_eq!(l.index_at((1, 9)), None);
        let l = s.line_at(2).unwrap();
        assert_eq!(l.index_at((2, 3)), Some(1));
        assert_eq!(l.end_of(2), (2, 4));
        assert_eq!(s.text_between((0, 18), (2, 2)), "8901234\n漢");
    }

    #[test]
    fn another_width_wraps_anew() {
        let mut s = screen(PROMPT);
        s.feed(b"x\r\n\x1b]133;C\x07\x1b[31m0123456789abcdefg\x1b[m\r\n\r\nend\r\n");
        s.feed(b"\x1b]133;D;0\x07");
        s.feed(PROMPT.as_bytes());
        s.feed(b"typed\x1b[2D");
        let before = s.vt().contents();
        assert_eq!(s.cursor(), (4, 5));
        s.resize(5, 8);
        assert_eq!(s.marks[0].output, Some(1));
        assert_eq!(s.marks[0].end, Some(6));
        assert_eq!(s.marks[1].prompt, 6);
        assert_eq!(s.output_of(0).as_deref(), Some("0123456789abcdefg\n\nend"));
        assert_eq!(s.cursor(), (6, 5));
        assert_eq!(s.rows(2, 3)[0].0, "89abcdef");
        s.show_row(1, 0);
        // and back, all of it there
        s.resize(5, 20);
        assert_eq!(s.view_top(), 0);
        s.vt_mut().set_scrollback(0);
        assert_eq!(s.vt().contents(), before);
        assert_eq!(s.cursor(), (4, 5));
        assert_eq!(s.vt().cell(1, 0).unwrap().fgcolor(), vt100::Color::Idx(1));
        s.feed(b"!");
        assert_eq!(s.rows(4, 5)[0].0, "$ typ!d");
    }

    #[test]
    fn another_width_with_a_full_history() {
        let mut s = Screen::new(5, 20);
        for i in 0..HISTORY + 20 {
            if i == HISTORY + 10 {
                s.feed(PROMPT.as_bytes());
                s.feed(b"\x1b]133;C\x07");
            }
            s.feed(format!("line {i}\r\n").as_bytes());
        }
        let want = format!("$ line {}", HISTORY + 10);
        assert_eq!(s.rows(s.marks[0].prompt, s.marks[0].prompt + 1)[0].0, want);
        s.resize(5, 7);
        let row = s.marks[0].prompt;
        assert_eq!(s.line_at(row).unwrap().text(), want);
        assert_eq!(s.cursor().1, 0);
    }

    #[test]
    fn links() {
        let mut s = screen("see \x1b]8;id=1;https://x.y/z\x1b\\this\x1b]8;;\x1b\\ now");
        assert_eq!(s.link_at((0, 5)).unwrap().url, "https://x.y/z");
        assert!(s.link_at((0, 9)).is_none());
        s.feed(b"\rsee what");
        assert!(s.link_at((0, 5)).is_none());
    }

    #[test]
    fn pictures_take_rows() {
        let mut s = Screen::new(5, 20);
        s.set_cell(10.0, 20.0);
        s.feed(b"\r\n\r\n");
        // 30 by 78 pixels: 3 columns, 4 rows
        let sixel = "\x1bP0;1q\"1;1;30;78#1;2;100;0;0!30~\x1b\\";
        s.feed(sixel.as_bytes());
        let p = &s.pictures[0];
        assert_eq!((p.row, p.col, p.rows, p.cols), (2, 0, 4, 3));
        assert_eq!(s.cursor(), (6, 0));
        // text beside it leaves it, text on it takes it away
        s.feed(b"\x1b[2;8Hhello");
        assert_eq!(s.pictures.len(), 1);
        s.feed(b"\x1b[2;2Hhello");
        assert!(s.pictures.is_empty());
        // kitty's stay under the text, until deleted
        s.feed(b"\x1b_Ga=T,f=24,s=1,v=1,i=3,c=2,r=1,C=1;AAAA\x1b\\xx");
        assert_eq!(s.pictures.len(), 1);
        s.feed(b"\x1b_Ga=d\x1b\\");
        assert!(s.pictures.is_empty());
    }

    #[test]
    fn answers_programs() {
        let mut s = Screen::new(5, 20);
        s.set_cell(10.0, 20.0);
        assert_eq!(s.feed(b"\x1b[16t"), b"\x1b[6;20;10t");
        assert_eq!(s.feed(b"\x1b[14t"), b"\x1b[4;100;200t");
        assert_eq!(s.feed(b"ab\x1b[6n"), b"\x1b[1;3R");
        assert_eq!(s.feed(b"\x1b[c"), b"\x1b[?62;4;22c");
    }

    #[test]
    fn saves_what_was_on_screen() {
        let mut s = screen(PROMPT);
        s.feed(b"ls\r\n\x1b]133;C\x07\x1b[31mred\x1b[m\r\n\x1b]133;D;0\x07");
        s.feed(PROMPT.as_bytes());
        let saved = s.saved(100).unwrap();
        let mut again = Screen::new(5, 20);
        again.feed(saved.replace('\n', "\r\n").as_bytes());
        assert_eq!(again.vt().contents(), "$ ls\nred");
        assert_eq!(
            again.vt().cell(1, 0).unwrap().fgcolor(),
            vt100::Color::Idx(1)
        );
        s.feed(b"\x1b[?1049h");
        assert!(s.saved(100).is_none());
    }
}
