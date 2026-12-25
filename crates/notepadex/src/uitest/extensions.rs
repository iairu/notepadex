//! Zed Extensions Manager: an update says what it changes before it is
//! installed, and the version before it comes back. The registry is a
//! stand-in on this computer.

use super::driver::Ui;
use egui::accesskit::Role;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The version the registry offers, with its archive.
type Offer = Arc<Mutex<(&'static str, Vec<u8>)>>;

fn archive(version: &str, more: &str, background: &str, files: &[(&str, &str)]) -> Vec<u8> {
    let manifest = format!(
        "id = \"toy\"\nname = \"Toy\"\nversion = \"{version}\"\nschema_version = 1\n\
         authors = [\"Someone\"]\ndescription = \"A theme to play with\"\n{more}"
    );
    let theme = serde_json::json!({"name": "Toy", "author": "Someone", "themes": [
        {"name": "Toy Dark", "appearance": "dark", "style": {"editor.background": background}}
    ]});
    let theme = serde_json::to_string_pretty(&theme).unwrap();
    let mut all = vec![
        ("extension.toml".into(), manifest.into_bytes()),
        ("themes/toy.json".into(), theme.into_bytes()),
    ];
    for (path, text) in files {
        all.push(((*path).into(), text.as_bytes().to_vec()));
    }
    nex_ext::archive::pack(&all).unwrap()
}

fn registry(offer: &Offer) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    std::env::set_var("NOTEPADEX_EXTENSIONS_API", address);
    for v in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        std::env::remove_var(v);
        std::env::remove_var(v.to_lowercase());
    }
    let offer = offer.clone();
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let request = lines.next().and_then(Result::ok).unwrap_or_default();
            while lines.next().is_some_and(|l| l.is_ok_and(|l| !l.is_empty())) {}
            let (version, archive) = offer.lock().unwrap().clone();
            let body = if request.contains("/extensions/toy/download?") {
                archive
            } else {
                let toy = serde_json::json!({"id": "toy", "name": "Toy", "version": version,
                    "description": "A theme to play with", "authors": ["Someone"],
                    "provides": ["themes"], "download_count": 7});
                serde_json::json!({ "data": [toy] })
                    .to_string()
                    .into_bytes()
            };
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
}

fn shows(ui: &Ui, text: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(text) || s.value.contains(text))
}

