//! The PDF viewer without a window.

use super::change::By;
use super::content::{Field, FieldKind, NoteKind};
use super::draw::{Drawing, Shape};
use super::pages::{From, Order};
use super::paint::Paper;
use super::reader::{Change, Wanted};
use super::retext::{Line, NewLine};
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
    assert_eq!(zoom_step(MOST, true), MOST);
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
fn what_is_at_the_pointer_stays_there() {
    let sizes = [(612.0, 792.0), (792.0, 612.0), (612.0, 792.0)];
    let window = vec2(1000.0, 700.0);
    let still = vec2(420.0, 310.0);
    // a place on page 1 (PDF points), seen at `still`
    let (page, spot) = (1, vec2(300.0, 200.0));
    let seen = |zoom: f32| {
        let (places, content) = layout(&sizes, zoom, Spread::One);
        let middle = vec2(content.x.max(window.x) / 2.0, 0.0);
        let at = places[page].to_vec2() + middle + spot * POINTS * zoom;
        ((places, content), at - still)
    };
    let (old, scroll) = seen(2.0);
    for zoom in [1.8, 3.0, 20.0] {
        let (new, want) = seen(zoom);
        let (old, new) = ((&old.0[..], old.1), (&new.0[..], new.1));
        let got = kept(scroll, still, window, old, new, zoom / 2.0);
        assert!((got - want).length() < 0.1, "{zoom}: {got:?} {want:?}");
    }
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
        d.things(page);
        d.page(page, 0.2);
    }
    true
}

// ----- changing the pages themselves ----------------------------------------------

fn words(d: &Doc, page: usize) -> Vec<String> {
    let t = d.text(page);
    let all = t.text(0, t.glyphs.len());
    all.lines().map(|l| l.trim().to_string()).collect()
}

fn line(d: &Doc, page: usize, text: &str) -> (usize, Line) {
    let things = d.things(page);
    let found = things.lines.iter().position(|l| l.text == text);
    let i = found.unwrap_or_else(|| panic!("no {text:?} in {things:?}"));
    (i, things.lines[i].clone())
}

fn retyped(d: &Doc, page: usize, old: &str, new: &NewLine) -> Doc {
    let (which, _) = line(d, page, old);
    let change = Change::Line {
        page,
        which,
        old: old.into(),
        new: new.clone(),
    };
    after(d, d.change(change, &by()))
}

fn typed_as(text: &str) -> NewLine {
    NewLine {
        text: text.into(),
        by: egui::Vec2::ZERO,
        size: None,
        colour: None,
    }
}

#[test]
fn text_of_a_page_is_changed() {
    let d = Doc::open(report()).unwrap();
    let old = "Sales went up in every region this quarter.";
    let (_, was) = line(&d, 0, old);
    assert!(was.level && (was.size - 12.0).abs() < 0.01, "{was:?}");
    assert_eq!(was.style.name, "Helvetica");
    let new = "Sales went down in one region this quarter.";
    let d2 = retyped(&d, 0, old, &typed_as(new));
    let mut lines = words(&d, 0);
    assert_eq!(lines[1], old);
    lines[1] = new.into();
    assert_eq!(words(&d2, 0), lines);
    // what stays in the line moves along, and nothing else does
    let (_, now) = line(&d2, 0, new);
    assert_eq!(now.rect.left_top(), was.rect.left_top());
    assert!((now.rect.width() - was.rect.width()).abs() < 30.0);
    let below = "The details are on the last page.";
    assert_eq!(line(&d, 0, below).1, line(&d2, 0, below).1);
    // and once more, letters no font of the file has among them
    let d3 = retyped(&d2, 0, new, &typed_as("Ťažký žltý kôň – 5 €"));
    line(&d3, 0, "Ťažký žltý kôň – 5 €");
    // nothing left of it
    let d4 = retyped(&d3, 0, "Ťažký žltý kôň – 5 €", &typed_as(""));
    lines.remove(1);
    assert_eq!(words(&d4, 0), lines);
    assert_eq!(line(&d, 0, below).1, line(&d4, 0, below).1);
}

