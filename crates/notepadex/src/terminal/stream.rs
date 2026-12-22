//! What a program writes, split into the text and controls the screen
//! (vt100) draws and the sequences it does not know: shell integration
//! marks, links, folders and pictures. Those arrive in order with the
//! text around them, so each can be put at the cursor.

/// A piece of a program's output.
#[derive(Debug, PartialEq, Eq)]
pub enum Piece {
    /// For the screen, as it came.
    Text(Vec<u8>),
    /// An operating system command (`ESC ]`) for the terminal: 7, 8, 9,
    /// 133, 633 or 1337. The others are in the text.
    Osc(Vec<u8>),
    /// An application program command (`ESC _`): kitty's pictures.
    Apc(Vec<u8>),
    /// A device control string (`ESC P`): a Sixel picture.
    Dcs(Vec<u8>),
    /// The screen is erased (the sequence itself is in the text): `ESC [ J`
    /// with this parameter.
    Erase(u8),
    /// `ESC c`: everything starts over.
    Reset,
}

/// The longest string kept: a large picture in base64.
const MAX: usize = 48 << 20;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    Escape,
    Csi,
    /// In a string: `]`, `_` or `P`.
    String(u8),
    /// An escape inside a string: `\` ends it.
    StringEscape(u8),
}

/// Splits the output; a sequence cut between two reads is kept until the
/// rest of it comes.
#[derive(Default)]
pub struct Splitter {
    state: State,
    held: Vec<u8>,
    /// The string held is too long: read on, but not kept.
    overflow: bool,
}

/// The commands [`Piece::Osc`] is made of.
fn ours(osc: &[u8]) -> bool {
    let n = osc.split(|&b| b == b';').next().unwrap_or(osc);
    matches!(n, b"7" | b"8" | b"9" | b"133" | b"633" | b"1337")
}

impl Splitter {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Piece> {
        let mut out: Vec<Piece> = Vec::new();
        let mut text: Vec<u8> = Vec::new();
        fn flush(out: &mut Vec<Piece>, text: &mut Vec<u8>) {
            if !text.is_empty() {
                out.push(Piece::Text(std::mem::take(text)));
            }
        }
        for &b in bytes {
            match self.state {
                State::Ground => {
                    if b == 0x1b {
                        self.state = State::Escape;
                    } else {
                        text.push(b);
                    }
                }
                State::Escape => match b {
                    b']' | b'_' | b'P' => {
                        self.held.clear();
                        self.overflow = false;
                        self.state = State::String(b);
                    }
                    b'[' => {
                        self.held.clear();
                        self.state = State::Csi;
                    }
                    0x1b => text.push(0x1b),
                    _ => {
                        text.extend([0x1b, b]);
                        self.state = State::Ground;
                        if b == b'c' {
                            flush(&mut out, &mut text);
                            out.push(Piece::Reset);
                        }
                    }
                },
                State::Csi => match b {
                    0x20..=0x3f if self.held.len() < 256 => self.held.push(b),
                    0x1b => {
                        // cut short: what came is the screen's to judge
                        text.extend(b"\x1b[");
                        text.append(&mut self.held);
                        self.state = State::Escape;
                    }
                    _ => {
                        text.extend(b"\x1b[");
                        text.extend(&self.held);
                        text.push(b);
                        self.state = State::Ground;
                        if b == b'J' {
                            let mode = match self.held.as_slice() {
                                b"" | b"0" => Some(0),
                                b"1" => Some(1),
                                b"2" => Some(2),
                                b"3" => Some(3),
                                _ => None,
                            };
                            if let Some(mode) = mode {
                                flush(&mut out, &mut text);
                                out.push(Piece::Erase(mode));
                            }
                        }
                        self.held.clear();
                    }
                },
                State::String(kind) => match b {
                    0x07 if kind == b']' => {
                        self.state = State::Ground;
                        self.end(kind, b"\x07", &mut out, &mut text);
                    }
                    0x1b => self.state = State::StringEscape(kind),
                    // cancelled
                    0x18 | 0x1a => {
                        self.state = State::Ground;
                        self.held = Vec::new();
                    }
                    _ if self.held.len() >= MAX => self.overflow = true,
                    _ => self.held.push(b),
                },
                State::StringEscape(kind) => {
                    if b == b'\\' {
                        self.state = State::Ground;
                        self.end(kind, b"\x1b\\", &mut out, &mut text);
                    } else {
                        // the string is given up for a new sequence
                        self.held.clear();
                        match b {
                            b']' | b'_' | b'P' => {
                                self.overflow = false;
                                self.state = State::String(b);
                            }
                            b'[' => self.state = State::Csi,
                            0x1b => self.state = State::Escape,
                            _ => {
                                text.extend([0x1b, b]);
                                self.state = State::Ground;
                            }
                        }
                    }
                }
            }
        }
        flush(&mut out, &mut text);
        out
    }

