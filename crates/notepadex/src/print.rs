//! File > Print: the document becomes a print-ready page that opens in the
//! system's browser with its print dialog, which offers every printer and
//! "Save as PDF" on each platform NotepadEX runs on.
//!
//! The page follows Preferences > Print: line numbers, the colour option
//! (WYSIWYG, Invert, Black on white, No background colour), the margins,
//! formfeed characters as page breaks, and the header and footer with their
//! fonts and variables ($(FULL_CURRENT_PATH), $(FILE_NAME),
//! $(CURRENT_PRINTING_PAGE), $(SHORT_DATE), ...). The header and footer are
//! page margin boxes, so they repeat on every printed page.

use egui::Color32;

/// A piece of a line: text, colour, italic, underline.
pub type Piece = (String, Color32, bool, bool);

/// Print > Color Options (Scintilla's print colour modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColourMode {
    /// SC_PRINT_NORMAL: as on screen, background included.
    Wysiwyg,
    /// SC_PRINT_INVERTLIGHT: the lightness of every colour inverted.
    Invert,
    /// SC_PRINT_BLACKONWHITE.
    BlackOnWhite,
    /// SC_PRINT_COLOURONWHITE: the colours, on white (Notepad++'s default).
    #[default]
    NoBackground,
}

/// The font of the header or of the footer.
#[derive(Debug, Clone, Default)]
pub struct Font {
    /// Empty for the default.
    pub name: String,
    /// Points; 0 for the default.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
}

/// What goes on the printed page.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub line_numbers: bool,
    /// Top, left, right and bottom margin in millimetres.
    pub margins_mm: [f32; 4],
    /// Left, middle and right part of the header and of the footer.
    pub header: [String; 3],
    pub footer: [String; 3],
    pub header_font: Font,
    pub footer_font: Font,
    pub tab_width: usize,
    pub colours: ColourMode,
    /// The editor's background and default text colour.
    pub bg: Color32,
    pub fg: Color32,
    /// A formfeed character (U+000C) starts a new page.
    pub formfeed_breaks: bool,
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// The values of the print variables.
#[derive(Debug, Clone, Default)]
pub struct Vars<'a> {
    pub full_path: &'a str,
    pub name: &'a str,
    pub dir: &'a str,
    pub short_date: &'a str,
    pub long_date: &'a str,
    pub time: &'a str,
}

/// The variable that becomes the number of each printed page.
pub const PAGE: &str = "$(CURRENT_PRINTING_PAGE)";

/// Replaces the Notepad++ print variables in a header or footer part.
/// $(CURRENT_PRINTING_PAGE) stays: each page fills it in.
pub fn expand(part: &str, v: &Vars) -> String {
    part.replace("$(FULL_CURRENT_PATH)", v.full_path)
        .replace("$(FILE_NAME)", v.name)
        .replace("$(CURRENT_DIRECTORY)", v.dir)
        .replace("$(SHORT_DATE)", v.short_date)
        .replace("$(LONG_DATE)", v.long_date)
        .replace("$(TIME)", v.time)
}

/// A header or footer part as a CSS `content` value, the page number
/// where $(CURRENT_PRINTING_PAGE) stands.
fn css_content(part: &str) -> String {
    let quote = |s: &str| {
        let mut q = String::from("\"");
        for c in s.chars() {
            match c {
                '"' => q.push_str("\\\""),
                '\\' => q.push_str("\\\\"),
                '\n' | '\r' => q.push(' '),
                '<' => q.push_str("\\3C "),
                _ => q.push(c),
            }
        }
        q.push('"');
        q
    };
    part.split(PAGE)
        .map(quote)
        .collect::<Vec<_>>()
        .join(" counter(page) ")
}

fn css_font(f: &Font) -> String {
    let mut css = String::new();
    if !f.name.is_empty() {
        css.push_str(&format!("font-family: \"{}\"; ", f.name.replace('"', "")));
    }
    css.push_str(&format!(
        "font-size: {}pt; ",
        if f.size > 0.0 { f.size } else { 8.0 }
    ));
    css.push_str(if f.bold {
        "font-weight: bold; "
    } else {
        "font-weight: normal; "
    });
    css.push_str(if f.italic {
        "font-style: italic; "
    } else {
        "font-style: normal; "
    });
    css
}

/// HSL lightness turned around, hue and saturation kept.
fn invert_light(c: Color32) -> Color32 {
    let [r, g, b] = [c.r(), c.g(), c.b()].map(|v| f32::from(v) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        let v = ((1.0 - l) * 255.0).round() as u8;
        return Color32::from_rgb(v, v, v);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } / 6.0;
    let l = 1.0 - l;
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue = |mut t: f32| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v * 255.0).round() as u8
    };
    Color32::from_rgb(hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0))
}

