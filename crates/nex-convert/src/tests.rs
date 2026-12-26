use super::*;

const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, b'I', b'H', b'D', b'R', 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, b'I', b'D', b'A', b'T',
    0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 5, 0, 1, 0xff, 0x56, 0xc7, 0x2f, 0x0d, 0, 0,
    0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
];
const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\" viewBox=\"0 0 40 20\"><rect width=\"40\" height=\"20\"/></svg>";
const FORMATS: [Format; 3] = [Format::Docx, Format::Epub, Format::Html];

fn exported(md: &str, format: Format) -> Output {
    let doc = markdown::read(md);
    let images = doc
        .image_sources()
        .into_iter()
        .map(|s| {
            let found = match s.as_str() {
                "missing.png" => Err("not found".to_string()),
                s if s.ends_with(".svg") => Ok(SVG.as_bytes().to_vec()),
                _ => Ok(PNG.to_vec()),
            };
            (s, found)
        })
        .collect();
    let assets = Assets {
        images: &images,
        diagram: &|_| Ok(SVG.to_string()),
        svg_to_png: &|_, _| Ok(PNG.to_vec()),
        to_png: &|_| Ok(PNG.to_vec()),
        fallback_title: "notes",
        now: "2026-01-01T00:00:00Z",
    };
    export(&doc, format, &assets).unwrap()
}

fn back(md: &str, format: Format) -> String {
    let out = exported(md, format);
    let import = import(&out.bytes, format).unwrap();
    import.to_markdown(&|n| n.to_string())
}

/// `md` comes back as it was from every format.
fn same(md: &str) {
    for f in FORMATS {
        let got = back(md, f);
        // a book and a page have a title
        let got = match got.strip_prefix("---\n") {
            Some(rest) if f != Format::Docx => rest.split_once("\n---\n").unwrap().1,
            _ => &got,
        };
        assert_eq!(got.trim(), md.trim(), "through {f:?}");
    }
}

#[test]
fn text_and_styles_come_back() {
    same("Some **bold**, *italic*, ***both***, ~~struck~~ and `code *x*`.");
    same("H<sub>2</sub>O, x<sup>2</sup>, <u>under</u>, <kbd>Ctrl</kbd>+<kbd>S</kbd>.");
    same("First line\\\nsecond line.");
    same("1 < 2 & 3 > 2, \\*stars\\*, snake_case, \\`tick\\`, a\\b.");
    same("- one\n\n1\\. not a list\n\n\\# not a heading");
    same("Žluťoučký kůň, 日本語, مرحبا, 😀.");
}

#[test]
fn links_and_headings_come_back() {
    same("# Top\n\nGo to [the end](#the-end) or [out](https://example.com/?a=1&b=2 \"A tip\").\n\n## The end\n\nHere.");
}

#[test]
fn lists_come_back() {
    same("- one\n- two\n  - deep\n    - deeper\n- three");
    same("7. seven\n8. eight\n   - mixed\n9. nine");
    same("- [x] done\n- [ ] open\n  - [x] below");
    same("1. first\n\n   more of it\n\n2. second");
    same("- item\n\n  ```\n  code in it\n  ```");
}

#[test]
fn two_lists_stay_two() {
    for f in FORMATS {
        let md = back("1. a\n2. b\n\ntext\n\n1. c\n2. d", f);
        assert_eq!(md.matches("1. ").count(), 2, "{f:?}: {md}");
    }
}

#[test]
fn tables_come_back() {
    same("| A        |  B  |    C |\n| -------- | :-: | ---: |\n| **x**    |  1  | 2.50 |\n| a \\| b   |     |  `z` |".replace("a \\| b   |", "a \\| b |").replace("| A        |", "| A      |").replace("| -------- |", "| ------ |").replace("| **x**    |", "| **x**  |").as_str());
}

#[test]
fn quotes_code_and_rules_come_back() {
    same("> A quote.\n>\n> Of two paragraphs.");
    same("> [!TIP]\n> Try this.");
    same("```\na\n\n  b <c> & d\n```");
    same("above\n\n---\n\nbelow");
    same("Term\n: Its meaning");
}

#[test]
fn two_blocks_of_code_stay_two() {
    for f in FORMATS {
        let md = back("```\na\n```\n\n```\nb\n```", f);
        assert_eq!(md.matches("```").count(), 4, "{f:?}: {md}");
    }
}

