//! Preferences > Integrations: the services NotepadEX connects to, on one
//! page.
//!
//! * AI assistants, through the MCP server (see mcp/mod.rs): its state, a
//!   way to its own page, and the setup of each client that speaks MCP
//!   (Claude Code, Claude Desktop, Cursor, VS Code, Windsurf, Zed, Codex,
//!   Gemini CLI), ready to copy.
//! * GitHub Gist: Tools > Integrations > Share as GitHub Gist publishes
//!   the selection (or the document) and copies the gist's address.
//! * Chat webhooks (Slack, Discord, Mattermost, Google Chat, or any URL
//!   that takes JSON): Tools > Integrations > Send to Chat Webhook posts
//!   the selection (or the document) there.
//! * Extension downloads: an optional GitHub token for the releases that
//!   extensions look up, because GitHub answers more requests with one.
//! * Google Chrome: the program that View > View Current File in > Chrome
//!   starts, when it is not where Chrome usually is.
//! * Cloud Sync: the state of Dropbox, Google Drive or OneDrive sync, and a
//!   way to its window.
//!
//! Requests run on threads of their own; their answers come back to the
//! window between two frames ([`frame`]). The web app has no MCP server,
//! and browsers do not let a page post to webhooks or to the GitHub API
//! with a token it keeps: those controls are greyed out there.

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};
use crate::leaks::Act;

/// The Preferences page.
pub const PAGE: &str = "Integrations";

const MCP_STATUS: &str = "IDC_INTEG_MCP_STATUS";
const MCP_SETTINGS: &str = "IDC_INTEG_MCP_SETTINGS_BUTTON";
const CLIENT: &str = "IDC_INTEG_CLIENT_COMBO";
const CLIENT_COPY: &str = "IDC_INTEG_CLIENT_COPY_BUTTON";
const CLIENT_HINT: &str = "IDC_INTEG_CLIENT_HINT";
pub const GIST_TOKEN: &str = "IDC_INTEG_GIST_TOKEN_EDIT";
const GIST_NEW_TOKEN: &str = "IDC_INTEG_GIST_NEWTOKEN_BUTTON";
pub const GIST_PUBLIC: &str = "IDC_CHECK_INTEG_GIST_PUBLIC";
pub const HOOK_SERVICE: &str = "IDC_INTEG_HOOK_COMBO";
pub const HOOK_URL: &str = "IDC_INTEG_HOOK_URL_EDIT";
/// The token for the releases extensions look up, not the gists' one: this
/// one needs no permission at all.
pub const API_TOKEN: &str = "IDC_INTEG_API_TOKEN_EDIT";
const API_NEW_TOKEN: &str = "IDC_INTEG_API_NEWTOKEN_BUTTON";
pub const CHROME: &str = "IDC_INTEG_CHROME_PATH_EDIT";
const CHROME_BROWSE: &str = "IDC_INTEG_CHROME_BROWSE_BUTTON";
const HOOK_TEST: &str = "IDC_INTEG_HOOK_TEST_BUTTON";
const DROPBOX_STATUS: &str = "IDC_INTEG_DROPBOX_STATUS";
const DROPBOX_OPEN: &str = "IDC_INTEG_DROPBOX_BUTTON";
const STATUS: &str = "IDC_INTEG_STATUS";

/// The texts of the page that the program writes (not settings).
pub const COMPUTED: [&str; 4] = [MCP_STATUS, CLIENT_HINT, DROPBOX_STATUS, STATUS];

/// Tools > Integrations: the commands.
pub const CMD_GIST: i32 = crate::resources::IDM_TOOL_INTEG_GIST;
pub const CMD_WEBHOOK: i32 = crate::resources::IDM_TOOL_INTEG_WEBHOOK;
pub const CMD_SETTINGS: i32 = crate::resources::IDM_TOOL_INTEG_SETTINGS;

