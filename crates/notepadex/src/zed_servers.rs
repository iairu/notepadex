//! Where a language server that is not installed comes from: the status bar
//! names the Zed extensions that bring it, a click away from installing
//! them, and otherwise says how to install it by hand so that NotepadEX
//! finds it.
//!
//! Zed's registry is asked when the popup is opened, and only for its whole
//! list of extensions with a language server: it does not learn which one is
//! missing.

use crate::app::App;
use crate::lsp::{CMD_LSP_CONFIG, CMD_LSP_INSTALL, CMD_LSP_RESTART};
use crate::motion::UiExt as _;
use egui::{RichText, Ui};
use nex_ext::registry::Entry;
use nex_ext::Provides;
use nex_lsp::servers::{self, Install};
use nex_lsp::ServerState;
use std::sync::mpsc::Receiver;

/// The Zed extensions for a language (`nex_core::lang` names), best first,
/// where their id and name are not simply those of the language.
const EXTENSIONS: &[(&str, &[&str])] = &[
    ("asm", &["assembly"]),
    ("bash", &["basher"]),
    ("c", &["clice"]),
    ("caml", &["ocaml"]),
    ("cmake", &["neocmake"]),
    ("cpp", &["clice"]),
    ("cs", &["csharp"]),
    ("java", &["java", "java-eclipse-jdtls"]),
    ("javascript.js", &["tsgo", "deno"]),
    ("lua", &["lua", "emmylua"]),
    ("markdown", &["marksman", "markdown-oxide"]),
    ("mssql", &["postgres-language-server"]),
    ("objc", &["objective-c"]),
    ("php", &["php", "php-lsp"]),
    ("python", &["basedpyright", "ty", "pyrefly", "zuban"]),
    ("r", &["r", "arity-language-server"]),
    ("sql", &["postgres-language-server", "syntaqlite-lsp"]),
    ("tex", &["latex"]),
    ("toml", &["toml", "tombi"]),
    ("typescript", &["tsgo", "deno"]),
    ("wgsl", &["wgsl-wesl"]),
    ("yaml", &["rlsp-yaml"]),
];

/// The most that are named.
const MOST: usize = 4;

#[derive(Default)]
pub struct State {
    /// The extensions with a language server, once asked for.
    list: Option<Result<Vec<Entry>, String>>,
    job: Option<Receiver<Result<Vec<Entry>, String>>>,
    /// The extension being installed, and the server it is for.
    installing: Option<(String, String)>,
    /// There is no room for the field in the status bar.
    squeezed: bool,
}

/// A missing server.
#[derive(Clone, PartialEq, Debug)]
pub struct Missing {
    pub server: String,
    /// The `nex_core::lang` name of the language it is for; `None` for a
    /// linter that runs beside the servers of several.
    language: Option<&'static str>,
    /// How to install it by hand.
    hint: String,
    /// The file is on a server, in WSL or in a dev container, where Zed
    /// extensions do not run.
    elsewhere: bool,
}

impl Missing {
    /// The server NotepadEX offers to install.
    pub fn offered(app: &App, server: &str) -> Missing {
        let spec = servers::by_id(server);
        let index = app.active.min(app.tabs.len() - 1);
        let active = crate::lsp::language_of(app, index).name;
        let language = spec.filter(|s| !s.addon).and_then(|s| {
            let of = |l: &&&str| **l == active;
            s.languages.iter().find(of).or(s.languages.first()).copied()
        });
        Missing {
            server: server.into(),
            language,
            hint: spec.map(|s| s.hint.to_string()).unwrap_or_default(),
            elsewhere: false,
        }
    }
}

/// What the active document lacks, and whether NotepadEX can install it.
fn of_document(app: &App) -> Option<(Missing, bool)> {
    if crate::platform::IS_WEB {
        return None;
    }
    let index = app.active.min(app.tabs.len() - 1);
    let tab = &app.tabs[index];
    let state = app.lsp.native.as_ref()?.states.get(&tab.id)?;
    let path = tab.doc.path.as_ref()?;
    let elsewhere = nex_core::ssh::locate(path).is_some() || nex_core::wsl::locate(path).is_some();
    let language = Some(crate::lsp::language_of(app, index).name);
    match state {
        ServerState::Missing {
            server,
            hint,
            installable,
        } => {
            let missing = Missing {
                server: server.clone(),
                language,
                hint: hint.clone(),
                elsewhere,
            };
            Some((missing, *installable))
        }
        // such as rustup's `rust-analyzer`, which only says that the
        // component is not installed
        ServerState::Failed { server, .. } if !elsewhere => {
            let spec = servers::by_id(server)?;
            let store = &app.extensions.store;
            if store
                .language_servers()
                .iter()
                .any(|(_, s, _)| *s == server.as_str())
            {
                return None;
            }
            let missing = Missing {
                server: server.clone(),
                language,
                hint: spec.hint.into(),
                elsewhere,
            };
            Some((
                missing,
                !matches!(spec.install, Install::Manual | Install::BuiltIn),
            ))
        }
        _ => None,
    }
}

