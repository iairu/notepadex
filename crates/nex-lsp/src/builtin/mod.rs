//! Code intelligence without a language server.
//!
//! For the languages of Notepad++ that no language server exists for,
//! NotepadEX reads the file itself: tables ([`langs`]) say how a language
//! writes comments, strings, definitions and blocks, `data/*.txt` list its
//! built-in names with their documentation. That is enough for completion,
//! hover, parameter hints, go to definition, references, renaming, the
//! outline and the mistakes that can be seen without running anything: an
//! `If` without its `EndIf`, a `goto` to a label that is not there, a wrong
//! checksum in a hex file.
//!
//! The engine is a language server on a thread of its own ([`native`]), so
//! the rest of NotepadEX treats it as any other one, and a server from an
//! extension or `lsp.json` takes its place. The web app has no threads: the
//! engine answers there within `web::post`, or in a later frame when files
//! have to be read first ([`Engine::go_on`]).

mod analyze;
mod features;
mod langs;
mod project;
mod records;
mod scan;
mod spec;

pub use spec::Keywords;

use crate::uri::{path_in_uri as path_from_uri, path_to_uri};
use analyze::{Analysis, Level};
use project::Project;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

/// The id of the engine among the servers, for `lsp.json`.
pub const ID: &str = "built-in";

/// How long to wait for the files of the project to be read (the web app).
const PATIENCE: Duration = Duration::from_secs(10);

/// Characters that ask for completion; [`features::triggers`] knows for
/// which languages.
const TRIGGERS: &[&str] = &["$", "%", "@", "#", "!", "&", "{", "=", ":"];

/// The languages it reads (`nex_core::lang` names).
pub fn languages() -> impl Iterator<Item = &'static str> {
    langs::SPECS.iter().map(|s| s.name)
}

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
pub use native::start;

/// Hands on what the engine sends.
type Out = Box<dyn FnMut(&Value)>;

pub(crate) struct Engine {
    out: Out,
    project: Project,
    /// Documents changed since their problems were last sent.
    dirty: HashSet<PathBuf>,
    /// Texts received that were not analysed yet, with their language.
    pending: HashMap<PathBuf, (String, String)>,
    /// Requests that wait for files to be read, and since when.
    waiting: Vec<(Instant, Value)>,
    /// Documents whose problems wait for that.
    unsure: HashMap<PathBuf, Instant>,
}

impl Engine {
    pub(crate) fn new(out: Out, keywords: Option<Keywords>) -> Engine {
        Engine {
            out,
            project: Project::new(PathBuf::new(), keywords),
            dirty: HashSet::new(),
            pending: HashMap::new(),
            waiting: Vec::new(),
            unsure: HashMap::new(),
        }
    }

    /// Sends the problems of the documents that changed.
    pub(crate) fn publish_changed(&mut self) {
        for path in std::mem::take(&mut self.dirty) {
            self.unsure.remove(&path);
            self.publish(&path, Instant::now());
        }
    }

