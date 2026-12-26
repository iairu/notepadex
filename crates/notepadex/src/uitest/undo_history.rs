//! Undo goes on after a restart, and what was deleted is on the disk
//! encrypted only.

use super::driver::Ui;
use super::isolated;
use crate::resources::cmd::*;
use crate::vault;
use egui::vec2;
use nex_session::store::{config_dir, Store};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const DELETED: &str = "typed and deleted";

fn start() -> Ui {
    let args = vec!["-multiInst".into()];
    Ui::launched(false, args, vec2(1000.0, 700.0), 0.25)
}

/// Ends the program and starts it again, once every document has its steps.
fn restart(mut ui: Ui) -> Ui {
    end(&mut ui);
    drop(ui);
    let mut ui = start();
    until_back(&mut ui);
    ui
}

fn end(ui: &mut Ui) {
    assert!(crate::platform::closing(ui.app(), false));
    eframe::App::on_exit(ui.app(), None);
}

fn until_back(ui: &mut Ui) {
    let began = Instant::now();
    let is_waiting = |ui: &mut Ui| {
        let app = ui.app();
        let mut ids = app.tabs.iter().map(|t| t.id);
        ids.any(|id| crate::undo_history::waiting(app, id).is_some())
    };
    while is_waiting(ui) {
        assert!(began.elapsed() < Duration::from_secs(60));
        ui.frame();
    }
}

/// The files with undo steps on the disk.
fn files() -> Vec<PathBuf> {
    let mut found = Vec::new();
    look(Store::open_default().unwrap().dir(), &mut |path| {
        if path.extension().is_some_and(|e| e == "undo") {
            found.push(path.to_owned());
        }
    });
    found
}

fn look(dir: &Path, each: &mut dyn FnMut(&Path)) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match e.path() {
            path if path.is_dir() => look(&path, each),
            path => each(&path),
        }
    }
}

fn is_readable(what: &str) -> bool {
    let mut found = false;
    look(&config_dir().unwrap(), &mut |path| {
        let bytes = std::fs::read(path).unwrap_or_default();
        found |= bytes.windows(what.len()).any(|w| w == what.as_bytes());
    });
    found
}

fn run(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, id);
    ui.settle();
}

fn write(ui: &mut Ui) {
    assert!(crate::session::write(ui.app(), true));
}

#[test]
fn undo_goes_on_after_a_restart() {
    isolated("undo_history::undo_goes_on_after_a_restart", || {
        vault::install();
        vault::set_master("first words").unwrap();
        let file = super::work_dir().join("saved.txt");
        std::fs::write(&file, "in the file\n").unwrap();
        let mut ui = start();
        ui.type_text("one two ");
        ui.app().doc().insert(DELETED);
        ui.app().doc().undo();
        // a saved file, which has steps too
        ui.app().open_path(&file);
        ui.settle();
        ui.app().doc().insert(DELETED);
        ui.app().doc().undo();
        ui.app().doc().insert("more ");
        run(&mut ui, IDM_FILE_SAVE);
        assert!(!ui.app().doc().is_dirty());

        for _ in 0..2 {
            ui = restart(ui);
            assert!(!is_readable(DELETED));
            assert_eq!(ui.app().tabs.len(), 2);
            let doc = ui.app().doc();
            assert_eq!(doc.text(), "more in the file\n");
            let state = (doc.is_dirty(), doc.can_undo(), doc.can_redo());
            assert_eq!(state, (false, true, false), "{:?}", files());
            let doc = &mut ui.app().tabs[0].doc;
            assert_eq!(doc.text(), "one two ");
            assert!(doc.is_dirty() && doc.can_undo() && doc.can_redo());
        }
        // by the menu's commands
        run(&mut ui, IDM_EDIT_UNDO);
        assert_eq!(ui.text(), "in the file\n");
        assert!(ui.app().doc().is_dirty());
        run(&mut ui, IDM_EDIT_REDO);
        assert!(!ui.app().doc().is_dirty());
        let doc = &mut ui.app().tabs[0].doc;
        assert!(doc.redo());
        assert_eq!(doc.text(), format!("one two {DELETED}"));
        while doc.undo() {}
        assert!(doc.text().is_empty() && !doc.is_dirty());

        // another program changes the file: its steps are of another text
        end(&mut ui);
        drop(ui);
        std::fs::write(&file, "in another file\n").unwrap();
        let mut ui = start();
        until_back(&mut ui);
        let doc = ui.app().doc();
        assert_eq!(doc.text(), "in another file\n");
        assert!(!doc.can_undo() && !doc.can_redo() && !doc.is_dirty());
        assert!(ui.app().tabs[0].doc.can_redo());
    });
}

