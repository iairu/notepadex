//! Damaged files for the readers of the program itself: pictures, PDF,
//! tables, notes and the files of settings. Those of the library crates are
//! in `crates/nex-damaged/tests/readers.rs`; how it works is in
//! `crates/nex-damaged/src/lib.rs`.

use nex_damaged::Reader;

const CSV: &str = "name,\"a \"\"quoted\"\" one\",n\r\n\"two\nlines\",\u{e9},1.5\r\n\r\n;x;,,\n";
const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"40\" height=\"20\" viewBox=\"0 0 40 20\"><defs><linearGradient id=\"g\"><stop offset=\"0\" stop-color=\"red\"/><stop offset=\"1\"/></linearGradient><filter id=\"f\"><feGaussianBlur stdDeviation=\"2\"/></filter><pattern id=\"p\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\"><circle r=\"1\"/></pattern></defs><style>.a{fill:url(#g)}</style><rect class=\"a\" width=\"40\" height=\"20\" filter=\"url(#f)\"/><g transform=\"rotate(10) scale(2)\"><path d=\"M1 1 L5 5 C1 2 3 4 5 6 A3 3 0 0 1 9 9 Z\" stroke=\"#123\" stroke-dasharray=\"2 1\" fill=\"url(#p)\"/></g><text x=\"1\" y=\"9\">Hi</text></svg>";
const CANVAS: &str = r##"{"nodes": [{"id": "a", "type": "text", "text": "# A", "x": 0, "y": 0, "width": 200, "height": 60, "color": "1"}, {"id": "b", "type": "file", "file": "b.md", "subpath": "#x", "x": 300, "y": 0, "width": 200, "height": 60}, {"id": "g", "type": "group", "label": "G", "x": -20, "y": -20, "width": 600, "height": 200}], "edges": [{"id": "e", "fromNode": "a", "fromSide": "right", "toNode": "b", "toSide": "left", "toEnd": "arrow", "color": "#ff0000", "label": "to"}]}"##;
const UDL: &str = r#"<NotepadPlus><UserLang name="Toy" ext="toy ty" udlVersion="2.1"><Settings><Global caseIgnored="yes" allowFoldOfComments="no" foldCompact="no" forcePureLC="0" decimalSeparator="0" /><Prefix Keywords1="yes" Keywords2="no" /></Settings><KeywordLists><Keywords name="Comments">00# 01 02 03/* 04*/</Keywords><Keywords name="Numbers, prefix1">0x</Keywords><Keywords name="Keywords1">if else</Keywords><Keywords name="Delimiters">00" 01\ 02" 03 04 05</Keywords></KeywordLists><Styles><WordsStyle name="DEFAULT" fgColor="000000" bgColor="FFFFFF" fontName="" fontStyle="1" nesting="0" /></Styles></UserLang></NotepadPlus>"#;
const NOTE: &str = "---\ntitle: \"A note\"\ntags: [one, 'two/three']\naliases:\n  - N\ndue: 2026-12-24\n---\n\n# Tasks #tag\n\n## To do\n\n- [ ] Write it [[Other#part|there]] \u{1F4C5} 2026-12-24 \u{1F501} every week #a\n  - [x] sub\n\n## Done\n\n- [x] That\n\n%% kanban:settings\n```\n{\"kanban-plugin\":\"board\"}\n```\n%%\n";
const TEX: &str = "\\frac{a}{\\sqrt[3]{b}} + \\sum_{i=0}^{n} \\left( \\begin{pmatrix}1&2\\\\3&4\\end{pmatrix} \\right) \\text{hi} \\overline{x}";
const MERMAID: &str = "flowchart LR\n  A[Start] --> B{Is it?}\n  B -->|yes| C((Round))\n  B -.no.-> D\n  subgraph S [Group]\n    C --> D\n  end\n";
const SEQUENCE: &str = "sequenceDiagram\n  participant A as Ann\n  participant B\n  A->>B: Hello\n  Note right of B: thinks\n  loop every day\n    B-->>A: Hi\n  end\n";
const HEX: &str = "48 65 6c 6C 6f 0A\nff";

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A picture with every colour of a gradient, as a file of `format`.
fn picture(format: image::ImageFormat) -> Vec<u8> {
    let rgb = image::RgbImage::from_fn(24, 16, |x, y| {
        image::Rgb([x as u8 * 10, y as u8 * 15, (x * y) as u8])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    let picture = image::DynamicImage::ImageRgb8(rgb);
    // (icons have transparency)
    let picture = match format {
        image::ImageFormat::Ico => picture.to_rgba8().into(),
        _ => picture,
    };
    picture.write_to(&mut out, format).expect("the sample");
    out.into_inner()
}

fn decoded(bytes: &[u8], format: &str) -> bool {
    crate::image_view::decode(bytes, format).is_ok()
}

fn readers() -> Vec<Reader> {
    use image::ImageFormat::{Bmp, Gif, Ico, Jpeg, Png, Tga, Tiff, WebP};
    let samples = |texts: &[&str]| texts.iter().map(|t| t.as_bytes().to_vec()).collect();
    let one = |format| vec![picture(format)];
    vec![
        Reader::new("png", one(Png), |b| decoded(b, "PNG")),
        Reader::new("jpeg", one(Jpeg), |b| decoded(b, "JPEG")),
        Reader::new("gif", one(Gif), |b| decoded(b, "GIF")),
        Reader::new("webp", one(WebP), |b| decoded(b, "WebP")),
        Reader::new("bmp", one(Bmp), |b| decoded(b, "BMP")),
        Reader::new("ico", one(Ico), |b| decoded(b, "ICO")),
        Reader::new("tiff", one(Tiff), |b| decoded(b, "TIFF")),
        // (nothing in a TGA file says that it is one)
        Reader::new("tga", one(Tga), |b| {
            image::load_from_memory_with_format(b, Tga).is_ok()
        }),
        Reader::new("svg", samples(&[SVG]), |b| decoded(b, "SVG")),
        Reader::new(
            "pdf",
            vec![
                crate::pdf_view::tests::sample(),
                crate::pdf_view::tests::report(),
            ],
            crate::pdf_view::tests::read_damaged,
        ),
        Reader::new("csv", samples(&[CSV]), |b| {
            let source = text(b);
            for delim in [',', ';', '\t'] {
                crate::csv_view::parse_with(&source, delim, true);
            }
            crate::csv_view::parse(&source, ',').cols > 0
        }),
        Reader::new("board", samples(&[CANVAS]), |b| {
            crate::canvas::parse(&text(b)).is_ok()
        }),
        Reader::new("udl", samples(&[UDL]), |b| {
            crate::udl::parse(&text(b)).is_ok()
        }),
        Reader::new("shortcuts", samples(&["<NotepadPlus><InternalCommands><Shortcut id=\"41001\" Ctrl=\"yes\" Alt=\"no\" Shift=\"no\" Key=\"78\" /></InternalCommands><Macros><Macro name=\"m\" Ctrl=\"no\" Alt=\"no\" Shift=\"no\" Key=\"0\"><Action type=\"1\" message=\"2170\" wParam=\"0\" lParam=\"0\" sParam=\"a\" /></Macro></Macros><UserDefinedCommands><Command name=\"c\" Ctrl=\"no\" Alt=\"no\" Shift=\"no\" Key=\"0\">x $(FILE_NAME)</Command></UserDefinedCommands><ScintillaKeys><ScintKey ScintID=\"2011\" menuCmdID=\"0\" Ctrl=\"no\" Alt=\"no\" Shift=\"no\" Key=\"0\" /></ScintillaKeys></NotepadPlus>"]), |b| {
            crate::shortcuts::parse(&text(b)).is_ok()
        }),
        Reader::new("workspace", samples(&["<NotepadPlus><Project name=\"P\"><Folder name=\"src\"><File name=\"a.c\" /></Folder><File name=\"..\\b.c\" /></Project></NotepadPlus>"]), |b| {
            crate::tool_panels::parse_workspace(&text(b), std::path::Path::new("/work")).is_ok()
        }),
        Reader::new("note", samples(&[NOTE]), |b| {
            let source = text(b);
            crate::note_meta::parse(&source);
            crate::kanban::board::Board::parse(&source);
            for line in source.lines() {
                crate::todo::item::Line::parse(line);
            }
            crate::front_matter::read(&source).is_some()
        }),
        Reader::new("math", samples(&[TEX]), |b| {
            crate::md_math::size_em(&text(b), true).is_ok()
        }),
        Reader::new("mermaid", samples(&[MERMAID, SEQUENCE]), |b| {
            let source = text(b);
            // Not solved yet: mermaid-rs-renderer 0.3 takes seconds for a
            // hundred arrows, and many times that in the fuzzer's build. (A
            // line can have hundreds.) The program stops it after a while:
            // crate::mermaid_apart.
            if source.lines().count() > 25 || crate::md_mermaid::arrows(&source) > 25 {
                return false;
            }
            crate::md_mermaid::draw(&source, false, true).is_ok()
        }),
        Reader::new("hex", samples(&[HEX]), |b| {
            crate::hex_view::parse_hex(&text(b)).is_some()
        }),
    ]
}

#[test]
fn damaged_files_do_not_crash() {
    let child = ["damaged::one_reader", "--exact", "--ignored", "--nocapture"];
    if let Err(e) = nex_damaged::run(&readers(), &child) {
        panic!("{e}");
    }
}

/// The process of one reader, which the test above starts.
#[test]
#[ignore = "only the test above runs it"]
fn one_reader() {
    nex_damaged::child(&readers());
}