    /// Once a frame in the web app: tries again what waited for files.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn go_on(&mut self) {
        for (since, m) in std::mem::take(&mut self.waiting) {
            self.request(m, since);
        }
        for (path, since) in std::mem::take(&mut self.unsure) {
            self.publish(&path, since);
        }
    }

    /// Whether the last answer, asked for at `since`, should wait for files
    /// that are being read.
    fn should_wait(&self, since: Instant) -> bool {
        self.project.take_waiting() && since.elapsed() < PATIENCE
    }

    fn send(&mut self, v: &Value) {
        (self.out)(v);
    }

    pub(crate) fn message(&mut self, m: Value) {
        if m.get("id").is_none_or(Value::is_null) {
            let method = m["method"].as_str().unwrap_or_default();
            self.notification(method, &m["params"]);
        } else {
            self.request(m, Instant::now());
        }
    }

    fn request(&mut self, m: Value, since: Instant) {
        let method = m["method"].as_str().unwrap_or_default();
        let (id, params) = (&m["id"], &m["params"]);
        if method.is_empty() {
            return;
        }
        let reply = match method {
            "initialize" => {
                if let Some(root) = params["rootUri"].as_str().and_then(path_from_uri) {
                    self.project.root = root;
                }
                Some(json!({"capabilities": capabilities(), "serverInfo": {"name": ID}}))
            }
            "shutdown" => Some(Value::Null),
            "workspace/symbol" => {
                Some(self.workspace_symbols(params["query"].as_str().unwrap_or("")))
            }
            _ => self.document_request(method, params),
        };
        if self.should_wait(since) {
            self.waiting.push((since, m));
            return;
        }
        let v = match reply {
            Some(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            None => json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32601, "message": "method not found"}}),
        };
        self.send(&v);
    }

    fn notification(&mut self, method: &str, params: &Value) {
        if method == "$/cancelRequest" {
            self.waiting.retain(|(_, m)| m["id"] != params["id"]);
        }
        let doc = &params["textDocument"];
        let Some(path) = doc["uri"].as_str().and_then(path_from_uri) else {
            return;
        };
        match method {
            "textDocument/didOpen" => {
                let language = doc["languageId"].as_str().unwrap_or_default();
                let language = languages()
                    .find(|n| nex_core::lang::by_name(n).is_some_and(|l| l.lsp_id == language));
                if let Some(l) = language {
                    let text = doc["text"].as_str().unwrap_or_default().to_string();
                    self.pending.insert(path.clone(), (l.to_string(), text));
                    self.dirty.insert(path);
                }
            }
            "textDocument/didChange" => {
                let text = params["contentChanges"]
                    .as_array()
                    .and_then(|c| c.last())
                    .and_then(|c| c["text"].as_str());
                let language = match (self.pending.get(&path), self.project.open.get(&path)) {
                    (Some((l, _)), _) => l.clone(),
                    (None, Some(o)) => o.language.clone(),
                    _ => return,
                };
                if let Some(t) = text {
                    self.pending.insert(path.clone(), (language, t.to_string()));
                    self.dirty.insert(path);
                }
            }
            // a file others include may have changed what they miss
            "textDocument/didSave" => self.dirty.extend(self.project.open.keys().cloned()),
            "textDocument/didClose" => {
                self.pending.remove(&path);
                self.project.open.remove(&path);
                self.dirty.remove(&path);
                self.unsure.remove(&path);
                let uri = path_to_uri(&path);
                self.send(
                    &json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
                    "params": {"uri": uri, "diagnostics": []}}),
                );
            }
            _ => {}
        }
    }

    /// Reads the documents that changed.
    fn catch_up(&mut self) {
        for (path, (language, text)) in std::mem::take(&mut self.pending) {
            self.project.set_text(&path, &language, text);
        }
    }

    fn diagnostics(&mut self, path: &Path) -> Vec<Value> {
        self.catch_up();
        let Some(a) = self.project.open.get(path).map(|o| o.analysis.clone()) else {
            return Vec::new();
        };
        let mut out: Vec<Value> = a
            .diags
            .iter()
            .map(|d| diagnostic(&a, &d.at, d.level, &d.message))
            .collect();
        for (at, message) in features::missing(&mut self.project, path, &a) {
            out.push(diagnostic(&a, &at, Level::Warning, &message));
        }
        out
    }

    fn publish(&mut self, path: &Path, since: Instant) {
        let diagnostics = self.diagnostics(path);
        if self.should_wait(since) {
            self.unsure.insert(path.to_path_buf(), since);
            return;
        }
        self.send(
            &json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
            "params": {"uri": path_to_uri(path), "diagnostics": diagnostics}}),
        );
    }

    fn document_request(&mut self, method: &str, params: &Value) -> Option<Value> {
        self.catch_up();
        let path = params["textDocument"]["uri"]
            .as_str()
            .and_then(path_from_uri)?;
        let known = matches!(
            method,
            "textDocument/completion"
                | "textDocument/hover"
                | "textDocument/definition"
                | "textDocument/references"
                | "textDocument/documentHighlight"
                | "textDocument/documentSymbol"
                | "textDocument/signatureHelp"
                | "textDocument/prepareRename"
                | "textDocument/rename"
                | "textDocument/codeAction"
                | "textDocument/documentLink"
        );
        if !known {
            return None;
        }
        let Some(a) = self.project.open.get(&path).map(|o| o.analysis.clone()) else {
            return Some(Value::Null);
        };
        let p = &mut self.project;
        let pos = &params["position"];
        let number = |v: &Value| v.as_u64().unwrap_or(0) as u32;
        let at = a.offset(number(&pos["line"]), number(&pos["character"]));
        Some(match method {
            "textDocument/completion" => {
                let word = features::typed_word(&a, at);
                let range = range(&a, &word);
                let typed = params["context"]["triggerCharacter"].as_str();
                if typed.is_some_and(|c| !features::triggers(&a, at, c)) {
                    return Some(json!([]));
                }
                let items: Vec<Value> = features::completions(p, &path, &a, at)
                    .into_iter()
                    .map(|i| {
                        json!({
                            "label": i.label,
                            "kind": i.kind,
                            "detail": (!i.detail.is_empty()).then_some(i.detail),
                            "documentation": (!i.doc.is_empty()).then_some(i.doc),
                            "filterText": i.filter,
                            "sortText": i.sort,
                            "insertTextFormat": if i.snippet { 2 } else { 1 },
                            "textEdit": {"range": range, "newText": i.insert},
                        })
                    })
                    .collect();
                json!({"isIncomplete": false, "items": items})
            }
            "textDocument/hover" => match features::hover(p, &path, &a, at) {
                Some(h) => json!({"contents": {"kind": "plaintext", "value": h.text},
                    "range": range(&a, &h.at)}),
                None => Value::Null,
            },
            "textDocument/definition" => {
                if a.spec().name == "errorlist" {
                    let line = &a.text[a.line(a.line_of(at))];
                    return Some(match features::error_position(p, &path, line) {
                        Some((f, line, character)) => {
                            let here = json!({"line": line, "character": character});
                            json!([{"uri": path_to_uri(&f), "range": {"start": here, "end": here}}])
                        }
                        None => json!([]),
                    });
                }
                match features::definition(p, &path, &a, at) {
                    Some((f, x, r)) => json!([{"uri": path_to_uri(&f), "range": range(&x, &r)}]),
                    None => json!([]),
                }
            }
            "textDocument/references" => {
                let own = params["context"]["includeDeclaration"].as_bool() != Some(false);
                let word = a.word_at(at);
                let def = p.definition(&path, &a, &word);
                let uses = p.uses(&path, &a, &word, false);
                uses.into_iter()
                    .filter(|(f, x, r)| {
                        own || def
                            .as_ref()
                            .is_none_or(|d| d.path != *f || x.symbols[d.symbol].at != *r)
                    })
                    .map(|(f, x, r)| json!({"uri": path_to_uri(&f), "range": range(&x, &r)}))
                    .collect()
            }
            "textDocument/documentHighlight" => {
                let word = a.word_at(at);
                p.uses(&path, &a, &word, true)
                    .into_iter()
                    .filter(|(f, _, _)| *f == path)
                    .map(|(_, x, r)| json!({"range": range(&x, &r), "kind": 1}))
                    .collect()
            }
            "textDocument/documentSymbol" => symbols(&a),
            "textDocument/signatureHelp" => match features::call(p, &path, &a, at) {
                Some(c) => {
                    let params: Vec<Value> = c.params.iter().map(|p| json!({"label": p})).collect();
                    json!({"signatures": [{"label": c.label, "documentation": c.doc,
                        "parameters": params}],
                        "activeSignature": 0, "activeParameter": c.active})
                }
                None => Value::Null,
            },
            "textDocument/prepareRename" => {
                let word = a.word_at(at);
                match p.definition(&path, &a, &word) {
                    Some(_) => json!({"range": range(&a, &word), "placeholder": a.text[word]}),
                    None => Value::Null,
                }
            }
            "textDocument/rename" => {
                let new = params["newName"].as_str().unwrap_or_default().trim();
                let word = a.word_at(at);
                let mut changes: HashMap<String, Vec<Value>> = HashMap::new();
                for (f, x, r) in p.uses(&path, &a, &word, false) {
                    // `$x` is written with its mark, wherever it is
                    let old = &x.text[r.clone()];
                    let marked = old.starts_with(|c| x.spec().sigil.contains(c));
                    let bare = new.trim_start_matches(|c| x.spec().sigil.contains(c));
                    let text = match marked {
                        true => format!("{}{bare}", old.chars().next().unwrap_or_default()),
                        false => bare.to_string(),
                    };
                    changes
                        .entry(path_to_uri(&f))
                        .or_default()
                        .push(json!({"range": range(&x, &r), "newText": text}));
                }
                json!({"changes": changes})
            }
            "textDocument/codeAction" => {
                let end = &params["range"]["end"];
                let start = &params["range"]["start"];
                let from = a.offset(number(&start["line"]), number(&start["character"]));
                let to = a.offset(number(&end["line"]), number(&end["character"]));
                let uri = path_to_uri(&path);
                let mut out: Vec<Value> = Vec::new();
                for d in a
                    .diags
                    .iter()
                    .filter(|d| d.at.start <= to && from <= d.at.end)
                {
                    if let Some(f) = &d.fix {
                        out.push(
                            json!({"title": f.title, "kind": "quickfix", "isPreferred": true,
                            "edit": {"changes": {uri.clone(): [
                                {"range": range(&a, &f.at), "newText": f.text}]}}}),
                        );
                    }
                }
                let fixes = a
                    .diags
                    .iter()
                    .filter_map(|d| d.fix.as_ref())
                    .collect::<Vec<_>>();
                if !out.is_empty() && fixes.len() > 1 {
                    let edits: Vec<Value> = fixes
                        .iter()
                        .map(|f| json!({"range": range(&a, &f.at), "newText": f.text}))
                        .collect();
                    out.push(
                        json!({"title": format!("Fix all {} problems like this", edits.len()),
                        "kind": "quickfix", "edit": {"changes": {uri: edits}}}),
                    );
                }
                Value::Array(out)
            }
            _ => {
                let ext = a.spec().include_ext;
                a.includes
                    .iter()
                    .filter_map(|i| {
                        let f = p.find_file(&path, &i.name, ext)?;
                        Some(json!({"range": range(&a, &i.at), "target": path_to_uri(&f)}))
                    })
                    .collect()
            }
        })
    }

    fn workspace_symbols(&mut self, query: &str) -> Value {
        self.catch_up();
        let query = query.to_lowercase();
        let mut languages: Vec<String> = self
            .project
            .open
            .values()
            .map(|o| o.language.clone())
            .collect();
        languages.sort();
        languages.dedup();
        let mut out = Vec::new();
        for l in languages {
            for f in self.project.files(&l).iter() {
                let Some(a) = self.project.load(f, &l) else {
                    continue;
                };
                for s in a.symbols.iter().filter(|s| listed(s)) {
                    if out.len() >= 1000 {
                        return Value::Array(out);
                    }
                    if s.name.to_lowercase().contains(&query) {
                        out.push(json!({"name": s.name, "kind": s.kind.symbol(),
                            "location": {"uri": path_to_uri(f), "range": range(&a, &s.at)}}));
                    }
                }
            }
        }
        Value::Array(out)
    }
}

