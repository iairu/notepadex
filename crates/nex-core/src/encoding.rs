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
    /// A character set of Encoding > Character sets, by its Windows code
    /// page number (1251, 866, 28595...).
    CodePage(u16),
}

/// The character sets of the Encoding menu: menu command, code page and
/// the name Notepad++ shows for it.
pub const CHARACTER_SETS: &[(&str, u16, &str)] = &[
    ("IDM_FORMAT_ISO_8859_6", 28596, "ISO 8859-6"),
    ("IDM_FORMAT_DOS_720", 720, "OEM 720"),
    ("IDM_FORMAT_WIN_1256", 1256, "Windows-1256"),
    ("IDM_FORMAT_ISO_8859_4", 28594, "ISO 8859-4"),
    ("IDM_FORMAT_ISO_8859_13", 28603, "ISO 8859-13"),
    ("IDM_FORMAT_DOS_775", 775, "OEM 775"),
    ("IDM_FORMAT_WIN_1257", 1257, "Windows-1257"),
    ("IDM_FORMAT_ISO_8859_14", 28604, "ISO 8859-14"),
    ("IDM_FORMAT_ISO_8859_5", 28595, "ISO 8859-5"),
    ("IDM_FORMAT_KOI8R_CYRILLIC", 20866, "KOI8-R"),
    ("IDM_FORMAT_KOI8U_CYRILLIC", 21866, "KOI8-U"),
    ("IDM_FORMAT_MAC_CYRILLIC", 10007, "Macintosh"),
    ("IDM_FORMAT_DOS_855", 855, "OEM 855"),
    ("IDM_FORMAT_DOS_866", 866, "OEM 866"),
    ("IDM_FORMAT_WIN_1251", 1251, "Windows-1251"),
    ("IDM_FORMAT_DOS_852", 852, "OEM 852"),
    ("IDM_FORMAT_WIN_1250", 1250, "Windows-1250"),
    ("IDM_FORMAT_BIG5", 950, "Big5 (Traditional)"),
    ("IDM_FORMAT_GB2312", 936, "GB2312 (Simplified)"),
    ("IDM_FORMAT_ISO_8859_2", 28592, "ISO 8859-2"),
    ("IDM_FORMAT_ISO_8859_7", 28597, "ISO 8859-7"),
    ("IDM_FORMAT_DOS_737", 737, "OEM 737"),
    ("IDM_FORMAT_DOS_869", 869, "OEM 869"),
    ("IDM_FORMAT_WIN_1253", 1253, "Windows-1253"),
    ("IDM_FORMAT_ISO_8859_8", 28598, "ISO 8859-8"),
    ("IDM_FORMAT_DOS_862", 862, "OEM 862"),
    ("IDM_FORMAT_WIN_1255", 1255, "Windows-1255"),
    ("IDM_FORMAT_SHIFT_JIS", 932, "Shift-JIS"),
    ("IDM_FORMAT_KOREAN_WIN", 949, "Windows 949"),
    ("IDM_FORMAT_EUC_KR", 51949, "EUC-KR"),
    ("IDM_FORMAT_DOS_861", 861, "OEM 861 : Icelandic"),
    ("IDM_FORMAT_DOS_865", 865, "OEM 865 : Nordic"),
    ("IDM_FORMAT_TIS_620", 874, "TIS-620"),
    ("IDM_FORMAT_ISO_8859_3", 28593, "ISO 8859-3"),
    ("IDM_FORMAT_ISO_8859_9", 28599, "ISO 8859-9"),
    ("IDM_FORMAT_DOS_857", 857, "OEM 857"),
    ("IDM_FORMAT_WIN_1254", 1254, "Windows-1254"),
    ("IDM_FORMAT_ISO_8859_1", 28591, "ISO 8859-1"),
    ("IDM_FORMAT_ISO_8859_15", 28605, "ISO 8859-15"),
    ("IDM_FORMAT_DOS_850", 850, "OEM 850"),
    ("IDM_FORMAT_DOS_858", 858, "OEM 858"),
    ("IDM_FORMAT_DOS_860", 860, "OEM 860 : Portuguese"),
    ("IDM_FORMAT_DOS_863", 863, "OEM 863 : French"),
    ("IDM_FORMAT_DOS_437", 437, "OEM-US : CP437"),
    ("IDM_FORMAT_WIN_1252", 1252, "Windows-1252"),
    ("IDM_FORMAT_WIN_1258", 1258, "Windows-1258"),
    // Last, so that indexes saved for the list above keep their meaning.
    // Notepad++ has this entry commented out (Windows cannot convert it).
    ("IDM_FORMAT_ISO_8859_10", 28600, "ISO 8859-10"),
];