#[test]
fn blanks_that_are_underlined_do_not_part_a_line() {
    let show = |x: f32, text: &str| format!("BT /F1 12 Tf {x} 700 Td {text} TJ ET ");
    let content =
        show(72.0, "[(Agent)]") + &show(71.9, "[( ) -2500 ( )]") + &show(107.0, "[(Panel)]");
    let mut objects: Vec<String> = Vec::new();
    objects.push("<< /Type /Catalog /Pages 2 0 R >>".into());
    objects.push("<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into());
    objects.push(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>"
            .into(),
    );
    objects.push(stream(&content));
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
    let d = Doc::open(build(&objects)).unwrap();
    let texts: Vec<String> = d.things(0).lines.into_iter().map(|l| l.text).collect();
    assert_eq!(texts, ["Agent Panel"]);
}

#[test]
fn a_line_moves_and_gets_another_size_and_colour() {
    // the last page is turned
    for (page, old) in [(0, "The details are on the last page."), (2, "Details")] {
        let d = Doc::open(report()).unwrap();
        let (_, was) = line(&d, page, old);
        let mut new = typed_as(old);
        new.by = vec2(30.0, -12.5);
        let d2 = retyped(&d, page, old, &new);
        let (_, now) = line(&d2, page, old);
        let moved = now.rect.min - was.rect.min;
        assert!((moved - new.by).length() < 0.05, "{moved:?}");
        assert!((now.rect.size() - was.rect.size()).length() < 0.05);
        new.by = egui::Vec2::ZERO;
        new.size = Some(was.size * 1.5);
        new.colour = Some([1.0, 0.0, 0.0]);
        let d3 = retyped(&d2, page, old, &new);
        let (_, large) = line(&d3, page, old);
        assert!((large.size - was.size * 1.5).abs() < 0.05, "{large:?}");
        assert_eq!(large.colour, [1.0, 0.0, 0.0]);
        for (i, l) in d.things(page).lines.iter().enumerate() {
            if l.text != old {
                assert_eq!(*l, d3.things(page).lines[i]);
            }
        }
    }
}

/// Real files, for a look: PDFS=folder, OUT=folder.
#[test]
#[ignore = "needs files"]
fn real_files() {
    let out = std::env::var("OUT").unwrap();
    for f in std::fs::read_dir(std::env::var("PDFS").unwrap()).unwrap() {
        let path = f.unwrap().path();
        if !is_pdf(&path) {
            continue;
        }
        let d = Doc::open(std::fs::read(&path).unwrap()).unwrap();
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        for page in 0..d.sizes.len().min(3) {
            let began = std::time::Instant::now();
            let things = d.things(page);
            let took = began.elapsed();
            println!(
                "{name} {page}: {} lines, {} pictures, {took:?}; text has {}",
                things.lines.len(),
                things.pictures.len(),
                words(&d, page).len()
            );
            let (mut fine, mut bad) = (0, 0);
            let step = (things.lines.len() / 12).max(1);
            for (i, l) in things.lines.iter().enumerate().step_by(step) {
                let text = format!("{} (añž)", l.text.replacen('e', "ee", 1));
                let new = typed_as(&text);
                let change = Change::Line {
                    page,
                    which: i,
                    old: l.text.clone(),
                    new,
                };
                match d.change(change, &by()) {
                    Ok(added) => {
                        let d2 = d.with(added.as_bytes()).unwrap();
                        let now = d2.things(page);
                        let ok = now.lines.len() >= things.lines.len()
                            && now
                                .lines
                                .iter()
                                .any(|l| l.text.replace(' ', "") == text.replace(' ', ""));
                        if ok {
                            fine += 1;
                        } else {
                            bad += 1;
                            println!(
                                "   wrong: {:?} -> {:?}",
                                l.text,
                                now.lines.get(i).map(|l| &l.text)
                            );
                        }
                        if i == 0 || i == 4 * step {
                            let f = format!("{out}/{name}-{page}-{i}.pdf");
                            std::fs::write(f, &**d2.data).unwrap();
                        }
                    }
                    Err(e) => {
                        bad += 1;
                        println!("   {:?}: {e}", l.text);
                    }
                }
            }
            println!("   {fine} fine, {bad} bad");
        }
        let clean = d.extract(None).unwrap();
        std::fs::write(format!("{out}/{name}-clean.pdf"), clean).unwrap();
        let few = d.extract(Some(vec![0])).unwrap();
        std::fs::write(format!("{out}/{name}-first.pdf"), few).unwrap();
    }
}

// ----- drawings --------------------------------------------------------------------

fn drawing(shape: Shape) -> Drawing {
    let rect = Rect::from_min_max(pos2(100.0, 200.0), pos2(260.0, 260.0));
    Drawing {
        shape,
        strokes: match shape {
            Shape::Pen => vec![
                vec![pos2(100.0, 200.0), pos2(180.0, 260.0), pos2(260.0, 200.0)],
                vec![pos2(110.0, 210.0)],
            ],
            Shape::Line | Shape::Arrow => vec![vec![rect.min, rect.max]],
            _ => Vec::new(),
        },
        rect,
        colour: [0.8, 0.0, 0.0],
        fill: None,
        width: 2.0,
        size: 14.0,
        text: "First line\nand žltý".into(),
        opacity: 1.0,
    }
}

const SHAPES: [Shape; 6] = [
    Shape::Pen,
    Shape::Line,
    Shape::Arrow,
    Shape::Rectangle,
    Shape::Ellipse,
    Shape::Text,
];

/// Where the pixels are that differ, in points.
fn differs(a: &Doc, b: &Doc, page: usize) -> Rect {
    let (a, b) = (a.page(page, 1.0).unwrap(), b.page(page, 1.0).unwrap());
    let mut r = Rect::NOTHING;
    for (i, (p, q)) in a.pixels().iter().zip(b.pixels()).enumerate() {
        if p != q {
            let at = pos2(
                (i % a.resolution()[0]) as f32,
                (i / a.resolution()[0]) as f32,
            );
            r = r.union(Rect::from_min_size(at, vec2(1.0, 1.0)));
        }
    }
    r
}

#[test]
fn drawings_are_added_changed_and_read_back() {
    // (the last page is turned)
    for (page, shape) in [0, 2].iter().flat_map(|p| SHAPES.map(|s| (*p, s))) {
        let d = Doc::open(report()).unwrap();
        let want = drawing(shape);
        let draw = |d: &Doc, id, drawing: &Drawing| {
            let change = Change::Draw {
                page,
                id,
                drawing: drawing.clone(),
            };
            after(d, d.change(change, &by()))
        };
        let d2 = draw(&d, None, &want);
        let note = on(&d2, page).notes.pop().unwrap();
        assert!(note.drawn && note.kind == NoteKind::Other);
        let read = |d: &Doc| *on(d, page).notes.pop().unwrap().drawing.unwrap();
        let near = |a: Rect, b: Rect, by: f32| {
            let far = (a.min - b.min).abs().max((a.max - b.max).abs());
            assert!(far.max_elem() <= by, "{shape:?} on {page}: {a:?} {b:?}");
        };
        let got = read(&d2);
        assert_eq!(
            (got.shape, got.colour, got.width),
            (shape, want.colour, 2.0)
        );
        near(got.bounds(), want.bounds(), 0.01);
        if shape == Shape::Text {
            assert_eq!((&got.text, got.size), (&want.text, 14.0));
        }
        // it is where it should be
        near(differs(&d, &d2, page), want.bounds(), 4.0);

        // moved, larger, filled
        let id = note.id.map(|i| (i.obj_number, i.gen_number));
        let mut new = got.clone();
        new.move_by(vec2(50.0, 40.0));
        new.fit(Rect::from_min_size(new.bounds().min, vec2(200.0, 100.0)));
        new.fill = Some([0.0, 1.0, 0.0]);
        let d3 = draw(&d2, id, &new);
        near(read(&d3).bounds(), new.bounds(), 0.01);
        near(differs(&d, &d3, page), new.bounds(), 4.0);
        assert_eq!(on(&d3, page).notes.len(), on(&d2, page).notes.len());
    }
}

#[test]
fn pictures_are_added_and_moved() {
    for page in [0, 2] {
        let d = Doc::open(report()).unwrap();
        let mut pixels = Vec::new();
        for i in 0..64u8 {
            // red above, blue below, the right half see-through
            let alpha = if i % 8 < 4 { 255 } else { 0 };
            pixels.extend(if i < 32 {
                [255, 0, 0, alpha]
            } else {
                [0, 0, 255, alpha]
            });
        }
        let at = Rect::from_min_size(pos2(300.0, 300.0), vec2(100.0, 80.0));
        let picture = draw::Picture {
            size: [8, 8],
            data: draw::Pixels::Rgba(pixels),
        };
        let change = Change::Stamp { page, at, picture };
        let d2 = after(&d, d.change(change, &by()));
        let img = d2.page(page, 1.0).unwrap();
        let near = |p: Color32, q: [u8; 3]| (0..3).all(|i| p[i].abs_diff(q[i]) < 30);
        assert!(near(img[(320, 315)], [255, 0, 0]), "{:?}", img[(320, 315)]);
        assert!(near(img[(320, 365)], [0, 0, 255]), "{:?}", img[(320, 365)]);
        assert!(near(img[(385, 315)], [255; 3]));
        let note = on(&d2, page).notes.pop().unwrap();
        let mut new = *note.drawing.unwrap();
        assert_eq!(new.shape, Shape::Stamp);
        new.move_by(vec2(0.0, 100.0));
        let id = note.id.map(|i| (i.obj_number, i.gen_number));
        let change = Change::Draw {
            page,
            id,
            drawing: new,
        };
        let d3 = after(&d2, d2.change(change, &by()));
        let img = d3.page(page, 1.0).unwrap();
        assert!(near(img[(320, 315)], [255; 3]));
        assert!(near(img[(320, 415)], [255, 0, 0]));
    }
}

#[test]
fn a_picture_of_the_page_moves_and_goes() {
    let content = "q 100 0 0 50 200 600 cm /Im Do Q BT /F1 12 Tf 72 100 Td (Below) Tj ET";
    let file = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> /XObject << /Im 6 0 R >> >> >>"
            .into(),
        stream(content),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 \
         /ColorSpace /DeviceRGB /Filter /ASCIIHexDecode /Length 7 >>\nstream\n00FF00>\nendstream"
            .into(),
    ]);
    let d = Doc::open(file).unwrap();
    let old = Rect::from_min_size(pos2(200.0, 142.0), vec2(100.0, 50.0));
    assert_eq!(d.things(0).pictures, [old]);
    let put = |d: &Doc, old: Rect, to: Option<Rect>| {
        let change = Change::Picture {
            page: 0,
            which: 0,
            old,
            to,
        };
        after(d, d.change(change, &by()))
    };
    let to = Rect::from_min_size(pos2(50.0, 300.0), vec2(200.0, 60.0));
    let d2 = put(&d, old, Some(to));
    let now = d2.things(0).pictures[0];
    assert!((now.min - to.min).length() < 0.01 && (now.max - to.max).length() < 0.01);
    let img = d2.page(0, 1.0).unwrap();
    assert_eq!(img[(150, 330)], Color32::from_rgb(0, 255, 0));
    assert_eq!(img[(260, 160)], Color32::WHITE);
    let d3 = put(&d2, now, None);
    assert!(d3.things(0).pictures.is_empty());
    assert_eq!(words(&d3, 0), ["Below"]);
}

