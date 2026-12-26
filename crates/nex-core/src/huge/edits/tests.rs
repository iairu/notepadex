use super::super::tests::{all, check, Rng, Temp};
use super::*;

/// What a program that keeps every change has written.
struct Keeper {
    bytes: Vec<u8>,
    count: u64,
}

impl Keeper {
    fn new(doc: &mut HugeDoc) -> Keeper {
        let mut bytes = Vec::new();
        doc.head().unwrap().write(&mut bytes).unwrap();
        doc.checkpoint();
        let mut k = Keeper { bytes, count: 0 };
        k.keep(doc);
        k
    }

    fn keep(&mut self, doc: &mut HugeDoc) {
        for e in doc.take_edits() {
            e.write(&mut self.bytes).unwrap();
            self.count += 1;
        }
    }

    fn saving(&mut self, count: u64, stamp: Stamp) {
        let saving = Edit::Saving { count, stamp };
        saving.write(&mut self.bytes).unwrap();
    }

    /// The document after a crash, and whether it goes on as it was kept.
    fn doc(&self) -> (HugeDoc, bool) {
        match Kept::read(&self.bytes).unwrap().recover() {
            Recovered::Document { doc, count, whole } => {
                assert!(whole);
                assert!(count.is_none_or(|n| n == self.count));
                (counted(doc), count.is_some())
            }
            Recovered::Saved => panic!("saved"),
            Recovered::Missing(e) => panic!("{e}"),
            Recovered::Changed(_) => panic!("changed"),
        }
    }
}

fn counted(mut doc: HugeDoc) -> HugeDoc {
    while !doc.snapshot().index.done() {
        std::thread::yield_now();
    }
    doc.settle();
    doc
}

fn text(lines: usize) -> Vec<u8> {
    (0..lines)
        .flat_map(|i| format!("line {i} of the file\n").into_bytes())
        .collect()
}

fn replace_all(doc: &mut HugeDoc, what: &str, with: &str) {
    let s = doc.snapshot();
    let q = Query::new(what, true, false, false, s.codec()).unwrap();
    let with = Replacement::new(with, &q, s.codec());
    let new = s
        .replace_all(&q, &with, 0..s.len(), 1_000_000, &Progress::default())
        .unwrap();
    doc.apply(new.0);
}

/// Anything done to a document comes back, with its undo steps, whatever
/// was done before and in between: also after saves.
#[test]
fn comes_back_after_anything() {
    for seed in 1..12 {
        let mut rng = Rng(seed * 7919);
        let file = Temp::new(&format!("again{seed}"), &text(30_000));
        let mut doc = file.open();
        doc.replace(5..5, "x", true);
        let mut keeper = Keeper::new(&mut doc);
        for step in 0..150 {
            let len = doc.snapshot().len();
            match rng.below(24) {
                0..8 => {
                    let at = doc.sel.caret;
                    doc.replace(at..at, ["a", "b\n"][rng.below(2) as usize], true);
                }
                8..13 => {
                    let a = rng.below(len + 1);
                    let b = (a + rng.below(100_000) * rng.below(2)).min(len);
                    doc.replace(a..b, ["", "new\n", "z"][rng.below(3) as usize], false);
                }
                13..18 => {
                    doc.undo();
                }
                18..21 => {
                    doc.redo();
                }
                21 => replace_all(&mut doc, "9 of", "nine\n of"),
                22 => {
                    doc.group(true);
                    for _ in 0..3 {
                        doc.replace(0..1, "group", false);
                    }
                    doc.group(false);
                }
                _ => {
                    keeper.keep(&mut doc);
                    let count = keeper.count;
                    doc.save_begins();
                    let (state, mut stamp) = (doc.state(), None);
                    doc.snapshot()
                        .save_telling(&file.0, &Progress::default(), |s| stamp = Some(s))
                        .unwrap();
                    // typed while it is being saved
                    let saved = all(&doc);
                    if rng.below(2) == 0 {
                        doc.replace(3..9, "meanwhile", false);
                        keeper.keep(&mut doc);
                    }
                    // the crash comes before the save was noticed
                    keeper.saving(count, stamp.unwrap());
                    if saved == all(&doc) {
                        let kept = Kept::read(&keeper.bytes).unwrap();
                        assert!(matches!(kept.recover(), Recovered::Saved));
                    } else {
                        assert!(all(&keeper.doc().0) == all(&doc));
                    }
                    doc.mark_saved(state, &file.0, stamp);
                    if !doc.is_dirty() {
                        doc.replace(0..0, "after", false);
                    }
                    keeper = Keeper::new(&mut doc);
                }
            }
            keeper.keep(&mut doc);
            if step % 10 == 9 && doc.is_dirty() {
                let want = all(&doc);
                let (mut again, as_kept) = keeper.doc();
                assert!(as_kept && again.is_dirty());
                check(&again, &want);
                // back to the file and forth
                while again.is_dirty() && again.undo() {}
                assert!(all(&again) == std::fs::read(&file.0).unwrap());
                while again.redo() {}
                // it goes on from there
                if rng.below(3) == 0 {
                    let (again, _) = keeper.doc();
                    doc = again;
                }
            }
        }
    }
}

