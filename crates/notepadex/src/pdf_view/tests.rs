//! The PDF viewer without a window.

use super::change::By;
use super::content::{Field, FieldKind, NoteKind};
use super::*;

/// A one-page PDF with "Hello PDF" and a second line, built by hand.
pub fn sample() -> Vec<u8> {
    let content = b"BT /F1 24 Tf 72 720 Td (Hello PDF) Tj 0 -40 Td (Second line) Tj ET";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!(
            "<< /Length {} >>\nstream\n{}\nendstream",
            content.len(),
            String::from_utf8_lossy(content)
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    build(&objects)
}

/// A PDF file of `objects`, the first of which is its catalog.
pub fn build(objects: &[String]) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{}\nendobj\n", i + 1, o).as_bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn stream(content: &str) -> String {
    format!(
        "<< /Length {} >>\nstream\n{content}\nendstream",
        content.len()
    )
}

/// Three pages (the last one turned) with contents, links and a form.
pub fn report() -> Vec<u8> {
    let page = |contents: usize, more: &str| {
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {contents} 0 R \
             /Resources << /Font << /F1 9 0 R >> >> {more} >>"
        )
    };
    build(&[
        // 1
        "<< /Type /Catalog /Pages 2 0 R /Outlines 10 0 R /PageMode /UseOutlines \
         /Dests << /end [5 0 R /XYZ 0 700 null] >> \
         /AcroForm << /Fields [16 0 R 17 0 R 18 0 R 21 0 R 22 0 R] /DA (/Helv 0 Tf 0 0 1 rg) >> >>"
            .into(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>".into(),
        page(6, "/Annots [14 0 R 15 0 R]"),
        page(7, "/Annots 23 0 R"),
        page(8, "/Rotate 90"),
        // 6
        stream(
            "BT /F1 24 Tf 72 720 Td (Quarterly report) Tj /F1 12 Tf 0 -40 Td \
             (Sales went up in every region this quarter.) Tj 0 -18 Td \
             (The details are on the last page.) Tj 0 -18 Td (See example.com for more.) Tj ET",
        ),
        stream(
            "BT /F1 18 Tf 72 720 Td (Order form) Tj /F1 12 Tf 0 -50 Td (Name) Tj \
             0 -40 Td (Gift wrap) Tj 0 -40 Td (Size) Tj 0 -40 Td (Country) Tj \
             0 -40 Td (Notes) Tj ET",
        ),
        stream("BT /F1 24 Tf 72 700 Td (Details) Tj ET"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        // 10: the contents
        "<< /Type /Outlines /First 11 0 R /Last 13 0 R /Count 2 >>".into(),
        "<< /Title (Summary) /Parent 10 0 R /Next 13 0 R /First 12 0 R /Last 12 0 R /Count -1 \
         /Dest [3 0 R /Fit] >>"
            .into(),
        "<< /Title <FEFF010C00ED0073006C0061> /Parent 11 0 R /Dest [4 0 R /FitH 720] >>".into(),
        "<< /Title (Details) /Parent 10 0 R /Prev 11 0 R /A << /S /GoTo /D /end >> >>".into(),
        // 14: links
        "<< /Type /Annot /Subtype /Link /Rect [72 655 260 675] /A << /S /GoTo /D /end >> >>".into(),
        "<< /Type /Annot /Subtype /Link /Rect [72 637 230 655] \
         /A << /S /URI /URI (https://example.com/more) >> >>"
            .into(),
        // 16: fields
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /TU (Your name) \
         /Rect [160 660 400 682] /MK << /BC [0 0 0] >> >>"
            .into(),
        "<< /Type /Annot /Subtype /Widget /FT /Btn /T (wrap) /Rect [160 625 176 641] \
         /MK << /BC [0 0 0] >> /AS /Off >>"
            .into(),
        // radio buttons
        "<< /FT /Btn /Ff 49152 /T (size) /Kids [19 0 R 20 0 R] >>".into(),
        "<< /Type /Annot /Subtype /Widget /Parent 18 0 R /Rect [160 585 176 601] /AS /Off \
         /MK << /BC [0 0 0] >> /AP << /N << /Small 24 0 R /Off 25 0 R >> >> >>"
            .into(),
        "<< /Type /Annot /Subtype /Widget /Parent 18 0 R /Rect [200 585 216 601] /AS /Off \
         /MK << /BC [0 0 0] >> /AP << /N << /Large 24 0 R /Off 25 0 R >> >> >>"
            .into(),
        "<< /Type /Annot /Subtype /Widget /FT /Ch /Ff 131072 /T (country) \
         /Opt [[(sk) (Slovakia)] [(cz) (Czechia)] (at)] /Rect [160 540 400 562] \
         /MK << /BC [0 0 0] >> >>"
            .into(),
        "<< /Type /Annot /Subtype /Widget /FT /Tx /Ff 4096 /T (notes) \
         /Rect [160 440 400 522] /MK << /BC [0 0 0] /BG [1 1 0.9] >> >>"
            .into(),
        "[16 0 R 17 0 R 19 0 R 20 0 R 21 0 R 22 0 R]".into(),
        "<< /Type /XObject /Subtype /Form /BBox [0 0 16 16] /Length 41 >>\nstream\n\
         0 G 1 1 14 14 re S 0 g 4 4 8 8 re f      \nendstream"
            .into(),
        "<< /Type /XObject /Subtype /Form /BBox [0 0 16 16] /Length 18 >>\nstream\n\
         0 G 1 1 14 14 re S\nendstream"
            .into(),
    ])
}

/// So many pages, each with its number in large type; every fifth lies on
/// its side.
pub fn book(pages: usize) -> Vec<u8> {
    let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", 4 + 2 * i)).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {pages} >>",
            kids.join(" ")
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    for i in 0..pages {
        let size = if i % 5 == 4 { "792 612" } else { "612 792" };
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {size}] /Contents {} 0 R \
             /Resources << /Font << /F1 3 0 R >> >> >>",
            5 + 2 * i
        ));
        objects.push(stream(&format!(
            "BT /F1 200 Tf 150 300 Td ({}) Tj ET",
            i + 1
        )));
    }
    build(&objects)
}

