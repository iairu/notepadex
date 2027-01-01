//! File > Helper Programs: what the language servers, external agents and
//! MCP servers use, with everything they started, and how much memory one
//! may use before it is stopped (crate nex-helpers does the watching).
//!
//! The limit is of this computer, not of the user: it is kept in
//! `helpers.json` in the settings folder that is not synced. The web app
//! starts no programs and has none of this.

use crate::app::App;
use nex_helpers::{Ending, Kind, Limit, Notice, Usage, What};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;

pub const CMD_SHOW: i32 = 928_110;
pub const TITLE: &str = "Helper Programs...";

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [("Helper Programs: Memory and Processor Use".into(), CMD_SHOW)].into_iter()
}

#[derive(Default)]
pub struct Helpers {
    started: bool,
    open: bool,
    limit: Limit,
    /// What the user has not seen yet, the oldest first.
    notices: Vec<Notice>,
}

pub fn run(app: &mut App) {
    app.helpers.open = true;
}

fn file() -> PathBuf {
    crate::app::local_config_dir().join("helpers.json")
}

const GIB: u64 = 1 << 30;

fn parse(text: &str) -> Limit {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    match &v["memory_limit_gb"] {
        Value::Bool(false) => Limit::Off,
        // less than this stops servers that do nothing wrong
        n => match n.as_f64() {
            Some(gb) => Limit::Bytes((gb.clamp(0.5, 4096.0) * GIB as f64) as u64),
            None => Limit::Automatic,
        },
    }
}

fn write(limit: Limit) -> std::io::Result<()> {
    let value = match limit {
        Limit::Automatic => json!("automatic"),
        Limit::Bytes(b) => json!(b as f64 / GIB as f64),
        Limit::Off => json!(false),
    };
    let text = serde_json::to_string_pretty(&json!({ "memory_limit_gb": value }))?;
    let path = file();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    nex_core::safe_write::write(path, text)
}

/// Every frame.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if !app.helpers.started {
        app.helpers.started = true;
        app.helpers.limit = parse(&std::fs::read_to_string(file()).unwrap_or_default());
        nex_helpers::set_limit(app.helpers.limit);
        let ctx = ctx.clone();
        nex_helpers::on_notice(move || ctx.request_repaint());
    }
    app.helpers.notices.extend(nex_helpers::notices());
    notice(app, ctx);
    window(app, ctx);
}

/// What to say about a notice: a title and a text.
fn words(n: &Notice) -> (String, String) {
    let name = &n.name;
    match &n.what {
        What::Ended(why) => {
            let mut text = crate::said!("{name} was {why}.");
            if n.kind == Kind::LanguageServer
                && matches!(why, Ending::TooMuch { .. } | Ending::Scarce { .. })
            {
                text.push_str(
                    " It starts again by itself the first time. If this happens again within an hour, it stays stopped until you choose Language Server: Restart.",
                );
            }
            (crate::said!("{name} was stopped"), text)
        }
        What::Busy => (
            format!("{name} is very busy"),
            format!(
                "{name} has kept the processor busy for ten minutes. It may be stuck: Helper Programs can stop or restart it."
            ),
        ),
    }
}

fn notice(app: &mut App, ctx: &egui::Context) {
    let Some(n) = app.helpers.notices.first() else {
        return;
    };
    let (title, text) = words(n);
    let folder = n.folder.as_ref().map(|f| f.display().to_string());
    let id = egui::Id::unique("helper_notice");
    let mut open = !crate::os_window::escaped(ctx, id);
    let (mut ok, mut show) = (false, false);
    crate::tab_order::by_itself(ctx, id);
    egui::Window::new(title)
        .id(id)
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        // where it takes no click or key meant for the text
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0))
        .show(ctx, |ui| {
            ui.set_max_width(crate::narrow::width(ui.ctx(), 420.0));
            ui.label(text);
            if let Some(folder) = folder {
                ui.add_space(4.0);
                ui.weak(folder);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.button("OK").clicked();
                show = ui.button(TITLE).clicked();
            });
        });
    if ok || show || !open {
        app.helpers.notices.remove(0);
    }
    app.helpers.open |= show;
}

/// Whether a helper works on another computer or in WSL: what is measured
/// here is only the connection to it.
fn elsewhere(u: &Usage) -> bool {
    u.folder
        .as_deref()
        .is_some_and(|f| nex_core::ssh::locate(f).is_some() || nex_core::wsl::locate(f).is_some())
}

