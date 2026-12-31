//! What a plugin may ask for. Every call of a plugin comes through
//! [`answer`], which checks it against what the user allowed.

use super::{document_info, Plugin};
use crate::app::App;
use crate::http_net;
use nex_core::Document;
use nex_plugin_api::manifest::Permission;
use nex_plugin_api::{Call, Decoration, Event, FileEntry, Reply, Selection, Text, TextEdit, Time};
use serde::Serialize;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

type Result<T> = std::result::Result<T, String>;

/// The longest file a plugin reads or writes, in bytes.
const MAX_FILE: usize = 32 << 20;
/// The most a plugin may keep with [`Call::Store`], as JSON.
const MAX_STORED: usize = 1 << 20;
/// The requests a plugin may have on their way.
const MAX_REQUESTS: usize = 8;
const MAX_REDIRECTS: usize = 10;

/// Answers a call of plugin `i`, JSON for JSON.
pub fn answer(app: &mut App, ctx: &egui::Context, i: usize, json: &[u8]) -> Vec<u8> {
    let reply = serde_json::from_slice::<Call>(json)
        .map_err(|e| format!("not a call of this plugin API: {e}"))
        .and_then(|call| {
            let p = &app.nexplugins.list[i];
            allowed(p, &call)?;
            run(app, ctx, i, call)
        });
    let reply = match reply {
        Ok(v) => Reply::Ok(v),
        Err(e) => Reply::Error(e),
    };
    serde_json::to_vec(&reply).unwrap_or_else(|_| br#"{"error":"no answer"}"#.to_vec())
}

/// Whether the call can be answered while no frame is drawn: it reads, or
/// changes only what the next frame shows of the plugin. Not those that need
/// the time of a frame, the clipboard, or that change documents.
#[cfg(target_arch = "wasm32")]
pub fn reads_only(json: &[u8]) -> bool {
    matches!(
        serde_json::from_slice(json),
        Ok(Call::Documents
            | Call::ActiveDocument
            | Call::Text { .. }
            | Call::Selections { .. }
            | Call::Setting { .. }
            | Call::Stored { .. }
            | Call::Store { .. }
            | Call::Time
            | Call::Log { .. }
            | Call::Decorate { .. }
            | Call::SetCommand { .. }
            | Call::SetPanel { .. })
    )
}

/// The permission `call` needs. Network requests are checked with their
/// address, in [`Request::send`].
fn needs(call: &Call) -> Option<Permission> {
    Some(match call {
        Call::Documents
        | Call::ActiveDocument
        | Call::Text { .. }
        | Call::Selections { .. }
        | Call::Select { .. }
        | Call::Reveal { .. }
        | Call::Decorate { .. } => Permission::DocumentsRead,
        Call::Edit { .. } | Call::NewDocument { .. } => Permission::DocumentsWrite,
        Call::ListFiles { .. } | Call::ReadFile { .. } | Call::OpenFile { .. } => {
            Permission::WorkspaceRead
        }
        Call::WriteFile { .. } => Permission::WorkspaceWrite,
        Call::Copy { .. } => Permission::ClipboardWrite,
        // named one by one: a new call has to be thought about here
        Call::Log { .. }
        | Call::Notify { .. }
        | Call::Message { .. }
        | Call::SetPanel { .. }
        | Call::ShowPanel { .. }
        | Call::SetCommand { .. }
        | Call::Setting { .. }
        | Call::SetSetting { .. }
        | Call::Stored { .. }
        | Call::Store { .. }
        | Call::Http { .. }
        | Call::Time
        | Call::Timer { .. } => return None,
    })
}

fn allowed(p: &Plugin, call: &Call) -> Result<()> {
    match needs(call) {
        Some(need) if !p.may(&need) => Err(refusal(p, &need)),
        _ => Ok(()),
    }
}

fn refusal(p: &Plugin, need: &Permission) -> String {
    if p.manifest.permissions.contains(need) {
        format!(
            "{} is not allowed to do this ({need}). Plugins > NotepadEX Plugins changes that.",
            p.manifest.name
        )
    } else {
        format!("plugin.toml does not ask for the permission \"{need}\"")
    }
}

fn json(v: impl Serialize) -> Result<Value> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

fn run(app: &mut App, ctx: &egui::Context, i: usize, call: Call) -> Result<Value> {
    const DONE: Result<Value> = Ok(Value::Null);
    match call {
        Call::Log { text } => {
            app.nexplugins.list[i].write_log(&text);
            DONE
        }
        Call::Notify { text } => {
            let line: String = text
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(300)
                .collect();
            app.notify(ctx, line);
            DONE
        }
        Call::Message { title, text } => {
            let p = &app.nexplugins.list[i];
            if p.working != Some(true) {
                return Err("a message box only answers a command or a panel".into());
            }
            // the box says who speaks
            let title = format!("{}: {title}", p.manifest.name);
            app.dialogs.message(title, text);
            DONE
        }
        Call::Documents => {
            let all: Vec<_> = (0..app.tabs.len())
                .filter(|&t| !app.tabs[t].split.shadow)
                .map(|t| document_info(app, t))
                .collect();
            json(all)
        }
        Call::ActiveDocument => {
            let active = app.active.min(app.tabs.len() - 1);
            json(document_info(
                app,
                crate::views::document_index(app, active),
            ))
        }
        Call::Text {
            document,
            start,
            end,
        } => {
            let doc = &app.tabs[readable(app, document)?].doc;
            let (a, b) = range(doc, start.unwrap_or(0), end.unwrap_or(doc.len_bytes()))?;
            json(Text {
                text: doc.slice(a, b),
                revision: doc.revision(),
            })
        }
        Call::Selections { document } => {
            let doc = &app.tabs[find(app, document)?].doc;
            let to = |s: &nex_core::Selection| Selection {
                anchor: doc.char_to_offset(s.anchor),
                caret: doc.char_to_offset(s.caret),
            };
            json(doc.selections().iter().map(to).collect::<Vec<_>>())
        }
        Call::Select {
            document,
            selections,
        } => {
            let t = find(app, document)?;
            let tab = &mut app.tabs[t];
            let mut all = Vec::new();
            for s in &selections {
                all.push(nex_core::Selection {
                    anchor: position(&tab.doc, s.anchor)?,
                    caret: position(&tab.doc, s.caret)?,
                });
            }
            if all.is_empty() {
                return Err("no selection".into());
            }
            let main = all.remove(0);
            tab.view.rect = None;
            tab.doc.set_selections(main, all);
            DONE
        }
        Call::Reveal {
            document,
            position: at,
        } => {
            let t = find(app, document)?;
            let at = position(&app.tabs[t].doc, at)?;
            app.activate(t);
            let tab = &mut app.tabs[t];
            tab.view.rect = None;
            tab.doc.set_caret(at, false);
            tab.view.reveal_caret = true;
            tab.view.focus = true;
            ctx.request_repaint();
            DONE
        }
        Call::Edit {
            document,
            revision,
            edits,
        } => {
            let t = readable(app, document)?;
            let tab = &mut app.tabs[t];
            if tab.view.read_only {
                return Err(crate::said!("{} is read-only", tab.name()));
            }
            if revision.is_some_and(|r| r != tab.doc.revision()) {
                return Err("the document has changed in the meantime".into());
            }
            tab.view.rect = None;
            edit(&mut tab.doc, edits)?;
            ctx.request_repaint();
            json(tab.doc.revision())
        }
        Call::NewDocument { text } => {
            app.new_document();
            let t = app.active;
            app.tabs[t].doc.insert(&text);
            app.tabs[t].doc.set_caret(0, false);
            json(document_info(app, t))
        }
        Call::Decorate {
            document,
            set,
            decorations,
        } => decorate(app, ctx, i, document, &set, decorations),
        Call::SetPanel { panel, content } => {
            content.check()?;
            let n = panel_number(app, i, &panel)?;
            app.nexplugins.list[i].panels[n].content = Some(content.into());
            ctx.request_repaint();
            DONE
        }
        Call::ShowPanel { panel } => {
            let n = panel_number(app, i, &panel)?;
            app.panels.show(app.nexplugins.list[i].panels[n].panel);
            DONE
        }
        Call::SetCommand {
            command,
            enabled,
            checked,
        } => {
            let p = &mut app.nexplugins.list[i];
            let n = p.manifest.commands.iter().position(|c| c.id == command);
            let c = n
                .and_then(|n| p.commands.get_mut(n))
                .ok_or_else(|| format!("plugin.toml has no command \"{command}\""))?;
            c.enabled = enabled.unwrap_or(c.enabled);
            c.checked = checked.unwrap_or(c.checked);
            DONE
        }
        Call::Setting { key } => app.nexplugins.list[i]
            .setting(&key)
            .ok_or_else(|| format!("plugin.toml has no setting \"{key}\"")),
        Call::SetSetting { key, value } => {
            let p = &mut app.nexplugins.list[i];
            let def = p.manifest.settings.iter().find(|s| s.key == key);
            let def = def.ok_or_else(|| format!("plugin.toml has no setting \"{key}\""))?;
            if !def.accepts(&value) {
                return Err(format!("setting \"{key}\" cannot be {value}"));
            }
            if p.entry.settings.get(&key) != Some(&value) {
                p.entry.settings.insert(key, value);
                app.nexplugins.save();
            }
            DONE
        }
        Call::Stored { key } => Ok(stored(&mut app.nexplugins.list[i])
            .get(&key)
            .cloned()
            .unwrap_or(Value::Null)),
        Call::Store { key, value } => {
            let p = &mut app.nexplugins.list[i];
            let map = stored(p);
            let before = map.get(&key).cloned();
            if value.is_null() {
                map.remove(&key);
            } else {
                map.insert(key.clone(), value);
            }
            if serde_json::to_string(&*map).map_or(0, |t| t.len()) > MAX_STORED {
                match before {
                    Some(v) => map.insert(key, v),
                    None => map.remove(&key),
                };
                return Err("a plugin can store 1 MB at most".into());
            }
            p.stored_changed = true;
            DONE
        }
        Call::ListFiles { path } => json(files::list(&app.panels.folders, &path)?),
        Call::ReadFile { path } => json(files::read(&app.panels.folders, &path)?),
        Call::WriteFile { path, text } => {
            files::write(&app.panels.folders, &path, &text)?;
            DONE
        }
        Call::OpenFile { path } => {
            let path = files::resolve(&app.panels.folders, &path)?;
            if !path.is_file() {
                return Err(format!("there is no file {}", path.display()));
            }
            app.open_path(&path);
            DONE
        }
        Call::Copy { text } => {
            ctx.copy_text(text);
            DONE
        }
        Call::Http {
            method,
            url,
            headers,
            body,
        } => {
            if app.nexplugins.list[i].requests.len() >= MAX_REQUESTS {
                return Err(format!("{MAX_REQUESTS} requests are on their way already"));
            }
            app.nexplugins.next_request += 1;
            let id = app.nexplugins.next_request;
            let prepared = nex_http::Prepared {
                method: method.to_ascii_uppercase(),
                url,
                headers,
                body: body.into_bytes(),
                // each address is checked, and the user's cookies are not
                // the plugin's
                no_redirect: true,
                no_cookies: true,
                timeout: Some(60.0),
                ..Default::default()
            };
            let p = &app.nexplugins.list[i];
            let r = Request::send(p, id, prepared, 0, ctx.clone())?;
            app.nexplugins.list[i].requests.push(r);
            json(id)
        }
        Call::Time => {
            let secs = crate::platform::clock_secs();
            let (y, m, d) = crate::commands::civil_from_days(secs.div_euclid(86_400));
            let s = secs.rem_euclid(86_400);
            json(Time {
                local_seconds: secs,
                local: format!(
                    "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
                    s / 3600,
                    s / 60 % 60,
                    s % 60
                ),
            })
        }
        Call::Timer { id, millis } => {
            let at = ctx.input(|i| i.time) + f64::from(millis.max(20)) / 1000.0;
            let timers = &mut app.nexplugins.list[i].timers;
            timers.retain(|(t, _)| *t != id);
            if timers.len() >= 100 {
                return Err("100 timers are running already".into());
            }
            timers.push((id, at));
            DONE
        }
    }
}

// ----- documents ------------------------------------------------------------

fn find(app: &App, document: u64) -> Result<usize> {
    app.tabs
        .iter()
        .position(|t| t.id == document && !t.split.shadow)
        .ok_or_else(|| "the document is closed".into())
}

/// The tab of a document whose text plugins may see: what is behind a
/// password stays there.
fn readable(app: &App, document: u64) -> Result<usize> {
    let t = find(app, document)?;
    if app.tabs[t].doc.is_encrypted() {
        return Err(format!(
            "{} is password-protected: plugins cannot read it",
            app.tabs[t].name()
        ));
    }
    if app.tabs[t].doc.is_outside() {
        return Err(format!(
            "{} is too large: its text is not in memory",
            app.tabs[t].name()
        ));
    }
    Ok(t)
}

/// The char index of byte `offset`.
fn position(doc: &Document, offset: usize) -> Result<usize> {
    let pos = doc.byte_to_pos(offset);
    if doc.char_to_offset(pos) == offset {
        Ok(pos)
    } else if offset > doc.len_bytes() {
        Err(format!("position {offset} is past the end of the text"))
    } else {
        Err(format!("position {offset} is inside a character"))
    }
}

fn range(doc: &Document, start: usize, end: usize) -> Result<(usize, usize)> {
    if start > end {
        return Err(format!("the range {start}..{end} ends before it starts"));
    }
    Ok((position(doc, start)?, position(doc, end)?))
}

/// Makes the edits in one undo step; all or none. The selections stay on
/// the text they were on.
fn edit(doc: &mut Document, edits: Vec<TextEdit>) -> Result<()> {
    let mut all = Vec::with_capacity(edits.len());
    for e in edits {
        let (a, b) = range(doc, e.start, e.end)?;
        all.push((a, b, e.text));
    }
    // stable: insertions at one place keep their order
    all.sort_by_key(|e| (e.0, e.1));
    if let Some(w) = all.windows(2).find(|w| w[1].0 < w[0].1) {
        return Err(format!(
            "two edits overlap, at {}",
            doc.char_to_offset(w[1].0)
        ));
    }
    if all.is_empty() {
        return Ok(());
    }
    let mut selections = doc.selections();
    doc.begin_undo_group();
    // from the end on, so that the positions before stay right
    for (a, b, text) in all.iter().rev() {
        let before = doc.len_chars();
        doc.replace_range(*a, *b, text);
        // chars that came, as the document counts them
        let new_end = doc.len_chars() + b - before;
        let moved = |p: usize| {
            if p >= *b {
                p - b + new_end
            } else if p > *a {
                new_end
            } else {
                p
            }
        };
        for s in &mut selections {
            s.anchor = moved(s.anchor);
            s.caret = moved(s.caret);
        }
    }
    let main = selections.remove(0);
    doc.set_selections(main, selections);
    doc.end_undo_group();
    Ok(())
}

fn decorate(
    app: &mut App,
    ctx: &egui::Context,
    i: usize,
    document: u64,
    set: &str,
    decorations: Vec<Decoration>,
) -> Result<Value> {
    if decorations.len() > super::panel::MAX_DECORATIONS {
        return Err(format!(
            "a set has {} decorations at most",
            super::panel::MAX_DECORATIONS
        ));
    }
    let t = find(app, document)?;
    let doc = &app.tabs[t].doc;
    let lines = doc.len_lines();
    let mut ranges = Vec::with_capacity(decorations.len());
    for d in &decorations {
        ranges.push(match d {
            Decoration::Range { start, end, .. } => range(doc, *start, *end)?,
            Decoration::Line { line, .. } if *line < lines => {
                let at = doc.line_start(*line);
                (at, at)
            }
            Decoration::Line { line, .. } => return Err(format!("there is no line {line}")),
        });
    }
    let plugin = app.nexplugins.list[i].manifest.id.clone();
    let number = app
        .nexplugins
        .decorations
        .set(document, &plugin, set, decorations)?;
    app.tabs[t].doc.set_ranges(number, &ranges);
    ctx.request_repaint();
    Ok(Value::Null)
}

fn panel_number(app: &App, i: usize, panel: &str) -> Result<usize> {
    let p = &app.nexplugins.list[i];
    p.manifest
        .panels
        .iter()
        .position(|d| d.id == panel)
        .filter(|n| *n < p.panels.len())
        .ok_or_else(|| format!("plugin.toml has no panel \"{panel}\""))
}

/// What the plugin stored, read the first time.
fn stored(p: &mut Plugin) -> &mut serde_json::Map<String, Value> {
    if p.stored.is_none() {
        let kept = super::store::read(&format!("{}.json", p.manifest.id));
        p.stored = kept.and_then(|b| serde_json::from_slice(&b).ok());
    }
    p.stored.get_or_insert_default()
}

// ----- files of the workspace -----------------------------------------------

mod files {
    use super::*;

    /// The file `path` names: the name of a folder of the workspace, then
    /// the way from there. It stays in that folder, links included.
    pub fn resolve(folders: &[PathBuf], path: &str) -> Result<PathBuf> {
        if crate::platform::IS_WEB {
            return Err("the web app has no workspace folders".into());
        }
        let mut parts = path.split('/');
        let name = parts.next().unwrap_or("");
        let root = folders
            .iter()
            .find(|f| name_of(f) == name)
            .ok_or_else(|| format!("the workspace has no folder \"{name}\""))?;
        let root =
            nex_core::fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
        let mut full = root.clone();
        for part in parts.filter(|p| !p.is_empty()) {
            let plain = matches!(
                Path::new(part).components().collect::<Vec<_>>()[..],
                [Component::Normal(_)]
            );
            // no "..", drives or streams ("x:y"), nor names Windows trims
            if !plain || part.contains(['\\', ':', '\0']) || part.ends_with(['.', ' ']) {
                return Err(format!("\"{part}\" cannot be in a path"));
            }
            full.push(part);
        }
        // where the part that exists leads
        let mut there = full.as_path();
        let real = loop {
            if there.symlink_metadata().is_ok() {
                break nex_core::fs::canonicalize(there).map_err(|e| format!("{path}: {e}"))?;
            }
            there = there.parent().ok_or("not a path")?;
        };
        if !real.starts_with(&root) {
            return Err(format!("{path} leads out of the workspace"));
        }
        Ok(match full.strip_prefix(there) {
            Ok(rest) if rest.as_os_str().is_empty() => real,
            Ok(rest) => real.join(rest),
            Err(_) => return Err(crate::native_lang::ui("not a path").into_owned()),
        })
    }

    fn name_of(folder: &Path) -> String {
        folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn list(folders: &[PathBuf], path: &str) -> Result<Vec<FileEntry>> {
        if path.is_empty() {
            return Ok(folders
                .iter()
                .map(|f| FileEntry {
                    path: name_of(f),
                    folder: true,
                })
                .collect());
        }
        let dir = resolve(folders, path)?;
        let read = std::fs::read_dir(&dir).map_err(|e| format!("{path}: {e}"))?;
        let mut out: Vec<FileEntry> = read
            .flatten()
            .map(|e| FileEntry {
                path: format!(
                    "{}/{}",
                    path.trim_end_matches('/'),
                    e.file_name().to_string_lossy()
                ),
                folder: e.path().is_dir(),
            })
            .collect();
        out.sort_by(|a, b| (!a.folder, &a.path).cmp(&(!b.folder, &b.path)));
        Ok(out)
    }

    pub fn read(folders: &[PathBuf], path: &str) -> Result<String> {
        let file = resolve(folders, path)?;
        let meta = std::fs::metadata(&file).map_err(|e| format!("{path}: {e}"))?;
        // not a device or a pipe, which may never end
        if !meta.is_file() {
            return Err(format!("{path} is not a file"));
        }
        if meta.len() > MAX_FILE as u64 {
            return Err(format!("{path} is larger than 32 MB"));
        }
        let bytes = std::fs::read(&file).map_err(|e| format!("{path}: {e}"))?;
        if nex_core::age::is_encrypted(&bytes) {
            return Err(crate::said!("{path} is password-protected"));
        }
        Ok(Document::from_bytes(&bytes).text())
    }

    pub fn write(folders: &[PathBuf], path: &str, text: &str) -> Result<()> {
        if text.len() > MAX_FILE {
            return Err("a plugin writes 32 MB at most".into());
        }
        let file = resolve(folders, path)?;
        // what is in there runs as programs (git's hooks) or decides what
        // plugins may do
        let git = file
            .components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case(".git"));
        if git || in_settings(&file) {
            return Err(format!("plugins cannot write to {path}"));
        }
        if file.is_dir() {
            return Err(crate::said!("{path} is a folder"));
        }
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{path}: {e}"))?;
        }
        nex_core::safe_write::write(&file, text).map_err(|e| format!("{path}: {e}"))
    }

    /// Whether `file` is one of NotepadEX's own settings.
    fn in_settings(file: &Path) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dirs = [crate::app::config_dir(), crate::app::local_config_dir()];
            dirs.iter().any(|d| {
                file.starts_with(nex_core::fs::canonicalize(d).unwrap_or_else(|_| d.clone()))
            })
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = file;
            true
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn plugins_stay_in_the_workspace() {
            let tmp = std::env::temp_dir().join(format!("nex-plugin-files-{}", std::process::id()));
            let root = tmp.join("project");
            std::fs::create_dir_all(root.join("src")).unwrap();
            std::fs::create_dir_all(root.join(".git/hooks")).unwrap();
            std::fs::write(tmp.join("secret"), "s").unwrap();
            let folders = [root.clone()];
            write(&folders, "project/src/new/a.txt", "héllo").unwrap();
            assert_eq!(read(&folders, "project/src/new/a.txt").unwrap(), "héllo");
            let names: Vec<_> = list(&folders, "project")
                .unwrap()
                .into_iter()
                .map(|f| f.path)
                .collect();
            assert_eq!(names, ["project/.git", "project/src"]);
            assert!(list(&folders, "").unwrap()[0].folder);
            for bad in [
                "secret",
                "../secret",
                "project/../secret",
                "project/src/../../secret",
                "project/..\\secret",
                "project/C:x",
                "project/a.",
                "/etc/passwd",
                "other/x",
            ] {
                assert!(read(&folders, bad).is_err(), "{bad}");
                assert!(write(&folders, bad, "x").is_err(), "{bad}");
            }
            for hook in ["project/.git/hooks/post-commit", "project/.GIT/config"] {
                assert!(write(&folders, hook, "x").is_err(), "{hook}");
            }
            assert!(write(&folders, "project/src", "x").is_err());
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&tmp, root.join("out")).unwrap();
                std::os::unix::fs::symlink(tmp.join("new"), root.join("dangling")).unwrap();
                assert!(read(&folders, "project/out/secret").is_err());
                assert!(write(&folders, "project/out/new", "x").is_err());
                assert!(write(&folders, "project/dangling", "x").is_err());
            }
            assert_eq!(std::fs::read_to_string(tmp.join("secret")).unwrap(), "s");
            assert!(!tmp.join("new").exists());
            std::fs::remove_dir_all(&tmp).unwrap();
        }
    }
}

