//! Long documents that are synced with another device: what is sent and what
//! arrives is made ready while the window goes on.

use super::folders::dropbox::server::now;
use super::folders::{linked, press, shows, wait, Other, LINK};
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

/// A picture with every colour there is room for: compressed, its bytes are
/// like noise.
fn picture() -> Vec<u8> {
    let pixel = |x: u32, y: u32| {
        let n = (x * 7919 + y * 104_729).wrapping_mul(2_654_435_761);
        image::Rgb([(n >> 8) as u8, (n >> 16) as u8, (n >> 24) as u8])
    };
    let picture = image::RgbImage::from_fn(64, 48, pixel);
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner()
}

/// The PDF of the viewer's tests with what most have after the first line.
fn pdf() -> Vec<u8> {
    let mut pdf = crate::pdf_view::tests::sample();
    pdf.extend(b"\n%\xE2\xE3\xCF\xD3 \x81\x8D\x8F\x90\x9D\xFF\n");
    pdf
}

/// What another computer has open shows here as its file would, although
/// there is no file here.
#[test]
fn documents_of_another_computer_in_their_views() {
    super::isolated(
        "cloud_sync::documents_of_another_computer_in_their_views",
        || {
            let (server, _) = linked();
            let mut ui = Ui::sized(false, &[], egui::vec2(1000.0, 700.0));
            ui.app().live_markdown.set_all(true);
            ui.app().doc().insert("a note of this computer");
            let own = ui.app().tabs[0].id;
            wait(&mut ui, "tracked", |ui| {
                ui.app().cloud.doc_id(own).is_some()
            });

            let device = Other {
                server,
                disk: DiskFolders::new(work_dir().join("other config")),
            };
            let mut other = SyncEngine::new("app-key", Some(LINK));
            let session = ui.app().session.id.clone();
            other.attach(Some(&session));
            assert_eq!(now(other.sync_once(&device)).error, None);

            let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"/>"#;
            let board = "---\nkanban-plugin: board\n---\n\n## To do\n\n- [ ] one\n";
            let files: Vec<(&str, Vec<u8>)> = vec![
                ("plan.md", b"# Plan\n\nSome *text*.\n".to_vec()),
                ("board.md", board.into()),
                ("photo.png", picture()),
                ("logo.svg", svg.into()),
                ("paper.pdf", pdf()),
                ("map.canvas", br#"{"nodes":[],"edges":[]}"#.to_vec()),
                ("classes.uxf", b"<diagram program=\"umlet\"/>".to_vec()),
                ("flow.drawio", b"<mxfile/>".to_vec()),
                ("sketch.excalidraw", br#"{"elements":[]}"#.to_vec()),
                ("numbers.tsv", b"a, b\tc\n1, 2\t3\n".to_vec()),
                ("book.xlsx", b"a,b\n1,2\n".to_vec()),
                ("code.ipynb", b"# %%\nprint(1)\n".to_vec()),
                ("notes.base", b"views:\n".to_vec()),
                ("main.rs", b"fn main() {}\n".to_vec()),
            ];
            for (name, bytes) in &files {
                other.open(&device, name, bytes.clone());
            }
            assert_eq!(now(other.sync_once(&device)).error, None);
            let all = files.len() + 1;
            wait(&mut ui, "all are here", |ui| ui.app().tabs.len() == all);

            let mut wrong = Vec::new();
            for (name, bytes) in &files {
                let app = ui.app();
                let i = app.tabs.iter().position(|t| t.name() == *name).unwrap();
                app.active = i;
                ui.settle();
                let app = ui.app();
                assert!(app.tabs[i].doc.path.is_none(), "{name}");
                let shown = match *name {
                    "plan.md" => {
                        app.tabs[i].view.live_md.is_some() && !crate::kanban::shows(app, i)
                    }
                    "board.md" => crate::kanban::shows(app, i),
                    "photo.png" | "logo.svg" => crate::image_view::shows(app, i),
                    "paper.pdf" => crate::pdf_view::shows(app, i),
                    "map.canvas" => crate::canvas::shows(app, i),
                    "classes.uxf" => crate::umlet::shows(app, i),
                    "flow.drawio" => crate::diagram::is_drawio(app, i) == Some(true),
                    "sketch.excalidraw" => crate::diagram::is_drawio(app, i) == Some(false),
                    "numbers.tsv" => crate::csv_view::is_table(app, i),
                    "book.xlsx" => crate::csv_view::shows(app, i),
                    "code.ipynb" => {
                        crate::repl::notebook_of(&app.tabs[i].doc).is_some()
                            && crate::lsp::language_of(app, i).name == "python"
                    }
                    "notes.base" => crate::note_query::ui::is_base(app, i),
                    _ => crate::lsp::language_of(app, i).name == "rust",
                };
                if !shown {
                    wrong.push(format!("{name} is not shown as what it is"));
                }
                if app.tabs[i].doc.to_bytes() != *bytes {
                    wrong.push(format!("{name} has other bytes"));
                }
                // the picture and the pages can be read
                if ["photo.png", "logo.svg", "paper.pdf"].contains(name) {
                    let bad = ["could not be", "Cannot"];
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    ui.settle();
                    for s in ui.seen() {
                        if bad.iter().any(|b| s.label.contains(b)) {
                            wrong.push(format!("{name}: {}", s.label));
                        }
                    }
                }
                ui.shot(&format!("synced-{name}"));
            }
            assert!(wrong.is_empty(), "{wrong:#?}");
        },
    );
}

/// A PDF and a picture arrive on the other computer as they are here.
#[test]
fn files_that_are_no_text_are_sent_unchanged() {
    super::isolated(
        "cloud_sync::files_that_are_no_text_are_sent_unchanged",
        || {
            let (server, _) = linked();
            let files = [("photo.png", picture()), ("paper.pdf", pdf())];
            let paths = files.each_ref().map(|(name, bytes)| {
                let path = work_dir().join(name);
                std::fs::write(&path, bytes).unwrap();
                path
            });
            let mut ui = Ui::sized(false, &paths, egui::vec2(1000.0, 700.0));
            wait(&mut ui, "tracked", |ui| {
                let app = ui.app();
                (app.tabs.iter()).all(|t| app.cloud.doc_id(t.id).is_some())
            });

            let device = Other {
                server,
                disk: DiskFolders::new(work_dir().join("other config")),
            };
            let mut other = SyncEngine::new("app-key", Some(LINK));
            other.attach(Some(&ui.app().session.id.clone()));
            let mut there = std::collections::BTreeMap::new();
            let started = std::time::Instant::now();
            while there.len() < files.len() {
                assert!(started.elapsed().as_secs() < 60, "not sent");
                let report = now(other.sync_once(&device));
                assert_eq!(report.error, None);
                for action in report.actions {
                    if let Action::Open { name, bytes, .. } = action {
                        there.insert(name, bytes);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
                ui.settle();
            }
            for (name, bytes) in &files {
                assert!(there[*name] == *bytes, "{name}");
            }
        },
    );
}

/// The window says that the user is signed in while the first sync still
/// runs, how far it is, and what to do when nothing happens. The link is on
/// the disk by then.
#[test]
fn signing_in_shows_at_once() {
    super::isolated("cloud_sync::signing_in_shows_at_once", || {
        let (server, config) = linked();
        std::fs::remove_file(config.join("sync.json")).unwrap();
        // Another device has a few documents in the cloud.
        let device = Other {
            server,
            disk: DiskFolders::new(work_dir().join("other config")),
        };
        let mut other = SyncEngine::new("app-key", Some(LINK));
        other.attach(Some("aaaa"));
        for n in 0..4 {
            other.open(&device, &format!("{n}.txt"), b"text".to_vec());
        }
        assert_eq!(now(other.sync_once(&device)).error, None);

        let mut ui = Ui::sized(false, &[], egui::vec2(1000.0, 900.0));
        ui.app().cloud.window_open = true;
        wait(&mut ui, "started", |ui| shows(ui, "Link Dropbox..."));
        press(&mut ui, "Link Dropbox...");
        wait(&mut ui, "the page", |ui| {
            shows(ui, "when you are done there")
        });
        assert!(shows(&ui, "restart NotepadEX and link again"));
        assert!(shows(&ui, "Restart NotepadEX"));
        ui.shot("cloud-waiting");

        // The browser comes back, after a connection that says nothing.
        let url = ui.app().cloud.approval_page().unwrap();
        let state = url.split("&state=").nth(1).unwrap();
        let state = state.split('&').next().unwrap();
        let slow = &super::folders::dropbox::server::SLOW;
        slow.store(400, std::sync::atomic::Ordering::Relaxed);
        let _silent = std::net::TcpStream::connect("127.0.0.1:48735").unwrap();
        let back = format!("http://127.0.0.1:48735/?code=CODE&state={state}");
        let answer = ureq::get(&back).call().unwrap().into_string().unwrap();
        assert!(answer.contains("got your approval"), "{answer}");

        wait(&mut ui, "signed in", |ui| shows(ui, "Signed in to Dropbox"));
        assert!(!shows(&ui, "Everything is up to date"));
        assert!(!shows(&ui, "Link Dropbox..."));
        let kept = std::fs::read_to_string(config.join("sync.json")).unwrap();
        assert!(kept.contains("REFRESH"), "{kept}");
        wait(&mut ui, "how far", |ui| shows(ui, "Syncing "));
        ui.shot("cloud-first-sync");
        wait(&mut ui, "synced", |ui| {
            shows(ui, "Everything is up to date")
        });
        slow.store(0, std::sync::atomic::Ordering::Relaxed);
    });
}

/// Cancel lets go of the port, so that the next link comes back by itself.
#[test]
fn a_cancelled_link_leaves_the_next_alone() {
    super::isolated("cloud_sync::a_cancelled_link_leaves_the_next_alone", || {
        let (_, config) = linked();
        std::fs::remove_file(config.join("sync.json")).unwrap();
        let mut ui = Ui::sized(false, &[], egui::vec2(1000.0, 900.0));
        ui.app().cloud.window_open = true;
        for _ in 0..3 {
            wait(&mut ui, "started", |ui| shows(ui, "Link Dropbox..."));
            press(&mut ui, "Link Dropbox...");
            wait(&mut ui, "the page", |ui| shows(ui, "Copy address"));
            assert!(!shows(&ui, "paste it here"));
            press(&mut ui, "Cancel");
        }
    });
}

/// The status bar says how syncing goes, and a click there opens the window.
#[test]
fn the_status_bar_says_how_it_goes() {
    super::isolated("cloud_sync::the_status_bar_says_how_it_goes", || {
        const FINE: &str = "Cloud Sync, Dropbox: Everything is up to date.";
        let (_, config) = linked();
        let link = config.join("sync.json");
        std::fs::remove_file(&link).unwrap();
        let size = egui::vec2(1000.0, 700.0);
        let mut ui = Ui::sized(false, &[], size);
        wait(&mut ui, "started", |ui| crate::cloud::ready(ui.app()));
        assert!(!shows(&ui, "Cloud Sync, "));
        drop(ui);

        std::fs::write(&link, LINK).unwrap();
        let mut ui = Ui::sized(false, &[], size);
        wait(&mut ui, "synced", |ui| shows(ui, FINE));
        ui.shot("status-fine");
        ui.app().doc().insert("a note");
        let tab = ui.app().tabs[0].id;
        wait(&mut ui, "tracked", |ui| {
            ui.app().cloud.doc_id(tab).is_some()
        });
        wait(&mut ui, "sent", |ui| shows(ui, FINE));
        // Typing shows at once, before it is sent.
        ui.app().doc().insert(" and more");
        // (frame by frame: it may be sent before `wait` looks again)
        let sending = (0..8).any(|_| {
            ui.frame();
            shows(&ui, "Sending changes...")
        });
        assert!(sending, "typed, and it does not say so");
        ui.shot("status-sending");
        wait(&mut ui, "sent", |ui| shows(ui, FINE));

        let field = |ui: &Ui| ui.seen().into_iter().find(|s| s.label == FINE).unwrap();
        ui.hover(field(&ui).rect.center());
        for _ in 0..4 {
            ui.frame();
        }
        assert!(shows(&ui, "Last synced: just now"));
        ui.shot("status-tooltip");
        press(&mut ui, FINE);
        assert!(ui.app().cloud.window_open);
        ui.app().cloud.window_open = false;

        crate::cloud::pose_error(ui.app(), "Dropbox could not be reached.");
        ui.settle();
        assert!(shows(&ui, "Cloud Sync, Dropbox: Dropbox could not"));
        ui.shot("status-error");
    });
}

/// Paused, the link stays and nothing is sent, over a restart too; resumed,
/// the cloud gets what was typed meanwhile.
#[test]
fn pausing_and_resuming() {
    super::isolated("cloud_sync::pausing_and_resuming", || {
        const PAUSED: &str = "Cloud Sync, Dropbox: Sync is paused on this device.";
        let (server, config) = linked();
        let file = work_dir().join("plan.txt");
        std::fs::write(&file, "first").unwrap();
        let size = egui::vec2(1000.0, 900.0);
        let start = || Ui::sized(false, std::slice::from_ref(&file), size);
        let mut ui = start();
        let tab = ui.app().tabs[0].id;
        wait(&mut ui, "tracked", |ui| {
            ui.app().cloud.doc_id(tab).is_some()
        });
        wait(&mut ui, "sent", |ui| {
            shows(ui, "Cloud Sync, Dropbox: Everything is up to date.")
        });

        let device = Other {
            server,
            disk: DiskFolders::new(work_dir().join("other config")),
        };
        // What a device that was not here before gets, of every session.
        let texts = || -> Vec<Vec<u8>> {
            let mut other = SyncEngine::new("app-key", Some(LINK));
            let report = now(other.sync_once(&device));
            assert_eq!(report.error, None);
            let bytes = |action| match action {
                Action::Open { bytes, .. } => Some(bytes),
                _ => None,
            };
            report.actions.into_iter().filter_map(bytes).collect()
        };
        assert_eq!(texts(), [b"first".to_vec()]);

        ui.app().cloud.window_open = true;
        ui.settle();
        press(&mut ui, "Pause");
        assert!(shows(&ui, PAUSED));
        assert!(shows(&ui, "Unlink") && shows(&ui, "Resume"));
        assert!(!shows(&ui, "Sync now"));
        ui.shot("cloud-paused");
        let quiet = |ui: &mut Ui| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(50));
                ui.settle();
            }
        };
        ui.app().doc().replace_range(0, 5, "second");
        quiet(&mut ui);
        assert_eq!(texts(), [b"first".to_vec()]);
        assert!(shows(&ui, PAUSED));
        ui.app().doc().mark_clean();
        std::fs::write(&file, "second").unwrap();
        drop(ui);

        let mut ui = start();
        wait(&mut ui, "started", |ui| shows(ui, PAUSED));
        quiet(&mut ui);
        assert_eq!(ui.text(), "second");
        assert_eq!(texts(), [b"first".to_vec()]);

        // Another window of this computer resumes it.
        std::fs::write(config.join("sync-paused.json"), "false").unwrap();
        wait(&mut ui, "resumed", |_| {
            texts().contains(&b"second".to_vec())
        });
        wait(&mut ui, "synced", |ui| {
            shows(ui, "Cloud Sync, Dropbox: Everything is up to date.")
        });

        // The menu of the field in the status bar.
        let field = "Cloud Sync, Dropbox: Everything";
        let mut all = ui.seen().into_iter();
        let field = all.find(|s| s.label.starts_with(field)).unwrap();
        ui.press_at(field.rect.center(), egui::PointerButton::Secondary);
        ui.settle();
        press(&mut ui, "Pause Cloud Sync");
        assert!(shows(&ui, PAUSED));
        assert!(!ui.app().cloud.window_open);
    });
}
