//! Unsaved changes to password-protected documents: the session has them
//! encrypted, and asks for the password at the next start.

use super::driver::Ui;
use super::master_password::{click, readable, shows, until};
use egui::{vec2, Key, Modifiers};
use nex_core::{age, Encryption};
use nex_session::store::Store;
use std::path::{Path, PathBuf};

const SECRET: &str = "the vault opens at noon";
const PASSWORD: &str = "tr0ub4dor";

fn start(args: &[&Path]) -> Ui {
    let mut all = vec!["-multiInst".into()];
    all.extend(args.iter().map(|a| a.as_os_str().to_owned()));
    Ui::launched(false, all, vec2(1000.0, 700.0), 0.25)
}

/// A protected file on the disk.
fn protected(name: &str, text: &str) -> PathBuf {
    // (as tabs have it: the temporary folder of Windows can have a short name)
    let folder = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
    let path = folder.join(name);
    std::fs::write(
        &path,
        age::encrypt(text.as_bytes(), PASSWORD, false).unwrap(),
    )
    .unwrap();
    // as tabs have it: the temporary folder may have a short name on Windows
    nex_core::fs::canonicalize(&path).unwrap()
}

fn enter(ui: &mut Ui, password: &str) {
    ui.settle();
    ui.type_text(password);
    click(ui, "OK");
    ui.settle();
}

fn until_stored(ui: &mut Ui) {
    until(ui, "stored", |ui| crate::session::is_stored(ui.app()));
}

/// The program is gone without a chance to do anything.
fn crash(mut ui: Ui) {
    ui.app().session.desktop.release();
}

fn asks(ui: &mut Ui) -> bool {
    shows(ui, "has unsaved changes")
}

#[test]
fn changes_come_back_after_a_crash() {
    super::isolated("encryption::changes_come_back_after_a_crash", || {
        let file = protected("diary.txt", "Monday\n");
        let mut ui = start(&[&file]);
        until(&mut ui, "asked", |ui| shows(ui, "is encrypted"));
        enter(&mut ui, PASSWORD);
        assert_eq!(ui.text(), "Monday\n");
        ui.app().tabs[0].doc.insert(SECRET);
        until_stored(&mut ui);
        assert_eq!(readable(SECRET), [""; 0]);
        crash(ui);

        let mut ui = start(&[]);
        until(&mut ui, "asked", asks);
        ui.shot("unlock-unsaved");
        enter(&mut ui, "wrong");
        assert!(asks(&mut ui) && shows(&ui, "incorrect"));
        // it is still there after another crash
        until_stored(&mut ui);
        crash(ui);

        let mut ui = start(&[]);
        until(&mut ui, "asked", asks);
        enter(&mut ui, PASSWORD);
        let changed = format!("{SECRET}Monday\n");
        assert_eq!(ui.text(), changed);
        let doc = ui.app().doc();
        assert!(doc.is_dirty());
        assert_eq!(doc.path.as_deref(), Some(&*file));
        assert_eq!(doc.encryption(), Some(&Encryption::new(PASSWORD, false)));
        assert_eq!(ui.app().tabs.len(), 1);
        until_stored(&mut ui);
        assert_eq!(readable(SECRET), [""; 0]);

        // closing asks nothing, as for any other document
        assert!(crate::platform::closing(ui.app(), false));
        crash(ui);
        let mut ui = start(&[]);
        until(&mut ui, "asked", asks);
        enter(&mut ui, PASSWORD);
        let ctx = ui.h.ctx.clone();
        ui.app()
            .run_command(&ctx, crate::resources::cmd::IDM_FILE_SAVE);
        until(&mut ui, "saved", |ui| !ui.app().doc().is_dirty());
        let saved = std::fs::read(&file).unwrap();
        assert!(!age::is_armored(&saved));
        assert_eq!(age::decrypt(&saved, PASSWORD).unwrap(), changed.as_bytes());
        until_stored(&mut ui);
        let session = Store::open_default().unwrap();
        let session = session.load(&ui.app().session.id).unwrap();
        assert!(session.tabs[0].text.is_none() && session.tabs[0].protected.is_none());
    });
}

#[test]
fn a_password_that_was_changed_or_set() {
    super::isolated("encryption::a_password_that_was_changed_or_set", || {
        let mut ui = start(&[]);
        ui.type_text(SECRET);
        until_stored(&mut ui);
        // a document without a file, whose text was stored before
        for password in ["first", PASSWORD] {
            let encryption = Some(Encryption::new(password, true));
            ui.app().tabs[0].doc.set_encryption(encryption);
            ui.frame();
            until_stored(&mut ui);
            assert_eq!(readable(SECRET), [""; 0]);
        }
        crash(ui);
        let mut ui = start(&[]);
        until(&mut ui, "asked", asks);
        enter(&mut ui, "first");
        assert!(shows(&ui, "incorrect"));
        enter(&mut ui, PASSWORD);
        assert_eq!(ui.text(), SECRET);
        assert!(ui.app().doc().encryption().unwrap().armor);

        // without one it is stored as any other
        ui.app().tabs[0].doc.set_encryption(None);
        ui.frame();
        until_stored(&mut ui);
        crash(ui);
        let mut ui = start(&[]);
        assert_eq!(ui.text(), SECRET);
        assert!(!asks(&mut ui) && !ui.app().doc().is_encrypted());
    });
}

#[test]
fn later_or_never() {
    super::isolated("encryption::later_or_never", || {
        let file = protected("diary.txt", "Monday\n");
        let mut ui = start(&[&file]);
        until(&mut ui, "asked", |ui| shows(ui, "is encrypted"));
        enter(&mut ui, PASSWORD);
        ui.app().tabs[0].doc.insert(SECRET);
        until_stored(&mut ui);
        crash(ui);

        let unlock = crate::encryption::CMD_UNLOCK_UNSAVED;
        let mut ui = start(&[]);
        until(&mut ui, "asked", asks);
        ui.key(Modifiers::NONE, Key::Escape);
        ui.settle();
        assert!(!asks(&mut ui) && crate::encryption::enabled(ui.app(), unlock));
        // the window goes on, and keeps it
        ui.type_text("something else");
        assert_eq!(ui.text(), "something else");
        until_stored(&mut ui);
        assert!(crate::platform::closing(ui.app(), false));
        crash(ui);

        let mut ui = start(&[]);
        until(&mut ui, "asked again", asks);
        ui.key(Modifiers::NONE, Key::Escape);
        ui.settle();
        assert_eq!(ui.text(), "something else");
        // whoever opens the file gets the changes
        ui.app().open_path(&file);
        until(&mut ui, "asked for the changes", asks);
        ui.key(Modifiers::NONE, Key::Escape);
        ui.settle();
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, unlock);
        until(&mut ui, "asked by the menu", asks);

        click(&mut ui, "Delete Changes…");
        ui.settle();
        ui.shot("delete-unsaved");
        click(&mut ui, "Cancel");
        ui.settle();
        assert!(asks(&mut ui));
        click(&mut ui, "Delete Changes…");
        ui.settle();
        click(&mut ui, "Delete");
        until(&mut ui, "the file is asked for", |ui| {
            shows(ui, "is encrypted")
        });
        assert!(!crate::encryption::enabled(ui.app(), unlock));
        enter(&mut ui, PASSWORD);
        assert_eq!(ui.text(), "Monday\n");
        until_stored(&mut ui);
        crash(ui);
        let mut ui = start(&[]);
        until(&mut ui, "asked for the file", |ui| {
            shows(ui, "is encrypted")
        });
        assert!(!asks(&mut ui));
    });
}
