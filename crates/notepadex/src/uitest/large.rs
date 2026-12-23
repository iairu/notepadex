//! Large files: highlighting, folding and macros in those the editor loads
//! and in those that stay on the disk ([`crate::huge_view`]).

use super::driver::Ui;
use crate::macros::Times;
use crate::resources::cmd::*;
use egui::vec2;
use std::time::{Duration, Instant};

const ITEM: &str = "pub fn item() -> u32 {\n    // a note\n    let s = \"text\";\n    7\n}\n\n";

fn open(name: &str, text: &str) -> Ui {
    let file = super::work_dir().join(name);
    std::fs::write(&file, text).unwrap();
    Ui::sized(false, &[file], vec2(1000.0, 700.0))
}

/// Draws until `done`, for what is made in the background.
fn until(ui: &mut Ui, what: &str, done: impl Fn(&mut Ui) -> bool) {
    let began = Instant::now();
    while !done(ui) {
        assert!(began.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(5));
        ui.frame();
    }
}

fn run(ui: &mut Ui, id: i32) {
    ui.app().pending_commands.push(id);
    ui.settle();
}

#[test]
fn in_the_editor() {
    super::isolated("large::in_the_editor", || {
        // above what is parsed as a whole
        let n = (17 << 20) / ITEM.len();
        let mut ui = open("large.rs", &ITEM.repeat(n));
        until(&mut ui, "folds", |ui| {
            let folds = &ui.app().tabs[0].view.folds;
            folds.as_ref().is_some_and(|f| f.2.is_header(0))
        });
        let middle = n / 2 * 6;
        let doc = &mut ui.app().tabs[0].doc;
        let at = doc.line_start(middle + 1);
        doc.set_caret(at, false);
        ui.app().tabs[0].view.reveal_caret = true;
        ui.settle();
        // typing leaves the colours and the folds where they belong
        ui.type_text("x");
        let app = ui.app();
        let theme = app.extensions.store.theme();
        let lang = nex_core::lang::detect(std::path::Path::new("a.rs"));
        app.syntax.wait(lang, &app.tabs[0].doc);
        let (id, doc) = (app.tabs[0].id, &app.tabs[0].doc);
        let runs = app
            .syntax
            .lines(id, lang, doc, theme, middle, middle + 4, &|_| 0..usize::MAX);
        assert!(runs.iter().all(|l| !l.is_empty()), "{runs:?}");
        run(&mut ui, IDM_VIEW_FOLD_CURRENT);
        assert!(ui.app().tabs[0].doc.is_folded(middle));
        assert!(super::take_outside().is_empty());
    });
}

#[test]
fn on_the_disk() {
    super::isolated("large::on_the_disk", || {
        let mut ui = open("huge.rs", &ITEM.repeat(5000));
        run(&mut ui, crate::huge_view::CMD_ON_DEMAND);
        let see = |ui: &mut Ui| crate::huge_view::seen(ui.app(), 0);
        assert_eq!(see(&mut ui).rows[0], "pub fn item() -> u32 {");
        until(&mut ui, "colours", |ui| see(ui).colors > 10);
        assert!(see(&mut ui).headers.contains(&0));

        // the block of the caret
        run(&mut ui, IDM_VIEW_FOLD_CURRENT);
        let now = see(&mut ui);
        assert_eq!(
            now.rows[..3],
            ["pub fn item() -> u32 {", "", "pub fn item() -> u32 {"]
        );
        run(&mut ui, IDM_VIEW_UNFOLD_CURRENT);
        assert_eq!(see(&mut ui).rows[1], "    // a note");

        // a macro: `//` before the line, and down to the next item
        run(&mut ui, IDM_MACRO_STARTRECORDINGMACRO);
        ui.type_text("//");
        ui.key(egui::Modifiers::NONE, egui::Key::Home);
        for _ in 0..6 {
            ui.key(egui::Modifiers::NONE, egui::Key::ArrowDown);
        }
        run(&mut ui, IDM_MACRO_STOPRECORDINGMACRO);
        let ctx = ui.h.ctx.clone();
        ui.app().run_macro(&ctx, 0, Times::Count(2));
        ui.settle();
        let rows = see(&mut ui).rows;
        let changed: Vec<usize> = (0..rows.len())
            .filter(|i| rows[*i].starts_with("//"))
            .collect();
        assert_eq!(changed, [0, 6, 12]);
        // played twice, undone at once
        run(&mut ui, IDM_EDIT_UNDO);
        let rows = see(&mut ui).rows;
        assert!(rows[0].starts_with("//") && !rows[6].starts_with("//"));
        // to the end of the file
        ui.app().run_macro(&ctx, 0, Times::UntilEnd);
        ui.settle();
        assert!(ui.app().tabs[0].doc.is_dirty());
        assert!(super::take_outside().is_empty());
    });
}
