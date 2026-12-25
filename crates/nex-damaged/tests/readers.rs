//! The readers of the library crates, with damaged files. It has its own
//! `main`: see `crates/nex-damaged/src/run.rs`.

use nex_damaged::{Parts, Reader};
use std::io::{Cursor, Read as _, Write as _};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

/// Fails instead of taking all the memory of the computer.
#[global_allocator]
static MEMORY: nex_damaged::Capped = nex_damaged::Capped;

const MARKDOWN: &str = "---\ntitle: Notes\nauthor: A. Writer\n---\n\n# Heading\n\nSome *text* with **bold**, `code`, ~~old~~ and a [link](https://example.com \"Title\").[^1]\n\n[^1]: A footnote.\n\n- one\n  - two\n    1. three\n- [x] done\n\n| A | B |\n|:--|--:|\n| 1 | $x^2$ |\n\n> quoted\n> > twice\n\n$$\\frac{a}{\\sqrt{b}} + \\sum_{i=0}^{n} \\begin{pmatrix}1&2\\\\3&4\\end{pmatrix}$$\n\n```rust\nfn main() {}\n```\n\n<b>html</b>\n\n---\n\nEnd.\n";

const JSON: &str = r#"{"name": "a", "list": [1, -2.5e3, true, null, "\u00e9\ud83d\ude00"], "more": {"x": {"y": [{}, []]}}}"#;
const YAML: &str = "%YAML 1.2\n---\nname: &n a\nlist: [1, 'two', \"three\\n\", *n]\nmore:\n  - x: |\n      lines\n      of text\n    y: >-\n      folded\n  - ? key\n    : !!str value\n  - <<: {a: 1}\n...\n---\nsecond: 2026-01-01\n";
const TOML: &str = "title = \"a\"\nday = 2026-01-01T10:00:00Z\n[a.b]\nlist = [1, 0x1F, 1e5, { c = 'd' }]\ntext = \"\"\"\nmany\nlines\"\"\"\n[[items]]\nn = 1\n[[items]]\nn = inf\n";
const XML: &str = "<?xml version=\"1.0\"?>\n<!DOCTYPE a [<!ENTITY e \"text\">]>\n<a x=\"1\" xmlns:n=\"urn:n\"><!-- c --><n:b>&amp;&#65;&e;</n:b><![CDATA[<raw>]]><?p i?><c/></a>\n";

const NOTEBOOK: &str = r##"{"cells": [{"cell_type": "markdown", "id": "a", "metadata": {}, "source": ["# Title\n", "text"]}, {"cell_type": "code", "id": "b", "execution_count": 3, "metadata": {"tags": ["x"]}, "source": "print(1)", "outputs": [{"output_type": "stream", "name": "stdout", "text": ["1\n", "\u001b[31mred\u001b[0m\n"]}, {"output_type": "execute_result", "execution_count": 3, "data": {"text/plain": "1", "text/html": "<table><tr><td>1</td></tr></table>", "image/png": "iVBORw0KGgo="}, "metadata": {}}, {"output_type": "error", "ename": "E", "evalue": "v", "traceback": ["a", "b"]}]}], "metadata": {"kernelspec": {"name": "python3", "language": "python", "display_name": "Python 3"}, "language_info": {"name": "python", "file_extension": ".py"}}, "nbformat": 4, "nbformat_minor": 5}"##;

const SESSION: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<NotepadPlus>
    <Session activeView="0">
        <mainView activeIndex="1">
            <File firstVisibleLine="0" xOffset="0" scrollWidth="100" startPos="3" endPos="9" selMode="0" offset="0" wrapCount="1" lang="C++" encoding="-1" userReadOnly="no" filename="C:\a.cpp" backupFilePath="" originalFileLastModifTimestamp="0" originalFileLastModifTimestampHigh="0" tabColourId="2" RTL="no" tabPinned="yes" mapFirstVisibleDocLine="-1"><Mark line="4" /><Fold line="2" /></File>
            <File firstVisibleLine="9" startPos="0" endPos="0" lang="None (Normal Text)" encoding="1252" filename="new 1" backupFilePath="C:\b\new 1@2026" />
        </mainView>
        <subView activeIndex="0" />
    </Session>
</NotepadPlus>
"#;

