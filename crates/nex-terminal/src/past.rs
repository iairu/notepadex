//! What a program wrote so far, for a NotepadEX that comes later: it draws
//! all of it again, with the marks of the shell, links and pictures in it.
//!
//! That would grow without end. When it is too long, the older half is drawn
//! here, and what draws the result (text and colours) takes its place.

use crate::Size;
use std::collections::VecDeque;
use std::num::NonZeroU16;

/// How long it may get.
const FULL: usize = 8 << 20;
/// The rows above the screen that are kept, as in NotepadEX's terminal.
const ROWS: usize = 5000;
/// Writes shorter than this are put together.
const PIECE: usize = 16 << 10;
/// Full-screen programs begin with one of these.
const SCREENS: [&[u8]; 3] = [b"\x1b[?1049h", b"\x1b[?1047h", b"\x1b[?47h"];

#[derive(Debug, PartialEq)]
pub enum Piece {
    /// `whole`: it does not end inside of a sequence or a letter.
    Bytes {
        bytes: Vec<u8>,
        whole: bool,
    },
    Size(Size),
}

/// Whether the output is inside of a sequence.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum At {
    #[default]
    Text,
    /// This many bytes of a letter are to come.
    Letter(u8),
    Escape,
    /// After `ESC (` and the like: one more.
    Charset,
    Csi,
    /// A string, a picture for one, up to `ESC \` or a bell.
    String,
    StringEscape,
}

impl At {
    fn after(self, b: u8) -> At {
        match (self, b) {
            (At::String, 0x1b) => At::StringEscape,
            (At::String, 0x07 | 0x18 | 0x1a) => At::Text,
            (At::String, _) => At::String,
            (At::StringEscape, b'\\') => At::Text,
            (_, 0x1b) => At::Escape,
            (At::Escape | At::StringEscape, b'[') => At::Csi,
            (At::Escape | At::StringEscape, b']' | b'P' | b'_' | b'^' | b'X') => At::String,
            (At::Escape, 0x20..=0x2f) => At::Charset,
            (At::Csi, 0x20..=0x3f) => At::Csi,
            (At::Letter(n), 0x80..=0xbf) if n > 1 => At::Letter(n - 1),
            (At::Text | At::Letter(_), 0xc2..=0xdf) => At::Letter(1),
            (At::Text | At::Letter(_), 0xe0..=0xef) => At::Letter(2),
            (At::Text | At::Letter(_), 0xf0..=0xf4) => At::Letter(3),
            _ => At::Text,
        }
    }
}

pub struct Past {
    /// The size it begins with.
    size: Size,
    /// Draws what is older than the pieces.
    older: Vec<u8>,
    pieces: VecDeque<Piece>,
    /// Of the pieces.
    bytes: usize,
    at: At,
    full: usize,
}

impl Past {
    pub fn new(size: Size) -> Past {
        Past {
            size,
            older: Vec::new(),
            pieces: VecDeque::new(),
            bytes: 0,
            at: At::Text,
            full: FULL,
        }
    }

    pub fn wrote(&mut self, new: &[u8]) {
        self.at = new.iter().fold(self.at, |at, b| at.after(*b));
        let now = self.at == At::Text;
        self.bytes += new.len();
        match self.pieces.back_mut() {
            Some(Piece::Bytes { bytes, whole }) if bytes.len() < PIECE => {
                bytes.extend(new);
                *whole = now;
            }
            _ => self.pieces.push_back(Piece::Bytes {
                bytes: new.to_vec(),
                whole: now,
            }),
        }
        if self.bytes > self.full {
            self.shorten();
        }
    }

    pub fn resized(&mut self, size: Size) {
        // dragging an edge of the window makes many
        if let Some(Piece::Size(s)) = self.pieces.back_mut() {
            *s = size;
        } else {
            self.pieces.push_back(Piece::Size(size));
        }
    }

    /// The size it begins with, what draws the oldest part, and everything
    /// since.
    pub fn all(&self) -> (Size, &[u8], impl Iterator<Item = &Piece>) {
        (self.size, &self.older, self.pieces.iter())
    }

