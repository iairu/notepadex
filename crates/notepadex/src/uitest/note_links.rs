//! The links of notes follow a renamed note, from the Explorer to the undo.

use super::driver::Ui;
use super::replace_files::{picture, press, wait};
use super::{isolated, work_dir};
use crate::folder_ops::{self, Action};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const HOME: &str = "# Home\n\nThe [[Plan]] for spring, see [[Plan#Goals|the goals]].\n";
const LOG: &str = "Read [the plan](../Plan.md#Goals) again.\n";
const DAY: &str = "- [ ] Finish ![[Plan]]\n- [ ] Call Ann\n";

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

/// A folder of notes, with Home.md open.
fn notes(dark: bool) -> (Ui, PathBuf) {
    let dir = work_dir().join("notes");
    std::fs::create_dir_all(dir.join("journal")).unwrap();
    let dir = nex_core::fs::canonicalize(&dir).unwrap();
    std::fs::write(dir.join("Plan.md"), "# Goals\n\nBack to [[Home]].\n").unwrap();
    std::fs::write(dir.join("Home.md"), HOME).unwrap();
    std::fs::write(dir.join("journal/Log.md"), LOG).unwrap();
    std::fs::write(dir.join("journal/Day.md"), DAY).unwrap();
    let mut ui = Ui::sized(dark, &[dir.join("Home.md")], egui::vec2(1400.0, 900.0));
    // as the folders of the command line are
    ui.app().panels.folders = vec![PathBuf::from(crate::devcontainer::plain_path(&dir))];
    ui.settle();
    (ui, dir)
}

/// Renames as the tree of the Explorer does.
fn rename(ui: &mut Ui, from: &str, to: &str) {
    let from = ui.app().panels.folders[0].join(from);
    folder_ops::apply(&Action::Rename(from.clone()), to).unwrap();
    folder_ops::moved(ui.app(), &from, &from.with_file_name(to));
}

/// Waits until the notes have been looked at.
fn looked(ui: &mut Ui) {
    let started = Instant::now();
    ui.settle();
    while ui.app().replace_files.busy() {
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
        ui.settle();
    }
}

fn follows_and_undoes(dark: bool) {
    let (mut ui, dir) = notes(dark);
    rename(&mut ui, "Plan.md", "Spring plan.md");
    wait(&mut ui, "4 links in 3 files");
    picture(&mut ui, "links", dark);
    // nothing is changed before the button is pressed
    assert_eq!(
        (
            ui.text().as_str(),
            read(&dir.join("journal/Log.md")).as_str()
        ),
        (HOME, LOG)
    );
    press(&mut ui, "Update 4 links in 3 files");
    wait(&mut ui, "Updated 4 links in 3 files. 1 of them is open");
    picture(&mut ui, "links-done", dark);
    let new = HOME.replace("[[Plan", "[[Spring plan");
    assert_eq!(ui.text(), new);
    assert_eq!(
        read(&dir.join("journal/Log.md")),
        LOG.replace("Plan.md", "Spring%20plan.md")
    );
    assert_eq!(
        read(&dir.join("journal/Day.md")),
        DAY.replace("[[Plan", "[[Spring plan")
    );
    // the links and the name, in one step
    press(&mut ui, "Undo");
    wait(&mut ui, "Undid the rename and its links in 3 files");
    assert!(dir.join("Plan.md").is_file() && !dir.join("Spring plan.md").exists());
    assert_eq!(ui.text(), HOME);
    assert!(!ui.app().doc().is_dirty());
    assert_eq!(read(&dir.join("journal/Log.md")), LOG);
    assert_eq!(read(&dir.join("journal/Day.md")), DAY);
    assert!(!ui.app().replace_files.can_undo());
}

#[test]
fn from_the_rename_to_undo() {
    isolated("note_links::from_the_rename_to_undo", || {
        follows_and_undoes(false)
    });
}

#[test]
fn in_the_dark() {
    isolated("note_links::in_the_dark", || follows_and_undoes(true));
}

#[test]
fn several_renames_and_a_note_changed_since() {
    isolated(
        "note_links::several_renames_and_a_note_changed_since",
        || {
            let (mut ui, dir) = notes(false);
            // nothing links to it: no window
            rename(&mut ui, "journal/Day.md", "Today.md");
            looked(&mut ui);
            assert!(!ui.app().replace_files.is_open());
            // renamed again before the first list was answered: one list
            rename(&mut ui, "Plan.md", "A.md");
            wait(&mut ui, "4 links in 3 files");
            rename(&mut ui, "A.md", "B.md");
            // and the open note itself, which its tab follows
            rename(&mut ui, "Home.md", "Start.md");
            wait(&mut ui, "5 links in 4 files");
            assert_eq!(ui.app().doc().path, Some(dir.join("Start.md")));
            press(&mut ui, "Update 5 links in 4 files");
            wait(&mut ui, "Updated 5 links in 4 files");
            assert_eq!(ui.text(), HOME.replace("[[Plan", "[[B"));
            assert_eq!(read(&dir.join("B.md")), "# Goals\n\nBack to [[Start]].\n");
            // a note changed since: the names go back, and its link is
            // listed to follow
            let log = dir.join("journal/Log.md");
            std::fs::write(&log, read(&log) + "More.\n").unwrap();
            press(&mut ui, "Undo");
            wait(&mut ui, "1 link in 1 file");
            assert!(dir.join("Plan.md").is_file() && dir.join("Home.md").is_file());
            assert_eq!(ui.text(), HOME);
            press(&mut ui, "Update 1 link in 1 file");
            wait(&mut ui, "Updated 1 link in 1 file");
            assert_eq!(read(&log), format!("{LOG}More.\n"));
        },
    );
}

/// A folder of the tree is dragged into another one, and the links are left.
#[test]
fn a_moved_folder_and_links_left() {
    isolated("note_links::a_moved_folder_and_links_left", || {
        let (mut ui, dir) = notes(false);
        std::fs::create_dir(dir.join("old")).unwrap();
        let root = ui.app().panels.folders[0].clone();
        let ctx = ui.h.ctx.clone();
        let drop = folder_ops::Drop {
            from: root.join("journal"),
            to_dir: root.join("old"),
            copy: false,
        };
        folder_ops::drop(ui.app(), &ctx, drop);
        wait(&mut ui, "1 link in 1 file");
        press(&mut ui, "Leave Links");
        ui.settle();
        assert!(!ui.app().replace_files.is_open());
        assert_eq!(read(&dir.join("old/journal/Log.md")), LOG);
        // they are not asked about again
        looked(&mut ui);
        assert!(!ui.app().replace_files.is_open());
    });
}
