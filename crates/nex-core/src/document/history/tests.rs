use super::*;

/// The same numbers on every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below.max(1) as u64) as usize
    }
}

const NO_LIMIT: usize = usize::MAX;

/// A document that settles once its edits weigh `at`.
fn doc(text: &str, limit: usize, at: usize) -> Document {
    let mut d = Document::from_bytes(text.as_bytes());
    d.settled.test_limits = Some((limit, at));
    d
}

/// One random edit: typing, replacing, erasing, or some at once.
fn edit(d: &mut Document, dice: &mut Dice) {
    const TEXTS: [&str; 6] = ["a", "é", "\n", "word ", "漢字\r\n", ""];
    let len = d.len_chars();
    match dice.roll(5) {
        0 | 1 => d.type_text(["x", "ř", " "][dice.roll(3)]),
        2 => {
            let a = dice.roll(len + 1);
            d.replace_range(a, a + dice.roll(6), TEXTS[dice.roll(6)]);
        }
        3 => {
            d.begin_undo_group();
            for _ in 0..dice.roll(4) {
                let a = dice.roll(d.len_chars() + 1);
                d.replace_range(a, a + dice.roll(3), TEXTS[dice.roll(6)]);
            }
            d.end_undo_group();
        }
        _ => {
            d.extra.clear();
            let p = dice.roll(len + 1);
            d.sel = Selection {
                anchor: p,
                caret: p,
            };
        }
    }
}

#[test]
fn undo_and_redo_go_through_settled_steps() {
    for seed in 1..60 {
        let mut dice = Dice(seed * 7919);
        // one document that settles all the time, and one that never does
        let mut d = doc("first line\nsecond é line\n", NO_LIMIT, 1 + dice.roll(9000));
        let mut plain = doc("first line\nsecond é line\n", NO_LIMIT, NO_LIMIT);
        for _ in 0..120 {
            match dice.roll(8) {
                0 | 1 => {
                    for _ in 0..dice.roll(25) {
                        d.undo();
                    }
                }
                2 => {
                    for _ in 0..dice.roll(25) {
                        d.redo();
                    }
                }
                3 => d.mark_clean(),
                _ => {
                    for _ in 0..dice.roll(12) {
                        edit(&mut d, &mut dice);
                    }
                }
            }
        }
        // back to the start and forth again: every state in between twice
        let end = d.text();
        let mut states = vec![(end.clone(), d.is_dirty())];
        while d.undo() {
            states.push((d.text(), d.is_dirty()));
        }
        assert_eq!(d.text(), "first line\nsecond é line\n");
        assert!(!d.can_undo());
        while states.len() > 1 {
            assert_eq!((d.text(), d.is_dirty()), states.pop().unwrap());
            assert!(d.redo());
        }
        assert!(d.text() == end);
        assert!(d.settled.epoch > 0);

        // the same edits undo to the same places, however they are kept
        let mut at = Dice(seed);
        let mut d = doc("first line\nsecond é line\n", NO_LIMIT, 3000);
        for _ in 0..80 {
            // each a step of its own: where typing is cut may differ
            let (a, n, t) = (at.roll(40), at.roll(4), ["", "q", "zz\n"][at.roll(3)]);
            for d in [&mut d, &mut plain] {
                d.sel = Selection::default();
                d.replace_range(a, a + n, t);
            }
        }
        loop {
            let (a, b) = (d.undo(), plain.undo());
            assert_eq!((a, d.text(), d.sel), (b, plain.text(), plain.sel));
            if !a {
                break;
            }
        }
        loop {
            let (a, b) = (d.redo(), plain.redo());
            assert_eq!((a, d.text(), d.sel), (b, plain.text(), plain.sel));
            if !a {
                break;
            }
        }
    }
}

