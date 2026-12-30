//! File encodings and line endings, following Notepad++'s `UniMode` and
//! `EolType`.

/// Encodings a document can be loaded from / saved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// 8-bit, in the system's ANSI code page ([`ansi_code_page`]):
    /// Windows-1252 on a Western European system, Windows-1251 on a
    /// Russian one, Shift-JIS on a Japanese one...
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

/// ISO 8859-1: every byte is the character of its number. encoding_rs reads
/// it as Windows-1252, as browsers do, whose "€" is no ISO 8859-1.
const LATIN_1: [char; 128] = {
    let mut t = ['\0'; 128];
    let mut i = 0;
    while i < 128 {
        t[i] = (0x80 + i as u8) as char;
        i += 1;
    }
    t
};

/// ISO 8859-9: ISO 8859-1 but for six Turkish letters.
const LATIN_5: [char; 128] = {
    let mut t = LATIN_1;
    t[0x50] = 'Ğ';
    t[0x5D] = 'İ';
    t[0x5E] = 'Ş';
    t[0x70] = 'ğ';
    t[0x7D] = 'ı';
    t[0x7E] = 'ş';
    t
};

/// The upper half of a code page that is not read by encoding_rs.
fn own_table(cp: u16) -> Option<&'static [char; 128]> {
    match cp {
        28591 => return Some(&LATIN_1),
        28599 => return Some(&LATIN_5),
        _ => {}
    }
    crate::oem::OEM
        .iter()
        .find(|(c, _)| *c == cp)
        .map(|(_, t)| t)
}

fn table_byte(t: &[char; 128], c: char) -> Option<u8> {
    if c.is_ascii() {
        return Some(c as u8);
    }
    // (most of ISO 8859 is where Unicode has it)
    let same = (c as usize).wrapping_sub(0x80);
    let at = if t.get(same) == Some(&c) {
        same
    } else {
        t.iter().position(|x| *x == c)?
    };
    Some(at as u8 + 0x80)
}

/// The private character for a byte that a single-byte character set has no
/// character for (0xD2 in Windows-1253): U+F7D2. As on Windows, where they
/// are private characters too, the byte survives being read and saved.
fn stand_in(byte: u8) -> char {
    char::from_u32(0xF700 + u32::from(byte)).unwrap_or('\u{FFFD}')
}

/// The byte `c` is the [`stand_in`] for in `enc`.
fn stood_for(enc: &'static encoding_rs::Encoding, c: char) -> Option<u8> {
    let byte = u8::try_from((c as u32).checked_sub(0xF700)?).ok()?;
    (enc.is_single_byte() && enc.decode_without_bom_handling(&[byte]).1).then_some(byte)
}

/// Decodes `bytes` as code page `cp`.
pub fn decode_code_page(bytes: &[u8], cp: u16) -> String {
    if let Some(t) = own_table(cp) {
        let char_of = |&b: &u8| match b {
            0..=0x7F => b as char,
            _ => t[b as usize - 0x80],
        };
        return bytes.iter().map(char_of).collect();
    }
    let Some(enc) = codec(cp) else {
        return String::from_utf8_lossy(bytes).into_owned();
    };
    let (text, bad) = enc.decode_without_bom_handling(bytes);
    if !bad || !enc.is_single_byte() {
        return text.into_owned();
    }
    // (one character a byte: those it could not read are U+FFFD)
    text.chars()
        .zip(bytes)
        .map(|(c, &b)| if c == '\u{FFFD}' { stand_in(b) } else { c })
        .collect()
}

fn encode_with(enc: &'static encoding_rs::Encoding, text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    encode_to(enc, text, |part| match part {
        Ok(bytes) => out.extend_from_slice(bytes),
        Err(_) => out.push(b'?'),
    });
    out
}

/// Gives `sink` the bytes of `text` in `enc`, and in their places the
/// characters it cannot hold.
fn encode_to(
    enc: &'static encoding_rs::Encoding,
    text: &str,
    mut sink: impl FnMut(Result<&[u8], char>),
) {
    // encoding_rs makes these a "\\" and a "~" without a word
    if enc == encoding_rs::SHIFT_JIS || enc == encoding_rs::EUC_JP {
        for part in text.split_inclusive(['¥', '‾']) {
            let held = part.trim_end_matches(['¥', '‾']);
            encode_part(enc, held, &mut sink);
            part[held.len()..].chars().for_each(|c| sink(Err(c)));
        }
    } else {
        encode_part(enc, text, &mut sink);
    }
}