// ----- pages ------------------------------------------------------------------------

#[test]
fn pages_are_turned_and_put_in_order() {
    let d = Doc::open(book(12)).unwrap();
    let number = |d: &Doc, i: usize| words(d, i).concat();
    let first = number(&d, 0);
    let d2 = after(&d, d.change(Change::Turn(vec![0, 3], 90), &by()));
    assert_eq!(d2.sizes[0], (d.sizes[0].1, d.sizes[0].0));
    assert_eq!(d2.sizes[1], d.sizes[1]);
    assert_eq!(number(&d2, 0), first);

    let other = report();
    let order = Order {
        pages: vec![
            From::Here(3),
            From::Here(0),
            From::Blank(300.0, 200.0),
            From::Here(3),
            From::Other(2),
            From::Other(0),
        ],
        other: Some((other, String::new())),
    };
    let d3 = after(&d2, d2.change(Change::Order(order), &by()));
    assert_eq!(d3.sizes.len(), 6);
    let theirs = Doc::open(report()).unwrap();
    assert_eq!(number(&d3, 0), number(&d2, 3));
    assert_eq!(number(&d3, 1), first);
    assert_eq!(d3.sizes[2], (300.0, 200.0));
    assert_eq!(number(&d3, 2), "");
    assert_eq!(number(&d3, 3), number(&d2, 3));
    assert_eq!(words(&d3, 4), words(&theirs, 2));
    assert_eq!(words(&d3, 5), words(&theirs, 0));
    assert_eq!(d3.sizes[4], theirs.sizes[2]);
    // the twin of a page is a page of its own
    let d4 = after(&d3, d3.change(Change::Turn(vec![0], 90), &by()));
    assert_ne!(d4.sizes[0], d4.sizes[3]);
    let none = Order {
        pages: Vec::new(),
        other: None,
    };
    assert!(d.change(Change::Order(none), &by()).is_err());
}