fn hex(c: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

/// Lines of plain text, each one piece in `fg`.
pub fn plain_lines(text: &str, fg: Color32) -> Vec<Vec<Piece>> {
    text.split('\n')
        .map(|l| {
            let l = l.strip_suffix('\r').unwrap_or(l);
            vec![(l.to_string(), fg, false, false)]
        })
        .collect()
}

/// The print page for `lines` titled `title`.
pub fn page(title: &str, lines: &[Vec<Piece>], o: &Options) -> String {
    let [top, left, right, bottom] = o.margins_mm;
    let colour = |c: Color32| match o.colours {
        ColourMode::Wysiwyg | ColourMode::NoBackground => c,
        ColourMode::Invert => invert_light(c),
        ColourMode::BlackOnWhite => Color32::BLACK,
    };
    let bg = match o.colours {
        ColourMode::Wysiwyg => o.bg,
        ColourMode::Invert => invert_light(o.bg),
        _ => Color32::WHITE,
    };
    let number_colour = match o.colours {
        ColourMode::BlackOnWhite => Color32::BLACK,
        _ => Color32::from_rgb(0x80, 0x80, 0x80),
    };
    let boxes = |parts: &[String; 3], edge: &str, font: &Font| -> String {
        let mut css = String::new();
        for (part, side) in parts.iter().zip(["left", "center", "right"]) {
            if part.is_empty() {
                continue;
            }
            css.push_str(&format!(
                "  @{edge}-{side} {{ content: {}; {}color: #404040; }}\n",
                css_content(part),
                css_font(font)
            ));
        }
        css
    };
    let digits = lines.len().max(1).to_string().len();
    let mut body = String::from("<pre>");
    for (i, line) in lines.iter().enumerate() {
        if o.line_numbers {
            body.push_str(&format!("<span class=\"n\">{:>digits$}</span>", i + 1));
        }
        for (text, c, italic, underline) in line {
            let mut style = format!("color:{}", hex(colour(*c)));
            if *italic {
                style.push_str(";font-style:italic");
            }
            if *underline {
                style.push_str(";text-decoration:underline");
            }
            let mut pieces = text.split('\u{c}').peekable();
            while let Some(p) = pieces.next() {
                if !p.is_empty() {
                    body.push_str(&format!("<span style=\"{style}\">{}</span>", escape(p)));
                }
                if pieces.peek().is_some() {
                    if o.formfeed_breaks {
                        body.push_str("</pre><pre class=\"ff\">");
                    } else {
                        body.push_str(&format!("<span style=\"{style}\">FF</span>"));
                    }
                }
            }
        }
        body.push('\n');
    }
    body.push_str("</pre>");
    format!(
        r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>{title}</title>
<style>
@page {{
  margin: {top}mm {right}mm {bottom}mm {left}mm;
{header}{footer}}}
html, body {{ background: {bg}; }}
body {{ margin: 0; font: 9pt Consolas, "DejaVu Sans Mono", Menlo, monospace; color: {fg}; -webkit-print-color-adjust: exact; print-color-adjust: exact; }}
pre {{ margin: 0; white-space: pre-wrap; word-wrap: break-word; tab-size: {tab}; font: inherit; }}
pre.ff {{ break-before: page; }}
.n {{ color: {num}; margin-right: 1.5ch; }}
</style></head>
<body onload="window.print()">
{body}
</body></html>
"#,
        title = escape(title),
        tab = o.tab_width.max(1),
        header = boxes(&o.header, "top", &o.header_font),
        footer = boxes(&o.footer, "bottom", &o.footer_font),
        bg = hex(bg),
        fg = hex(colour(o.fg)),
        num = hex(number_colour),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_escapes_and_numbers_lines() {
        let o = Options {
            line_numbers: true,
            margins_mm: [10.0, 15.0, 15.0, 10.0],
            header: ["$(FILE_NAME)".into(), String::new(), String::new()],
            tab_width: 4,
            ..Default::default()
        };
        let p = page("a<b>.txt", &plain_lines("x < y\r\nz", Color32::BLACK), &o);
        assert!(p.contains("<title>a&lt;b&gt;.txt</title>"));
        assert!(
            p.contains("<span class=\"n\">1</span><span style=\"color:#000000\">x &lt; y</span>\n")
        );
        assert!(p.contains("<span class=\"n\">2</span>"));
        assert!(p.contains("margin: 10mm 15mm 10mm 15mm"));
        assert!(p.contains("@top-left { content: \"$(FILE_NAME)\";"));
        let v = Vars {
            name: "a.txt",
            short_date: "1/2/2026",
            ..Default::default()
        };
        assert_eq!(
            expand("$(FILE_NAME) - $(SHORT_DATE)", &v),
            "a.txt - 1/2/2026"
        );
        let plain = page("t", &plain_lines("a", Color32::BLACK), &Options::default());
        assert!(!plain.contains("class=\"n\""));
        assert!(!plain.contains("@top-"));
    }

    #[test]
    fn page_numbers_fonts_and_formfeeds() {
        let o = Options {
            footer: [String::new(), format!("Page {PAGE}"), String::new()],
            footer_font: Font {
                name: "Arial".into(),
                size: 10.0,
                bold: true,
                italic: false,
            },
            formfeed_breaks: true,
            ..Default::default()
        };
        let p = page("t", &plain_lines("a\u{c}b", Color32::BLACK), &o);
        assert!(p.contains("@bottom-center { content: \"Page \" counter(page) \"\"; font-family: \"Arial\"; font-size: 10pt; font-weight: bold;"));
        assert!(p.contains("a</span></pre><pre class=\"ff\"><span"));
    }

    #[test]
    fn colour_modes() {
        let red = Color32::from_rgb(0xFF, 0, 0);
        let lines = vec![vec![("x".to_string(), red, false, false)]];
        let bw = Options {
            colours: ColourMode::BlackOnWhite,
            ..Default::default()
        };
        assert!(page("t", &lines, &bw).contains("color:#000000\">x"));
        let wys = Options {
            colours: ColourMode::Wysiwyg,
            bg: Color32::from_rgb(0x10, 0x20, 0x30),
            ..Default::default()
        };
        let p = page("t", &lines, &wys);
        assert!(p.contains("background: #102030") && p.contains("color:#FF0000"));
        assert_eq!(invert_light(Color32::WHITE), Color32::BLACK);
        assert_eq!(invert_light(red), red, "pure red keeps lightness 0.5");
        assert_eq!(
            invert_light(Color32::from_rgb(0, 0, 0x80)),
            Color32::from_rgb(0x7F, 0x7F, 0xFF)
        );
    }
}