#[test]
fn followers_of_the_text_see_the_edits_across_a_new_buffer() {
    for seed in 1..60 {
        let mut dice = Dice(seed * 104_729);
        let mut d = doc("one\ntwo\nthree\nfour\n", NO_LIMIT, NO_LIMIT);
        for _ in 0..dice.roll(20) {
            edit(&mut d, &mut dice);
        }
        let then = d.text_state();
        let old = d.rope().clone();
        for _ in 0..dice.roll(12) {
            edit(&mut d, &mut dice);
        }
        d.settle();
        for _ in 0..dice.roll(12) {
            // (past its own steps, undo starts one more buffer)
            if dice.roll(4) == 0 && d.buffer.peek_undo_stack().is_some() {
                d.undo();
            } else {
                edit(&mut d, &mut dice);
            }
        }
        let new = d.rope().clone();

        let mut text = old.to_string();
        for (o, n) in d.edits_since(&then).unwrap().into_iter().rev() {
            text.replace_range(o, &new.to_string()[n]);
        }
        assert_eq!(text, new.to_string());

        let Some(c) = d.change_since(&then) else {
            assert_eq!(old.to_string(), new.to_string());
            continue;
        };
        let mut text = old.to_string();
        text.replace_range(c.start..c.old_end, &new.to_string()[c.start..c.new_end]);
        assert_eq!(text, new.to_string());
        let point = |r: &Rope, at| {
            let p = r.offset_to_point(at);
            (p.row as usize, p.column as usize)
        };
        assert_eq!(c.start_point, point(&new, c.start));
        assert_eq!(c.old_end_point, point(&old, c.old_end));
        assert_eq!(c.new_end_point, point(&new, c.new_end));

        // two buffers on, it cannot be told any more
        d.settle();
        assert!(d.change_since(&then).is_none() && !d.is_state(&then));
        assert!(d.edits_since(&then).is_none());
    }
}

#[test]
fn what_is_tied_to_the_text_moves_to_the_new_buffer() {
    let mut d = doc("a\nb\nc\nd\ne\nf\n", NO_LIMIT, NO_LIMIT);
    d.toggle_bookmark(2);
    d.set_folded(3, true);
    d.hide_lines(4, 5);
    d.add_mark(1, 2, 3);
    d.set_ranges(7, &[(4, 5)]);
    let line = d.line_mark(1);
    let place = d.text_mark(6);
    d.replace_range(0, 0, "new\n");
    let (marks, changed) = (d.all_marks(), d.changed_lines());
    d.settle();
    assert_eq!((d.all_marks(), d.changed_lines()), (marks, changed));
    d.replace_range(0, 0, "é\n");
    d.settle();
    d.settle();
    assert_eq!(d.bookmarks().collect::<Vec<_>>(), [4]);
    assert!(d.is_folded(5));
    assert_eq!(d.hidden_ranges(), [(6, 7)]);
    assert_eq!(d.all_marks(), [(1, 8, 9)]);
    assert_eq!(d.ranges(7), [(10, 11)]);
    assert_eq!((d.line_of_mark(&line), d.pos_of_mark(&place)), (3, 12));
}

#[test]
fn the_oldest_steps_are_forgotten_at_the_limit() {
    let mut d = doc("", 20_000, 5000);
    for i in 0..2000 {
        d.insert(&format!("{i}\n"));
    }
    assert!(d.settled.bytes <= 20_000);
    let end = d.text();
    let mut steps = 0;
    while d.undo() {
        steps += 1;
    }
    assert!((50..500).contains(&steps), "{steps}");
    // the text as it was saved first is not one undo comes back to
    assert!(!d.text().is_empty() && d.is_dirty());
    while d.redo() {
        steps -= 1;
    }
    assert!(steps == 0 && d.text() == end);

    // saving at the oldest state that is left, it is one
    while d.undo() {}
    d.mark_clean();
    d.redo();
    assert!(d.is_dirty() && d.undo() && !d.is_dirty());

    // a step larger than the limit can still be undone
    let mut d = doc("", 1000, 1000);
    d.insert(&"x".repeat(5000));
    d.insert("y");
    d.settle();
    d.replace_range(0, 5001, "");
    d.settle();
    assert!(d.undo());
    assert_eq!(d.len_chars(), 5001);
}

