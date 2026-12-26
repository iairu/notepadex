//! `ext_host.rs` in the web app: the code of extensions (`extension.wasm`)
//! runs in the browser, and so do the npm packages they install, such as
//! language servers and context servers. Both are in a sandbox without
//! network and storage (crates/nex-ext-host/web); what they ask for comes
//! here, and the user is asked as on the desktop (`ext_permissions.rs`).
//!
//! What needs another program than Node.js does not run here: servers
//! written in Rust or Go, and debug adapters.

use js_sys::{Function, Uint8Array};
use nex_core::fs;
use nex_ext::permissions;
use nex_lsp::config::{ExtensionLaunch, ExtensionLauncher, Launched};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;

#[wasm_bindgen(module = "/src/platform/web_ext_host.js")]
extern "C" {
    #[wasm_bindgen(js_name = extConfigure)]
    fn ext_configure(
        page: &JsValue,
        wasm: &JsValue,
        allow: &JsValue,
        read: &JsValue,
        status: &JsValue,
    );
    #[wasm_bindgen(js_name = extCall, catch)]
    async fn ext_call(
        page: &JsValue,
        id: &str,
        name: &str,
        args: &str,
        settings: &str,
    ) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_name = extUnload)]
    fn ext_unload(page: &JsValue, id: &str);
    #[wasm_bindgen(js_name = extForget, catch)]
    async fn ext_forget(page: &JsValue, id: &str) -> Result<JsValue, JsValue>;
}

/// The Node.js that extensions are told of.
const NODE: &str = "/usr/bin/node";
/// The most text of a project file that an extension gets.
const MAX_FILE: usize = 10 << 20;

/// The settings file extensions read (`get-settings`).
pub fn settings_path() -> PathBuf {
    crate::notes::notes_root().join("extension-settings.json")
}

pub const SETTINGS_TEMPLATE: &str = r#"// Settings for the code of extensions, in Zed's settings.json form.
// Only these three sections are read.
{
  // Language servers of extensions: "settings" and "initialization_options"
  // are passed to the server.
  "lsp": {
    // "svelte-language-server": { "settings": {} }
  },
  // Context servers (MCP) of extensions: their settings, such as API keys.
  "context_servers": {
    // "mcp-server-context7": { "settings": { "context7_api_key": "" } }
  },
  "languages": {
    // "Svelte": { "tab_size": 2 }
  }
}
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostStatus {
    Busy(String),
    Idle,
    Failed(String),
}

/// An installed extension with code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionInfo {
    pub id: String,
    pub name: String,
    pub dir: PathBuf,
}

pub fn info(ext: &nex_ext::Extension) -> ExtensionInfo {
    ExtensionInfo {
        id: ext.manifest.id.clone(),
        name: ext.manifest.name.clone(),
        dir: ext.dir.clone(),
    }
}

/// A project file that an extension waits for.
struct Reading {
    path: PathBuf,
    done: Function,
}

#[derive(Default)]
struct State {
    ctx: Option<egui::Context>,
    /// What extensions last reported, by their id.
    status: HashMap<String, HostStatus>,
    /// The extensions that were called.
    known: HashMap<String, ExtensionInfo>,
    /// The folders they were told of.
    roots: HashSet<PathBuf>,
    reading: Vec<Reading>,
    /// For the user, shown with the next frame.
    news: Vec<String>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    /// Whether the page's script has been told whom to ask.
    static READY: Cell<bool> = const { Cell::new(false) };
}

fn with<R>(work: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| work(&mut s.borrow_mut()))
}

fn repaint() {
    if let Some(ctx) = with(|s| s.ctx.clone()) {
        ctx.request_repaint();
    }
}

pub fn status_of(id: &str) -> Option<HostStatus> {
    with(|s| s.status.get(id).cloned())
}

fn set_status(id: &str, status: HostStatus) {
    with(|s| s.status.insert(id.to_string(), status));
    repaint();
}

/// Every frame: files that were waited for, and news.
pub fn frame(app: &mut crate::app::App, ctx: &egui::Context) {
    let (reading, news) = with(|s| {
        if s.ctx.is_none() {
            s.ctx = Some(ctx.clone());
        }
        (std::mem::take(&mut s.reading), std::mem::take(&mut s.news))
    });
    for text in news {
        app.notify(ctx, text);
    }
    for r in reading {
        if let Err(r) = answer(r) {
            with(|s| s.reading.push(r));
        }
    }
}

/// Gives the file, unless it is still being read.
fn answer(r: Reading) -> Result<(), Reading> {
    let text = match fs::read(&r.path) {
        Err(e) if fs::is_pending(&e) => return Err(r),
        Err(e) => Err(e.to_string()),
        Ok(bytes) if bytes.len() > MAX_FILE => Err("the file is too large".into()),
        Ok(bytes) => Ok(nex_core::Document::from_bytes(&bytes).text()),
    };
    let (text, why) = match &text {
        Ok(text) => (text.as_str(), ""),
        Err(why) => ("", why.as_str()),
    };
    let _ = r.done.call2(&JsValue::NULL, &text.into(), &why.into());
    Ok(())
}

