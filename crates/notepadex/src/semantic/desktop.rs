//! The settings, the folders in use, the panel's search and the agent's.

use super::embed::{self, Embedder, Host};
use super::folder::{self, Answer, Folder};
use crate::app::App;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SETTINGS_FILE: &str = "semantic.json";
/// The results of the panel, and of the agent unless it asks otherwise.
const RESULTS: usize = 20;
const AGENT_RESULTS: usize = 10;
/// A search waits this long for the changed files to be read.
const WAIT: Duration = Duration::from_secs(3);
/// The agent, which cannot look again a moment later, waits longer.
const AGENT_WAIT: Duration = Duration::from_secs(20);
/// While the panel shows, the folders are looked at again after this long.
const LOOK_EVERY: Duration = Duration::from_secs(30);
/// Which folders there are is asked again after this long.
const SCOPE_EVERY: Duration = Duration::from_secs(2);

/// Kept in `semantic.json` in the settings folder of this computer, never
/// in the one shared between computers: the consent is for this one.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub host: Host,
    /// Empty: the first embedding model Ollama has.
    pub model: String,
    /// The notes folder is searched besides the workspace folders.
    pub notes: bool,
    /// The agent has the search as a tool.
    pub agent: bool,
    /// The folders the user had indexed, and where their text may go:
    /// empty for nowhere but this computer.
    pub allowed: Vec<(PathBuf, String)>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            host: Host::OLLAMA,
            model: String::new(),
            notes: true,
            agent: true,
            allowed: Vec::new(),
        }
    }
}

impl Settings {
    pub fn from_json(v: &Value) -> Settings {
        let d = Settings::default();
        Settings {
            host: Host::from_id(v["provider"].as_str().unwrap_or_default()),
            model: v["model"].as_str().unwrap_or_default().to_string(),
            notes: v["notes"].as_bool().unwrap_or(d.notes),
            agent: v["agent"].as_bool().unwrap_or(d.agent),
            allowed: v["folders"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| Some((f["path"].as_str()?.into(), f["to"].as_str()?.to_string())))
                .collect(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "provider": self.host.id(),
            "model": self.model,
            "notes": self.notes,
            "agent": self.agent,
            "folders": self.allowed.iter()
                .map(|(p, to)| json!({ "path": p.to_string_lossy(), "to": to }))
                .collect::<Vec<_>>(),
        })
    }

    /// Whether the user had `dir` indexed by a model that sends its text no
    /// further than this one.
    pub fn allows(&self, dir: &Path, e: &Embedder) -> bool {
        let to = e.leaves().unwrap_or_default();
        self.allowed.iter().any(|(d, t)| d == dir && *t == to)
    }

    pub fn allow(&mut self, dir: &Path, e: &Embedder) {
        self.forget(dir);
        self.allowed
            .push((dir.to_path_buf(), e.leaves().unwrap_or_default()));
    }

    pub fn forget(&mut self, dir: &Path) {
        self.allowed.retain(|(d, _)| d != dir);
    }
}

/// A model being downloaded.
pub struct Pull {
    pub model: String,
    /// The part done, as the bits of an `f32`.
    done: Arc<AtomicU32>,
    pub cancel: Arc<AtomicBool>,
    rx: Receiver<Result<(), String>>,
}

impl Pull {
    pub fn part(&self) -> f32 {
        f32::from_bits(self.done.load(Ordering::Relaxed))
    }
}

/// An agent's call waiting for its answer: its key and the project's roots.
type AgentWait = ((u64, usize), Vec<PathBuf>, Receiver<Result<Answer, String>>);

#[derive(Default)]
pub struct Semantic {
    settings: Option<Settings>,
    /// The Ollama server, the Agent Panel's.
    pub url: String,
    /// The embedding models it has.
    pub models: Option<Result<Vec<String>, String>>,
    models_rx: Option<Receiver<Result<Vec<String>, String>>>,
    pub pull: Option<Pull>,
    pub pull_error: Option<String>,
    /// The folders that can be searched, and when they were looked up.
    pub scope: Vec<PathBuf>,
    scope_at: Option<Instant>,
    /// The indexes in use, all of `made_for`.
    folders: HashMap<PathBuf, Arc<Folder>>,
    made_for: Option<Embedder>,
    looked: Option<Instant>,
    pub query: String,
    pub focus: bool,
    search: Option<Receiver<Result<Answer, String>>>,
    /// The question last asked and its answer.
    pub asked: String,
    pub answer: Option<Result<Answer, String>>,
    agent: Vec<AgentWait>,
}

