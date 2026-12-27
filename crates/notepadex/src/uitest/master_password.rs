//! The master password in a settings folder without a credential store, as
//! on a stick.

use super::driver::Ui;
use crate::backup::{archive, restore::prepare, Part, Roots};
use crate::master_password::CMD_MASTER_PASSWORD;
use crate::passwords::{self, Kept};
use crate::vault::{self, Master, Opened};
use nex_session::store::{config_dir, Store};
use std::path::Path;
use std::time::{Duration, Instant};

const SECRET: &str = "the unsaved text of a letter";
const TOKEN: &str = "a-token-of-a-server";

/// The files of the settings folder that `what` can be read in.
pub(super) fn readable(what: &str) -> Vec<String> {
    fn look(dir: &Path, what: &str, found: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            if path.is_dir() {
                look(&path, what, found);
            } else if let Ok(bytes) = std::fs::read(&path) {
                if String::from_utf8_lossy(&bytes).contains(what) {
                    found.push(path.display().to_string());
                }
            }
        }
    }
    let mut found = Vec::new();
    look(&config_dir().unwrap(), what, &mut found);
    found
}

pub(super) fn until(ui: &mut Ui, what: &str, mut is: impl FnMut(&mut Ui) -> bool) {
    let began = Instant::now();
    while !is(ui) {
        if began.elapsed() > Duration::from_secs(120) {
            let seen: Vec<_> = ui.seen().into_iter().map(|s| (s.label, s.value)).collect();
            panic!("{what}: not in two minutes. It shows {seen:?}");
        }
        ui.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(super) fn click(ui: &mut Ui, label: &str) {
    let at = ui.seen().into_iter().rfind(|s| s.label == label);
    let at = at.unwrap_or_else(|| panic!("no {label}"));
    ui.click_at(at.rect.center());
    ui.settle();
}

pub(super) fn shows(ui: &Ui, text: &str) -> bool {
    let is = |s: &super::driver::Seen| s.label.contains(text) || s.value.contains(text);
    ui.seen().iter().any(is)
}

fn open(ui: &mut Ui) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, CMD_MASTER_PASSWORD);
    ui.settle();
}

/// Types into the fields, one after the other.
fn fill(ui: &mut Ui, fields: &[&str]) {
    for (i, text) in fields.iter().enumerate() {
        if i > 0 {
            ui.key(egui::Modifiers::NONE, egui::Key::Tab);
        }
        ui.type_text(text);
    }
}

fn stored_text() -> Option<String> {
    let session = Store::open_default().unwrap().previous()?;
    session
        .tabs
        .into_iter()
        .find_map(|t| t.text.filter(|t| !t.is_empty()))
}

