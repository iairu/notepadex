//! File > Print and Print to File (PDF): what comes out of each kind of
//! file, and the window in which it is chosen.

use super::driver::{Seen, Ui};
use super::{isolated, work_dir};
use crate::pdf_view::reader::Doc;
use crate::print::{PageRanges, Paper};
use crate::print_setup::{PaperChoice, Setup};
use crate::print_source::{Form, Job, Making, Order};
use egui::accesskit::Role;
use egui::{vec2, Modifiers};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const NOTE: &str = "\
# Trip report

Some **bold**, *slanted* and `code` words, a [link](https://example.com/a),
~~a mistake~~ and a footnote[^1]. The energy is $E = mc^2$.

![A square](square.png)

## What we saw

1. First
2. Second
   - inside
   - it

- [x] packed
- [ ] unpacked

> [!NOTE]
> Bring water.

| Place | Height |
|:------|-------:|
| Lomnický štít | 2634 |
| Kriváň | 2494 |

```rust
// adds one
fn add(n: u32) -> u32 {
    n + 1
}
```

```mermaid
flowchart LR
  A[Start] --> B{Ready?}
  B -->|yes| C[Go]
```

$$\\int_0^1 x^2\\,dx = \\frac{1}{3}$$

[^1]: The note at the end.
";

fn square() -> Vec<u8> {
    let pixels = image::RgbaImage::from_fn(120, 80, |x, y| {
        image::Rgba([(x * 2) as u8, (y * 3) as u8, 200, 255])
    });
    let mut png = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner()
}

fn file(name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
    let path = work_dir().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn order(setup: Setup) -> Order {
    Order {
        setup,
        ranges: PageRanges::default(),
        selection: false,
        region: Paper::A4,
        sheet: None,
        file: true,
        preview: false,
    }
}

/// The PDF of `job`, also as a file to look at (`NOTEPADEX_SHOTS`), and as
/// it is read again.
fn made(ui: &Ui, job: &Arc<Job>, order: Order, name: &str) -> (Vec<u8>, Doc) {
    let made = Making::new(job.clone(), order, None).now(&ui.h.ctx);
    let made = made.unwrap_or_else(|e| panic!("{name}: {e}"));
    if let Some(dir) = std::env::var_os("NOTEPADEX_SHOTS") {
        std::fs::write(PathBuf::from(dir).join(format!("{name}.pdf")), &made.bytes).unwrap();
    }
    let doc = Doc::open(made.bytes.clone()).unwrap();
    assert_eq!(doc.sizes.len(), made.sheets, "{name}");
    (made.bytes, doc)
}

/// The text of all pages, without its spaces.
fn words(doc: &Doc) -> String {
    let all = (0..doc.sizes.len()).map(|i| doc.text(i).text(0, usize::MAX));
    let all: String = all.collect();
    all.chars().filter(|c| !c.is_whitespace()).collect()
}

fn job(ui: &mut Ui) -> Arc<Job> {
    Arc::new(crate::print_source::job(ui.app()))
}

fn opened(path: &Path) -> Ui {
    let path = path.to_path_buf();
    Ui::sized(true, &[path], vec2(1100.0, 760.0))
}

/// What Live Markdown Editing shows beyond CommonMark is printed too.
#[test]
fn markdown_with_callouts_and_highlights() {
    isolated("printing::markdown_with_callouts_and_highlights", || {
        let path = file("rich.md", include_str!("markdown_rich.md"));
        let mut ui = opened(&path);
        let job = job(&mut ui);
        let (_, doc) = made(&ui, &job, order(Setup::default()), "markdown-rich");
        let text = words(&doc);
        let mut wrong = Vec::new();
        for want in [
            "Releasenotes",
            "highlightedtext,withboldinit",
            "#tag/part",
            "anothernote",
            "Goodtoknow",
            "Atipwithoutatitle.",
            "Whatisthis?",
            "Becareful",
            "Itbroke",
            "Aquoteinacallout.",
        ] {
            if !text.contains(want) {
                wrong.push(want);
            }
        }
        wrong.extend(["==", "[!", "[["].iter().filter(|s| text.contains(**s)));
        assert!(wrong.is_empty(), "{wrong:?} in {text}");
    });
}

#[test]
fn markdown_as_its_preview_and_as_its_source() {
    isolated(
        "printing::markdown_as_its_preview_and_as_its_source",
        || {
            file("square.png", square());
            let path = file("trip.md", NOTE);
            let mut ui = opened(&path);
            let job = job(&mut ui);
            let setup = Setup {
                contents: true,
                ..Setup::default()
            };
            let (bytes, doc) = made(&ui, &job, order(setup.clone()), "markdown");
            let text = words(&doc);
            assert!(
                text.contains("Tripreport") && text.contains("Kriváň2494"),
                "{text}"
            );
            assert!(text.contains("Bringwater.") && text.contains("fnadd(n:u32)"));
            for source in ["**bold**", "# Trip", "|:---", "```", "[!NOTE]", "$$"] {
                assert!(!text.contains(source), "{source}: {text}");
            }
            // the headings are its bookmarks, and links lead out
            let outline: Vec<&str> = doc.outline.iter().map(|e| e.title.as_str()).collect();
            assert!(outline.contains(&"Trip report"), "{outline:?}");
            assert!(outline.contains(&"What we saw"), "{outline:?}");
            let raw = Setup {
                compress: false,
                ..setup.clone()
            };
            let (plain, _) = made(&ui, &job, order(raw), "markdown-uncompressed");
            assert!(plain.len() > bytes.len());

            let source = Setup {
                markdown: false,
                ..Setup::default()
            };
            let (_, doc) = made(&ui, &job, order(source), "markdown-source");
            let text = words(&doc);
            assert!(
                text.contains("**bold**") && text.contains("|:------|"),
                "{text}"
            );
        },
    );
}

/// The theme is dark, and the paper is white: the letters are dark on it.
#[test]
fn a_dark_theme_prints_dark_letters() {
    isolated("printing::a_dark_theme_prints_dark_letters", || {
        let code = "fn main() {\n    // says hello\n    println!(\"hello\", 42);\n}\n";
        let path = file("main.rs", code);
        let mut ui = opened(&path);
        let before = ui.app().syntax.theme_changes();
        let job = job(&mut ui);
        let ink: Vec<egui::Color32> = job
            .lines
            .iter()
            .flat_map(|l| &l.runs)
            .map(|r| job.options.ink(r.colour))
            .collect();
        assert!(ink.len() > 5);
        for c in &ink {
            let light = crate::print::grey(*c).r();
            assert!(light < 0x90, "{c:?} is too light for paper");
        }
        // the keywords still have a colour, and it is not the text's
        let kinds: std::collections::HashSet<_> = ink.iter().collect();
        assert!(kinds.len() >= 3, "{kinds:?}");
        // the editor keeps its own
        ui.settle();
        assert!(ui.app().syntax.theme_changes() >= before);
        let shown = ui.app().settings.colors.bg;
        assert!(crate::print::grey(shown).r() < 0x80);
        made(&ui, &job, order(Setup::default()), "code");
        let two = Setup {
            per_sheet: 2,
            watermark: "Draft".into(),
            grey: true,
            page_numbers: true,
            ..Setup::default()
        };
        made(&ui, &job, order(two), "code-two-grey");
    });
}

#[test]
fn every_kind_of_file() {
    isolated("printing::every_kind_of_file", || {
        let doc = nex_convert::markdown::read("# A book\n\nWith **words** in it.\n");
        let assets = nex_convert::Assets {
            images: &Default::default(),
            diagram: &|_| Err(String::new()),
            svg_to_png: &|_, _| Err(String::new()),
            to_png: &|_| Err(String::new()),
            fallback_title: "book",
            now: "2026-12-26T12:00:00Z",
        };
        let office = |f| nex_convert::export(&doc, f, &assets).unwrap().bytes;
        let notebook = r###"{"cells":[
            {"cell_type":"markdown","metadata":{},"source":["## Results\n","of *today*"]},
            {"cell_type":"code","execution_count":1,"metadata":{},"source":["print(6*7)"],
             "outputs":[{"output_type":"stream","name":"stdout","text":["42\n"]}]}],
            "metadata":{"language_info":{"name":"python"}},"nbformat":4,"nbformat_minor":5}"###;
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
            <rect width="200" height="100" fill="#fc0"/><circle cx="50" cy="50" r="30"/></svg>"##;
        let canvas = r##"{"nodes":[
            {"id":"a","type":"text","text":"# Idea\nGrow more trees along the road",
             "x":0,"y":0,"width":240,"height":120,"color":"4"},
            {"id":"b","type":"text","text":"Then rest","x":400,"y":60,"width":160,"height":60}],
            "edges":[{"id":"e","fromNode":"a","toNode":"b","label":"later"}]}"##;
        let excalidraw = r##"{"type":"excalidraw","version":2,"elements":[
            {"id":"r","type":"rectangle","x":0,"y":0,"width":200,"height":90,"angle":0,
             "strokeColor":"#1e1e1e","backgroundColor":"#a5d8ff","fillStyle":"solid",
             "strokeWidth":2,"strokeStyle":"solid","roughness":1,"opacity":100,"seed":1}],
            "appState":{},"files":{}}"##;
        let page = "<html><head><title>News</title></head><body><h1>Big news</h1>\
                    <p>It <b>works</b>.</p></body></html>";
        let binary: Vec<u8> = (0..=255u8).cycle().take(3000).collect();
        // what is printed, and words that must be in it
        let files: Vec<(PathBuf, &str)> = vec![
            (
                file("people.csv", "Name,Age\nEva,41\nJán,38\n"),
                "NameAgeEva41Ján38",
            ),
            (
                file("book.docx", office(nex_convert::Format::Docx)),
                "Withwordsinit.",
            ),
            (
                file("book.epub", office(nex_convert::Format::Epub)),
                "Withwordsinit.",
            ),
            (file("lab.ipynb", notebook), "Resultsoftodayprint(6*7)42"),
            (file("square.png", square()), ""),
            (file("sun.svg", svg), ""),
            (file("ideas.canvas", canvas), "Growmoretrees"),
            (file("box.excalidraw", excalidraw), ""),
            (file("page.html", page), "<h1>Bignews</h1>"),
            (
                file("tool.bin", &binary),
                "101112131415161718191A1B1C1D1E1F",
            ),
            (file("empty.txt", ""), ""),
            (file("report.pdf", crate::pdf_view::tests::report()), ""),
        ];
        for (path, expected) in &files {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let mut ui = opened(path);
            let job = job(&mut ui);
            let mut setup = Setup::default();
            let (_, doc) = made(&ui, &job, order(setup.clone()), &name);
            let text = words(&doc);
            assert!(text.contains(expected), "{name}: {text}");
            if name == "square.png" {
                // small enough for the paper: it is not turned
                let setup = Setup {
                    paper: PaperChoice::Named(Paper::A4),
                    ..Setup::default()
                };
                let (_, doc) = made(&ui, &job, order(setup), "square-a4");
                let page = doc.page(0, 1.0).unwrap();
                let ink = |x: usize, y: usize| page.pixels()[y * page.resolution()[0] + x];
                // (90 x 60 points in the middle)
                assert_ne!(ink(297 - 40, 421), egui::Color32::WHITE);
                assert_eq!(ink(297, 421 - 40), egui::Color32::WHITE);
            }
            let picture = doc.page(0, 1.0).unwrap();
            let blank = picture.pixels().iter().all(|p| *p == picture.pixels()[0]);
            assert!(!blank, "{name}");
            if name == "page.html" {
                setup.web = true;
                let (_, doc) = made(&ui, &job, order(setup.clone()), "page-formatted");
                assert!(words(&doc).contains("BignewsItworks."));
            }
            // on paper, with everything that can be asked of any of them
            let all = Setup {
                paper: PaperChoice::Named(Paper::A5),
                per_sheet: 4,
                watermark: "Draft".into(),
                grey: true,
                page_numbers: true,
                booklet: name == "report.pdf",
                ..setup
            };
            let (_, doc) = made(&ui, &job, order(all), &format!("{name}-paper"));
            let (w, h) = doc.sizes[0];
            let short = w.min(h);
            assert!(
                (short - Paper::A5.points().0).abs() < 1.0,
                "{name}: {w} x {h}"
            );
            let picture = doc.page(0, 1.0).unwrap();
            let coloured = picture.pixels().iter().filter(|p| {
                let (low, high) = (p.r().min(p.g()).min(p.b()), p.r().max(p.g()).max(p.b()));
                high - low > 12
            });
            assert_eq!(coloured.count(), 0, "{name} is not grey");
        }
    });
}

