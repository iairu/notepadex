//! Program access: external agents, MCP servers and language servers reach
//! the project, their own files and installed tools, not the rest of the
//! user's files (crate nex-fence says how the system keeps them to it).
//!
//! File > Program Access lets a kind of program or a single one out, and
//! opens more folders to all of them. The choices are in `fence.json` in
//! this computer's settings folder, never in a synced one. So are the sites
//! a program is limited to; [`crate::connections`] shows where they connect.
//!
//! Notepad++ plugins that are new are limited too, on Windows. Which those
//! are is decided when one is first loaded ([`crate::npp::limit`]). A choice
//! about one counts from the next start of NotepadEX on.
//!
//! Windows needs an account for all of that, which an administrator adds.
//! Without it the programs that work with less are still kept out of the
//! user's files ([`nex_fence::without_account`]), and the window lets others
//! be tried.
//!
//! A project's own code, terminals and notebooks have a fence of their own
//! (crate::restricted), also on servers, in WSL and in dev containers. Agents
//! and language servers are fenced in there with the choices made here
//! ([`crate::restricted::there::helper`]).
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
                "Program Access: What Agents, Servers and Plugins May Open".to_string(),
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
    /// The sites of limited programs as they are being typed.
    typed: std::collections::BTreeMap<String, String>,
    /// The Notepad++ plugins, looked for as the window opens.
    pub plugins: Option<Vec<Plugin>>,
}

/// A Notepad++ plugin in the window.
#[derive(Clone, Debug)]
pub struct Plugin {
    pub name: String,
    /// It runs inside NotepadEX, where nothing can limit it.
    pub inside: bool,
}

#[cfg(windows)]
fn plugins() -> Vec<Plugin> {
    let all = crate::npp::installed().into_iter();
    all.map(|dll| Plugin {
        name: crate::npp::limit::id(&dll),
        inside: !crate::npp::runs_apart(&dll),
    })
    .collect()
}

/// (Only Windows runs them.)
#[cfg(not(any(windows, target_arch = "wasm32")))]
fn plugins() -> Vec<Plugin> {
    Vec::new()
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
    let list = |k: &str| {
        let list = v[k].as_array().into_iter().flatten();
        list.filter_map(|o| Some(o.as_str()?.to_string())).collect()
    };
    Settings {
        fenced: Kind::ALL.into_iter().filter(on).collect(),
        outside: list("outside"),
        inside: list("inside"),
        folders: folders
            .filter_map(|f| {
                Some(Folder {
                    path: PathBuf::from(f["path"].as_str()?),
                    write: f["write"] == true,
                })
            })
            .collect(),
        sites: (v["sites"].as_object().into_iter().flatten())
            .map(|(k, list)| {
                let list = list.as_array().into_iter().flatten();
                let list = list.filter_map(|s| nex_fence::site(s.as_str()?));
                (k.clone(), list.collect())
            })
            .collect(),
        log: v["logConnections"].as_bool().unwrap_or(true),
    }
}

