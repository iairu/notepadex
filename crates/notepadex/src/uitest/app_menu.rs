//! Settings > Add to Applications Menu...

use super::driver::Ui;
use egui::accesskit::Role;
use std::time::{Duration, Instant};

fn shows(ui: &Ui, text: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(text) || s.value.contains(text))
}

fn press(ui: &mut Ui, role: Role, label: &str) {
    let found = ui.seen().into_iter();
    let at = found
        .filter(|s| s.role == role && s.label == label && s.enabled)
        .max_by_key(|s| s.dialog.is_some())
        .unwrap_or_else(|| panic!("no {label:?}"));
    ui.click_at(at.rect.center());
    ui.settle();
}

fn wait(ui: &mut Ui, button: &str) {
    let started = Instant::now();
    let there = |ui: &Ui| ui.seen().iter().any(|s| s.label == button && s.enabled);
    while !there(ui) {
        assert!(started.elapsed() < Duration::from_secs(60), "no {button:?}");
        std::thread::sleep(Duration::from_millis(20));
        ui.settle();
    }
    ui.settle();
}

#[test]
fn adds_and_removes() {
    super::isolated("app_menu::adds_and_removes", || {
        let data = std::path::PathBuf::from(std::env::var_os("XDG_DATA_HOME").unwrap());
        let file = data.join("applications/notepadex.desktop");
        let mut ui = Ui::sized(true, &[], egui::vec2(1100.0, 760.0));
        press(&mut ui, Role::Button, "Settings");
        ui.shot("menu");
        press(&mut ui, Role::Button, "Add to Applications Menu...");
        assert!(shows(&ui, "/usr/share/applications/notepadex.desktop"));
        ui.shot("window");
        press(&mut ui, Role::RadioButton, "Only for me");
        press(&mut ui, Role::Button, "Add to Menu");
        wait(&mut ui, "Remove from Menu");
        let program = std::env::current_exe().unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains(&format!("Exec=\"{}\" %F", program.display())));
        assert!(shows(&ui, "In the menu."));
        ui.shot("added");
        press(&mut ui, Role::Button, "Remove from Menu");
        wait(&mut ui, "Add to Menu");
        assert!(!file.exists());
    });
}
