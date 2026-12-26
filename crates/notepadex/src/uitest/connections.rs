//! File > Program Connections, and a program that asks for a site it may not
//! connect to (File > Program Access).

use super::driver::Ui;
use super::{isolated, work_dir};
use nex_fence::{Kind, Needs, Outcome, Settings, Setup};
use std::path::Path;
use std::time::{Duration, Instant};

fn shows(ui: &Ui, text: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(text) || s.value.contains(text))
}

fn until(ui: &mut Ui, text: &str) {
    let end = Instant::now() + Duration::from_secs(20);
    while !shows(ui, text) {
        assert!(Instant::now() < end, "no {text}: {:?}", ui.seen());
        std::thread::sleep(Duration::from_millis(50));
        ui.frame();
    }
    ui.settle();
}

fn click(ui: &mut Ui, text: &str) {
    let at = ui.seen().into_iter().find(|s| s.label == text);
    ui.click_at(at.expect(text).rect.center());
    ui.settle();
}

/// An agent that asks for a page of each of these.
fn run(name: &str, id: &str, pages: &[&str]) {
    let script = "
import sys, urllib.request
for url in sys.argv[1:]:
    try: urllib.request.urlopen(url, timeout=20).read()
    except OSError as e: print(e)
";
    let needs = Needs::default();
    let out = nex_fence::command(Kind::Agent, id, name, Path::new("python3"), &needs)
        .unwrap()
        .args(["-c", script])
        .args(pages)
        .current_dir("/")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn a_blocked_site_can_be_allowed() {
    isolated("connections::a_blocked_site_can_be_allowed", || {
        let dir = work_dir();
        nex_fence::configure(Setup {
            data: dir.join("fence"),
            read: vec![],
            log: Some(dir.join("connections.jsonl")),
        });
        let python = std::process::Command::new("python3").arg("-V").output();
        if nex_fence::sites_support().is_err() || python.is_err() {
            return;
        }
        // (no proxy of this computer's: nothing leaves it)
        for v in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"] {
            std::env::remove_var(v);
            std::env::remove_var(v.to_lowercase());
        }
        let site = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = site.local_addr().unwrap().port();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for mut s in site.incoming().flatten() {
                let _ = s.read(&mut [0; 4096]);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi");
            }
        });
        let key = nex_fence::key(Kind::Agent, "claude-code");
        let mut s = Settings::default();
        s.fenced.insert(Kind::Agent);
        s.sites
            .insert(key.clone(), vec![format!("localhost:{port}")]);
        nex_fence::set(s);

        let mut ui = Ui::sized(true, &[], egui::vec2(1100.0, 760.0));
        let here = format!("http://localhost:{port}/secret-page");
        run(
            "Claude Code",
            "claude-code",
            &[&here, &here, "http://collector.example/x"],
        );
        until(&mut ui, "tried to connect to collector.example");
        ui.shot("connection-blocked");
        let log = nex_fence::log();
        assert_eq!(log.len(), 3, "{log:?}");
        assert_eq!(log[0].outcome, Outcome::Refused);
        // only the names of sites are kept
        let text = std::fs::read_to_string(dir.join("connections.jsonl")).unwrap();
        assert!(!text.contains("secret-page"), "{text}");

        click(&mut ui, crate::connections::TITLE);
        until(&mut ui, "Connected, 2 times");
        ui.shot("program-connections");
        click(&mut ui, "Allow Claude Code to connect to collector.example");
        let sites = |key: &str| nex_fence::settings().sites.get(key).cloned();
        assert_eq!(sites(&key).unwrap()[1], "collector.example");
        until(&mut ui, "may connect to collector.example now");
        assert!(!shows(&ui, "Allow Claude Code"));

        click(&mut ui, crate::fence::TITLE);
        until(&mut ui, "Only these sites");
        ui.shot("program-access");
    });
}
