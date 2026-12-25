//! Program access: external agents, MCP servers and language servers reach
//! the project, their own files and installed tools, not the rest of the
//! user's files (crate nex-fence says how the system keeps them to it).
//!
//! File > Program Access lets a kind of program or a single one out, and
//! opens more folders to all of them. The choices are in `fence.json` in
//! this computer's settings folder, never in a synced one.
//!
//! A project's own code has a fence of its own (crate::restricted). Not
//! fenced in: terminals, notebooks, and programs on servers, in WSL and in
//! dev containers.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::app::App;
use nex_fence::{key, Folder, Kind, Settings};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

pub const CMD_ACCESS: i32 = 928_120;
pub const TITLE: &str = "Program Access...";

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    (!crate::platform::IS_WEB)
        .then(|| {
            (
                "Program Access: What Agents and Servers May Open".to_string(),
                CMD_ACCESS,
            )
        })
        .into_iter()
}

/// How often the file is looked at for the choices made in other windows.
const RECHECK: Duration = Duration::from_secs(2);

/// Whether programs are fenced in before the user says anything.
const DEFAULT: bool = true;

#[derive(Default)]
pub struct Access {
    open: bool,
    checked: Option<Instant>,
    modified: Option<SystemTime>,
    /// The Windows account is being made or removed: how it went.
    #[cfg(windows)]
    work: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    #[cfg(windows)]
    failed: Option<String>,
}

fn file() -> PathBuf {
    #[cfg(not(target_arch = "wasm32"))]
    let dir = crate::app::local_config_dir();
    // (the web app starts no programs)
    #[cfg(target_arch = "wasm32")]
    let dir = crate::app::config_dir();
    dir.join("fence.json")
}

fn parse(text: &str) -> Settings {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    let on = |k: &Kind| v[k.key()].as_bool().unwrap_or(DEFAULT);
    let folders = v["folders"].as_array().into_iter().flatten();
    let outside = v["outside"].as_array().into_iter().flatten();
    Settings {
        fenced: Kind::ALL.into_iter().filter(on).collect(),
        outside: outside
            .filter_map(|o| Some(o.as_str()?.to_string()))
            .collect(),
        folders: folders
            .filter_map(|f| {
                Some(Folder {
                    path: PathBuf::from(f["path"].as_str()?),
                    write: f["write"] == true,
                })
            })
            .collect(),
    }
}