/// How many small pictures of pages there are, of all tabs.
pub fn small_pictures(app: &App) -> usize {
    app.pdfs.views.values().map(|v| v.thumbs.count()).sum()
}

#[test]
fn pdf_by_name() {
    assert!(is_pdf(Path::new("a.PDF")));
    assert!(is_pdf(Path::new("dir/manual.pdf")));
    assert!(!is_pdf(Path::new("a.txt")));
    assert!(!is_pdf(Path::new("pdf")));
}

#[test]
fn opens_renders_and_reads_text() {
    let doc = Doc::open(sample()).unwrap();
    assert_eq!(doc.sizes, vec![(612.0, 792.0)]);
    assert_eq!(doc.version, "1.4");
    let img = doc.page(0, 0.5).unwrap();
    assert_eq!(img.resolution(), [306, 396]);
    // white paper, some dark text
    assert!(img.pixels().iter().any(|p| p.r() < 100));
    assert!(img.pixels().iter().filter(|p| p.r() > 250).count() > img.pixels().len() / 2);
    let text = doc.text(0);
    assert_eq!(text.text(0, text.glyphs.len()), "Hello PDF\nSecond line");
    // "Hello" sits 72 points from the top of the page's text, 72 in
    let h = &text.glyphs[0];
    assert!((h.rect.left() - 72.0).abs() < 1.0, "{:?}", h.rect);
    // most of it above the baseline
    assert!(
        h.rect.top() < 60.0 && h.rect.bottom() > 72.0,
        "{:?}",
        h.rect
    );
    assert!(h.rect.bottom() < 78.0, "{:?}", h.rect);
    assert_eq!(text.find("pdf"), vec![(6, 9)]);
    assert_eq!(text.find("line"), vec![(16, 20)]);
    // the pointer over "PDF" picks its glyphs
    let p = text.glyphs[6].rect.center();
    assert_eq!(text.hit(p).map(|h| h.0), Some(6));
    assert!(Doc::open(b"not a pdf".to_vec()).is_err());
}

#[test]
fn zooms() {
    assert_eq!(zoom_step(1.0, true), 1.1);
    assert_eq!(zoom_step(1.0, false), 0.9);
    assert_eq!(zoom_step(8.0, true), 8.0);
    let area = vec2(1200.0, 800.0);
    // a portrait page: its width, but not past 125%
    let z = resolve_zoom(Zoom::Auto, 612.0, 792.0, area);
    assert!((z - 1.25).abs() < 1e-3, "{z}");
    let w = resolve_zoom(Zoom::Width, 612.0, 792.0, area);
    assert!((w * 612.0 * POINTS - (1200.0 - 2.0 * GAP)).abs() < 1.0);
    let p = resolve_zoom(Zoom::Page, 612.0, 792.0, area);
    assert!((p * 792.0 * POINTS - (800.0 - 2.0 * GAP)).abs() < 1.0);
    assert_eq!(resolve_zoom(Zoom::Scale(2.0), 612.0, 792.0, area), 2.0);
}