#[test]
fn pages_are_cropped_as_they_are_shown() {
    // the last page is turned
    let d = Doc::open(report()).unwrap();
    let all = vec![0, 1, 2];
    let margins = [50.0, 60.0, 100.0, 200.0];
    let cropped = after(&d, d.change(Change::Crop(all.clone(), margins), &by()));
    for page in 0..3 {
        let (old, new) = (d.sizes[page], cropped.sizes[page]);
        let left = (old.0 - new.0 - 150.0, old.1 - new.1 - 260.0);
        assert!(left.0.abs() < 0.1 && left.1.abs() < 0.1, "{page}: {new:?}");
        // the text is where it was, less what was cut off beside it
        let (a, b) = (d.text(page), cropped.text(page));
        let (a, b) = (&a.glyphs[0], &b.glyphs[0]);
        assert_eq!(a.text, b.text);
        let by = a.rect.min - b.rect.min;
        assert!((by - vec2(50.0, 60.0)).length() < 0.1, "{page}: {by:?}");
    }
    // once more, and only one page
    let twice = Change::Crop(vec![1], [0.0, 10.0, 0.0, 0.0]);
    let twice = after(&cropped, cropped.change(twice, &by()));
    assert!((cropped.sizes[1].1 - twice.sizes[1].1 - 10.0).abs() < 0.1);
    assert_eq!(cropped.sizes[0], twice.sizes[0]);
    // what is left would be too small
    let much = Change::Crop(all.clone(), [600.0, 0.0, 600.0, 0.0]);
    assert!(twice.change(much, &by()).is_err());
    // all is still there
    let back = after(&twice, twice.change(Change::Uncrop(all.clone()), &by()));
    assert_eq!(back.sizes, d.sizes);
    for page in 0..3 {
        assert_eq!(words(&back, page), words(&d, page));
        assert!(!differs(&d, &back, page).is_positive());
    }
    assert!(d.change(Change::Uncrop(all), &by()).is_err());
}

