//! Many documents open: the work for those out of sight is done on other
//! threads, and arrives.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::git::LineMark;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// Frames until `done`, some seconds at most.
fn wait(ui: &mut Ui, what: &str, mut done: impl FnMut(&mut Ui) -> bool) {
    let began = Instant::now();
    while !done(ui) {
        assert!(
            began.elapsed() < Duration::from_secs(20),
            "waited for {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
        ui.frame();
    }
}

fn open(files: &[PathBuf]) -> Ui {
    Ui::sized(false, files, egui::vec2(1000.0, 700.0))
}

fn git(dir: &Path, args: &[&str]) -> bool {
    let run = Command::new("git").arg("-C").arg(dir).args(args).output();
    run.is_ok_and(|o| o.status.success())
}

fn write(files: &[PathBuf], text: impl Fn(usize) -> String) {
    for (n, f) in files.iter().enumerate() {
        std::fs::write(f, text(n)).unwrap();
    }
}

#[test]
fn git_marks_of_all_tabs() {
    isolated("many::git_marks_of_all_tabs", || {
        let dir = work_dir().join("repo");
        std::fs::create_dir_all(&dir).unwrap();
        // more than one git reads at once
        let files: Vec<PathBuf> = (0..120).map(|n| dir.join(format!("{n:03}.txt"))).collect();
        write(&files, |n| format!("file {n}\none\ntwo\n"));
        let user = ["-c", "user.name=a", "-c", "user.email=a@b"];
        if !(git(&dir, &["init", "-q"]) && git(&dir, &["add", "."])) {
            return; // no git here
        }
        assert!(git(&dir, &[&user[..], &["commit", "-qm", "x"]].concat()));
        write(&files, |n| format!("file {n}\nchanged\ntwo\n"));
        let conflict = "<<<<<<< ours\na\n=======\nb\n>>>>>>> theirs\n";
        std::fs::write(&files[5], conflict).unwrap();
        std::fs::write(dir.join("new.txt"), "all\nnew").unwrap();

        let mut all = files.clone();
        all.insert(0, dir.join("new.txt"));
        let mut ui = open(&all);
        assert_eq!(ui.app().tabs.len(), 121);
        wait(&mut ui, "the marks", |ui| {
            ui.app().tabs.iter().all(|t| t.view.git.is_some())
        });
        for (n, t) in ui.app().tabs.iter().enumerate() {
            let marks: Vec<_> = t.view.git.as_ref().unwrap().iter().collect();
            match n {
                0 => assert_eq!(marks, [(&0, &LineMark::Added), (&1, &LineMark::Added)]),
                6 => assert!(t.view.conflicts.is_some()),
                _ => assert_eq!(marks, [(&1, &LineMark::Modified)], "tab {n}"),
            }
            assert_eq!(t.view.conflicts.is_some(), n == 6);
        }
        // a change in a tab out of sight
        ui.app().tabs[3].doc.replace_range(0, 0, "first\n");
        wait(&mut ui, "the new marks", |ui| {
            let marks = ui.app().tabs[3].view.git.clone();
            marks.is_some_and(|m| m.get(&0) == Some(&LineMark::Added))
        });
    });
}

/// The git status follows files that other programs change, without git
/// being asked from time to time.
#[test]
fn git_status_follows_the_disk() {
    isolated("many::git_status_follows_the_disk", || {
        let dir = work_dir().join("repo");
        std::fs::create_dir_all(dir.join("in")).unwrap();
        let files = [dir.join("a.txt"), dir.join("in/b.txt")];
        write(&files, |n| format!("file {n}\n"));
        let user = ["-c", "user.name=a", "-c", "user.email=a@b"];
        if !(git(&dir, &["init", "-q"]) && git(&dir, &["add", "."])) {
            return; // no git here
        }
        assert!(git(&dir, &[&user[..], &["commit", "-qm", "x"]].concat()));
        let mut ui = open(&files[..1]);
        let changed = |ui: &mut Ui| -> Option<Vec<String>> {
            let status = ui.app().git.repos.values().next()?;
            Some(status.files.iter().map(|f| f.path.clone()).collect())
        };
        wait(&mut ui, "the watcher", |ui| ui.app().git.watched() == 1);
        wait(&mut ui, "the status", |ui| changed(ui).is_some());
        // (what the start of the watcher asked for)
        for _ in 0..60 {
            std::thread::sleep(Duration::from_millis(10));
            ui.frame();
        }
        let asked = ui.app().git.asked_all();
        std::fs::write(&files[1], "changed\n").unwrap();
        wait(&mut ui, "the change", |ui| {
            changed(ui).is_some_and(|c| c == ["in/b.txt"])
        });
        std::fs::write(dir.join("in/new.txt"), "new\n").unwrap();
        std::fs::write(&files[1], "file 1\n").unwrap();
        wait(&mut ui, "the new file", |ui| {
            changed(ui).is_some_and(|c| c == ["in/new.txt"])
        });
        assert_eq!(ui.app().git.asked_all(), asked);
        // the index is about all files
        assert!(git(&dir, &["add", "."]));
        wait(&mut ui, "the index", |ui| {
            let mut repos = ui.app().git.repos.values();
            repos.any(|s| s.files.iter().any(|f| f.staged()))
        });
    });
}

#[test]
fn followed_files_out_of_sight() {
    isolated("many::followed_files_out_of_sight", || {
        let files: Vec<PathBuf> = (0..6)
            .map(|n| work_dir().join(format!("{n}.txt")))
            .collect();
        write(&files, |n| format!("log {n}\n"));
        let mut ui = open(&files);
        for t in &mut ui.app().tabs[..5] {
            t.view.monitoring = true;
        }
        for round in 1..=3 {
            for f in &files[..5] {
                let f = std::fs::OpenOptions::new().append(true).open(f);
                writeln!(f.unwrap(), "line {round}").unwrap();
            }
            wait(&mut ui, "the new lines", |ui| {
                let end = format!("line {round}\n");
                let mut tabs = ui.app().tabs[..5].iter();
                tabs.all(|t| t.doc.text().ends_with(&end))
            });
        }
        for (n, t) in ui.app().tabs[..5].iter().enumerate() {
            assert_eq!(t.doc.text(), format!("log {n}\nline 1\nline 2\nline 3\n"));
            assert!(!t.doc.is_dirty());
            assert_eq!(t.doc.sel.caret, t.doc.len_chars());
        }
    });
}

#[test]
fn files_changed_behind_other_tabs() {
    isolated("many::files_changed_behind_other_tabs", || {
        let files: Vec<PathBuf> = (0..5)
            .map(|n| work_dir().join(format!("{n}.txt")))
            .collect();
        write(&files, |n| format!("text {n}"));
        let mut ui = open(&files);
        // Enable for all opened files, update silently
        let page = ui.app().dialogs.preference_page_mut("MISC.");
        page.selected.insert("IDC_COMBO_FILEUPDATECHOICE".into(), 1);
        page.set_checked("IDC_CHECK_UPDATESILENTLY", true);
        // (the first look only notes what is there)
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(10));
            ui.frame();
        }
        write(&files[..4], |n| format!("changed {n}"));
        wait(&mut ui, "the new text", |ui| {
            let mut tabs = ui.app().tabs[..4].iter();
            tabs.all(|t| t.doc.text().starts_with("changed"))
        });
        assert_eq!(ui.app().active, 4, "nothing was asked");
        // with unsaved changes, it is
        ui.app().tabs[1].doc.replace_range(0, 0, "mine ");
        std::fs::write(&files[1], "changed again").unwrap();
        wait(&mut ui, "the question", |ui| ui.app().active == 1);
        assert_eq!(ui.app().tabs[1].doc.text(), "mine changed 1");
        assert!(super::take_outside().is_empty());
    });
}