#[test]
fn pdf_strings() {
    assert_eq!(content::pdf_string(b"Plain"), "Plain");
    assert_eq!(content::pdf_string(&[0xFE, 0xFF, 0, b'H', 0, b'i']), "Hi");
}

fn pdf(d: &Doc) -> hayro::hayro_syntax::Pdf {
    hayro::hayro_syntax::Pdf::new(d.data.to_vec()).unwrap()
}

fn by() -> By {
    By {
        author: "Jana Nováková".into(),
        date: change::pdf_date(1_798_106_400),
    }
}

/// The file after a change, read again.
fn after(d: &Doc, added: Result<String, String>) -> Doc {
    let added = added.unwrap();
    assert!(added.is_ascii());
    let new = d.with(added.as_bytes()).unwrap();
    keep_file(&new.data);
    new
}

/// For a look with other readers: into the folder `NOTEPADEX_SHOTS`.
fn keep_file(bytes: &[u8]) {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    if let Some(dir) = std::env::var_os("NOTEPADEX_SHOTS") {
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::fs::write(Path::new(&dir).join(format!("change-{n:02}.pdf")), bytes).unwrap();
    }
}

fn on(d: &Doc, page: usize) -> Extras {
    d.extras(page)
}

#[test]
fn contents_and_links() {
    let d = Doc::open(report()).unwrap();
    assert!(d.wants_outline);
    let titles: Vec<(&str, usize)> = d
        .outline
        .iter()
        .map(|e| (e.title.as_str(), e.depth))
        .collect();
    assert_eq!(titles, [("Summary", 0), ("Čísla", 1), ("Details", 0)]);
    assert!(d.outline[0].parent && !d.outline[0].open);
    let place = |page, y| Some(Goal::Place(content::Place { page, y }));
    assert_eq!(d.outline[0].goal, place(0, None));
    assert_eq!(d.outline[1].goal, place(1, Some(72.0)));
    // the last page is turned: its left edge is on top
    assert_eq!(d.outline[2].goal, place(2, Some(0.0)));
    let links = on(&d, 0).links;
    assert_eq!(links.len(), 2);
    assert_eq!(Some(links[0].goal.clone()), place(2, Some(0.0)));
    assert_eq!(links[1].goal, Goal::Url("https://example.com/more".into()));
    let r = links[0].rects[0];
    assert!(
        (r.left() - 72.0).abs() < 0.1 && (r.top() - 117.0).abs() < 0.1,
        "{r:?}"
    );
}

#[test]
fn only_web_and_mail_addresses_open() {
    let url = content::url;
    assert_eq!(url("https://a.b/c", ""), Some("https://a.b/c".into()));
    assert_eq!(url("mailto:a@b.c", ""), Some("mailto:a@b.c".into()));
    assert_eq!(url("www.a.b", ""), Some("https://www.a.b".into()));
    assert_eq!(url("x.html", "http://a/"), Some("http://a/x.html".into()));
    for bad in [
        "file:///etc/passwd",
        "javascript:1",
        "calc.exe",
        "C:\\a.exe",
        "ms-word:x",
        "",
    ] {
        assert_eq!(url(bad, ""), None, "{bad}");
    }
    assert_eq!(url("a", "file:///"), None);
}

