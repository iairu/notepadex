//! The plugins Notepad++ ships with, as entries of the Plugins menu:
//! MIME Tools (Base64, Quoted-printable, URL encoding, SAML), Converter
//! (ASCII ⇄ HEX and the Conversion Panel), NppExport (RTF and HTML),
//! HEX-Editor (crate::hex_view) and DSpellCheck (crate::spell, and
//! crate::grammar beside it). Pixel Cats (crate::pixel_cats) and Power Mode
//! Effects (crate::power_mode) are NotepadEX's own.

use crate::app::App;
use crate::scroll_menu::UiExt as _;
use base64::Engine;

pub const ID_FIRST: i32 = 22000;
pub const ID_LAST: i32 = 22099;
pub const ID_CONVERSION_PANEL: i32 = 22002;

/// (submenu, entries: (id, title)); a title of "-" is a separator.
pub const MENUS: &[(&str, &[(i32, &str)])] = &[
    (
        "Converter",
        &[
            (22000, "ASCII -> HEX"),
            (22001, "HEX -> ASCII"),
            (22002, "Conversion Panel"),
            (22003, "Edit Configuration File"),
            (0, "-"),
            (22004, "About"),
        ],
    ),
    (
        "DSpellCheck",
        &[
            (22040, "Spell Check Document Automatically"),
            (22041, "Next Misspelling"),
            (22042, "Previous Misspelling"),
            (22043, "Find All Misspellings and Select"),
            (22044, "Copy All Misspellings"),
            (0, "-"),
            (22045, "Manage Dictionaries..."),
            (22046, "Settings..."),
            (22047, "Reload Dictionaries"),
            (0, "-"),
            (22050, "Check Grammar and Style"),
            (22051, "Next Grammar or Style Issue"),
            (22052, "Previous Grammar or Style Issue"),
            (22053, "Grammar and Style Settings..."),
            (0, "-"),
            (22048, "About"),
        ],
    ),
    (crate::hex_view::TITLE, crate::hex_view::MENU),
    (
        "MIME Tools",
        &[
            (22010, "Base64 Encode"),
            (22011, "Base64 Encode with padding"),
            (22012, "Base64 Encode by line"),
            (22013, "Base64 Decode"),
            (22014, "Base64 Decode strict"),
            (22015, "Base64 Decode by line"),
            (0, "-"),
            (22016, "Quoted-printable Encode"),
            (22017, "Quoted-printable Decode"),
            (0, "-"),
            (22018, "Base64 URL Safe Encode"),
            (22019, "Base64 URL Safe Decode"),
            (0, "-"),
            (22020, "URL Encode"),
            (22021, "Full URL Encode"),
            (22022, "URL Decode"),
            (0, "-"),
            (22023, "SAML Decode"),
            (0, "-"),
            (22024, "About"),
        ],
    ),
    (
        "NppExport",
        &[
            (22030, "Export to RTF"),
            (22031, "Export to HTML"),
            (0, "-"),
            (22032, "Copy RTF to clipboard"),
            (22033, "Copy HTML to clipboard"),
            (22034, "Copy all formats to clipboard"),
            (0, "-"),
            (22035, "About"),
        ],
    ),
    (crate::pixel_cats::TITLE, crate::pixel_cats::MENU),
    (crate::power_mode::TITLE, crate::power_mode::MENU),
];

pub fn title(id: i32) -> Option<&'static str> {
    MENUS
        .iter()
        .flat_map(|(_, e)| e.iter())
        .find(|(i, _)| *i == id)
        .map(|(_, t)| *t)
}

/// Command palette entries, under the names of the menu:
/// "Plugins: DSpellCheck: Next Misspelling". HEX-Editor has its own
/// ([`crate::hex_view::palette_entries`]).
pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    let menus = MENUS.iter().filter(|(m, _)| *m != crate::hex_view::TITLE);
    menus.flat_map(|(menu, entries)| {
        entries
            .iter()
            .filter(|(id, _)| *id != 0)
            .map(move |(id, title)| (format!("Plugins: {menu}: {title}"), *id))
    })
}

