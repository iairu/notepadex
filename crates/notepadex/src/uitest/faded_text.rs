//! Preferences > Editing 1 > Show saved or committed text in partial opacity: which text is
//! drawn fainter, as it is typed, saved and committed.

use super::driver::Ui;
use super::{isolated, work_dir, Problems};
use crate::editing_prefs::EDITING1;
use crate::faded_text::{ITEMS, LIST, OPACITY};
use egui::Shape;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

fn git(dir: &Path, args: &[&str]) -> bool {
    let user = ["-c", "user.name=a", "-c", "user.email=a@b"];
    let mut run = Command::new("git");
    run.arg("-C").arg(dir).args(user).args(args);
    run.output().is_ok_and(|o| o.status.success())
}

/// How opaque `word` is drawn (its faintest letter).
fn opacity(ui: &Ui, word: &str) -> Option<f32> {
    fn look(s: &Shape, word: &str, found: &mut Vec<f32>) {
        match s {
            Shape::Vec(all) => all.iter().for_each(|s| look(s, word, found)),
            Shape::Text(t) => {
                let Some(at) = t.galley.text().find(word) else {
                    return;
                };
                let sections = t.galley.job.sections.iter().filter(|s| {
                    let r = &s.byte_range;
                    r.start.0 < at + word.len() && r.end.0 > at
                });
                found.extend(sections.map(|s| {
                    let a = f32::from(s.format.color.a()) / 255.0;
                    a * t.opacity_factor
                }));
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    for s in &ui.h.output().shapes {
        look(&s.shape, word, &mut found);
    }
    found.into_iter().reduce(f32::min)
}

fn choose(ui: &mut Ui, item: usize) {
    let page = ui.app().dialogs.preference_page_mut(EDITING1);
    page.selected.insert(LIST.into(), item);
    ui.settle();
}

/// The words of `words` that are faded.
fn faded<'a>(ui: &Ui, words: &[&'a str], wrong: &mut Problems) -> Vec<&'a str> {
    let mut out = Vec::new();
    for w in words {
        match opacity(ui, w) {
            Some(o) if (o - OPACITY).abs() < 0.01 => out.push(*w),
            Some(1.0) => {}
            o => wrong.check(false, || format!("{w} is drawn with {o:?}")),
        }
    }
    out
}

/// Frames until it is known what is committed.
fn known(ui: &mut Ui) {
    let began = Instant::now();
    while ui.app().tab().view.faded.is_none() {
        assert!(began.elapsed() < Duration::from_secs(20), "it is not known");
        std::thread::sleep(Duration::from_millis(10));
        ui.frame();
    }
    ui.settle();
}

/// Frames until typing has paused, and what was typed is compared.
fn pause(ui: &mut Ui) {
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(20));
        ui.frame();
    }
    known(ui);
}

fn insert(ui: &mut Ui, before: &str, text: &str) {
    let all = ui.text();
    let at = all.find(before).map_or(all.len(), |n| n);
    let at = all[..at].chars().count();
    ui.app().doc().set_caret(at, false);
    ui.type_text(text);
}