#[test]
fn what_was_cut_short_is_left_out() {
    let file = Temp::new("cut", &text(100));
    let mut doc = file.open();
    doc.replace(0..4, "LINE", false);
    let mut keeper = Keeper::new(&mut doc);
    let first = (keeper.bytes.len(), all(&doc));
    doc.replace(0..0, "more", false);
    keeper.keep(&mut doc);
    for n in 0..keeper.bytes.len() {
        let Some(kept) = Kept::read(&keeper.bytes[..n]) else {
            continue;
        };
        match kept.recover() {
            Recovered::Document { doc, whole, count } => {
                assert!(n >= first.0 && all(&doc) == first.1);
                assert_eq!((whole, count.is_some()), (n == first.0, n == first.0));
            }
            Recovered::Saved => assert!(n < first.0),
            _ => panic!("{n}"),
        }
    }
    // damaged bytes: anything but a crash
    let mut rng = Rng(5);
    for _ in 0..3000 {
        let mut bytes = keeper.bytes.clone();
        let at = rng.below(bytes.len() as u64) as usize;
        bytes[at] = rng.below(256) as u8;
        if let Some(kept) = Kept::read(&bytes) {
            let _ = kept.recover();
        }
    }
}

#[test]
fn a_file_changed_meanwhile() {
    let old = text(5000);
    let file = Temp::new("meanwhile", &old);
    let mut doc = file.open();
    doc.replace(0..4, "FIRST", false);
    doc.replace(20..20, "second", false);
    let keeper = Keeper::new(&mut doc);

    // longer: the changes are where they were
    let grown = [&old[..], b"appended\n"].concat();
    std::fs::write(&file.0, &grown).unwrap();
    let (again, as_kept) = keeper.doc();
    assert!(!as_kept);
    check(&again, &[&all(&doc)[..], b"appended\n"].concat());

    // another file
    std::fs::write(&file.0, text(5001).to_ascii_uppercase()).unwrap();
    let kept = Kept::read(&keeper.bytes).unwrap();
    let Recovered::Changed(Some(text)) = kept.recover() else {
        panic!("not told");
    };
    assert_eq!(text, "[byte 0]\nFIRST\n\n[byte 20]\nsecond");

    std::fs::remove_file(&file.0).unwrap();
    let kept = Kept::read(&keeper.bytes).unwrap();
    assert!(matches!(kept.recover(), Recovered::Missing(_)));
}

#[test]
fn encodings() {
    for encoding in [
        Encoding::Utf16LeBom,
        Encoding::Utf8Bom,
        Encoding::CodePage(1250),
    ] {
        let bytes = encode(&"\u{161}\u{10d} one\r\ntwo\r\n".repeat(50_000), encoding);
        let file = Temp::new(&format!("kept{encoding:?}"), &bytes);
        let mut doc = HugeDoc::open(&file.0, Some(encoding)).unwrap();
        doc.replace(200..210, "\u{17e}\r\n\u{161}", false);
        let keeper = Keeper::new(&mut doc);
        let (again, _) = keeper.doc();
        let doc = counted(doc);
        assert_eq!((again.encoding(), again.eol), (encoding, Eol::Windows));
        assert!(all(&again) == all(&doc));
        assert_eq!(again.snapshot().lines(), doc.snapshot().lines());
    }
}
