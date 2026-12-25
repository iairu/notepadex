//! A Model Context Protocol (MCP) server, so that Claude (Claude Code,
//! Claude Desktop) and other AI assistants can work with the documents
//! open in NotepadEX: list, read and search them, see the selection, open
//! files and, when allowed, edit, save and run menu commands.
//!
//! It is off by default. Preferences > MCP Server turns it on; it then
//! listens on `http://127.0.0.1:<port>/mcp` (the Streamable HTTP
//! transport, JSON responses), for this computer only. For clients that
//! start their servers as programs (Claude Desktop), `notepadex
//! --mcp-stdio` is a bridge between standard input and output and that
//! address ([`bridge`]).
//!
//! Whoever connects must send the server's key ([`key`]), which the setups
//! copied from Preferences have in them.
//!
//! The server runs on threads of its own; a tool call is handed to the
//! window, which runs it between two frames ([`frame`]), so tools see and
//! change the documents exactly as the user does.

use crate::dialog::DialogState;

/// The Preferences page.
pub const PAGE: &str = "MCP Server";
pub const ENABLE: &str = "IDC_CHECK_MCP_ENABLE";
pub const PORT: &str = "IDC_MCP_PORT_EDIT";
pub const ALLOW_EDIT: &str = "IDC_CHECK_MCP_ALLOWEDIT";
const STATUS: &str = "IDC_MCP_STATUS_STATIC";
const CLAUDE_CODE: &str = "IDC_MCP_CLAUDECODE_EDIT";
const COPY_CODE: &str = "IDC_MCP_COPY_CODE_BUTTON";
const NEW_KEY: &str = "IDC_MCP_NEW_KEY_BUTTON";
const COPY_DESKTOP: &str = "IDC_MCP_COPY_DESKTOP_BUTTON";

/// The texts of the page that the program writes (not settings).
pub const COMPUTED: [&str; 2] = [STATUS, CLAUDE_CODE];

pub const DEFAULT_PORT: u16 = 39217;

/// The name the server has in the clients' configuration.
pub const SERVER_NAME: &str = "notepadex";

#[cfg(not(target_arch = "wasm32"))]
pub mod bridge;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod http;
#[cfg(not(target_arch = "wasm32"))]
pub mod key;
#[cfg(not(target_arch = "wasm32"))]
mod protocol;
// (the web app has no server, but its agent uses the tools)
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod tools;

/// The settings of the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub port: u16,
    pub allow_edit: bool,
}

pub fn settings(page: &DialogState) -> Settings {
    Settings {
        enabled: page.checked(ENABLE),
        port: crate::prefs::number(page, PORT, DEFAULT_PORT as i64, 1024, 65535) as u16,
        allow_edit: page.checked(ALLOW_EDIT),
    }
}

/// The page's defaults: off, the default port, changes allowed once on.
pub fn defaults(title: &str, d: &mut DialogState) {
    if title == PAGE {
        d.set_text(PORT, DEFAULT_PORT.to_string());
        d.set_checked(ALLOW_EDIT, true);
    }
}

/// The address clients connect to.
pub fn url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

/// The command that adds the server to Claude Code.
pub fn claude_code_command(port: u16, key: &str) -> String {
    format!(
        "claude mcp add --transport http {SERVER_NAME} {} --header \"Authorization: Bearer {key}\"",
        url(port)
    )
}

/// The server entry for `claude_desktop_config.json`: NotepadEX started
/// as the stdio bridge.
pub fn claude_desktop_config(program: &str, key: &str) -> String {
    let config = serde_json::json!({
        "mcpServers": {
            SERVER_NAME: {
                "command": program,
                "args": ["--mcp-stdio"],
                "env": { "NOTEPADEX_MCP_KEY": key },
            }
        }
    });
    serde_json::to_string_pretty(&config).unwrap_or_default()
}

/// What the server is doing, for the page.
static STATE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

#[cfg(not(target_arch = "wasm32"))]
fn set_state(text: String) {
    if let Ok(mut s) = STATE.lock() {
        *s = text;
    }
}

#[cfg(not(target_arch = "wasm32"))]
const LOCKED: &str = "NotepadEX is locked. The user has to unlock it with the master password.";