fn window(app: &mut App, ctx: &egui::Context) {
    if !app.helpers.open {
        return;
    }
    let mut list = nex_helpers::usage();
    list.sort_by(|a, b| b.memory.cmp(&a.memory).then_with(|| a.name.cmp(&b.name)));
    let processors = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
    let mut open = true;
    let mut stop = None;
    let mut limit = app.helpers.limit;
    crate::os_window::simple(
        ctx,
        "helper-programs",
        "Helper Programs",
        640.0,
        &mut open,
        |ui| {
            ui.label("Programs that work for NotepadEX, each with everything it started.");
            ui.add_space(8.0);
            if list.is_empty() {
                ui.weak("None is running.");
            }
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    table(ui, &list, processors, &mut stop);
                });
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                let label = ui.label("Stop one that uses more than");
                choose_limit(ui, &mut limit).labelled_by(label.id);
            });
            ui.weak(match limit {
                Limit::Off => "Nothing is stopped, even when this computer runs out of memory.",
                _ => "Agents may use more, because of the builds they run. When this computer is almost out of memory, NotepadEX first frees what it can of its own. If that is not enough, the largest program is stopped, agents too.",
            });
        },
    );
    app.helpers.open = open;
    if let Some((id, restart)) = stop {
        nex_helpers::stop(id, restart);
    }
    if limit != app.helpers.limit {
        app.helpers.limit = limit;
        nex_helpers::set_limit(limit);
        nex_lsp::share::choices_changed();
        if let Err(e) = write(limit) {
            app.notify(ctx, format!("{}: {e}", file().display()));
        }
    }
    if open {
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

fn table(ui: &mut egui::Ui, list: &[Usage], processors: f32, stop: &mut Option<(u64, bool)>) {
    if list.is_empty() {
        return;
    }
    egui::Grid::new("helper-programs-list")
        .num_columns(5)
        .spacing([16.0, 8.0])
        .striped(true)
        .show(ui, |ui| {
            for title in ["Program", "Kind", "Memory", "Processor", ""] {
                ui.strong(title);
            }
            ui.end_row();
            for u in list {
                ui.vertical(|ui| {
                    ui.set_width(if crate::narrow::phone(ui.ctx()) {
                        100.0
                    } else {
                        230.0
                    });
                    ui.add(egui::Label::new(&u.name).truncate());
                    if let Some(folder) = &u.folder {
                        let folder = folder.display().to_string();
                        let small = egui::RichText::new(&folder).small().weak();
                        ui.add(egui::Label::new(small).truncate())
                            .on_hover_text(folder);
                    }
                });
                ui.label(u.kind.title());
                if elsewhere(u) {
                    ui.weak("elsewhere").on_hover_text(
                        "It runs on a server, in a container or in WSL, where it is not measured.",
                    );
                    ui.label("");
                } else {
                    let memory = u.memory.map_or("...".into(), nex_helpers::size);
                    ui.label(memory).on_hover_text(match u.processes {
                        1 => "1 process".to_string(),
                        n => crate::said!("{n} processes"),
                    });
                    ui.label(format!("{:.0} %", 100.0 * u.cores / processors));
                }
                ui.horizontal(|ui| {
                    let button = ui.button("Stop");
                    crate::a11y::rename(&button, &crate::said!("Stop {}", u.name));
                    if button.clicked() {
                        *stop = Some((u.id, false));
                    }
                    // the others start again when they are needed
                    if u.kind == Kind::LanguageServer && u.folder.is_some() {
                        let button = ui.button("Restart");
                        crate::a11y::rename(&button, &crate::said!("Restart {}", u.name));
                        if button.clicked() {
                            *stop = Some((u.id, true));
                        }
                    }
                });
                ui.end_row();
            }
        });
}

fn choose_limit(ui: &mut egui::Ui, limit: &mut Limit) -> egui::Response {
    let name = |l: Limit| match l {
        Limit::Automatic => {
            let bytes = Limit::Automatic.bytes().unwrap_or(0);
            format!("Half of the memory ({})", nex_helpers::size(bytes))
        }
        Limit::Bytes(b) => nex_helpers::size(b),
        Limit::Off => crate::native_lang::ui("No limit").into_owned(),
    };
    crate::narrow::combo(ui.ctx(), egui::ComboBox::from_id_salt("helper-limit"))
        .width(crate::narrow::field(ui.ctx(), 220.0))
        .selected_text(name(*limit))
        .show_ui(ui, |ui| {
            ui.selectable_value(limit, Limit::Automatic, name(Limit::Automatic));
            for gb in [1, 2, 4, 8, 16, 32, 64] {
                let l = Limit::Bytes(gb * GIB);
                // up to what the computer has
                if gb * GIB <= nex_helpers::total_memory().max(2 * GIB) || *limit == l {
                    ui.selectable_value(limit, l, name(l));
                }
            }
            ui.selectable_value(limit, Limit::Off, name(Limit::Off));
        })
        .response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_in_the_file() {
        assert_eq!(parse(""), Limit::Automatic);
        assert_eq!(
            parse(r#"{"memory_limit_gb": "automatic"}"#),
            Limit::Automatic
        );
        assert_eq!(parse(r#"{"memory_limit_gb": false}"#), Limit::Off);
        assert_eq!(parse(r#"{"memory_limit_gb": 4}"#), Limit::Bytes(4 * GIB));
        assert_eq!(parse(r#"{"memory_limit_gb": 0}"#), Limit::Bytes(GIB / 2));
    }
}
