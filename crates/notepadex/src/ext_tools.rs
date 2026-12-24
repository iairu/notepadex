//! Slash commands and context servers of extensions.
//!
//! Zed runs these for its assistant. NotepadEX has no assistant, so it
//! puts them to use directly:
//!
//! * **slash commands** run from the command palette (`/name arguments`,
//!   with the extension's argument completions) and their output is
//!   inserted at the caret;
//! * **context servers** (MCP) start from Zed Extensions > Context Servers,
//!   where their tools can be called, their prompts filled in and their
//!   resources read, each into the document or a new tab.

use crate::app::App;
#[cfg(not(target_arch = "wasm32"))]
use crate::motion::UiExt as _;

#[derive(Default)]
pub struct ExtTools {
    #[cfg(not(target_arch = "wasm32"))]
    state: desktop::State,
}

#[cfg(target_arch = "wasm32")]
pub fn palette_frame(_app: &mut App, _ctx: &egui::Context) {}

#[cfg(target_arch = "wasm32")]
pub fn run_slash(_app: &mut App, _ctx: &egui::Context, _command: usize, _args: Vec<String>) {}

#[cfg(target_arch = "wasm32")]
pub fn frame(_app: &mut App, _ctx: &egui::Context) {}

#[cfg(target_arch = "wasm32")]
pub fn open_context_servers(_app: &mut App) {}

