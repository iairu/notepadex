//! The question about an SSH server that is not known yet: its host key,
//! and whether to trust it (`nex_core::ssh_key`). Desktop only.
//!
//! Until the answer, `ssh` sends no password and no key to the server. What
//! waits is any connection NotepadEX makes: files, remote folders, git and
//! programs there, database tunnels. Terminals ask in the terminal.

use crate::app::App;
use egui::RichText;
use nex_core::ssh_key::{self, Question};

/// NotepadEX has a window that can ask, from now on.
pub fn begin(ctx: &egui::Context) {
    // (the tests have nobody to answer)
    if cfg!(test) {
        return;
    }
    let ctx = ctx.clone();
    ssh_key::begin(move || ctx.request_repaint());
}

/// Text from outside, without what could make it look like another: line
/// breaks and marks that turn the direction of writing.
fn plain(text: &str, most: usize) -> String {
    text.chars()
        .map(|c| match c {
            '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {
                '\u{fffd}'
            }
            c if c.is_control() => ' ',
            c => c,
        })
        .take(most)
        .collect()
}

/// The command that shows the same fingerprint on the server.
fn check_command(kind: &str) -> String {
    let kind = kind.to_ascii_lowercase();
    // `ED25519-SK` and the like have no file of their own there
    let known = ["ed25519", "ecdsa", "rsa"].contains(&kind.as_str());
    let kind = if known { kind.as_str() } else { "*" };
    format!("ssh-keygen -lf /etc/ssh/ssh_host_{kind}_key.pub")
}

/// Every frame: the question that is open.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let Some(q) = ssh_key::next() else {
        return;
    };
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("ssh_trust")).show(ctx, |ui| {
        ui.set_width(crate::narrow::width(ui.ctx(), 480.0));
        answer = question(ui, &q);
    });
    // (a click beside the box is no answer)
    if modal.is_top_modal && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        answer = answer.or(Some(false));
    }
    let Some(yes) = answer else {
        return;
    };
    let heard = ssh_key::answer(&q, yes);
    if yes && !heard {
        app.notify(
            ctx,
            format!("{} is trusted now. Connect again", plain(&q.host, 100)),
        );
    }
    ctx.request_repaint();
}

fn question(ui: &mut egui::Ui, q: &Question) -> Option<bool> {
    let mut answer = None;
    // `1.2.3.4 (1.2.3.4)`: once is enough
    let host = match q.host.split_once(" (") {
        Some((name, at)) if at.strip_suffix(')') == Some(name) => name,
        _ => &q.host,
    };
    let host = plain(host, 200);
    ui.heading("Do you trust this server?");
    ui.add_space(8.0);
    ui.label("NotepadEX has not connected to this server before:");
    ui.add_space(4.0);
    ui.add(egui::Label::new(RichText::new(&host).strong()).wrap());
    // an alias of ~/.ssh/config, or a jump host on the way
    let name = q.server.rsplit('@').next().unwrap_or_default();
    let name = name.split(':').next().unwrap_or_default();
    if !q.host.to_lowercase().contains(&name.to_lowercase()) {
        ui.weak(format!("For the connection to {}", plain(&q.server, 100)));
    }
    ui.add_space(8.0);
    ui.label(format!(
        "Its {} key has this fingerprint:",
        plain(&q.kind, 30)
    ));
    ui.add_space(4.0);
    ui.add(egui::Label::new(RichText::new(plain(&q.fingerprint, 200)).monospace()).wrap());
    for line in q.note.lines().take(6) {
        ui.add(egui::Label::new(RichText::new(plain(line, 200)).weak()).wrap());
    }
    ui.add_space(8.0);
    ui.label("Compare it with the one from your provider or administrator. If it differs, someone may be posing as the server, and could read your password and files. On the server, this command shows it:");
    ui.add_space(4.0);
    ui.add(egui::Label::new(RichText::new(check_command(&q.kind)).monospace()).wrap());
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let mut button = |ui: &mut egui::Ui, text: &str, yes: bool| {
            let size = egui::vec2(75.0, 22.0);
            if ui.add(egui::Button::new(text).min_size(size)).clicked() {
                answer = Some(yes);
            }
        };
        if ui.button("Copy Fingerprint").clicked() {
            ui.ctx().copy_text(q.fingerprint.clone());
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            button(ui, "Don't Connect", false);
            button(ui, "Trust and Connect", true);
        });
    });
    answer
}