#[test]
fn all_of_its_life() {
    super::isolated("master_password::all_of_its_life", || {
        vault::install();
        let mut ui = Ui::sized(false, &[], egui::vec2(1100.0, 800.0));
        let launch = crate::platform::Launch::parse(vec!["-multiInst".into()]);
        ui.app().session.persist = true;
        crate::platform::startup(ui.app(), &egui::Context::default(), &launch);
        ui.app().new_document();
        let active = ui.app().active;
        ui.app().tabs[active].doc.insert(SECRET);
        assert!(passwords::put("server", TOKEN));
        until(&mut ui, "stored", |_| !readable(SECRET).is_empty());
        assert_eq!(vault::master(), Master::NotSet);

        // set: what was readable is not any more
        open(&mut ui);
        fill(&mut ui, &["first words", "other words"]);
        click(&mut ui, "Set Password");
        ui.shot("set");
        assert!(shows(&ui, "do not match"), "{:?}", ui.seen());
        ui.key(egui::Modifiers::NONE, egui::Key::Escape);
        open(&mut ui);
        fill(&mut ui, &["first words", "first words"]);
        click(&mut ui, "Set Password");
        until(&mut ui, "set", |_| vault::master() == Master::Open);
        until(&mut ui, "sealed", |_| readable(SECRET).is_empty());
        assert_eq!(passwords::read("server"), Kept::Is(TOKEN.into()));
        assert!(crate::platform::closing(ui.app(), false));
        ui.app().session.desktop.release();
        assert_eq!(stored_text().as_deref(), Some(SECRET));

        // the next run, before the password is entered
        vault::forget();
        assert!(vault::locked());
        assert_eq!(stored_text(), None);
        assert_eq!(Store::open_default().unwrap().locked().len(), 1);
        assert_eq!(passwords::read("server"), Kept::Locked);
        assert!(!passwords::put("other", TOKEN));
        let mut session = nex_session::Session::new("000000000000000c");
        session.tabs.push(nex_session::TabState {
            text: Some(SECRET.into()),
            ..Default::default()
        });
        assert!(Store::open_default().unwrap().save(&session).is_err());
        assert_eq!(readable(SECRET), [""; 0]);
        assert_eq!(readable(TOKEN), [""; 0]);
        // a backup would lack the keys
        let file = super::work_dir().join("all.nexbackup");
        let (roots, parts) = (Roots::here(), Part::ALL.into());
        let back_up = || archive::write(&roots, &parts, &file, "of the backup", &<_>::default());
        assert!(back_up().unwrap_err().contains("master password"));
        assert!(!file.exists());

        open(&mut ui);
        fill(&mut ui, &["wrong"]);
        click(&mut ui, "Unlock");
        until(&mut ui, "refused", |ui| shows(ui, "incorrect"));
        ui.shot("unlock");
        fill(&mut ui, &["first words"]);
        click(&mut ui, "Unlock");
        until(&mut ui, "unlocked", |_| vault::master() == Master::Open);
        assert_eq!(stored_text().as_deref(), Some(SECRET));
        until(&mut ui, "closed", |ui| !shows(ui, "Forgot the password?"));
        let report = back_up().unwrap();
        assert_eq!((report.no_key, report.no_password), (0, 0));
        vault::forget();
        let restore = || prepare(&roots, &file, "of the backup", &parts, &<_>::default());
        assert!(restore().unwrap_err().contains("master password"));
        vault::unlock("first words").unwrap();
        restore().unwrap();
        crate::backup::restore::forget(&roots);

        // another password on the same keys; a damaged file has a copy
        open(&mut ui);
        ui.shot("change");
        fill(&mut ui, &["first words", "second words", "second words"]);
        click(&mut ui, "Change Password");
        until(&mut ui, "changed", |ui| !shows(ui, "Current password"));
        let file = config_dir().unwrap().join("keys/master-password");
        std::fs::write(&file, "{").unwrap();
        vault::forget();
        assert!(vault::unlock("first words").is_err());
        vault::unlock("second words").unwrap();
        assert_eq!(stored_text().as_deref(), Some(SECRET));

        // a key that came from another computer goes the same ways
        let other = vault::keep_other(b"moved").unwrap();
        let opens = |other: &[u8]| matches!(vault::open(other.to_vec()), Opened::Content(_));
        vault::forget();
        assert!(!opens(&other));
        vault::unlock("second words").unwrap();
        assert!(opens(&other));

        // removed: all of it opens without a password
        assert!(vault::remove_master("first words").is_err());
        vault::remove_master("second words").unwrap();
        vault::forget();
        assert_eq!(vault::master(), Master::NotSet);
        assert!(opens(&other));
        assert_eq!(stored_text().as_deref(), Some(SECRET));
        assert_eq!(passwords::read("server"), Kept::Is(TOKEN.into()));

        // set again, the older key is behind the password too
        vault::set_master("third").unwrap();
        vault::forget();
        assert_eq!(stored_text(), None);
        assert!(vault::set_master("fourth").is_err());

        // forgotten: the session opens without its text, which is kept
        vault::forget_master().unwrap();
        assert_eq!(vault::master(), Master::NotSet);
        let store = Store::open_default().unwrap();
        let session = store.previous().expect("no longer locked");
        let text = session.tabs.iter().find(|t| t.text_file.is_some());
        let text = text.expect("the document");
        assert_eq!(text.text, None);
        assert!(store.holds(&session.id, text.text_file.as_ref().unwrap()));
    });
}
