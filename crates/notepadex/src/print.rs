//! File > Print: the document becomes a print-ready page that opens in the
//! system's browser with its print dialog, which offers every printer and
//! "Save as PDF" on each platform NotepadEX runs on.
//!
//! The page follows Preferences > Print where it can: line numbers, the
//! margins, and the header and footer with their variables ($(FULL_CURRENT_PATH),
//! $(FILE_NAME), $(SHORT_DATE), ...).

/// What goes on the printed page.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub line_numbers: bool,
    /// Top, left, right and bottom margin in millimetres.
    pub margins_mm: [f32; 4],
    /// Left, middle and right part of the header and of the footer.
    pub header: [String; 3],
    pub footer: [String; 3],
    pub tab_width: usize,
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

/// Replaces the Notepad++ print variables in a header or footer part.
pub fn expand(part: &str, full_path: &str, name: &str, date: &str, time: &str) -> String {
    part.replace("$(FULL_CURRENT_PATH)", full_path)
        .replace("$(FILE_NAME)", name)
        .replace("$(SHORT_DATE)", date)
        .replace("$(LONG_DATE)", date)
        .replace("$(TIME)", time)
        .replace("$(CURRENT_PRINTING_PAGE)", "")
}

/// The print page for `text` titled `title`.
pub fn page(title: &str, text: &str, o: &Options) -> String {
    let [top, left, right, bottom] = o.margins_mm;
    let row = |parts: &[String; 3], class: &str| -> String {
        if parts.iter().all(|p| p.is_empty()) {
            return String::new();
        }
        format!(
            "<div class=\"{class}\"><span>{}</span><span>{}</span><span>{}</span></div>",
            escape(&parts[0]),
            escape(&parts[1]),
            escape(&parts[2])
        )
    };
    let digits = text.lines().count().max(1).to_string().len();
    let mut body = String::new();
    for (i, line) in text.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if o.line_numbers {
            body.push_str(&format!("<span class=\"n\">{:>digits$}</span>", i + 1));
        }
        body.push_str(&escape(line));
        body.push('\n');
    }
    format!(
        r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>{title}</title>
<style>
@page {{ margin: {top}mm {right}mm {bottom}mm {left}mm; }}
body {{ margin: 0; font: 9pt Consolas, "DejaVu Sans Mono", Menlo, monospace; color: #000; }}
pre {{ margin: 0; white-space: pre-wrap; word-wrap: break-word; tab-size: {tab}; font: inherit; }}
.n {{ color: #808080; margin-right: 1.5ch; }}
.header, .footer {{ display: flex; justify-content: space-between; color: #404040; font-size: 8pt; }}
.header {{ border-bottom: 1px solid #c0c0c0; margin-bottom: 4mm; }}
.footer {{ border-top: 1px solid #c0c0c0; margin-top: 4mm; }}
</style></head>
<body onload="window.print()">
{header}<pre>{body}</pre>{footer}
</body></html>
"#,
        title = escape(title),
        tab = o.tab_width.max(1),
        header = row(&o.header, "header"),
        footer = row(&o.footer, "footer"),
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
        let p = page("a<b>.txt", "x < y\r\nz", &o);
        assert!(p.contains("<title>a&lt;b&gt;.txt</title>"));
        assert!(p.contains("<span class=\"n\">1</span>x &lt; y\n"));
        assert!(p.contains("<span class=\"n\">2</span>z\n"));
        assert!(p.contains("margin: 10mm 15mm 10mm 15mm"));
        assert!(
            p.contains("$(FILE_NAME)"),
            "variables are expanded by the caller"
        );
        assert_eq!(
            expand(
                "$(FILE_NAME) - $(SHORT_DATE)",
                "/x/a.txt",
                "a.txt",
                "1/2/2026",
                "10:00"
            ),
            "a.txt - 1/2/2026"
        );
        let plain = page("t", "a", &Options::default());
        assert!(!plain.contains("class=\"n\""));
        assert!(!plain.contains("class=\"header\""));
    }
}