/// The submenus, at the end of the Plugins menu.
pub fn menu(
    ui: &mut egui::Ui,
    spell: &crate::spell::State,
    shortcut: &dyn Fn(i32) -> Option<String>,
    checked: &dyn Fn(i32) -> bool,
    clicked: &mut Option<i32>,
) {
    for (name, entries) in MENUS {
        if *name == "DSpellCheck" {
            crate::spell::menu(spell, ui, entries, checked, shortcut, clicked);
            continue;
        }
        ui.scroll_menu_button(*name, |ui| {
            for (id, t) in *entries {
                if *t == "-" {
                    ui.separator();
                } else {
                    let text = if checked(*id) {
                        format!("✔ {t}")
                    } else {
                        t.to_string()
                    };
                    let mut button = egui::Button::new(text);
                    if let Some(s) = shortcut(*id) {
                        button = button.shortcut_text(s);
                    }
                    if ui.add(button).clicked() {
                        *clicked = Some(*id);
                    }
                }
            }
        });
    }
}

// ----- MIME Tools -------------------------------------------------------------

pub fn base64_encode(bytes: &[u8], pad: bool, url_safe: bool) -> String {
    use base64::engine::general_purpose::*;
    match (url_safe, pad) {
        (false, true) => STANDARD.encode(bytes),
        (false, false) => STANDARD_NO_PAD.encode(bytes),
        (true, true) => URL_SAFE.encode(bytes),
        (true, false) => URL_SAFE_NO_PAD.encode(bytes),
    }
}

/// Decodes Base64; `strict` refuses anything but the alphabet and
/// padding, else other characters (line breaks, spaces) are skipped.
pub fn base64_decode(text: &str, strict: bool, url_safe: bool) -> Option<Vec<u8>> {
    use base64::engine::{
        general_purpose::GeneralPurpose, DecodePaddingMode, GeneralPurposeConfig,
    };
    let alphabet = if url_safe {
        &base64::alphabet::URL_SAFE
    } else {
        &base64::alphabet::STANDARD
    };
    let config = GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(!strict);
    let engine = GeneralPurpose::new(alphabet, config);
    let clean: String = if strict {
        text.to_string()
    } else {
        text.chars()
            .filter(|c| c.is_ascii_alphanumeric() || "+/-_=".contains(*c))
            .collect()
    };
    let clean = clean.trim_end_matches('=');
    engine.decode(clean).ok()
}

pub fn qp_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut line = 0;
    for &b in bytes {
        let piece = match b {
            b'\n' => {
                out.push('\n');
                line = 0;
                continue;
            }
            b'\r' => {
                out.push('\r');
                continue;
            }
            b'=' => "=3D".to_string(),
            33..=126 | b' ' | b'\t' => (b as char).to_string(),
            _ => format!("={b:02X}"),
        };
        if line + piece.len() > 75 {
            out.push_str("=\r\n");
            line = 0;
        }
        line += piece.len();
        out.push_str(&piece);
    }
    out
}

