//! The built-in AI: nothing is downloaded until a Download button is
//! pressed; and, with the real models, completions and Search by Meaning.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::ai_complete::{CMD_NEXT_EDIT, CMD_SETTINGS, CMD_SUGGEST};
use crate::semantic::CMD_SEMANTIC;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use std::time::{Duration, Instant};

fn wait(ui: &mut Ui, what: &str, ok: impl Fn(&mut Ui) -> bool) {
    let started = Instant::now();
    while !ok(ui) {
        if started.elapsed() > Duration::from_secs(30) {
            ui.shot("offline-failed");
            let error = ui.app().ai_complete.error.clone();
            panic!("no {what}: {error:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
        ui.settle();
    }
}

fn shows(ui: &Ui, text: &str) -> bool {
    let has = |s: &super::driver::Seen| s.label.contains(text) || s.value.contains(text);
    ui.seen().iter().any(has)
}

fn press(ui: &mut Ui, role: Role, label: &str) {
    let at = ui
        .seen()
        .into_iter()
        .find(|s| s.role == role && s.label.starts_with(label) && s.enabled)
        .unwrap_or_else(|| panic!("no {label:?}"));
    ui.click_at(at.rect.center());
    ui.settle();
}

fn run(ui: &mut Ui, id: i32) {
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, id);
    ui.settle();
}

fn ghost(ui: &mut Ui) -> Option<String> {
    ui.app().tab().view.ghost.clone().map(|g| g.text)
}

#[test]
fn nothing_is_downloaded_unasked() {
    isolated("offline::nothing_is_downloaded_unasked", || {
        std::env::remove_var("NOTEPADEX_AI_MODELS");
        let models = crate::offline::models_dir();
        let path = work_dir().join("sum.txt");
        std::fs::write(&path, "").unwrap();
        let mut ui = Ui::sized(false, &[path], egui::vec2(1000.0, 700.0));

        // chosen and turned on, but not there
        run(&mut ui, CMD_SETTINGS);
        press(&mut ui, Role::RadioButton, "Built in, offline");
        assert!(!shows(&ui, "Ollama server:"));
        press(&mut ui, Role::CheckBox, "Show completions as you type");
        ui.shot("offline-settings");
        ui.key(Modifiers::NONE, Key::Escape);
        ui.app().tab().view.focus = true;
        ui.settle();
        ui.type_text("let a = ");
        run(&mut ui, CMD_SUGGEST);
        let e = ui.app().ai_complete.error.clone().unwrap();
        assert!(e.contains("not on this computer"), "{e}");
        ui.message();
        run(&mut ui, CMD_NEXT_EDIT);
        assert!(ui.message().unwrap().contains("does not predict edits"));
        run(&mut ui, CMD_SEMANTIC);
        assert!(shows(&ui, "Search by Meaning needs a small AI model"));
        ui.shot("offline-search-setup");
        assert_eq!(ghost(&mut ui), None);
        assert!(!models.exists(), "nothing was asked for");

        // the button does, and says what went wrong (there is no network)
        press(&mut ui, Role::Button, "Download");
        wait(&mut ui, "error", |ui| shows(ui, "could not be downloaded"));
        assert!(models.exists());
        assert!(ui.app().semantic.settings().model.is_empty());
    });
}

/// With the models in the folder `NOTEPADEX_AI_MODELS`, as
/// `cargo test -p nex-offline --release -- --ignored` leaves them there.
#[test]
#[ignore]
fn completes_and_finds_with_the_real_models() {
    isolated("offline::completes_and_finds_with_the_real_models", || {
        let dir = work_dir().join("project");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("prices.txt");
        let text = "import csv\n\ndef read_prices(path):\n    \"\"\"Reads the prices of the products from a CSV file.\"\"\"\n    prices = {}\n    with open(path) as f:\n        for row in csv.\n            prices[row[\"name\"]] = float(row[\"price\"])\n    return prices\n";
        std::fs::write(&path, text).unwrap();
        let note = "# House\n\nThe boiler broke on Monday. The plumber comes on Friday.\n";
        std::fs::write(dir.join("house.md"), note).unwrap();
        let mut ui = Ui::sized(false, &[path], egui::vec2(1000.0, 700.0));

        run(&mut ui, CMD_SETTINGS);
        press(&mut ui, Role::RadioButton, "Built in, offline");
        press(&mut ui, Role::RadioButton, "Qwen2.5-Coder 0.5B");
        press(&mut ui, Role::CheckBox, "Show completions as you type");
        ui.shot("offline-settings-ready");
        ui.key(Modifiers::NONE, Key::Escape);

        // (a text file: no language server puts its list there first)
        // as you type, in the middle of a word; more typing before the
        // answer is there does not get in its way
        ui.app().tab().view.focus = true;
        let at = text.find("csv.\n").unwrap() + 4;
        ui.app().doc().set_caret(at, false);
        ui.settle();
        ui.type_text("D");
        std::thread::sleep(Duration::from_millis(500));
        ui.settle();
        ui.type_text("i");
        if ui.app().tab().view.popups.list.is_some() {
            // the list of words goes first
            ui.key(Modifiers::NONE, Key::Escape);
        }
        let started = Instant::now();
        wait(&mut ui, "completion", |ui| ghost(ui).is_some());
        println!("completed after {:?}", started.elapsed());
        ui.shot("offline-completion");
        assert_eq!(ghost(&mut ui).unwrap(), "ctReader(f):");
        ui.key(Modifiers::NONE, Key::Tab);
        assert!(ui.text().contains("for row in csv.DictReader(f):\n"));

        ui.app().panels.folders.push(dir);
        run(&mut ui, CMD_SEMANTIC);
        ui.app()
            .semantic
            .choose(crate::semantic::Host::BuiltIn, "granite-embedding-97m");
        wait(&mut ui, "consent", |ui| shows(ui, "Build Index"));
        assert!(shows(&ui, "Nothing leaves this computer"));
        press(&mut ui, Role::Button, "Build Index");
        wait(&mut ui, "index", |ui| shows(ui, "passages of 2 files"));
        ui.app().semantic.query = "kedy príde opravár kotla".into();
        let ctx = ui.h.ctx.clone();
        ui.app().semantic.ask(&ctx);
        wait(&mut ui, "answer", |ui| ui.app().semantic.answer.is_some());
        ui.settle();
        ui.shot("offline-search");
        let answer = ui.app().semantic.answer.clone().unwrap().unwrap();
        assert_eq!(answer.hits[0].rel, "house.md");
        assert_eq!(answer.note, None);
    });
}