fn encode_part(
    enc: &'static encoding_rs::Encoding,
    text: &str,
    sink: &mut impl FnMut(Result<&[u8], char>),
) {
    let mut encoder = enc.new_encoder();
    let mut buf = [0u8; 4096];
    let mut rest = text;
    loop {
        let (result, read, written) =
            encoder.encode_from_utf8_without_replacement(rest, &mut buf, true);
        sink(Ok(&buf[..written]));
        rest = &rest[read..];
        match result {
            encoding_rs::EncoderResult::InputEmpty => break,
            encoding_rs::EncoderResult::OutputFull => {}
            encoding_rs::EncoderResult::Unmappable(c) => match stood_for(enc, c) {
                Some(byte) => sink(Ok(&[byte])),
                None => sink(Err(c)),
            },
        }
    }
}

/// Calls `lost` with every character of `text` that a file in `encoding`
/// cannot hold: [`encode`] makes each a `?`.
pub fn lost_characters(text: &str, encoding: Encoding, mut lost: impl FnMut(char)) {
    let cp = match encoding {
        Encoding::Ansi => ansi_code_page(),
        Encoding::CodePage(cp) => cp,
        _ => return,
    };
    // (every code page has ASCII, but for the escapes of ISO-2022-JP. Most
    // texts have nothing else, and saving a long one asks for this)
    if text.is_ascii() && cp != 50220 {
        return;
    }
    if let Some(t) = own_table(cp) {
        text.chars()
            .filter(|c| table_byte(t, *c).is_none())
            .for_each(lost);
    } else if let Some(enc) = codec(cp) {
        encode_to(enc, text, |part| {
            if let Err(c) = part {
                lost(c);
            }
        });
    }
}

