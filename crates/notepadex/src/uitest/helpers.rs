//! File > Helper Programs: the list, a program stopped there, and what is
//! said about one that used too much.

use super::driver::Ui;
use super::{isolated, work_dir};
use nex_helpers::{Ending, Helper, Kind, Limit};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

fn start(kind: Kind, name: &str, script: &str) -> (Child, Helper) {
    let child = Command::new("sh").args(["-c", script]).spawn().unwrap();
    let helper = Helper::watch(kind, name, Some(work_dir()), child.id());
    (child, helper)
}

fn until(ui: &mut Ui, mut done: impl FnMut(&mut Ui) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done(ui) {
        assert!(
            Instant::now() < end,
            "it takes too long: {:?}",
            ui.seen()
                .iter()
                .map(|s| (&s.label, &s.value))
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(50));
        ui.frame();
    }
}

fn shows(ui: &Ui, text: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(text) || s.value.contains(text))
}

fn click(ui: &mut Ui, text: &str) {
    let at = ui.seen().into_iter().find(|s| s.label == text);
    ui.click_at(at.expect(text).rect.center());
}

#[test]
fn programs_are_listed_and_stopped() {
    isolated("helpers::programs_are_listed_and_stopped", || {
        // a shell that keeps 100 MB in a variable
        let large = "x=$(head -c 100000000 /dev/zero | tr '\\0' x); sleep 60; echo \"$x\"";
        let (mut a, lsp) = start(Kind::LanguageServer, "rust-analyzer", large);
        let (mut b, mcp) = start(Kind::McpServer, "github", "sleep 60; true");
        let mut ui = Ui::sized(true, &[], egui::vec2(1100.0, 700.0));
        ui.app().pending_commands.push(crate::helpers::CMD_SHOW);
        ui.settle();
        // (how much a small program uses differs between systems)
        let measured = |ui: &Ui| {
            let mut sizes: Vec<_> = ui.seen().into_iter().map(|s| s.value).collect();
            sizes.retain(|v| v.ends_with(" MB"));
            sizes.sort();
            sizes.dedup();
            sizes.len()
        };
        until(&mut ui, |ui| measured(ui) == 2 && shows(ui, "Stop github"));
        ui.shot("helper-programs");
        click(&mut ui, "Stop github");
        until(&mut ui, |_| mcp.ending().get().is_some());
        assert_eq!(mcp.ending().get(), Some(Ending::Stopped));
        drop(mcp);
        b.wait().unwrap();
        // the user's own doing needs no word
        assert!(!shows(&ui, "github was stopped"));
        nex_helpers::set_limit(Limit::Bytes(20 << 20));
        until(&mut ui, |ui| shows(ui, "rust-analyzer was stopped"));
        ui.settle();
        ui.shot("helper-stopped");
        drop(lsp);
        a.wait().unwrap();
        click(&mut ui, "OK");
        until(&mut ui, |ui| !shows(ui, "rust-analyzer was stopped"));
    });
}