const LOG: &str = "2026-12-24 14:10:15,123 INFO start\n2026-12-24T14:10:16.5Z [WARN] slow\n[24/Dec/2026:14:10:17 +0100] \"GET / HTTP/1.1\" 500 12\nDec 24 14:10:18 host app[12]: error: broken\n\tat a.b(C.java:1)\n1766585419 debug x\n{\"level\":\"error\",\"time\":\"2026-12-24T14:10:20Z\",\"msg\":\"m\"}\n10:15 PM fatal\n";

const HTTP: &str = "@host = example.com\n### First\n# @name first\nPOST https://{{host}}/a?b=1 HTTP/1.1\nContent-Type: application/json\nAuthorization: Basic a b\n\n{\"a\": {{$randomInt 1 5}}}\n\n> {% client.log(1) %}\n\n### Second\nGET /x\n  &y=2\nHost: {{first.response.body.$.a}}\n\n< ./file.json\n";
const CURL: &str = "curl -X POST 'https://example.com/a?b=1' \\\n  -H 'Accept: */*' -u me:pw --data-raw $'{\"a\":\\'1\\'}' -F \"f=@x.txt;type=a/b\" --compressed -k";

const THEME: &str = r##"{"name": "T", "author": "A", "themes": [{"name": "Dark", "appearance": "dark", "style": {"background": "#112233ff", "text": "#fff", "syntax": {"comment": {"color": "#aabbcc", "font_style": "italic", "font_weight": 700}}, "players": [{"cursor": "#123"}]}}]}"##;
const LANGUAGE: &str = "name = \"Toy\"\ngrammar = \"toy\"\npath_suffixes = [\"toy\", \"t\"]\nfirst_line_pattern = '^#!.*toy'\nline_comments = [\"# \"]\nblock_comment = [\"/*\", \"*/\"]\nbrackets = [{ start = \"{\", end = \"}\", close = true, newline = true, not_in = [\"string\"] }]\n";
const MANIFEST: &str = "id = \"toy\"\nname = \"Toy\"\nversion = \"1.2.3\"\nschema_version = 1\nauthors = [\"A <a@b.c>\"]\ndescription = \"d\"\nrepository = \"https://example.com\"\n[grammars.toy]\nrepository = \"https://example.com/g\"\nrev = \"abc\"\n[language_servers.toy]\nname = \"toy-ls\"\nlanguages = [\"Toy\"]\n";
const SNIPPETS: &str = r#"{"For": {"prefix": ["for", "f"], "body": ["for ${1:i} in ${2|a,b|} {", "\t$0", "}"], "description": "loop"}}"#;

const AFF: &str = "SET UTF-8\nTRY esianrtolcdugmphbyfvkwz\nFLAG long\nREP 1\nREP f ph\nMAP 1\nMAP e\u{e9}\nCOMPOUNDMIN 1\nCOMPOUNDFLAG Zz\nPFX Aa Y 1\nPFX Aa 0 re .\nSFX Bb Y 2\nSFX Bb 0 s [^y]\nSFX Bb y ies/Aa [^aeiou]y\n";
const DIC: &str = "4\nhello/AaBb\ncity/Bb\nsun/Zz\nflower/Zz\n";

const EDITORCONFIG: &str = "root = true\n[*]\nindent_style = space\nindent_size = 4\nend_of_line = lf\n[{*.rs,Make*,a/**/b[!x-z]?.{1..9}}]\nindent_style = tab\ntab_width = 8\ncharset = utf-8-bom\nmax_line_length = 100\n";

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn fonts() -> nex_diagram::model::Fonts {
    Arc::new(nex_diagram::text::Rough)
}

// ----- files that are a .zip -----------------------------------------------------

fn unpack(bytes: &[u8]) -> Parts {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        return Vec::new();
    };
    let mut parts = Vec::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).expect("a file of the sample");
        let mut out = Vec::new();
        file.read_to_end(&mut out).expect("a file of the sample");
        parts.push((file.name().expect("a name").into_owned(), out));
    }
    parts
}

fn pack(parts: &Parts) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in parts {
        // (two of one name are refused)
        if zip.start_file(name.as_str(), options).is_ok() {
            zip.write_all(bytes).expect("memory");
        }
    }
    zip.finish().expect("memory").into_inner()
}

const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, b'I', b'H', b'D', b'R', 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, b'I', b'D', b'A', b'T',
    0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 5, 0, 1, 0xff, 0x56, 0xc7, 0x2f, 0x0d, 0, 0,
    0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
];