#[cfg(not(target_arch = "wasm32"))]
pub use desktop::{frame, open_context_servers, palette_frame, run_slash};

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use super::*;
    use crate::ext_host;
    use crate::palette::{SlashCompletion, SlashEntry};
    use egui::RichText;
    use nex_ext_host::mcp::{Item, McpClient};
    use nex_ext_host::{ExtensionInfo, LocalProject, SlashCommand};
    use serde_json::{json, Value};
    use std::path::PathBuf;
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::Arc;

    enum Done {
        Slash {
            tab: u64,
            name: String,
            result: Result<String, String>,
        },
        Completions {
            query: String,
            items: Vec<SlashCompletion>,
        },
        Started {
            id: String,
            result: Result<Running, String>,
        },
        Configured {
            id: String,
            result: Result<Option<nex_ext_host::ContextServerConfiguration>, String>,
        },
        Output {
            title: String,
            result: Result<String, String>,
        },
    }

    struct Running {
        client: Arc<McpClient>,
        name: String,
        tools: Vec<Item>,
        prompts: Vec<Item>,
        resources: Vec<Item>,
    }

    enum Phase {
        Stopped,
        Starting,
        Running(Running),
        Failed(String),
    }

    /// Where a context server comes from.
    #[derive(Clone)]
    enum Source {
        Extension(ExtensionInfo),
        /// `context_servers` of `extension-settings.json` with a command.
        Settings {
            program: String,
            args: Vec<String>,
            env: Vec<(String, String)>,
        },
    }

    struct Server {
        id: String,
        source: Source,
        phase: Phase,
        /// What the extension says about setting it up.
        configuration: Option<nex_ext_host::ContextServerConfiguration>,
        configuration_asked: bool,
    }

    #[derive(Clone, Copy, PartialEq, Eq, Default)]
    enum Kind {
        #[default]
        Tools,
        Prompts,
        Resources,
    }

    pub struct State {
        tx: Sender<Done>,
        rx: Receiver<Done>,
        /// The input completions were last asked for.
        asked: String,
        window_open: bool,
        servers: Vec<Server>,
        selected_server: Option<String>,
        kind: Kind,
        item: Option<String>,
        /// A tool's arguments (JSON).
        tool_args: String,
        /// A prompt's arguments.
        prompt_args: Vec<(String, String)>,
        output: String,
        output_title: String,
        busy: Option<String>,
    }

    impl Default for State {
        fn default() -> Self {
            let (tx, rx) = channel();
            State {
                tx,
                rx,
                asked: String::new(),
                window_open: false,
                servers: Vec::new(),
                selected_server: None,
                kind: Kind::Tools,
                item: None,
                tool_args: String::new(),
                prompt_args: Vec::new(),
                output: String::new(),
                output_title: String::new(),
                busy: None,
            }
        }
    }

    // ----- slash commands --------------------------------------------------

    /// The slash commands of the enabled extensions with Wasm code.
    fn slash_commands(app: &App) -> Vec<(SlashEntry, ExtensionInfo)> {
        app.extensions
            .store
            .extensions
            .iter()
            .filter(|e| e.enabled && e.manifest.has_wasm)
            .flat_map(|e| {
                let info = ext_host::info(e);
                e.manifest.slash_command_info.iter().map(move |c| {
                    (
                        SlashEntry {
                            name: c.name.clone(),
                            description: c.description.clone(),
                            requires_argument: c.requires_argument,
                            extension: e.manifest.name.clone(),
                        },
                        info.clone(),
                    )
                })
            })
            .collect()
    }

    fn command_of(e: &SlashEntry) -> SlashCommand {
        SlashCommand {
            name: e.name.clone(),
            description: e.description.clone(),
            tooltip_text: e.description.clone(),
            requires_argument: e.requires_argument,
        }
    }

    /// Keeps `/` mode's list current and asks for argument completions.
    pub fn palette_frame(app: &mut App, ctx: &egui::Context) {
        if app.palette.mode() != crate::palette::Mode::SlashCommands {
            return;
        }
        let commands = slash_commands(app);
        app.palette.slash = commands.iter().map(|(e, _)| e.clone()).collect();
        let query = app.palette.query.clone();
        if app.ext_tools.state.asked == query {
            return;
        }
        app.ext_tools.state.asked = query.clone();
        let Some((i, args)) = app.palette.slash_completion_request() else {
            return;
        };
        let Some((entry, info)) = commands.get(i).cloned() else {
            return;
        };
        let tx = app.ext_tools.state.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let items = ext_host::load(&info)
                .and_then(|ext| ext.complete_slash_command_argument(command_of(&entry), args))
                .map(|list| {
                    list.into_iter()
                        .map(|c| SlashCompletion {
                            label: c.label,
                            new_text: c.new_text,
                            run: c.run_command,
                        })
                        .collect()
                })
                .unwrap_or_default();
            let _ = tx.send(Done::Completions { query, items });
            ctx.request_repaint();
        });
    }

    /// Runs slash command `command` (an index into the palette's list) and
    /// inserts its output at the caret.
    pub fn run_slash(app: &mut App, ctx: &egui::Context, command: usize, args: Vec<String>) {
        let commands = slash_commands(app);
        let Some((entry, info)) = commands.get(command).cloned() else {
            return;
        };
        let tab = app.tab().id;
        let root = project_root(app);
        let tx = app.ext_tools.state.tx.clone();
        app.notify(ctx, format!("Running /{}…", entry.name));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = ext_host::load(&info).and_then(|ext| {
                ext.run_slash_command(
                    command_of(&entry),
                    args,
                    root.map(|r| ext_host::worktree(&r)),
                )
                .map(|out| out.text)
            });
            let _ = tx.send(Done::Slash {
                tab,
                name: entry.name,
                result,
            });
            ctx.request_repaint();
        });
    }

    /// The folder slash commands and context servers work in: the first
    /// Folder as Workspace root, or the current file's folder.
    fn project_root(app: &mut App) -> Option<PathBuf> {
        app.panels.folders.first().cloned().or_else(|| {
            app.doc()
                .path
                .as_ref()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        })
    }

    // ----- context servers -------------------------------------------------

    pub fn open_context_servers(app: &mut App) {
        app.ext_tools.state.window_open = true;
    }

    /// Context servers of enabled extensions and of the settings file.
    fn discover(app: &App) -> Vec<(String, Source)> {
        let mut out: Vec<(String, Source)> = Vec::new();
        for e in app.extensions.store.extensions.iter().filter(|e| e.enabled) {
            if !e.manifest.has_wasm {
                continue;
            }
            let info = ext_host::info(e);
            for id in &e.manifest.context_servers {
                out.push((id.clone(), Source::Extension(info.clone())));
            }
        }
        let settings: Value = std::fs::read_to_string(ext_host::settings_path())
            .ok()
            .and_then(|t| serde_json::from_str(&strip_comments(&t)).ok())
            .unwrap_or(Value::Null);
        if let Some(map) = settings["context_servers"].as_object() {
            for (id, v) in map {
                if out.iter().any(|(i, _)| i == id) {
                    continue;
                }
                let (program, args, env) = match &v["command"] {
                    Value::String(p) => (p.clone(), strings(&v["args"]), env_of(&v["env"])),
                    Value::Object(c) => (
                        c.get("path")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        strings(c.get("args").or(c.get("arguments")).unwrap_or(&Value::Null)),
                        env_of(c.get("env").unwrap_or(&Value::Null)),
                    ),
                    _ => continue,
                };
                if !program.is_empty() {
                    out.push((id.clone(), Source::Settings { program, args, env }));
                }
            }
        }
        out
    }

    fn strings(v: &Value) -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect()
    }

    fn env_of(v: &Value) -> Vec<(String, String)> {
        v.as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
            .collect()
    }

    /// `//` comments out, for the settings file.
    fn strip_comments(text: &str) -> String {
        let mut out = String::new();
        for line in text.lines() {
            let mut in_string = false;
            let mut prev = ' ';
            let mut cut = line.len();
            for (i, c) in line.char_indices() {
                if c == '"' && prev != '\\' {
                    in_string = !in_string;
                }
                if !in_string && c == '/' && prev == '/' {
                    cut = i - 1;
                    break;
                }
                prev = c;
            }
            out.push_str(&line[..cut]);
            out.push('\n');
        }
        // trailing commas
        let chars: Vec<char> = out.chars().collect();
        let mut r = String::with_capacity(out.len());
        for (i, &c) in chars.iter().enumerate() {
            if c == ',' {
                let next = chars[i + 1..].iter().find(|c| !c.is_whitespace());
                if matches!(next, Some('}') | Some(']')) {
                    continue;
                }
            }
            r.push(c);
        }
        r
    }

    fn sync_servers(app: &mut App) {
        let found = discover(app);
        let state = &mut app.ext_tools.state;
        state
            .servers
            .retain(|s| found.iter().any(|(id, _)| *id == s.id));
        for (id, source) in found {
            match state.servers.iter_mut().find(|s| s.id == id) {
                Some(s) => s.source = source,
                None => state.servers.push(Server {
                    id,
                    source,
                    phase: Phase::Stopped,
                    configuration: None,
                    configuration_asked: false,
                }),
            }
        }
    }

    fn start(state: &mut State, ctx: &egui::Context, id: &str, cwd: Option<PathBuf>) {
        let Some(server) = state.servers.iter_mut().find(|s| s.id == id) else {
            return;
        };
        server.phase = Phase::Starting;
        let (source, id, tx, ctx) = (
            server.source.clone(),
            id.to_string(),
            state.tx.clone(),
            ctx.clone(),
        );
        let project = cwd.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<Running, String> {
                let (program, args, env, dir) = match &source {
                    Source::Extension(info) => {
                        let ext = ext_host::load(info)?;
                        let cmd =
                            ext.context_server_command(&id, Arc::new(LocalProject(vec![])))?;
                        let program = ext_host::program(info, &cmd.command);
                        let named = program.to_string_lossy();
                        crate::ext_permissions::ask_run(info, &named, &cmd.args, &cmd.env, None)?;
                        (
                            program,
                            cmd.args,
                            cmd.env,
                            Some(ext_host::host().work_dir(&info.id)),
                        )
                    }
                    Source::Settings { program, args, env } => (
                        nex_lsp::install::which(program, None, "")
                            .unwrap_or_else(|| PathBuf::from(program)),
                        args.clone(),
                        env.clone(),
                        cwd,
                    ),
                };
                let mut named = Vec::new();
                if matches!(source, Source::Settings { .. }) {
                    named.extend(args.iter().cloned());
                    named.extend(env.iter().map(|(_, v)| v.clone()));
                }
                let needs = nex_fence::Needs {
                    write: project.into_iter().chain(dir.clone()).collect(),
                    named,
                    ..Default::default()
                };
                let cmd = nex_fence::command(nex_fence::Kind::Mcp, &id, &id, &program, &needs)?;
                let mut client = McpClient::start_with(cmd, &program, &args, &env, dir.as_deref())
                    .map_err(|e| e + crate::fence::hint(nex_fence::Kind::Mcp, &id))?;
                client.watch(&id, dir.as_deref());
                let tools = client.tools().unwrap_or_default();
                let prompts = client.prompts().unwrap_or_default();
                let resources = client.resources().unwrap_or_default();
                Ok(Running {
                    name: client.server_name(),
                    client: Arc::new(client),
                    tools,
                    prompts,
                    resources,
                })
            })();
            let _ = tx.send(Done::Started { id, result });
            ctx.request_repaint();
        });
    }

    fn ask_configuration(state: &mut State, ctx: &egui::Context, id: &str) {
        let Some(server) = state.servers.iter_mut().find(|s| s.id == id) else {
            return;
        };
        if server.configuration_asked {
            return;
        }
        server.configuration_asked = true;
        let Source::Extension(info) = server.source.clone() else {
            return;
        };
        let (id, tx, ctx) = (id.to_string(), state.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = ext_host::load(&info).and_then(|ext| {
                ext.context_server_configuration(&id, Arc::new(LocalProject(vec![])))
            });
            let _ = tx.send(Done::Configured { id, result });
            ctx.request_repaint();
        });
    }

    /// A skeleton of a tool's arguments from its input schema.
    fn skeleton(schema: &Value) -> String {
        let mut obj = serde_json::Map::new();
        if let Some(props) = schema["properties"].as_object() {
            for (k, p) in props {
                let v = match p["type"].as_str() {
                    Some("number") | Some("integer") => json!(0),
                    Some("boolean") => json!(false),
                    Some("array") => json!([]),
                    Some("object") => json!({}),
                    _ => json!(""),
                };
                obj.insert(k.clone(), p.get("default").cloned().unwrap_or(v));
            }
        }
        serde_json::to_string_pretty(&Value::Object(obj)).unwrap_or_else(|_| "{}".into())
    }

    fn poll(app: &mut App, ctx: &egui::Context) {
        while let Ok(done) = app.ext_tools.state.rx.try_recv() {
            match done {
                Done::Slash { tab, name, result } => match result {
                    Ok(text) => {
                        if let Some(i) = app.tabs.iter().position(|t| t.id == tab) {
                            app.activate(i);
                            app.doc().insert(&text);
                            app.tab().view.reveal_caret = true;
                        }
                    }
                    Err(e) => app.dialogs.message(format!("/{name}"), e),
                },
                Done::Completions { query, items } => {
                    app.palette.slash_completions = Some((query, items));
                }
                Done::Started { id, result } => {
                    let state = &mut app.ext_tools.state;
                    if let Some(s) = state.servers.iter_mut().find(|s| s.id == id) {
                        s.phase = match result {
                            Ok(r) => Phase::Running(r),
                            Err(e) => Phase::Failed(e),
                        };
                    }
                }
                Done::Configured { id, result } => {
                    if let Some(s) = app.ext_tools.state.servers.iter_mut().find(|s| s.id == id) {
                        s.configuration = result.ok().flatten();
                    }
                }
                Done::Output { title, result } => {
                    let state = &mut app.ext_tools.state;
                    state.busy = None;
                    state.output_title = title;
                    state.output = match result {
                        Ok(t) => t,
                        Err(e) => format!("Error: {e}"),
                    };
                }
            }
        }
        let _ = ctx;
    }

    pub fn frame(app: &mut App, ctx: &egui::Context) {
        poll(app, ctx);
        if !app.ext_tools.state.window_open {
            return;
        }
        sync_servers(app);
        let cwd = project_root(app);
        // Development hook: start a context server and pick its first tool.
        if let Ok(id) = std::env::var("NOTEPADEX_CONTEXT_SERVER") {
            let state = &mut app.ext_tools.state;
            let phase = state.servers.iter().find(|s| s.id == id).map(|s| &s.phase);
            match phase {
                Some(Phase::Stopped) => {
                    state.selected_server = Some(id.clone());
                    start(state, ctx, &id, cwd.clone());
                }
                Some(Phase::Running(r)) if state.item.is_none() => {
                    if let Some(t) = r.tools.first() {
                        state.item = Some(t.name.clone());
                        state.tool_args = skeleton(&t.detail);
                    }
                }
                _ => {}
            }
        }
        let mut open = true;
        let mut insert: Option<String> = None;
        let mut new_tab: Option<String> = None;
        let mut edit_settings = false;
        crate::os_window::simple(
            ctx,
            "context-servers",
            "Context Servers",
            620.0,
            &mut open,
            |ui| {
                let state = &mut app.ext_tools.state;
                ui.label(
                    RichText::new(
                        "Context servers (MCP) of extensions and of extension-settings.json. \
                         Start one to call its tools, fill in its prompts or read its resources.",
                    )
                    .small(),
                );
                ui.separator();
                if state.servers.is_empty() {
                    ui.label("No context servers. Install a Zed extension that provides one (Zed Extensions Manager > Browse, filter Context servers), or add one under \"context_servers\" in Extension Settings.");
                }
                let mut start_id = None;
                let mut stop_id = None;
                for s in &state.servers {
                    ui.horizontal(|ui| {
                        let selected = state.selected_server.as_deref() == Some(s.id.as_str());
                        if ui
                            .selectable_label(selected, RichText::new(&s.id).strong())
                            .clicked()
                        {
                            state.selected_server = Some(s.id.clone());
                            state.item = None;
                        }
                        let from = match &s.source {
                            Source::Extension(i) => i.name.clone(),
                            Source::Settings { .. } => "settings".into(),
                        };
                        ui.label(RichText::new(from).small().weak());
                        match &s.phase {
                            Phase::Stopped => {
                                if ui.button("Start").clicked() {
                                    start_id = Some(s.id.clone());
                                }
                            }
                            Phase::Starting => {
                                ui.busy();
                                ui.label("starting…");
                            }
                            Phase::Running(r) => {
                                ui.label(RichText::new(format!("running {}", r.name)).small());
                                if ui.button("Stop").clicked() {
                                    stop_id = Some(s.id.clone());
                                }
                            }
                            Phase::Failed(e) => {
                                if ui.button("Retry").clicked() {
                                    start_id = Some(s.id.clone());
                                }
                                ui.colored_label(
                                    ui.visuals().warn_fg_color,
                                    RichText::new(e).small(),
                                );
                            }
                        }
                    });
                }
                if let Some(id) = &stop_id {
                    if let Some(s) = state.servers.iter_mut().find(|s| &s.id == id) {
                        s.phase = Phase::Stopped;
                    }
                }
                if let Some(id) = &start_id {
                    state.selected_server = Some(id.clone());
                    start(state, ctx, id, cwd.clone());
                }
                let Some(sel) = state.selected_server.clone() else {
                    return;
                };
                ask_configuration(state, ctx, &sel);
                ui.separator();
                let Some(server) = state.servers.iter().find(|s| s.id == sel) else {
                    return;
                };
                if let Some(c) = &server.configuration {
                    egui::CollapsingHeader::new("Setting it up")
                        .default_open(!matches!(server.phase, Phase::Running(_)))
                        .show(ui, |ui| {
                            ui.label(&c.installation_instructions);
                            if !c.default_settings.trim().is_empty() {
                                ui.label(
                                    RichText::new("Settings to add under \"context_servers\":")
                                        .small(),
                                );
                                let mut text = c.default_settings.clone();
                                ui.add(
                                    egui::TextEdit::multiline(&mut text)
                                        .code_editor()
                                        .desired_rows(3)
                                        .desired_width(f32::INFINITY),
                                );
                            }
                            if ui.button("Edit Extension Settings").clicked() {
                                edit_settings = true;
                            }
                        });
                }
                let Phase::Running(running) = &server.phase else {
                    return;
                };
                let client = running.client.clone();
                let (tools, prompts, resources) = (
                    running.tools.clone(),
                    running.prompts.clone(),
                    running.resources.clone(),
                );
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut state.kind,
                        Kind::Tools,
                        format!("Tools ({})", tools.len()),
                    );
                    ui.selectable_value(
                        &mut state.kind,
                        Kind::Prompts,
                        format!("Prompts ({})", prompts.len()),
                    );
                    ui.selectable_value(
                        &mut state.kind,
                        Kind::Resources,
                        format!("Resources ({})", resources.len()),
                    );
                });
                let list = match state.kind {
                    Kind::Tools => &tools,
                    Kind::Prompts => &prompts,
                    Kind::Resources => &resources,
                };
                egui::ScrollArea::vertical()
                    .id_salt("mcp_items")
                    .max_height(140.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for item in list {
                            let on = state.item.as_deref() == Some(item.name.as_str());
                            let label = item.title.clone().unwrap_or_else(|| item.name.clone());
                            let r = ui.selectable_label(on, label);
                            let r = match &item.description {
                                Some(d) => r.on_hover_text(d),
                                None => r,
                            };
                            if r.clicked() {
                                state.item = Some(item.name.clone());
                                state.tool_args = skeleton(&item.detail);
                                state.prompt_args = item
                                    .detail
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|a| {
                                        Some((a["name"].as_str()?.to_string(), String::new()))
                                    })
                                    .collect();
                            }
                        }
                    });
                let Some(item) = list
                    .iter()
                    .find(|i| Some(&i.name) == state.item.as_ref())
                    .cloned()
                else {
                    return;
                };
                ui.separator();
                if let Some(d) = &item.description {
                    ui.label(RichText::new(d).small());
                }
                let run = match state.kind {
                    Kind::Tools => {
                        ui.label("Arguments (JSON):");
                        ui.add(
                            egui::TextEdit::multiline(&mut state.tool_args)
                                .code_editor()
                                .desired_rows(4)
                                .desired_width(f32::INFINITY),
                        );
                        ui.add_enabled(state.busy.is_none(), egui::Button::new("Call Tool"))
                            .clicked()
                    }
                    Kind::Prompts => {
                        for (name, value) in &mut state.prompt_args {
                            ui.horizontal(|ui| {
                                ui.label(name.as_str());
                                ui.text_edit_singleline(value);
                            });
                        }
                        ui.add_enabled(state.busy.is_none(), egui::Button::new("Get Prompt"))
                            .clicked()
                    }
                    Kind::Resources => {
                        ui.label(
                            RichText::new(item.detail["uri"].as_str().unwrap_or(""))
                                .small()
                                .monospace(),
                        );
                        ui.add_enabled(state.busy.is_none(), egui::Button::new("Read Resource"))
                            .clicked()
                    }
                };
                if run {
                    let kind = state.kind;
                    let args = match kind {
                        Kind::Tools => serde_json::from_str::<Value>(&state.tool_args),
                        _ => Ok(Value::Object(
                            state
                                .prompt_args
                                .iter()
                                .filter(|(_, v)| !v.is_empty())
                                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                                .collect(),
                        )),
                    };
                    match args {
                        Err(e) => {
                            state.output_title = item.name.clone();
                            state.output = format!("The arguments are not valid JSON: {e}");
                        }
                        Ok(args) => {
                            state.busy = Some(item.name.clone());
                            let (tx, ctx) = (state.tx.clone(), ctx.clone());
                            std::thread::spawn(move || {
                                let result = match kind {
                                    Kind::Tools => client.call_tool(&item.name, args),
                                    Kind::Prompts => client.get_prompt(&item.name, args),
                                    Kind::Resources => client.read_resource(
                                        item.detail["uri"].as_str().unwrap_or_default(),
                                    ),
                                };
                                let _ = tx.send(Done::Output {
                                    title: item.name.clone(),
                                    result,
                                });
                                ctx.request_repaint();
                            });
                        }
                    }
                }
                if let Some(b) = &state.busy {
                    ui.horizontal(|ui| {
                        ui.busy();
                        ui.label(format!("{b}…"));
                    });
                }
                if !state.output.is_empty() {
                    ui.separator();
                    ui.label(RichText::new(&state.output_title).strong());
                    egui::ScrollArea::vertical()
                        .id_salt("mcp_output")
                        .max_height(200.0)
                        .show(ui, |ui| {
                            let mut text = state.output.clone();
                            ui.add(
                                egui::TextEdit::multiline(&mut text)
                                    .code_editor()
                                    .desired_width(f32::INFINITY),
                            );
                        });
                    ui.horizontal(|ui| {
                        if ui.button("Insert at Caret").clicked() {
                            insert = Some(state.output.clone());
                        }
                        if ui.button("Open in New Tab").clicked() {
                            new_tab = Some(state.output.clone());
                        }
                    });
                }
            },
        );
        app.ext_tools.state.window_open = open;
        if let Some(text) = insert {
            app.doc().insert(&text);
            app.tab().view.reveal_caret = true;
        }
        if let Some(text) = new_tab {
            app.new_document();
            app.doc().insert(&text);
        }
        if edit_settings {
            crate::extensions::open_settings(app);
        }
    }
}