    fn shorten(&mut self) {
        // up to the last place at which the output can be cut in the older
        // half; inside of a large picture there is none
        let (mut sum, mut upto) = (0, 0);
        for (i, p) in self.pieces.iter().enumerate() {
            if let Piece::Bytes { bytes, whole } = p {
                sum += bytes.len();
                if *whole && (sum <= self.full / 2 || upto == 0) {
                    upto = i + 1;
                }
            }
        }
        if upto == 0 {
            // (nothing is endless: such a picture is given up)
            if self.bytes > self.full * 8 {
                self.pieces.clear();
                self.bytes = 0;
            }
            return;
        }
        let mut drawing = Drawing::new(self.size);
        drawing.wrote(&self.older);
        for p in self.pieces.drain(..upto) {
            match p {
                Piece::Bytes { bytes, .. } => {
                    self.bytes -= bytes.len();
                    drawing.wrote(&bytes);
                }
                Piece::Size(s) => drawing.resized(s),
            }
        }
        self.size = drawing.size;
        self.older = drawing.redraw();
    }
}

/// The title is all that is not on the screen.
#[derive(Default)]
struct Title(String);

impl vt100::Callbacks for Title {
    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        self.0 = String::from_utf8_lossy(title).into_owned();
    }
}

struct Drawing {
    size: Size,
    vt: vt100::Parser<Title>,
    /// What draws the text under a full-screen program.
    under: Option<Vec<u8>>,
}

fn parser(size: Size, title: Title) -> vt100::Parser<Title> {
    let n = |n: u16| NonZeroU16::new(n.max(1)).expect("not zero");
    vt100::Parser::new_with_callbacks(n(size.rows), n(size.cols), ROWS, title)
}

impl Drawing {
    fn new(size: Size) -> Drawing {
        Drawing {
            size,
            vt: parser(size, Title::default()),
            under: None,
        }
    }