fn exported(format: nex_convert::Format) -> Vec<u8> {
    let doc = nex_convert::markdown::read(&format!("{MARKDOWN}\n![picture](a.png)\n"));
    let images = [("a.png".to_string(), Ok(PNG.to_vec()))]
        .into_iter()
        .collect();
    let assets = nex_convert::Assets {
        images: &images,
        diagram: &|_| Err("none".into()),
        svg_to_png: &|_, _| Err("none".into()),
        to_png: &|_| Err("none".into()),
        fallback_title: "notes",
        now: "2026-01-01T00:00:00Z",
    };
    nex_convert::export(&doc, format, &assets)
        .expect("the sample")
        .bytes
}

fn import(bytes: &[u8], format: nex_convert::Format) -> bool {
    let Ok(import) = nex_convert::import(bytes, format) else {
        return false;
    };
    import.to_markdown(&|n| n.to_string());
    true
}

fn excel(bytes: &[u8]) -> bool {
    let Ok(book) = nex_xlsx::Book::open(bytes.to_vec()) else {
        return false;
    };
    let mut good = !book.sheets().is_empty();
    for sheet in 0..book.sheets().len().min(3) {
        good &= book.read(sheet).is_ok();
        let mut changes = nex_xlsx::Changes::default();
        changes.cells.insert((1, 1), "5".into());
        changes.cells.insert((40, 3), "=A1+1".into());
        let _ = book.write(sheet, &changes);
    }
    good
}

// ----- diagrams ------------------------------------------------------------------

fn converted(source: &str, from: nex_redraw::Format) -> bool {
    use nex_redraw::Format::*;
    let fonts = fonts();
    let set = nex_redraw::Setting {
        page: 0,
        fonts: &fonts,
        now: 1.0,
    };
    let mut good = false;
    for to in [Excalidraw, Drawio, Umlet, Canvas] {
        if to != from {
            good |= nex_redraw::convert(source, from, to, &set).is_ok();
        }
    }
    good
}

fn drawn<'a>(shapes: impl Iterator<Item = &'a nex_diagram::model::Shape> + Clone) {
    let look = nex_diagram::svg::Look::default();
    nex_diagram::svg::write(shapes, &nex_diagram::text::Rough, &look);
}

fn excalidraw(bytes: &[u8]) -> bool {
    use nex_diagram::model::Model as _;
    let source = text(bytes);
    let Ok(scene) = nex_diagram::excalidraw::Scene::parse(&source, fonts()) else {
        return false;
    };
    drawn(scene.shapes().iter());
    converted(&source, nex_redraw::Format::Excalidraw);
    true
}

fn drawio(bytes: &[u8]) -> bool {
    use nex_diagram::model::Model as _;
    let source = text(bytes);
    let Ok(file) = nex_diagram::drawio::File::parse(&source, fonts()) else {
        return false;
    };
    drawn(file.shapes().iter());
    converted(&source, nex_redraw::Format::Drawio);
    true
}

fn umlet(bytes: &[u8]) -> bool {
    let source = text(bytes);
    let Ok(diagram) = nex_umlet::file::parse(&source) else {
        return false;
    };
    nex_umlet::export::svg(&diagram, false);
    nex_umlet::export::eps(&diagram);
    diagram.to_xml();
    converted(&source, nex_redraw::Format::Umlet);
    true
}

// ----- data ----------------------------------------------------------------------

fn data(bytes: &[u8], format: nex_data::Format, query: &str) -> bool {
    let source = text(bytes);
    let Ok(tree) = nex_data::parse(&source, format) else {
        return false;
    };
    for id in tree.descendants(0).into_iter().take(200) {
        tree.path(id);
        tree.text_of(id);
    }
    for to in nex_data::Format::ALL {
        let _ = nex_data::convert::convert(&tree, 0, to, "  ");
    }
    let _ = nex_data::layout::format(&source, &tree, "  ");
    let _ = nex_data::layout::minify(&source, &tree);
    let _ = nex_data::query::run(&tree, query);
    true
}

/// The query is the file here.
fn query(bytes: &[u8]) -> bool {
    let q = text(bytes);
    let json = nex_data::parse(JSON, nex_data::Format::Json).expect("the sample");
    let xml = nex_data::parse(XML, nex_data::Format::Xml).expect("the sample");
    let a = nex_data::query::run(&json, &q).is_ok();
    nex_data::query::run(&xml, &q).is_ok() || a
}