/// Where the indexes are, on this computer.
fn store() -> PathBuf {
    crate::app::local_config_dir().join("semantic")
}

fn settings_path() -> PathBuf {
    crate::app::local_config_dir().join(SETTINGS_FILE)
}

fn waker(ctx: &egui::Context) -> Arc<dyn Fn() + Send + Sync> {
    let ctx = ctx.clone();
    Arc::new(move || ctx.request_repaint())
}

impl Semantic {
    pub fn settings(&mut self) -> &mut Settings {
        self.settings.get_or_insert_with(|| {
            std::fs::read_to_string(settings_path())
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .map(|v| Settings::from_json(&v))
                .unwrap_or_default()
        })
    }

    pub fn store_settings(&mut self) {
        let text = serde_json::to_string_pretty(&self.settings().to_json()).unwrap_or_default();
        let path = settings_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, text);
    }

    /// The model in use, when there is one.
    pub fn embedder(&mut self) -> Option<Embedder> {
        let url = self.url.clone();
        let s = self.settings();
        (!s.model.is_empty()).then(|| Embedder {
            host: s.host,
            url,
            model: s.model.clone(),
        })
    }

    pub fn looking(&self) -> bool {
        self.models_rx.is_some()
    }

    pub fn searching(&self) -> bool {
        self.search.is_some()
    }

    /// Asks Ollama for its embedding models.
    pub fn refresh_models(&mut self, ctx: &egui::Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        let (url, ctx) = (self.url.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(embed::models(&url));
            ctx.request_repaint();
        });
        self.models_rx = Some(rx);
    }

    /// After a change in the menu: which folders there are is asked again.
    pub fn settings_changed(&mut self) {
        self.store_settings();
        self.scope_at = None;
    }

    pub fn choose(&mut self, host: Host, model: &str) {
        let s = self.settings();
        (s.host, s.model) = (host, model.to_string());
        self.store_settings();
        self.answer = None;
        self.looked = None;
    }

    /// The model inside NotepadEX was downloaded: it is the one to use.
    pub fn built_in_ready(&mut self) {
        self.choose(Host::BuiltIn, embed::BUILT_IN.id);
    }

    pub fn download(&mut self, ctx: &egui::Context, model: &str) {
        let (tx, rx) = std::sync::mpsc::channel();
        let done = Arc::new(AtomicU32::new(0f32.to_bits()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (url, name) = (self.url.clone(), model.to_string());
        let (d, c, wake) = (done.clone(), cancel.clone(), waker(ctx));
        std::thread::spawn(move || {
            let r = embed::pull(&url, &name, &c, &|part| {
                d.store(part.to_bits(), Ordering::Relaxed);
                wake();
            });
            let _ = tx.send(r);
            wake();
        });
        self.pull_error = None;
        self.pull = Some(Pull {
            model: model.to_string(),
            done,
            cancel,
            rx,
        });
    }

    /// The folder's index, when the user had it made.
    pub fn folder(&mut self, dir: &Path) -> Option<Arc<Folder>> {
        let e = self.embedder()?;
        if self.made_for.as_ref() != Some(&e) {
            for (_, f) in self.folders.drain() {
                f.stop();
            }
            self.made_for = Some(e.clone());
        }
        if !self.settings().allows(dir, &e) {
            if let Some(f) = self.folders.remove(dir) {
                f.stop();
            }
            return None;
        }
        Some(
            self.folders
                .entry(dir.to_path_buf())
                .or_insert_with(|| Arc::new(Folder::new(&store(), dir.to_path_buf(), e)))
                .clone(),
        )
    }

    /// The indexes of the folders in reach.
    pub fn in_use(&mut self) -> Vec<Arc<Folder>> {
        let scope = self.scope.clone();
        scope.iter().filter_map(|d| self.folder(d)).collect()
    }

    /// Build Index: the user's consent for the folder and the model.
    pub fn build(&mut self, ctx: &egui::Context, dir: &Path) {
        let Some(e) = self.embedder() else {
            return;
        };
        self.settings().allow(dir, &e);
        self.store_settings();
        if let Some(f) = self.folder(dir) {
            f.start(waker(ctx));
        }
    }

    pub fn delete(&mut self, dir: &Path) {
        if let Some(f) = self.folders.remove(dir) {
            f.stop();
        }
        folder::delete(&store(), dir, None);
        self.settings().forget(dir);
        self.store_settings();
        self.answer = None;
    }

    pub fn rebuild(&mut self, ctx: &egui::Context) {
        for f in self.in_use() {
            let dir = f.dir.clone();
            f.stop();
            self.folders.remove(&dir);
            folder::delete(&store(), &dir, None);
            self.build(ctx, &dir);
        }
    }

    /// Asks the question of the panel.
    pub fn ask(&mut self, ctx: &egui::Context) {
        let question = self.query.trim().to_string();
        let folders = self.in_use();
        if question.is_empty() || folders.is_empty() {
            return;
        }
        self.asked = question.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = waker(ctx);
        std::thread::spawn(move || {
            let r = folder::find(&folders, &question, None, RESULTS, WAIT, &wake);
            let _ = tx.send(r);
            wake();
        });
        self.search = Some(rx);
    }
}

/// The folders that can be searched: those of Folder as Workspace on this
/// computer, and the notes folder.
fn scope(app: &mut App) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut add = |dir: PathBuf| {
        let there = crate::drives::facts(&dir).is_some_and(|f| f.dir);
        if there && !out.iter().any(|d| dir.starts_with(d)) {
            out.push(dir);
        }
    };
    for dir in &app.panels.folders {
        if nex_core::ssh::locate(dir).is_none() {
            add(dir.clone());
        }
    }
    if app.semantic.settings().notes {
        add(crate::notes::notes_root());
        add(crate::notes::Settings::seen().daily_dir());
    }
    out
}