/// encoding_rs's encoding for a code page, where it has one.
fn codec(cp: u16) -> Option<&'static encoding_rs::Encoding> {
    use encoding_rs::*;
    Some(match cp {
        28596 => ISO_8859_6,
        1256 => WINDOWS_1256,
        28594 => ISO_8859_4,
        28603 => ISO_8859_13,
        1257 => WINDOWS_1257,
        28604 => ISO_8859_14,
        28595 => ISO_8859_5,
        20866 => KOI8_R,
        21866 => KOI8_U,
        10007 => X_MAC_CYRILLIC,
        866 => IBM866,
        1251 => WINDOWS_1251,
        1250 => WINDOWS_1250,
        950 => BIG5,
        936 => GBK,
        28592 => ISO_8859_2,
        28597 => ISO_8859_7,
        1253 => WINDOWS_1253,
        28598 => ISO_8859_8,
        1255 => WINDOWS_1255,
        932 => SHIFT_JIS,
        949 | 51949 => EUC_KR,
        874 => WINDOWS_874,
        28593 => ISO_8859_3,
        28599 | 1254 => WINDOWS_1254,
        28591 | 1252 => WINDOWS_1252,
        28605 => ISO_8859_15,
        28600 => ISO_8859_10,
        1258 => WINDOWS_1258,
        // Detected only: Notepad++ has no menu entry for these
        51932 => EUC_JP,
        50220 => ISO_2022_JP,
        _ => return None,
    })
}

fn oem_table(cp: u16) -> Option<&'static [char; 128]> {
    crate::oem::OEM
        .iter()
        .find(|(c, _)| *c == cp)
        .map(|(_, t)| t)
}