// ----- the rest ------------------------------------------------------------------

fn document(bytes: &[u8]) -> bool {
    let mut doc = nex_core::Document::from_bytes(bytes);
    let len = doc.len_chars();
    for line in 0..doc.len_lines().min(50) {
        doc.line_text(line);
    }
    doc.matching_brace(len / 2);
    doc.replace_range(len / 3, len / 2, "new");
    doc.undo();
    let _ = doc.to_bytes();
    true
}

fn notebook(bytes: &[u8]) -> bool {
    let Ok(book) = nex_kernel::Notebook::parse(bytes) else {
        return false;
    };
    let cells = book.cells();
    for output in cells.iter().flat_map(|c| &c.outputs) {
        output.rows();
        output.to_json();
    }
    let percent = book.to_percent();
    nex_kernel::notebook::from_percent(&percent, book.comment());
    book.to_bytes(&cells);
    true
}

fn http(bytes: &[u8]) -> bool {
    let source = text(bytes);
    let good = !nex_http::parse(&source).requests.is_empty();
    let kind = nex_http::format::kind(None, bytes);
    nex_http::format::pretty(&source, kind);
    good
}

fn spelling(bytes: &[u8]) -> bool {
    let source = text(bytes);
    let (aff, dic) = source.split_once("\n====\n").unwrap_or((&source, DIC));
    let Ok(dictionary) = nex_spell::parse(aff.as_bytes(), dic.as_bytes()) else {
        return false;
    };
    let mut speller = nex_spell::Speller::new();
    speller.add_dictionary("xx", dictionary);
    for word in ["rehello", "cities", "sunflower", "helo"] {
        speller.check(word);
        speller.suggest(word, 5);
    }
    true
}

fn editorconfig(bytes: &[u8]) -> bool {
    let source = text(bytes);
    let read = |p: &Path| (p.file_name()? == ".editorconfig").then(|| source.clone());
    !nex_core::editorconfig::resolve(Path::new("/work/a/x/bc4.rs"), read).is_empty()
}

fn archive() -> Vec<u8> {
    let files = [
        ("extension.toml".into(), MANIFEST.into()),
        ("themes/t.json".into(), THEME.into()),
    ];
    nex_ext::archive::pack(&files).expect("the sample")
}

fn samples(texts: &[&str]) -> Vec<Vec<u8>> {
    texts.iter().map(|t| t.as_bytes().to_vec()).collect()
}

