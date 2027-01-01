//! View > Git > Git Panel: whose repository it shows, what it offers where
//! there is none, and Preferences > Editing 1 > the inline blame.

use super::driver::Ui;
use super::{isolated, work_dir, Problems};
use crate::editing_prefs::{EDITING1, INLINE_BLAME};
use crate::panels::Panel;
use egui::accesskit::Role;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn git(dir: &Path, args: &[&str]) {
    let mut git = std::process::Command::new("git");
    git.args(["-c", "user.name=a", "-c", "user.email=a@example.org"]);
    assert!(git.args(args).current_dir(dir).status().unwrap().success());
}

/// A folder with one file.
fn folder(name: &str, file: &str) -> (PathBuf, PathBuf) {
    let dir = work_dir().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(file), "one\ntwo\n").unwrap();
    (dir.clone(), dir.join(file))
}

/// The place of the first text with `part` in it.
fn find(ui: &Ui, part: &str) -> Option<egui::Rect> {
    let has = |s: &super::driver::Seen| s.label.contains(part) || s.value.contains(part);
    ui.seen().into_iter().find(|s| has(s)).map(|s| s.rect)
}

/// Waits for git's answer: until `part` is on the screen.
fn wait(ui: &mut Ui, all: &mut Problems, part: &str) -> egui::Rect {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        ui.settle();
        if let Some(r) = find(ui, part) {
            return r;
        }
        if Instant::now() > end {
            all.add(format!("not shown: {part}"));
            return egui::Rect::ZERO;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn open(folders: &[&Path], file: &Path, dark: bool) -> Ui {
    let mut ui = Ui::sized(dark, &[file.to_path_buf()], egui::vec2(1100.0, 760.0));
    ui.app().panels.folders = folders.iter().map(|f| f.to_path_buf()).collect();
    // (a workspace opened before brings its own panels)
    ui.settle();
    ui.app().panels.show(Panel::Git);
    ui
}

#[test]
fn whose_repository_it_shows() {
    isolated("git_panel::whose_repository_it_shows", || {
        let mut all = Problems::default();
        let (kept, inside) = folder("kept", "inside.txt");
        git(&kept, &["init", "-q", "-b", "trunk"]);
        let (plain, note) = folder("plain", "note.txt");
        let (_, other) = folder("other", "loose.txt");

        // the file is in none, the folder is: a note, then the folder's
        let mut ui = open(&[&kept], &other, false);
        let said = wait(&mut ui, &mut all, "loose.txt is not in a git repository.");
        let branch = wait(&mut ui, &mut all, "⎇ trunk");
        all.check(said.bottom() <= branch.top(), || {
            format!("the note {said} is not above the branch {branch}")
        });
        all.check(find(&ui, "Initialize ").is_none(), || {
            "offers to initialize beside a repository".into()
        });
        ui.shot("git-panel-folder");
        drop(ui);

        // no note where the file is in the repository
        let mut ui = open(&[&kept], &inside, false);
        wait(&mut ui, &mut all, "⎇ trunk");
        all.check(find(&ui, "is not in a git repository").is_none(), || {
            "a note about a file in the repository".into()
        });
        drop(ui);

        // neither, the file in the folder: one button
        let mut ui = open(&[&plain], &note, false);
        wait(&mut ui, &mut all, "The folder plain is not in a git");
        wait(&mut ui, &mut all, "The file note.txt is not in a git");
        wait(&mut ui, &mut all, "Initialize Git in plain...");
        all.check(find(&ui, "open in the Explorer").is_none(), || {
            "warns about a file in the folder".into()
        });
        ui.shot("git-panel-neither-inside");
        drop(ui);

        // no folder: the file's own
        let mut ui = open(&[], &other, false);
        wait(&mut ui, &mut all, "The file loose.txt is not in a git");
        wait(&mut ui, &mut all, "Initialize Git in other...");
        all.check(find(&ui, "The folder").is_none(), || {
            "tells of a folder that is not open".into()
        });
        drop(ui);

        // neither, the file elsewhere: the folder first, a warning, and the
        // file's folder
        for dark in [true, false] {
            let mut ui = open(&[&plain], &other, dark);
            let first = wait(&mut ui, &mut all, "Initialize Git in plain...");
            let warning = wait(
                &mut ui,
                &mut all,
                "loose.txt is not in the folder that is open",
            );
            let second = wait(&mut ui, &mut all, "Initialize Git in other...");
            all.check(
                first.bottom() < warning.top() && warning.bottom() < second.top(),
                || format!("the order is not {first} {warning} {second}"),
            );
            ui.shot(if dark {
                "git-panel-neither-dark"
            } else {
                "git-panel-neither"
            });
            if dark {
                continue;
            }
            // each asks about its own folder
            ui.click_at(second.center());
            wait(
                &mut ui,
                &mut all,
                &other.parent().unwrap().display().to_string(),
            );
            ui.key(egui::Modifiers::NONE, egui::Key::Escape);
            ui.click_at(first.center());
            wait(&mut ui, &mut all, &plain.display().to_string());
            ui.shot("git-panel-ask");
            let yes = (ui.seen().into_iter())
                .find(|s| s.role == Role::Button && s.label == "Initialize")
                .map(|s| s.rect.center());
            match yes {
                Some(at) => ui.click_at(at),
                None => all.add("no Initialize button in the question"),
            }
            // and then the panel shows the new repository
            wait(&mut ui, &mut all, "loose.txt is not in a git repository.");
            wait(&mut ui, &mut all, "Commit message");
            all.check(plain.join(".git").is_dir(), || "plain has no .git".into());
            all.check(!other.with_file_name(".git").exists(), || {
                "the file's folder got a .git".into()
            });
        }
        all.finish();
    });
}

/// A repository of another user, one made while the panel is open, and a
/// git that fails.
#[test]
fn what_git_says_of_a_folder() {
    isolated("git_panel::what_git_says_of_a_folder", || {
        let mut all = Problems::default();
        // one made in a terminal
        let (late, file) = folder("late", "a.txt");
        // (a quarter of a second a frame: the panel looks again by itself
        // every 10 seconds)
        let size = egui::vec2(1100.0, 760.0);
        let mut ui = Ui::paced(false, &[file.clone()], size, 0.25);
        ui.app().panels.folders = vec![late.clone()];
        ui.settle();
        ui.app().panels.show(Panel::Git);
        wait(&mut ui, &mut all, "Initialize Git in late...");
        git(&late, &["init", "-q", "-b", "trunk"]);
        wait(&mut ui, &mut all, "⎇ trunk");
        drop(ui);

        // git takes every repository for another user's
        // SAFETY: this process runs this test alone, and no thread of a
        // window is left.
        unsafe { std::env::set_var("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1") };
        let mut ui = open(&[&late], &file, true);
        wait(&mut ui, &mut all, "Git cannot open the folder late:");
        wait(&mut ui, &mut all, "detected dubious ownership");
        all.check(find(&ui, "Initialize ").is_none(), || {
            "offers to initialize a repository git refuses".into()
        });
        ui.shot("git-panel-refused");
        let trust = wait(&mut ui, &mut all, "Trust This Repository...");
        ui.click_at(trust.center());
        wait(&mut ui, &mut all, "safe.directory in your global");
        ui.shot("git-panel-trust");
        let yes = (ui.seen().into_iter())
            .find(|s| s.role == Role::Button && s.label == "Trust")
            .map(|s| s.rect.center());
        match yes {
            Some(at) => ui.click_at(at),
            None => all.add("no Trust button in the question"),
        }
        wait(&mut ui, &mut all, "⎇ trunk");
        all.finish();
    });
}

#[test]
fn inline_blame_in_preferences() {
    isolated("git_panel::inline_blame_in_preferences", || {
        let mut all = Problems::default();
        let (_, file) = folder("f", "a.txt");
        let mut ui = Ui::sized(false, &[file], egui::vec2(1000.0, 900.0));
        let at = crate::dialogs::PREFERENCE_PAGES
            .iter()
            .position(|(title, _)| *title == EDITING1);
        ui.app().dialogs.open_preference(at.unwrap(), None, 0.0);
        ui.settle();
        ui.shot("inline-blame-setting");
        let label = "Show who last changed the current line (Git blame)";
        let boxed = |ui: &Ui| ui.seen().into_iter().find(|s| s.label == label);
        let seen = boxed(&ui).expect("the check box");
        all.check(seen.toggled == Some(true), || "off at first".into());
        ui.click_at(seen.rect.left_center() + egui::vec2(8.0, 0.0));
        all.check(ui.app().git.blame_off, || "the box does nothing".into());
        // the command of the menu ticks the box
        (ui.app().pending_commands).push(crate::git::CMD_GIT_INLINE_BLAME);
        ui.settle();
        all.check(!ui.app().git.blame_off, || {
            "the command does nothing".into()
        });
        let on = boxed(&ui).and_then(|s| s.toggled);
        all.check(on == Some(true), || "the box is not ticked again".into());
        let page = ui.app().dialogs.preference_page(EDITING1);
        all.check(page.checked(INLINE_BLAME), || "not on the page".into());
        // kept once, by the command's setting
        let kept = crate::config::snapshot(ui.app());
        all.check(!kept.keys().any(|k| k.contains(INLINE_BLAME)), || {
            "kept twice".into()
        });
        all.finish();
    });
}

/// The first thing whose name begins with `part`: a row or a button.
fn named(ui: &Ui, part: &str) -> Option<egui::Rect> {
    (ui.seen().into_iter())
        .find(|s| s.label.starts_with(part))
        .map(|s| s.rect)
}

/// Waits for a row or a button, and clicks it.
fn press(ui: &mut Ui, all: &mut Problems, part: &str) {
    for _ in 0..200 {
        ui.settle();
        if let Some(r) = named(ui, part) {
            let at = egui::pos2(r.left() + r.width().min(90.0) / 2.0, r.center().y);
            ui.click_at(at);
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    all.add(format!("nothing to click: {part}"));
}

/// Waits until `what` holds.
fn until(ui: &mut Ui, all: &mut Problems, name: &str, mut what: impl FnMut(&mut Ui) -> bool) {
    for _ in 0..400 {
        ui.settle();
        if what(ui) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    all.add(format!("did not happen: {name}"));
}

fn read(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repository with a remote, two branches, a tag, a stash, a worktree and
/// changes of each kind.
fn busy(name: &str) -> PathBuf {
    let (dir, _) = folder(name, "a.txt");
    let remote = work_dir().join(format!("{name}-remote.git"));
    std::fs::create_dir_all(&remote).unwrap();
    git(&remote, &["init", "-q", "--bare"]);
    let put = |file: &str, text: &str| {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    git(&dir, &["init", "-q", "-b", "trunk"]);
    git(&dir, &["config", "user.name", "Ann"]);
    git(&dir, &["config", "user.email", "ann@example.org"]);
    put("src/b.rs", "fn b() {}\n");
    put("old.txt", "old\nold\nold\n");
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "First"]);
    git(&dir, &["tag", "v1"]);
    git(&dir, &["switch", "-qc", "topic"]);
    put("topic.txt", "topic\n");
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "On the topic"]);
    git(&dir, &["switch", "-q", "trunk"]);
    put("a.txt", "one\ntwo\nthree\n");
    git(&dir, &["commit", "-qam", "A third line"]);
    git(&dir, &["merge", "-q", "--no-edit", "topic"]);
    let url = remote.display().to_string();
    git(&dir, &["remote", "add", "origin", &url]);
    git(&dir, &["push", "-q", "-u", "origin", "trunk"]);
    put("src/b.rs", "fn b() { a() }\n");
    git(&dir, &["commit", "-qam", "Call a from b", "-m", "Why."]);
    put("a.txt", "put away\n");
    git(&dir, &["stash", "push", "-q", "-m", "Later"]);
    let tree = work_dir()
        .join(format!("{name}-tree"))
        .display()
        .to_string();
    git(&dir, &["worktree", "add", "-q", &tree, "topic"]);
    // staged, changed, deleted and new
    put("src/b.rs", "fn b() { a(1) }\n");
    git(&dir, &["add", "."]);
    put("a.txt", "one\n2\nthree\nfour\n");
    std::fs::remove_file(dir.join("old.txt")).unwrap();
    put("new/c.txt", "c\n");
    dir
}

#[test]
fn changes_versions_and_commits() {
    isolated("git_panel::changes_versions_and_commits", || {
        let mut all = Problems::default();
        let dir = busy("busy");
        let file = dir.join("src/b.rs");
        for dark in [true, false] {
            let mut ui = open(&[&dir], &file, dark);
            for part in [
                "Staged Changes (1)",
                "Changes (3)",
                "a.txt",
                "old.txt",
                "c.txt",
            ] {
                wait(&mut ui, &mut all, part);
            }
            wait(&mut ui, &mut all, "Call a from b");
            wait(&mut ui, &mut all, "Outgoing Changes (1)");
            ui.shot(&format!(
                "git-panel-changes-{}",
                if dark { "dark" } else { "light" }
            ));
        }
        let mut ui = open(&[&dir], &file, false);

        // a file opens as a comparison, whose sides can be changed
        press(&mut ui, &mut all, "a.txt,");
        let ends = |ui: &mut Ui| {
            let app = ui.app();
            let id = app.tabs[app.active].id;
            let ends = app.git.opened_ends(id);
            ends.unwrap_or_default()
        };
        until(&mut ui, &mut all, "a.txt compared with the index", |ui| {
            ends(ui) == "Index > WorkTree"
        });
        all.check(ui.text() == "one\n2\nthree\nfour\n", || {
            "not the file's text".into()
        });
        ui.shot("git-panel-compare");
        press(&mut ui, &mut all, "Index ⏷");
        wait(&mut ui, &mut all, "A third line");
        ui.shot("git-panel-versions");
        press(&mut ui, &mut all, "HEAD");
        until(&mut ui, &mut all, "a.txt compared with HEAD", |ui| {
            ends(ui).starts_with("Commit(\"HEAD\")")
        });

        // staged by the button of its row, and committed
        let row = named(&ui, "a.txt,").unwrap_or(egui::Rect::ZERO);
        ui.hover(row.center());
        ui.shot("git-panel-row");
        let add = (ui.seen().into_iter())
            .find(|s| s.label == "Stage Changes" && row.y_range().contains(s.rect.center().y));
        match add {
            Some(s) => ui.click_at(s.rect.center()),
            None => all.add("no button to stage a file"),
        }
        until(&mut ui, &mut all, "a.txt staged", |_| {
            read(&dir, &["diff", "--cached", "--name-only"]) == "a.txt\nsrc/b.rs"
        });
        wait(&mut ui, &mut all, "Staged Changes (2)");
        press(&mut ui, &mut all, "Commit message");
        ui.type_text("From the panel");
        ui.key(egui::Modifiers::COMMAND, egui::Key::Enter);
        until(&mut ui, &mut all, "the commit", |_| {
            read(&dir, &["log", "-1", "--format=%s"]) == "From the panel"
        });
        wait(&mut ui, &mut all, "Outgoing Changes (2)");
        all.check(
            read(&dir, &["status", "--porcelain"]) == "D old.txt\n?? new/",
            || "more was committed than what was staged".into(),
        );

        // a commit shows its files, and a file both of its versions
        press(&mut ui, &mut all, "Call a from b,");
        press(&mut ui, &mut all, "b.rs,");
        until(&mut ui, &mut all, "a file of a commit", |ui| {
            let ends = ends(ui);
            ends.starts_with("Commit(") && ends.matches("Commit(").count() == 2
        });
        all.check(ui.text() == "fn b() { a() }\n", || {
            "not the version of the commit".into()
        });
        ui.shot("git-panel-graph");
        let row = named(&ui, "Call a from b,").unwrap_or(egui::Rect::ZERO);
        ui.press_at(row.center(), egui::PointerButton::Secondary);
        ui.shot("git-panel-commit-menu");
        press(&mut ui, &mut all, "Copy Commit Message");
        until(&mut ui, &mut all, "the message copied", |ui| {
            ui.clipboard == "Call a from b\n\nWhy."
        });
        all.finish();
    });
}

#[test]
fn repositories_and_menus() {
    isolated("git_panel::repositories_and_menus", || {
        let mut all = Problems::default();
        let dir = busy("many");
        let (second, _) = folder("second", "z.txt");
        git(&second, &["init", "-q", "-b", "trunk"]);
        let file = dir.join("a.txt");
        let mut ui = open(&[&dir, &second], &file, true);
        wait(&mut ui, &mut all, "⎇ trunk*+");
        wait(&mut ui, &mut all, "second");
        for id in [
            crate::git::CMD_GIT_STASHES,
            crate::git::CMD_GIT_TAGS,
            crate::git::CMD_GIT_WORKTREES,
        ] {
            ui.app().pending_commands.push(id);
            ui.settle();
        }
        for part in ["Later", "v1", "many-tree"] {
            wait(&mut ui, &mut all, part);
        }
        ui.shot("git-panel-repositories");
        press(&mut ui, &mut all, "More Actions...");
        wait(&mut ui, &mut all, "Clone");
        ui.shot("git-panel-menu");
        press(&mut ui, &mut all, "Git Settings...");
        wait(&mut ui, &mut all, "Fetch every 3 minutes");
        ui.shot("git-panel-settings");
        ui.key(egui::Modifiers::NONE, egui::Key::Escape);
        all.check(find(&ui, "Fetch every 3 minutes").is_none(), || {
            "Esc does not close Git Settings".into()
        });
        // the list of branches
        press(&mut ui, &mut all, "⎇ trunk");
        wait(&mut ui, &mut all, "topic");
        ui.shot("git-panel-branches");
        ui.key(egui::Modifiers::NONE, egui::Key::Escape);
        press(&mut ui, &mut all, "View as Tree");
        wait(&mut ui, &mut all, "src");
        ui.shot("git-panel-tree");
        // the other repository, with a click
        press(&mut ui, &mut all, "second");
        wait(&mut ui, &mut all, "z.txt");
        all.check(named(&ui, "a.txt,").is_none(), || {
            "still shows the first repository".into()
        });
        ui.shot("git-panel-second");
        all.finish();
    });
}