/// Where a GitHub token for gists is made: only the "gist" scope.
pub const NEW_TOKEN_URL: &str =
    "https://github.com/settings/tokens/new?scopes=gist&description=NotepadEX";

/// Where a token without any permission is made.
const NEW_API_TOKEN_URL: &str =
    "https://github.com/settings/tokens/new?description=NotepadEX%20extensions";

// ----- AI assistants (MCP) -------------------------------------------------

/// The clients that speak MCP, in the order of the drop-down list.
pub const CLIENTS: [&str; 8] = [
    "Claude Code",
    "Claude Desktop",
    "Cursor",
    "VS Code (GitHub Copilot)",
    "Windsurf",
    "Zed",
    "OpenAI Codex CLI",
    "Gemini CLI",
];

fn pretty(v: serde_json::Value) -> String {
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

/// What to copy for client `i`, and where it goes. `program` is this
/// executable (for the clients that start NotepadEX as a stdio bridge), `key`
/// the server's key.
pub fn client_setup(i: usize, port: u16, program: &str, key: &str) -> (String, &'static str) {
    use crate::mcp::SERVER_NAME as NAME;
    let url = crate::mcp::url(port);
    let bearer = format!("Bearer {key}");
    let headers = serde_json::json!({ "Authorization": bearer });
    match i {
        0 => (
            crate::mcp::claude_code_command(port, key),
            "Run the copied command in a terminal.",
        ),
        1 => (
            crate::mcp::claude_desktop_config(program, key),
            "Settings > Developer > Edit Config: add it to claude_desktop_config.json.",
        ),
        2 => (
            pretty(
                serde_json::json!({ "mcpServers": { NAME: { "url": url, "headers": headers } } }),
            ),
            "Add it to ~/.cursor/mcp.json.",
        ),
        // not .vscode/mcp.json, which goes into the project's repository
        3 => (
            pretty(serde_json::json!({
                "servers": { NAME: { "type": "http", "url": url, "headers": headers } }
            })),
            "Run MCP: Open User Configuration and add it there.",
        ),
        4 => (
            pretty(serde_json::json!({
                "mcpServers": { NAME: { "serverUrl": url, "headers": headers } }
            })),
            "Add it to ~/.codeium/windsurf/mcp_config.json.",
        ),
        5 => (
            pretty(serde_json::json!({
                "context_servers": { NAME: { "url": url, "headers": headers } }
            })),
            "Add it to Zed's settings.json (zed: open settings).",
        ),
        // `codex mcp add` takes a key only from an environment variable
        6 => (
            format!(
                "[mcp_servers.{NAME}]\nurl = \"{url}\"\nhttp_headers = {{ \"Authorization\" = \"{bearer}\" }}\n"
            ),
            "Add it to ~/.codex/config.toml.",
        ),
        _ => (
            pretty(serde_json::json!({
                "mcpServers": { NAME: { "httpUrl": url, "headers": headers } }
            })),
            "Add it to ~/.gemini/settings.json.",
        ),
    }
}

// ----- chat webhooks -------------------------------------------------------

/// The services of the webhook drop-down list.
pub const HOOK_SERVICES: [&str; 5] = [
    "Slack",
    "Discord",
    "Mattermost",
    "Google Chat",
    "Other (JSON)",
];

/// The JSON a webhook of service `i` takes for document `name`'s `text`.
/// Chat services get the text as a code block, cut to what one message
/// may hold.
pub fn webhook_body(service: usize, name: &str, text: &str) -> serde_json::Value {
    // characters a message may hold, with room for the name and fences
    let limit = match service {
        0 => 39_000,
        1 => 1_900,
        2 => 16_000,
        3 => 30_000,
        _ => usize::MAX,
    };
    let text = if text.chars().count() > limit {
        let cut: String = text.chars().take(limit).collect();
        format!("{cut}\n… (cut)")
    } else {
        text.to_string()
    };
    let message = |bold: &str| format!("{bold}{name}{bold}\n```\n{text}\n```");
    match service {
        0 => serde_json::json!({ "text": message("*") }),
        1 => serde_json::json!({ "content": message("**") }),
        2 => serde_json::json!({ "text": message("**") }),
        3 => serde_json::json!({ "text": message("*") }),
        _ => serde_json::json!({ "source": "NotepadEX", "name": name, "text": text }),
    }
}

// ----- GitHub Gist ---------------------------------------------------------

/// The body of `POST /gists` for document `name`.
pub fn gist_body(name: &str, text: &str, public: bool) -> serde_json::Value {
    let name = match name.trim() {
        "" => "untitled.txt",
        n => n,
    };
    let mut files = serde_json::Map::new();
    files.insert(name.to_string(), serde_json::json!({ "content": text }));
    serde_json::json!({
        "description": format!("{name}, shared from NotepadEX"),
        "public": public,
        "files": files,
    })
}

// ----- the page ------------------------------------------------------------

/// The page's defaults: the first client and service, secret gists.
pub fn defaults(title: &str, d: &mut DialogState) {
    if title == PAGE {
        d.set_items(CLIENT, &CLIENTS);
        d.set_items(HOOK_SERVICE, &HOOK_SERVICES);
        d.set_text(STATUS, USAGE);
    }
}

const USAGE: &str =
    "Tools > Integrations shares the selection, or the whole document when nothing is selected.";

/// The last thing an integration said, for the page.
static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn set_last(text: &str) {
    if let Ok(mut s) = LAST.lock() {
        *s = text.to_string();
    }
}

fn last() -> String {
    LAST.lock().map(|s| s.clone()).unwrap_or_default()
}

/// Before each frame of the page: greys out what the web app cannot do
/// and writes where the client's setup goes.
pub fn sync_page(d: &mut DialogState) {
    let web = cfg!(target_arch = "wasm32");
    // lists of an older configuration
    d.set_items(CLIENT, &CLIENTS);
    d.set_items(HOOK_SERVICE, &HOOK_SERVICES);
    for id in [
        MCP_SETTINGS,
        CLIENT,
        CLIENT_COPY,
        GIST_TOKEN,
        GIST_PUBLIC,
        HOOK_SERVICE,
        HOOK_URL,
        HOOK_TEST,
        "IDC_INTEG_CLIENT_STATIC",
        "IDC_INTEG_GIST_TOKEN_STATIC",
        "IDC_INTEG_HOOK_SERVICE_STATIC",
        "IDC_INTEG_HOOK_URL_STATIC",
        API_TOKEN,
        "IDC_INTEG_API_TOKEN_STATIC",
        CHROME,
        CHROME_BROWSE,
        "IDC_INTEG_CHROME_STATIC",
    ] {
        crate::prefs::grey(d, id, web);
    }
    let hint = if web {
        crate::native_lang::ui("Part of the desktop app.")
    } else {
        crate::native_lang::ui(client_setup(crate::prefs::choice(d, CLIENT), 0, "", "").1)
    };
    d.set_text(CLIENT_HINT, hint);
    let status = match last() {
        s if s.is_empty() => crate::native_lang::ui(USAGE).into_owned(),
        s => s,
    };
    d.set_text(STATUS, status);
}

/// Every frame while Preferences are open: the state of the MCP server
/// and of Cloud Sync, which live outside the page.
fn sync_states(app: &mut App) {
    if !app.dialogs.preferences_open {
        return;
    }
    let mcp = crate::mcp::settings(app.dialogs.preference_page(crate::mcp::PAGE));
    let mcp_text = if cfg!(target_arch = "wasm32") {
        crate::native_lang::ui("Claude (MCP server): part of the desktop app.").into_owned()
    } else if mcp.enabled {
        crate::native_lang::ui("Claude (MCP server): on, at {}").replacen(
            "{}",
            &crate::mcp::url(mcp.port),
            1,
        )
    } else {
        crate::native_lang::ui("Claude (MCP server): off. Turn it on to connect assistants.")
            .into_owned()
    };
    let dropbox = match app.cloud.linked_provider() {
        Some(_) if app.cloud.is_paused() => {
            crate::native_lang::ui("Cloud Sync: linked, and paused on this device.")
        }
        Some(nex_sync::Provider::Dropbox) => crate::native_lang::ui(
            "Dropbox Sync: linked. The open documents sync to Apps/NotepadEX.",
        ),
        Some(nex_sync::Provider::GoogleDrive) => crate::native_lang::ui(
            "Cloud Sync: linked to Google Drive. The open documents sync to its app folder.",
        ),
        Some(nex_sync::Provider::OneDrive) => crate::native_lang::ui(
            "Cloud Sync: linked to OneDrive. The open documents sync to Apps/NotepadEX.",
        ),
        None => crate::native_lang::ui("Cloud Sync: not linked."),
    };
    let page = app.dialogs.preference_page_mut(PAGE);
    page.set_text(MCP_STATUS, mcp_text);
    page.set_text(DROPBOX_STATUS, dropbox);
}

/// The page's buttons.
pub fn page_events(app: &mut App, ctx: &egui::Context, events: &DialogEvents) {
    match events.clicked.as_deref() {
        Some(MCP_SETTINGS) => open_page(app, ctx, crate::mcp::PAGE),
        Some(CLIENT_COPY) => {
            let i = crate::prefs::choice(app.dialogs.preference_page(PAGE), CLIENT);
            let mcp = crate::mcp::settings(app.dialogs.preference_page(crate::mcp::PAGE));
            let program = crate::appimage::program()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "notepadex".to_string());
            let Some(key) = crate::mcp::key_for_setup(app, ctx) else {
                return;
            };
            let (text, _) = client_setup(i, mcp.port, &program, &key);
            ctx.copy_text(text);
            let name = CLIENTS.get(i).copied().unwrap_or_default();
            let note = if mcp.enabled {
                crate::said!("{name} setup copied")
            } else {
                format!("{name} setup copied. Turn on the MCP server (Preferences > MCP Server) before connecting.")
            };
            set_last(&note);
            app.notify(ctx, note);
        }
        Some(GIST_NEW_TOKEN) => {
            if let Err(e) = crate::platform::open_url(ctx, NEW_TOKEN_URL) {
                app.notify(ctx, format!("{NEW_TOKEN_URL}: {e}"));
            }
        }
        Some(API_NEW_TOKEN) => {
            if let Err(e) = crate::platform::open_url(ctx, NEW_API_TOKEN_URL) {
                app.notify(ctx, format!("{NEW_API_TOKEN_URL}: {e}"));
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        Some(CHROME_BROWSE) => {
            if let Some(file) = rfd::FileDialog::new().pick_file() {
                let page = app.dialogs.preference_page_mut(PAGE);
                page.set_text(CHROME, file.display().to_string());
            }
        }
        Some(HOOK_TEST) => send_webhook(
            app,
            ctx,
            "NotepadEX".to_string(),
            "This is a test message from NotepadEX.".to_string(),
        ),
        Some(DROPBOX_OPEN) => {
            app.dialogs.preferences_open = false;
            app.cloud.window_open = true;
        }
        _ => {}
    }
}

/// Opens Preferences on page `title`.
fn open_page(app: &mut App, ctx: &egui::Context, title: &str) {
    if let Some(i) = crate::dialogs::PREFERENCE_PAGES
        .iter()
        .position(|(t, _)| *t == title)
    {
        let now = ctx.input(|i| i.time);
        app.dialogs.open_preference(i, None, now);
    }
}

// ----- the commands --------------------------------------------------------

/// Tools > Integrations: runs command `id` when it is one of them.
pub fn run(app: &mut App, ctx: &egui::Context, id: i32) -> bool {
    match id {
        CMD_SETTINGS => open_page(app, ctx, PAGE),
        CMD_GIST => {
            let (name, text) = shared_text(app);
            let found = crate::leaks::describe(&text);
            if found.is_empty() || cfg!(target_arch = "wasm32") {
                share_gist(app, ctx, name, text);
            } else {
                crate::leaks::ask(app, name.clone(), found, Act::Gist { name, text });
            }
        }
        CMD_WEBHOOK => {
            let (name, text) = shared_text(app);
            let found = crate::leaks::describe(&text);
            if found.is_empty() || cfg!(target_arch = "wasm32") {
                send_webhook(app, ctx, name, text);
            } else {
                crate::leaks::ask(app, name.clone(), found, Act::Webhook { name, text });
            }
        }
        _ => return false,
    }
    true
}

/// The document's name and what is shared of it: the selection (every
/// selection, one per line, when there are several), else all the text.
fn shared_text(app: &mut App) -> (String, String) {
    let tab = app.tab();
    let name = tab.name();
    let doc = &tab.doc;
    let selected = if doc.has_multiple() {
        doc.selections_in_order()
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| doc.slice(s.start(), s.end()))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        doc.selected_text()
    };
    let text = if selected.is_empty() {
        doc.text()
    } else {
        selected
    };
    (name, text)
}

/// What a request came back with.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct Outcome {
    message: String,
    /// Copied to the clipboard (a gist's address).
    copy: Option<String>,
}

