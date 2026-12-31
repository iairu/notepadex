//! A language server that is not installed: the status bar offers the Zed
//! extensions that bring it, and says how to install it by hand when there
//! is none. The registry is a stand-in on this computer.

use super::driver::{Seen, Ui};
use super::{isolated, work_dir};
use egui::accesskit::Role;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

/// Installs nothing by itself, so that only the field for the document is
/// in the bar.
const CONFIG: &str = r#"{"auto_install": false}"#;

fn registry() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    std::env::set_var("NOTEPADEX_EXTENSIONS_API", address);
    for v in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        std::env::remove_var(v);
        std::env::remove_var(v.to_lowercase());
    }
    let manifest = "id = \"toml\"\nname = \"TOML\"\nversion = \"1.1.0\"\nschema_version = 1\n\
                    authors = [\"Someone\"]\ndescription = \"TOML support.\"\n\
                    [language_servers.taplo]\nname = \"Taplo\"\nlanguages = [\"TOML\"]\n";
    let files = [("extension.toml".into(), manifest.as_bytes().to_vec())];
    let archive = nex_ext::archive::pack(&files).unwrap();
    let entry = |id: &str, name: &str| {
        serde_json::json!({"id": id, "name": name, "version": "1.1.0",
            "description": format!("{name} support."), "provides": ["language-servers"]})
    };
    let list = serde_json::json!({"data": [entry("html", "HTML"), entry("toml", "TOML")]});
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let request = lines.next().and_then(Result::ok).unwrap_or_default();
            while lines.next().is_some_and(|l| l.is_ok_and(|l| !l.is_empty())) {}
            let body = if request.contains("/extensions/toml/download?") {
                archive.clone()
            } else {
                list.to_string().into_bytes()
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

fn button(ui: &Ui, label: &str) -> Option<Seen> {
    ui.seen()
        .into_iter()
        .find(|s| s.role == Role::Button && s.label == label)
}

fn shows(ui: &Ui, text: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(text) || s.value.contains(text))
}

fn wait(ui: &mut Ui, what: &str, done: impl Fn(&mut Ui) -> bool) {
    let started = Instant::now();
    while !done(ui) {
        if started.elapsed() > Duration::from_secs(20) {
            let all: Vec<String> = ui.seen().into_iter().map(|s| s.label + &s.value).collect();
            panic!("no {what}: {all:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
        ui.settle();
    }
}

fn press(ui: &mut Ui, label: &str) {
    wait(ui, label, |ui| button(ui, label).is_some());
    let at = button(ui, label).unwrap();
    ui.click_at(at.rect.center());
    ui.settle();
}

/// The program with a file open whose language has no server here.
fn open(name: &str) -> Ui {
    registry();
    // no server of this machine is found
    std::env::set_var("PATH", work_dir());
    let config = crate::lsp::config_dir().unwrap();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("lsp.json"), CONFIG).unwrap();
    let file = work_dir().join(name);
    std::fs::write(&file, "").unwrap();
    Ui::sized(true, &[file], egui::vec2(1300.0, 800.0))
}

#[test]
fn offers_the_extension() {
    isolated("zed_servers::offers_the_extension", || {
        let mut ui = open("a.toml");
        press(&mut ui, "Get taplo");
        wait(&mut ui, "the extension", |ui| {
            button(ui, "Install the extension TOML").is_some()
        });
        ui.shot("zed-servers-extension");
        // it is all that is needed: the steps by hand are folded away
        assert!(!shows(&ui, "Check Again"));
        assert!(!shows(&ui, "HTML support."));
        press(&mut ui, "Install the extension TOML");
        wait(&mut ui, "installed extension", |ui| {
            ui.app().extensions.store.get("toml").is_some()
        });
        wait(&mut ui, "message", |ui| shows(ui, "Installed TOML."));
        // the manager, with the language in its search field
        press(&mut ui, "Browse Zed Extensions...");
        wait(&mut ui, "manager", |ui| {
            ui.dialogs().iter().any(|d| d == "Zed Extensions Manager")
        });
        assert!(button(&ui, "Copy Command").is_none());
        assert!(ui.seen().iter().any(|s| s.value == "TOML"));
    });
}

#[test]
fn explains_the_way_by_hand() {
    isolated("zed_servers::explains_the_way_by_hand", || {
        let mut ui = open("a.rs");
        press(&mut ui, "Get rust-analyzer");
        wait(&mut ui, "answer", |ui| {
            shows(ui, "No Zed extension was found for rust-analyzer.")
        });
        ui.shot("zed-servers-by-hand");
        assert!(shows(&ui, "rustup component add rust-analyzer"));
        assert!(shows(&ui, "must be on the PATH"));
        assert!(button(&ui, "Copy Command").is_some());
        assert!(button(&ui, "Check Again").is_some());
        press(&mut ui, "Open lsp.json");
        assert!(ui.text().contains("auto_install"));
    });
}