fn to_text(s: &Settings) -> String {
    let folders: Vec<Value> = (s.folders.iter())
        .map(|f| json!({ "path": f.path.to_string_lossy(), "write": f.write }))
        .collect();
    let mut v = json!({ "outside": s.outside, "folders": folders });
    for k in Kind::ALL {
        v[k.key()] = s.fenced.contains(&k).into();
    }
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

fn modified() -> Option<SystemTime> {
    std::fs::metadata(file()).and_then(|m| m.modified()).ok()
}

/// Reads the choices, before anything is started.
#[cfg(not(target_arch = "wasm32"))]
pub fn start() {
    // (the tests' programs are their own)
    if cfg!(test) {
        return;
    }
    let mut read: Vec<PathBuf> = nex_ext::Store::default_root().into_iter().collect();
    for tools in ["lsp-servers", "debug-adapters"] {
        read.extend(crate::lsp::config_dir().map(|d| d.join(tools)));
    }
    read.extend(
        std::env::current_exe()
            .ok()
            .and_then(|e| Some(e.parent()?.to_path_buf())),
    );
    nex_fence::configure(nex_fence::Setup {
        data: crate::app::local_config_dir().join("fence"),
        read,
    });
    nex_fence::set(parse(&std::fs::read_to_string(file()).unwrap_or_default()));
}

/// An empty folder for a program that is started without a project.
#[cfg(not(target_arch = "wasm32"))]
pub fn no_project() -> PathBuf {
    let base = nex_fence::data().unwrap_or_else(std::env::temp_dir);
    let dir = base.join("no-project");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Whether what `then` holds is all that `now` needs.
pub fn covers(then: &[PathBuf], now: &[PathBuf]) -> bool {
    now.iter().all(|n| then.iter().any(|t| n.starts_with(t)))
}

/// Said with a failure of a program that is fenced in.
pub fn hint(kind: Kind, id: &str) -> &'static str {
    if nex_fence::is_fenced(kind, id) {
        "\nIt may only open the project. If it needs more, see File > Program Access."
    } else {
        ""
    }
}

pub fn run(app: &mut App, ctx: &egui::Context) {
    if crate::platform::IS_WEB {
        app.notify(ctx, "The web app starts no programs");
        return;
    }
    app.fence.open = true;
}

/// The programs start again, with what they may open now.
#[cfg(not(target_arch = "wasm32"))]
fn apply(app: &mut App, ctx: &egui::Context, settings: Settings) {
    if nex_fence::settings() == settings {
        return;
    }
    nex_fence::set(settings);
    restart(app, ctx);
}

#[cfg(not(target_arch = "wasm32"))]
fn restart(app: &mut App, ctx: &egui::Context) {
    app.agent.fence_changed();
    crate::lsp::reload_config(app, ctx);
    app.ai_complete.copilot.stop();
    ctx.request_repaint();
}

/// Every frame: the window, and choices made in other windows.
#[cfg(not(target_arch = "wasm32"))]
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if cfg!(test) && !app.fence.open {
        return;
    }
    if app.fence.checked.is_none_or(|t| t.elapsed() > RECHECK) {
        let first = app.fence.checked.replace(Instant::now()).is_none();
        let now = modified();
        if now != app.fence.modified {
            app.fence.modified = now;
            if !first {
                let text = std::fs::read_to_string(file()).unwrap_or_default();
                apply(app, ctx, parse(&text));
            }
        }
    }
    #[cfg(windows)]
    if let Some(result) = app.fence.work.as_ref().and_then(|w| w.try_recv().ok()) {
        app.fence.work = None;
        app.fence.failed = result.err();
        // (also when only a part was done)
        restart(app, ctx);
    }
    if !app.fence.open {
        return;
    }
    let before = nex_fence::settings();
    let mut s = before.clone();
    let mut open = true;
    let mut add = false;
    #[cfg(windows)]
    let access = &mut app.fence;
    crate::os_window::simple(
        ctx,
        "program-access",
        "Program Access",
        580.0,
        &mut open,
        |ui| {
            #[cfg(windows)]
            account(ui, access);
            add = contents(ui, &mut s);
        },
    );
    app.fence.open = open;
    if s != before {
        keep(app, ctx, s);
    }
    if add {
        crate::platform::pick_folder_then(app, ctx, |app, ctx, dir| {
            let mut s = nex_fence::settings();
            if !s.folders.iter().any(|f| f.path == dir) {
                s.folders.push(Folder {
                    path: dir,
                    write: false,
                });
                keep(app, ctx, s);
            }
        });
    }
}

#[cfg(target_arch = "wasm32")]
pub fn frame(_: &mut App, _: &egui::Context) {}

#[cfg(not(target_arch = "wasm32"))]
fn keep(app: &mut App, ctx: &egui::Context, s: Settings) {
    let path = file();
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| nex_core::safe_write::write(path.clone(), to_text(&s)));
    if let Err(e) = written {
        app.notify(ctx, format!("{}: {e}", path.display()));
    }
    app.fence.modified = modified();
    apply(app, ctx, s);
}