/// Encodes `text` in code page `cp`; what it cannot hold becomes `?`.
pub fn encode_code_page(text: &str, cp: u16) -> Vec<u8> {
    if let Some(t) = own_table(cp) {
        return text
            .chars()
            .map(|c| table_byte(t, c).unwrap_or(b'?'))
            .collect();
    }
    match codec(cp) {
        Some(enc) => encode_with(enc, text),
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

/// Whether [`decode`] guesses the character set of a file.
pub fn detects_encoding() -> bool {
    DETECT_ENCODING.load(std::sync::atomic::Ordering::Relaxed)
}

/// The ANSI code page, or 0 while it is not yet known.
static ANSI_CODE_PAGE: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

/// The system's ANSI code page, which [`Encoding::Ansi`] reads and writes:
/// as Notepad++ takes it from `GetACP()` on Windows. Elsewhere it is the
/// code page Windows has for the language of the locale (`LC_ALL`,
/// `LC_CTYPE`, `LANG`), or the character set the locale names; the web
/// app sets it from the browser's language with [`set_system_locale`].
/// Windows-1252 when the system uses UTF-8 or a code page NotepadEX cannot
/// read.
pub fn ansi_code_page() -> u16 {
    use std::sync::atomic::Ordering::Relaxed;
    match ANSI_CODE_PAGE.load(Relaxed) {
        0 => {
            let cp = supported_ansi(system_code_page());
            ANSI_CODE_PAGE.store(cp, Relaxed);
            cp
        }
        cp => cp,
    }
}

/// Sets the ANSI code page from a locale name (`ru-RU`, `cs_CZ.UTF-8`...),
/// for systems that have no `GetACP()`: the browser's language in the web
/// app.
pub fn set_system_locale(locale: &str) {
    ANSI_CODE_PAGE.store(
        supported_ansi(code_page_for_locale(locale)),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// `cp` as NotepadEX's code page for its character set (28591 is read as
/// Windows-1252, as Windows does), or 1252 for UTF-8 and code pages that
/// have no decoder.
fn supported_ansi(cp: u16) -> u16 {
    codec(cp).and_then(code_page_of).unwrap_or(1252)
}

#[cfg(windows)]
fn system_code_page() -> u16 {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetACP() -> u32;
    }
    // SAFETY: GetACP takes nothing and only returns a number
    u16::try_from(unsafe { GetACP() }).unwrap_or(1252)
}

#[cfg(all(not(windows), not(target_arch = "wasm32")))]
fn system_code_page() -> u16 {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .find(|v| !v.is_empty())
        .map_or(1252, |l| code_page_for_locale(&l))
}

#[cfg(target_arch = "wasm32")]
fn system_code_page() -> u16 {
    1252
}

/// The ANSI code page for a locale: the character set it names (`.CP1251`,
/// `.KOI8-R`, `.ISO-8859-2`...), or for UTF-8 and locales that name none,
/// the code page Windows uses for its language. 1252 for Western European
/// languages, `C` and `POSIX`.
pub fn code_page_for_locale(locale: &str) -> u16 {
    let lower = locale.to_ascii_lowercase();
    if let Some((_, rest)) = lower.split_once('.') {
        let charset: String = rest
            .split('@')
            .next()
            .unwrap_or("")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        let named = match charset.as_str() {
            "koi8r" => Some(20866),
            "koi8u" => Some(21866),
            "eucjp" | "ujis" => Some(51932),
            "sjis" | "shiftjis" | "pck" => Some(932),
            "gbk" | "gb2312" | "gb18030" | "euccn" => Some(936),
            "big5" | "big5hkscs" | "euctw" => Some(950),
            "euckr" => Some(949),
            "tis620" => Some(874),
            "iso885915" => Some(28605),
            c => c
                .strip_prefix("iso8859")
                .and_then(|n| n.parse::<u16>().ok())
                .filter(|n| (1..=13).contains(n))
                .map(|n| 28590 + n)
                .or_else(|| {
                    c.trim_start_matches("microsoft")
                        .trim_start_matches("windows")
                        .trim_start_matches("cp")
                        .parse::<u16>()
                        .ok()
                        .filter(|n| codec(*n).is_some())
                }),
        };
        if let Some(cp) = named {
            return cp;
        }
    }
    let mut tags = lower.split(['_', '-', '.', '@']);
    let lang = tags.next().unwrap_or("");
    let tags: Vec<&str> = tags.collect();
    let latin = tags.iter().any(|t| *t == "latn" || *t == "latin");
    match lang {
        "ja" => 932,
        "ko" => 949,
        "zh" if tags.iter().any(|t| ["hant", "tw", "hk", "mo"].contains(t)) => 950,
        "zh" => 936,
        "th" => 874,
        "vi" => 1258,
        "sr" if latin => 1250,
        "ru" | "uk" | "be" | "bg" | "mk" | "sr" | "kk" | "ky" | "tt" | "ba" | "mn" | "tg"
        | "sah" => 1251,
        "cs" | "sk" | "pl" | "hu" | "ro" | "hr" | "sl" | "sq" | "bs" | "hsb" | "dsb" => 1250,
        "el" => 1253,
        "tr" | "az" | "uz" => 1254,
        "he" | "iw" | "yi" => 1255,
        "ar" | "fa" | "ur" | "ps" | "ug" | "ckb" | "sd" => 1256,
        "et" | "lv" | "lt" => 1257,
        _ => 1252,
    }
}

/// UTF-16 without a byte order mark: most characters of the first part
/// have a zero high byte, in the low (`Some(true)`, big-endian) or high
/// (`Some(false)`, little-endian) position.
fn utf16_without_bom(bytes: &[u8]) -> Option<bool> {
    let sample = &bytes[..bytes.len().min(4096) & !1];
    if sample.len() < 4 || memchr::memchr(0, sample).is_none() {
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

/// Whether a file that begins with `head` is taken for UTF-16.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn is_utf16(head: &[u8]) -> bool {
    head.starts_with(&[0xFF, 0xFE])
        || head.starts_with(&[0xFE, 0xFF])
        || (detects_encoding() && utf16_without_bom(head).is_some())
}

/// Whether the start of a file is not text (UTF-16 with a mark is).
pub fn is_binary(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(8000)];
    !head.starts_with(&[0xFF, 0xFE]) && !head.starts_with(&[0xFE, 0xFF]) && head.contains(&0)
}

/// Detects the encoding of raw file content and decodes it.
pub fn decode(bytes: &[u8]) -> (String, Encoding) {
    let detect = DETECT_ENCODING.load(std::sync::atomic::Ordering::Relaxed);
    decode_whole(bytes, detect, ansi_code_page())
}

/// [`decode_detecting`], but nothing of a file that is no text (a picture, a
/// PDF) is lost: when the encoding it was taken for cannot give its bytes
/// back, each byte becomes a character of its own.
fn decode_whole(bytes: &[u8], detect: bool, ansi: u16) -> (String, Encoding) {
    let (text, encoding) = decode_detecting(bytes, detect, ansi);
    // how PDF, PNG, JPEG, GIF and WebP files begin
    let heads: [&[u8]; 5] = [b"%PDF-", b"\x89PNG", b"\xFF\xD8\xFF", b"GIF8", b"RIFF"];
    let known = heads.iter().any(|h| bytes.starts_with(h));
    if encoding == Encoding::Utf8 || !(known || is_binary(bytes)) {
        return (text, encoding);
    }
    let same = match encoding {
        // (the code page of this computer may not be `ansi` in a test)
        Encoding::Ansi => encode_code_page(&text, ansi) == bytes,
        // UTF-16 without a mark gets one when it is saved. A picture whose
        // numbers looked like it has characters that no text has.
        Encoding::Utf16LeBom | Encoding::Utf16BeBom
            if !bytes.starts_with(&[0xFF, 0xFE]) && !bytes.starts_with(&[0xFE, 0xFF]) =>
        {
            !known && !text.contains('\0') && encode(&text, encoding)[2..] == *bytes
        }
        _ => encode(&text, encoding) == bytes,
    };
    if same {
        return (text, encoding);
    }
    (decode_code_page(bytes, 1252), Encoding::CodePage(1252))
}

/// [`decode`] for bytes that are not needed any more: most files are valid
/// UTF-8, and their bytes become the text as they are.
pub fn decode_vec(bytes: Vec<u8>) -> (String, Encoding) {
    // (what `decode_detecting` looks at before it takes bytes for UTF-8)
    let marked = [&[0xEF, 0xBB, 0xBF][..], &[0xFF, 0xFE], &[0xFE, 0xFF]]
        .iter()
        .any(|bom| bytes.starts_with(bom));
    if marked || (detects_encoding() && utf16_without_bom(&bytes).is_some()) {
        return decode(&bytes);
    }
    match String::from_utf8(bytes) {
        Ok(text) => (text, Encoding::Utf8),
        Err(e) => decode(e.as_bytes()),
    }
}

/// [`decode`], with "Autodetect character encoding" given as `detect` and
/// the ANSI code page as `ansi`.
fn decode_detecting(bytes: &[u8], detect: bool, ansi: u16) -> (String, Encoding) {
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
                if let Some(cp) = detect_charset_for(bytes, ansi) {
                    return (decode_code_page(bytes, cp), Encoding::CodePage(cp));
                }
            }
            (decode_code_page(bytes, ansi), Encoding::Ansi)
        }
    }
}