/// Whether the status bar has the field for what the document lacks.
pub fn field_shown(app: &App) -> bool {
    let squeezed = (app.lsp.native.as_ref()).is_some_and(|n| n.features.zed.squeezed);
    !squeezed && of_document(app).is_some()
}

/// The extensions of `list` that bring a server for `missing`. The list has
/// the most downloaded first.
fn matching<'a>(list: &'a [Entry], missing: &Missing) -> Vec<&'a Entry> {
    let known = missing
        .language
        .and_then(|l| EXTENSIONS.iter().find(|(name, _)| *name == l));
    if let Some((_, ids)) = known {
        let entry = |id: &&str| list.iter().find(|e| e.id == **id);
        return ids.iter().filter_map(entry).take(MOST).collect();
    }
    let mut names = vec![missing.server.as_str()];
    if let Some(language) = missing.language {
        names.push(language.strip_prefix("ext:").unwrap_or(language));
        names.extend(nex_core::lang::by_name(language).map(|l| l.short_name));
    }
    let is = |text: &str| names.iter().any(|n| n.eq_ignore_ascii_case(text));
    list.iter()
        .filter(|e| is(&e.id) || is(&e.name))
        .take(MOST)
        .collect()
}

/// What to look for in the extensions manager: the language as it is called.
fn search_text(missing: &Missing) -> String {
    match missing.language {
        Some(l) => nex_core::lang::by_name(l)
            .map_or(l.strip_prefix("ext:").unwrap_or(l), |l| l.short_name)
            .into(),
        None => missing.server.clone(),
    }
}

/// Plugins > Language Server > Find in Zed Extensions...
pub fn find_for_document(app: &mut App) {
    let index = app.active.min(app.tabs.len() - 1);
    let language = crate::lsp::language_of(app, index);
    let text = if language.name == "normal" {
        ""
    } else {
        language.short_name
    };
    crate::extensions::browse(app, text);
}

/// Asks for the list, off the UI thread.
#[cfg(any(target_arch = "wasm32", feature = "registry"))]
fn fetch(state: &mut State, ctx: &egui::Context) {
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    crate::extensions::find("", Some(Provides::LanguageServers), move |list| {
        let _ = tx.send(list);
        ctx.request_repaint();
    });
    state.job = Some(rx);
}

#[cfg(not(any(target_arch = "wasm32", feature = "registry")))]
fn fetch(_state: &mut State, _ctx: &egui::Context) {}

/// Takes what arrived.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let Some(n) = app.lsp.native.as_mut() else {
        return;
    };
    let state = &mut n.features.zed;
    if let Some(list) = state.job.as_ref().and_then(|j| j.try_recv().ok()) {
        state.list = Some(list);
        state.job = None;
    }
    if state.installing.is_none() {
        return;
    }
    let Some(said) = crate::extensions::finished(app) else {
        return;
    };
    let installing = |app: &mut App| app.lsp.native.as_mut()?.features.zed.installing.take();
    if let Some((id, server)) = installing(app) {
        if app.extensions.store.get(&id).is_some() {
            crate::lsp_features::drop_offer(app, ctx, &server);
        }
        app.notify(ctx, said);
    }
}

/// What was pressed in the popup.
pub enum Action {
    /// A Zed extension: id and name.
    Extension(String, String),
    Browse,
    Command(i32),
}

pub fn act(app: &mut App, ctx: &egui::Context, missing: &Missing, action: Action) {
    match action {
        Action::Extension(id, name) => {
            crate::extensions::install_all(app, ctx, vec![(id.clone(), name)]);
            if let Some(n) = app.lsp.native.as_mut() {
                n.features.zed.installing = Some((id, missing.server.clone()));
            }
        }
        Action::Browse => crate::extensions::browse(app, &search_text(missing)),
        Action::Command(id) => app.pending_commands.push(id),
    }
}

/// The popup was opened: a list that did not come is asked for again.
pub fn opened(app: &mut App) {
    if let Some(n) = app.lsp.native.as_mut() {
        let list = &mut n.features.zed.list;
        if matches!(list, Some(Err(_))) {
            *list = None;
        }
    }
}

