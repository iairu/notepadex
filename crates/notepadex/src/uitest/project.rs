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
        // changes that monitoring would lose, from the command line and the
        // menu: it says so
        ui.app().doc().replace_range(0, 0, "my ");
        let ctx = ui.h.ctx.clone();
        let monitored = |ui: &mut Ui| {
            let view = &ui.app().tab().view;
            (view.monitoring, view.read_only)
        };
        for menu in [false, true] {
            match menu {
                false => hand(&mut ui, &["-monitor", a]),
                true => ui
                    .app()
                    .run_command(&ctx, crate::resources::cmd::IDM_VIEW_MONITORING),
            }
            ui.settle();
            assert_eq!(monitored(&mut ui), (false, false), "{menu}");
            assert_eq!(ui.dialogs(), ["Monitoring problem"], "{menu}");
            let ok = ui.seen().into_iter().find(|s| s.label == "OK").unwrap();
            ui.click_at(ok.rect.center());
        }
        ui.app().doc().undo();
        ui.app().doc().mark_clean();
        hand(&mut ui, &["-monitor", a]);
        assert_eq!(monitored(&mut ui), (true, true));
        ui.app()
            .run_command(&ctx, crate::resources::cmd::IDM_VIEW_MONITORING);
        assert_eq!(monitored(&mut ui), (false, false));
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
fn the_workspace_closes_and_its_files_stay_open() {
    super::isolated(
        "project::the_workspace_closes_and_its_files_stay_open",
        || {
            let dir = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
            let (one, two) = (dir.join("one"), dir.join("two"));
            for d in [&one, &two] {
                std::fs::create_dir_all(d).unwrap();
            }
            let file = one.join("main.txt");
            std::fs::write(&file, "text").unwrap();
            let mut ui = Ui::sized(false, &[one.clone(), file], vec2(1000.0, 700.0));
            ui.app().tab().doc.insert("unsaved ");
            let open = |ui: &mut Ui| {
                let tabs = ui.app().tabs.iter();
                tabs.map(|t| (t.doc.path.clone(), t.doc.is_dirty()))
                    .collect::<Vec<_>>()
            };
            let before = open(&mut ui);
            assert!(before.iter().any(|(p, dirty)| p.is_some() && *dirty));
            let close = "Close This Workspace";
            pick(&mut ui, "Folders", None, close);
            assert!(ui.app().panels.folders.is_empty());
            assert_eq!(open(&mut ui), before);
            assert!(find(&ui, "Open Folder").is_some());
            ui.shot("explorer-closed");
            // nothing left to close
            let at = find(&ui, "Folders").unwrap().rect;
            ui.press_at(at.center(), egui::PointerButton::Secondary);
            assert!(find(&ui, close).is_none());
            ui.click_at(egui::pos2(700.0, 400.0));
            // several folders close together, from the menu of any of them
            crate::cmdline::open_folders(ui.app(), vec![one, two], false);
            ui.settle();
            assert_eq!(ui.app().panels.folders.len(), 2);
            pick(&mut ui, "two", None, close);
            assert!(ui.app().panels.folders.is_empty());
            assert_eq!(open(&mut ui), before);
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

#[test]
fn a_second_launch_brings_the_minimized_window_back() {
    super::isolated(
        "project::a_second_launch_brings_the_minimized_window_back",
        || {
            let dir = nex_core::fs::canonicalize(&super::work_dir()).unwrap();
            let file = dir.join("a.txt");
            std::fs::write(&file, "text").unwrap();
            let mut ui = Ui::launched(false, vec!["-nosession".into()], vec2(1000.0, 700.0), 0.25);

            // a minimized window has no frames, only `App::logic`
            let mut minimized = egui::RawInput::default();
            let root = minimized.viewports.entry(egui::ViewportId::ROOT);
            root.or_default().minimized = Some(true);
            let ctx = ui.h.ctx.clone();
            let mut logic = |ui: &mut Ui| {
                let mut frame = eframe::Frame::_new_kittest();
                let out = ctx.run_logic(&minimized, |ctx| {
                    eframe::App::logic(ui.app(), ctx, &mut frame);
                });
                let mut commands = out.viewport_commands;
                commands.remove(&egui::ViewportId::ROOT).unwrap_or_default()
            };
            assert_eq!(logic(&mut ui), [], "it stays where it is");

            let config = nex_session::store::config_dir().unwrap();
            let request = nex_session::instance::Request {
                files: vec![file.display().to_string()],
                ..Default::default()
            };
            assert!(nex_session::instance::hand_over(&config, &request));
            use egui::ViewportCommand::{Focus, Minimized, Visible};
            assert_eq!(
                logic(&mut ui),
                [Visible(true), Minimized(false), Focus],
                "it comes to the front"
            );
            assert_eq!(logic(&mut ui), [], "once");
            // and has frames again
            ui.settle();
            assert_eq!(ui.app().tab().doc.path.as_ref(), Some(&file));
        },
    );
}