/// The requests that are on their way.
#[derive(Default)]
pub struct Integrations {
    #[cfg(not(target_arch = "wasm32"))]
    pending: Vec<std::sync::mpsc::Receiver<Outcome>>,
    /// The page's passwords as they are stored, in the order of
    /// [`PASSWORDS`], and since when the page has others.
    stored: [String; PASSWORDS.len()],
    changed_since: Option<f64>,
}

// ----- the passwords of the page -------------------------------------------

/// The fields whose text is kept as a password, and its name in
/// [`crate::passwords`]. Who has a webhook's address can post to it. The
/// program of Chrome is this computer's alone, and nobody else's to change.
pub const PASSWORDS: [(&str, &str); 4] = [
    (GIST_TOKEN, "gist-token"),
    (HOOK_URL, "chat-webhook"),
    (API_TOKEN, "github-api-token"),
    (CHROME, "chrome-program"),
];

/// Seconds without another change before a typed password is stored.
const STORE_DELAY: f64 = 1.0;

/// Whether control `id` holds a password: it is not in `config.xml`.
pub fn is_password(id: &str) -> bool {
    PASSWORDS.iter().any(|(field, _)| *field == id)
}

/// Start of the program, after `config.xml`: puts the stored passwords on the
/// page. Those that an earlier version left in `config.xml` move out of it.
pub fn read_passwords(app: &mut App) {
    use crate::passwords::Kept;
    if cfg!(target_arch = "wasm32") {
        return;
    }
    let mut moved = Vec::new();
    for (i, (field, name)) in PASSWORDS.into_iter().enumerate() {
        let page = app.dialogs.preference_page_mut(PAGE);
        let old = page.text(field).trim().to_string();
        let safe = match crate::passwords::read(name) {
            Kept::Is(p) => {
                page.set_text(field, p);
                true
            }
            Kept::Nothing => !old.is_empty() && crate::passwords::put(name, &old),
            Kept::Locked => {
                if old.is_empty() {
                    set_last(&format!(
                        "A saved token or address could not be read from {}. Type it again if it stays so.",
                        crate::passwords::store_name()
                    ));
                }
                false
            }
        };
        if safe && !old.is_empty() {
            moved.push((format!("Preferences/{PAGE}/Text/{field}"), None));
        }
        app.integrations.stored[i] = page_password(app, field);
    }
    use_token(app);
    if !moved.is_empty() {
        let shared = crate::profiles::Profile::default_profile();
        // when it cannot be written now, the next start tries again
        let _ = crate::config::write_changes(&shared, moved);
    }
}

