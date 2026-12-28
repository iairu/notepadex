//! Settings > Cloud Sync... > Synced Folders, with another device and a
//! Dropbox in memory.

#[path = "../../../nex-sync/tests/common/mod.rs"]
pub(super) mod dropbox;

use super::{driver::Ui, work_dir};
use dropbox::server::{now, serve};
use nex_sync::host::DiskFolders;
use nex_sync::{FolderHost, HttpRequest, HttpResponse, LocalFolder, Platform, SyncEngine};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Another device, which reaches the same Dropbox.
pub(super) struct Other {
    pub server: String,
    pub disk: DiskFolders,
}

impl Platform for Other {
    fn embedded(&self) -> Option<&dyn nex_sync::EmbeddedHost> {
        Some(&self.disk)
    }

    async fn http(&self, request: HttpRequest) -> Result<HttpResponse, String> {
        let path = request.url.split_once(".com").unwrap().1;
        let mut call = ureq::request(request.method, &format!("{}{path}", self.server));
        for (name, value) in &request.headers {
            call = call.set(name, value);
        }
        let answer = match call.send_bytes(&request.body) {
            Ok(a) | Err(ureq::Error::Status(_, a)) => a,
            Err(e) => return Err(e.to_string()),
        };
        let header = |n: String| Some((n.clone(), answer.header(&n)?.to_owned()));
        let headers = answer.headers_names().into_iter().filter_map(header);
        let (status, headers) = (answer.status(), headers.collect());
        let mut body = Vec::new();
        std::io::Read::read_to_end(&mut answer.into_reader(), &mut body).unwrap();
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }

    fn random_bytes(&self, buf: &mut [u8]) {
        getrandom::fill(buf).unwrap();
    }

    fn now_ms(&self) -> u64 {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        since.unwrap().as_millis() as u64
    }

    fn folders(&self) -> Option<&dyn FolderHost> {
        Some(&self.disk)
    }
}

pub(super) const LINK: &str = r#"{"tokens":{"access_token":"access0","expires_at_ms":99999999999999,"refresh_token":"REFRESH","account_id":""},"pending_auth":null}"#;

pub(super) fn wait(ui: &mut Ui, what: &str, mut done: impl FnMut(&mut Ui) -> bool) {
    let started = Instant::now();
    while !done(ui) {
        if started.elapsed() > Duration::from_secs(30) {
            ui.shot("folders-stuck");
            panic!("{what}: {:#?}", labels(ui));
        }
        std::thread::sleep(Duration::from_millis(20));
        ui.settle();
    }
}

const CTRL: egui::Modifiers = egui::Modifiers {
    ctrl: true,
    command: true,
    ..egui::Modifiers::NONE
};

fn labels(ui: &Ui) -> Vec<String> {
    let seen = ui.seen().into_iter().map(|s| s.label + &s.value);
    seen.filter(|l| !l.is_empty()).collect()
}

pub(super) fn shows(ui: &Ui, text: &str) -> bool {
    labels(ui).iter().any(|l| l.contains(text))
}

pub(super) fn press(ui: &mut Ui, label: &str) {
    let mut all = ui.seen().into_iter().filter(|s| s.label == label);
    let at = all.next().unwrap_or_else(|| panic!("no {label:?}"));
    ui.click_at(at.rect.center());
    ui.settle();
}

/// The program that starts now is linked with a Dropbox in memory: its
/// address, and the settings folder.
pub(super) fn linked() -> (String, PathBuf) {
    for name in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"] {
        std::env::remove_var(name);
        std::env::remove_var(name.to_lowercase());
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || serve(listener, false));
    std::env::set_var("NOTEPADEX_DROPBOX_TEST_SERVER", &server);
    std::env::set_var("NOTEPADEX_DROPBOX_APP_KEY", "app-key");
    let config = PathBuf::from(std::env::var_os("NOTEPADEX_CONFIG_DIR").unwrap());
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("sync.json"), LINK).unwrap();
    (server, config)
}