fn capabilities() -> Value {
    json!({
        "textDocumentSync": {"openClose": true, "change": 1, "save": true},
        "completionProvider": {"triggerCharacters": TRIGGERS},
        "hoverProvider": true,
        "definitionProvider": true,
        "referencesProvider": true,
        "documentHighlightProvider": true,
        "documentSymbolProvider": true,
        "workspaceSymbolProvider": true,
        "signatureHelpProvider": {"triggerCharacters": ["(", ","]},
        "renameProvider": {"prepareProvider": true},
        "codeActionProvider": {"codeActionKinds": ["quickfix"]},
        "documentLinkProvider": {},
    })
}

fn range(a: &Analysis, r: &Range<usize>) -> Value {
    let p = |at: usize| {
        let (line, character) = a.position(at);
        json!({"line": line, "character": character})
    };
    json!({"start": p(r.start), "end": p(r.end)})
}

fn diagnostic(a: &Analysis, at: &Range<usize>, level: Level, message: &str) -> Value {
    json!({"range": range(a, at), "severity": level as u8, "message": message,
        "source": a.spec().title})
}

/// Whether the outline shows it: not the names inside functions.
fn listed(s: &analyze::Symbol) -> bool {
    !s.param && !s.implicit && !(s.scope.is_some() && s.kind.is_variable())
}