// ----- requests -------------------------------------------------------------

/// A request on its way.
pub struct Request {
    id: u64,
    call: http_net::Call,
    /// As it was sent, to follow a redirect.
    sent: nex_http::Prepared,
    redirects: usize,
    ctx: egui::Context,
}

/// Whether plugin `p` may talk to `url`.
fn check_url(p: &Plugin, url: &str) -> Result<url::Url> {
    let u = url::Url::parse(url).map_err(|e| format!("{url}: {e}"))?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err(format!("{url}: only http and https"));
    }
    let host = u.host_str().ok_or_else(|| crate::said!("{url}: no host"))?;
    let asked = |n: &&Permission| n.allows_host(host);
    match p.manifest.permissions.iter().find(asked) {
        _ if p
            .manifest
            .permissions
            .iter()
            .any(|n| n.allows_host(host) && p.may(n)) =>
        {
            Ok(u)
        }
        Some(need) => Err(refusal(p, need)),
        None => Err(refusal(p, &Permission::Network(host.to_string()))),
    }
}

impl Request {
    fn send(
        p: &Plugin,
        id: u64,
        sent: nex_http::Prepared,
        redirects: usize,
        ctx: egui::Context,
    ) -> Result<Request> {
        check_url(p, &sent.url)?;
        if !sent.method.bytes().all(|b| b.is_ascii_uppercase()) || sent.method.is_empty() {
            return Err(format!("\"{}\" is not a method", sent.method));
        }
        for (name, value) in &sent.headers {
            let ok = !name.is_empty()
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !value.contains(['\r', '\n', '\0'])
                // the server is the one that was checked
                && !name.eq_ignore_ascii_case("host");
            if !ok {
                return Err(format!("the header \"{name}\" cannot be sent"));
            }
        }
        let wake = ctx.clone();
        let call = <http_net::Client as Default>::default()
            .send(sent.clone(), move || wake.request_repaint());
        Ok(Request {
            id,
            call,
            sent,
            redirects,
            ctx,
        })
    }