#[test]
fn edits_of_others_end_the_settled_steps_only() {
    let mut d = doc("text", NO_LIMIT, NO_LIMIT);
    d.insert("1");
    d.settle();
    d.insert("2");
    d.apply_remote_edits(&[(0..0, "far ".to_string())]);
    assert_eq!(d.text(), "far 12text");
    assert!(d.undo());
    assert_eq!(d.text(), "far 1text");
    assert!(!d.undo() && d.is_dirty());
    assert!(d.redo());
    assert_eq!(d.text(), "far 12text");
}

#[test]
fn line_breaks_come_back_as_they_were() {
    let mut d = doc("a\r\nb\r\n", NO_LIMIT, NO_LIMIT);
    d.replace_range(0, 3, "");
    d.convert_eol(Eol::Mac);
    d.settle();
    while d.undo() {}
    assert_eq!(d.rope().to_string(), "a\r\nb\r\n");
}

#[test]
fn marks_found_before_a_new_buffer_go_in_after_it() {
    let mut d = doc("ab\nab\nab\n", NO_LIMIT, NO_LIMIT);
    let find = |d: &Document| crate::SearchText::new(d).marks(&[(0, 2), (6, 8)], true);
    let (found, late) = (find(&d), find(&d));
    assert!(d.put_marks(1, find(&d)));
    d.replace_range(0, 0, "é\n");
    d.settle();
    d.replace_range(0, 0, "x");
    assert_eq!(d.all_marks(), [(1, 3, 5), (1, 9, 11)]);
    d.clear_marks(None);
    assert!(d.put_marks(1, found));
    assert_eq!(d.all_marks(), [(1, 3, 5), (1, 9, 11)]);
    assert_eq!(d.bookmarks().collect::<Vec<_>>(), [1, 3]);
    d.settle();
    assert!(!d.put_marks(1, late), "too old");
}

#[test]
fn replacing_many_settles_too() {
    let mut d = doc("ab ab ab", NO_LIMIT, 1);
    d.insert("1");
    d.replace_many(&[(1..2, "x".into()), (4..6, String::new())]);
    d.insert("2");
    let end = d.text();
    while d.undo() {}
    assert_eq!(d.text(), "ab ab ab");
    assert!(d.redo());
    // what is redone is gone once something else is done
    d.replace_many(&[(0..1, "y".into())]);
    assert!(!d.can_redo() && d.text() != end);
    while d.undo() {}
    assert_eq!(d.text(), "ab ab ab");
}

/// Prints what a long day of typing takes: `cargo test --release -p
/// nex-core typing_all_day -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn typing_all_day() {
    let resident = || {
        let s = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
        let pages = s.split(' ').nth(1).and_then(|p| p.parse::<usize>().ok());
        pages.unwrap_or(0) * 4096 / 1024 / 1024
    };
    for (name, settles) in [("settling", true), ("not settling", false)] {
        let before = resident();
        let mut d = Document::new();
        if !settles {
            d.settled.test_limits = Some((NO_LIMIT, NO_LIMIT));
        }
        let mut slowest = Duration::ZERO;
        let begun = std::time::Instant::now();
        for i in 0..200_000 {
            let at = std::time::Instant::now();
            d.type_text(if i % 6 == 5 { " " } else { "x" });
            slowest = slowest.max(at.elapsed());
        }
        println!(
            "{name}: {} MB more, {:?} in all, slowest key {slowest:?}, settled steps {} in {} bytes",
            resident().saturating_sub(before),
            begun.elapsed(),
            d.settled.undo.len(),
            d.settled.bytes,
        );
    }
}