#[test]
fn footnotes_come_back() {
    same("One[^1] and two[^2].\n\n[^1]: The *first*.\n\n    And more.\n\n[^2]: The second.");
}

#[test]
fn math_and_diagrams_come_back() {
    same("Inline $\\frac{a}{b}$ math.\n\n$$\nx^2\n$$");
    same("```mermaid\ngraph TD\n  A[\"x & y\"] --> B\n```");
}

#[test]
fn front_matter_comes_back() {
    let md =
        "---\ntitle: \"A: title\"\ndate: 2026-12-22\nauthor:\n  - Ada\n  - Grace\n---\n\nText.";
    for f in FORMATS {
        let doc = markdown::read(&back(md, f));
        assert_eq!(doc.meta.title.as_deref(), Some("A: title"), "{f:?}");
        assert_eq!(doc.meta.authors, ["Ada", "Grace"], "{f:?}");
        assert_eq!(doc.meta.date.as_deref(), Some("2026-12-22"), "{f:?}");
        assert_eq!(doc.blocks.len(), 1, "{f:?}");
    }
}

#[test]
fn pictures_are_in_the_file() {
    let md = "![A dot](a%20b.png)\n\n![Lines](d.svg) ![A dot](a%20b.png)";
    for f in FORMATS {
        let out = exported(md, f);
        assert!(out.warnings.is_empty(), "{f:?}: {:?}", out.warnings);
        let i = import(&out.bytes, f).unwrap();
        assert!(i.media.iter().any(|(_, b)| b == PNG), "{f:?}");
        assert_eq!(i.document.image_sources().len(), i.media.len(), "{f:?}");
        let text = i.to_markdown(&|n| format!("media/{n}"));
        assert_eq!(text.matches("![A dot](media/").count(), 2, "{f:?}: {text}");
    }
}

#[test]
fn a_missing_picture_is_told() {
    for f in FORMATS {
        let out = exported("![Gone](missing.png) text", f);
        assert_eq!(out.warnings.len(), 1, "{f:?}: {:?}", out.warnings);
        let md = import(&out.bytes, f).unwrap().to_markdown(&|n| n.into());
        assert!(md.contains("Gone"), "{f:?}: {md}");
    }
}

#[test]
fn the_page_needs_nothing_else() {
    let html = exported(
        "![x](a.png)\n\n$x$\n\n<script>alert(1)</script>\n\n[a](javascript:alert(1))",
        Format::Html,
    );
    let html = String::from_utf8(html.bytes).unwrap();
    assert!(html.contains("src=\"data:image/png;base64,"));
    for bad in ["<script", "<link", "@import", "url(", "javascript:"] {
        assert!(!html.contains(bad), "{bad}");
    }
}

#[test]
fn reads_pages_of_word() {
    let html = r##"<html><head><style>p.MsoNormal{margin:0}</style></head><body><div class=WordSection1>
<h1><b>Hello</b></h1><p class=MsoNormal>Text<a href="#_ftn1" name="_ftnref1" title=""><span>[1]</span></a> more<o:p></o:p></p>
</div><div><br clear=all><hr align=left size=1 width="33%">
<div id=ftn1><p class=MsoFootnoteText><a href="#_ftnref1" name="_ftn1" title=""><span>[1]</span></a> The note.</p></div></div></body></html>"##;
    let md = import(html.as_bytes(), Format::Html)
        .unwrap()
        .to_markdown(&|n| n.into());
    assert_eq!(md.trim(), "# Hello\n\nText[^1] more\n\n[^1]: The note.");
}

fn docx(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut z = package::Builder::new();
    for (name, xml) in parts {
        z.add(name, xml.as_bytes()).unwrap();
    }
    z.finish().unwrap()
}

#[test]
fn reads_changes_and_fields_of_word() {
    let body = r##"<w:document xmlns:w="w"><w:body>
<w:p><w:r><w:t xml:space="preserve">Kept </w:t></w:r><w:del><w:r><w:delText>gone</w:delText></w:r></w:del><w:ins><w:r><w:t>added</w:t></w:r></w:ins></w:p>
<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> HYPERLINK "https://a.example/" \o "Tip" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>site</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
<w:tbl><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>wide</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
</w:body></w:document>"##;
    let md = import(&docx(&[("word/document.xml", body)]), Format::Docx)
        .unwrap()
        .to_markdown(&|n| n.into());
    assert_eq!(
        md.trim(),
        "Kept added\n\n[site](https://a.example/)\n\n| a    | b   |\n| ---- | --- |\n| wide |     |"
    );
}