    pub fn cancel(&self) {
        self.call.cancel();
    }

    /// The request a redirect leads to, or `None` when `r` is the answer.
    fn redirect(&self, r: &nex_http::Response) -> Result<Option<nex_http::Prepared>> {
        let Some(to) = r
            .header("location")
            .filter(|_| matches!(r.status, 301 | 302 | 303 | 307 | 308))
        else {
            return Ok(None);
        };
        if self.redirects >= MAX_REDIRECTS {
            return Err(format!("more than {MAX_REDIRECTS} redirects"));
        }
        let from = url::Url::parse(&self.sent.url).map_err(|e| e.to_string())?;
        let next = from.join(to).map_err(|e| format!("{to}: {e}"))?;
        let mut p = self.sent.clone();
        if r.status == 303 && p.method != "HEAD"
            || matches!(r.status, 301 | 302) && p.method == "POST"
        {
            p.method = "GET".into();
            p.body.clear();
            p.headers
                .retain(|(n, _)| !n.to_ascii_lowercase().starts_with("content-"));
        }
        if next.origin() != from.origin() {
            p.headers
                .retain(|(n, _)| !nex_http::prepare::is_secret_header(n));
        }
        p.url = next.into();
        Ok(Some(p))
    }
}

/// Tells plugin `i` about the requests that were answered.
pub fn poll_requests(app: &mut App, i: usize) {
    let p = &mut app.nexplugins.list[i];
    let mut n = 0;
    while n < p.requests.len() {
        let Some(outcome) = p.requests[n].call.poll() else {
            n += 1;
            continue;
        };
        let r = p.requests.remove(n);
        let next = match &outcome {
            Ok(resp) => r.redirect(resp),
            Err(_) => Ok(None),
        };
        // a redirect is a request of its own, to a server that is checked
        let next = next.and_then(|next| {
            next.map(|to| Request::send(p, r.id, to, r.redirects + 1, r.ctx.clone()))
                .transpose()
        });
        let outcome = match next {
            Ok(Some(again)) => {
                p.requests.push(again);
                continue;
            }
            Ok(None) => outcome,
            Err(e) => Err(format!("the server redirects: {e}")),
        };
        let event = match outcome {
            Ok(resp) => Event::HttpResponse {
                request: r.id,
                status: resp.status,
                body: resp.text(),
                headers: resp.headers,
                error: None,
            },
            Err(e) => Event::HttpResponse {
                request: r.id,
                status: 0,
                headers: Vec::new(),
                body: String::new(),
                error: Some(e),
            },
        };
        p.queue(event, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nex_plugin_api::manifest::Manifest;

    fn plugin(permissions: &[&str], granted: &[&str]) -> Plugin {
        let toml = format!(
            "id = \"p\"\nname = \"P\"\nversion = \"1\"\napi = 1\npermissions = {permissions:?}"
        );
        let to = |s: &&str| Permission::try_from(s.to_string()).unwrap();
        let entry = super::super::store::Entry {
            enabled: true,
            asked: permissions.iter().map(to).collect(),
            granted: granted.iter().map(to).collect(),
            ..Default::default()
        };
        Plugin::new(Manifest::parse(&toml).unwrap(), entry)
    }

    #[test]
    fn calls_need_their_permission() {
        let p = plugin(&["documents:read", "documents:write"], &["documents:read"]);
        assert!(allowed(&p, &Call::Documents).is_ok());
        assert!(allowed(&p, &Call::Time).is_ok());
        let write = Call::NewDocument {
            text: String::new(),
        };
        let e = allowed(&p, &write).unwrap_err();
        assert!(e.contains("not allowed"), "{e}");
        let e = allowed(&p, &Call::ReadFile { path: "a".into() }).unwrap_err();
        assert!(e.contains("does not ask"), "{e}");
    }

    #[test]
    fn requests_go_to_the_allowed_hosts() {
        let p = plugin(&["network:a.com", "network:b.com"], &["network:a.com"]);
        assert!(check_url(&p, "https://a.com/x").is_ok());
        for bad in [
            "https://b.com/",
            "https://a.com.evil.org/",
            "https://a.com@evil.org/",
            "file:///etc/passwd",
            "nonsense",
        ] {
            assert!(check_url(&p, bad).is_err(), "{bad}");
        }
    }

    fn at(start: usize, end: usize, text: &str) -> TextEdit {
        TextEdit {
            start,
            end,
            text: text.into(),
        }
    }

    #[test]
    fn edits_are_one_step_and_keep_the_caret() {
        let mut d = Document::from_bytes("é one two".as_bytes());
        // before "two": char 6, byte 7
        d.set_caret(6, false);
        edit(&mut d, vec![at(7, 10, "2"), at(3, 6, "eins")]).unwrap();
        assert_eq!(d.text(), "é eins 2");
        assert_eq!(d.sel.caret, 7);
        d.undo();
        assert_eq!(d.text(), "é one two");
        // refused as a whole
        for bad in [
            vec![at(0, 0, "x"), at(1, 2, "")],
            vec![at(3, 6, "a"), at(5, 7, "b")],
            vec![at(0, 99, "")],
            vec![at(6, 3, "")],
        ] {
            assert!(edit(&mut d, bad).is_err());
            assert_eq!(d.text(), "é one two");
        }
    }

    #[test]
    fn insertions_at_one_place_keep_their_order() {
        let mut d = Document::from_bytes(b"x");
        edit(&mut d, vec![at(0, 0, "a"), at(0, 0, "b")]).unwrap();
        assert_eq!(d.text(), "abx");
    }
}