/// Whether an extension may read `path` of the folder `root`: only one that
/// it was told of, and nothing outside.
fn project_file(root: &str, path: &str) -> Result<PathBuf, String> {
    let root = Path::new(root);
    let path = Path::new(path);
    let inside = (path.components()).all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if !inside || !with(|s| s.roots.contains(root)) {
        return Err(format!("{} is not in the project", path.display()));
    }
    Ok(root.join(path))
}

/// The page's script that runs extensions, which asks this module for what
/// they need.
async fn page() -> Result<JsValue, String> {
    let page = nex_lsp::web::extensions_page().await.map_err(text_of)?;
    if READY.with(|r| r.replace(true)) {
        return Ok(page);
    }
    let wasm = Closure::<dyn Fn(String) -> JsValue>::new(|id: String| {
        let dir = with(|s| s.known.get(&id).map(|i| i.dir.clone()));
        let code = dir.and_then(|d| fs::read(&d.join("extension.wasm")).ok());
        code.map_or(JsValue::NULL, |c| Uint8Array::from(c.as_slice()).into())
    });
    type Allow = dyn Fn(String, String, String, String, bool, Function);
    let allow = Closure::<Allow>::new(
        |id: String, kind: String, a: String, b: String, body, done: Function| {
            let request = match kind.as_str() {
                "npm" => permissions::npm(&a, &b),
                "web" => permissions::web(&a, &b, body),
                _ => Err(format!("not allowed: {kind}")),
            };
            let tell = move |answer: Result<(), String>| {
                let why = answer.err().unwrap_or_default();
                let _ = done.call1(&JsValue::NULL, &why.into());
            };
            match (request, with(|s| s.known.get(&id).cloned())) {
                (Ok(request), Some(info)) => {
                    if kind == "npm" {
                        let text = format!("Installing {a}@{b}");
                        set_status(&id, HostStatus::Busy(text));
                    }
                    crate::ext_permissions::ask_then(&info.id, &info.name, &request, tell)
                }
                (Err(e), _) => tell(Err(e)),
                (_, None) => tell(Err("the extension is not installed".into())),
            }
        },
    );
    let read = Closure::<dyn Fn(String, String, Function)>::new(
        |root: String, path: String, done: Function| match project_file(&root, &path) {
            Ok(path) => {
                if let Err(r) = answer(Reading { path, done }) {
                    with(|s| s.reading.push(r));
                    repaint();
                }
            }
            Err(why) => {
                let _ = done.call2(&JsValue::NULL, &"".into(), &why.into());
            }
        },
    );
    let status = Closure::<dyn Fn(String, String, String, String)>::new(
        |id: String, server: String, tag: String, text: String| {
            let status = match tag.as_str() {
                "checking-for-update" => {
                    HostStatus::Busy(format!("{server}: checking for an update"))
                }
                "downloading" => HostStatus::Busy(format!("{server}: downloading")),
                "failed" => HostStatus::Failed(format!("{server}: {text}")),
                _ => HostStatus::Idle,
            };
            set_status(&id, status);
        },
    );
    ext_configure(
        &page,
        wasm.as_ref(),
        allow.as_ref(),
        read.as_ref(),
        status.as_ref(),
    );
    // for as long as the page is open
    wasm.forget();
    allow.forget();
    read.forget();
    status.forget();
    Ok(page)
}

fn text_of(e: JsValue) -> String {
    let message = js_sys::Reflect::get(&e, &"message".into()).ok();
    (message.and_then(|m| m.as_string()))
        .or_else(|| e.as_string())
        .unwrap_or_else(|| "it does not start".into())
}

fn settings() -> Value {
    let text = crate::notes::read_text(&settings_path()).unwrap_or_default();
    serde_json::from_str(&nex_core::jsonc::strip(&text)).unwrap_or(Value::Null)
}

/// Calls function `name` of an extension, as the JavaScript of its
/// component names it. `Null` when it has no such function.
pub async fn call(info: &ExtensionInfo, name: &str, args: Value) -> Result<Value, String> {
    with(|s| s.known.insert(info.id.clone(), info.clone()));
    let page = page().await?;
    let settings = settings().to_string();
    let text = ext_call(&page, &info.id, name, &args.to_string(), &settings).await;
    if matches!(status_of(&info.id), Some(HostStatus::Busy(_))) {
        set_status(&info.id, HostStatus::Idle);
    }
    let text = text.map_err(text_of)?.as_string().unwrap_or_default();
    let mut answer: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    for problem in ["error", "crash"] {
        if let Some(e) = answer[problem].as_str() {
            return Err(e.to_string());
        }
    }
    Ok(answer["value"].take())
}

/// The folder of a project, for an extension.
pub fn worktree(root: &Path) -> Value {
    with(|s| s.roots.insert(root.to_path_buf()));
    json!({ "$worktree": root })
}