/// Set Up and Remove, for the account that Windows needs.
#[cfg(windows)]
fn account(ui: &mut egui::Ui, access: &mut Access) {
    let there = nex_fence::support().is_ok();
    if there {
        ui.label("The programs run as a Windows user of their own.");
    } else {
        ui.label("External agents, MCP servers and language servers may open all your files now. To limit them to the project, NotepadEX adds a Windows user that they run as. Windows asks for an administrator once.");
    }
    ui.add_space(6.0);
    let button = if there { "Remove..." } else { "Set Up..." };
    ui.horizontal(|ui| {
        let idle = access.work.is_none();
        if ui.add_enabled(idle, egui::Button::new(button)).clicked() {
            let (tx, rx) = std::sync::mpsc::channel();
            access.work = Some(rx);
            access.failed = None;
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let result = if there {
                    nex_fence::remove()
                } else {
                    nex_fence::set_up()
                };
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        }
        if !idle {
            ui.spinner();
            ui.weak("Waiting for Windows...");
        }
    });
    if let Some(e) = &access.failed {
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
    ui.add_space(10.0);
}

/// The window's contents; whether a folder is to be added.
fn contents(ui: &mut egui::Ui, s: &mut Settings) -> bool {
    if let Err(why) = nex_fence::support() {
        // ([`account`] says it)
        if cfg!(windows) {
            return false;
        }
        ui.label("NotepadEX cannot limit what external agents, MCP servers and language servers open on this computer. They may open all your files.");
        ui.add_space(6.0);
        ui.label(why);
        return false;
    }
    ui.label("These programs open the project, their own files and the tools installed on this computer. The rest of your files stays closed to them.");
    ui.add_space(6.0);
    for (kind, label) in [
        (Kind::Agent, "Limit external agents to the project"),
        (Kind::Mcp, "Limit MCP servers to the project"),
        (Kind::Server, "Limit language servers to the project"),
    ] {
        let mut on = s.fenced.contains(&kind);
        if ui.checkbox(&mut on, label).changed() {
            if on {
                s.fenced.insert(kind);
            } else {
                s.fenced.remove(&kind);
            }
        }
    }

    ui.add_space(10.0);
    ui.strong("Programs");
    let mut programs: Vec<(String, String, Kind)> = nex_fence::seen()
        .into_iter()
        .map(|p| (key(p.kind, &p.id), p.name, p.kind))
        .collect();
    // those let out before that did not run yet
    for k in &s.outside {
        if programs.iter().any(|p| p.0 == *k) {
            continue;
        }
        let kind = Kind::ALL.into_iter().find(|t| {
            k.strip_prefix(t.key())
                .is_some_and(|rest| rest.starts_with(':'))
        });
        if let Some(kind) = kind {
            let name = k[kind.key().len() + 1..].to_string();
            programs.push((k.clone(), name, kind));
        }
    }
    if programs.is_empty() {
        ui.weak("Programs are listed here once they have run.");
    } else {
        ui.weak("Clear the box of a program that needs all your files.");
    }
    egui::ScrollArea::vertical()
        .id_salt("programs")
        .max_height(180.0)
        .show(ui, |ui| {
            for (k, name, kind) in &programs {
                let what = match kind {
                    Kind::Agent => "agent",
                    Kind::Mcp => "MCP server",
                    Kind::Server => "language server",
                    Kind::Code => "project",
                };
                let mut on = s.fenced.contains(kind) && !s.outside.contains(k);
                let tick = ui.add_enabled(
                    s.fenced.contains(kind),
                    egui::Checkbox::new(&mut on, format!("{name} ({what})")),
                );
                if tick.changed() {
                    if on {
                        s.outside.remove(k);
                    } else {
                        s.outside.insert(k.clone());
                    }
                }
            }
        });

    ui.add_space(10.0);
    ui.strong("More folders");
    ui.weak("Every program in the list may open these too.");
    let mut remove = None;
    egui::ScrollArea::vertical()
        .id_salt("folders")
        .max_height(140.0)
        .show(ui, |ui| {
            for (i, f) in s.folders.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    let name = f.path.display().to_string();
                    let button = ui.button("Remove");
                    crate::a11y::rename(&button, &format!("Remove: {name}"));
                    if button.clicked() {
                        remove = Some(i);
                    }
                    let tick = ui.checkbox(&mut f.write, "May change it");
                    crate::a11y::rename(&tick, &format!("May change it: {name}"));
                    ui.add(egui::Label::new(&name).truncate())
                        .on_hover_text(&name);
                });
            }
        });
    if let Some(i) = remove {
        s.folders.remove(i);
    }
    ui.add_space(6.0);
    ui.button("Allow a Folder...").clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_kept() {
        let mut s = parse("");
        assert_eq!(s.fenced.len(), if DEFAULT { 3 } else { 0 });
        s.fenced.remove(&Kind::Mcp);
        s.outside.insert(key(Kind::Agent, "claude-code"));
        s.folders.push(Folder {
            path: "/data".into(),
            write: true,
        });
        assert_eq!(parse(&to_text(&s)), s);
    }

    #[test]
    fn folders_inside_are_covered() {
        let p = |s: &str| PathBuf::from(s);
        assert!(covers(&[p("/a")], &[p("/a/b")]));
        assert!(!covers(&[p("/a/b")], &[p("/a")]));
        assert!(covers(&[], &[]));
    }
}