    fn wrote(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            // the text as it is when a full-screen program begins
            let next = (0..bytes.len())
                .filter(|i| bytes[*i] == 0x1b)
                .find(|i| SCREENS.iter().any(|s| bytes[*i..].starts_with(s)));
            let (before, rest) = match next {
                Some(0) => {
                    if !self.vt.screen().alternate_screen() {
                        self.under = Some(self.text(true));
                    }
                    bytes.split_at(bytes.iter().position(|b| *b == b'h').map_or(1, |i| i + 1))
                }
                Some(i) => bytes.split_at(i),
                None => (bytes, &[][..]),
            };
            self.vt.process(before);
            bytes = rest;
        }
    }

    fn resized(&mut self, size: Size) {
        if self.vt.screen().alternate_screen() || size.cols == self.size.cols {
            let n = |n: u16| NonZeroU16::new(n.max(1)).expect("not zero");
            self.vt.set_size(n(size.rows), n(size.cols));
        } else {
            // the lines wrap anew
            let text = self.text(false);
            let title = std::mem::take(self.vt.callbacks_mut());
            self.vt = parser(size, title);
            self.vt.process(&text);
        }
        self.size = size;
    }

    /// What draws the text, the rows above the screen too. In the same
    /// size it is what it was; in another the lines wrap anew, and the
    /// cursor is where the text ends.
    fn text(&self, same_size: bool) -> Vec<u8> {
        let s = self.vt.screen();
        let mut all = String::new();
        let mut state = vt100::capture::BasicFormattedCaptureState::new();
        let range = vt100::capture::BasicFormattedCaptureRange::Full(&mut state);
        let _ = s.write_contents_formatted_basic(&mut all, range);
        let used = match same_size {
            true => &all[..],
            false => all.trim_end_matches('\n'),
        };
        let mut out = String::from("\x1bc");
        out.push_str(&used.replace('\n', "\r\n"));
        out.push_str("\x1b[m");
        if same_size {
            out.push_str(&s.cursor_state_formatted());
        }
        out.push_str(&s.attributes_formatted());
        out.push_str(&s.input_mode_formatted());
        out.into_bytes()
    }

    fn redraw(self) -> Vec<u8> {
        let s = self.vt.screen();
        let mut out = match self.under.as_ref().filter(|_| s.alternate_screen()) {
            Some(under) => {
                let mut out = under.clone();
                out.extend(b"\x1b[?1049h");
                out.extend(s.state_formatted().into_bytes());
                out
            }
            None => self.text(true),
        };
        let title = &self.vt.callbacks().0;
        let title: String = title.chars().filter(|c| !c.is_control()).collect();
        out.extend(format!("\x1b]2;{title}\x07").into_bytes());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size {
        rows: 6,
        cols: 20,
        width: 160,
        height: 96,
    };

    fn drawn(p: &Past) -> vt100::Parser<Title> {
        let (size, older, all) = p.all();
        let mut d = Drawing::new(size);
        d.vt.process(older);
        for p in all {
            match p {
                Piece::Bytes { bytes, .. } => d.vt.process(bytes),
                Piece::Size(s) => d.resized(*s),
            }
        }
        d.vt
    }

    fn whole(full: usize) -> Past {
        let mut p = Past::new(SIZE);
        p.full = full;
        p
    }

    /// Both show the same after `writes`, whether it was shortened or not.
    fn same(writes: &[&[u8]]) {
        let (mut long, mut short) = (whole(usize::MAX), whole(40_000));
        for w in writes {
            long.wrote(w);
            short.wrote(w);
        }
        assert!(short.bytes <= 40_000 && !short.older.is_empty());
        assert!(long.older.is_empty());
        let (a, b) = (drawn(&long), drawn(&short));
        let (x, y) = (a.screen(), b.screen());
        assert_eq!(x.contents(), y.contents());
        assert_eq!(x.state_formatted(), y.state_formatted());
        assert_eq!(x.cursor_position(), y.cursor_position());
        assert_eq!(x.alternate_screen(), y.alternate_screen());
        assert_eq!(a.callbacks().0, b.callbacks().0);
    }

    #[test]
    fn shorter_and_the_same() {
        let lines: Vec<Vec<u8>> = (0..6000)
            .map(|i| format!("\x1b[3{}mline {i} ž\x1b[m\r\n", i % 8).into_bytes())
            .collect();
        let mut all: Vec<&[u8]> = vec![b"\x1b]2;a title\x07"];
        all.extend(lines.iter().map(|l| &l[..]));
        all.push(b"$ typed");
        same(&all);
        // a cursor that is not at the end, and modes
        all.push(b"\x1b[3;4H\x1b[?2004h\x1b[31m");
        same(&all);
    }

    #[test]
    fn a_full_screen_program_and_the_text_under_it() {
        let frames: Vec<Vec<u8>> = (0..6000)
            .map(|i| format!("\x1b[2;3Hframe {i}\x1b[?25l").into_bytes())
            .collect();
        let mut all: Vec<&[u8]> = vec![b"before\r\n$ htop\r\n\x1b[?1049h\x1b[H\x1b[2J"];
        all.extend(frames.iter().map(|f| &f[..]));
        same(&all);
        all.push(b"\x1b[?1049l\x1b[?25h$ ");
        same(&all);
    }

    #[test]
    fn never_cut_inside_of_something() {
        let mut p = whole(100_000);
        // a picture that is longer than all that is kept
        p.wrote(b"text\r\n");
        p.wrote(b"\x1bPq");
        for _ in 0..30 {
            p.wrote(&[b'#'; 10_000]);
        }
        p.wrote(b"\x1b\\after");
        assert!(!drawn(&p).screen().contents().contains('#'));
        assert!(drawn(&p).screen().contents().contains("after"));
        let ends = |s: &str| s.bytes().fold(At::Text, At::after) == At::Text;
        for whole in [
            "a",
            "ž",
            "\x1b[1m",
            "\x1b]2;x\x07",
            "\x1b(B",
            "\x1b_G\x1b\\",
        ] {
            assert!(ends(whole), "{whole:?}");
        }
        for cut in ["\x1b", "\x1b[1", "\x1b]2;x", "\x1b(", "\x1b_Gab\x1b"] {
            assert!(!ends(cut), "{cut:?}");
        }
    }

    #[test]
    fn sizes_are_kept() {
        let mut p = whole(40_000);
        for i in 0..5000 {
            p.wrote(format!("line {i}\r\n").as_bytes());
            if i == 100 {
                p.resized(Size { cols: 30, ..SIZE });
                p.resized(Size { cols: 40, ..SIZE });
            }
        }
        assert_eq!(p.all().0.cols, 40);
        assert_eq!(drawn(&p).screen().size().1.get(), 40);
    }
}