/// The Zed extensions that bring the server, and how to install it by hand.
/// `folded`: nobody asked for them yet, so they wait for a click, and so
/// does the question to the registry.
pub fn ways(app: &mut App, ui: &mut Ui, missing: &Missing, folded: bool) -> Option<Action> {
    if folded {
        let header = egui::CollapsingHeader::new("Other ways to get it")
            .id_salt(("other_ways", &missing.server))
            .show(ui, |ui| scrolled(app, ui, missing));
        return header.body_returned.flatten();
    }
    scrolled(app, ui, missing)
}

/// [`all_ways`], no higher than a low window has room for.
fn scrolled(app: &mut App, ui: &mut Ui, missing: &Missing) -> Option<Action> {
    let room = (ui.ctx().content_rect().height() - 220.0).max(100.0);
    egui::ScrollArea::vertical()
        .id_salt("ways_to_get_a_server")
        .max_height(room)
        // (a popup is as high as it was, and would not grow with the list)
        .min_scrolled_height(room)
        .auto_shrink([false, true])
        .show(ui, |ui| all_ways(app, ui, missing))
        .inner
}

fn all_ways(app: &mut App, ui: &mut Ui, missing: &Missing) -> Option<Action> {
    let mut action = None;
    let zed = !missing.elsewhere && app.extensions.available && crate::extensions::can_install();
    let mut by_hand = !zed;
    if zed {
        ui.add_space(6.0);
        ui.separator();
        ui.label(RichText::new("Zed Extensions").strong());
        let ctx = ui.ctx().clone();
        let state = &mut app.lsp.native.as_mut()?.features.zed;
        if state.list.is_none() && state.job.is_none() {
            fetch(state, &ctx);
        }
        let busy = crate::extensions::busy(&app.extensions);
        match &state.list {
            None => {
                ui.horizontal(|ui| {
                    ui.busy();
                    ui.label("Looking for it in Zed's extensions...");
                });
            }
            Some(Err(e)) => {
                by_hand = true;
                ui.label(crate::said!("The registry did not answer: {e}"));
            }
            Some(Ok(list)) => {
                let found = matching(list, missing);
                by_hand = found.is_empty();
                if by_hand {
                    let server = &missing.server;
                    ui.label(crate::said!("No Zed extension was found for {server}."));
                } else {
                    ui.label("A Zed extension brings a language server for this file:");
                }
                for e in found {
                    let installed = app.extensions.store.get(&e.id).is_some();
                    ui.horizontal(|ui| {
                        ui.label(RichText::as_is(&e.name).strong());
                        ui.label(RichText::new(format!("v{}", e.version)).weak());
                        let right = egui::Layout::right_to_left(egui::Align::Center);
                        ui.with_layout(right, |ui| {
                            let (text, name) = if installed {
                                ("Installed", crate::said!("{} is installed", e.name))
                            } else {
                                ("Install", crate::said!("Install the extension {}", e.name))
                            };
                            let button = egui::Button::new(text);
                            let resp = ui.add_enabled(!installed && busy.is_none(), button);
                            // there is another "Install" in the popup
                            crate::a11y::button(&resp, &name);
                            if resp.clicked() {
                                action = Some(Action::Extension(e.id.clone(), e.name.clone()));
                            }
                        });
                    });
                    if let Some(d) = &e.description {
                        ui.label(RichText::as_is(d).small().weak());
                    }
                }
            }
        }
        if let Some(busy) = busy {
            ui.horizontal(|ui| {
                ui.busy();
                ui.label(busy);
            });
        }
        if ui.button("Browse Zed Extensions...").clicked() {
            action = Some(Action::Browse);
        }
        let waiting = app.lsp.native.as_ref()?.features.zed.list.is_none();
        if waiting {
            return action;
        }
    }
    ui.add_space(6.0);
    egui::CollapsingHeader::new("Install it by hand")
        .id_salt(("install_by_hand", &missing.server, by_hand))
        .default_open(by_hand)
        .show(ui, |ui| {
            if let Some(command) = steps(ui, missing) {
                action = Some(Action::Command(command));
            }
        });
    action
}

/// The command in a hint such as "Run `gem install solargraph`.".
fn command_of(hint: &str) -> Option<&str> {
    let command = hint.split('`').nth(1)?;
    command.contains(' ').then_some(command)
}