/// A program without the key was refused.
#[cfg(not(target_arch = "wasm32"))]
static REFUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn state() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(problem) = key::problem() {
        return problem;
    }
    STATE.lock().map(|s| s.clone()).unwrap_or_default()
}

/// Before each frame of the page: greys out what is off and writes the
/// status and the Claude Code command.
pub fn sync_page(d: &mut DialogState) {
    let s = settings(d);
    let web = cfg!(target_arch = "wasm32");
    crate::prefs::grey(d, ENABLE, web);
    for id in [PORT, "IDC_MCP_PORT_STATIC", ALLOW_EDIT] {
        crate::prefs::grey(d, id, web || !s.enabled);
    }
    for id in [COPY_CODE, COPY_DESKTOP, NEW_KEY, CLAUDE_CODE] {
        crate::prefs::grey(d, id, web);
    }
    let status = if web {
        crate::native_lang::ui("The MCP server is part of the desktop app; the web app has none.")
            .into_owned()
    } else if !s.enabled {
        crate::native_lang::ui("Off. Nothing listens; AI assistants cannot reach NotepadEX.")
            .into_owned()
    } else {
        state()
    };
    d.set_text(STATUS, status);
    // the copied command has the key; it is not for everybody who sees the page
    d.set_text(CLAUDE_CODE, claude_code_command(s.port, "<key>"));
}

/// What a client gets that calls the tool `name`.
#[cfg(test)]
pub fn ask(app: &mut crate::app::App, ctx: &egui::Context, name: &str) -> Result<String, String> {
    let (send, calls) = std::sync::mpsc::channel();
    let (reply, answer) = std::sync::mpsc::channel();
    let call = protocol::Call {
        name: name.into(),
        args: serde_json::json!({}),
        reply,
    };
    send.send(call).unwrap();
    app.mcp.calls = Some(calls);
    frame(app, ctx);
    app.mcp.calls = None;
    answer.try_recv().unwrap()
}

/// The page's buttons.
pub fn page_events(
    app: &mut crate::app::App,
    ctx: &egui::Context,
    events: &crate::dialog::DialogEvents,
) {
    let s = settings(app.dialogs.preference_page(PAGE));
    match events.clicked.as_deref() {
        Some(COPY_CODE) => {
            if let Some(key) = key_for_setup(app, ctx) {
                ctx.copy_text(claude_code_command(s.port, &key));
                app.notify(ctx, "Claude Code command copied, with the key in it");
            }
        }
        Some(COPY_DESKTOP) => {
            let program = crate::appimage::program()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "notepadex".to_string());
            if let Some(key) = key_for_setup(app, ctx) {
                ctx.copy_text(claude_desktop_config(&program, &key));
                app.notify(
                    ctx,
                    "Claude Desktop configuration copied, with the key in it",
                );
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        Some(NEW_KEY) => match key::renew() {
            Ok(_) => app.notify(
                ctx,
                "New key made. Assistants need their setup copied again: the old key is refused",
            ),
            Err(e) => app.notify(ctx, e),
        },
        _ => {}
    }
}

/// The server's key, to be copied into the setup of an assistant. The user
/// is told when there is none.
pub fn key_for_setup(app: &mut crate::app::App, ctx: &egui::Context) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    match key::get() {
        Ok(key) => return Some(key),
        Err(e) => app.notify(ctx, e),
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx);
    None
}

/// The server of this window, when it runs.
#[derive(Default)]
pub struct Mcp {
    #[cfg(not(target_arch = "wasm32"))]
    server: Option<http::Server>,
    #[cfg(not(target_arch = "wasm32"))]
    calls: Option<std::sync::mpsc::Receiver<protocol::Call>>,
    /// The port it listens on.
    #[cfg(not(target_arch = "wasm32"))]
    running: Option<u16>,
    /// A port it could not listen on, and when it last tried.
    #[cfg(not(target_arch = "wasm32"))]
    failed: Option<(u16, std::time::Instant)>,
    /// The user was told about a program without the key.
    #[cfg(not(target_arch = "wasm32"))]
    told: bool,
}