/// Looks up the folders and the server's address, now and then.
fn refresh(app: &mut App) {
    let s = &app.semantic;
    if s.scope_at.is_some_and(|t| t.elapsed() < SCOPE_EVERY) {
        return;
    }
    app.semantic.scope = scope(app);
    let url = app.agent.ollama_url();
    if app.semantic.url != url {
        app.semantic.url = url;
        app.semantic.models = None;
    }
    app.semantic.scope_at = Some(Instant::now());
}

/// Search > Search by Meaning: shows the panel with the caret in its field.
pub fn run(app: &mut App) {
    app.panels.show(crate::panels::Panel::Semantic);
    app.semantic.focus = true;
    app.semantic.scope_at = None;
}

/// Every frame: the answers that came in, and while the panel shows the
/// indexes kept up to date.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.semantic;
    if let Some(r) = s.models_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
        s.models_rx = None;
        if let Ok(models) = &r {
            if s.settings().model.is_empty() {
                let first = models
                    .iter()
                    .find(|m| m.starts_with("embeddinggemma"))
                    .or(models.first());
                if let Some(m) = first {
                    s.choose(Host::OLLAMA, m);
                }
            }
        }
        s.models = Some(r);
    }
    if let Some(r) = s.pull.as_ref().and_then(|p| p.rx.try_recv().ok()) {
        let model = s.pull.take().map(|p| p.model).unwrap_or_default();
        match r {
            Ok(()) => {
                s.choose(Host::OLLAMA, &model);
                s.refresh_models(ctx);
            }
            Err(e) => s.pull_error = Some(e),
        }
    }
    if let Some(r) = s.search.as_ref().and_then(|rx| rx.try_recv().ok()) {
        s.search = None;
        s.answer = Some(r);
    }
    if !app.panels.visible(crate::panels::Panel::Semantic) {
        return;
    }
    refresh(app);
    let s = &mut app.semantic;
    if s.models.is_none() && !s.looking() {
        s.refresh_models(ctx);
    }
    if s.looked.is_none_or(|t| t.elapsed() > LOOK_EVERY) {
        s.looked = Some(Instant::now());
        for f in s.in_use() {
            f.start(waker(ctx));
        }
    }
    ctx.request_repaint_after(LOOK_EVERY);
}

// ----- the agent's tool ------------------------------------------------------------

pub const TOOL: &str = "semantic_search";

/// The tool as the agent's model is told of it.
pub fn agent_tool() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": TOOL,
            "description": "Finds the passages of the project's files and the user's notes that best match a description in plain language, by meaning and not only by words: \"where are passwords checked\", \"what did we decide about pricing\". Gives the file, the lines and the text of each. Use it first when you do not know the names to look for; use grep for an exact name or text.",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "What to find, as a question or a description." },
                    "path": { "type": "string", "description": "Only below this folder or in this file of the project. Default: everywhere." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 30, "description": "How many passages. Default 10." }
                },
                "required": ["query"]
            }
        }
    })
}

/// Whether the agent has the tool: a folder is indexed.
pub fn agent_offers(app: &mut App) -> bool {
    if !app.semantic.settings().agent {
        return false;
    }
    refresh(app);
    !app.semantic.in_use().is_empty()
}

