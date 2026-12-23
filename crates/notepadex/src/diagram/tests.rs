use super::*;
use nex_core::Document;

#[test]
fn knows_the_files() {
    for (name, kind) in [
        ("a.drawio", Some(true)),
        ("A.DIO", Some(true)),
        ("a.drawio.xml", Some(true)),
        ("a.excalidraw", Some(false)),
        ("a.excalidraw.json", Some(false)),
        ("a.xml", None),
        ("a.json", None),
    ] {
        assert_eq!(kind_of(name), kind, "{name}");
    }
}

#[test]
fn commands_have_their_own_numbers() {
    let mut ids: Vec<i32> = palette_entries().map(|(_, id)| id).collect();
    let n = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), n);
    assert!(ids.iter().all(|id| handles(*id)));
}

#[test]
fn writes_only_what_differs() {
    for (old, new) in [
        ("abc", "abc"),
        ("abc", "aXc"),
        ("aaa", "aaaa"),
        ("aaaa", "aa"),
        ("", "x"),
        ("x", ""),
        // the same first or last byte, another letter
        ("a\u{e9}b", "a\u{e8}b"),
        ("\u{e9}", "\u{129}"),
        ("one\r\ntwo\r\n", "one\r\n2\r\n"),
    ] {
        let mut doc = Document::new();
        doc.set_text(old);
        replace(&mut doc, new);
        assert_eq!(doc.text(), new, "{old:?}");
        if old != new {
            doc.undo();
            assert_eq!(doc.text(), old);
        }
    }
}

#[test]
fn exports_open_as_what_they_are() {
    let fonts = Arc::new(fonts::Widths::new(None)) as Fonts;
    for (drawio, text) in [
        (
            true,
            include_str!("../../../nex-diagram/tests/sample.drawio"),
        ),
        (
            false,
            include_str!("../../../nex-diagram/tests/sample.excalidraw"),
        ),
    ] {
        let doc = Doc::parse(text, drawio, fonts.clone()).unwrap();
        let svg = picture(doc.get(), &fonts, &[]).unwrap();
        let image = pixels(&svg).unwrap();
        let back = image::load_from_memory(&png(&image).unwrap()).unwrap();
        assert_eq!(back.width() as usize, image.resolution()[0]);
        let colours: HashSet<[u8; 4]> = back.into_rgba8().pixels().map(|p| p.0).collect();
        assert!(colours.len() > 50, "{}", colours.len());
        let pdf = crate::umlet::pdf(&svg, "t", None).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
    }
}