/// Every frame: starts or stops the server as the page says, and runs
/// the tool calls that came in.
#[cfg(not(target_arch = "wasm32"))]
pub fn frame(app: &mut crate::app::App, ctx: &egui::Context) {
    let s = settings(app.dialogs.preference_page(PAGE));
    let want = s.enabled.then_some(s.port);
    if app.mcp.running != want {
        app.mcp.server = None;
        app.mcp.calls = None;
        app.mcp.running = None;
        if let Some(port) = want {
            start(app, ctx, port);
        }
    }
    if !app.mcp.told && REFUSED.load(std::sync::atomic::Ordering::Relaxed) {
        app.mcp.told = true;
        app.notify(
            ctx,
            "A program without the key was refused by the MCP server. If it was your AI assistant, copy its setup again: Preferences > MCP Server",
        );
    }
    let calls: Vec<protocol::Call> = match &app.mcp.calls {
        Some(rx) => rx.try_iter().collect(),
        None => return,
    };
    for call in calls {
        if app.is_locked() {
            let _ = call.reply.send(Err(LOCKED.into()));
            continue;
        }
        let result = crate::agent::hide::revealed(app, &call.name, &call.args).and_then(|args| {
            let by = crate::agent::hide::Caller::Mcp {
                allow_edit: s.allow_edit,
            };
            tools::call(app, ctx, &call.name, &args, by)
        });
        let _ = call.reply.send(result);
    }
}

#[cfg(target_arch = "wasm32")]
pub fn frame(_app: &mut crate::app::App, _ctx: &egui::Context) {}

#[cfg(not(target_arch = "wasm32"))]
impl Mcp {
    /// The program ends: another window may have the port.
    pub fn stop(&mut self) {
        self.server = None;
        self.calls = None;
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn start(app: &mut crate::app::App, ctx: &egui::Context, port: u16) {
    // another window (or program) has the port: try again now and then
    if let Some((p, when)) = app.mcp.failed {
        if p == port && when.elapsed() < std::time::Duration::from_secs(5) {
            ctx.request_repaint_after(std::time::Duration::from_secs(5));
            return;
        }
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let repaint = ctx.clone();
    let wake = std::sync::Arc::new(move || repaint.request_repaint());
    match http::Server::start(port, tx, wake) {
        Ok(server) => {
            app.mcp.server = Some(server);
            app.mcp.calls = Some(rx);
            app.mcp.running = Some(port);
            app.mcp.failed = None;
            set_state(format!(
                "Running at {}. Only programs on this computer that have the key can connect.",
                url(port)
            ));
        }
        Err(e) => {
            app.mcp.failed = Some((port, std::time::Instant::now()));
            set_state(format!(
                "Cannot listen on port {port}: {e}. Another NotepadEX window or program may be using it; choose another port."
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_by_default_with_the_default_port() {
        let mut d = DialogState::default();
        defaults(PAGE, &mut d);
        let s = settings(&d);
        assert!(!s.enabled);
        assert_eq!(s.port, DEFAULT_PORT);
        assert!(s.allow_edit);
    }

    #[test]
    fn port_is_kept_in_range() {
        let mut d = DialogState::default();
        d.set_text(PORT, "80");
        assert_eq!(settings(&d).port, 1024);
        d.set_text(PORT, "nope");
        assert_eq!(settings(&d).port, DEFAULT_PORT);
    }

    #[test]
    fn claude_desktop_config_runs_the_bridge() {
        let v: serde_json::Value =
            serde_json::from_str(&claude_desktop_config(r"C:\NotepadEX\notepadex.exe", "k3y"))
                .unwrap();
        let server = &v["mcpServers"][SERVER_NAME];
        assert_eq!(server["command"], r"C:\NotepadEX\notepadex.exe");
        assert_eq!(server["args"][0], "--mcp-stdio");
        assert_eq!(server["env"][key::VARIABLE], "k3y");
    }

    #[test]
    fn page_template_exists() {
        let dlg = crate::resources::dialog("IDD_PREFERENCE_SUB_MCP");
        for id in [
            ENABLE,
            PORT,
            ALLOW_EDIT,
            STATUS,
            CLAUDE_CODE,
            COPY_CODE,
            COPY_DESKTOP,
            NEW_KEY,
        ] {
            assert!(
                dlg.controls.iter().any(|c| c.id_name == id),
                "{id} is missing"
            );
        }
    }
}
