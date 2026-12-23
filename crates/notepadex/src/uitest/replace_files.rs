//! Replace in Files, from the Find dialog to its undo.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::resources::cmd::*;
use std::path::Path;
use std::time::{Duration, Instant};

/// Clicks what has this label, or starts with it.
fn press(ui: &mut Ui, label: &str) {
    let seen = ui.seen();
    let at = seen
        .iter()
        .rfind(|s| s.enabled && s.label.starts_with(label))
        .unwrap_or_else(|| {
            let all: Vec<_> = seen.iter().map(|s| &s.label).collect();
            panic!("no {label} in {all:?}")
        })
        .rect
        .center();
    ui.click_at(at);
}

fn wait(ui: &mut Ui, text: &str) {
    let started = Instant::now();
    loop {
        ui.settle();
        if ui
            .seen()
            .iter()
            .any(|s| s.label.contains(text) || s.value.contains(text))
        {
            return;
        }
        if started.elapsed() > Duration::from_secs(20) {
            let all: Vec<_> = ui.seen().into_iter().map(|s| s.label + &s.value).collect();
            panic!("no \"{text}\" in {all:#?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// With NOTEPADEX_SHOTS set, pictures of the steps (PPM) go to that folder.
fn picture(ui: &mut Ui, name: &str, dark: bool) {
    let Some(dir) = std::env::var_os("NOTEPADEX_SHOTS") else {
        return;
    };
    ui.settle();
    let p = ui.picture();
    let mut out = format!("P6 {} {} 255\n", p.size[0], p.size[1]).into_bytes();
    out.extend(p.px.iter().flat_map(|c| [c[0], c[1], c[2]]));
    let name = format!("{name}{}.ppm", if dark { "-dark" } else { "" });
    std::fs::write(Path::new(&dir).join(name), out).unwrap();
}

fn replaces_and_undoes(dark: bool) {
    let dir = work_dir().join("project");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let open = dir.join("open.txt");
    let main = dir.join("src").join("main.rs");
    let notes = dir.join("notes.md");
    let read = |p: &Path| std::fs::read_to_string(p).unwrap();
    let code = "fn main() {\n    let color = pick_color(\"red\");\n    draw(color);\n}\n";
    let text = "# Colors\n\nEvery color has a name.\n";
    std::fs::write(&open, "a color\n").unwrap();
    std::fs::write(&main, code).unwrap();
    std::fs::write(&notes, text).unwrap();
    let files = [open.clone()];
    let mut ui = Ui::sized(dark, &files, egui::vec2(1400.0, 900.0));
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, IDM_SEARCH_FINDINFILES);
    ui.settle();
    let find = &mut ui.app().dialogs.find;
    find.set_text("IDFINDWHAT", "color");
    find.set_text("IDREPLACEWITH", "colour");
    find.set_text("IDD_FINDINFILES_DIR_COMBO", dir.display().to_string());
    find.set_text("IDD_FINDINFILES_FILTERS_COMBO", "*.*");
    find.set_checked("IDD_FINDINFILES_RECURSIVE_CHECK", true);
    find.set_checked("IDMATCHCASE", true);
    ui.settle();
    press(&mut ui, "Replace in Files");
    // nothing is changed before the button is pressed
    wait(&mut ui, "5 matches in 3 files (3 files searched)");
    picture(&mut ui, "preview", dark);
    assert_eq!((read(&main).as_str(), read(&notes).as_str()), (code, text));
    assert!(!ui.app().replace_files.can_undo());
    // but the last line
    press(&mut ui, "Replace in line 3");
    press(&mut ui, "Replace 4 matches in 3 files");
    wait(&mut ui, "Replaced 4 matches in 3 files. 1 of them is open");
    picture(&mut ui, "done", dark);
    let shown: Vec<bool> = [&main, &notes]
        .iter()
        .map(|p| read(p).contains("colour"))
        .collect();
    assert_eq!(shown, [true, true]);
    assert_eq!(
        read(&main).matches("colour").count() + read(&notes).matches("colour").count(),
        3
    );
    assert_eq!(
        (ui.text().as_str(), read(&open).as_str()),
        ("a colour\n", "a color\n")
    );
    // Local History has them as they were
    let root = crate::local_history::root();
    for (path, was) in [(&main, code), (&notes, text)] {
        let all = crate::local_history::entries(&root, path);
        assert_eq!(all.len(), 1, "{path:?}");
        assert_eq!(all[0].source, "replace");
        assert_eq!(
            read(&crate::local_history::entry_path(&root, path, &all[0])),
            was
        );
    }
    press(&mut ui, "Undo");
    wait(&mut ui, "Undid the replacement of \"color\" in 3 files");
    picture(&mut ui, "undone", dark);
    assert_eq!((read(&main).as_str(), read(&notes).as_str()), (code, text));
    assert_eq!(ui.text(), "a color\n");
    assert!(!ui.app().doc().is_dirty());
    assert!(!ui.app().replace_files.can_undo());
}

#[test]
fn from_the_dialog_to_undo() {
    isolated("replace_files::from_the_dialog_to_undo", || {
        replaces_and_undoes(false)
    });
}

#[test]
fn in_the_dark() {
    isolated("replace_files::in_the_dark", || replaces_and_undoes(true));
}
