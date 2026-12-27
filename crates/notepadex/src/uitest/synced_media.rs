//! The pictures and handwriting of notes that are synced with another device
//! (crate::cloud::embedded), through a Dropbox in memory.

use super::folders::dropbox::server::now;
use super::folders::{linked, wait, Other, LINK};
use super::{driver::Ui, work_dir};
use crate::ink::drawing::{Drawing, Pen, Point, Stroke, TEXT};
use egui::{pos2, vec2};
use nex_sync::host::DiskFolders;
use nex_sync::{Action, SyncEngine, MAX_EMBEDDED_BYTES};
use std::path::PathBuf;

const NOTE: &str = "# Physics, lecture 4\n\nEnergy is **conserved**:\n\n\
                    ![Handwriting](img/ink%201.svg)\n\n\
                    The whole lecture: ![Lecture](lecture.mp4)\n\n\
                    ![Plan](../secret.png)\n\nAsk about the exam.\n";

/// Waves, as a drawing of this program.
fn drawing(waves: usize) -> Vec<u8> {
    let point = |wave: usize, n: usize| {
        let (x, y) = (n as f32 * 6.0, 60.0 + 45.0 * wave as f32);
        Point {
            at: pos2(20.0 + x, y + 18.0 * (x / 22.0).sin()),
            force: Some(0.5),
        }
    };
    let stroke = |wave: usize| Stroke {
        pen: Pen::Ink,
        color: if wave == 0 { TEXT } else { "#1c7ed6" }.to_owned(),
        width: 4.6,
        points: (0..60).map(|n| point(wave, n)).collect(),
    };
    let drawing = Drawing {
        size: vec2(420.0, 60.0 + 45.0 * waves as f32),
        strokes: (0..waves).map(stroke).collect(),
    };
    drawing.to_svg().into_bytes()
}

fn has(ui: &Ui, label: &str) -> bool {
    let mut seen = ui.seen().into_iter();
    seen.any(|s| s.label.contains(label) || s.value.contains(label))
}

fn press(ui: &mut Ui, label: &str) {
    let all = ui.seen();
    let it = all.iter().find(|s| s.label == label);
    let at = it.unwrap_or_else(|| panic!("no {label}")).rect.center();
    ui.click_at(at);
    ui.settle();
}

fn write_note() -> PathBuf {
    let folder = work_dir().join("Notes");
    std::fs::create_dir_all(folder.join("img")).unwrap();
    std::fs::write(folder.join("img/ink 1.svg"), drawing(1)).unwrap();
    std::fs::write(work_dir().join("secret.png"), b"secret").unwrap();
    let film = std::fs::File::create(folder.join("lecture.mp4")).unwrap();
    film.set_len(MAX_EMBEDDED_BYTES + (12 << 20)).unwrap();
    let note = folder.join("Physics.md");
    std::fs::write(&note, NOTE).unwrap();
    note
}

#[test]
fn nothing_is_said_without_cloud_sync() {
    super::isolated("synced_media::nothing_is_said_without_cloud_sync", || {
        let note = write_note();
        let mut ui = Ui::sized(false, &[note], vec2(1000.0, 700.0));
        for _ in 0..20 {
            ui.frame();
        }
        assert!(!has(&ui, "Not synced"));
    });
}