#[test]
fn other_files_are_told_apart() {
    let old = import(&[0xd0, 0xcf, 0x11, 0xe0, 0, 0], Format::Docx).unwrap_err();
    assert!(old.contains(".docx"), "{old}");
    assert!(import(b"hello", Format::Docx).is_err());
    assert!(import(b"hello", Format::Epub).is_err());
    assert!(import(&docx(&[("a.txt", "x")]), Format::Docx).is_err());
    assert!(import(&docx(&[("a.txt", "x")]), Format::Epub).is_err());
}

/// Damaged files give an error or some of the text, never a crash.
#[test]
fn damaged_files_do_not_crash() {
    let md = "# A\n\n- a\n  1. b\n\n| a | b |\n|---|---|\n| $x^2$ | c[^1] |\n\n[^1]: n\n\n> q\n\n![i](a.png)";
    let doc = String::from_utf8(
        package::Package::open(&exported(md, Format::Docx).bytes)
            .unwrap()
            .bytes("word/document.xml")
            .unwrap(),
    )
    .unwrap();
    let html = String::from_utf8(exported(md, Format::Html).bytes).unwrap();
    let mut seed = 7u64;
    let mut next = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    // tags taken out or put elsewhere
    let mut shuffled = |s: &str| {
        let mut tags: Vec<&str> = s.split_inclusive('>').collect();
        for _ in 0..5 {
            let t = tags.remove(next(tags.len()));
            if next(2) == 0 {
                tags.insert(next(tags.len()), t);
            }
        }
        tags.concat()
    };
    for _ in 0..150 {
        let _ =
            import(shuffled(&html).as_bytes(), Format::Html).map(|i| i.to_markdown(&|n| n.into()));
        let bytes = docx(&[("word/document.xml", &shuffled(&doc))]);
        let _ = import(&bytes, Format::Docx).map(|i| i.to_markdown(&|n| n.into()));
    }
    for f in [Format::Docx, Format::Epub] {
        let bytes = exported(md, f).bytes;
        for _ in 0..150 {
            let mut b = bytes.clone();
            for _ in 0..4 {
                let at = next(b.len());
                b[at] = next(256) as u8;
            }
            let _ = import(&b, f).map(|i| i.to_markdown(&|n| n.into()));
        }
    }
}

/// Found by the damaged files (crates/nex-damaged): each table in another
/// doubled the time.
#[test]
fn tables_in_tables_of_a_formula() {
    let deep = 60;
    let html = format!(
        "<math>{}<mi>x</mi>{}</math>",
        "<mtable><mtr><mtd>".repeat(deep),
        "</mtd></mtr></mtable>".repeat(deep)
    );
    import(html.as_bytes(), Format::Html).unwrap();
}

#[test]
fn notes_keep_their_links() {
    let md = "[[A b#C|text]] ![[p.png|20]]\n\n| x |\n| - |\n| [[T\\|t]] |\n\n> [!tip] One\n> two\n> three\n";
    let doc = crate::markdown::read_notes(md);
    let shown = format!("{:?}", doc.blocks);
    for has in [
        "nex-wiki:A%20b%23C\"",
        "nex-wiki:p%2Epng",
        "nex-wiki:T\"",
        "Text(\"[!tip] One\"), Break, Text(\"two three\")",
    ] {
        assert!(shown.contains(has), "{has}: {shown}");
    }
    let plain = format!("{:?}", crate::markdown::read(md).blocks);
    assert!(plain.contains("Text(\"text \")"), "{plain}");
    assert!(plain.contains("[!tip] One two three"), "{plain}");
}

#[test]
fn tasks_without_a_list_marker() {
    let doc = crate::markdown::read("Today\n[x] done\n[ ] open\n    [ ] below\n");
    assert_eq!(
        crate::markdown_out::write(&doc).trim(),
        "Today\n\n- [x] done\n- [ ] open\n  - [ ] below"
    );
}

#[test]
fn only_tasks_have_no_bullets() {
    let html = exported("- plain\n- [ ] task\n\ntext\n\n[x] alone\n", Format::Html);
    let html = String::from_utf8(html.bytes).unwrap();
    let mixed = "<ul>\n<li>plain</li>\n<li class=\"task\"><input";
    assert!(html.contains(mixed), "{html}");
    let tasks = "<ul class=\"tasks\">\n<li class=\"task\"><input";
    assert!(html.contains(tasks), "{html}");
}