/// While NotepadEX is locked the page has no passwords, but those that are
/// stored nowhere else. The extensions' downloads go on with their token.
#[cfg(not(target_arch = "wasm32"))]
pub fn lock_changed(app: &mut App, ctx: &egui::Context, locked: bool) {
    use crate::passwords::Kept;
    if locked {
        store_passwords(app, ctx, true);
    }
    for (i, (field, name)) in PASSWORDS.into_iter().enumerate() {
        let now = nex_core::secret::Wiped::text(page_password(app, field));
        let other = match crate::passwords::read(name) {
            Kept::Is(p) if locked && p == now.as_str() => String::new(),
            Kept::Is(p) if !locked && now.is_empty() => p,
            _ => continue,
        };
        app.integrations.stored[i] = other.clone();
        app.dialogs.preference_page_mut(PAGE).set_text(field, other);
    }
}

/// Gives the extensions' downloads the token of the page.
fn use_token(app: &App) {
    #[cfg(not(target_arch = "wasm32"))]
    nex_ext_host::set_github_token(&page_password(app, API_TOKEN));
    #[cfg(target_arch = "wasm32")]
    let _ = app;
}

/// The program chosen for Chrome; empty: where it usually is.
#[cfg(not(target_arch = "wasm32"))]
pub fn chrome(app: &App) -> String {
    let path = page_password(app, CHROME);
    path.trim_matches('"').to_string()
}