fn find(ui: &Ui, role: Role, label: &str) -> Option<Seen> {
    let mut seen = ui.seen().into_iter();
    seen.find(|s| s.role == role && s.label.starts_with(label) && s.dialog.is_some())
}

fn press(ui: &mut Ui, role: Role, label: &str) {
    let at = find(ui, role, label).unwrap_or_else(|| panic!("no {role:?} {label:?}"));
    ui.click_at(at.rect.center());
}

/// Waits for the preview.
fn rest(ui: &mut Ui) {
    for _ in 0..60 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        ui.frame();
    }
}

#[test]
fn the_window_on_a_desk_and_on_a_phone() {
    isolated("printing::the_window_on_a_desk_and_on_a_phone", || {
        file("square.png", square());
        let path = file("trip.md", NOTE);
        for (name, size) in [("desk", vec2(1200.0, 800.0)), ("phone", vec2(390.0, 844.0))] {
            let mut ui = Ui::sized(true, std::slice::from_ref(&path), size);
            ui.app().print_ui.setup = Setup::default();
            ui.app()
                .pending_commands
                .push(crate::print_ui::CMD_EXPORT_PDF);
            rest(&mut ui);
            ui.shot(&format!("print-{name}"));
            let inside = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            for label in ["Save as PDF...", "Cancel"] {
                let button = find(&ui, Role::Button, label).expect(label);
                assert!(
                    inside.contains_rect(button.rect),
                    "{name}: {label} {:?}",
                    button.rect
                );
            }
            let markdown = find(&ui, Role::CheckBox, "Print the Markdown preview").unwrap();
            assert_eq!(markdown.toggled, Some(true));
            assert!(find(&ui, Role::CheckBox, "Table of contents first").is_some());
            press(&mut ui, Role::CheckBox, "Print the Markdown preview");
            assert!(!ui.app().print_ui.setup.markdown);
            assert!(find(&ui, Role::CheckBox, "Table of contents first").is_none());
            rest(&mut ui);
            ui.shot(&format!("print-{name}-source"));
            press(&mut ui, Role::RadioButton, "Printer");
            rest(&mut ui);
            ui.shot(&format!("print-{name}-printer"));
            ui.key(Modifiers::NONE, egui::Key::Escape);
            assert!(!ui.app().print_ui.is_open());
            let kept = ui.app().print_ui.setup.value();
            assert!(!Setup::read(&kept).markdown);
        }
    });
}

#[test]
fn a_selection_and_a_form() {
    isolated("printing::a_selection_and_a_form", || {
        let path = file("two.md", "# One\n\ntext\n\n# Two\n\nmore\n");
        let mut ui = opened(&path);
        ui.app().tabs[0].doc.select(13, 28);
        let job = job(&mut ui);
        assert!(matches!(
            &job.form,
            Some(Form::Markdown {
                selection: Some(_),
                ..
            })
        ));
        for markdown in [true, false] {
            let setup = Setup {
                markdown,
                ..Setup::default()
            };
            let order = Order {
                selection: true,
                ..order(setup)
            };
            let (_, doc) = made(&ui, &job, order, "selection");
            let text = words(&doc);
            assert!(text.contains("Two") && !text.contains("One"), "{text}");
        }
        // pages that are not there
        let none = Order {
            ranges: PageRanges(vec![(7, 9)]),
            ..order(Setup::default())
        };
        assert!(Making::new(job, none, None).now(&ui.h.ctx).is_err());
    });
}
