//! File encodings and line endings, following Notepad++'s `UniMode` and
//! `EolType`.

/// Encodings a document can be loaded from / saved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// 8-bit, Windows-1252 ("ANSI").
    Ansi,
    /// UTF-8 without byte order mark.
    Utf8,
    /// UTF-8 with byte order mark ("UTF-8-BOM").
    Utf8Bom,
    /// UTF-16 big endian with BOM.
    Utf16BeBom,
    /// UTF-16 little endian with BOM.
    Utf16LeBom,
}

impl Encoding {
    /// Name shown in the status bar, as in Notepad++.
    pub fn display_name(self) -> &'static str {
        match self {
            Encoding::Ansi => "ANSI",
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8-BOM",
            Encoding::Utf16BeBom => "UTF-16 BE BOM",
            Encoding::Utf16LeBom => "UTF-16 LE BOM",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eol {
    /// `\r\n`
    Windows,
    /// `\n`
    Unix,
    /// `\r`
    Mac,
}

impl Eol {
    pub fn as_str(self) -> &'static str {
        match self {
            Eol::Windows => "\r\n",
            Eol::Unix => "\n",
            Eol::Mac => "\r",
        }
    }

    /// Name shown in the status bar, as in Notepad++.
    pub fn display_name(self) -> &'static str {
        match self {
            Eol::Windows => "Windows (CR LF)",
            Eol::Unix => "Unix (LF)",
            Eol::Mac => "Macintosh (CR)",
        }
    }

    pub fn platform_default() -> Eol {
        if cfg!(windows) {
            Eol::Windows
        } else {
            Eol::Unix
        }
    }
}

/// Detects the encoding of raw file content and decodes it.
pub fn decode(bytes: &[u8]) -> (String, Encoding) {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return (
            String::from_utf8_lossy(rest).into_owned(),
            Encoding::Utf8Bom,
        );
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (s, _) = encoding_rs::UTF_16LE.decode_without_bom_handling(rest);
        return (s.into_owned(), Encoding::Utf16LeBom);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let (s, _) = encoding_rs::UTF_16BE.decode_without_bom_handling(rest);
        return (s.into_owned(), Encoding::Utf16BeBom);
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => (s.to_owned(), Encoding::Utf8),
        Err(_) => {
            let (s, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes);
            (s.into_owned(), Encoding::Ansi)
        }
    }
}

/// Encodes text for saving. Characters an ANSI file cannot hold become `?`.
pub fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => {
            let mut out = vec![0xEF, 0xBB, 0xBF];
            out.extend_from_slice(text.as_bytes());
            out
        }
        Encoding::Utf16LeBom => {
            let mut out = vec![0xFF, 0xFE];
            out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            out
        }
        Encoding::Utf16BeBom => {
            let mut out = vec![0xFE, 0xFF];
            out.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
            out
        }
        Encoding::Ansi => {
            let mut enc = encoding_rs::WINDOWS_1252.new_encoder();
            let mut out = Vec::with_capacity(text.len());
            let mut buf = [0u8; 4096];
            let mut rest = text;
            loop {
                let (result, read, written) =
                    enc.encode_from_utf8_without_replacement(rest, &mut buf, true);
                out.extend_from_slice(&buf[..written]);
                rest = &rest[read..];
                match result {
                    encoding_rs::EncoderResult::InputEmpty => break,
                    encoding_rs::EncoderResult::OutputFull => {}
                    encoding_rs::EncoderResult::Unmappable(_) => out.push(b'?'),
                }
            }
            out
        }
    }
}

/// Line ending of the first line break, or `None` when the text has none.
pub fn detect_eol(text: &str) -> Option<Eol> {
    let b = text.as_bytes();
    let i = b.iter().position(|&c| c == b'\r' || c == b'\n')?;
    Some(if b[i] == b'\n' {
        Eol::Unix
    } else if b.get(i + 1) == Some(&b'\n') {
        Eol::Windows
    } else {
        Eol::Mac
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let text = "héllo wörld €\r\n";
        for enc in [
            Encoding::Utf8,
            Encoding::Utf8Bom,
            Encoding::Utf16BeBom,
            Encoding::Utf16LeBom,
        ] {
            let bytes = encode(text, enc);
            assert_eq!(decode(&bytes), (text.to_string(), enc), "{enc:?}");
        }
        let bytes = encode(text, Encoding::Ansi);
        assert_eq!(bytes, b"h\xe9llo w\xf6rld \x80\r\n");
        assert_eq!(decode(&bytes), (text.to_string(), Encoding::Ansi));
        assert_eq!(encode("a\u{4e2d}b", Encoding::Ansi), b"a?b");
    }

    #[test]
    fn eol_detection() {
        assert_eq!(detect_eol("a\r\nb\n"), Some(Eol::Windows));
        assert_eq!(detect_eol("a\nb\r\n"), Some(Eol::Unix));
        assert_eq!(detect_eol("a\rb"), Some(Eol::Mac));
        assert_eq!(detect_eol("ab"), None);
    }
}