fn page_password(app: &App, field: &str) -> String {
    let page = app.dialogs.preference_page(PAGE);
    page.text(field).trim().to_string()
}

/// Once a frame: stores the passwords that were changed on the page, a moment
/// after the last change; `closing` stores them at once.
pub fn store_passwords(app: &mut App, ctx: &egui::Context, closing: bool) {
    if cfg!(target_arch = "wasm32") {
        return;
    }
    let same = |(i, (field, _)): (usize, (&str, &str))| {
        let page = app.dialogs.preference_page(PAGE);
        page.text(field).trim() == app.integrations.stored[i]
    };
    if PASSWORDS.into_iter().enumerate().all(same) {
        app.integrations.changed_since = None;
        return;
    }
    let (now, typing) = ctx.input(|i| (i.time, !i.events.is_empty()));
    let since = *app.integrations.changed_since.get_or_insert(now);
    if !closing && (typing || now - since < STORE_DELAY) {
        if typing {
            app.integrations.changed_since = Some(now);
        }
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(STORE_DELAY));
        return;
    }
    app.integrations.changed_since = None;
    for (i, (field, name)) in PASSWORDS.into_iter().enumerate() {
        let text = page_password(app, field);
        if text == app.integrations.stored[i] {
            continue;
        }
        if !crate::passwords::put(name, &text) {
            say(
                app,
                ctx,
                "The change could not be stored. It holds until NotepadEX closes.",
            );
        }
        app.integrations.stored[i] = text;
    }
    use_token(app);
}

