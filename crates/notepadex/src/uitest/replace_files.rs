//! Replace in Files, from the Find dialog to its undo.

use super::driver::Ui;
use super::{isolated, work_dir};
use crate::resources::cmd::*;
use std::path::Path;
use std::time::{Duration, Instant};

/// Clicks what has this label, or starts with it.
pub fn press(ui: &mut Ui, label: &str) {
    let seen = ui.seen();
    let at = seen
        .iter()
        .rfind(|s| s.enabled && s.label.starts_with(label))
        .unwrap_or_else(|| {
            let all: Vec<_> = seen.iter().map(|s| &s.label).collect();
            panic!("no {label} in {all:?}")
        })
        .rect
        .center();
    ui.click_at(at);
}

pub fn wait(ui: &mut Ui, text: &str) {
    let started = Instant::now();
    loop {
        ui.settle();
        if ui
            .seen()
            .iter()
            .any(|s| s.label.contains(text) || s.value.contains(text))
        {
            return;
        }
        if started.elapsed() > Duration::from_secs(20) {
            let all: Vec<_> = ui.seen().into_iter().map(|s| s.label + &s.value).collect();
            panic!("no \"{text}\" in {all:#?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// With NOTEPADEX_SHOTS set, pictures of the steps (PPM) go to that folder.
pub fn picture(ui: &mut Ui, name: &str, dark: bool) {
    let Some(dir) = std::env::var_os("NOTEPADEX_SHOTS") else {
        return;
    };
    ui.settle();
    let p = ui.picture();
    let mut out = format!("P6 {} {} 255\n", p.size[0], p.size[1]).into_bytes();
    out.extend(p.px.iter().flat_map(|c| [c[0], c[1], c[2]]));
    let name = format!("{name}{}.ppm", if dark { "-dark" } else { "" });
    std::fs::write(Path::new(&dir).join(name), out).unwrap();
}

fn replaces_and_undoes(dark: bool) {
    let dir = work_dir().join("project");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let open = dir.join("open.txt");
    let main = dir.join("src").join("main.rs");
    let notes = dir.join("notes.md");
    let read = |p: &Path| std::fs::read_to_string(p).unwrap();
    let code = "fn main() {\n    let color = pick_color(\"red\");\n    draw(color);\n}\n";
    let text = "# Colors\n\nEvery color has a name.\n";
    std::fs::write(&open, "a color\n").unwrap();
    std::fs::write(&main, code).unwrap();
    std::fs::write(&notes, text).unwrap();
    let files = [open.clone()];
    let mut ui = Ui::sized(dark, &files, egui::vec2(1400.0, 900.0));
    let ctx = ui.h.ctx.clone();
    ui.app().run_command(&ctx, IDM_SEARCH_FINDINFILES);
    ui.settle();
    let find = &mut ui.app().dialogs.find;
    find.set_text("IDFINDWHAT", "color");
    find.set_text("IDREPLACEWITH", "colour");
    find.set_text("IDD_FINDINFILES_DIR_COMBO", dir.display().to_string());
    find.set_text("IDD_FINDINFILES_FILTERS_COMBO", "*.*");
    find.set_checked("IDD_FINDINFILES_RECURSIVE_CHECK", true);
    find.set_checked("IDMATCHCASE", true);
    ui.settle();
    press(&mut ui, "Replace in Files");
    // nothing is changed before the button is pressed
    wait(&mut ui, "5 matches in 3 files (3 files searched)");
    picture(&mut ui, "preview", dark);
    assert_eq!((read(&main).as_str(), read(&notes).as_str()), (code, text));
    assert!(!ui.app().replace_files.can_undo());
    // but the last line
    press(&mut ui, "Replace in line 3");
    press(&mut ui, "Replace 4 matches in 3 files");
    wait(&mut ui, "Replaced 4 matches in 3 files. 1 of them is open");
    picture(&mut ui, "done", dark);
    let shown: Vec<bool> = [&main, &notes]
        .iter()
        .map(|p| read(p).contains("colour"))
        .collect();
    assert_eq!(shown, [true, true]);
    assert_eq!(
        read(&main).matches("colour").count() + read(&notes).matches("colour").count(),
        3
    );
    assert_eq!(
        (ui.text().as_str(), read(&open).as_str()),
        ("a colour\n", "a color\n")
    );
    // Local History has them as they were, under the path a tab has
    let root = crate::local_history::root();
    for (path, was) in [(&main, code), (&notes, text)] {
        let path = &std::fs::canonicalize(path).unwrap();
        let all = crate::local_history::entries(&root, path);
        assert_eq!(all.len(), 1, "{path:?}");
        assert_eq!(all[0].source, "replace");
        assert_eq!(
            read(&crate::local_history::entry_path(&root, path, &all[0])),
            was
        );
    }
    press(&mut ui, "Undo");
    wait(&mut ui, "Undid the replacement of \"color\" in 3 files");
    picture(&mut ui, "undone", dark);
    assert_eq!((read(&main).as_str(), read(&notes).as_str()), (code, text));
    assert_eq!(ui.text(), "a color\n");
    assert!(!ui.app().doc().is_dirty());
    assert!(!ui.app().replace_files.can_undo());
    // opened now, the file finds its versions
    ui.app().open_path(&main);
    let path = ui.app().doc().path.clone().unwrap();
    assert!(!crate::local_history::entries(&root, &path).is_empty());
}

#[test]
fn from_the_dialog_to_undo() {
    isolated("replace_files::from_the_dialog_to_undo", || {
        replaces_and_undoes(false)
    });
}

#[test]
fn in_the_dark() {
    isolated("replace_files::in_the_dark", || replaces_and_undoes(true));
}

/// The same in a remote folder, on the server of
/// `NOTEPADEX_SFTP_TEST=user@host:port`.
#[test]
fn on_a_server() {
    use nex_core::ssh::{local_of, run, Server};
    let Ok(target) = std::env::var("NOTEPADEX_SFTP_TEST") else {
        return;
    };
    isolated("replace_files::on_a_server", move || {
        std::env::set_var("NOTEPADEX_SFTP_CACHE", work_dir().join("copies"));
        let server = Server::parse(&target).unwrap();
        let there = |c: &str| run(&server, c).unwrap();
        let dir = there("mktemp -d").trim().to_string();
        // root may write everything
        let locked = there("id -u").trim() != "0";
        if locked {
            there(&format!(
                "cd {dir}; printf color > locked.txt; chmod 444 locked.txt"
            ));
        }
        there(&format!(
            "cd {dir}; printf 'caf\\351 color' > w.txt; mkdir 'a b'; printf 'one color\\ntwo color\\n' > 'a b/x.txt'; chmod 640 'a b/x.txt'; \
             printf 'color' > y.txt; printf 'none' > z.txt; ln -s x.txt 'a b/link'"
        ));
        let all = || {
            there(&format!(
                "cd {dir}; cat 'a b/x.txt' y.txt z.txt; ls -l 'a b/x.txt' | cut -c1-10"
            ))
        };
        let before = all();
        let root = local_of(&server, &dir);
        std::fs::create_dir_all(&root).unwrap();
        let mut ui = Ui::sized(false, &[], egui::vec2(1400.0, 900.0));
        let ctx = ui.h.ctx.clone();
        ui.app().run_command(&ctx, IDM_SEARCH_FINDINFILES);
        ui.settle();
        let find = &mut ui.app().dialogs.find;
        find.set_text("IDFINDWHAT", "color");
        find.set_text("IDREPLACEWITH", "colour");
        find.set_text("IDD_FINDINFILES_DIR_COMBO", root.display().to_string());
        find.set_text("IDD_FINDINFILES_FILTERS_COMBO", "*.*");
        find.set_checked("IDD_FINDINFILES_RECURSIVE_CHECK", true);
        ui.settle();
        press(&mut ui, "Replace in Files");
        let searched = 4 + usize::from(locked);
        wait(
            &mut ui,
            &format!("4 matches in 3 files ({searched} files searched)"),
        );
        let bytes = || there(&format!("od -An -c {dir}/w.txt"));
        let latin1 = bytes();
        if locked {
            use egui_kittest::kittest::Queryable;
            press(&mut ui, "Left out (1)");
            assert!(ui.h.query_by_label_contains("write-protected").is_some());
        }
        picture(&mut ui, "server-preview", false);
        assert_eq!(all(), before);
        press(&mut ui, "Replace in line 2");
        press(&mut ui, "Replace 3 matches in 3 files");
        wait(&mut ui, "Replaced 3 matches in 3 files");
        assert!(
            bytes().contains("351       c   o   l   o   u   r"),
            "{}",
            bytes()
        );
        assert_eq!(all(), "one colour\ntwo color\ncolournone-rw-r-----\n");
        // a file changed since stays as it is
        there(&format!("printf more >> {dir}/y.txt"));
        press(&mut ui, "Undo");
        wait(&mut ui, "Undid the replacement of \"color\" in 2 files");
        assert_eq!(bytes(), latin1);
        assert_eq!(all(), before.replace("colornone", "colourmorenone"));
        there(&format!("rm -rf {dir}"));
    });
}