    fn end(&mut self, kind: u8, terminator: &[u8], out: &mut Vec<Piece>, text: &mut Vec<u8>) {
        let held = std::mem::take(&mut self.held);
        if self.overflow {
            return;
        }
        if kind == b']' && !ours(&held) {
            text.extend(b"\x1b]");
            text.extend(held);
            text.extend(terminator);
            return;
        }
        if !text.is_empty() {
            out.push(Piece::Text(std::mem::take(text)));
        }
        out.push(match kind {
            b']' => Piece::Osc(held),
            b'_' => Piece::Apc(held),
            _ => Piece::Dcs(held),
        });
    }
}

/// `%20` and so on, decoded.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .filter(|h| h.bytes().all(|c| c.is_ascii_hexdigit()))
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The path of a `file://host/path` link, with a Windows drive's leading
/// slash taken off.
pub fn file_url_path(url: &str) -> Option<String> {
    let rest = url.strip_prefix("file://")?;
    let path = percent_decode(&rest[rest.find('/')?..]);
    let b = path.as_bytes();
    if b.len() >= 3 && b[1].is_ascii_alphabetic() && b[2] == b':' {
        return Some(path[1..].to_string());
    }
    Some(path)
}

/// VS Code's escapes in `OSC 633` values: `\\` and `\xAB`.
pub fn unescape_633(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' {
            if b.get(i + 1) == Some(&b'\\') {
                out.push(b'\\');
                i += 2;
                continue;
            }
            if b.get(i + 1) == Some(&b'x') {
                let hex = b
                    .get(i + 2..i + 4)
                    .and_then(|h| std::str::from_utf8(h).ok())
                    .and_then(|h| u8::from_str_radix(h, 16).ok());
                if let Some(v) = hex {
                    out.push(v);
                    i += 4;
                    continue;
                }
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(chunks: &[&[u8]]) -> Vec<Piece> {
        let mut s = Splitter::default();
        let mut out: Vec<Piece> = Vec::new();
        for c in chunks {
            for p in s.feed(c) {
                match (out.last_mut(), p) {
                    (Some(Piece::Text(a)), Piece::Text(b)) => a.extend(b),
                    (_, p) => out.push(p),
                }
            }
        }
        out
    }

    #[test]
    fn splits_what_the_screen_does_not_know() {
        let bytes =
            b"a\x1b]133;D;1\x07b\x1b[31mc\x1b]2;title\x07\x1b_Gi=1;AA\x1b\\\x1bPq#0\x1b\\d\x1b[2Je";
        let want = vec![
            Piece::Text(b"a".to_vec()),
            Piece::Osc(b"133;D;1".to_vec()),
            Piece::Text(b"b\x1b[31mc\x1b]2;title\x07".to_vec()),
            Piece::Apc(b"Gi=1;AA".to_vec()),
            Piece::Dcs(b"q#0".to_vec()),
            Piece::Text(b"d\x1b[2J".to_vec()),
            Piece::Erase(2),
            Piece::Text(b"e".to_vec()),
        ];
        assert_eq!(all(&[bytes]), want);
        // the same, however the reads cut it
        let single: Vec<&[u8]> = bytes.chunks(1).collect();
        assert_eq!(all(&single), want);
        let threes: Vec<&[u8]> = bytes.chunks(3).collect();
        assert_eq!(all(&threes), want);
    }

    #[test]
    fn a_broken_string_does_not_swallow_the_rest() {
        assert_eq!(
            all(&[b"\x1b]8;;http\x1b[1mx"]),
            vec![Piece::Text(b"\x1b[1mx".to_vec())]
        );
    }

    #[test]
    fn decodes_paths() {
        assert_eq!(
            file_url_path("file://host/home/a%20b").as_deref(),
            Some("/home/a b")
        );
        assert_eq!(file_url_path("file:///C:/x").as_deref(), Some("C:/x"));
        assert_eq!(percent_decode("50%"), "50%");
        assert_eq!(percent_decode("%é1"), "%é1");
        assert_eq!(unescape_633(r"a\x3bb\\c"), r"a;b\c");
    }
}