/// Code pages that detection can pick but that the Encoding menu has no
/// entry for, with the name the status bar shows.
const DETECTED_ONLY: &[(u16, &str)] = &[(51932, "EUC-JP"), (50220, "ISO-2022-JP")];

/// How much of a file charset detection looks at. Enough text for a
/// confident guess, without slowing down the opening of very large files.
const DETECT_SAMPLE: usize = 256 * 1024;

/// A file with fewer non-ASCII bytes than this is short: a few words, where
/// the detector alone often cannot tell one character set from another.
const SHORT_SAMPLE: usize = 32;

/// Guesses the legacy character set of `bytes`, which are not valid UTF-8,
/// with chardetng (the detector Firefox uses). Returns the code page of
/// the guess, or `None` when it is the ANSI code page ([`Encoding::Ansi`]).
pub fn detect_charset(bytes: &[u8]) -> Option<u16> {
    detect_charset_for(bytes, ansi_code_page())
}

/// [`detect_charset`] with `ansi` as the ANSI code page.
///
/// A short file is ambiguous: "Да" in Windows-1251 is also "Äà" in
/// Windows-1252. There the language of the system decides, as a web
/// browser lets the site's country decide: the guess for that country
/// wins when the text reads plausibly in it, and so does the ANSI code
/// page when the detector only fell back to Windows-1252 or when the text
/// reads the same in it.
fn detect_charset_for(bytes: &[u8], ansi: u16) -> Option<u16> {
    use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
    let mut det = EncodingDetector::new(Iso2022JpDetection::Allow);
    let sample = &bytes[..bytes.len().min(DETECT_SAMPLE)];
    det.feed(sample, sample.len() == bytes.len());
    // UTF-8 is not allowed: the bytes failed to decode as UTF-8, and
    // reading them as such would lose the invalid bytes on save
    let mut guess = det.guess(None, Utf8Detection::Deny);
    if let (Some(tld), Some(ansi_enc)) = (country_of(ansi), codec(ansi)) {
        let non_ascii = sample.iter().filter(|b| !b.is_ascii()).count();
        if non_ascii < SHORT_SAMPLE {
            let local = det.guess(Some(tld), Utf8Detection::Deny);
            if local != guess && reads_plausibly(local, sample) {
                guess = local;
            }
            if guess == encoding_rs::WINDOWS_1252 && reads_plausibly(ansi_enc, sample) {
                guess = ansi_enc;
            }
            // ISO 8859-7 text that reads the same in Windows-1253 is ANSI
            // on a Greek system
            if guess != ansi_enc
                && guess.decode_without_bom_handling(sample).0
                    == ansi_enc.decode_without_bom_handling(sample).0
            {
                guess = ansi_enc;
            }
        }
    }
    let cp = code_page_of(guess)?;
    (cp != ansi).then_some(cp)
}

