//! Sub-menus at the right edge of the window.

use super::driver::Ui;
use egui::accesskit::Role;
use egui::{pos2, vec2, PointerButton, Rect};

/// Where the entry `label` of an open menu is.
fn entry(ui: &Ui, label: &str) -> Option<Rect> {
    ui.seen()
        .iter()
        .find(|s| s.role == Role::Button && s.label == label)
        .map(|s| s.rect)
}

/// The sub-menus of the menu that a right click in the text opens go to its
/// left when there is no room to its right, and leave it readable.
#[test]
fn open_to_the_left() {
    super::isolated("submenus::open_to_the_left", || {
        let file = super::work_dir().join("note.txt");
        std::fs::write(&file, "some text\n".repeat(60)).unwrap();
        let mut ui = Ui::sized(false, &[file], vec2(1100.0, 700.0));
        for (name, x, left) in [("right-edge", 880.0, true), ("middle", 300.0, false)] {
            ui.press_at(pos2(x, 330.0), PointerButton::Secondary);
            let parent = entry(&ui, "Style all occurrences of token").expect("the sub-menu");
            ui.hover(parent.center());
            ui.settle();
            ui.shot(name);
            let sub = entry(&ui, "Using 1st Style").expect("open");
            if left {
                assert!(sub.right() < parent.left(), "{sub} covers {parent}");
            } else {
                assert!(sub.left() > parent.right(), "{sub} covers {parent}");
            }
            ui.key(egui::Modifiers::NONE, egui::Key::Escape);
        }
    });
}

/// One that is too tall to hang down from its entry, or to stand on it, covered
/// the menu.
#[test]
fn tall_ones_leave_the_menu_free() {
    super::isolated("submenus::tall_ones_leave_the_menu_free", || {
        let file = super::work_dir().join("note.md");
        std::fs::write(&file, "some text\n".repeat(60)).unwrap();
        let mut ui = Ui::sized(false, &[file], vec2(1100.0, 560.0));
        ui.app().live_markdown.set_all(true);
        ui.settle();
        ui.press_at(pos2(880.0, 330.0), PointerButton::Secondary);
        let parent = entry(&ui, "Markdown").expect("the sub-menu");
        ui.hover(parent.center());
        ui.settle();
        ui.shot("tall");
        let sub = entry(&ui, "Renumber List").expect("open");
        assert!(sub.right() < parent.left(), "{sub} covers {parent}");
    });
}