/// How to install the server so that NotepadEX finds it. Returns the command
/// of the button that was pressed.
fn steps(ui: &mut Ui, missing: &Missing) -> Option<i32> {
    let mut pressed = None;
    let spec = servers::by_id(&missing.server);
    ui.label(format!("1. {}", crate::native_lang::ui(&missing.hint)));
    if let Some(command) = command_of(&missing.hint) {
        if ui.button("Copy Command").clicked() {
            ui.ctx().copy_text(command.into());
        }
    }
    // (what listens on a port, or has no command yet, is not on the PATH)
    match spec.filter(|s| s.tcp_port.is_none()) {
        Some(spec) if missing.elsewhere => {
            let program = spec.command;
            ui.label(crate::said!(
                "2. NotepadEX starts it as `{program}`, which must be on the PATH there."
            ));
        }
        Some(spec) => {
            let (program, server) = (spec.command, spec.id);
            ui.label(crate::said!(
                "2. NotepadEX starts it as `{program}`, which must be on the PATH. If it is \
                 in another folder, write its full path under \"servers\" in lsp.json."
            ));
            let example = format!("\"{server}\": {{ \"command\": \"/path/to/{program}\" }}");
            ui.label(RichText::as_is(example).monospace().small());
            if ui.button("Open lsp.json").clicked() {
                pressed = Some(CMD_LSP_CONFIG);
            }
        }
        None => {
            if ui.button("Open lsp.json").clicked() {
                pressed = Some(CMD_LSP_CONFIG);
            }
        }
    }
    ui.label(
        "Then press Check Again. If it is still not found, start NotepadEX again: \
         a program sees changes of the PATH only when it starts.",
    );
    if ui.button("Check Again").clicked() {
        pressed = Some(CMD_LSP_RESTART);
    }
    pressed
}

/// The field of the status bar for what the active document lacks, when
/// NotepadEX does not already ask about it (`asked`).
pub fn field(app: &mut App, ui: &mut Ui, asked: Option<&str>) {
    let Some((missing, installable)) = of_document(app) else {
        return;
    };
    if asked == Some(missing.server.as_str()) {
        return;
    }
    let text = crate::said!("Get {}", missing.server);
    let width = crate::status_popup::field_width(ui, &text);
    let squeezed = ui.available_width() < width;
    if let Some(n) = app.lsp.native.as_mut() {
        n.features.zed.squeezed = squeezed;
    }
    if squeezed {
        return;
    }
    let t = app.theme;
    let resp = crate::status_popup::field(ui, &t, &text, width, 0.0);
    if resp.clicked() {
        opened(app);
    }
    let mut action = None;
    crate::status_popup::show(&resp, |ui| {
        crate::status_popup::heading(ui, &text);
        ui.label("This file has a language server that is not installed.");
        if installable && !missing.elsewhere {
            let install = vec![("Install", CMD_LSP_INSTALL, true)];
            ui.label("NotepadEX can install it by itself.");
            if let Some(id) = crate::status_popup::buttons(ui, install) {
                action = Some(Action::Command(id));
                return true;
            }
        }
        action = ways(app, ui, &missing, false);
        matches!(action, Some(Action::Browse | Action::Command(_)))
    });
    if let Some(action) = action {
        let ctx = ui.ctx().clone();
        act(app, &ctx, &missing, action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, name: &str) -> Entry {
        let json = serde_json::json!({"id": id, "name": name, "version": "1.0.0"});
        serde_json::from_value(json).unwrap()
    }

    fn missing(server: &str, language: Option<&'static str>) -> Missing {
        Missing {
            server: server.into(),
            language,
            hint: String::new(),
            elsewhere: false,
        }
    }

    #[test]
    fn extensions_of_a_server() {
        let list = [
            entry("metal", "metal-analyzer"),
            entry("tombi", "Tombi | TOML Toolkit"),
            entry("toml", "TOML"),
            entry("fsharp", "F#"),
            entry("scala", "Scala"),
            entry("basher", "Basher"),
            entry("ruff", "Ruff"),
            entry("crates-lsp", "Crates LSP"),
            entry("roc", "Roc"),
        ];
        let ids = |server: &str, language| -> Vec<String> {
            let found = matching(&list, &missing(server, language));
            found.into_iter().map(|e| e.id.clone()).collect()
        };
        assert_eq!(ids("taplo", Some("toml")), ["toml", "tombi"]);
        assert_eq!(ids("fsautocomplete", Some("fsharp")), ["fsharp"]);
        assert_eq!(ids("metals", Some("scala")), ["scala"]);
        assert_eq!(ids("bash-language-server", Some("bash")), ["basher"]);
        assert_eq!(ids("ruff", None), ["ruff"]);
        assert_eq!(ids("roc_ls", Some("ext:roc")), ["roc"]);
        // Zed has it built in: no extension of it, and none that is alike
        assert!(ids("rust-analyzer", Some("rust")).is_empty());
    }

    #[test]
    fn languages_exist() {
        for (language, ids) in EXTENSIONS {
            assert!(nex_core::lang::by_name(language).is_some(), "{language}");
            assert!(!ids.is_empty());
        }
    }

    #[test]
    fn commands_of_hints() {
        assert_eq!(
            command_of("Run `rustup component add rust-analyzer`."),
            Some("rustup component add rust-analyzer")
        );
        assert_eq!(command_of("Install ols (https://github.com/x/ols)."), None);
    }
}
