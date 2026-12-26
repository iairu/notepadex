//! The window closes: it is gone at once, and comes back only to ask.

use super::driver::Ui;
use super::isolated;
use crate::saving::SLOW_DISK;
use egui::{vec2, ViewportId};
use std::path::PathBuf;
use std::time::Duration;

/// The window's close button. Whether it closes in that frame.
fn close(ui: &mut Ui) -> bool {
    ui.window.clear();
    let input = ui.h.input_mut();
    let window = input.viewports.get_mut(&ViewportId::ROOT).unwrap();
    window.events.push(egui::ViewportEvent::Close);
    ui.frame();
    !ui.window.iter().any(|w| w == "CancelClose")
}

fn gone(ui: &mut Ui) -> bool {
    crate::leaving::gone(ui.app())
}

fn wants_to_close(ui: &Ui) -> bool {
    ui.window.iter().any(|w| w == "Close")
}

fn a_file(name: &str) -> PathBuf {
    let path = super::work_dir().join(name);
    std::fs::write(&path, "text\n").unwrap();
    path
}

/// Without a session: what is unsaved is asked about.
fn window(files: &[PathBuf]) -> Ui {
    Ui::sized(false, files, vec2(1000.0, 700.0))
}

#[test]
fn nothing_to_ask() {
    isolated("closing::nothing_to_ask", || {
        let mut ui = window(&[]);
        assert!(!gone(&mut ui));
        assert!(close(&mut ui) && gone(&mut ui));
    });
}

#[test]
fn unsaved_text_is_kept_unseen() {
    isolated("closing::unsaved_text_is_kept_unseen", || {
        let mut ui = Ui::launched(false, vec!["-multiInst".into()], vec2(1000.0, 700.0), 0.25);
        ui.type_text("not saved");
        assert!(close(&mut ui) && gone(&mut ui));
        // the last sync does not hold the window either
        crate::cloud::pose_unsent(ui.app());
        eframe::App::on_exit(ui.app(), None);
        let store = nex_session::store::Store::open_default().unwrap();
        // let go: the next window has it
        let session = store.previous().expect("held or not stored");
        assert_eq!(session.tabs[0].text.as_deref(), Some("not saved"));
        assert!(store.claim(&session.id).is_some());
    });
}

#[test]
fn a_question_is_asked_in_the_window() {
    isolated("closing::a_question_is_asked_in_the_window", || {
        let mut ui = window(&[]);
        ui.type_text("not saved");
        assert!(!close(&mut ui) && !gone(&mut ui));
        assert!(!ui.app().close_queue.is_empty());
    });
}

#[test]
fn a_file_that_is_being_saved() {
    isolated("closing::a_file_that_is_being_saved", || {
        let file = a_file("a.txt");
        let mut ui = Ui::launched(
            false,
            vec!["-multiInst".into(), file.clone().into()],
            vec2(1000.0, 700.0),
            0.25,
        );
        ui.slow_disk = true;
        let save = |ui: &mut Ui| {
            let ctx = ui.h.ctx.clone();
            ui.app()
                .run_command(&ctx, crate::resources::cmd::IDM_FILE_SAVE);
        };
        // one that fails: a folder in its place cannot be written
        ui.type_text("one ");
        let slow = SLOW_DISK.lock().unwrap();
        save(&mut ui);
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(!close(&mut ui) && gone(&mut ui));
        ui.window.clear();
        drop(slow);
        for _ in 0..400 {
            ui.frame();
            if !gone(&mut ui) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!gone(&mut ui), "the window did not come back");
        assert!(!wants_to_close(&ui));
        assert!(ui.app().doc().is_dirty() && ui.app().doc().text() == "one text\n");
    });
}

#[test]
fn it_waits_for_another_process() {
    isolated("closing::it_waits_for_another_process", || {
        // a link to sync with
        std::env::set_var("NOTEPADEX_DROPBOX_APP_KEY", "key");
        let mark = crate::leaving::other_process_works();
        let mut ui = window(&[]);
        assert!(!crate::cloud::started(ui.app()));
        drop(mark);
        for _ in 0..20 {
            ui.frame();
        }
        assert!(crate::cloud::started(ui.app()));
    });
}

#[cfg(unix)]
#[test]
fn uploads_of_another_process() {
    isolated("closing::uploads_of_another_process", || {
        // a server that never answers
        let ssh = std::env::temp_dir().join(format!("nex-ssh-{}", std::process::id()));
        std::fs::write(&ssh, "#!/bin/sh\nexec sleep 20\n").unwrap();
        std::fs::set_permissions(&ssh, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        std::env::set_var("NOTEPADEX_SSH", &ssh);
        let (server, remote) = crate::sftp::parse_url("sftp://me@host/home/a.txt").unwrap();
        let root = crate::sftp::cache_root();
        let copy = crate::sftp::local_path(&root, &server, &remote);
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::write(&copy, "one\n").unwrap();
        let note = |unsent: bool| {
            let name = copy.strip_prefix(&root).unwrap().to_str().unwrap();
            let all = serde_json::json!({ "copies": { name: { "unsent": unsent } } });
            std::fs::write(root.join("copies.json"), all.to_string()).unwrap();
        };
        let frames = |ui: &mut Ui| (0..10).for_each(|_| ui.frame());
        let sends = |ui: &mut Ui| ui.app().sftp.kept.is_sending();

        // the process whose window is gone gets it there
        note(true);
        let mark = || crate::leaving::mark_of_another(&root.join("sending"), "sending");
        let other = mark();
        let mut ui = window(&[]);
        frames(&mut ui);
        assert!(!sends(&mut ui));
        note(false);
        drop(other);
        frames(&mut ui);
        assert!(!sends(&mut ui) && !ui.app().sftp.kept.is_unsent(&copy));

        // saved here meanwhile: goes after it
        note(true);
        let other = mark();
        let mut ui = window(&[]);
        frames(&mut ui);
        crate::sftp::saved_file(ui.app(), &copy);
        frames(&mut ui);
        assert!(!sends(&mut ui));
        note(false);
        drop(other);
        frames(&mut ui);
        assert!(sends(&mut ui) && ui.app().sftp.kept.is_unsent(&copy));
        drop(ui);

        // killed as soon as a save has written the copy: the next start
        // knows that it is not on the server
        note(false);
        let mut ui = window(&[]);
        ui.slow_disk = true;
        ui.app().open_path(&copy);
        ui.app().doc().insert("two ");
        let slow = SLOW_DISK.lock().unwrap();
        let ctx = ui.h.ctx.clone();
        ui.app()
            .run_command(&ctx, crate::resources::cmd::IDM_FILE_SAVE);
        frames(&mut ui);
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "one\n");
        let kept = std::fs::read_to_string(root.join("copies.json")).unwrap();
        assert!(kept.contains("\"unsent\":true"), "{kept}");
        assert!(!sends(&mut ui));
        drop(slow);
        for _ in 0..400 {
            ui.frame();
            if sends(&mut ui) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(sends(&mut ui));
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "two one\n");
        let _ = std::fs::remove_file(&ssh);
    });
}
