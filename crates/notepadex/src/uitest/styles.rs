//! Style Configurator: the changes to a Zed theme are saved, in a settings
//! folder that has no `themes` yet, and stay in the dialog when they cannot
//! be.

use super::driver::Ui;
use egui::accesskit::Role;

const DIALOG: &str = "Style Configurator";
const THEME: &str = "Catppuccin Frappé (Zed)";

fn click(ui: &mut Ui, label: &str) {
    let seen = ui.seen();
    let found = seen.iter().find(|s| {
        s.enabled
            && s.role != Role::Label
            && s.label == label
            && s.dialog.as_deref() == Some(DIALOG)
    });
    let at = found.unwrap_or_else(|| {
        let all: Vec<_> = seen.iter().filter(|s| s.dialog.is_some()).collect();
        panic!("no {label:?} in {all:#?}")
    });
    ui.click_at(at.rect.center());
    ui.settle();
}

fn open(ui: &mut Ui) {
    crate::styler::open_at(ui.app(), "Default Style");
    ui.settle();
}

fn is_open(ui: &Ui) -> bool {
    ui.dialogs().iter().any(|d| d == DIALOG)
}

/// Bold of Default Style in the theme file.
fn saved_bold(file: &std::path::Path) -> bool {
    let sheet = nex_syntax::StyleSheet::parse(&std::fs::read_to_string(file).unwrap()).unwrap();
    sheet.global("Default Style").unwrap().bold
}

#[test]
fn save_over_a_zed_theme() {
    super::isolated("styles::save_over_a_zed_theme", || {
        let mut ui = Ui::sized(true, &[], egui::vec2(1100.0, 900.0));
        let themes = crate::app::config_dir().join("themes");
        let file = themes.join(format!("{THEME}.xml"));
        assert!(!themes.exists());

        open(&mut ui);
        click(&mut ui, "Bold");
        ui.shot("styles-changed");
        // something is in the way: the reason is shown, the change is kept
        // (nothing was kept in the folder for settings so far)
        std::fs::create_dir_all(crate::app::config_dir()).unwrap();
        std::fs::write(&themes, "").unwrap();
        click(&mut ui, "Save & Close");
        assert!(ui
            .seen()
            .iter()
            .any(|s| s.label.contains("could not be saved")
                || s.value.contains("could not be saved")));
        assert!(is_open(&ui));
        std::fs::remove_file(&themes).unwrap();
        let ok = ui.seen().into_iter().find(|s| s.label == "OK").unwrap();
        ui.click_at(ok.rect.center());
        ui.settle();

        click(&mut ui, "Save & Close");
        assert!(!is_open(&ui), "{:?}", ui.dialogs());
        assert!(saved_bold(&file));
        // the theme is drawn as saved, and opens as saved
        let drawn = |ui: &mut Ui| {
            let sheet = ui.app().syntax.sheet().expect("the changed theme");
            sheet.global("Default Style").unwrap().bold
        };
        assert!(drawn(&mut ui));
        open(&mut ui);
        click(&mut ui, "Bold");
        click(&mut ui, "Save & Close");
        assert!(!saved_bold(&file));
        assert!(!drawn(&mut ui));
    });
}