#[test]
fn saved_while_the_buffer_is_replaced() {
    let mut d = Document::from_bytes(b"text\n");
    d.settled.test_limits = Some((usize::MAX, 20_000));
    d.insert("saved ");
    let (content, mark) = d.begin_save().unwrap();
    let epoch = d.epoch();
    for _ in 0..200 {
        d.insert("x ");
    }
    assert!(d.epoch() > epoch + 1);
    assert!(d.finish_save(&mark) && d.is_dirty());
    assert_eq!(content.to_bytes().unwrap(), b"saved text\n");
    for _ in 0..200 {
        assert!(d.is_dirty() && d.undo());
    }
    assert_eq!((d.text().as_str(), d.is_dirty()), ("saved text\n", false));
    assert!(d.undo() && d.is_dirty());
}

/// What a new run makes of the document: opened from its text again, with
/// its undo steps. `files`: what is stored already.
fn restarted(d: &mut Document, files: &mut HashMap<PartKey, Vec<u8>>) -> Document {
    let mut new = Document::from_text(&d.text());
    new.settled.test_limits = d.settled.test_limits;
    if d.is_dirty() {
        new.mark_dirty();
    }
    let Some(parts) = d.history_parts(&|key| files.contains_key(key)) else {
        return new;
    };
    let mut stored = HashMap::new();
    let mut list = Vec::new();
    for part in parts {
        let key = part.key.clone();
        let old = files.get(&key).cloned();
        let bytes = part.into_bytes().or(old).unwrap();
        list.push(bytes.clone());
        stored.insert(key, bytes);
    }
    *files = stored;
    let history = StoredHistory::read(&list).unwrap();
    let place = new.history_place().unwrap();
    assert!(history.fits(&place));
    assert!(new.bring_back_history(history, &place));
    new
}

/// Both go through the same states, there and back.
fn same_history(a: &mut Document, b: &mut Document) {
    let same = |a: &Document, b: &Document| {
        assert_eq!(a.text(), b.text());
        assert_eq!((a.sel, &a.extra), (b.sel, &b.extra));
        assert_eq!(a.is_dirty(), b.is_dirty());
        assert_eq!((a.can_undo(), a.can_redo()), (b.can_undo(), b.can_redo()));
    };
    let mut undone = 0;
    while a.undo() {
        assert!(b.undo());
        same(a, b);
        undone += 1;
    }
    assert!(!b.undo());
    for _ in 0..undone {
        assert!(a.redo() && b.redo());
        same(a, b);
    }
    while a.redo() {
        assert!(b.redo());
        same(a, b);
    }
    assert!(!b.redo());
}

#[test]
fn the_steps_are_there_after_a_restart() {
    for seed in 1..30 {
        let mut dice = Dice(seed * 6151);
        let at = [NO_LIMIT, 1 + dice.roll(9000)][dice.roll(2)];
        let mut d = doc("first line\nsecond é line\n", NO_LIMIT, at);
        let mut files = HashMap::new();
        for _ in 0..12 {
            for _ in 0..dice.roll(30) {
                match dice.roll(9) {
                    0 | 1 => drop(d.undo()),
                    2 => drop(d.redo()),
                    3 => d.mark_clean(),
                    _ => edit(&mut d, &mut dice),
                }
            }
            let state = (d.text(), d.revision(), d.is_dirty());
            let mut new = restarted(&mut d, &mut files);
            // storing changes nothing
            assert_eq!(state, (d.text(), d.revision(), d.is_dirty()));
            // (there is nothing to put a caret of a document back to that
            // was only clicked in)
            (new.sel, new.extra) = (d.sel, d.extra.clone());
            if dice.roll(3) == 0 {
                // the run after that has them from this one
                d = new;
                files.clear();
            } else {
                let mut twice = restarted(&mut new, &mut HashMap::new());
                same_history(&mut new, &mut twice);
            }
        }
        let mut new = restarted(&mut d, &mut files);
        (new.sel, new.extra) = (d.sel, d.extra.clone());
        same_history(&mut d, &mut new);
    }
}