#[test]
fn pages_with_a_file_of_their_own() {
    let d = Doc::open(report()).unwrap();
    let old = "Sales went up in every region this quarter.";
    let d = retyped(&d, 0, old, &typed_as("Sales are secret."));
    let holds = |d: &Doc, s: &str| memchr::memmem::find(&d.data, s.as_bytes()).is_some();
    // (it is still in what was there before)
    assert!(holds(&d, old));
    let clean = Doc::open(d.extract(None).unwrap()).unwrap();
    assert!(!holds(&clean, old));
    assert_eq!(clean.sizes, d.sizes);
    assert_eq!(clean.outline, d.outline);
    for page in 0..3 {
        assert_eq!(words(&clean, page), words(&d, page));
        assert_eq!(on(&clean, page).fields.len(), on(&d, page).fields.len());
        assert_eq!(on(&clean, page).links, on(&d, page).links);
        assert!(!differs(&d, &clean, page).is_positive());
    }
    // and it can be changed again
    retyped(
        &clean,
        0,
        "Sales are secret.",
        &typed_as("Sales are public."),
    );

    let two = Doc::open(d.extract(Some(vec![1, 0])).unwrap()).unwrap();
    assert_eq!(two.sizes, [d.sizes[1], d.sizes[0]]);
    assert_eq!(words(&two, 0), words(&d, 1));
    // the fields can still be filled in, the link to a page that is gone
    // leads nowhere
    let fields = on(&two, 0).fields;
    assert_eq!(fields.len(), on(&d, 1).fields.len());
    let name = fields.iter().find(|f| f.label == "Your name").unwrap();
    let fill = Change::Fill {
        field: Box::new(name.clone()),
        values: vec!["Jana".into()],
    };
    let filled = after(&two, two.change(fill, &by()));
    assert_eq!(on(&filled, 0).fields[0].value(), "Jana");
    assert_eq!(on(&two, 1).links.len(), 1);
}