/// Whether `bytes` decode in `enc` without errors, private-use characters
/// (what Shift-JIS makes of bytes that were never Japanese), C1 control
/// characters or words that mix alphabets ("GrьЯe", Windows-1252's
/// "Grüße" read as Windows-1251).
fn reads_plausibly(enc: &'static encoding_rs::Encoding, bytes: &[u8]) -> bool {
    let Some(text) = enc.decode_without_bom_handling_and_without_replacement(bytes) else {
        return false;
    };
    if text
        .chars()
        .any(|c| ('\u{80}'..='\u{9F}').contains(&c) || ('\u{E000}'..='\u{F8FF}').contains(&c))
    {
        return false;
    }
    /// The alphabet of a letter: Latin, Greek, Cyrillic or another.
    fn alphabet(c: char) -> u8 {
        match c {
            'A'..='Z' | 'a'..='z' | '\u{C0}'..='\u{24F}' => 1,
            '\u{370}'..='\u{3FF}' => 2,
            '\u{400}'..='\u{52F}' => 3,
            _ => 0,
        }
    }
    text.split(|c: char| !c.is_alphabetic()).all(|word| {
        let mut seen = word.chars().map(alphabet).filter(|a| *a != 0);
        match seen.next() {
            Some(first) => seen.all(|a| a == first),
            None => true,
        }
    })
}

/// The country whose web pages chardetng expects in the character sets of
/// ANSI code page `cp`, as the top-level domain it takes; `None` for
/// Western European and anything else.
fn country_of(cp: u16) -> Option<&'static [u8]> {
    Some(match cp {
        1250 => b"cz",
        28592 => b"pl",
        1251 | 866 | 20866 | 21866 | 28595 | 10007 => b"ru",
        1253 | 28597 => b"gr",
        1254 => b"tr",
        1255 | 28598 => b"il",
        1256 | 28596 => b"sa",
        1257 | 28594 | 28603 => b"lt",
        1258 => b"vn",
        874 => b"th",
        932 | 51932 | 50220 => b"jp",
        936 => b"cn",
        949 => b"kr",
        950 => b"tw",
        _ => return None,
    })
}

