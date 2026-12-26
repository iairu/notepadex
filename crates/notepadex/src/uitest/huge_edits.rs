//! Unsaved changes of files that stay on the disk
//! ([`crate::huge_view::kept`]): they are back after the program ended
//! without a word.

use super::driver::Ui;
use super::session::keep_session;
use crate::huge_view::{kept, seen, CMD_ON_DEMAND};
use crate::resources::cmd::*;
use egui::vec2;
use nex_session::store::{Store, EDITS};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const LINE: &str = "0123456789\n";

pub fn open(files: &[PathBuf]) -> Ui {
    let mut ui = Ui::sized(false, files, vec2(1000.0, 700.0));
    keep_session(&mut ui);
    ui.settle();
    ui
}

/// A window with one file, on demand.
fn start(name: &str) -> (Ui, PathBuf) {
    let file = super::work_dir().join(name);
    std::fs::write(&file, LINE.repeat(5000)).unwrap();
    (on_demand(&file), file)
}

/// A window with `file`, on demand.
pub fn on_demand(file: &Path) -> Ui {
    let mut ui = open(&[file.to_path_buf()]);
    run(&mut ui, CMD_ON_DEMAND);
    assert!(ui.app().tabs[0].doc.is_outside());
    ui
}

fn run(ui: &mut Ui, id: i32) {
    ui.app().pending_commands.push(id);
    ui.settle();
}

fn until(ui: &mut Ui, what: &str, done: impl Fn(&mut Ui) -> bool) {
    let began = Instant::now();
    while !done(ui) {
        assert!(began.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(5));
        ui.frame();
    }
}

/// The files with changes in the settings folder, without one that is still
/// being written: while that gets its name, Windows may list neither.
fn files() -> Vec<PathBuf> {
    let store = Store::open_default().unwrap();
    let sessions = std::fs::read_dir(store.dir()).into_iter().flatten();
    sessions
        .flatten()
        .filter_map(|e| std::fs::read_dir(e.path()).ok())
        .flat_map(|dir| dir.flatten().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().contains(&format!(".{EDITS}")))
        .filter(|p| p.extension().is_none_or(|e| e != "tmp"))
        .collect()
}

/// Ends the window as a crash does, once its session and its changes are
/// stored: nobody is asked and nothing is saved.
fn end(mut ui: Ui) {
    stored(&mut ui);
}

/// Goes on until the session and the changes are stored.
pub fn stored(ui: &mut Ui) {
    until(ui, "stored", |ui| crate::session::is_stored(ui.app()));
    // (another thread writes them, which would still do so after a crash)
    kept::flush(ui.app());
}

/// A crash, and the next start.
fn crash(ui: Ui) -> Ui {
    end(ui);
    // (the lock of the session goes with the program)
    open(&[])
}

pub fn rows(ui: &mut Ui) -> Vec<String> {
    seen(ui.app(), 0).rows
}

pub fn save(ui: &mut Ui) {
    run(ui, IDM_FILE_SAVE);
    until(ui, "saved", |ui| {
        !crate::huge_view::saving(ui.app(), 0) && !ui.app().tabs[0].doc.is_dirty()
    });
}

/// The text of the message box.
fn told(ui: &mut Ui) -> String {
    assert_eq!(ui.dialogs(), ["Unsaved changes"]);
    let seen = ui.seen();
    seen.iter().map(|s| format!("{s:?}\n")).collect()
}

fn text(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap()
}

#[test]
fn back_after_a_crash() {
    super::isolated("huge_edits::back_after_a_crash", || {
        let (mut ui, file) = start("crash.txt");
        assert!(files().is_empty());
        ui.type_text("typed ");
        assert_eq!(rows(&mut ui)[0], "typed 0123456789");
        until(&mut ui, "kept", |_| files().len() == 1);

        let mut ui = crash(ui);
        assert!(ui.app().tabs[0].doc.is_dirty());
        assert_eq!(rows(&mut ui)[0], "typed 0123456789");
        assert_eq!(text(&file), LINE.repeat(5000));
        // it goes on in the same file, and undo is there
        ui.type_text("more ");
        let mut ui = crash(ui);
        assert_eq!(rows(&mut ui)[0], "typed more 0123456789");
        assert_eq!(files().len(), 1);
        run(&mut ui, IDM_EDIT_UNDO);
        run(&mut ui, IDM_EDIT_UNDO);
        assert_eq!(rows(&mut ui)[0], "0123456789");
        assert!(!ui.app().tabs[0].doc.is_dirty());
        run(&mut ui, IDM_EDIT_REDO);

        // saved: nothing is kept any more, and what comes next is
        save(&mut ui);
        until(&mut ui, "removed", |_| files().is_empty());
        assert_eq!(text(&file), format!("typed {}", LINE.repeat(5000)));
        ui.type_text("again ");
        let mut ui = crash(ui);
        assert_eq!(rows(&mut ui)[0], "typed again 0123456789");

        // back to before the save, which the file does not have any more
        run(&mut ui, IDM_EDIT_UNDO);
        assert!(!ui.app().tabs[0].doc.is_dirty());
        drop(crash(ui));
        assert_eq!(text(&file), format!("typed {}", LINE.repeat(5000)));
        assert!(super::take_outside().is_empty());
    });
}