#[test]
fn typing_goes_on_before_the_steps_are_back() {
    let mut d = Document::from_text("one");
    d.set_caret(3, false);
    d.insert(" two");
    d.insert(" three");
    d.undo();
    let parts = d.history_parts(&|_| false).unwrap();
    let parts: Vec<_> = parts.into_iter().filter_map(|p| p.into_bytes()).collect();
    let read = || StoredHistory::read(&parts).unwrap();

    let mut new = Document::from_text("one two");
    new.mark_dirty();
    let place = new.history_place().unwrap();
    new.set_caret(0, false);
    new.type_text("zero ");
    assert!(new.bring_back_history(read(), &place));
    assert!(!new.can_redo());
    assert!(new.undo() && new.text() == "one two" && new.is_dirty());
    assert!(new.undo() && new.text() == "one" && !new.is_dirty());
    assert!(!new.can_undo());
    assert!(new.redo() && new.redo() && !new.can_redo());
    assert_eq!(new.text(), "zero one two");

    // an unmodified document stays one, and saving counts
    let mut new = Document::from_text("one two");
    let place = new.history_place().unwrap();
    assert!(new.bring_back_history(read(), &place));
    assert!(!new.is_dirty() && new.can_redo());
    assert!(new.undo() && new.is_dirty());
    assert!(new.redo() && !new.is_dirty());
    // it has its steps
    assert!(!new.bring_back_history(read(), &place));

    // another text
    let mut other = Document::from_text("one 2");
    let place = other.history_place().unwrap();
    assert!(!read().fits(&place));
    // another document
    assert!(!other.bring_back_history(read(), &new_place("one two")));
    other.insert("x");
    assert!(other.history_place().is_none());
}

fn new_place(text: &str) -> HistoryPlace {
    Document::from_text(text).history_place().unwrap()
}

#[test]
fn only_what_is_new_is_stored_again() {
    let mut d = doc("", NO_LIMIT, 40_000);
    for i in 0..4000 {
        d.insert(&format!("line {i} {}\n", "x".repeat(200)));
    }
    let keys = |d: &mut Document| -> Vec<PartKey> {
        let parts = d.history_parts(&|_| true).unwrap();
        parts.into_iter().map(|p| p.key).collect()
    };
    let before = keys(&mut d);
    assert!(before.len() > 3);
    d.insert("one more");
    let after = keys(&mut d);
    // the head, and the batch that was not full
    let new = after.iter().filter(|k| !before.contains(k)).count();
    assert!((1..=2).contains(&new), "{new}");
    // the same without a change
    assert_eq!(after, keys(&mut d));
    d.mark_clean();
    assert_ne!(after, keys(&mut d));
}

#[test]
fn no_more_than_the_newest_steps_are_stored() {
    let mut d = doc("", NO_LIMIT, 1);
    let large = "x".repeat(9 << 20);
    for _ in 0..5 {
        d.insert("a");
        d.insert(&large);
        d.select_all();
        d.insert("b");
    }
    let mut new = restarted(&mut d, &mut HashMap::new());
    let mut undone = 0;
    while new.undo() {
        assert!(d.undo());
        assert!(new.text() == d.text());
        undone += 1;
    }
    assert!((3..15).contains(&undone) && d.can_undo(), "{undone}");
}

#[test]
fn a_sleeping_document_is_not_woken_to_store_its_steps() {
    let mut d = Document::from_text("one");
    d.insert("two ");
    d.mark_clean();
    let bed = d.packer().unwrap().pack();
    assert!(d.sleep(bed).is_some());
    let mut new = restarted_asleep(&mut d);
    assert!(d.is_asleep());
    assert!(new.undo() && new.text() == "one" && new.is_dirty());
}

fn restarted_asleep(d: &mut Document) -> Document {
    let parts = d.history_parts(&|_| false).unwrap();
    let parts: Vec<_> = parts.into_iter().filter_map(|p| p.into_bytes()).collect();
    assert!(d.is_asleep());
    let mut new = Document::from_text("two one");
    let place = new.history_place().unwrap();
    let history = StoredHistory::read(&parts).unwrap();
    assert!(history.fits(&place) && new.bring_back_history(history, &place));
    new
}

