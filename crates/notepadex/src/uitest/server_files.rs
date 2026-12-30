//! Files the program makes in the project of a document of a server.

use std::path::Path;

use super::driver::Ui;
use super::robot::server;

fn until(ui: &mut Ui, what: &str, mut done: impl FnMut(&mut Ui) -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !done(ui) {
        assert!(
            std::time::Instant::now() < end,
            "never: {what}; {:?}",
            ui.message()
        );
        ui.frame();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn open(ui: &mut Ui, file: &Path) {
    let url = format!("sftp://{}{}", server::NAME, file.display());
    ui.app().open_path(Path::new(&url));
    until(ui, &url, |ui| text_of(ui, &url).is_some());
}

/// The text of the document in front, when it is `url`.
fn text_of(ui: &mut Ui, url: &str) -> Option<String> {
    let app = ui.app();
    let doc = &app.tabs[app.active].doc;
    let it = crate::sftp::url_of(doc.path.as_deref()?)? == url;
    it.then(|| doc.text())
}

/// Run > Edit Project Tasks makes the file on the server, not only its copy
/// here, and never hides one that is there.
#[test]
fn project_tasks_are_made_on_the_server() {
    super::isolated("server_files::project_tasks_are_made_on_the_server", || {
        let dir = super::work_dir();
        let _server = server::Server::start(&dir);
        for (name, value) in server::vars(&dir) {
            // SAFETY: no thread of this process reads the environment yet.
            unsafe { std::env::set_var(name, value) };
        }
        let made = server::home(&dir).join("made");
        let there = server::home(&dir).join("there");
        for project in [&made, &there] {
            std::fs::create_dir_all(project).unwrap();
            std::fs::write(project.join("a.txt"), "text\n").unwrap();
        }
        let theirs = "[{\"label\": \"theirs\", \"command\": \"true\"}]\n";
        std::fs::create_dir_all(there.join(".zed")).unwrap();
        std::fs::write(there.join(".zed/tasks.json"), theirs).unwrap();

        let mut ui = Ui::sized(false, &[], egui::vec2(1000.0, 700.0));
        let ctx = ui.h.ctx.clone();
        for (project, has) in [(&made, "Example task"), (&there, "theirs")] {
            open(&mut ui, &project.join("a.txt"));
            crate::tasks::run(ui.app(), &ctx, crate::tasks::CMD_TASK_EDIT);
            let file = project.join(".zed/tasks.json");
            let url = format!("sftp://{}{}", server::NAME, file.display());
            until(&mut ui, &url, |ui| text_of(ui, &url).is_some());
            let shown = text_of(&mut ui, &url).unwrap();
            assert!(shown.contains(has), "{shown}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), shown);
        }
    });
}

/// Compare HEX with more tabs than two and one view says what to do. It
/// overflowed.
#[test]
fn compare_hex_from_the_third_tab() {
    super::isolated("server_files::compare_hex_from_the_third_tab", || {
        let dir = super::work_dir();
        let files = ["a.txt", "b.txt", "c.txt"].map(|n| dir.join(n));
        for f in &files {
            std::fs::write(f, "text\n").unwrap();
        }
        let mut ui = Ui::sized(false, &files, egui::vec2(1000.0, 700.0));
        until(&mut ui, "three tabs", |ui| ui.app().tabs.len() == 3);
        let ctx = ui.h.ctx.clone();
        ui.app().activate(2);
        crate::hex_view::run(ui.app(), &ctx, crate::hex_view::CMD_COMPARE);
        assert!(ui.app().hex.on.is_empty());
    });
}