#[test]
fn pictures_on_two_devices() {
    super::isolated("synced_media::pictures_on_two_devices", || {
        let (server, config) = linked();
        let note = write_note();
        let size = vec2(1000.0, 700.0);
        let mut ui = Ui::sized(false, std::slice::from_ref(&note), size);
        ui.app().live_markdown.set_all(true);
        ui.settle();

        // What cannot be synced is named.
        let bar = "Not synced to the cloud: lecture.mp4 (62.0 MB) and secret.png";
        wait(&mut ui, "named", |ui| has(ui, bar));
        ui.shot("not-synced-light");
        press(&mut ui, "Show Next");
        assert_eq!(ui.app().doc().selected_text(), "lecture.mp4");
        press(&mut ui, "Show Next");
        assert_eq!(ui.app().doc().selected_text(), "../secret.png");
        press(&mut ui, "Not Now");
        assert!(!has(&ui, "Not synced"));

        // The other device gets the note and its handwriting.
        let device = Other {
            server,
            disk: DiskFolders::new(work_dir().join("other config")),
        };
        let mut other = SyncEngine::new("app-key", Some(LINK));
        let session = ui.app().session.id.clone();
        other.attach(Some(&session));
        let report = now(other.sync_once(&device));
        let [Action::Open { id, .. }] = &report.actions[..] else {
            panic!("{report:?}")
        };
        let id = id.clone();
        let all = ["img/ink 1.svg", "lecture.mp4"].map(String::from);
        other.set_embedded(&id, None, all.to_vec());
        let there = device.disk.kept_folder(&id).unwrap();
        let ink = there.join("img/ink 1.svg");
        wait(&mut ui, "sent", |_| {
            assert_eq!(now(other.sync_once(&device)).error, None);
            ink.is_file()
        });
        assert!(std::fs::read(&ink).unwrap() == drawing(1));
        assert!(!there.join("lecture.mp4").exists());

        // Drawn on there, it changes beside the note here.
        std::fs::write(&ink, drawing(2)).unwrap();
        assert_eq!(now(other.sync_once(&device)).error, None);
        let here = note.with_file_name("img").join("ink 1.svg");
        wait(&mut ui, "changed", |_| {
            std::fs::read(&here).unwrap() == drawing(2)
        });

        // A note of the other device, which has no file here.
        let text = "# From the other computer\n\n![Handwriting](img/waves.svg)\n\nThe end.\n";
        let second = other.open(&device, "Waves.md", text.into());
        std::fs::create_dir_all(work_dir().join("There/img")).unwrap();
        std::fs::write(work_dir().join("There/img/waves.svg"), drawing(3)).unwrap();
        let folder = work_dir().join("There").to_string_lossy().into_owned();
        other.set_embedded(&second, Some(folder), vec!["img/waves.svg".into()]);
        other.set_session(vec![id, second.clone()], Some(second.clone()), "Other");
        assert_eq!(now(other.sync_once(&device)).error, None);
        let kept = config
            .join("sync-embedded")
            .join(&second)
            .join("img/waves.svg");
        wait(&mut ui, "opened", |ui| ui.app().tabs.len() == 2);
        ui.app().active = 1;
        let tab = ui.app().tabs[1].id;
        let markdown = nex_core::lang::by_name("markdown").unwrap();
        ui.app().lsp.chosen.insert(tab, markdown);
        wait(&mut ui, "arrived", |_| kept.is_file());
        assert!(std::fs::read(&kept).unwrap() == drawing(3));
        let shown = |ui: &mut Ui| {
            use crate::live_images::Shown;
            let live = ui.app().tabs[1].view.live_md.as_ref();
            let pics = live.map(|l| l.pics.clone()).unwrap_or_default();
            let mut all = pics.values().flat_map(|p| &p.placed);
            all.any(|p| matches!(p.shown, Shown::Picture(_)))
        };
        wait(&mut ui, "shown", shown);
        ui.shot("arrived-picture");

        // Saved as a file, the note has its picture beside it.
        let saved = work_dir().join("Saved");
        std::fs::create_dir_all(&saved).unwrap();
        ui.app().tabs[1].doc.path = Some(saved.join("Waves.md"));
        wait(&mut ui, "copied", |_| saved.join("img/waves.svg").is_file());
        assert!(std::fs::read(saved.join("img/waves.svg")).unwrap() == drawing(3));
        wait(&mut ui, "shown beside the file", shown);
    });
}

#[test]
fn both_draw_on_the_same_picture() {
    super::isolated("synced_media::both_draw_on_the_same_picture", || {
        let note = write_note();
        let file = note.with_file_name("img").join("ink 1.svg");
        let mut ui = Ui::sized(false, &[note], vec2(1000.0, 700.0));
        ui.app().live_markdown.set_all(true);
        ui.settle();
        let tab = ui.app().tabs[0].id;
        crate::ink::open(ui.app(), tab, "img/ink%201.svg");
        ui.settle();
        let strokes = |ui: &mut Ui| {
            let sheet = ui.app().ink.sheet.as_ref();
            sheet.expect("it is drawn on").drawing.strokes.len()
        };
        assert_eq!(strokes(&mut ui), 1);
        // The same wave, and one more.
        std::fs::write(&file, drawing(2)).unwrap();
        crate::ink::arrived(ui.app(), &file);
        assert_eq!(strokes(&mut ui), 2);
        ui.settle();
        let saved = std::fs::read(&file).unwrap();
        let saved = Drawing::from_svg(&String::from_utf8(saved).unwrap());
        assert_eq!(saved.unwrap().strokes.len(), 2);
    });
}
