//! Large files, without a second copy of their text in memory: read and
//! written a piece at a time.

use super::*;
use std::io::{Read, Write};
use std::ops::Range;

/// Files from this size on are read in pieces, of this size.
const PIECE: usize = 4 * 1024 * 1024;

/// A rope of the texts that `next` gives until there are none, `len` bytes
/// together or about that. A large one takes little more memory than its text.
pub(crate) fn rope_of<S: AsRef<str>>(len: usize, next: impl Iterator<Item = S>) -> Rope {
    let mut rope = Rope::new();
    for text in next {
        if len >= PIECE {
            rope.push_blocks(text.as_ref());
        } else {
            rope.push(text.as_ref());
        }
    }
    rope
}

/// The document of the UTF-8 file `path`. None when it is short or has to be
/// looked at as a whole: it is in another encoding, encrypted, or of a classic
/// Mac.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn load(path: &Path) -> io::Result<Option<Document>> {
    let file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    if len < PIECE as u64 {
        return Ok(None);
    }
    read(file, len as usize, PIECE)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn load(_: &Path) -> io::Result<Option<Document>> {
    Ok(None)
}

/// What [`load`] does, with pieces of `piece` bytes.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn read(mut file: impl Read, len: usize, piece: usize) -> io::Result<Option<Document>> {
    let mut rope = Rope::new();
    let mut encoding = Encoding::Utf8;
    let mut eol = None;
    let (mut crs, mut lfs) = (false, false);
    let mut bytes: Vec<u8> = Vec::with_capacity(piece.min(len) + 8);
    let mut first = true;
    loop {
        let before = bytes.len();
        let got = (&mut file).take(piece as u64).read_to_end(&mut bytes)?;
        let last = got == 0;
        if first {
            if crate::age::looks_encrypted(&bytes) || crate::encoding::is_utf16(&bytes) {
                return Ok(None);
            }
            if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
                encoding = Encoding::Utf8Bom;
                bytes.drain(..3);
            }
            first = false;
        }
        let mut end = match std::str::from_utf8(&bytes) {
            Ok(_) => bytes.len(),
            // a character that goes on in the next piece
            Err(e) if e.error_len().is_none() && !last => e.valid_up_to(),
            Err(_) => return Ok(None),
        };
        // the line feed of this one may be in the next piece
        if !last && bytes[..end].ends_with(b"\r") {
            end -= 1;
        }
        let text = std::str::from_utf8(&bytes[..end]).expect("just checked");
        eol = eol.or_else(|| crate::detect_eol(text));
        crs = crs || memchr::memchr(b'\r', text.as_bytes()).is_some();
        lfs = lfs || memchr::memchr(b'\n', text.as_bytes()).is_some();
        rope.push_blocks(text);
        if last {
            break;
        }
        debug_assert!(before < 8);
        bytes.drain(..end);
    }
    if crs && !lfs {
        return Ok(None);
    }
    let mut doc = Document::with_rope(rope, false);
    doc.eol = eol.unwrap_or_else(Eol::platform_default);
    doc.encoding = encoding;
    Ok(Some(doc))
}

/// A text as the bytes of a UTF-8 file, which are written as they come.
struct Utf8 {
    rope: Rope,
    cr_breaks: bool,
    bom: &'static [u8],
}

impl crate::safe_write::Content for Utf8 {
    fn len(&self) -> usize {
        self.bom.len() + self.rope.len()
    }

    fn write(&self, range: Range<usize>, to: &mut dyn Write) -> io::Result<()> {
        let bom = self.bom.len();
        to.write_all(&self.bom[range.start.min(bom)..range.end.min(bom)])?;
        let range = range.start.saturating_sub(bom)..range.end.saturating_sub(bom);
        // (many short chunks, when much of the text was typed)
        let mut to = io::BufWriter::with_capacity(256 * 1024, to);
        for chunk in self.rope.bytes_in_range(range) {
            if self.cr_breaks {
                let chunk: Vec<u8> = chunk
                    .iter()
                    .map(|&b| if b == b'\n' { b'\r' } else { b })
                    .collect();
                to.write_all(&chunk)?;
            } else {
                to.write_all(chunk)?;
            }
        }
        to.flush()
    }
}

