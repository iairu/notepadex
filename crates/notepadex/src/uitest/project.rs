//! `nex .`: a folder of the command line is the project.

use super::driver::Ui;
use egui::vec2;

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

        let mut ui = Ui::sized(false, std::slice::from_ref(&one), vec2(1000.0, 700.0));
        assert_eq!(ui.app().panels.folders, std::slice::from_ref(&one));
        assert!(ui
            .app()
            .panels
            .visible(crate::panels::Panel::FolderAsWorkspace));
        assert_eq!(ui.app().tabs.len(), 1, "its files are not opened");
        assert!(ui.app().tabs[0].doc.path.is_none());

        // what a second launch hands over: another project, and a file
        let left = crate::cmdline::open_folders(ui.app(), vec![two.clone(), file.clone()], false);
        assert_eq!(left, std::slice::from_ref(&file));
        assert_eq!(ui.app().panels.folders, std::slice::from_ref(&two));
        // -openFoldersAsWorkspace joins it
        crate::cmdline::open_folders(ui.app(), vec![three.clone()], true);
        assert_eq!(ui.app().panels.folders, [two.clone(), three.clone()]);
        // files alone leave the project
        crate::cmdline::open_folders(ui.app(), vec![file], false);
        assert_eq!(ui.app().panels.folders, [two, three]);
        ui.settle();
    });
}