fn symbols(a: &Rc<Analysis>) -> Value {
    fn tree(
        a: &Analysis,
        children: &HashMap<Option<usize>, Vec<usize>>,
        of: Option<usize>,
        depth: u32,
    ) -> Value {
        let list = children.get(&of).map(Vec::as_slice).unwrap_or_default();
        list.iter()
            .map(|i| {
                let s = &a.symbols[*i];
                let end = s.full.end.max(s.at.end);
                let full = s.full.start.min(s.at.start)..end;
                let inner = if depth < 32 {
                    tree(a, children, Some(*i), depth + 1)
                } else {
                    json!([])
                };
                json!({"name": s.name, "kind": s.kind.symbol(),
                    "detail": s.args.as_ref().map(|x| format!("({x})")),
                    "range": range(a, &full), "selectionRange": range(a, &s.at),
                    "children": inner})
            })
            .collect()
    }
    let mut children: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (i, s) in a.symbols.iter().enumerate().filter(|(_, s)| listed(s)) {
        // a label belongs to its function
        let parent = s.scope.or(s.parent);
        children.entry(parent).or_default().push(i);
    }
    for list in children.values_mut() {
        list.sort_by_key(|i| a.symbols[*i].at.start);
    }
    tree(a, &children, None, 0)
}

#[cfg(test)]
mod tests;