impl FileContent {
    /// Writes the file `path`, which is never half written
    /// ([`crate::safe_write`]): what [`FileContent::to_bytes`] gives, which
    /// for most files need not be in memory for it.
    pub fn write_to(&self, path: &Path) -> io::Result<()> {
        let bom: &[u8] = match self.encoding {
            Encoding::Utf8 => &[],
            Encoding::Utf8Bom => &[0xEF, 0xBB, 0xBF],
            _ => return crate::safe_write::write(path, self.to_bytes()?),
        };
        match &self.text {
            Content::Text(text) if self.encryption.is_none() => {
                let (rope, cr_breaks) = (text.rope(), text.cr_breaks);
                let content = Utf8 {
                    rope,
                    cr_breaks,
                    bom,
                };
                crate::safe_write::write_content(path, &content)
            }
            _ => crate::safe_write::write(path, self.to_bytes()?),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is read in pieces is what is read as a whole, wherever the
    /// pieces end.
    #[test]
    fn pieces_are_the_whole() {
        let texts: [&[u8]; 12] = [
            b"",
            b"one line",
            b"unix\nlines\n",
            b"windows\r\nlines\r\n\r\n",
            b"mixed\rlines\nand\r\n",
            b"\r\n",
            b"ends with\n\r",
            "Příliš žluťoučký 日本語 😀😀 kůň\r\n".as_bytes(),
            b"\xEF\xBB\xBFwith a mark\n",
            b"\xEF\xBB\xBF",
            b"a NUL\0in it\n",
            "a mark later \u{FEFF}\n".as_bytes(),
        ];
        for bytes in texts {
            let whole = Document::from_bytes(bytes);
            for piece in 5..40 {
                let doc = read(bytes, bytes.len(), piece).unwrap();
                let doc = doc.unwrap_or_else(|| panic!("{bytes:?} in pieces of {piece}"));
                assert_eq!(doc.text(), whole.text(), "{piece}");
                assert_eq!((doc.encoding, doc.eol), (whole.encoding, whole.eol));
                assert_eq!(doc.to_bytes(), bytes);
                assert!(!doc.is_dirty());
            }
        }
    }

    #[test]
    fn others_are_read_as_a_whole() {
        let utf16: Vec<u8> = "hello world"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let texts: [&[u8]; 7] = [
            b"classic\rMac\r",
            b"caf\xE9 in Latin 1",
            b"cut short \xE2\x82",
            b"\xFF\xFEh\0i\0",
            &utf16,
            b"age-encryption.org/v1\n-> scrypt",
            b"-----BEGIN AGE ENCRYPTED FILE-----\nYWdl\n-----END AGE ENCRYPTED FILE-----\n",
        ];
        for bytes in texts {
            for piece in [40, 100] {
                assert!(
                    read(bytes, bytes.len(), piece).unwrap().is_none(),
                    "{bytes:?}"
                );
            }
        }
    }

    #[test]
    fn a_large_file_comes_back() {
        let dir = std::env::temp_dir().join(format!("nex-large-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("large.txt");
        let line = "Příliš žluťoučký kůň úpěl ďábelské ódy, 日本語 😀\r\n";
        let mut text = line.repeat(2 * PIECE / line.len() + 1);
        std::fs::write(&path, &text).unwrap();
        let mut doc = Document::load(&path).unwrap();
        assert_eq!(doc.path.as_deref(), Some(&*path));
        assert_eq!(doc.eol, Eol::Windows);
        assert!(doc.text() == text);

        // edited, saved, asleep and awake again
        doc.replace_range(3, 5, "xyz\n");
        let byte = doc.char_to_offset(3);
        text.replace_range(byte..text.char_indices().nth(5).unwrap().0, "xyz\n");
        let (content, mark) = doc.begin_save().unwrap();
        content.write_to(&path).unwrap();
        assert!(doc.finish_save(&mark));
        assert!(std::fs::read(&path).unwrap() == text.as_bytes());
        assert!(content.to_bytes().unwrap() == text.as_bytes());
        assert!(doc.clone().text() == text);
        let bed = doc.packer().unwrap().pack();
        doc.sleep(bed).unwrap();
        assert!(doc.is_asleep());
        assert!(doc.text() == text);

        for (cr_breaks, encoding) in [
            (true, Encoding::Utf8),
            (true, Encoding::Utf8Bom),
            (false, Encoding::Utf8Bom),
            (false, Encoding::Utf16LeBom),
        ] {
            let mut doc = Document::with_text("some\nlines 😀\n", cr_breaks);
            doc.encoding = encoding;
            let (content, _) = doc.begin_save().unwrap();
            content.write_to(&path).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), content.to_bytes().unwrap());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn any_part_of_a_file_is_written() {
        use crate::safe_write::Content as _;
        let doc = Document::with_text(&"a😀b\n".repeat(100), true);
        let text = doc.frozen_text();
        let content = Utf8 {
            rope: text.rope(),
            cr_breaks: text.cr_breaks,
            bom: &[0xEF, 0xBB, 0xBF],
        };
        let mut all = vec![0xEF, 0xBB, 0xBF];
        all.extend(doc.text().bytes());
        assert_eq!(content.len(), all.len());
        for (a, b) in [(0, 0), (0, 2), (1, 9), (3, 3), (2, 703), (5, 700), (0, 703)] {
            let mut out = Vec::new();
            content.write(a..b, &mut out).unwrap();
            assert_eq!(out, all[a..b], "{a}..{b}");
        }
    }
}