/// The code page NotepadEX uses for an encoding_rs encoding, or `None` for
/// one it does not know.
fn code_page_of(enc: &'static encoding_rs::Encoding) -> Option<u16> {
    use encoding_rs::*;
    let table: &[(&'static encoding_rs::Encoding, u16)] = &[
        (WINDOWS_1252, 1252),
        (ISO_8859_3, 28593),
        (ISO_8859_10, 28600),
        (ISO_8859_14, 28604),
        (ISO_8859_15, 28605),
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
        Encoding::Ansi => decode_code_page(bytes, ansi_code_page()),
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
        Encoding::Ansi => encode_code_page(text, ansi_code_page()),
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
    fn files_that_are_no_text_keep_their_bytes() {
        // what follows looks like text in many encodings, and like none
        let mut noise = 1u32;
        let mut body = |n: usize| -> Vec<u8> {
            let next = |_| {
                noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (noise >> 16) as u8
            };
            (0..n).map(next).collect()
        };
        let heads: [&[u8]; 7] = [
            b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n",
            b"\x89PNG\r\n\x1A\n\0\0\0\rIHDR",
            b"\xFF\xD8\xFF\xE0\0\x10JFIF\0",
            b"GIF89a\x01\0\x01\0",
            b"RIFF\x24\0\0\0WEBPVP8 ",
            b"\0\0\x01\0\x01\0\x10\x10\0\0\x01\0\x20\0",
            // more or less UTF-16
            b"a\0b\0c\0d\0e\0f\0g\0h\0\x00\xD8",
        ];
        for head in heads {
            for size in [0, 1, 300, 20_000] {
                for zeros in [false, true] {
                    let mut bytes = head.to_vec();
                    bytes.extend(body(size));
                    if zeros {
                        bytes.extend([0xD8, 0].repeat(200));
                    }
                    for ansi in [1250, 1252, 1253, 932, 936, 874] {
                        for detect in [true, false] {
                            let (text, encoding) = decode_whole(&bytes, detect, ansi);
                            let back = match encoding {
                                Encoding::Ansi => encode_code_page(&text, ansi),
                                _ => encode(&text, encoding),
                            };
                            assert!(back == bytes, "{head:?} {size} {ansi} {encoding:?}");
                        }
                    }
                }
            }
        }
        // text stays what it was taken for, also when a byte of it is wrong
        let mut japanese = encode_code_page("これは日本語の文章です。", 932).repeat(20);
        japanese.push(0x81);
        let taken_for = decode_detecting(&japanese, true, 932);
        assert_ne!(taken_for.1, Encoding::CodePage(1252));
        assert_eq!(decode_whole(&japanese, true, 932), taken_for);
    }

    #[test]
    fn every_byte_survives_in_oem() {
        let bytes: Vec<u8> = (0..=255).collect();
        for (cp, _) in crate::oem::OEM {
            let text = decode_code_page(&bytes, *cp);
            assert_eq!(encode_code_page(&text, *cp), bytes, "{cp}");
            assert!(!text.contains('\u{fffd}'), "{cp}");
        }
    }

    /// Every encoding of the Encoding menu, and those only detected.
    fn all() -> Vec<Encoding> {
        let mut all = vec![
            Encoding::Ansi,
            Encoding::Utf8,
            Encoding::Utf8Bom,
            Encoding::Utf16BeBom,
            Encoding::Utf16LeBom,
        ];
        all.extend(CHARACTER_SETS.iter().map(|c| Encoding::CodePage(c.1)));
        all.extend(DETECTED_ONLY.iter().map(|c| Encoding::CodePage(c.0)));
        all
    }

    fn read(bytes: &[u8], encoding: Encoding) -> String {
        decode_as(bytes, encoding).0
    }

    #[test]
    fn every_byte_survives_in_every_single_byte_set() {
        let bytes: Vec<u8> = (0..=255).collect();
        for (_, cp, name) in CHARACTER_SETS {
            if [932, 936, 949, 950, 51949].contains(cp) {
                continue;
            }
            let text = decode_code_page(&bytes, *cp);
            assert_eq!(text.chars().count(), 256, "{name}");
            assert!(!text.contains('\u{fffd}'), "{name}");
            assert_eq!(encode_code_page(&text, *cp), bytes, "{name}");
            let mut lost = String::new();
            lost_characters(&text, Encoding::CodePage(*cp), |c| lost.push(c));
            assert_eq!(lost, "", "{name}");
        }
    }

    /// Characters that come back as another one that is the same in the set:
    /// a minus sign of Shift-JIS, vertical forms of GBK, and the narrow
    /// katakana, which mail (ISO-2022-JP) does not have.
    fn same_twice(c: char, set: Encoding) -> bool {
        match set {
            Encoding::CodePage(932 | 51932) => c == '−',
            Encoding::CodePage(936) => ('\u{E78D}'..='\u{E864}').contains(&c),
            Encoding::CodePage(50220) => c == '−' || ('｡'..='ﾟ').contains(&c),
            _ => false,
        }
    }

    /// Text of each encoding converted to each other one: what comes back is
    /// the text, with a "?" for just the characters that are told as lost.
    #[test]
    fn every_encoding_converts_to_every_other() {
        let mut wrong = Vec::new();
        let samples: Vec<(Encoding, String)> = all()
            .into_iter()
            .map(|e| {
                // letters of many alphabets, and all that the set has of
                // every 23rd character
                let mut text = String::from("aé€¥‾ŽжΩאعไ한日本語ｱ猫😀\u{F7D2}\r\nz");
                let some = (0x80..0x600).chain((0x600..0x1_0000).step_by(23));
                text.extend(some.filter_map(char::from_u32));
                let mut lost = std::collections::HashSet::new();
                lost_characters(&text, e, |c| {
                    lost.insert(c);
                });
                text.retain(|c| !lost.contains(&c));
                assert!(text.len() > 60, "{e:?}");
                (e, text)
            })
            .collect();
        for (from, text) in &samples {
            let text = read(&encode(text, *from), *from);
            for to in all() {
                let mut lost = std::collections::HashSet::new();
                lost_characters(&text, to, |c| {
                    lost.insert(c);
                });
                let want: String = text
                    .chars()
                    .map(|c| if lost.contains(&c) { '?' } else { c })
                    .collect();
                let back = read(&encode(&text, to), to);
                let differs: Vec<(char, char)> = want
                    .chars()
                    .zip(back.chars())
                    .filter(|(a, b)| a != b)
                    .filter(|(a, _)| !same_twice(*a, to))
                    .take(5)
                    .collect();
                if !differs.is_empty() || want.chars().count() != back.chars().count() {
                    wrong.push(format!("{from:?} to {to:?}: {differs:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn iso_8859_is_not_windows() {
        let lost = |text: &str, cp| {
            let mut out = String::new();
            lost_characters(text, Encoding::CodePage(cp), |c| out.push(c));
            out
        };
        for cp in [28591, 28599] {
            assert_eq!(decode_code_page(&[0x80, 0x9F, 0xE9], cp), "\u{80}\u{9F}é");
            assert_eq!(encode_code_page("\u{80}é", cp), [0x80, 0xE9]);
            assert_eq!(lost("“é” €", cp), "“”€");
        }
        assert_eq!(
            encode_code_page("ĞİŞğış", 28599),
            *b"\xD0\xDD\xDE\xF0\xFD\xFE"
        );
        assert_eq!(lost("ğ", 28591), "ğ");
        // no "\\" in the place of a "¥" without asking
        assert_eq!(lost("100 ¥", 932), "¥");
        assert_eq!(encode_code_page("日¥本", 932), *b"\x93\xFA?\x96{");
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
        // ANSI on a Western European system
        let bytes = encode_code_page(text, 1252);
        assert_eq!(bytes, b"h\xe9llo w\xf6rld \x80\r\n");
        assert_eq!(
            decode_detecting(&bytes, true, 1252),
            (text.to_string(), Encoding::Ansi)
        );
        assert_eq!(
            encode(text, Encoding::Ansi),
            encode_code_page(text, ansi_code_page())
        );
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
    fn tells_what_is_lost() {
        let lost = |text: &str, encoding| {
            let mut out = String::new();
            lost_characters(text, encoding, |c| out.push(c));
            out
        };
        let text = "Zażółć → 日本";
        assert_eq!(lost(text, Encoding::CodePage(1252)), "żłć→日本");
        assert_eq!(lost(text, Encoding::CodePage(1250)), "→日本");
        assert_eq!(lost(text, Encoding::CodePage(437)), "żłć→日本");
        assert_eq!(lost(text, Encoding::Utf8), "");
        assert_eq!(lost(text, Encoding::Utf16LeBom), "");
        assert_eq!(lost("h\u{e9}llo", Encoding::CodePage(1252)), "");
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
        let (decoded, e) = decode_detecting(&bytes, true, 1252);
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
        assert_eq!(decode_detecting(&bytes, false, 1252).1, Encoding::Ansi);
        // without detection, ANSI is read in the system's code page
        assert_eq!(
            decode_detecting(&bytes, false, 1251),
            (
                "Привет, как дела? Всё хорошо, спасибо.".to_string(),
                Encoding::Ansi
            )
        );
    }

    /// `text` in `enc`, opened on a system whose ANSI code page is `ansi`.
    fn opened(text: &str, enc: &'static encoding_rs::Encoding, ansi: u16) -> Encoding {
        let (bytes, _, bad) = enc.encode(text);
        assert!(!bad, "{} cannot hold the sample", enc.name());
        let (decoded, e) = decode_detecting(&bytes, true, ansi);
        assert_eq!(decoded, text, "{text} in {} read back wrong", enc.name());
        e
    }

    #[test]
    fn ansi_is_the_system_code_page() {
        use encoding_rs::{SHIFT_JIS, WINDOWS_1251, WINDOWS_1252};
        let ru =
            "Широкая электрификация южных губерний даст мощный толчок подъёму сельского хозяйства.";
        // Russian text on a Russian system is ANSI, elsewhere Windows-1251
        assert_eq!(opened(ru, WINDOWS_1251, 1251), Encoding::Ansi);
        assert_eq!(opened(ru, WINDOWS_1251, 1252), Encoding::CodePage(1251));
        // Western European text on a Russian system opens as Windows-1252,
        // not as ANSI, which would turn its accents into Cyrillic
        let fr =
            "Voix ambiguë d'un cœur qui, au zéphyr, préfère les jattes de kiwis. Où est la gare?";
        assert_eq!(opened(fr, WINDOWS_1252, 1251), Encoding::CodePage(1252));
        assert_eq!(
            opened("Grüße aus München", WINDOWS_1252, 1251),
            Encoding::CodePage(1252)
        );
        // and Shift-JIS on a Japanese system is ANSI
        let ja = "いろはにほへと ちりぬるを わかよたれそ つねならむ。日本語のテキストファイルです。今日は良い天気ですね。";
        assert_eq!(opened(ja, SHIFT_JIS, 932), Encoding::Ansi);
    }

    #[test]
    fn short_files_follow_the_system_language() {
        use encoding_rs::{SHIFT_JIS, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252, WINDOWS_1253};
        // a word or two is ambiguous; the system's language decides
        assert_eq!(opened("Да", WINDOWS_1251, 1251), Encoding::Ansi);
        assert_eq!(opened("Dobrý den", WINDOWS_1250, 1250), Encoding::Ansi);
        assert_eq!(opened("日本語", SHIFT_JIS, 932), Encoding::Ansi);
        // but not where the text cannot be in the system's character set
        assert_eq!(
            opened("Grüße aus München", WINDOWS_1252, 932),
            Encoding::CodePage(1252)
        );
        // unambiguous short text keeps its own character set
        assert_eq!(
            opened("Привет мир", WINDOWS_1251, 1250),
            Encoding::CodePage(1251)
        );
        assert_eq!(
            opened("Καλημέρα", WINDOWS_1253, 1252),
            Encoding::CodePage(1253)
        );
        assert_eq!(opened("Καλημέρα", WINDOWS_1253, 1253), Encoding::Ansi);
        assert_eq!(opened("café", WINDOWS_1252, 1252), Encoding::Ansi);
    }

    #[test]
    fn locales_map_to_windows_code_pages() {
        for (locale, cp) in [
            ("en_US.UTF-8", 1252),
            ("C", 1252),
            ("POSIX", 1252),
            ("de-DE", 1252),
            ("ru_RU.UTF-8", 1251),
            ("ru_RU.KOI8-R", 20866),
            ("uk-UA", 1251),
            ("cs_CZ.UTF-8", 1250),
            ("pl_PL.ISO-8859-2", 28592),
            ("sr_RS@latin", 1250),
            ("sr-Latn-RS", 1250),
            ("sr_RS", 1251),
            ("el-GR", 1253),
            ("tr_TR", 1254),
            ("he-IL", 1255),
            ("ar-EG", 1256),
            ("lt_LT", 1257),
            ("vi-VN", 1258),
            ("th_TH", 874),
            ("ja_JP.UTF-8", 932),
            ("ja_JP.eucJP", 51932),
            ("ko-KR", 949),
            ("zh-CN", 936),
            ("zh_TW.UTF-8", 950),
            ("zh-Hant-HK", 950),
            ("en_GB.CP1250", 1250),
        ] {
            assert_eq!(code_page_for_locale(locale), cp, "{locale}");
        }
        // what the system says, made into a code page NotepadEX reads
        assert_eq!(supported_ansi(65001), 1252);
        assert_eq!(supported_ansi(28591), 1252);
        assert_eq!(supported_ansi(28599), 1254);
        assert_eq!(supported_ansi(1251), 1251);
        assert_eq!(supported_ansi(12345), 1252);
    }
}
