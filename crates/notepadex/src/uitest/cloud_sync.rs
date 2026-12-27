//! Long documents that are synced with another device: what is sent and what
//! arrives is made ready while the window goes on.

use super::folders::dropbox::server::now;
use super::folders::{linked, wait, Other, LINK};
use super::{driver::Ui, work_dir};
use nex_sync::{host::DiskFolders, Action, SyncEngine};

/// More than the window does itself (`workers::SMALL`), and still merged.
const LINES: usize = 40_000;

#[test]
fn long_documents_on_two_devices() {
    super::isolated("cloud_sync::long_documents_on_two_devices", || {
        let (server, _) = linked();
        // in a code page: its bytes are not those of the text in memory
        let line = |n: usize| format!("line {n} of a long caf\u{e9} menu\r\n");
        let text: String = (0..LINES).map(line).collect();
        let bytes = |t: &str| -> Vec<u8> { t.chars().map(|c| c as u8).collect() };
        let file = work_dir().join("menu.txt");
        std::fs::write(&file, bytes(&text)).unwrap();
        assert!(text.len() > 2 * crate::workers::SMALL);

        let size = egui::vec2(1000.0, 700.0);
        let mut ui = Ui::sized(false, std::slice::from_ref(&file), size);
        assert_eq!(ui.text(), text);
        let tab = ui.app().tabs[0].id;
        wait(&mut ui, "tracked", |ui| {
            ui.app().cloud.doc_id(tab).is_some()
        });
        let id = ui.app().cloud.doc_id(tab).unwrap().to_owned();

        // The other device gets the bytes of the file.
        let device = Other {
            server,
            disk: DiskFolders::new(work_dir().join("other config")),
        };
        let mut other = SyncEngine::new("app-key", Some(LINK));
        let session = ui.app().session.id.clone();
        other.attach(Some(&session));
        let mut there: Option<Vec<u8>> = None;
        let look = |other: &mut SyncEngine, there: &mut Option<Vec<u8>>| {
            let report = now(other.sync_once(&device));
            assert_eq!(report.error, None);
            for action in report.actions {
                match action {
                    Action::Open { id: of, bytes, .. } | Action::Update { id: of, bytes, .. }
                        if of == id =>
                    {
                        *there = Some(bytes);
                    }
                    other => panic!("{other:?}"),
                }
            }
        };
        let started = std::time::Instant::now();
        let until = |ui: &mut Ui, other: &mut SyncEngine, there: &mut _, want: &[u8]| loop {
            look(other, there);
            if there.as_deref() == Some(want) {
                break;
            }
            assert!(started.elapsed().as_secs() < 60, "not sent");
            std::thread::sleep(std::time::Duration::from_millis(50));
            ui.settle();
        };
        until(&mut ui, &mut other, &mut there, &bytes(&text));

        // So does what is typed here.
        ui.app().doc().replace_range(0, 4, "LINE");
        let typed = text.replacen("line", "LINE", 1);
        until(&mut ui, &mut other, &mut there, &bytes(&typed));

        // It changes the last line, and until that is here the first one is
        // typed in again and again: both stay.
        let last = format!("line {} ", LINES - 1);
        let changed = typed.replace(&last, "the LAST ");
        other.update(&id, bytes(&changed));
        assert_eq!(now(other.sync_once(&device)).error, None);
        let mut keys = 0;
        while !ui.text().contains("the LAST ") {
            assert!(started.elapsed().as_secs() < 90, "not here");
            if keys < 20 {
                ui.app().doc().replace_range(0, 0, "x");
                keys += 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            ui.settle();
        }
        let both = format!("{}{changed}", "x".repeat(keys));
        assert!(ui.text() == both, "{:?}", &ui.text()[..80]);
        assert_eq!(ui.app().tabs.len(), 1);
        there = Some(bytes(&changed));
        until(&mut ui, &mut other, &mut there, &bytes(&both));

        // A long document without a file is known again by its content.
        let note = "a long note\n".repeat(LINES);
        crate::cloud::pose_known(ui.app(), "00000000000000aa", "my note", note.as_bytes());
        ui.app()
            .push_tab(nex_core::Document::from_text(&note), "my note".into());
        let tab = ui.app().tab().id;
        wait(&mut ui, "known", |ui| ui.app().cloud.doc_id(tab).is_some());
        assert_eq!(ui.app().cloud.doc_id(tab), Some("00000000000000aa"));
    });
}