fn to_text(s: &Settings) -> String {
    let folders: Vec<Value> = (s.folders.iter())
        .map(|f| json!({ "path": f.path.to_string_lossy(), "write": f.write }))
        .collect();
    let mut v = json!({
        "outside": s.outside, "inside": s.inside, "folders": folders, "sites": s.sites, "logConnections": s.log,
    });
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
    // the scripts of the shells in Restricted Mode
    read.push(crate::terminal::scripts());
    read.extend(
        std::env::current_exe()
            .ok()
            .and_then(|e| Some(e.parent()?.to_path_buf())),
    );
    nex_fence::configure(nex_fence::Setup {
        data: crate::app::local_config_dir().join("fence"),
        read,
        log: Some(crate::app::local_config_dir().join("connections.jsonl")),
    });
    nex_fence::set(parse(&std::fs::read_to_string(file()).unwrap_or_default()));
    let _ = nex_lsp::FENCE_THERE.set(crate::restricted::there::helper);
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
        if nex_fence::settings().sites.contains_key(&key(kind, id)) {
            return "\nIt may only open the project and connect to its sites. If it needs more, see File > Program Access.";
        }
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
    let before = nex_fence::settings();
    if before == settings {
        return;
    }
    // which sites they are counts at once, without a new start, and
    // plugins do not start again
    let plugin = |k: &str| k.starts_with(&key(Kind::Plugin, ""));
    let but_sites = |s: &Settings| {
        let mut s = s.clone();
        s.fenced.remove(&Kind::Plugin);
        s.outside.retain(|k| !plugin(k));
        s.sites.retain(|k, _| !plugin(k));
        s.sites.values_mut().for_each(Vec::clear);
        s
    };
    let same = but_sites(&before) == but_sites(&settings);
    let keys: std::collections::BTreeSet<String> =
        (before.sites.keys().chain(settings.sites.keys()).cloned()).collect();
    nex_fence::set(settings);
    nex_lsp::share::choices_changed();
    for k in keys {
        crate::restricted::there::changed(&k, &nex_fence::allowed_sites(&k));
    }
    if !same {
        restart(app, ctx);
    }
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
        app.fence.failed = result.err().or_else(|| {
            let missing = nex_fence::support().and_then(|_| nex_fence::sites_support());
            let missing = missing.err().filter(|_| nex_fence::support().is_ok());
            missing.map(|e| format!("Programs cannot be limited to some sites: {e}"))
        });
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
    let access = &mut app.fence;
    let mut connections = false;
    let plugins = access.plugins.get_or_insert_with(plugins).clone();
    crate::os_window::simple(
        ctx,
        "program-access",
        "Program Access",
        580.0,
        &mut open,
        |ui| {
            #[cfg(windows)]
            account(ui, access);
            add = contents(ui, &mut s, &plugins, &mut access.typed, &mut connections);
        },
    );
    app.fence.open = open;
    if !open {
        app.fence.typed.clear();
        app.fence.plugins = None;
    }
    if connections {
        crate::connections::run(app, ctx);
    }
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

/// Keeps the choices; whether they are in the file.
#[cfg(not(target_arch = "wasm32"))]
pub fn keep(app: &mut App, ctx: &egui::Context, s: Settings) -> bool {
    let path = file();
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| nex_core::safe_write::write(path.clone(), to_text(&s)));
    let kept = written.is_ok();
    if let Err(e) = written {
        app.notify(ctx, format!("{}: {e}", path.display()));
    }
    app.fence.modified = modified();
    apply(app, ctx, s);
    kept
}