/// Decodes `bytes` as code page `cp`.
pub fn decode_code_page(bytes: &[u8], cp: u16) -> String {
    if let Some(enc) = codec(cp) {
        return enc.decode_without_bom_handling(bytes).0.into_owned();
    }
    match oem_table(cp) {
        Some(t) => bytes
            .iter()
            .map(|&b| {
                if b < 0x80 {
                    b as char
                } else {
                    t[b as usize - 0x80]
                }
            })
            .collect(),
        None => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn encode_with(enc: &'static encoding_rs::Encoding, text: &str) -> Vec<u8> {
    let mut encoder = enc.new_encoder();
    let mut out = Vec::with_capacity(text.len());
    let mut buf = [0u8; 4096];
    let mut rest = text;
    loop {
        let (result, read, written) =
            encoder.encode_from_utf8_without_replacement(rest, &mut buf, true);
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

/// Encodes `text` in code page `cp`; what it cannot hold becomes `?`.
pub fn encode_code_page(text: &str, cp: u16) -> Vec<u8> {
    if let Some(enc) = codec(cp) {
        return encode_with(enc, text);
    }
    match oem_table(cp) {
        Some(t) => text
            .chars()
            .map(|c| {
                if (c as u32) < 0x80 {
                    c as u8
                } else {
                    t.iter()
                        .position(|x| *x == c)
                        .map_or(b'?', |i| (i + 0x80) as u8)
                }
            })
            .collect(),
        None => text.as_bytes().to_vec(),
    }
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
            Encoding::CodePage(cp) => CHARACTER_SETS
                .iter()
                .find(|c| c.1 == cp)
                .map(|c| c.2)
                .or_else(|| DETECTED_ONLY.iter().find(|c| c.0 == cp).map(|c| c.1))
                .unwrap_or("ANSI"),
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

/// Notepad++'s "Autodetect character encoding" (Preferences > MISC.):
/// besides byte order marks and UTF-8, recognise UTF-16 text that has no
/// byte order mark, and guess the character set of other non-UTF-8 files
/// (Windows-1251, Shift-JIS, GBK...) instead of reading them as ANSI.
static DETECT_ENCODING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_detect_encoding(on: bool) {
    DETECT_ENCODING.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// UTF-16 without a byte order mark: most characters of the first part
/// have a zero high byte, in the low (`Some(true)`, big-endian) or high
/// (`Some(false)`, little-endian) position.
fn utf16_without_bom(bytes: &[u8]) -> Option<bool> {
    let sample = &bytes[..bytes.len().min(4096) & !1];
    if sample.len() < 4 {
        return None;
    }
    let pairs = sample.len() / 2;
    let zero_even = sample.iter().step_by(2).filter(|b| **b == 0).count();
    let zero_odd = sample
        .iter()
        .skip(1)
        .step_by(2)
        .filter(|b| **b == 0)
        .count();
    if zero_odd * 10 >= pairs * 4 && zero_even * 20 <= pairs {
        Some(false)
    } else if zero_even * 10 >= pairs * 4 && zero_odd * 20 <= pairs {
        Some(true)
    } else {
        None
    }
}

/// Detects the encoding of raw file content and decodes it.
pub fn decode(bytes: &[u8]) -> (String, Encoding) {
    decode_detecting(
        bytes,
        DETECT_ENCODING.load(std::sync::atomic::Ordering::Relaxed),
    )
}

/// [`decode`], with "Autodetect character encoding" given as `detect`.
fn decode_detecting(bytes: &[u8], detect: bool) -> (String, Encoding) {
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
    if detect {
        match utf16_without_bom(bytes) {
            Some(false) => {
                let (s, _) = encoding_rs::UTF_16LE.decode_without_bom_handling(bytes);
                return (s.into_owned(), Encoding::Utf16LeBom);
            }
            Some(true) => {
                let (s, _) = encoding_rs::UTF_16BE.decode_without_bom_handling(bytes);
                return (s.into_owned(), Encoding::Utf16BeBom);
            }
            None => {}
        }
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => (s.to_owned(), Encoding::Utf8),
        Err(_) => {
            if detect {
                if let Some(cp) = detect_charset(bytes) {
                    return (decode_code_page(bytes, cp), Encoding::CodePage(cp));
                }
            }
            let (s, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes);
            (s.into_owned(), Encoding::Ansi)
        }
    }
}

/// Code pages that detection can pick but that the Encoding menu has no
/// entry for, with the name the status bar shows.
const DETECTED_ONLY: &[(u16, &str)] = &[(51932, "EUC-JP"), (50220, "ISO-2022-JP")];

/// How much of a file charset detection looks at. Enough text for a
/// confident guess, without slowing down the opening of very large files.
const DETECT_SAMPLE: usize = 256 * 1024;

/// Guesses the legacy character set of `bytes`, which are not valid UTF-8,
/// with chardetng (the detector Firefox uses). Returns the code page of
/// the guess, or `None` when it is Windows-1252, the "ANSI" default.
pub fn detect_charset(bytes: &[u8]) -> Option<u16> {
    let mut det = chardetng::EncodingDetector::new();
    let sample = &bytes[..bytes.len().min(DETECT_SAMPLE)];
    det.feed(sample, sample.len() == bytes.len());
    // UTF-8 is not allowed: the bytes failed to decode as UTF-8, and
    // reading them as such would lose the invalid bytes on save
    let guess = det.guess(None, false);
    code_page_of(guess)
}

/// The code page NotepadEX uses for an encoding_rs encoding that
/// detection returns, or `None` for Windows-1252 and anything unknown.
fn code_page_of(enc: &'static encoding_rs::Encoding) -> Option<u16> {
    use encoding_rs::*;
    let table: &[(&'static encoding_rs::Encoding, u16)] = &[
        (WINDOWS_1250, 1250),
        (WINDOWS_1251, 1251),
        (WINDOWS_1253, 1253),
        (WINDOWS_1254, 1254),
        (WINDOWS_1255, 1255),
        (WINDOWS_1256, 1256),
        (WINDOWS_1257, 1257),
        (WINDOWS_1258, 1258),
        (WINDOWS_874, 874),
        (ISO_8859_2, 28592),
        (ISO_8859_4, 28594),
        (ISO_8859_5, 28595),
        (ISO_8859_6, 28596),
        (ISO_8859_7, 28597),
        (ISO_8859_8, 28598),
        (ISO_8859_8_I, 28598),
        (ISO_8859_13, 28603),
        (KOI8_U, 21866),
        (KOI8_R, 20866),
        (IBM866, 866),
        (X_MAC_CYRILLIC, 10007),
        (SHIFT_JIS, 932),
        (EUC_JP, 51932),
        (ISO_2022_JP, 50220),
        (EUC_KR, 949),
        (GBK, 936),
        (GB18030, 936),
        (BIG5, 950),
    ];
    table.iter().find(|(e, _)| *e == enc).map(|(_, cp)| *cp)
}

/// Decodes file content that EditorConfig's `charset` says is in
/// `charset`. A byte order mark still decides how the bytes are read; the
/// result's encoding is `charset`, the one the file is saved in.
pub fn decode_as(bytes: &[u8], charset: Encoding) -> (String, Encoding) {
    let has_bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF])
        || bytes.starts_with(&[0xFF, 0xFE])
        || bytes.starts_with(&[0xFE, 0xFF]);
    let text = match charset {
        _ if has_bom => decode(bytes).0,
        Encoding::Ansi => encoding_rs::WINDOWS_1252
            .decode_without_bom_handling(bytes)
            .0
            .into_owned(),
        Encoding::Utf8 | Encoding::Utf8Bom => String::from_utf8_lossy(bytes).into_owned(),
        // UTF-16 without a byte order mark only when the bytes look like
        // it: a file still in UTF-8 is read as such, and saved as UTF-16
        Encoding::Utf16LeBom | Encoding::Utf16BeBom => match utf16_without_bom(bytes) {
            Some(false) => encoding_rs::UTF_16LE
                .decode_without_bom_handling(bytes)
                .0
                .into_owned(),
            Some(true) => encoding_rs::UTF_16BE
                .decode_without_bom_handling(bytes)
                .0
                .into_owned(),
            None => decode(bytes).0,
        },
        Encoding::CodePage(cp) => decode_code_page(bytes, cp),
    };
    (text, charset)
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
        Encoding::Ansi => encode_with(encoding_rs::WINDOWS_1252, text),
        Encoding::CodePage(cp) => encode_code_page(text, cp),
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
    fn iso_8859_10_is_nordic() {
        // 0xA1 Ą, 0xBD ― (horizontal bar), 0xBF ŋ, 0xF0 ð
        assert_eq!(decode_code_page(&[0xA1, 0xBD, 0xBF, 0xF0], 28600), "Ą―ŋð");
        assert_eq!(encode_code_page("Ą―ŋð", 28600), [0xA1, 0xBD, 0xBF, 0xF0]);
        assert_eq!(Encoding::CodePage(28600).display_name(), "ISO 8859-10");
    }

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
    fn code_pages() {
        let text = "Привет";
        for cp in [1251, 866, 20866, 28595, 855] {
            let bytes = encode(text, Encoding::CodePage(cp));
            assert_eq!(bytes.len(), 6, "{cp}");
            assert_eq!(decode_code_page(&bytes, cp), text, "{cp}");
        }
        assert_eq!(decode_code_page(b"\x80\xb0", 437), "Ç░");
        assert_eq!(encode_code_page("Ç░", 437), b"\x80\xb0");
        assert_eq!(Encoding::CodePage(1251).display_name(), "Windows-1251");
    }

    #[test]
    fn eol_detection() {
        assert_eq!(detect_eol("a\r\nb\n"), Some(Eol::Windows));
        assert_eq!(detect_eol("a\nb\r\n"), Some(Eol::Unix));
        assert_eq!(detect_eol("a\rb"), Some(Eol::Mac));
        assert_eq!(detect_eol("ab"), None);
    }
}

#[cfg(test)]
mod detect_tests {
    use super::*;

    #[test]
    fn utf16_without_bom_is_recognised() {
        let le: Vec<u8> = "hello world"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        let be: Vec<u8> = "hello world"
            .encode_utf16()
            .flat_map(|u| u.to_be_bytes())
            .collect();
        assert_eq!(utf16_without_bom(&le), Some(false));
        assert_eq!(utf16_without_bom(&be), Some(true));
        assert_eq!(utf16_without_bom(b"plain ascii text"), None);
        assert_eq!(
            decode(&le),
            ("hello world".to_string(), Encoding::Utf16LeBom)
        );
    }

    /// Text in a legacy character set opens in that set, not as ANSI.
    fn detected(text: &str, enc: &'static encoding_rs::Encoding) -> Encoding {
        let (bytes, _, bad) = enc.encode(text);
        assert!(!bad, "{} cannot hold the sample", enc.name());
        let (decoded, e) = decode(&bytes);
        assert_eq!(decoded, text, "{} sample read back wrong", enc.name());
        e
    }

    #[test]
    fn legacy_charsets_are_detected() {
        let ru = "Съешь же ещё этих мягких французских булок, да выпей чаю. \
                  Широкая электрификация южных губерний даст мощный толчок подъёму сельского хозяйства.";
        assert_eq!(
            detected(ru, encoding_rs::WINDOWS_1251),
            Encoding::CodePage(1251)
        );
        assert_eq!(detected(ru, encoding_rs::KOI8_U), Encoding::CodePage(21866));
        assert_eq!(detected(ru, encoding_rs::IBM866), Encoding::CodePage(866));
        let cs = "Příliš žluťoučký kůň úpěl ďábelské ódy. Dobrý den, jak se máte? \
                  Zítra půjdeme do města koupit čerstvé ovoce a zeleninu.";
        assert_eq!(
            detected(cs, encoding_rs::WINDOWS_1250),
            Encoding::CodePage(1250)
        );
        let ja = "いろはにほへと ちりぬるを わかよたれそ つねならむ。日本語のテキストファイルです。今日は良い天気ですね。";
        assert_eq!(
            detected(ja, encoding_rs::SHIFT_JIS),
            Encoding::CodePage(932)
        );
        assert_eq!(detected(ja, encoding_rs::EUC_JP), Encoding::CodePage(51932));
        let zh = "我能吞下玻璃而不伤身体。这是一个简体中文的文本文件，用来测试编码检测是否正确。";
        assert_eq!(detected(zh, encoding_rs::GBK), Encoding::CodePage(936));
        let el = "Ξεσκεπάζω την ψυχοφθόρα βδελυγμία. Καλημέρα, τι κάνετε σήμερα;";
        assert_eq!(
            detected(el, encoding_rs::WINDOWS_1253),
            Encoding::CodePage(1253)
        );
        // Western European text stays ANSI
        let fr =
            "Voix ambiguë d'un cœur qui, au zéphyr, préfère les jattes de kiwis. Où est la gare?";
        assert_eq!(detected(fr, encoding_rs::WINDOWS_1252), Encoding::Ansi);
        assert_eq!(Encoding::CodePage(51932).display_name(), "EUC-JP");
    }

    #[test]
    fn detection_can_be_turned_off() {
        let (bytes, _, _) =
            encoding_rs::WINDOWS_1251.encode("Привет, как дела? Всё хорошо, спасибо.");
        assert_eq!(decode_detecting(&bytes, false).1, Encoding::Ansi);
    }
}
