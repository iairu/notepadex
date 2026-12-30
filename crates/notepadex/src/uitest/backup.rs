//! Settings > Back Up NotepadEX... and Restore a Backup...: a move from one
//! computer to another, which are two folders here.

use super::driver::Ui;
use crate::backup::auto::{self, load, look_now, Outcome};
use crate::backup::restore::{apply, at_start, done, is_waiting, prepare};
use crate::backup::{archive, Part, Progress, Roots};
use crate::vault;
use egui::accesskit::Role;
use nex_core::seal::{self, Key};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const PASSWORD: &str = "a long password";
const ID: &str = "0123456789abcdef";
const TEXT: &str = "fedcba9876543210";

fn put(path: PathBuf, content: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn read(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn computer(name: &str) -> Roots {
    let dir = super::work_dir().join(name);
    Roots {
        settings: dir.join("config"),
        local: dir.join("config"),
        extensions: Some(dir.join("config/extensions")),
        own: true,
    }
}

fn session(id: &str, tabs: Value) -> String {
    json!({
        "version": 5, "id": id, "updated_ms": 5, "open": true, "active": 0, "tabs": tabs,
    })
    .to_string()
}

fn move_over(from: &Roots, to: &Roots, parts: &BTreeSet<Part>) -> String {
    let file = super::work_dir().join("all.nexbackup");
    let progress = Progress::default();
    let report = archive::write(from, parts, &file, PASSWORD, &progress).unwrap();
    assert_eq!((report.no_key, report.no_password), (0, 0));
    let bytes = std::fs::read(&file).unwrap();
    assert!(!bytes.windows(6).any(|w| w == b"secret"));
    prepare(to, &file, PASSWORD, parts, &Progress::default()).unwrap();
    apply(to).unwrap()
}

#[test]
fn moves_everything() {
    super::isolated("backup::moves_everything", || {
        let (a, b) = (computer("a"), computer("b"));
        let at = |r: &Roots, rel: &str| r.local.join(rel);
        let old = a.local.display().to_string();
        put(at(&a, "config.xml"), format!("<x path=\"{old}\" b='1'/>"));
        put(at(&a, "notes/idea.md"), "an idea");
        put(at(&a, "sync.json"), "{}");
        put(at(&a, "trust.json"), "{}");
        put(at(&a, "lsp-servers/big"), "download");
        put(at(&a, "ai-models/big"), "download");
        put(at(&a, "wasm-plugins/one/plugin.wasm"), "wasm 2");
        put(at(&a, "extensions/installed/zig/extension.toml"), "zig");
        put(at(&a, "extensions/work/zig/zls"), "download");
        // unsaved text, sealed with a key that only computer A has
        let (id, key) = (*b"key of a", Key::take(&mut [7; 32]));
        let sealed = seal::seal(&id, &key, "secret text".as_bytes()).unwrap();
        let key_file = format!("text-key-{}", vault::hex(&id));
        vault::write_note(&key_file, &vault::hex(&*key)).unwrap();
        put(at(&a, &format!("sessions/{ID}/{TEXT}.sealed")), &sealed);
        // the changes of a huge file: their key is inside, sealed with another
        let (id2, key2) = (*b"key no 2", Key::take(&mut [9; 32]));
        let key_file2 = format!("text-key-{}", vault::hex(&id2));
        vault::write_note(&key_file2, &vault::hex(&*key2)).unwrap();
        let mut edits = b"NEXEDIT1\0\0\0\0".to_vec();
        assert_eq!(edits.len(), nex_session::store::EDITS_KEY);
        edits.extend(seal::seal(&id2, &key2, &[3; 32]).unwrap());
        put(at(&a, &format!("sessions/{ID}/{ID}.edits")), &edits);
        put(
            at(&a, &format!("sessions/{ID}/{ID}.edits.tmp")),
            "cut short",
        );
        put(at(&a, "connections.jsonl"), "{}");
        let name = a.local.join("a.txt").display().to_string();
        let tabs = json!([{ "name": name, "untitled": "", "dirty": true, "text_file": TEXT }]);
        put(at(&a, &format!("sessions/{ID}.json")), session(ID, tabs));

        put(at(&b, "config.xml"), "<x of='b'/>");
        put(at(&b, "own.json"), "{}");
        put(at(&b, "wasm-plugins/one/old-file"), "wasm 1");

        let told = {
            let file = super::work_dir().join("all.nexbackup");
            let parts = Part::ALL.into();
            archive::write(&a, &parts, &file, PASSWORD, &Progress::default()).unwrap();
            // on the other computer the key is not there
            assert!(vault::remove_note(&key_file) && vault::remove_note(&key_file2));
            vault::forget();
            assert_eq!(vault::export_key(id), None);
            assert!(prepare(&b, &file, "another", &parts, &Progress::default()).is_err());
            assert!(!is_waiting(&b));
            prepare(&b, &file, PASSWORD, &parts, &Progress::default()).unwrap();
            // nothing changes before the start
            assert_eq!(read(at(&b, "config.xml")), "<x of='b'/>");
            assert!(is_waiting(&b));
            apply(&b).unwrap()
        };
        assert!(!is_waiting(&b));
        vault::forget();

        let new = b.local.display().to_string();
        assert_eq!(
            read(at(&b, "config.xml")),
            format!("<x path=\"{new}\" b='1'/>")
        );
        assert_eq!(read(at(&b, "own.json")), "{}");
        assert_eq!(read(at(&b, "notes/idea.md")), "an idea");
        assert_eq!(
            read(at(&b, "extensions/installed/zig/extension.toml")),
            "zig"
        );
        // a plugin is replaced as a whole
        assert_eq!(read(at(&b, "wasm-plugins/one/plugin.wasm")), "wasm 2");
        assert!(!at(&b, "wasm-plugins/one/old-file").exists());
        for not in [
            "connections.jsonl",
            "sync.json",
            "trust.json",
            "ai-models",
            "lsp-servers",
            "extensions/work",
        ] {
            assert!(!at(&b, not).exists(), "{not}");
        }
        // what was replaced is kept
        let kept = std::fs::read_dir(at(&b, "before-restore")).unwrap();
        let kept = kept.last().unwrap().unwrap().path();
        assert!(told.contains(&kept.display().to_string()), "{told}");
        assert_eq!(read(kept.join("settings/config.xml")), "<x of='b'/>");
        assert_eq!(read(kept.join("local/wasm-plugins/one/old-file")), "wasm 1");
        // the session, its file at its new place, and its text opens
        let v: Value = serde_json::from_str(&read(at(&b, &format!("sessions/{ID}.json")))).unwrap();
        let name = b.local.join("a.txt").display().to_string();
        assert_eq!(v["tabs"][0]["name"], name);
        let bytes = std::fs::read(at(&b, &format!("sessions/{ID}/{TEXT}.sealed"))).unwrap();
        match vault::open(bytes) {
            vault::Opened::Content(text) => assert_eq!(text, b"secret text"),
            _ => panic!("the text does not open"),
        }
        let moved = at(&b, &format!("sessions/{ID}/{ID}.edits"));
        assert_eq!(std::fs::read(&moved).unwrap(), edits);
        assert_eq!(vault::export_key(id2), Some(key2.clone()));
        assert!(!moved.with_extension("edits.tmp").exists());
    });
}

/// Restored where the sessions still are, and have changed since.
#[test]
fn sessions_are_added() {
    super::isolated("backup::sessions_are_added", || {
        let (a, b) = (computer("a"), computer("b"));
        let other = "00000000000000aa";
        for id in [ID, other] {
            let tabs =
                json!([{ "untitled": "new 1", "dirty": true, "text_file": TEXT, "sync": "x" }]);
            let json = session(id, tabs);
            for c in [&a, &b] {
                put(c.local.join(format!("sessions/{id}.json")), &json);
                put(c.local.join(format!("sessions/{id}/{TEXT}.txt")), "older");
            }
        }
        // one goes on in b
        let newer = session(ID, json!([{ "untitled": "new 1", "text_file": other }]));
        put(b.local.join(format!("sessions/{ID}.json")), &newer);
        put(b.local.join(format!("sessions/{ID}/{other}.txt")), "newer");
        // and a file that b has stays without its part
        put(a.settings.join("config.xml"), "<a/>");
        move_over(&a, &b, &[Part::Documents].into());
        assert!(!b.settings.join("config.xml").exists());

        let store = nex_session::store::Store::at(b.local.join("sessions"));
        let all = store.list();
        assert_eq!(all.len(), 3);
        let text = |id: &str| store.load(id).unwrap().tabs[0].text.clone().unwrap();
        assert_eq!(text(ID), "newer");
        assert_eq!(text(other), "older");
        let added = all.iter().find(|s| s.id != ID && s.id != other).unwrap();
        assert_eq!(text(&added.id), "older");
        assert_eq!(added.tabs[0].sync, None);
        // the next start continues it
        assert_eq!(store.previous().unwrap().id, added.id);
    });
}

/// A damaged or foreign file changes nothing.
#[test]
fn bad_files_are_refused() {
    super::isolated("backup::bad_files_are_refused", || {
        let (a, b) = (computer("a"), computer("b"));
        put(a.settings.join("config.xml"), "<a/>".repeat(100_000));
        let file = super::work_dir().join("all.nexbackup");
        let parts: BTreeSet<Part> = Part::ALL.into();
        archive::write(&a, &parts, &file, PASSWORD, &Progress::default()).unwrap();
        let whole = std::fs::read(&file).unwrap();
        let mut turned = whole.clone();
        *turned.last_mut().unwrap() ^= 1;
        for bad in [&whole[..whole.len() / 2], &turned, b"no backup"] {
            std::fs::write(&file, bad).unwrap();
            let r = prepare(&b, &file, PASSWORD, &parts, &Progress::default());
            assert!(r.is_err());
            assert!(!is_waiting(&b) && apply(&b).is_none());
            assert!(!b.local.join("restoring").exists());
        }
        // a cancelled backup leaves the old one
        std::fs::write(&file, "the one before").unwrap();
        let progress = Progress::default();
        progress.cancel();
        assert!(archive::write(&a, &parts, &file, PASSWORD, &progress).is_err());
        assert_eq!(read(&file), "the one before");
        assert!(!super::work_dir().join("all.nexbackup.part").exists());
    });
}

// ----- the windows ----------------------------------------------------------

fn shows(ui: &Ui, text: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(text) || s.value.contains(text))
}

fn press(ui: &mut Ui, button: &str) {
    // the toolbar has an Open and a Close too
    let mut found = ui.seen();
    found.retain(|s| s.role == Role::Button && s.label == button && s.enabled);
    found.sort_by_key(|s| s.dialog.is_none());
    let at = found.into_iter().next().unwrap_or_else(|| {
        let all: Vec<_> = ui.seen().into_iter().map(|s| s.label).collect();
        panic!("no button {button:?} in {all:?}")
    });
    ui.click_at(at.rect.center());
}

fn wait(ui: &mut Ui, text: &str) {
    let started = Instant::now();
    while !shows(ui, text) {
        if started.elapsed() > Duration::from_secs(60) {
            ui.shot("waiting");
            panic!("no {text:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
        ui.settle();
    }
    // the window finds its new size and place before it is clicked
    ui.settle();
}

fn type_into(ui: &mut Ui, field: usize, text: &str) {
    let fields = ui.seen().into_iter();
    let fields = fields.filter(|s| s.role == Role::PasswordInput);
    let at = fields.map(|s| s.rect.center()).nth(field).unwrap();
    ui.click_at(at);
    ui.type_text(text);
}

#[test]
fn windows() {
    super::isolated("backup::windows", || {
        let mut ui = Ui::sized(true, &[], egui::vec2(1100.0, 760.0));
        let file = super::work_dir().join("mine.nexbackup");
        press(&mut ui, "Settings");
        ui.settle();
        ui.shot("menu");
        press(&mut ui, "Back Up NotepadEX...");
        ui.settle();
        assert!(shows(&ui, "Plugins and extensions"));
        type_into(&mut ui, 0, "short");
        press(&mut ui, "Back Up...");
        assert!(shows(&ui, "at least 8 characters"));
        type_into(&mut ui, 0, " but longer");
        type_into(&mut ui, 1, "short but longer");
        ui.shot("back-up");
        rfd::script::answer_paths([file.clone()]);
        press(&mut ui, "Back Up...");
        wait(&mut ui, "The backup is made.");
        ui.shot("back-up-done");
        press(&mut ui, "Close");
        assert!(file.is_file());

        rfd::script::answer_paths([file]);
        press(&mut ui, "Settings");
        press(&mut ui, "Restore a Backup...");
        type_into(&mut ui, 0, "wrong");
        press(&mut ui, "Open");
        wait(&mut ui, "The password is incorrect.");
        type_into(&mut ui, 0, "short but longer");
        press(&mut ui, "Open");
        wait(&mut ui, "with NotepadEX");
        ui.shot("restore");
        press(&mut ui, "Restore");
        wait(&mut ui, "The backup is ready.");
        ui.shot("restore-ready");
        // the next start restores it, once no other window is open
        let here = Roots::here();
        let store = nex_session::store::Store::at(here.local.join("sessions"));
        let other = store.claim(ID).unwrap();
        at_start();
        assert!(is_waiting(&here) && done().is_none());
        drop(other);
        press(&mut ui, "At the Next Start");
        assert!(is_waiting(&here));
        at_start();
        assert!(!is_waiting(&here));
        assert!(done().unwrap().contains("is restored"));
    });
}

// ----- automatic backups ----------------------------------------------------

/// The backups in a folder, the oldest first.
fn backups(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).unwrap().flatten();
    let mut all: Vec<_> = entries.map(|e| e.path()).collect();
    all.sort_by_key(|p| (p.metadata().unwrap().modified().unwrap(), p.clone()));
    all
}

fn until(ui: &mut Ui, what: &str, done: impl Fn(&mut Ui) -> bool) {
    let started = Instant::now();
    while !done(ui) {
        if started.elapsed() > Duration::from_secs(60) {
            ui.shot("waiting");
            panic!("not {what}: {:?}", load());
        }
        std::thread::sleep(Duration::from_millis(20));
        ui.settle();
    }
    ui.settle();
}

fn state_file() -> PathBuf {
    Roots::here().local.join(auto::FILE)
}

/// As if the last backup was made long ago.
fn age_last() {
    let mut v: Value = serde_json::from_str(&read(state_file())).unwrap();
    v["last_ms"] = 1.into();
    std::fs::write(state_file(), v.to_string()).unwrap();
}

#[test]
fn automatic() {
    super::isolated("backup::automatic", || {
        let folder = super::work_dir().join("backups");
        std::fs::create_dir_all(&folder).unwrap();
        // files of the user stay, whatever they are called
        let own = folder.join("NotepadEX.nexbackup");
        std::fs::write(&own, "mine").unwrap();
        let mut ui = Ui::sized(true, &[], egui::vec2(1100.0, 900.0));
        // nothing happens before it is set up
        look_now(ui.app());
        ui.settle();
        assert!(!auto::is_running(ui.app()) && !state_file().exists());

        press(&mut ui, "Settings");
        press(&mut ui, "Automatic Backups...");
        ui.settle();
        ui.shot("automatic-off");
        let every_day = |ui: &mut Ui| {
            let day = ui.seen().into_iter().find(|s| s.label == "Every day");
            ui.click_at(day.unwrap().rect.center());
        };
        every_day(&mut ui);
        wait(&mut ui, "nobody can recover it");
        press(&mut ui, "Save");
        assert!(shows(&ui, "Choose a folder for the backups"));
        rfd::script::answer_paths([folder.clone()]);
        press(&mut ui, "Choose...");
        type_into(&mut ui, 0, PASSWORD);
        type_into(&mut ui, 1, "another one");
        press(&mut ui, "Save");
        assert!(shows(&ui, "do not match"));
        ui.key(egui::Modifiers::COMMAND, egui::Key::A);
        type_into(&mut ui, 1, "");
        ui.key(egui::Modifiers::COMMAND, egui::Key::A);
        ui.type_text(PASSWORD);
        ui.shot("automatic");
        press(&mut ui, "Save");
        // the first one is made at once
        wait(&mut ui, "Last backup:");
        ui.shot("automatic-made");
        let first = load().made[0].clone();
        assert_eq!(backups(&folder).len(), 2);
        let manifest = archive::manifest(&first, PASSWORD).unwrap();
        assert_eq!(manifest.parts.len(), 4);
        assert!(archive::manifest(&first, "another").is_err());
        // the password is nowhere on the disk
        let keys = Roots::here().local.join("keys");
        for file in std::fs::read_dir(keys).unwrap().flatten() {
            let bytes = std::fs::read(file.path()).unwrap();
            use base64::Engine;
            let coded = base64::engine::general_purpose::STANDARD.encode(PASSWORD);
            for secret in [PASSWORD, &coded] {
                assert!(!String::from_utf8_lossy(&bytes).contains(secret));
            }
        }
        press(&mut ui, "Close");

        // not due: nothing
        look_now(ui.app());
        ui.settle();
        assert!(!auto::is_running(ui.app()));
        // due: more are made, and the oldest go
        for n in 2..=7 {
            age_last();
            look_now(ui.app());
            until(&mut ui, "made", |ui| {
                !auto::is_running(ui.app()) && load().last_ms > 1
            });
            assert_eq!(load().made.len(), n.min(5));
            // (its name may be used again after this)
            assert!(first.exists() == (n <= 5) || n > 6);
        }
        assert_eq!(read(&own), "mine");
        assert_eq!(backups(&folder).len(), 6);
        // it restores
        let last = load().made.last().unwrap().clone();
        let parts = Part::ALL.into();
        let b = computer("b");
        prepare(&b, &last, PASSWORD, &parts, &Progress::default()).unwrap();
        apply(&b).unwrap();
        // and does not bring what makes backups here
        assert!(!b.local.join(auto::FILE).exists());
        assert!(!b.local.join("keys").join(auto::KEY_FILE).exists());

        // the drive is away: nothing is lost or made, and it is told once
        let away = super::work_dir().join("away");
        std::fs::rename(&folder, &away).unwrap();
        let here = Roots::here();
        age_last();
        let again = || auto::make(&here, false, &Progress::default());
        assert!(matches!(again(), Outcome::Failed(why) if why.contains("is not there")));
        look_now(ui.app());
        wait(&mut ui, "The automatic backup was not made");
        ui.shot("automatic-failed");
        assert!(!folder.exists() && load().made.len() == 5);
        press(&mut ui, "OK");
        std::fs::rename(&away, &folder).unwrap();

        // one that the computer did not finish is taken away
        let mut v: Value = serde_json::from_str(&read(state_file())).unwrap();
        let cut = folder.join("cut.nexbackup");
        v["writing"] = cut.display().to_string().into();
        std::fs::write(state_file(), v.to_string()).unwrap();
        std::fs::write(archive::part_file(&cut), "half").unwrap();
        // a stopped one leaves nothing behind either
        let stopped = Progress::default();
        stopped.cancel();
        assert_eq!(auto::make(&here, false, &stopped), Outcome::Nothing);
        assert_eq!(backups(&folder).len(), 6);
        // one window at a time
        let lock = std::fs::File::create(here.local.join("automatic-backup.lock")).unwrap();
        lock.lock().unwrap();
        assert_eq!(again(), Outcome::Busy);
        drop(lock);
        assert_eq!(again(), Outcome::Made);
        assert_eq!(again(), Outcome::Nothing);
        assert_eq!((load().failures, load().failed.as_str()), (0, ""));

        // off: what opens the backups is gone, and they stay
        press(&mut ui, "Settings");
        press(&mut ui, "Automatic Backups...");
        wait(&mut ui, "The backups have a password.");
        ui.shot("automatic-again");
        let never = ui.seen().into_iter().find(|s| s.label == "Never").unwrap();
        ui.click_at(never.rect.center());
        press(&mut ui, "Save");
        until(&mut ui, "off", |_| {
            !here.local.join("keys").join(auto::KEY_FILE).exists()
        });
        assert_eq!(backups(&folder).len(), 6);
    });
}