fn main() -> ExitCode {
    use nex_convert::Format::{Docx, Epub, Html};
    use nex_data::Format::{Json, Toml, Xml, Yaml};
    let excel_file = include_bytes!("../../../website/shots/files/budget.xlsx").to_vec();
    let utf16 = |s: &str| {
        let units = std::iter::once(0xFEFF).chain(s.encode_utf16());
        units.flat_map(u16::to_le_bytes).collect::<Vec<u8>>()
    };
    let age = |armor| {
        // (the least work for the password: 2 to the power of 1)
        nex_core::age::encrypt_with(b"secret", "pw", armor, 1).expect("the sample")
    };
    nex_damaged::main(&[
        Reader::zip("word", exported(Docx), unpack, pack, |b| import(b, Docx)),
        Reader::zip("epub", exported(Epub), unpack, pack, |b| import(b, Epub)),
        Reader::new("html", vec![exported(Html)], |b| import(b, Html)),
        Reader::zip("excel", excel_file, unpack, pack, excel),
        Reader::new("markdown", samples(&[MARKDOWN]), |b| {
            let doc = nex_convert::markdown::read(&text(b));
            doc.title("notes");
            true
        }),
        Reader::new(
            "excalidraw",
            vec![include_bytes!("../../nex-diagram/tests/sample.excalidraw").to_vec()],
            excalidraw,
        ),
        Reader::new(
            "drawio",
            vec![include_bytes!("../../nex-diagram/tests/sample.drawio").to_vec()],
            drawio,
        ),
        Reader::new(
            "umlet",
            vec![include_bytes!("../../nex-redraw/tests/sample.uxf").to_vec()],
            umlet,
        ),
        Reader::new(
            "canvas",
            vec![include_bytes!("../../nex-redraw/tests/sample.canvas").to_vec()],
            |b| converted(&text(b), nex_redraw::Format::Canvas),
        ),
        Reader::new("json", samples(&[JSON]), |b| data(b, Json, "$..x[?@.y]")),
        Reader::new("yaml", samples(&[YAML]), |b| data(b, Yaml, "$.more[0].x")),
        Reader::new("toml", samples(&[TOML]), |b| data(b, Toml, "$.items[*].n")),
        Reader::new("xml", samples(&[XML]), |b| data(b, Xml, "//c/..")),
        Reader::new(
            "query",
            samples(&[
                "$..x[?(@.y[0] == 1 && @.z != 'a')]['y', 0, 1:5:2, *]",
                "count(//a/*[position() < 3 and contains(name(), 'b')]/@x) + 1",
            ]),
            query,
        ),
        Reader::new(
            "schema",
            samples(&[
                r##"{"type": "object", "properties": {"name": {"type": "string", "pattern": "^a+$", "format": "email"}, "list": {"items": {"$ref": "#/$defs/n"}, "maxItems": 3}}, "$defs": {"n": {"type": ["number", "null"], "multipleOf": 0.5}}, "required": ["none"]}"##,
            ]),
            |b| {
                let tree = nex_data::parse(JSON, Json).expect("the sample");
                let fetch: nex_data::schema::Fetch = Arc::new(|_: &str| Err("none".into()));
                nex_data::schema::check(&tree, &text(b), None, fetch, 50).is_ok()
            },
        ),
        Reader::new(
            "document",
            vec![
                MARKDOWN.into(),
                utf16("one\r\ntwo\u{1F600}\r\n"),
                b"caf\xE9 na\xEFve\r\nna \x93quoted\x94\n".to_vec(),
                "日本語\nテキスト\n".into(),
                b"\x93\xFA\x96\x7B\x8C\xEA\r\n".to_vec(),
            ],
            document,
        ),
        Reader::new("encrypted", vec![age(false), age(true)], |b| {
            nex_core::age::decrypt(b, "pw").is_ok()
        }),
        Reader::new("notebook", samples(&[NOTEBOOK]), notebook),
        Reader::new("session-xml", samples(&[SESSION]), |b| {
            nex_session::npp::from_xml(&text(b), |_| None).is_some()
        }),
        Reader::new(
            "session-json",
            vec![nex_session::npp::from_xml(SESSION, |_| None)
                .expect("the sample")
                .to_json()
                .into()],
            |b| match nex_session::Session::from_json(&text(b), "id") {
                Some(s) => {
                    nex_session::npp::to_xml(&s, false);
                    true
                }
                None => false,
            },
        ),
        Reader::new("log", samples(&[LOG]), |b| {
            nex_log::tail::parse_text(&text(b), 1_766_585_420, 3600);
            true
        }),
        Reader::new("http", samples(&[HTTP]), http),
        Reader::new("curl", samples(&[CURL]), |b| {
            nex_http::curl::from_curl(&text(b)).is_ok_and(|c| !c.to_http().is_empty())
        }),
        Reader::new(
            "spelling",
            samples(&[&format!("{AFF}\n====\n{DIC}")]),
            spelling,
        ),
        Reader::new("editorconfig", samples(&[EDITORCONFIG]), editorconfig),
        Reader::new("extension", vec![archive()], |b| {
            nex_ext::archive::files(b).is_ok()
        }),
        Reader::new("extension-manifest", samples(&[MANIFEST]), |b| {
            nex_ext::Manifest::from_toml(&text(b)).is_ok()
        }),
        Reader::new("theme", samples(&[THEME]), |b| {
            nex_ext::ThemeFamily::parse(&text(b)).is_ok()
        }),
        Reader::new("language", samples(&[LANGUAGE]), |b| {
            nex_ext::LanguageConfig::parse(&text(b), Path::new("/x")).is_ok()
        }),
        Reader::new("snippets", samples(&[SNIPPETS]), |b| {
            nex_ext::snippets::parse(&text(b), Path::new("toy.json")).is_ok()
        }),
        Reader::new(
            "styles",
            vec![include_bytes!("../../../resources/npp/stylers.model.xml").to_vec()],
            |b| nex_syntax::StyleSheet::parse(&text(b)).is_ok(),
        ),
    ])
}
