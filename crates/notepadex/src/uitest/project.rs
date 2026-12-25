//! `nex .`: a folder of the command line is the project. And what a second
//! launch hands to the running NotepadEX.

use super::driver::Ui;
use egui::vec2;
use std::path::{Path, PathBuf};

#[test]
fn a_folder_opens_as_the_project() {
    super::isolated("project::a_folder_opens_as_the_project", || {
        let dir = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
        let (one, two, three) = (dir.join("one"), dir.join("two"), dir.join("three"));
        for d in [&one, &two, &three] {
            std::fs::create_dir_all(d).unwrap();
        }
        let file = one.join("a.txt");
        std::fs::write(&file, "text").unwrap();

        // the project's folder is C:\x, not \\?\C:\x
        let shown = |d: &Path| PathBuf::from(crate::devcontainer::plain_path(d));

        let mut ui = Ui::sized(false, std::slice::from_ref(&one), vec2(1000.0, 700.0));
        assert_eq!(ui.app().panels.folders, [shown(&one)]);
        assert!(ui
            .app()
            .panels
            .visible(crate::panels::Panel::FolderAsWorkspace));
        assert_eq!(ui.app().tabs.len(), 1, "its files are not opened");
        assert!(ui.app().tabs[0].doc.path.is_none());

        // what a second launch hands over: another project, and a file
        let hand = |ui: &mut Ui, paths: &[&PathBuf], add_folders| {
            let request = nex_session::instance::Request {
                files: paths.iter().map(|p| p.display().to_string()).collect(),
                add_folders,
                switches: Vec::new(),
            };
            crate::cmdline::handed_over(ui.app(), request);
        };
        hand(&mut ui, &[&two, &file], false);
        assert_eq!(ui.app().tabs[0].doc.path.as_ref(), Some(&file));
        assert_eq!(ui.app().panels.folders, [shown(&two)]);
        // -openFoldersAsWorkspace joins it
        hand(&mut ui, &[&three], true);
        assert_eq!(ui.app().panels.folders, [shown(&two), shown(&three)]);
        // files alone leave the project
        hand(&mut ui, &[&file], false);
        assert_eq!(ui.app().panels.folders, [shown(&two), shown(&three)]);
        ui.settle();
    });
}

#[test]
fn a_second_launch_keeps_its_switches() {
    super::isolated("project::a_second_launch_keeps_its_switches", || {
        let dir = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        let text: String = (1..=200).map(|n| format!("line {n}\n")).collect();
        std::fs::write(&a, &text).unwrap();
        std::fs::write(&b, &text).unwrap();
        let mut ui = Ui::sized(false, std::slice::from_ref(&a), vec2(1000.0, 700.0));
        // through the parser, as a second launch does it
        let hand = |ui: &mut Ui, args: &[&str]| {
            let launch = crate::platform::Launch::parse(args.iter().map(|a| a.into()));
            let request = nex_session::instance::Request {
                files: launch
                    .files
                    .iter()
                    .map(|f| f.display().to_string())
                    .collect(),
                add_folders: launch.folders_as_workspace,
                switches: launch.switches,
            };
            crate::cmdline::handed_over(ui.app(), request);
            ui.settle();
        };
        let place = |ui: &mut Ui| {
            let app = ui.app();
            let t = &app.tabs[app.active];
            let caret = t.doc.selections()[0].caret;
            let line = t.doc.line_of(caret);
            (t.name(), line + 1, caret - t.doc.line_start(line) + 1)
        };
        let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
        hand(
            &mut ui,
            &["-z", "ignored", "-n120", "-c5", "-lpython", "-ro", b],
        );
        assert_eq!(place(&mut ui), ("b.txt".into(), 120, 5));
        let app = ui.app();
        let t = &app.tabs[app.active];
        assert!(t.view.read_only);
        assert_eq!(app.lsp.chosen.get(&t.id).map(|l| l.name), Some("python"));
        // a file that is open already
        hand(&mut ui, &["-n50", a]);
        assert_eq!(place(&mut ui), ("a.txt".into(), 50, 1));
        assert_eq!(ui.app().tabs.len(), 2);
        // without a place, the caret stays
        hand(&mut ui, &[a]);
        assert_eq!(place(&mut ui), ("a.txt".into(), 50, 1));
        hand(&mut ui, &["-p7", a]);
        assert_eq!(place(&mut ui), ("a.txt".into(), 2, 1));
        // a file that is not there: the one in front is left alone
        hand(&mut ui, &["-n9", &format!("{a}.gone")]);
        assert_eq!(place(&mut ui), ("a.txt".into(), 2, 1));
        // the window's own switches stay behind
        hand(&mut ui, &["-notabbar", "-titleAdd=x", "-fullReadOnly", a]);
        assert!(!ui.app().cmdline.no_tabbar && ui.app().cmdline.title_add.is_none());
        assert!(ui.app().cmdline.full_read_only.is_none());
    });
}