#[test]
fn some_steps_are_not_stored() {
    isolated("undo_history::some_steps_are_not_stored", || {
        vault::install();
        // nothing that they could be encrypted with
        let mut ui = start();
        ui.app().doc().insert(DELETED);
        ui.app().doc().undo();
        ui.app().doc().insert("kept");
        write(&mut ui);
        assert!(is_readable("kept") && !is_readable(DELETED));
        assert!(files().is_empty());

        vault::set_master("first words").unwrap();
        crate::session::store_anew(ui.app());
        write(&mut ui);
        assert_eq!(files().len(), 1);
        // only what changed is written again
        let before = files();
        ui.app().new_document();
        ui.app().doc().insert("other");
        write(&mut ui);
        assert!(files().len() == 2 && files().contains(&before[0]));

        // a password-protected document without changes
        let password = nex_core::Encryption::new("secret", false);
        ui.app().doc().set_encryption(Some(password));
        ui.app().doc().mark_clean();
        write(&mut ui);
        assert_eq!(files(), before);

        // Preferences > Backup
        let page = crate::file_prefs::BACKUP;
        let prefs = ui.app().dialogs.preference_page_mut(page);
        prefs.set_checked("IDC_CHECK_KEEPUNDO", false);
        write(&mut ui);
        assert!(files().is_empty());
        let prefs = ui.app().dialogs.preference_page_mut(page);
        prefs.set_checked("IDC_CHECK_KEEPUNDO", true);
        write(&mut ui);
        assert_eq!(files().len(), 1);

        // damaged: the document opens without them
        std::fs::write(&files()[0], b"no steps").unwrap();
        ui.app().tabs[1].doc.set_encryption(None);
        ui.app().tabs[1].doc.mark_clean();
        let mut ui = restart(ui);
        let doc = &mut ui.app().tabs[0].doc;
        assert_eq!(doc.text(), "kept");
        assert!(!doc.can_undo());
    });
}

#[test]
fn undo_in_a_protected_document() {
    isolated("undo_history::undo_in_a_protected_document", || {
        // the password of the document is enough
        let mut ui = start();
        let doc = ui.app().doc();
        doc.set_encryption(Some(nex_core::Encryption::new("secret", false)));
        for i in 0..3000 {
            doc.insert(&format!("{i} {}", "x".repeat(300)));
        }
        doc.insert(DELETED);
        doc.undo();
        let text = doc.text();
        end(&mut ui);
        drop(ui);
        assert!(files().len() > 2 && !is_readable(DELETED) && !is_readable("xxxxxxxx"));

        // not unlocked yet: they stay
        let mut ui = start();
        let is_asked = |ui: &Ui| super::master_password::shows(ui, "has unsaved changes");
        super::master_password::until(&mut ui, "asked", |ui| is_asked(ui));
        write(&mut ui);
        assert!(files().len() > 2);
        ui.type_text("secret");
        super::master_password::click(&mut ui, "OK");
        ui.settle();
        until_back(&mut ui);
        let doc = ui.app().doc();
        assert!(doc.text() == text && doc.is_dirty());
        assert!(doc.redo() && doc.text().ends_with(DELETED));
        while doc.undo() {}
        assert!(doc.text().is_empty());

        // the changes are deleted, and their steps with them
        ui.app().doc().insert(DELETED);
        end(&mut ui);
        drop(ui);
        let mut ui = start();
        super::master_password::until(&mut ui, "asked", |ui| is_asked(ui));
        let kept = crate::session::sealed(ui.app()).next().unwrap().clone();
        assert!(!files().is_empty());
        crate::session::forget_sealed(ui.app(), &kept);
        write(&mut ui);
        assert!(files().is_empty());
    });
}