/// Set Up and Remove, for the account that Windows needs.
#[cfg(windows)]
fn account(ui: &mut egui::Ui, access: &mut Access) {
    let there = nex_fence::support().is_ok();
    if there {
        ui.label("The programs run as a Windows user of their own.");
    } else {
        ui.label("Only the programs ticked below are limited now. To limit all of them, also to sites, NotepadEX adds a Windows user that they run as. Windows asks for an administrator once. Notepad++ plugins that you install after that are limited too.");
    }
    ui.add_space(6.0);
    let button = if there { "Remove..." } else { "Set Up..." };
    ui.horizontal(|ui| {
        let idle = access.work.is_none();
        let mut go = None;
        if ui.add_enabled(idle, egui::Button::new(button)).clicked() {
            go = Some(there);
        }
        // an account of an earlier version, or a firewall rule that is gone
        if there
            && nex_fence::sites_support().is_err()
            && ui
                .add_enabled(idle, egui::Button::new("Set Up Sites..."))
                .clicked()
        {
            go = Some(false);
        }
        if let Some(remove) = go {
            let (tx, rx) = std::sync::mpsc::channel();
            access.work = Some(rx);
            access.failed = None;
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let result = if remove {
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

/// Where a program connected to, by the log: what it is limited to first.
#[cfg(not(target_arch = "wasm32"))]
fn used_sites(key: &str) -> Vec<String> {
    let mut sites: Vec<String> = nex_fence::log()
        .iter()
        .filter(|c| c.key == key && c.outcome == nex_fence::Outcome::Connected)
        .filter_map(crate::connections::site_of)
        .collect();
    sites.sort();
    sites.dedup();
    sites
}

/// The sites of a limited program, one on each line.
#[cfg(not(target_arch = "wasm32"))]
pub fn sites(ui: &mut egui::Ui, name: &str, list: &mut Vec<String>, typed: &mut String) {
    let read = |text: &str| -> Vec<String> { text.lines().filter_map(nex_fence::site).collect() };
    // (also when a site was allowed in the other window)
    if read(typed) != *list {
        *typed = list.join("\n");
    }
    let edit = egui::TextEdit::multiline(typed)
        .hint_text("api.example.com\n*.example.com")
        .desired_rows(list.len().clamp(2, 6))
        .desired_width(f32::INFINITY);
    let edit = ui.add(edit);
    crate::a11y::rename(&edit, &format!("Sites of {name}, one on each line"));
    if edit.changed() {
        *list = read(typed);
    }
    let wrong = |l: &&str| !l.trim().is_empty() && nex_fence::site(l).is_none();
    if let Some(l) = typed.lines().find(wrong) {
        ui.colored_label(ui.visuals().error_fg_color, crate::said!("Not a site: {l}"));
    }
}

/// Whether program `k` is limited; `light` without the account of Windows.
fn is_on(s: &Settings, kind: Kind, k: &str, light: bool) -> bool {
    let id = k.strip_prefix(&key(kind, "")).unwrap_or(k);
    match light {
        true => s.fences_without_account(kind, id),
        false => s.fences(kind, id),
    }
}

/// The box of program `k` was ticked or cleared.
fn choose(s: &mut Settings, kind: Kind, k: &str, on: bool, light: bool) {
    if on {
        s.outside.remove(k);
    }
    if light {
        s.inside.remove(k);
    }
    // (what is chosen without the account says little of how it is with it)
    if is_on(s, kind, k, light) == on {
        return;
    }
    if on {
        s.inside.insert(k.to_string());
    } else {
        s.outside.insert(k.to_string());
    }
}

/// The window's contents; whether a folder is to be added.
#[cfg(not(target_arch = "wasm32"))]
fn contents(
    ui: &mut egui::Ui,
    s: &mut Settings,
    plugins: &[Plugin],
    typed: &mut std::collections::BTreeMap<String, String>,
    connections: &mut bool,
) -> bool {
    let light = nex_fence::without_account();
    if let Err(why) = nex_fence::support().or_else(|e| if light { Ok(()) } else { Err(e) }) {
        ui.label("NotepadEX cannot limit what external agents, MCP servers and language servers open on this computer. They may open all your files.");
        ui.add_space(6.0);
        ui.label(why);
        return false;
    }
    ui.label(if light {
        "A limited program opens the project, its own files and the tools installed on this computer. The rest of your files stays closed to it."
    } else {
        "These programs open the project, their own files and the tools installed on this computer. The rest of your files stays closed to them."
    });
    ui.add_space(6.0);
    for (kind, label) in [
        (Kind::Agent, "Limit external agents to the project"),
        (Kind::Mcp, "Limit MCP servers to the project"),
        (Kind::Server, "Limit language servers to the project"),
        (
            Kind::Plugin,
            "Limit Notepad++ plugins to the workspace and their own files",
        ),
    ] {
        if kind == Kind::Plugin && (light || !cfg!(windows) && plugins.is_empty()) {
            continue;
        }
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
        .filter(|p| p.kind != Kind::Plugin)
        .map(|p| (key(p.kind, &p.id), p.name, p.kind))
        .collect();
    // those let out before that did not run yet
    for k in s.outside.iter().chain(s.sites.keys()) {
        if programs.iter().any(|p| p.0 == *k) {
            continue;
        }
        let mut kinds = Kind::ALL.into_iter().filter(|t| *t != Kind::Plugin);
        let kind = kinds.find(|t| {
            k.strip_prefix(t.key())
                .is_some_and(|rest| rest.starts_with(':'))
        });
        if let Some(kind) = kind {
            let name = k[kind.key().len() + 1..].to_string();
            programs.push((k.clone(), name, kind));
        }
    }
    // plugins are listed when they are installed
    let plugins = if light { &[] } else { plugins };
    programs.extend(plugins.iter().map(|p| {
        let k = key(Kind::Plugin, &p.name);
        (k, p.name.clone(), Kind::Plugin)
    }));
    let inside = |k: &str| {
        let name = k.strip_prefix(&key(Kind::Plugin, "")).unwrap_or_default();
        plugins.iter().any(|p| p.inside && p.name == name)
    };
    if programs.is_empty() {
        ui.weak("Programs are listed here once they have run.");
    } else if light {
        ui.weak("Those that are known to work with it are ticked. Others can be tried: agents that run on Node.js, for example, cannot start commands then. They work after Set Up.");
    } else {
        ui.weak("Clear the box of a program that needs all your files. It may connect to any site then, too.");
    }
    if !plugins.is_empty() {
        ui.weak("What you choose for a plugin counts when NotepadEX starts again.");
    }
    let can_limit = nex_fence::sites_support();
    if let Err(why) = can_limit.as_ref().map_err(|e| e.as_str()) {
        let why = if light { "it needs Set Up." } else { why };
        ui.weak(format!("Sites cannot be limited on this computer: {why}"));
    }
    egui::ScrollArea::vertical()
        .id_salt("programs")
        .max_height(240.0)
        .show(ui, |ui| {
            for (k, name, kind) in &programs {
                let what = match kind {
                    Kind::Agent => "agent",
                    Kind::Mcp => "MCP server",
                    Kind::Server => "language server",
                    Kind::Plugin if inside(k) => "plugin, runs inside NotepadEX",
                    Kind::Plugin => "plugin",
                    Kind::Code => "project",
                };
                let can = s.fenced.contains(kind) && !inside(k);
                let mut on = can && is_on(s, *kind, k, light);
                let was_on = on;
                ui.horizontal(|ui| {
                    let tick = ui
                        .add_enabled(can, egui::Checkbox::new(&mut on, format!("{name} ({what})")));
                    let tick = if inside(k) {
                        tick.on_disabled_hover_text("Nothing can limit it there. Choose Run Separately in Plugins Admin > Installed first.")
                    } else {
                        tick
                    };
                    if tick.changed() {
                        choose(s, *kind, k, on, light);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let limited = was_on && s.sites.contains_key(k);
                        let mut now = limited;
                        let title = |l| if l { "Only these sites" } else { "Any site" };
                        // (one that is limited can always be let out)
                        ui.add_enabled_ui(was_on && (can_limit.is_ok() || limited), |ui| {
                            let list = egui::ComboBox::from_id_salt(("sites", k))
                                .selected_text(title(limited))
                                .show_ui(ui, |ui| {
                                    for l in [false, true] {
                                        ui.selectable_value(&mut now, l, title(l));
                                    }
                                });
                            crate::a11y::rename(&list.response, &crate::said!("Sites of {name}"));
                        });
                        if now && !limited {
                            s.sites.insert(k.clone(), used_sites(k));
                        } else if limited && !now {
                            s.sites.remove(k);
                        }
                    });
                });
                if let Some(list) = s.sites.get_mut(k).filter(|_| was_on) {
                    ui.indent(("sites of", k), |ui| {
                        sites(ui, name, list, typed.entry(k.clone()).or_default());
                    });
                }
            }
        });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.checkbox(&mut s.log, "Keep a log of connections");
        *connections = ui.button(crate::connections::TITLE).clicked();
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
                    crate::a11y::rename(&button, &crate::said!("Remove: {name}"));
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
        assert_eq!(s.fenced.len(), if DEFAULT { 4 } else { 0 });
        s.fenced.remove(&Kind::Mcp);
        s.outside.insert(key(Kind::Agent, "claude-code"));
        s.inside.insert(key(Kind::Agent, "codex"));
        s.folders.push(Folder {
            path: "/data".into(),
            write: true,
        });
        s.sites
            .insert(key(Kind::Mcp, "docs"), vec!["*.example.com".into()]);
        s.log = false;
        assert_eq!(parse(&to_text(&s)), s);
    }

    #[test]
    fn programs_are_chosen_with_and_without_the_account() {
        let mut s = Settings {
            fenced: Kind::ALL.into(),
            ..Settings::default()
        };
        // one that is not known to work without it, and one that is
        for (kind, id, known) in [(Kind::Agent, "a", false), (Kind::Server, "clangd", true)] {
            let k = key(kind, id);
            assert!(is_on(&s, kind, &k, false));
            assert_eq!(is_on(&s, kind, &k, true), known);
            for light in [true, false] {
                for on in [false, true, false, true] {
                    choose(&mut s, kind, &k, on, light);
                    assert_eq!(is_on(&s, kind, &k, light), on, "{k} {light}");
                }
            }
        }
        // trying a program and giving up leaves it limited with the account
        let k = key(Kind::Mcp, "m");
        choose(&mut s, Kind::Mcp, &k, true, true);
        choose(&mut s, Kind::Mcp, &k, false, true);
        assert!(is_on(&s, Kind::Mcp, &k, false));
    }

    #[test]
    fn folders_inside_are_covered() {
        let p = |s: &str| PathBuf::from(s);
        assert!(covers(&[p("/a")], &[p("/a/b")]));
        assert!(!covers(&[p("/a/b")], &[p("/a")]));
        assert!(covers(&[], &[]));
    }
}