/// What Node.js is to run for an extension.
pub struct Command {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Reads a command that extension `info` named, and asks whether it may run.
pub async fn allowed(info: &ExtensionInfo, command: &Value) -> Result<Command, String> {
    let program = command["command"].as_str().unwrap_or_default();
    let strings = |v: &Value| -> Vec<String> {
        let list = v.as_array().into_iter().flatten();
        list.filter_map(|a| a.as_str().map(str::to_string))
            .collect()
    };
    let args = strings(&command["args"]);
    let env: Vec<(String, String)> = (command["env"].as_array().into_iter().flatten())
        .filter_map(|e| Some((e[0].as_str()?.to_string(), e[1].as_str()?.to_string())))
        .collect();
    if program != NODE {
        let program = program.rsplit('/').next().unwrap_or(program);
        return Err(format!("{program} is a program that {ONLY_DESKTOP}"));
    }
    let work = PathBuf::from("/.notepadex/work").join(&info.id);
    let request = permissions::run(&work, program, &args, &env, None);
    let (tx, rx) = answer_later();
    crate::ext_permissions::ask_then(&info.id, &info.name, &request, tx);
    rx.await?;
    Ok(Command { args, env })
}

/// Said of what a browser cannot run (page.mjs has the same words).
const ONLY_DESKTOP: &str = "needs the desktop program";

type Slot<T> = std::rc::Rc<RefCell<Option<Result<T, String>>>>;

/// A function to call with an answer, and what waits for it.
pub fn answer_later<T: 'static>() -> (
    impl FnOnce(Result<T, String>) + 'static,
    impl std::future::Future<Output = Result<T, String>>,
) {
    let slot: Slot<T> = Default::default();
    let mut resolve = None;
    let promise = js_sys::Promise::new(&mut |ok, _| resolve = Some(ok));
    let given = slot.clone();
    let give = move |answer| {
        *given.borrow_mut() = Some(answer);
        if let Some(ok) = resolve {
            let _ = ok.call0(&JsValue::NULL);
        }
    };
    let wait = async move {
        let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
        let answer = slot.borrow_mut().take();
        answer.unwrap_or_else(|| Err("it was stopped".into()))
    };
    (give, wait)
}

/// The code of the extensions starts anew when it is next needed.
pub fn unload_all() {
    for id in with(|s| s.known.keys().cloned().collect::<Vec<_>>()) {
        unload(&id);
    }
}

/// The code of one extension, which was updated or removed.
pub fn unload(id: &str) {
    if with(|s| s.known.remove(id)).is_none() {
        return;
    }
    let id = id.to_string();
    spawn_local(async move {
        if let Ok(page) = page().await {
            ext_unload(&page, &id);
        }
    });
}

/// An extension was uninstalled: what it downloaded goes too.
pub fn forget(id: &str, has_code: bool) {
    with(|s| {
        s.known.remove(id);
        s.status.remove(id);
    });
    if !has_code {
        return;
    }
    let id = id.to_string();
    spawn_local(async move {
        if let Ok(page) = page().await {
            if let Err(e) = ext_forget(&page, &id).await {
                web_sys::console::warn_2(&"NotepadEX: files of an extension remain".into(), &e);
            }
        }
    });
}

/// Starts the language servers of extensions for nex-lsp.
pub struct Launcher {
    /// Server name to its extension and the extension's name of the
    /// language.
    pub servers: HashMap<String, (ExtensionInfo, String)>,
}

impl ExtensionLauncher for Launcher {
    fn launch(&self, server: &str, _language: &str, root: &Path, done: Launched) {
        let Some((info, language)) = self.servers.get(server).cloned() else {
            return done(Err(format!("no extension provides {server}")));
        };
        let (server, root) = (server.to_string(), root.to_path_buf());
        spawn_local(async move {
            let result = launch(&info, &server, &language, &root).await;
            let status = match &result {
                Ok(_) => HostStatus::Idle,
                Err(e) => {
                    // an extension for the desktop says so in its card only
                    if !e.contains(ONLY_DESKTOP) {
                        with(|s| s.news.push(format!("{}: {e}", info.name)));
                    }
                    HostStatus::Failed(e.clone())
                }
            };
            set_status(&info.id, status);
            done(result);
        });
    }
}

async fn launch(
    info: &ExtensionInfo,
    server: &str,
    language: &str,
    root: &Path,
) -> Result<ExtensionLaunch, String> {
    let args = json!([{ "$server": server, "$language": language }, worktree(root)]);
    let command = call(info, "languageServerCommand", args.clone()).await?;
    let command = allowed(info, &command).await?;
    // both are JSON as a text, or nothing
    let json = |v: Value| v.as_str().and_then(|s| serde_json::from_str(s).ok());
    let options = call(info, "languageServerInitializationOptions", args.clone()).await?;
    let settings = call(info, "languageServerWorkspaceConfiguration", args).await?;
    Ok(ExtensionLaunch {
        program: PathBuf::from(&info.id),
        args: command.args,
        env: command.env,
        initialization_options: json(options),
        settings: json(settings),
    })
}