#[test]
fn marks_and_comments() {
    let d = Doc::open(report()).unwrap();
    let text = d.text(0);
    let (s, e) = text.find("every region")[0];
    let lines = text.lines(s, e);
    assert_eq!(lines.len(), 1);
    let (colour, words) = (review::COLOURS[0].1, "Naozaj? (všetky)");
    let places = [(0, lines.clone())];
    let added = change::mark(&pdf(&d), Markup::Highlight, &places, colour, words, &by());
    let d = after(&d, added);
    let n = on(&d, 0).notes[0].clone();
    assert_eq!(n.kind, NoteKind::Mark(Markup::Highlight));
    assert_eq!(
        (n.text.as_str(), n.author.as_str()),
        (words, "Jana Nováková")
    );
    assert_eq!(n.date, "2026-12-24 10:00");
    assert!(n.drawn);
    assert!((n.quads[0].min - lines[0].min).length() < 0.1);
    // the links are still there
    assert_eq!(on(&d, 0).links.len(), 2);
    // yellow behind the text, which stays black
    let img = d.page(0, 2.0).unwrap();
    let at = |r: Rect| {
        let [w, _] = img.resolution();
        let mut px = Vec::new();
        for y in (r.top() * 2.0) as usize..(r.bottom() * 2.0) as usize {
            for x in (r.left() * 2.0) as usize..(r.right() * 2.0) as usize {
                px.push(img.pixels()[y * w + x]);
            }
        }
        px
    };
    let px = at(lines[0].shrink(1.0));
    assert!(px.iter().filter(|p| p.r() > 240 && p.b() < 90).count() > px.len() / 2);
    assert!(px.iter().any(|p| p.r() < 60 && p.g() < 60));

    // an answer, another colour, other words
    let d = after(&d, change::reply(&pdf(&d), &n, "Yes", &by()));
    let notes = on(&d, 0).notes;
    assert_eq!(notes[1].reply_to, n.id);
    let green = review::COLOURS[1].1;
    let d = after(
        &d,
        change::change(&pdf(&d), &n, Some("ok"), Some(green), &by()),
    );
    let changed = on(&d, 0).notes[0].clone();
    assert_eq!(changed.text, "ok");
    assert!((changed.colour.unwrap()[0] - green[0]).abs() < 0.01);
    assert_eq!(changed.quads.len(), 1);

    // a comment on the turned page, near its corner
    let at = pos2(3.0, 300.0);
    let d = after(&d, change::comment(&pdf(&d), 2, at, colour, "here", &by()));
    let sign = on(&d, 2).notes[0].clone();
    assert_eq!(sign.kind, NoteKind::Text);
    assert!(sign.rect.contains(pos2(10.0, 300.0)) && sign.rect.left() >= -0.1);

    let ids: Vec<_> = on(&d, 0).notes.iter().filter_map(|n| n.id).collect();
    let d = after(&d, change::remove(&pdf(&d), 0, &ids));
    assert!(on(&d, 0).notes.is_empty());
    assert_eq!(on(&d, 0).links.len(), 2);
    assert_eq!(on(&d, 2).notes.len(), 1);
}

#[test]
fn fills_in_forms() {
    let mut d = Doc::open(report()).unwrap();
    let field = |d: &Doc, label: &str| {
        let all = on(d, 1).fields;
        all.into_iter().find(|f| f.label == label).unwrap()
    };
    let fields = on(&d, 1).fields;
    let labels: Vec<&str> = fields.iter().map(|f| f.label.as_str()).collect();
    assert_eq!(
        labels,
        ["Your name", "wrap", "size", "size", "country", "notes"]
    );
    let mut fill = |label: &str, value: &str| {
        let f = field(&d, label);
        d = after(&d, change::fill(&pdf(&d), &f, &[value.to_string()]));
        field(&d, label)
    };
    assert_eq!(
        fill("Your name", "Ľudmila Čierna").value(),
        "Ľudmila Čierna"
    );
    assert!(fill("wrap", "Yes").is_on());
    assert_eq!(fill("country", "cz").value(), "cz");
    fill(
        "notes",
        "Please ring twice, the bell is broken.\nThank you!",
    );
    fill("size", "Large");
    let on_off: Vec<bool> = on(&d, 1).fields[2..4].iter().map(Field::is_on).collect();
    assert_eq!(on_off, [false, true]);
    // the values are on the page; the choice by its name
    let text = d.text(1);
    let text = text.text(0, text.glyphs.len());
    assert!(
        text.contains("Czechia") && text.contains("Please ring"),
        "{text}"
    );
    match &on(&d, 1).fields[4].kind {
        FieldKind::Choice { options, combo, .. } => {
            assert!(*combo);
            assert_eq!(options[2], ("at".to_string(), "at".to_string()));
        }
        k => panic!("{k:?}"),
    }
}