#[test]
fn only_what_is_new_stands_out() {
    isolated("faded_text::only_what_is_new_stands_out", || {
        let dir = work_dir().join("repo");
        std::fs::create_dir_all(&dir).unwrap();
        let words = [
            "alpha", "bravo", "two", "charlie", "words", "echo", "golf", "delta",
        ];
        // (wrapped, and what is new is in a row after the first)
        let long = format!("charlie {}golf", "words ".repeat(40));
        let text = format!("alpha\n\nbravo\n\n{long}\n");
        let files = [dir.join("note.md"), dir.join("note.txt")];
        for f in &files {
            std::fs::write(f, &text).unwrap();
        }
        if !(git(&dir, &["init", "-q"]) && git(&dir, &["add", "."])) {
            return; // no git here
        }
        assert!(git(&dir, &["commit", "-qm", "x"]));
        // "two" is saved, but not committed
        for f in &files {
            std::fs::write(f, text.replace("bravo", "bravo two")).unwrap();
        }
        let mut wrong = Problems::default();
        // (in live editing the lines are drawn in two ways: as they look, and
        // the one with the caret as its source; and both in a font of the
        // document's own)
        for (file, markdown, live, font) in [
            (&files[0], true, false, false),
            (&files[0], true, true, false),
            (&files[0], true, true, true),
            (&files[1], false, false, false),
        ] {
            let mut ui = Ui::sized(false, std::slice::from_ref(file), egui::vec2(800.0, 500.0));
            ui.app().settings.word_wrap = true;
            ui.app().live_markdown.set_all(live);
            if font && !super::document_font::choose_any(&mut ui) {
                continue;
            }
            choose(&mut ui, 1);
            known(&mut ui);
            let what = format!("markdown {markdown}, live {live}, font {font}");
            // typed, but not saved: seen at once, before it is compared
            insert(&mut ui, "golf", "echo ");
            for (word, want) in [("echo", 1.0), ("golf", OPACITY), ("two", 1.0)] {
                let is = opacity(&ui, word);
                let ok = is.is_some_and(|o| (o - want).abs() < 0.01);
                wrong.check(ok, || format!("{what}, typed: {word} {is:?}, not {want}"));
            }
            insert(&mut ui, "nothing", "\ndelta");
            pause(&mut ui);
            for at in ["alpha", "echo", "two"] {
                // the caret in one line and in another
                let place = ui.text().find(at).unwrap();
                ui.app().doc().set_caret(place, false);
                for (item, name) in ITEMS.iter().enumerate() {
                    choose(&mut ui, item);
                    known_or_off(&mut ui, item, markdown);
                    ui.shot(&format!("faded-{markdown}-{live}-{font}-{at}-{item}"));
                    let want: &[&str] = match item {
                        1 => &["alpha", "bravo", "charlie", "words", "golf"],
                        2 => &["alpha", "bravo", "two", "charlie", "words", "golf"],
                        3 if markdown => &["alpha", "bravo", "charlie", "words", "golf"],
                        4 if markdown => &["alpha", "bravo", "two", "charlie", "words", "golf"],
                        _ => &[],
                    };
                    let is = faded(&ui, &words, &mut wrong);
                    wrong.check(is == want, || {
                        format!("{what}, caret at {at}, {name}: {is:?}, not {want:?}")
                    });
                }
            }
            // saved: that stands back as well
            choose(&mut ui, 2);
            ui.app().doc().mark_clean();
            ui.settle();
            let is = faded(&ui, &words, &mut wrong);
            wrong.check(is == words, || format!("{what}, saved: {is:?}"));
            // brought back with changes nobody knows the place of
            ui.app().doc().mark_restored_unsaved();
            ui.settle();
            let is = faded(&ui, &words, &mut wrong);
            wrong.check(is.is_empty(), || format!("{what}, restored: {is:?}"));
        }
        wrong.finish();
    });
}

fn known_or_off(ui: &mut Ui, item: usize, markdown: bool) {
    if item == 1 || (item == 3 && markdown) {
        known(ui);
    }
}

/// A document without a file is not saved, and in no commit.
#[test]
fn a_new_document_is_as_usual() {
    isolated("faded_text::a_new_document_is_as_usual", || {
        let mut ui = Ui::sized(false, &[], egui::vec2(800.0, 500.0));
        ui.app().doc().set_text("alpha");
        ui.app().doc().mark_clean();
        for item in 0..ITEMS.len() {
            choose(&mut ui, item);
            assert_eq!(opacity(&ui, "alpha"), Some(1.0), "{}", ITEMS[item]);
        }
    });
}

/// The list in Preferences, to look at.
#[test]
fn the_list_is_on_its_page() {
    isolated("faded_text::the_list_is_on_its_page", || {
        let mut ui = Ui::sized(false, &[], egui::vec2(1100.0, 800.0));
        let page = crate::dialogs::PREFERENCE_PAGES
            .iter()
            .position(|(t, _)| *t == EDITING1)
            .unwrap();
        ui.app().dialogs.open_preference(page, None, 0.0);
        choose(&mut ui, 3);
        ui.shot("faded-preferences");
        let there = ui.seen().iter().any(|s| {
            s.label
                .contains("saved or committed text in partial opacity")
        });
        assert!(there, "not on the page");
    });
}
