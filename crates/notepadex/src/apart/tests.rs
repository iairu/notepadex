//! Reads files in the process itself, which here is the test harness with
//! one of the first three tests.

use super::link::{self, serve, For};
use super::*;
use crate::pdf_view::reader::{Change, Doc};
use crate::pdf_view::tests::{build, report};
use std::time::Instant;

#[test]
#[ignore = "only the process that reads runs it"]
fn process() {
    std::process::exit(serve(For::Plain));
}

#[test]
#[ignore = "only the process that reads runs it"]
fn process_with_fonts() {
    std::process::exit(serve(For::Fonts));
}

#[test]
#[ignore = "only the process that reads runs it"]
fn process_for_office() {
    std::process::exit(serve(For::Office));
}

fn png(side: u32) -> Vec<u8> {
    let image =
        image::RgbaImage::from_fn(side, side, |x, y| image::Rgba([x as u8, y as u8, 9, 99]));
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn read(bytes: &[u8], how: How) -> Result<Image, String> {
    match link::about_picture(Ask::Picture(how), bytes).and_then(fine)? {
        (Answer::Picture(shape), pixels) => Image::new(shape, pixels),
        other => panic!("{:?}", other.0),
    }
}

#[test]
fn pictures_are_the_same_from_the_process() {
    let file = png(300);
    // several at a time
    std::thread::scope(|s| {
        for side in [10, 200, 300, 400, 500, 600] {
            let file = &file;
            s.spawn(move || {
                let there = read(file, How::within(side)).unwrap().colours();
                let here = picture(file, How::within(side)).unwrap().colours();
                assert_eq!(there, here);
                assert_eq!(there.resolution(), [side.min(300) as usize; 2]);
            });
        }
    });
    assert!(read(b"nothing", How::whole()).is_err());
    // the text of an SVG needs fonts, which another process has
    let svg = |inside: &str| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="20">{inside}</svg>"#)
    };
    for inside in [
        r#"<rect width="40" height="20" fill="red"/>"#,
        r#"<text x="2" y="15">Hello</text>"#,
    ] {
        let how = How::svg(Scale::Times(2.0));
        let image = read(svg(inside).as_bytes(), how).unwrap().colours();
        assert_eq!(image.resolution(), [160, 40]);
        let drawn = image.pixels().iter().filter(|p| p.a() > 200).count();
        assert!(drawn > 50, "{inside}: {drawn}");
    }
}

/// A picture that crashes its reader, as one made to do so would.
const ENDS_IT: &[u8] = b"ends the process";

pub(super) fn end_if_asked(bytes: &[u8]) {
    if bytes == ENDS_IT {
        std::process::abort();
    }
}

#[test]
fn a_picture_that_ends_the_process_is_only_not_read() {
    let good = png(20);
    std::thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| {
                let e = read(ENDS_IT, How::whole()).err().unwrap();
                assert!(e.contains("reading it failed"), "{e}");
            });
            s.spawn(|| assert!(read(&good, How::whole()).is_ok()));
        }
    });
    assert!(read(&good, How::whole()).is_ok());
}

#[test]
fn pdfs_are_the_same_from_the_process() {
    let here = Doc::open(report()).unwrap();
    let there = Doc::open_at(Arc::new(PdfReader::apart()), report()).unwrap();
    assert_eq!(here.sizes, there.sizes);
    assert_eq!(here.outline, there.outline);
    assert_eq!(here.version, there.version);
    for page in 0..3 {
        assert_eq!(here.page(page, 0.5), there.page(page, 0.5));
        assert!(there.page(page, 0.5).is_some());
        assert_eq!(here.extras(page), there.extras(page));
        let text = |d: &Doc| {
            let t = d.text(page);
            t.text(0, t.glyphs.len())
        };
        assert_eq!(text(&here), text(&there));
        assert!(!text(&there).is_empty());
    }
    assert_eq!(there.extras(9), Default::default());
    assert!(there.page(9, 1.0).is_none());

    // a change, and the file with it
    let by = crate::pdf_view::reader::by_for_tests();
    let field = there.extras(1).fields[0].clone();
    let fill = |words: &str| Change::Fill {
        field: Box::new(field.clone()),
        values: vec![words.to_string()],
    };
    let added = there.change(fill("Ľudmila"), &by).unwrap();
    assert_eq!(added, here.change(fill("Ľudmila"), &by).unwrap());
    let new = there.with(added.as_bytes()).unwrap();
    assert_eq!(new.extras(1).fields[0].value(), "Ľudmila");
    assert_eq!(there.extras(1).fields[0].value(), "");
    // letters that no built-in font has
    assert!(there.change(fill("漢字"), &by).is_ok());
}