#[test]
fn a_part_of_a_page_is_the_same_as_in_the_whole() {
    let d = Doc::open(report()).unwrap();
    for page in [0, 2] {
        let size = d.pixels(page, 3.0);
        let whole = d.draw(Wanted::whole(page, size)).unwrap();
        let [x, y, w, h] = [150usize, 100, 700, 300];
        let part = Wanted {
            part: [x, y, w, h].map(|n| n as u32),
            ..Wanted::whole(page, size)
        };
        let part = d.draw(part).unwrap();
        assert_eq!(part.resolution(), [w, h]);
        for (i, p) in part.pixels().iter().enumerate() {
            let q = whole[(x + i % w, y + i / w)];
            let near = (0..3).all(|k| p[k].abs_diff(q[k]) <= 3);
            assert!(near, "{page}: {i}: {p:?} {q:?}");
        }
        let dark = Wanted {
            paper: Paper::Dark,
            ..Wanted::whole(page, size)
        };
        let dark = d.draw(dark).unwrap();
        let [r, g, b] = Paper::Dark.colour();
        assert_eq!(dark[(0, 0)], Color32::from_rgb(r, g, b));
        assert!(dark.pixels().iter().any(|p| p.r() > 220));
    }
}

#[test]
fn jpeg_files_go_in_as_they_are() {
    let mut bytes = Vec::new();
    let img = image::RgbImage::from_pixel(20, 10, image::Rgb([200, 30, 30]));
    img.write_to(
        &mut std::io::Cursor::new(&mut bytes),
        image::ImageFormat::Jpeg,
    )
    .unwrap();
    assert_eq!(draw::jpeg(&bytes), Some(([20, 10], 3)));
    // one that is to be turned has to be read first
    let mut turned = bytes[..2].to_vec();
    turned.extend(b"\xFF\xE1\x00\x22Exif\0\0MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
    turned.extend(&bytes[2..]);
    assert_eq!(draw::jpeg(&turned), None);
    for n in 0..bytes.len().min(700) {
        draw::jpeg(&bytes[..n]);
        draw::jpeg(&turned[..n]);
    }
    let d = Doc::open(report()).unwrap();
    let change = Change::Stamp {
        page: 0,
        at: Rect::from_min_size(pos2(300.0, 300.0), vec2(100.0, 50.0)),
        picture: draw::Picture {
            size: [20, 10],
            data: draw::Pixels::Jpeg(3, bytes),
        },
    };
    let d2 = after(&d, d.change(change, &by()));
    let p = d2.page(0, 1.0).unwrap()[(350, 325)];
    assert!(p.r() > 180 && p.g() < 50, "{p:?}");
}

/// A file with the password "secret".
pub const LOCKED_FILE: &[u8] = include_bytes!("locked.pdf");

#[test]
fn a_file_with_a_password() {
    let open = |password| Doc::open_with(LOCKED_FILE.to_vec(), password);
    assert_eq!(open("").err().as_deref(), Some(reader::LOCKED));
    assert_eq!(open("Secret").err().as_deref(), Some(reader::LOCKED));
    let d = open("secret").unwrap();
    assert_eq!(words(&d, 0), ["Hello PDF", "Second line"]);
    // it cannot be changed, but a copy without the password can
    let turn = Change::Turn(vec![0], 90);
    assert!(d.change(turn.clone(), &by()).is_err());
    let free = Doc::open(d.extract(None).unwrap()).unwrap();
    assert_eq!(words(&free, 0), ["Hello PDF", "Second line"]);
    after(&free, free.change(turn, &by()));
}

#[test]
fn pages_side_by_side() {
    let sizes = [(100.0, 200.0), (120.0, 150.0), (100.0, 200.0)];
    let (one, _) = layout(&sizes, 1.0, Spread::One);
    assert!(one.windows(2).all(|p| p[0].y < p[1].y));
    let (two, size) = layout(&sizes, 1.0, Spread::Two);
    assert_eq!(two[0].y, two[1].y);
    assert!(two[0].x + 100.0 * POINTS < 0.0 && two[1].x > 0.0);
    assert!(two[2].y >= two[0].y + 200.0 * POINTS);
    assert!(size.x >= 240.0 * POINTS);
    let (cover, _) = layout(&sizes, 1.0, Spread::Cover);
    assert!(cover[0].x > 0.0 && cover[1].y > cover[0].y);
    assert_eq!(cover[1].y, cover[2].y);
    assert!(layout(&[], 1.0, Spread::Two).0.is_empty());
}