#[test]
fn files_with_cross_reference_streams() {
    // the same file with its table as a stream
    let plain = sample();
    let end = memchr::memmem::find(&plain, b"xref\n").unwrap();
    let mut out = plain[..end].to_vec();
    let mut hex = String::from("0000000000FFFF");
    for n in 1..=5 {
        let at = memchr::memmem::find(&plain, format!("{n} 0 obj").as_bytes()).unwrap();
        hex.push_str(&format!("01{at:08X}0000"));
    }
    hex.push_str(&format!("01{end:08X}0000>"));
    out.extend(
        format!(
            "6 0 obj\n<< /Type /XRef /Size 7 /W [1 4 2] /Root 1 0 R /ID [<00FF> <00FF>] \
             /Filter /ASCIIHexDecode /Length {} >>\nstream\n{hex}\nendstream\nendobj\n\
             startxref\n{end}\n%%EOF",
            hex.len()
        )
        .as_bytes(),
    );
    let d = Doc::open(out).unwrap();
    let c = review::COLOURS[2].1;
    let added = change::comment(&pdf(&d), 0, pos2(100.0, 100.0), c, "x", &by()).unwrap();
    assert!(added.contains("/XRef") && !added.contains("trailer"));
    let d = after(&d, Ok(added));
    let d = after(
        &d,
        change::comment(&pdf(&d), 0, pos2(200.0, 100.0), c, "y", &by()),
    );
    let words: Vec<String> = on(&d, 0).notes.into_iter().map(|n| n.text).collect();
    assert_eq!(words, ["x", "y"]);
}

#[test]
fn encrypted_files_are_left_alone() {
    let mut b = String::from_utf8(sample()).unwrap();
    b = b.replace("/Root 1 0 R", "/Root 1 0 R /Encrypt 9 0 R");
    if let Ok(d) = Doc::open(b.into_bytes()) {
        let c = review::COLOURS[0].1;
        assert!(change::comment(&pdf(&d), 0, pos2(1.0, 1.0), c, "", &by()).is_err());
    }
}

/// A page kept in an object stream and found through a cross-reference
/// stream, as PDF 1.5 and later programs write it.
fn packed() -> Vec<u8> {
    let parts = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >> >>",
    ];
    let (mut head, mut body) = (String::new(), String::new());
    for (i, p) in parts.iter().enumerate() {
        head += &format!("{} {} ", i + 1, body.len());
        body += p;
        body.push(' ');
    }
    let mut out = String::from("%PDF-1.5\n");
    let stream = out.len();
    out += &format!(
        "4 0 obj\n<< /Type /ObjStm /N 3 /First {} /Length {} >>\nstream\n{head}{body}\nendstream\nendobj\n",
        head.len(),
        head.len() + body.len()
    );
    let table = out.len();
    let mut rows = String::from("00000000FF");
    for i in 0..3 {
        rows += &format!("02000004{i:02X}");
    }
    rows += &format!("01{stream:06X}00");
    rows += &format!("01{table:06X}00");
    out += &format!(
        "5 0 obj\n<< /Type /XRef /Size 6 /W [1 3 1] /Root 1 0 R /Filter /ASCIIHexDecode /Length {} >>\nstream\n{rows}>\nendstream\nendobj\nstartxref\n{table}\n%%EOF\n",
        rows.len() + 1
    );
    out.into_bytes()
}

#[test]
fn comments_on_a_packed_page() {
    let d = Doc::open(packed()).unwrap();
    let colour = review::COLOURS[0].1;
    let added = change::comment(&pdf(&d), 0, pos2(100.0, 100.0), colour, "first", &by());
    assert!(added.as_ref().unwrap().contains("/XRef"));
    let d = after(&d, added);
    // and once more, on top of the first change
    let added = change::comment(&pdf(&d), 0, pos2(100.0, 300.0), colour, "second", &by());
    let d = after(&d, added);
    let words: Vec<_> = on(&d, 0).notes.into_iter().map(|n| n.text).collect();
    assert_eq!(words, ["first", "second"]);
}

#[test]
fn no_other_command_has_the_same_number() {
    let all = crate::app::palette_extras();
    for (label, id) in palette_entries() {
        let same: Vec<_> = all
            .iter()
            .filter(|e| e.action == crate::palette::Action::Command(id))
            .map(|e| e.label.as_str())
            .collect();
        assert_eq!(same, [label.as_str()]);
        assert!(handles(id) && !crate::scripts::handles(id));
    }
}

/// Reads a damaged file as the viewer does (src/damaged.rs); whether it
/// could be opened.
pub fn read_damaged(bytes: &[u8]) -> bool {
    let Ok(d) = Doc::open(bytes.to_vec()) else {
        return false;
    };
    for page in 0..d.sizes.len().min(3) {
        d.text(page);
        d.extras(page);
        d.page(page, 0.2);
    }
    true
}
