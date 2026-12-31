//! The Explorer's tree: files and folders dragged from it onto the editor,
//! and its hidden files.

use super::driver::Ui;
use egui::{pos2, vec2, Event, Modifiers, PointerButton, Pos2};
use std::path::{Path, PathBuf};

fn write(dir: &Path, files: &[&str]) {
    for f in files {
        let f = dir.join(f);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "text").unwrap();
    }
}

fn project(files: &[&str]) -> (Ui, PathBuf) {
    let dir = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
    write(&dir, files);
    let ui = Ui::sized(false, std::slice::from_ref(&dir), vec2(1000.0, 700.0));
    (ui, dir)
}

/// The row of the tree that says `name` (the last: Open Editors is above it).
fn row(ui: &Ui, name: &str) -> Pos2 {
    let seen = ui.seen();
    let mut rows = seen.iter().rev();
    let row = rows.find(|s| s.label == name && s.rect.left() < 240.0);
    row.unwrap_or_else(|| panic!("no row {name}")).rect.center()
}

fn button(ui: &mut Ui, pos: Pos2, pressed: bool) {
    ui.h.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
    ui.settle();
}

fn drag(ui: &mut Ui, from: Pos2, to: Pos2) {
    ui.hover(from);
    button(ui, from, true);
    for step in 1..=5 {
        ui.hover(from + (to - from) * (step as f32 / 5.0));
    }
    ui.shot("drag_open_held");
    button(ui, to, false);
}

fn names(ui: &mut Ui) -> Vec<String> {
    let mut all: Vec<String> = ui.app().tabs.iter().map(|t| t.name()).collect();
    all.sort();
    all
}

#[test]
fn a_file_and_a_folder() {
    super::isolated("drag_open::a_file_and_a_folder", || {
        let (mut ui, dir) = project(&["one.txt", "src/a.txt", "src/deep/b.txt", "src/.hidden"]);
        let middle = ui.app().views.area.center();
        let from = row(&ui, "one.txt");
        drag(&mut ui, from, middle);
        assert_eq!(names(&mut ui), ["one.txt"]);
        let from = row(&ui, "src");
        drag(&mut ui, from, middle);
        assert_eq!(names(&mut ui), ["a.txt", "b.txt", "one.txt"]);
        assert!(
            ui.app().open_many.is_empty(),
            "few files are not asked about"
        );
        assert!(dir.join("src/a.txt").exists(), "nothing moves");
        // in the tree a drop still moves
        let (from, to) = (row(&ui, "one.txt"), row(&ui, "src"));
        drag(&mut ui, from, to);
        assert!(dir.join("src/one.txt").exists());
        assert_eq!(names(&mut ui).len(), 3);
    });
}

#[test]
fn into_the_view_it_is_dropped_on() {
    super::isolated("drag_open::into_the_view_it_is_dropped_on", || {
        let (mut ui, dir) = project(&["one.txt", "two.txt", "three.txt"]);
        for f in ["one.txt", "two.txt"] {
            ui.app().open_path(&dir.join(f));
        }
        ui.settle();
        let id = ui.app().tab().id;
        let side = crate::views::Drop::Split(None, crate::views::Side::Right);
        crate::views::drop_tab(ui.app(), id, side);
        ui.settle();
        let focused = ui.app().tab().split.view;
        let other = *(ui.app().views.panes.iter())
            .find(|p| p.view != focused)
            .unwrap();
        let from = row(&ui, "three.txt");
        drag(&mut ui, from, other.rect.center());
        let tab = ui.app().tab();
        assert_eq!(
            (tab.name().as_str(), tab.split.view),
            ("three.txt", other.view)
        );
    });
}

#[test]
fn many_files_are_asked_about() {
    super::isolated("drag_open::many_files_are_asked_about", || {
        let files: Vec<String> = (0..=crate::drag_open::MANY)
            .map(|n| format!("lots/{}/{n}.txt", n % 7))
            .collect();
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        let (mut ui, _) = project(&files);
        let from = row(&ui, "lots");
        let middle = ui.app().views.area.center();
        drag(&mut ui, from, middle);
        ui.shot("drag_open_many");
        let press = |ui: &mut Ui, what: &str| {
            let seen = ui.seen();
            assert!(
                seen.iter().any(|s| {
                    format!("{} {}", s.label, s.value).contains("201 files are about to be opened")
                }),
                "the count is not shown"
            );
            let at = seen.iter().find(|s| s.label == what).unwrap().rect.center();
            ui.click_at(at);
        };
        press(&mut ui, "No");
        assert_eq!(ui.app().tabs.len(), 1);
        drag(&mut ui, from, pos2(middle.x, middle.y + 40.0));
        press(&mut ui, "Yes");
        for _ in 0..500 {
            if ui.app().tabs.len() == files.len() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            ui.settle();
        }
        assert_eq!(ui.app().tabs.len(), files.len());
    });
}

#[test]
fn hidden_files_are_shown_when_asked() {
    super::isolated("drag_open::hidden_files_are_shown_when_asked", || {
        let (mut ui, _dir) = project(&["one.txt", ".gitignore", ".git/config"]);
        let shown = |ui: &Ui| {
            let seen = ui.seen();
            [".git", ".gitignore", "one.txt"].map(|n| seen.iter().any(|s| s.label == n))
        };
        assert_eq!(shown(&ui), [false, false, true]);
        // the buttons are there while the pointer is over the Explorer
        let at = row(&ui, "one.txt");
        ui.hover(at);
        ui.settle();
        ui.shot("hidden_files_left_out");
        let eye = row(&ui, "Show Hidden Files");
        ui.click_at(eye);
        ui.settle();
        assert_eq!(shown(&ui), [true, true, true]);
        assert!(ui.app().panels.explorer.value().ends_with(";dot=1"));
        ui.shot("hidden_files_shown");
        let eye = row(&ui, "Hide Hidden Files");
        ui.click_at(eye);
        ui.settle();
        assert_eq!(shown(&ui), [false, false, true]);
    });
}