pub(crate) fn share_gist(app: &mut App, ctx: &egui::Context, name: String, text: String) {
    let page = app.dialogs.preference_page(PAGE);
    let token = page.text(GIST_TOKEN).trim().to_string();
    let public = page.checked(GIST_PUBLIC);
    if cfg!(target_arch = "wasm32") {
        return say(app, ctx, "GitHub Gist is part of the desktop app.");
    }
    if token.is_empty() {
        say(
            app,
            ctx,
            "Share as GitHub Gist needs a GitHub token: see Preferences > Integrations.",
        );
        return open_page(app, ctx, PAGE);
    }
    if text.trim().is_empty() {
        return say(app, ctx, "Nothing to share: the document is empty.");
    }
    say(app, ctx, "Creating the gist…");
    let body = gist_body(&name, &text, public);
    spawn(app, ctx, move || {
        #[cfg(not(target_arch = "wasm32"))]
        {
            post_gist(&token, &body)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (token, body);
            unreachable!()
        }
    });
}

pub(crate) fn send_webhook(app: &mut App, ctx: &egui::Context, name: String, text: String) {
    let page = app.dialogs.preference_page(PAGE);
    let url = page.text(HOOK_URL).trim().to_string();
    let service = crate::prefs::choice(page, HOOK_SERVICE);
    if cfg!(target_arch = "wasm32") {
        return say(app, ctx, "Chat webhooks are part of the desktop app.");
    }
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        say(
            app,
            ctx,
            "Send to Chat Webhook needs the webhook's URL: see Preferences > Integrations.",
        );
        return open_page(app, ctx, PAGE);
    }
    if text.trim().is_empty() {
        return say(app, ctx, "Nothing to send: the document is empty.");
    }
    let service_name = HOOK_SERVICES.get(service).copied().unwrap_or_default();
    say(app, ctx, &crate::said!("Sending to {service_name}…"));
    let body = webhook_body(service, &name, &text);
    let service_name = service_name.to_string();
    spawn(app, ctx, move || {
        #[cfg(not(target_arch = "wasm32"))]
        {
            post_webhook(&url, &body, &service_name)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (url, body, service_name);
            unreachable!()
        }
    });
}