#[test]
fn undone_over_a_save() {
    super::isolated("huge_edits::undone_over_a_save", || {
        let (mut ui, file) = start("undo.txt");
        run(&mut ui, IDM_EDIT_SELECTALL);
        ui.type_text("short");
        save(&mut ui);
        assert_eq!(text(&file), "short");
        run(&mut ui, IDM_EDIT_UNDO);
        assert!(ui.app().tabs[0].doc.is_dirty());
        // the old text is nowhere else by now
        let mut ui = crash(ui);
        assert_eq!(rows(&mut ui)[0], "0123456789");
        save(&mut ui);
        assert_eq!(text(&file), LINE.repeat(5000));
    });
}

#[test]
fn closed_without_saving() {
    super::isolated("huge_edits::closed_without_saving", || {
        let (mut ui, _) = start("closed.txt");
        ui.type_text("typed ");
        until(&mut ui, "kept", |_| files().len() == 1);
        let id = ui.app().tabs[0].id;
        ui.app().remove_tab(id);
        until(&mut ui, "removed", |_| files().is_empty());
    });
}

/// View > Clone to Other View, and the first of the two is closed.
#[test]
fn a_clone_keeps_the_changes() {
    super::isolated("huge_edits::a_clone_keeps_the_changes", || {
        let (mut ui, _) = start("clone.txt");
        ui.type_text("typed ");
        run(&mut ui, IDM_VIEW_CLONE_TO_ANOTHER_VIEW);
        assert_eq!(ui.app().tabs.len(), 2);
        let owner = ui.app().tabs.iter().find(|t| !t.split.shadow).unwrap().id;
        ui.app().remove_tab(owner);
        ui.settle();
        assert!(ui.app().tabs[0].doc.is_dirty());
        assert_eq!(rows(&mut ui)[0], "typed 0123456789");
        let mut ui = crash(ui);
        assert_eq!(rows(&mut ui)[0], "typed 0123456789");
    });
}

#[test]
fn another_program_changed_the_file() {
    super::isolated("huge_edits::another_program_changed_the_file", || {
        let (mut ui, file) = start("changed.txt");
        ui.type_text("typed ");
        end(ui);
        std::fs::write(&file, "another text\n".repeat(4000)).unwrap();
        let mut ui = open(&[]);
        let message = told(&mut ui);
        assert!(message.contains("changed.txt"), "{message}");
        let tabs = &ui.app().tabs;
        assert_eq!(tabs.len(), 2);
        assert!(!tabs[0].doc.is_dirty());
        assert_eq!(tabs[1].doc.text(), "[byte 0]\ntyped ");
        assert_eq!(text(&file), "another text\n".repeat(4000));
        // out of the way, but there
        let left = files();
        assert!(left.len() == 1 && left[0].to_string_lossy().ends_with(".damaged"));
    });
}

/// The file is away for a while: the changes wait for it.
#[test]
fn a_missing_file() {
    super::isolated("huge_edits::a_missing_file", || {
        let (mut ui, file) = start("missing.txt");
        ui.type_text("typed ");
        end(ui);
        let away = file.with_extension("away");
        std::fs::rename(&file, &away).unwrap();
        let mut ui = open(&[]);
        assert!(told(&mut ui).contains("missing.txt"));
        end(ui);
        assert_eq!(files().len(), 1);
        std::fs::rename(&away, &file).unwrap();
        let mut ui = open(&[]);
        until(&mut ui, "open", |ui| {
            ui.app().tabs.iter().any(|t| t.doc.is_dirty())
        });
        let i = ui.app().tabs.iter().position(|t| t.doc.is_dirty()).unwrap();
        ui.settle();
        assert_eq!(seen(ui.app(), i).rows[0], "typed 0123456789");
    });
}

/// Whether the key in the file is sealed.
fn is_sealed() -> bool {
    let files = files();
    let bytes = std::fs::read(&files[0]).unwrap_or_default();
    files.len() == 1 && bytes.get(12..20) == Some(b"NEXSEAL1")
}

#[test]
fn behind_a_master_password() {
    super::isolated("huge_edits::behind_a_master_password", || {
        crate::vault::install();
        let (mut ui, _) = start("secret.txt");
        ui.type_text("typed ");
        until(&mut ui, "kept", |_| files().len() == 1);
        assert!(!is_sealed());

        // set while the program runs
        crate::vault::set_master("words").unwrap();
        crate::session::store_anew(ui.app());
        until(&mut ui, "sealed", |_| is_sealed());
        let mut ui = crash(ui);
        assert_eq!(rows(&mut ui)[0], "typed 0123456789");

        // written without one, and found after it was set
        crate::vault::remove_master("words").unwrap();
        crate::session::store_anew(ui.app());
        until(&mut ui, "readable", |_| !files().is_empty() && !is_sealed());
        crate::vault::set_master("words").unwrap();
        let mut ui = crash(ui);
        until(&mut ui, "sealed", |_| is_sealed());
        assert_eq!(rows(&mut ui)[0], "typed 0123456789");

        // not entered: the session waits, and nothing readable is written
        until(&mut ui, "stored", |ui| crate::session::is_stored(ui.app()));
        kept::flush(ui.app());
        crate::vault::forget();
        ui.type_text("more ");
        crate::session::store_anew(ui.app());
        for _ in 0..20 {
            ui.frame();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(is_sealed());
        drop(ui);
        let store = Store::open_default().unwrap();
        assert!(store.previous().is_none());
        assert_eq!(store.locked().len(), 1);
    });
}