fn find(ui: &Ui, label: &str) -> Option<super::driver::Seen> {
    ui.seen().into_iter().find(|s| s.label.trim() == label)
}

/// Opens the menu of what is at `label` and picks `entry`, by way of the
/// sub-menu `sub` if there is one.
fn pick(ui: &mut Ui, label: &str, sub: Option<&str>, entry: &str) {
    let at = find(ui, label).unwrap_or_else(|| panic!("{label}")).rect;
    ui.press_at(at.center(), egui::PointerButton::Secondary);
    if let Some(sub) = sub {
        let at = find(ui, sub).unwrap_or_else(|| panic!("{sub}")).rect;
        ui.click_at(at.center());
        ui.shot("explorer-widen");
    } else {
        ui.shot(&format!("explorer-menu-{}", entry.replace(' ', "-")));
    }
    let at = find(ui, entry).unwrap_or_else(|| panic!("{entry}")).rect;
    ui.click_at(at.center());
}

#[test]
fn a_subfolder_opens_in_a_new_window() {
    super::isolated("project::a_subfolder_opens_in_a_new_window", || {
        let dir = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
        let project = dir.join("project");
        std::fs::create_dir_all(project.join("sub")).unwrap();
        let mut ui = Ui::sized(false, std::slice::from_ref(&project), vec2(1000.0, 700.0));
        let folders = ui.app().panels.folders.clone();
        pick(&mut ui, "sub", None, "Open in New Window");
        assert_eq!(
            super::take_outside(),
            [format!("new window {}", folders[0].join("sub").display())]
        );
        // this window stays as it is
        assert_eq!(ui.app().panels.folders, folders);
        assert_eq!(ui.app().tabs.len(), 1);
    });
}

#[test]
fn the_workspace_widens_to_a_parent_and_back() {
    super::isolated("project::the_workspace_widens_to_a_parent_and_back", || {
        let dir = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
        let src = dir.join("outer").join("app").join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("main.txt"), "text").unwrap();
        let mut ui = Ui::sized(false, std::slice::from_ref(&src), vec2(1000.0, 700.0));
        let before = ui.app().panels.folders.clone();
        let outer = before[0].ancestors().nth(2).unwrap().to_path_buf();
        let widen = "Expand Workspace to Parent Folder";
        pick(
            &mut ui,
            "Folders",
            Some(widen),
            &outer.display().to_string(),
        );
        assert_eq!(ui.app().panels.folders, std::slice::from_ref(&outer));
        // the tree is open down to the folder it was
        assert!(find(&ui, "main.txt").is_some());
        ui.shot("explorer-widened");
        pick(&mut ui, "Folders", None, "Undo Expand Workspace");
        assert_eq!(ui.app().panels.folders, before);
        assert!(super::take_outside().is_empty());
    });
}

#[test]
fn the_workspace_narrows_to_a_folder_and_back() {
    super::isolated(
        "project::the_workspace_narrows_to_a_folder_and_back",
        || {
            let dir = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
            let project = dir.join("project");
            std::fs::create_dir_all(project.join("sub")).unwrap();
            std::fs::write(project.join("sub").join("main.txt"), "text").unwrap();
            let mut ui = Ui::sized(false, std::slice::from_ref(&project), vec2(1000.0, 700.0));
            let before = ui.app().panels.folders.clone();
            pick(&mut ui, "sub", None, "Narrow Workspace to This Folder");
            assert_eq!(ui.app().panels.folders, [before[0].join("sub")]);
            assert!(find(&ui, "main.txt").is_some());
            ui.shot("explorer-narrowed");
            pick(&mut ui, "Folders", None, "Undo Narrow Workspace");
            assert_eq!(ui.app().panels.folders, before);
            assert!(find(&ui, "sub").is_some());
        },
    );
}

#[test]
fn a_new_window_keeps_its_own_folders() {
    super::isolated("project::a_new_window_keeps_its_own_folders", || {
        let dir = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
        let (one, two) = (dir.join("one"), dir.join("two"));
        for d in [&one, &two] {
            std::fs::create_dir_all(d).unwrap();
        }
        let mut ui = Ui::sized(false, std::slice::from_ref(&one), vec2(1000.0, 700.0));
        let shared = crate::config::folders_value(ui.app());
        crate::session::keep_own_folders(ui.app());
        crate::cmdline::open_folders(ui.app(), vec![two.clone()], false);
        let own = ui.app().panels.folders.clone();
        // config.xml goes on with the folders of the other window
        let values = crate::config::snapshot(ui.app());
        assert_eq!(values[crate::config::EXPLORER_FOLDERS], shared);
        // the session has the window's
        let session = crate::session::snapshot(ui.app());
        assert_eq!(session.folders, Some(vec![own[0].display().to_string()]));
        ui.app().panels.folders.clear();
        crate::session::restore_folders(ui.app(), &session);
        assert_eq!(ui.app().panels.folders, own);
    });
}