#[test]
fn edits_of_others_are_not_stored() {
    let mut d = Document::from_text("one");
    d.insert("two ");
    d.apply_remote_edits(&[(0..0, "x".into())]);
    assert!(d.can_undo() && d.history_parts(&|_| false).is_none());
    assert!(Document::new().history_parts(&|_| false).is_none());
}

#[test]
fn a_damaged_history_is_none() {
    let mut d = Document::from_text("first é line");
    for i in 0..20 {
        d.set_caret(i % 7, false);
        d.insert("é漢");
    }
    let parts = d.history_parts(&|_| false).unwrap();
    let parts: Vec<_> = parts.into_iter().filter_map(|p| p.into_bytes()).collect();
    assert!(StoredHistory::read(&[]).is_none());
    let mut dice = Dice(77);
    let plain = lz4_flex::decompress_size_prepended(&parts[0]).unwrap();
    for _ in 0..3000 {
        let mut bytes = plain.clone();
        for _ in 0..1 + dice.roll(3) {
            let at = dice.roll(bytes.len());
            bytes[at] = dice.roll(256) as u8;
        }
        bytes.truncate(plain.len() - dice.roll(2) * dice.roll(plain.len()));
        let mut packed = lz4_flex::compress_prepend_size(&bytes);
        if dice.roll(4) == 0 {
            let at = dice.roll(packed.len());
            packed[at] = dice.roll(256) as u8;
        }
        // whatever it says, nothing panics
        if let Some(history) = StoredHistory::read(&[packed]) {
            let mut new = Document::from_text(&d.text());
            let place = new.history_place().unwrap();
            new.bring_back_history(history, &place);
            for _ in 0..30 {
                new.undo();
            }
            for _ in 0..30 {
                new.redo();
            }
        }
    }
}

/// How long storing the steps takes: `cargo test --release -p nex-core
/// storing_all_day -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn storing_all_day() {
    let mut d = Document::new();
    let mut have = std::collections::HashSet::new();
    let (mut slowest, mut slowest_write) = (Duration::ZERO, Duration::ZERO);
    let (mut all, mut bytes, mut stored) = (Duration::ZERO, 0, 0);
    for i in 0..200_000 {
        d.type_text(if i % 6 == 5 { " " } else { "x" });
        if i % 100 == 99 {
            let at = std::time::Instant::now();
            let parts = d.history_parts(&|key| have.contains(key)).unwrap();
            slowest = slowest.max(at.elapsed());
            all += at.elapsed();
            for part in parts {
                have.insert(part.key.clone());
                let at = std::time::Instant::now();
                if let Some(part) = part.into_bytes() {
                    (bytes, stored) = (bytes + part.len(), stored + 1);
                }
                slowest_write = slowest_write.max(at.elapsed());
            }
        }
    }
    println!(
        "2000 times: {:?} on average, slowest {slowest:?}, {stored} parts of {} KB, made on the \
         writing thread in up to {slowest_write:?}",
        all / 2000,
        bytes / 1024 / stored
    );
}

/// Who had the text as it was when a new buffer began still knows what
/// changed since, however much was edited before that.
#[test]
fn what_follows_the_text_goes_on_after_a_large_edit() {
    let mut d = doc(&"line\n".repeat(2_000), NO_LIMIT, 10_000);
    let old = d.text_state();
    let edits: Vec<_> = (0..2_000)
        .map(|l| (l * 5..l * 5, "x".to_string()))
        .collect();
    d.replace_many(&edits);
    let then = d.text_state();
    d.set_caret(3, false);
    d.type_text("é");
    assert!(d.settled.before.is_none() && d.epoch() == then.epoch + 1);
    let edits = d.edits_since(&then).unwrap();
    assert_eq!(edits, [(3..3, 3..5)]);
    let change = d.change_since(&then).unwrap();
    assert_eq!((change.start, change.old_end, change.new_end), (3, 3, 5));
    assert!(d.edits_since(&old).is_none(), "of the text before");
}