/// The process of a PDF ends: the next question starts another one, which
/// opens the file again.
#[test]
fn a_pdf_outlives_its_process() {
    let reader = Arc::new(PdfReader::apart());
    let doc = Doc::open_at(reader.clone(), report()).unwrap();
    let Place::Apart(link) = &reader.place else {
        panic!();
    };
    link.end_for_tests();
    assert!(doc.page(0, 0.5).is_some());
    link.end_for_tests();
    let added = "\n% nothing\n";
    assert_eq!(doc.with(added.as_bytes()).unwrap().sizes, doc.sizes);
}

#[test]
fn a_question_that_takes_too_long_is_ended() {
    // a page that draws itself a great many times over
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /XObject << /X 5 0 R >> >> >>"
            .to_string(),
        "<< /Length 5 >>\nstream\n/X Do\nendstream".to_string(),
    ];
    for n in 5..15 {
        let content = "/X Do ".repeat(40);
        objects.push(format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 600 700] /Length {} \
             /Resources << /XObject << /X {} 0 R >> >> >>\nstream\n{content}\nendstream",
            content.len(),
            n + 1
        ));
    }
    objects.push(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 600 700] /Length 15 >>\nstream\n\
         0 0 600 700 re f\nendstream"
            .to_string(),
    );
    let file = Arc::new(build(&objects));
    let reader = PdfReader::apart();
    reader.open(1, &file, None).unwrap();
    let began = Instant::now();
    let ask = pdf::Ask::Page(crate::pdf_view::reader::Wanted::whole(0, [612, 792]));
    let limit = Duration::from_secs(1);
    let e = reader.ask(1, &file, ask, Vec::new(), limit).unwrap_err();
    assert!(e.contains("too long"), "{e}");
    assert!(began.elapsed() < Duration::from_secs(5));
    // and it can be asked again
    let ask = pdf::Ask::Extras(0);
    assert!(reader
        .ask(1, &file, ask, Vec::new(), Duration::from_secs(20))
        .is_ok());
}

const BUDGET: &[u8] = include_bytes!("../../../../website/shots/files/budget.xlsx");

#[test]
fn workbooks_are_the_same_from_the_process() {
    use office::{Sheet, Workbook};
    let work = || {
        let (book, sheet, grid) = Workbook::open(BUDGET.to_vec(), Sheet::Active).unwrap();
        assert!(!grid.rows.is_empty() && !grid.formulas.is_empty());
        let other = book.about().visible().into_iter().find(|s| *s != sheet);
        let other = book.read(other.unwrap()).unwrap();
        let mut changes = nex_xlsx::Changes::default();
        assert_eq!(book.write(sheet, &changes).unwrap(), BUDGET);
        changes.cells.insert((40, 2), "Ľudmila".into());
        let file = book.write(sheet, &changes).unwrap();
        let name = book.about().sheets[sheet].name.clone();
        let (_, _, now) = Workbook::open(file.clone(), Sheet::Named(name)).unwrap();
        assert_eq!(now.rows[40][2], "Ľudmila");
        assert!(Workbook::open(BUDGET.to_vec(), Sheet::Named("none".into())).is_err());
        assert!(Workbook::open(BUDGET.to_vec(), Sheet::Number(99)).is_err());
        assert!(book.read(99).is_err());
        (book.about().clone(), grid, other, file)
    };
    let here = work();
    let _apart = Apart::on();
    assert!(work() == here);
}

#[test]
fn an_office_file_that_ends_the_process_is_only_not_read() {
    use nex_convert::Format;
    let _apart = Apart::on();
    let e = office::import(ENDS_IT.to_vec(), Format::Docx).unwrap_err();
    assert!(e.contains("reading it failed"), "{e}");
    let open = |b: &[u8]| office::Workbook::open(b.to_vec(), office::Sheet::Active).err();
    let e = open(ENDS_IT).unwrap();
    assert!(e.contains("reading it failed"), "{e}");
    // one that is only no such file says so
    assert!(open(b"nothing").unwrap().contains("not an Excel workbook"));
    assert!(open(&BUDGET[..BUDGET.len() / 2]).is_some());
    assert!(open(BUDGET).is_none());
}
