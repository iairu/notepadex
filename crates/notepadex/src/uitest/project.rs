//! `nex .`: a folder of the command line is the project. And what a second
//! launch hands to the running NotepadEX.

use super::driver::Ui;
use egui::vec2;
use std::path::{Path, PathBuf};

#[test]
fn a_folder_opens_as_the_project() {
    super::isolated("project::a_folder_opens_as_the_project", || {
        let dir = super::work_dir().canonicalize().unwrap();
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
        let left = crate::cmdline::open_folders(ui.app(), vec![two.clone(), file.clone()], false);
        assert_eq!(left, std::slice::from_ref(&file));
        assert_eq!(ui.app().panels.folders, [shown(&two)]);
        // -openFoldersAsWorkspace joins it
        crate::cmdline::open_folders(ui.app(), vec![three.clone()], true);
        assert_eq!(ui.app().panels.folders, [shown(&two), shown(&three)]);
        // files alone leave the project
        crate::cmdline::open_folders(ui.app(), vec![file], false);
        assert_eq!(ui.app().panels.folders, [shown(&two), shown(&three)]);
        ui.settle();
    });
}

#[test]
fn a_second_launch_keeps_its_switches() {
    super::isolated("project::a_second_launch_keeps_its_switches", || {
        let dir = super::work_dir().canonicalize().unwrap();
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