/// Starts a search for the agent's call `key`; its result comes from
/// [`agent_results`].
pub fn agent_search(
    app: &mut App,
    ctx: &egui::Context,
    args: &Value,
    key: (u64, usize),
) -> Result<(), String> {
    if !agent_offers(app) {
        return Err("No folder is indexed: use grep instead.".into());
    }
    let question = args["query"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string();
    if question.is_empty() {
        return Err("Missing \"query\" (text).".into());
    }
    // the index is the project's, also for a job in a copy of it
    let roots = crate::agent::tools::project_roots(app);
    let within = match args["path"].as_str().map(str::trim) {
        None | Some("") => None,
        Some(p) => Some(crate::agent::tools::resolve(&roots, p)?),
    };
    let most = args["limit"].as_u64().unwrap_or(AGENT_RESULTS as u64);
    let most = most.clamp(1, 30) as usize;
    let folders = app.semantic.in_use();
    let (tx, rx) = std::sync::mpsc::channel();
    let wake = waker(ctx);
    std::thread::spawn(move || {
        let r = folder::find(
            &folders,
            &question,
            within.as_deref(),
            most,
            AGENT_WAIT,
            &wake,
        );
        let _ = tx.send(r);
        wake();
    });
    app.semantic.agent.push((key, roots, rx));
    Ok(())
}

/// The agent's searches that are done.
pub fn agent_results(app: &mut App) -> Vec<((u64, usize), Result<String, String>)> {
    let mut out = Vec::new();
    app.semantic.agent.retain(|(key, roots, rx)| {
        use std::sync::mpsc::TryRecvError;
        let r = match rx.try_recv() {
            Ok(r) => r.map(|a| for_agent(&a, roots)),
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => Err("The search failed.".into()),
        };
        out.push((*key, r));
        false
    });
    out
}

/// The answer as the model reads it, with lines counted from 1.
fn for_agent(a: &Answer, roots: &[PathBuf]) -> String {
    let mut out = String::new();
    if let Some(n) = &a.note {
        out.push_str(&format!("[{n}]\n\n"));
    }
    if a.hits.is_empty() {
        out.push_str("Nothing found.");
    }
    for h in &a.hits {
        out.push_str(&format!(
            "## {}, lines {}-{}{}\n{}\n\n",
            crate::agent::tools::display(roots, &h.path),
            h.start + 1,
            h.end,
            if h.title.is_empty() {
                String::new()
            } else {
                format!(" ({})", h.title)
            },
            h.text
        ));
    }
    out.truncate(out.trim_end().len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::providers::Provider;

    fn embedder(host: Host, url: &str) -> Embedder {
        Embedder {
            host,
            url: url.into(),
            model: "m".into(),
        }
    }

    #[test]
    fn consent_is_for_a_folder_and_a_place() {
        let mut s = Settings::default();
        let here = embedder(Host::OLLAMA, "http://127.0.0.1:11434");
        let there = embedder(Host::OLLAMA, "http://192.168.1.20:11434");
        let hosted = embedder(Host::At(Provider::OpenAi), "");
        let (a, b) = (Path::new("/a"), Path::new("/b"));
        assert!(!s.allows(a, &here));
        s.allow(a, &here);
        assert!(s.allows(a, &here) && !s.allows(b, &here));
        // local does not mean anywhere
        assert!(!s.allows(a, &there) && !s.allows(a, &hosted));
        s.allow(a, &hosted);
        assert!(s.allows(a, &hosted) && !s.allows(a, &there) && !s.allows(b, &hosted));
        s.allow(b, &there);
        assert_eq!(Settings::from_json(&s.to_json()), s);
        s.forget(a);
        assert!(!s.allows(a, &hosted) && s.allows(b, &there));
        assert_eq!(Settings::from_json(&Value::Null), Settings::default());
    }

    #[test]
    fn the_agent_reads_paths_and_lines() {
        let a = Answer {
            hits: vec![folder::Hit {
                path: "/home/me/app/src/a.rs".into(),
                rel: "src/a.rs".into(),
                start: 4,
                end: 9,
                title: "open".into(),
                text: "fn open() {}".into(),
            }],
            note: Some("Still being made.".into()),
        };
        assert_eq!(
            for_agent(&a, &["/home/me/app".into()]),
            "[Still being made.]\n\n## app/src/a.rs, lines 5-9 (open)\nfn open() {}"
        );
        assert_eq!(for_agent(&Answer::default(), &[]), "Nothing found.");
    }
}