fn say(app: &mut App, ctx: &egui::Context, text: &str) {
    set_last(text);
    app.notify(ctx, text.to_string());
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn(app: &mut App, ctx: &egui::Context, job: impl FnOnce() -> Outcome + Send + 'static) {
    let (tx, rx) = std::sync::mpsc::channel();
    let repaint = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(job());
        repaint.request_repaint();
    });
    app.integrations.pending.push(rx);
}

#[cfg(target_arch = "wasm32")]
fn spawn(_app: &mut App, _ctx: &egui::Context, _job: impl FnOnce() -> Outcome + 'static) {}

#[cfg(not(target_arch = "wasm32"))]
fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(30))
        .build()
}

/// The message of a failed request: the service's own words when it gave
/// some.
#[cfg(not(target_arch = "wasm32"))]
fn failure(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let said = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v["message"].as_str().map(str::to_string))
                .unwrap_or_else(|| body.chars().take(160).collect());
            match said.trim() {
                "" => format!("HTTP {code}"),
                s => format!("HTTP {code}: {s}"),
            }
        }
        other => other.to_string(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn post_gist(token: &str, body: &serde_json::Value) -> Outcome {
    let result = agent()
        .post("https://api.github.com/gists")
        .set("User-Agent", "NotepadEX")
        .set("Accept", "application/vnd.github+json")
        .set("X-GitHub-Api-Version", "2022-11-28")
        .set("Authorization", &format!("Bearer {token}"))
        .set("Content-Type", "application/json")
        .send_string(&body.to_string());
    match result {
        Ok(resp) => {
            let v: serde_json::Value = resp
                .into_string()
                .ok()
                .and_then(|t: String| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            match v["html_url"].as_str() {
                Some(url) => Outcome {
                    message: format!("Gist created, its address is copied: {url}"),
                    copy: Some(url.to_string()),
                },
                None => Outcome {
                    message: "GitHub answered without the gist's address.".into(),
                    copy: None,
                },
            }
        }
        Err(e) => Outcome {
            message: format!("The gist was not created: {}", failure(e)),
            copy: None,
        },
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn post_webhook(url: &str, body: &serde_json::Value, service: &str) -> Outcome {
    let message = match agent()
        .post(url)
        .set("User-Agent", "NotepadEX")
        .set("Content-Type", "application/json")
        .send_string(&body.to_string())
    {
        Ok(_) => crate::said!("Sent to {service}."),
        Err(e) => crate::said!("Not sent to {service}: {}", failure(e)),
    };
    Outcome {
        message,
        copy: None,
    }
}

/// Every frame: the answers of the requests, and the states the page shows.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    sync_states(app);
    #[cfg(target_arch = "wasm32")]
    let _ = ctx;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut done = Vec::new();
        app.integrations.pending.retain(|rx| match rx.try_recv() {
            Ok(outcome) => {
                done.push(outcome);
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
        });
        for outcome in done {
            if let Some(text) = outcome.copy {
                ctx.copy_text(text);
            }
            say(app, ctx, &outcome.message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_template_exists() {
        let dlg = crate::resources::dialog("IDD_PREFERENCE_SUB_INTEGRATIONS");
        for id in [
            MCP_STATUS,
            MCP_SETTINGS,
            CLIENT,
            CLIENT_COPY,
            CLIENT_HINT,
            GIST_TOKEN,
            GIST_NEW_TOKEN,
            GIST_PUBLIC,
            HOOK_SERVICE,
            HOOK_URL,
            HOOK_TEST,
            API_TOKEN,
            API_NEW_TOKEN,
            CHROME,
            CHROME_BROWSE,
            DROPBOX_STATUS,
            DROPBOX_OPEN,
            STATUS,
        ] {
            assert!(
                dlg.controls.iter().any(|c| c.id_name == id),
                "{id} is missing"
            );
        }
        // the page is listed in Preferences
        assert!(crate::dialogs::PREFERENCE_PAGES
            .iter()
            .any(|(t, d)| *t == PAGE && *d == "IDD_PREFERENCE_SUB_INTEGRATIONS"));
    }

    #[test]
    fn every_client_has_a_setup_with_the_address() {
        for (i, name) in CLIENTS.iter().enumerate() {
            let (text, hint) = client_setup(i, 40000, "/opt/notepadex/notepadex", "k3y");
            assert!(text.contains("k3y"), "{name}: {text}");
            assert!(!hint.is_empty(), "{name}");
            if i == 1 {
                // Claude Desktop starts NotepadEX as the stdio bridge
                assert!(text.contains("--mcp-stdio"), "{name}");
            } else {
                assert!(
                    text.contains("http://127.0.0.1:40000/mcp"),
                    "{name}: {text}"
                );
            }
            if text.starts_with('{') {
                serde_json::from_str::<serde_json::Value>(&text).expect(name);
            }
        }
        let (vscode, _) = client_setup(3, 40000, "", "k3y");
        let v: serde_json::Value = serde_json::from_str(&vscode).unwrap();
        assert_eq!(v["servers"]["notepadex"]["type"], "http");
        let (windsurf, _) = client_setup(4, 40000, "", "k3y");
        assert!(windsurf.contains("serverUrl"));
        let (gemini, _) = client_setup(7, 40000, "", "k3y");
        assert!(gemini.contains("httpUrl"));
    }

    #[test]
    fn webhook_bodies_fit_each_service() {
        let slack = webhook_body(0, "a.rs", "fn main() {}");
        assert_eq!(slack["text"], "*a.rs*\n```\nfn main() {}\n```");
        let discord = webhook_body(1, "a.rs", &"x".repeat(5000));
        let content = discord["content"].as_str().unwrap();
        assert!(content.chars().count() <= 2000, "{}", content.len());
        assert!(content.contains("(cut)"));
        let other = webhook_body(4, "a.rs", "text");
        assert_eq!(other["name"], "a.rs");
        assert_eq!(other["text"], "text");
        assert_eq!(other["source"], "NotepadEX");
    }

    #[test]
    fn gist_body_names_the_file() {
        let v = gist_body("notes.md", "# Hi", false);
        assert_eq!(v["public"], false);
        assert_eq!(v["files"]["notes.md"]["content"], "# Hi");
        let v = gist_body("  ", "x", true);
        assert_eq!(v["public"], true);
        assert!(v["files"]["untitled.txt"].is_object());
    }

    #[test]
    fn defaults_fill_the_lists() {
        let mut d = DialogState::default();
        defaults(PAGE, &mut d);
        assert_eq!(d.items[CLIENT].len(), CLIENTS.len());
        assert_eq!(d.items[HOOK_SERVICE].len(), HOOK_SERVICES.len());
        assert!(!d.checked(GIST_PUBLIC));
    }
}