pub fn qp_decode(text: &str) -> Vec<u8> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'=' {
            // a soft line break
            if b.get(i + 1) == Some(&b'\r') && b.get(i + 2) == Some(&b'\n') {
                i += 3;
                continue;
            }
            if b.get(i + 1) == Some(&b'\n') {
                i += 2;
                continue;
            }
            if let Some(h) = b
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
            {
                if let Ok(v) = u8::from_str_radix(h, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// URL Encode leaves the characters of a URL alone; Full URL Encode
/// encodes everything but the unreserved characters.
pub fn url_encode(text: &str, full: bool) -> String {
    let keep = |c: u8| {
        c.is_ascii_alphanumeric()
            || b"-_.~".contains(&c)
            || (!full && b":/?#[]@!$&'()*+,;=%".contains(&c))
    };
    let mut out = String::new();
    for &b in text.as_bytes() {
        if keep(b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn url_decode(text: &str) -> Vec<u8> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if let Some(v) = b
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    out
}

/// SAML Decode: URL decoding, Base64 and raw DEFLATE.
pub fn saml_decode(text: &str) -> Option<String> {
    let url = String::from_utf8_lossy(&url_decode(text.trim())).to_string();
    let raw = base64_decode(&url, false, false)?;
    let inflated = miniz_oxide::inflate::decompress_to_vec(&raw).unwrap_or(raw);
    Some(String::from_utf8_lossy(&inflated).to_string())
}

// ----- Converter ----------------------------------------------------------------

pub fn ascii_to_hex(text: &str) -> String {
    text.as_bytes().iter().map(|b| format!("{b:02X}")).collect()
}

pub fn hex_to_ascii(text: &str) -> Option<String> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !digits.len().is_multiple_of(2) {
        return None;
    }
    let bytes: Option<Vec<u8>> = digits
        .chunks(2)
        .map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
        .collect();
    Some(String::from_utf8_lossy(&bytes?).to_string())
}

/// The Conversion Panel: one value in ASCII, decimal, hex, binary and octal.
#[derive(Debug, Default)]
pub struct ConversionPanel {
    pub open: bool,
    pub value: Vec<u8>,
}

// ----- NppExport ----------------------------------------------------------------

/// The document's text with its colours, line by line: (text, colour,
/// italic, underline) pieces.
type Piece = (String, egui::Color32, bool, bool);

pub fn coloured_lines(app: &mut App) -> Vec<Vec<Piece>> {
    let index = app.active.min(app.tabs.len() - 1);
    let language = crate::lsp::language_of(app, index);
    let fg = app.settings.colors.fg;
    let theme = app.extensions.store.theme();
    let tab = &app.tabs[index];
    let n = tab.doc.len_lines();
    let runs = if let Some(name) = language.name.strip_prefix("udl:") {
        app.udl.lines(tab.id, name, &tab.doc, 0, n)
    } else {
        app.syntax.wait(language, &tab.doc);
        app.syntax
            .lines(tab.id, language, &tab.doc, theme, 0, n, &|_| 0..usize::MAX)
    };
    (0..n)
        .map(|l| {
            let chars: Vec<char> = tab
                .doc
                .line_text(l)
                .trim_end_matches(['\r', '\n'])
                .chars()
                .collect();
            let mut out: Vec<Piece> = Vec::new();
            let mut at = 0;
            let line_runs = runs.get(l).cloned().unwrap_or_default();
            for r in line_runs {
                let (a, b) = (r.start.min(chars.len()), r.end.min(chars.len()));
                if a > at {
                    out.push((chars[at..a].iter().collect(), fg, false, false));
                }
                if b > a {
                    out.push((
                        chars[a..b].iter().collect(),
                        r.paint.color,
                        r.paint.italic,
                        r.paint.underline,
                    ));
                }
                at = at.max(b);
            }
            if at < chars.len() {
                out.push((chars[at..].iter().collect(), fg, false, false));
            }
            out
        })
        .collect()
}

/// The text of coloured lines, lines ending in CRLF as the clipboard's
/// text does on Windows (LF elsewhere).
fn plain_text(lines: &[Vec<Piece>]) -> String {
    let eol = if cfg!(windows) { "\r\n" } else { "\n" };
    lines
        .iter()
        .map(|l| l.iter().map(|p| p.0.as_str()).collect::<String>())
        .collect::<Vec<_>>()
        .join(eol)
}

fn hex(c: egui::Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn to_html(lines: &[Vec<Piece>], bg: egui::Color32, fg: egui::Color32, font_pt: f32) -> String {
    let mut styles: Vec<(egui::Color32, bool, bool)> = Vec::new();
    let mut body = String::new();
    for (i, line) in lines.iter().enumerate() {
        for (text, c, it, un) in line {
            let key = (*c, *it, *un);
            let k = match styles.iter().position(|s| *s == key) {
                Some(k) => k,
                None => {
                    styles.push(key);
                    styles.len() - 1
                }
            };
            body.push_str(&format!(
                "<span class=\"sc{k}\">{}</span>",
                html_escape(text)
            ));
        }
        if i + 1 < lines.len() {
            body.push('\n');
        }
    }
    let mut css = format!(
        "span {{\n    font-family: 'Courier New';\n    font-size: {font_pt}pt;\n    color: {};\n}}\n",
        hex(fg)
    );
    for (k, (c, it, un)) in styles.iter().enumerate() {
        css.push_str(&format!(".sc{k} {{\n    color: {};\n", hex(*c)));
        if *it {
            css.push_str("    font-style: italic;\n");
        }
        if *un {
            css.push_str("    text-decoration: underline;\n");
        }
        css.push_str("}\n");
    }
    format!(
        "<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Transitional//EN\" \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd\">\n\
<html xmlns=\"http://www.w3.org/1999/xhtml\">\n<head>\n<meta http-equiv=\"Content-Type\" content=\"text/html; charset=UTF-8\" />\n\
<title>Exported from NotepadEX</title>\n<style type=\"text/css\">\n{css}</style>\n</head>\n<body>\n\
<div style=\"float: left; white-space: pre; line-height: 1; background: {};\">{body}</div></body>\n</html>\n",
        hex(bg)
    )
}

/// The document as one HTML fragment with its colours inline (no style
/// sheet): what the clipboard's HTML flavour holds, which a word
/// processor or a mail pastes as it is.
pub fn to_html_fragment(
    lines: &[Vec<Piece>],
    bg: egui::Color32,
    fg: egui::Color32,
    font_pt: f32,
) -> String {
    let mut body = String::new();
    for (i, line) in lines.iter().enumerate() {
        for (text, c, it, un) in line {
            let mut style = format!("color: {};", hex(*c));
            if *it {
                style.push_str(" font-style: italic;");
            }
            if *un {
                style.push_str(" text-decoration: underline;");
            }
            body.push_str(&format!(
                "<span style=\"{style}\">{}</span>",
                html_escape(text)
            ));
        }
        if i + 1 < lines.len() {
            body.push_str("<br>\r\n");
        }
    }
    format!(
        "<div style=\"font-family: 'Courier New', monospace; font-size: {font_pt}pt; \
color: {}; background: {}; white-space: pre;\">{body}</div>",
        hex(fg),
        hex(bg)
    )
}

/// An HTML fragment as a whole document (`text/html` of the clipboard
/// outside Windows).
#[cfg_attr(windows, allow(dead_code))]
pub fn html_document(fragment: &str) -> String {
    format!("<html><head><meta charset=\"utf-8\"></head><body>{fragment}</body></html>")
}

/// Windows' "HTML Format" (CF_HTML) of an HTML fragment: a header with the
/// byte offsets of the document and of the fragment in it.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn cf_html(fragment: &str) -> String {
    const HEADER: &str = "Version:0.9\r\nStartHTML:{0000000000}\r\nEndHTML:{1111111111}\r\n\
StartFragment:{2222222222}\r\nEndFragment:{3333333333}\r\n";
    let header_len = HEADER.len() - 4 * 2; // the braces go
    let before = "<html><head><meta charset=\"utf-8\"></head><body>\r\n<!--StartFragment-->";
    let after = "<!--EndFragment-->\r\n</body></html>";
    let start_html = header_len;
    let start_fragment = start_html + before.len();
    let end_fragment = start_fragment + fragment.len();
    let end_html = end_fragment + after.len();
    let header = HEADER
        .replace("{0000000000}", &format!("{start_html:010}"))
        .replace("{1111111111}", &format!("{end_html:010}"))
        .replace("{2222222222}", &format!("{start_fragment:010}"))
        .replace("{3333333333}", &format!("{end_fragment:010}"));
    format!("{header}{before}{fragment}{after}")
}

pub fn to_rtf(lines: &[Vec<Piece>], bg: egui::Color32, font_pt: f32) -> String {
    let mut colours: Vec<egui::Color32> = vec![bg];
    let mut body = String::new();
    for (i, line) in lines.iter().enumerate() {
        for (text, c, it, un) in line {
            let k = match colours.iter().position(|x| x == c) {
                Some(k) => k,
                None => {
                    colours.push(*c);
                    colours.len() - 1
                }
            };
            body.push_str(&format!("\\cf{}", k + 1));
            body.push_str(if *it { "\\i" } else { "\\i0" });
            body.push_str(if *un { "\\ul" } else { "\\ul0" });
            body.push(' ');
            for ch in text.chars() {
                match ch {
                    '\\' | '{' | '}' => {
                        body.push('\\');
                        body.push(ch);
                    }
                    '\t' => body.push_str("\\tab "),
                    c if (c as u32) < 128 => body.push(c),
                    c => {
                        let mut buf = [0u16; 2];
                        for u in c.encode_utf16(&mut buf) {
                            body.push_str(&format!("\\u{}?", *u as i16));
                        }
                    }
                }
            }
        }
        if i + 1 < lines.len() {
            body.push_str("\\par\n");
        }
    }
    let table: String = colours
        .iter()
        .map(|c| format!("\\red{}\\green{}\\blue{};", c.r(), c.g(), c.b()))
        .collect();
    format!(
        "{{\\rtf1\\ansi\\deff0\\deftab720{{\\fonttbl{{\\f0 Courier New;}}}}{{\\colortbl;{table}}}\n\\f0\\fs{}\\cb1\\highlight1 {body}}}\n",
        (font_pt * 2.0).round() as i32
    )
}

fn save_as(app: &mut App, ctx: &egui::Context, ext: &str, text: &str) {
    let stem = app
        .tab()
        .doc
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| app.tab().untitled.clone());
    let name = format!("{stem}.{ext}");
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = ctx;
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(&name)
            .add_filter(ext.to_uppercase(), &[ext])
            .save_file()
        {
            if let Err(e) = std::fs::write(&path, text) {
                app.dialogs
                    .message("NppExport", format!("Could not save the file.\n{e}"));
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        crate::platform::download(&name, text.as_bytes());
    }
}

// ----- the commands ----------------------------------------------------------------

/// Replaces the selection (or the whole text when nothing is selected)
/// with what `f` makes of it.
fn transform(app: &mut App, ctx: &egui::Context, what: &str, f: impl Fn(&str) -> Option<String>) {
    let doc = app.doc();
    let (a, b) = if doc.sel.is_empty() {
        (0, doc.len_chars())
    } else {
        (doc.sel.start(), doc.sel.end())
    };
    let text = doc.slice(a, b);
    match f(&text) {
        Some(out) => {
            doc.replace_range(a, b, &out);
            let end = a + out.chars().count();
            doc.select(a, end);
        }
        None => app
            .dialogs
            .message(what, "The text could not be converted."),
    }
    let _ = ctx;
}

fn by_line(text: &str, f: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut out = String::new();
    for piece in text.split_inclusive('\n') {
        let body = piece.trim_end_matches(['\r', '\n']);
        out.push_str(&f(body)?);
        out.push_str(&piece[body.len()..]);
    }
    Some(out)
}

/// The commands of the bundled plugins. False for any other command.
pub fn run(app: &mut App, ctx: &egui::Context, id: i32) -> bool {
    if crate::power_mode::run(app, id) {
        return true;
    }
    if !(ID_FIRST..=ID_LAST).contains(&id) {
        return false;
    }
    if crate::spell::run(app, ctx, id) || crate::grammar::run(app, ctx, id) {
        return true;
    }
    if crate::pixel_cats::run(app, id) {
        return true;
    }
    let lossy = |v: Vec<u8>| String::from_utf8_lossy(&v).to_string();
    match id {
        22000 => transform(app, ctx, "Converter", |t| Some(ascii_to_hex(t))),
        22001 => transform(app, ctx, "Converter", hex_to_ascii),
        22002 => {
            let doc = app.doc();
            let sel = doc.selected_text();
            app.conversion_panel.value = sel.into_bytes();
            app.conversion_panel.open = true;
        }
        22003 => {
            let name = "converter.ini";
            if crate::app::read_config(name).is_none() {
                let _ = crate::app::write_config(
                    name,
                    "[ascii2Hex]\ninsertSpace=0\nuppercase=1\nnbCharPerLine=0\n",
                );
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let path = crate::app::config_dir().join(name);
                app.open_path(&path);
            }
        }
        22004 => app.dialogs.message("Converter", "Converter for NotepadEX\nASCII <-> HEX and the Conversion Panel, as the Converter plugin of Notepad++."),
        22010 => transform(app, ctx, "MIME Tools", |t| Some(base64_encode(t.as_bytes(), false, false))),
        22011 => transform(app, ctx, "MIME Tools", |t| Some(base64_encode(t.as_bytes(), true, false))),
        22012 => transform(app, ctx, "MIME Tools", |t| by_line(t, |l| Some(base64_encode(l.as_bytes(), true, false)))),
        22013 => transform(app, ctx, "MIME Tools", |t| base64_decode(t, false, false).map(lossy)),
        22014 => transform(app, ctx, "MIME Tools", |t| base64_decode(t, true, false).map(lossy)),
        22015 => transform(app, ctx, "MIME Tools", |t| by_line(t, |l| base64_decode(l, false, false).map(lossy))),
        22016 => transform(app, ctx, "MIME Tools", |t| Some(qp_encode(t.as_bytes()))),
        22017 => transform(app, ctx, "MIME Tools", |t| Some(lossy(qp_decode(t)))),
        22018 => transform(app, ctx, "MIME Tools", |t| Some(base64_encode(t.as_bytes(), false, true))),
        22019 => transform(app, ctx, "MIME Tools", |t| base64_decode(t, false, true).map(lossy)),
        22020 => transform(app, ctx, "MIME Tools", |t| Some(url_encode(t, false))),
        22021 => transform(app, ctx, "MIME Tools", |t| Some(url_encode(t, true))),
        22022 => transform(app, ctx, "MIME Tools", |t| Some(lossy(url_decode(t)))),
        22023 => transform(app, ctx, "MIME Tools", saml_decode),
        22024 => app.dialogs.message("MIME Tools", "MIME Tools for NotepadEX\nBase64, Quoted-printable, URL encoding and SAML, as the MIME Tools plugin of Notepad++."),
        22030..=22034 => {
            let lines = coloured_lines(app);
            let c = app.settings.colors;
            let pt = (app.editor_text_size() * 0.75).round();
            match id {
                22030 => save_as(app, ctx, "rtf", &to_rtf(&lines, c.bg, pt)),
                22031 => save_as(app, ctx, "html", &to_html(&lines, c.bg, c.fg, pt)),
                // the clipboard gets the rich flavours, and the plain
                // text for programs that take no other
                _ => {
                    let text = plain_text(&lines);
                    let rtf = matches!(id, 22032 | 22034).then(|| to_rtf(&lines, c.bg, pt));
                    let html = matches!(id, 22033 | 22034)
                        .then(|| to_html_fragment(&lines, c.bg, c.fg, pt));
                    crate::platform::copy_formats(ctx, &text, rtf.as_deref(), html.as_deref());
                }
            }
        }
        22035 => app.dialogs.message("NppExport", "NppExport for NotepadEX\nExports the document with its colours to RTF and HTML."),
        _ => {}
    }
    true
}

/// The Conversion Panel window.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.conversion_panel.open {
        return;
    }
    let mut open = true;
    let mut insert: Option<String> = None;
    crate::os_window::simple(
        ctx,
        "conversion-panel",
        "Conversion Panel",
        420.0,
        &mut open,
        |ui| {
            let v = &mut app.conversion_panel.value;
            let number = v.iter().fold(0u128, |n, b| n.wrapping_shl(8) | *b as u128);
            let mut fields = [
                ("ASCII", String::from_utf8_lossy(v).to_string()),
                (
                    "Decimal",
                    if v.is_empty() {
                        String::new()
                    } else {
                        number.to_string()
                    },
                ),
                (
                    "Hexadecimal",
                    v.iter()
                        .map(|b| format!("{b:02X}"))
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                (
                    "Binary",
                    v.iter()
                        .map(|b| format!("{b:08b}"))
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                (
                    "Octal",
                    if v.is_empty() {
                        String::new()
                    } else {
                        format!("{number:o}")
                    },
                ),
            ];
            egui::Grid::new("conversion_grid")
                .num_columns(3)
                .show(ui, |ui| {
                    for (i, (label, text)) in fields.iter_mut().enumerate() {
                        ui.label(*label);
                        let resp = ui.add(
                            egui::TextEdit::singleline(text)
                                .desired_width(crate::narrow::field(ui.ctx(), 260.0)),
                        );
                        if resp.changed() {
                            let parsed: Option<Vec<u8>> = match i {
                                0 => Some(text.as_bytes().to_vec()),
                                1 => text.trim().parse::<u128>().ok().map(be_bytes),
                                2 => hex_to_ascii(text).map(|_| {
                                    let d: String = text.split_whitespace().collect();
                                    (0..d.len() / 2)
                                        .filter_map(|k| {
                                            u8::from_str_radix(&d[2 * k..2 * k + 2], 16).ok()
                                        })
                                        .collect()
                                }),
                                3 => text
                                    .split_whitespace()
                                    .map(|b| u8::from_str_radix(b, 2).ok())
                                    .collect(),
                                _ => u128::from_str_radix(text.trim(), 8).ok().map(be_bytes),
                            };
                            if let Some(p) = parsed {
                                *v = p;
                            }
                        }
                        if ui.button("Insert").clicked() {
                            insert = Some(text.clone());
                        }
                        ui.end_row();
                    }
                });
        },
    );
    if let Some(text) = insert {
        app.doc().insert(&text);
    }
    app.conversion_panel.open = open;
}

fn be_bytes(n: u128) -> Vec<u8> {
    let b = n.to_be_bytes();
    let first = b.iter().position(|x| *x != 0).unwrap_or(15);
    b[first..].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime() {
        assert_eq!(base64_encode(b"ab", true, false), "YWI=");
        assert_eq!(base64_encode(b"ab", false, false), "YWI");
        assert_eq!(base64_decode("YW\nI=", false, false).unwrap(), b"ab");
        assert!(base64_decode("YW I=", true, false).is_none());
        assert_eq!(base64_encode(&[0xfb, 0xff], false, true), "-_8");
        assert_eq!(qp_encode("a=é".as_bytes()), "a=3D=C3=A9");
        assert_eq!(qp_decode("a=3D=C3=A9=\r\nb"), "a=éb".as_bytes());
        assert_eq!(url_encode("a b/é", false), "a%20b/%C3%A9");
        assert_eq!(url_encode("a/b", true), "a%2Fb");
        assert_eq!(url_decode("a%20b+c"), b"a b c");
    }

    #[test]
    fn converter_and_export() {
        assert_eq!(ascii_to_hex("AB"), "4142");
        assert_eq!(hex_to_ascii("41 42").unwrap(), "AB");
        assert!(hex_to_ascii("4").is_none());
        let red = egui::Color32::RED;
        let lines = vec![vec![("<a>".to_string(), red, false, false)]];
        let html = to_html(&lines, egui::Color32::WHITE, egui::Color32::BLACK, 10.0);
        assert!(html.contains("<span class=\"sc0\">&lt;a&gt;</span>"));
        let rtf = to_rtf(
            &[vec![("{é}".to_string(), red, false, false)]],
            egui::Color32::WHITE,
            10.0,
        );
        assert!(rtf.contains("\\{\\u233?\\}"));
    }

    #[test]
    fn clipboard_html_offsets() {
        let red = egui::Color32::RED;
        let lines = vec![
            vec![("a<b".to_string(), red, true, false)],
            vec![("é".to_string(), red, false, false)],
        ];
        let frag = to_html_fragment(&lines, egui::Color32::WHITE, egui::Color32::BLACK, 10.0);
        assert!(
            frag.contains("<span style=\"color: #FF0000; font-style: italic;\">a&lt;b</span><br>")
        );
        assert_eq!(plain_text(&lines).replace("\r\n", "\n"), "a<b\né");
        let cf = cf_html(&frag);
        let num = |key: &str| -> usize {
            let at = cf.find(key).unwrap() + key.len();
            cf[at..at + 10].parse().unwrap()
        };
        // the offsets are bytes, and point where the header says
        assert!(cf[num("StartHTML:")..].starts_with("<html>"));
        assert_eq!(&cf[num("StartFragment:")..num("EndFragment:")], frag);
        assert_eq!(num("EndHTML:"), cf.len());
        assert!(cf[..num("StartHTML:")].ends_with("\r\n"));
    }
}