#[test]
fn a_folder_on_two_devices() {
    super::isolated("folders::a_folder_on_two_devices", || {
        let (server, config) = linked();

        let here = work_dir().join("Notes");
        let there = work_dir().join("Other computer");
        std::fs::create_dir_all(here.join("Trips")).unwrap();
        std::fs::create_dir_all(&there).unwrap();
        let plan = here.join("Plan.md");
        std::fs::write(&plan, "one\ntwo\nthree\nfour\n").unwrap();
        std::fs::write(here.join("Trips/Alps.md"), "snow\n").unwrap();

        let mut ui = Ui::sized(
            false,
            std::slice::from_ref(&plan),
            egui::vec2(1200.0, 900.0),
        );
        ui.app().cloud.window_open = true;
        ui.settle();
        wait(&mut ui, "linked", |ui| shows(ui, "Add Folder..."));
        // The settings have the link in them.
        rfd::script::answer_paths([config.clone()]);
        press(&mut ui, "Add Folder...");
        assert!(shows(&ui, "must not be synced"), "{:#?}", labels(&ui));
        // Tabs do not write its path the way it was picked: on Windows they
        // never do, elsewhere when there is a link in it.
        #[cfg(unix)]
        let picked = {
            let link = work_dir().join("Link");
            std::os::unix::fs::symlink(work_dir(), &link).unwrap();
            link.join("Notes")
        };
        #[cfg(not(unix))]
        let picked = here.clone();
        rfd::script::answer_paths([picked]);
        press(&mut ui, "Add Folder...");
        wait(&mut ui, "sent", |ui| shows(ui, "Up to date: 2 files"));
        ui.shot("synced-folder");

        // The other device gets it.
        let mut other = SyncEngine::new("app-key", Some(LINK));
        let device = Other {
            server,
            disk: DiskFolders::new(work_dir().join("other config")),
        };
        let mut sync = |other: &mut SyncEngine| {
            let report = now(other.sync_once(&device));
            assert_eq!(report.error, None);
        };
        // (its documents are not what this is about)
        other.set_documents(false);
        sync(&mut other);
        let info = other.folders().remove(0);
        assert_eq!(info.name, "Notes");
        let folder = LocalFolder {
            id: info.id,
            name: info.name,
            root: there.to_string_lossy().into_owned(),
            since: 1,
        };
        other.set_folders(vec![folder], "Other computer");
        sync(&mut other);
        let read = |path: PathBuf| std::fs::read_to_string(path).unwrap_or_default();
        assert_eq!(read(there.join("Trips/Alps.md")), "snow\n");

        // Its change shows in the open tab, without a question.
        std::fs::write(there.join("Plan.md"), "one\ntwo\nthree\nFOUR\n").unwrap();
        sync(&mut other);
        wait(&mut ui, "taken", |ui| {
            ui.text() == "one\ntwo\nthree\nFOUR\n"
        });
        assert!(!ui.app().doc().is_dirty());

        // Typed here and not saved, changed there in another line.
        ui.app().cloud.window_open = false;
        ui.settle();
        ui.app().doc().replace_range(0, 3, "ONE");
        ui.settle();
        std::fs::write(there.join("Plan.md"), "one\ntwo\nthree\nFOUR\nfive\n").unwrap();
        sync(&mut other);
        wait(&mut ui, "merged", |ui| {
            ui.text() == "ONE\ntwo\nthree\nFOUR\nfive\n"
        });
        assert!(ui.app().doc().is_dirty());
        assert!(!shows(&ui, "modified by another program"));
        ui.key(CTRL, egui::Key::S);
        ui.settle();
        let wait_there = |ui: &mut Ui,
                          other: &mut SyncEngine,
                          text: &str,
                          sync: &mut dyn FnMut(&mut SyncEngine)| {
            let started = Instant::now();
            while std::fs::read_to_string(there.join("Plan.md")).unwrap_or_default() != text {
                if started.elapsed() > Duration::from_secs(30) {
                    ui.shot("folders-stuck");
                    let disk = std::fs::read_to_string(&plan);
                    panic!("not sent: {text:?}, here {disk:?}, {:#?}", labels(ui));
                }
                std::thread::sleep(Duration::from_millis(50));
                ui.settle();
                sync(other);
            }
        };
        wait_there(
            &mut ui,
            &mut other,
            "ONE\ntwo\nthree\nFOUR\nfive\n",
            &mut sync,
        );

        // Closed here: the file stays, on both.
        ui.key(CTRL, egui::Key::W);
        ui.settle();
        assert!(ui.app().doc().path.is_none());
        for _ in 0..40 {
            ui.settle();
            std::thread::sleep(Duration::from_millis(20));
        }
        sync(&mut other);
        assert!(there.join("Plan.md").exists() && plan.exists());

        // Back to the first version.
        ui.app().cloud.window_open = true;
        ui.settle();
        press(&mut ui, "Older Versions...");
        ui.app().cloud.window_open = false;
        ui.settle();
        wait(&mut ui, "versions", |ui| shows(ui, "Plan.md"));
        press(&mut ui, "Plan.md");
        ui.settle();
        ui.shot("older-versions");
        let mut restore = ui.seen();
        restore.retain(|s| s.label == "Restore");
        assert!(restore.len() >= 4, "{:#?}", labels(&ui));
        restore.sort_by(|a, b| a.rect.min.y.total_cmp(&b.rect.min.y));
        ui.click_at(restore.last().unwrap().rect.center());
        ui.settle();
        assert_eq!(read(plan.clone()), "one\ntwo\nthree\nfour\n");
        wait_there(&mut ui, &mut other, "one\ntwo\nthree\nfour\n", &mut sync);
    });
}
