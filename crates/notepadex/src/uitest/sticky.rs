//! View > Sticky Scroll: off at first, and Preferences > Editing 1 turns it
//! on for each document opened after that.

use super::driver::Ui;
use egui::vec2;

const LABEL: &str = "Enable sticky scroll by default for each document";

#[test]
fn off_until_the_preference_is_set() {
    super::isolated("sticky::off_until_the_preference_is_set", || {
        let body: String = (0..200).map(|i| format!("    step({i});\n")).collect();
        let files = ["a.rs", "b.rs", "c.rs"].map(|name| {
            let file = super::work_dir().join(name);
            std::fs::write(&file, format!("fn long() {{\n{body}}}\n")).unwrap();
            file
        });
        let mut ui = Ui::sized(false, &files[..1], vec2(1200.0, 800.0));
        assert!(!ui.app().settings.sticky_scroll);

        let set = |ui: &mut Ui, name: &str| {
            let page = crate::dialogs::PREFERENCE_PAGES
                .iter()
                .position(|(title, _)| *title == "Editing 1")
                .unwrap();
            ui.app().dialogs.open_preference(page, None, 0.0);
            ui.settle();
            let all = ui.seen();
            let find = |l: &str| all.iter().find(|s| s.label == l).unwrap().rect;
            // the row under the one of word wrap
            let wrap = find("Enable word wrap by default for each document");
            let sticky = find(LABEL);
            assert!((wrap.left() - sticky.left()).abs() < 1.0);
            assert!(sticky.top() > wrap.top() && sticky.top() - wrap.bottom() < 12.0);
            ui.click_at(sticky.center());
            ui.settle();
            ui.shot(name);
            ui.app().dialogs.preferences_open = false;
            ui.settle();
        };
        // as with word wrap, it is for the documents opened from now on
        set(&mut ui, "sticky-preference");
        assert!(!ui.app().settings.sticky_scroll);
        ui.app().open_path(&files[1]);
        ui.settle();
        assert!(ui.app().settings.sticky_scroll);

        // not set any more: View > Sticky Scroll stays as it is left
        set(&mut ui, "sticky-preference-off");
        ui.app()
            .pending_commands
            .push(crate::sticky::CMD_STICKY_SCROLL);
        ui.settle();
        ui.app().open_path(&files[2]);
        ui.settle();
        assert!(!ui.app().settings.sticky_scroll);
    });
}