fn wait(ui: &mut Ui, text: &str) {
    let started = Instant::now();
    while !shows(ui, text) {
        if started.elapsed() > Duration::from_secs(20) {
            let all: Vec<String> = (ui.seen().into_iter())
                .filter(|s| s.dialog.is_some())
                .map(|s| s.label + &s.value)
                .collect();
            panic!("no {text:?} in {all:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
        ui.settle();
    }
}

/// Clicks what has this label, or one that begins with it, in the window
/// `dialog`.
fn click(ui: &mut Ui, dialog: &str, label: &str) {
    let mut there = ui.seen();
    there.retain(|s| {
        s.enabled
            && !matches!(s.role, Role::Label | Role::Window)
            && s.label.starts_with(label)
            && s.dialog.as_deref().is_some_and(|d| d.starts_with(dialog))
    });
    let exact = there.iter().find(|s| s.label == label);
    let found = exact.or(there.first());
    let at = found.unwrap_or_else(|| panic!("no {label:?} in {dialog:?}: {:?}", ui.dialogs()));
    ui.click_at(at.rect.center());
    ui.settle();
}

fn version(ui: &mut Ui) -> String {
    let store = &ui.app().extensions.store;
    store.get("toy").unwrap().manifest.version.clone()
}

const MANAGER: &str = "Zed Extensions Manager";

#[test]
fn update_and_back() {
    super::isolated("extensions::update_and_back", || {
        let one = archive("1.0.0", "", "#102030ff", &[]);
        let offer: Offer = Arc::new(Mutex::new(("1.0.0", one)));
        registry(&offer);
        let mut ui = Ui::sized(false, &[], egui::vec2(1100.0, 900.0));
        let ctx = ui.h.ctx.clone();
        crate::extensions::run(ui.app(), &ctx, crate::extensions::CMD_EXT_MANAGER);
        ui.settle();

        // a first install asks nothing
        click(&mut ui, MANAGER, "Browse");
        wait(&mut ui, "7 downloads");
        click(&mut ui, MANAGER, "Install");
        wait(&mut ui, "Installed Toy.");
        assert_eq!(version(&mut ui), "1.0.0");

        // an update is shown first
        let more = "repository = \"https://example.com/toy\"\n\
                    [[capabilities]]\nkind = \"process:exec\"\ncommand = \"npm\"\nargs = [\"install\", \"*\"]\n";
        let code = [("extension.wasm", "\0asm")];
        *offer.lock().unwrap() = ("1.1.0", archive("1.1.0", more, "#405060ff", &code));
        click(&mut ui, MANAGER, "Search");
        wait(&mut ui, "v1.1.0");
        click(&mut ui, MANAGER, "Update");
        const REVIEW: &str = "Update Toy to v1.1.0?";
        wait(&mut ui, "v1.0.0 is installed.");
        assert!(ui.dialogs().iter().any(|d| d == REVIEW));
        assert!(shows(&ui, "It has program code now"));
        assert!(shows(&ui, "npm install *"));
        assert!(shows(&ui, "extension.wasm (new, 4 bytes)"));
        assert!(!shows(&ui, "#405060ff"));
        click(&mut ui, REVIEW, "themes/toy.json");
        for _ in 0..20 {
            ui.frame();
        }
        assert!(shows(&ui, "#102030ff") && shows(&ui, "#405060ff"));
        ui.shot("extension-update");
        // and left alone
        click(&mut ui, REVIEW, "Cancel");
        assert!(!ui.dialogs().iter().any(|d| d == REVIEW));
        assert_eq!(version(&mut ui), "1.0.0");
        let root = ui.app().extensions.store.root.clone();
        assert!(!root.join("pending/toy").exists());

        click(&mut ui, MANAGER, "Update");
        wait(&mut ui, "v1.0.0 is installed.");
        click(&mut ui, REVIEW, "Update");
        wait(&mut ui, "Updated Toy to v1.1.0.");
        assert_eq!(version(&mut ui), "1.1.0");

        // the record, and a file that was changed since
        click(&mut ui, MANAGER, "Installed");
        click(&mut ui, MANAGER, "Details");
        assert!(shows(&ui, "Installed from Zed's registry on "));
        assert!(shows(&ui, "3 files, none changed since"));
        ui.shot("extension-details");
        click(&mut ui, MANAGER, "Details");
        std::fs::write(root.join("installed/toy/extension.wasm"), "other").unwrap();
        click(&mut ui, MANAGER, "Details");
        assert!(shows(&ui, "Changed since: extension.wasm"));

        // back
        click(&mut ui, MANAGER, "Go back to Toy v1.0.0");
        const BACK: &str = "Go back to Toy v1.0.0?";
        assert!(shows(&ui, "It has no program code any more."));
        click(&mut ui, BACK, "Go Back");
        wait(&mut ui, "Toy is v1.0.0 again.");
        assert_eq!(version(&mut ui), "1.0.0");
        assert!(shows(&ui, "Go back to Toy v1.1.0"));
    });
}

/// Plugins Admin updates the same extensions: it asks as well.
#[test]
fn plugins_admin_asks_too() {
    super::isolated("extensions::plugins_admin_asks_too", || {
        let one = archive("1.0.0", "", "#102030ff", &[]);
        let offer: Offer = Arc::new(Mutex::new(("1.1.0", archive("1.1.0", "", "#0", &[]))));
        registry(&offer);
        let mut ui = Ui::sized(false, &[], egui::vec2(1100.0, 900.0));
        let ctx = ui.h.ctx.clone();
        let store = &mut ui.app().extensions.store;
        let first = store.prepare(Some("toy"), &one).unwrap();
        store.apply(first).unwrap();
        crate::plugins_admin::open(ui.app(), &ctx);
        ui.settle();
        click(&mut ui, "Plugins Admin", "Updates");
        let started = Instant::now();
        while !ui.seen().iter().any(|s| s.label.starts_with("Toy")) {
            assert!(started.elapsed() < Duration::from_secs(20), "no list");
            std::thread::sleep(Duration::from_millis(20));
            ui.settle();
        }
        let row = ui
            .seen()
            .into_iter()
            .find(|s| s.label.starts_with("Toy"))
            .unwrap();
        // (its check box)
        ui.click_at(egui::pos2(row.rect.left() + 8.0, row.rect.center().y));
        ui.settle();
        click(&mut ui, "Plugins Admin", "Update");
        wait(&mut ui, "v1.0.0 is installed.");
        assert_eq!(version(&mut ui), "1.0.0");
        ui.shot("extension-plugins-admin");
        click(&mut ui, "Update Toy", "Update");
        wait(&mut ui, "Updated Toy to v1.1.0.");
        assert_eq!(version(&mut ui), "1.1.0");
        assert!(!ui.seen().iter().any(|s| s.label.starts_with("Toy\t")));
    });
}
