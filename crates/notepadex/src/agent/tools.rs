//! The agent's tools: Zed's file tools (`read_file`, `write_file`,
//! `edit_file`, `list_directory`, `find_path`, `grep`, `create_directory`,
//! `copy_path`, `move_path`, `delete_path`), working in the project, and
//! the editor tools of the MCP server ([`crate::mcp::tools`]) for the open
//! documents, untitled ones included.
//!
//! The project is what Folder as Workspace shows; without it, the folders
//! of the open files. Paths start with a root folder's name, as in Zed
//! (`notepadex/src/main.rs`); a path relative to the only root, and an
//! absolute path, work too.

use crate::app::App;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Zed's agent profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Profile {
    /// Every tool.
    #[default]
    Write,
    /// Tools that only look.
    Ask,
    /// No tools: a plain chat.
    Minimal,
}

impl Profile {
    pub const ALL: [Profile; 3] = [Profile::Write, Profile::Ask, Profile::Minimal];

    pub fn name(self) -> &'static str {
        match self {
            Profile::Write => "Write",
            Profile::Ask => "Ask",
            Profile::Minimal => "Minimal",
        }
    }

    pub fn from_name(s: &str) -> Profile {
        Profile::ALL
            .into_iter()
            .find(|p| p.name().eq_ignore_ascii_case(s))
            .unwrap_or_default()
    }

    pub fn description(self) -> &'static str {
        match self {
            Profile::Write => "Reads, edits and creates files",
            Profile::Ask => "Reads and searches; changes nothing",
            Profile::Minimal => "Chat only, no tools",
        }
    }

    pub fn allows(self, tool: &str) -> bool {
        match self {
            Profile::Write => true,
            Profile::Ask => !writes(tool),
            Profile::Minimal => false,
        }
    }
}

/// Zed's file tools that change files.
const FILE_WRITES: &[&str] = &[
    "write_file",
    "edit_file",
    "create_directory",
    "copy_path",
    "move_path",
    "delete_path",
];

/// The MCP server's tools the agent leaves out (Zed's agent has no menu
/// commands).
const LEFT_OUT: &[&str] = &["run_command", "list_commands", "close_document"];

/// The editor's tools a job in its own copy of the project does not have:
/// they change the user's documents, or what is in front of the user.
const NOT_IN_COPIES: &[&str] = &[
    "open_file",
    "new_document",
    "activate_document",
    "select_range",
    "create_file",
    "replace_text",
    "insert_text",
    "replace_selection",
    "set_document_text",
    "save_document",
];

/// Whether a job in its own copy of the project has the tool.
pub fn in_copies(name: &str) -> bool {
    !NOT_IN_COPIES.contains(&name)
}

/// Whether a tool changes documents or files: it asks first.
pub fn writes(name: &str) -> bool {
    FILE_WRITES.contains(&name) || crate::mcp::tools::CHANGING.contains(&name)
}

const PATH: &str = "The path in the project: it starts with one of the project's root folders (for example `myproject/src/main.rs`). An absolute path also works.";

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": name,
            "description": description,
            "parameters": { "type": "object", "properties": properties, "required": required },
        }
    })
}

/// Zed's file tools.
fn file_tools() -> Vec<Value> {
    vec![
        tool(
            "read_file",
            "Reads the content of a file in the project (unsaved changes of an open file included). Each line is prefixed with its number right-aligned in 6 characters and a tab; strip that prefix when you quote lines in edit_file. Optionally only start_line..=end_line.",
            json!({
                "path": { "type": "string", "description": PATH },
                "start_line": { "type": "integer", "minimum": 1, "description": "First line to read (from 1)." },
                "end_line": { "type": "integer", "minimum": 1, "description": "Last line to read, included." }
            }),
            &["path"],
        ),
        tool(
            "write_file",
            "Creates a new file, or overwrites an existing file with completely new contents, and opens it in NotepadEX. Missing folders are created. To make granular edits to an existing file, prefer edit_file. Before creating a file, check with list_directory that the folder is the right place.",
            json!({
                "path": { "type": "string", "description": PATH },
                "content": { "type": "string", "description": "The whole content of the file." }
            }),
            &["path", "content"],
        ),
        tool(
            "edit_file",
            "Applies edits to an existing file and opens it in NotepadEX. Read the file with read_file first. Each edit replaces old_text, which must occur exactly once in the file (give enough surrounding lines to make it unique), with new_text. To create a file or replace all of it, use write_file.",
            json!({
                "path": { "type": "string", "description": PATH },
                "edits": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "old_text": { "type": "string", "description": "The exact text to replace, without line number prefixes." },
                            "new_text": { "type": "string", "description": "The text to put in its place." }
                        },
                        "required": ["old_text", "new_text"]
                    }
                }
            }),
            &["path", "edits"],
        ),
        tool(
            "list_directory",
            "Lists the folders and files in a folder of the project. Give a root folder's name to list it. Prefer grep or find_path to search.",
            json!({ "path": { "type": "string", "description": PATH } }),
            &["path"],
        ),
        tool(
            "find_path",
            "Finds file paths in the project that match a glob such as \"**/*.rs\" or \"src/**/*.ts\", sorted alphabetically, 50 a page (offset for the next pages). Prefer grep to find symbols.",
            json!({
                "glob": { "type": "string", "description": "The glob to match against every path in the project." },
                "offset": { "type": "integer", "minimum": 0, "description": "How many matches to skip. Default 0." }
            }),
            &["glob"],
        ),
        tool(
            "grep",
            "Searches the contents of the project's files with a regular expression, 20 matches a page (offset for the next pages). Pass include_pattern (a glob) to narrow the files. Never use it to search for paths.",
            json!({
                "regex": { "type": "string", "description": "The regular expression to find in the files' content." },
                "include_pattern": { "type": "string", "description": "A glob of the paths to search, such as \"**/*.rs\"." },
                "offset": { "type": "integer", "minimum": 0 },
                "case_sensitive": { "type": "boolean", "description": "Default false." }
            }),
            &["regex"],
        ),
        tool(
            "create_directory",
            "Creates a folder at the path, with every missing parent folder.",
            json!({ "path": { "type": "string", "description": PATH } }),
            &["path"],
        ),
        tool(
            "copy_path",
            "Copies a file or folder (with its contents) in the project to a new path.",
            json!({
                "source_path": { "type": "string", "description": PATH },
                "destination_path": { "type": "string", "description": PATH }
            }),
            &["source_path", "destination_path"],
        ),
        tool(
            "move_path",
            "Moves or renames a file or folder in the project, without changing its contents.",
            json!({
                "source_path": { "type": "string", "description": PATH },
                "destination_path": { "type": "string", "description": PATH }
            }),
            &["source_path", "destination_path"],
        ),
        tool(
            "delete_path",
            "Deletes a file or folder (with its contents) in the project. It goes to the Recycle Bin (the trash).",
            json!({ "path": { "type": "string", "description": PATH } }),
            &["path"],
        ),
    ]
}

/// The tools of a profile, in Ollama's form.
pub fn definitions(profile: Profile) -> Vec<Value> {
    let mcp = crate::mcp::tools::definitions()
        .into_iter()
        .filter_map(|t| {
            let name = t["name"].as_str()?.to_string();
            if LEFT_OUT.contains(&name.as_str()) {
                return None;
            }
            Some(json!({
                "type": "function",
                "function": {
                    "name": name,
                    "description": t["description"],
                    "parameters": t["inputSchema"],
                }
            }))
        });
    file_tools()
        .into_iter()
        .chain(mcp)
        .filter(|t| profile.allows(t["function"]["name"].as_str().unwrap_or_default()))
        .collect()
}

/// The root folders the agent's thread works in: the project's, or their
/// copies.
pub fn roots(app: &App) -> Vec<PathBuf> {
    let trees = &app.agent.thread.trees;
    project_roots(app)
        .iter()
        .map(|r| super::copies::mapped(trees, r))
        .collect()
}

/// The project's root folders.
pub fn project_roots(app: &App) -> Vec<PathBuf> {
    if !app.panels.folders.is_empty() {
        return app.panels.folders.clone();
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for t in &app.tabs {
        if let Some(dir) = t.doc.path.as_ref().and_then(|p| p.parent()) {
            if !out.iter().any(|r| dir.starts_with(r)) {
                out.retain(|r| !r.starts_with(dir));
                out.push(dir.to_path_buf());
            }
        }
    }
    out
}

fn root_name(root: &Path) -> String {
    root.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string())
}

/// A project path to a path on disk.
pub fn resolve(roots: &[PathBuf], path: &str) -> Result<PathBuf, String> {
    let p = path.trim().replace('\\', "/");
    let p = p.trim_start_matches("./");
    if p.is_empty() {
        return Err("The path is empty.".into());
    }
    let as_given = PathBuf::from(path.trim());
    if as_given.is_absolute() {
        return Ok(as_given);
    }
    let first = p.split('/').next().unwrap_or_default();
    if let Some(r) = roots.iter().find(|r| root_name(r) == first) {
        let rest = p[first.len()..].trim_start_matches('/');
        return Ok(if rest.is_empty() {
            r.clone()
        } else {
            r.join(rest)
        });
    }
    match roots {
        [only] => Ok(only.join(p)),
        [] => Err("There is no project: open a folder with File > Open Folder as Workspace, or open a file, or give an absolute path.".into()),
        _ => Err(format!(
            "Start the path with one of the project's root folders: {}.",
            roots.iter().map(|r| root_name(r)).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// A path on disk as the model sees it: from a root folder's name.
pub fn display(roots: &[PathBuf], path: &Path) -> String {
    for r in roots {
        if let Ok(rest) = path.strip_prefix(r) {
            let rest = rest.to_string_lossy().replace('\\', "/");
            return if rest.is_empty() {
                root_name(r)
            } else {
                format!("{}/{rest}", root_name(r))
            };
        }
    }
    path.display().to_string()
}

/// A glob as a regular expression over `/`-separated paths.
pub fn glob_regex(glob: &str) -> String {
    let mut re = String::from("(?i)^");
    let g = glob.trim().replace('\\', "/");
    let chars: Vec<char> = g.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '*' if chars.get(i + 1) == Some(&'*') => {
                // "**/" matches any folders, none included
                if chars.get(i + 2) == Some(&'/') {
                    re.push_str("(?:.*/)?");
                    i += 3;
                } else {
                    re.push_str(".*");
                    i += 2;
                }
                continue;
            }
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            '{' => re.push_str("(?:"),
            '}' => re.push(')'),
            ',' => re.push('|'),
            c => {
                let mut b = [0u8; 4];
                re.push_str(&fancy_regex::escape(c.encode_utf8(&mut b)));
            }
        }
        i += 1;
    }
    re.push('$');
    re
}

/// Folders the searches skip.
const SKIPPED: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    ".hg",
    ".svn",
    "__pycache__",
];
const MAX_FILES: usize = 30_000;

/// The files of the project.
fn files(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = roots.to_vec();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                let name = e.file_name();
                if !SKIPPED.iter().any(|s| *s == name.to_string_lossy()) {
                    stack.push(p);
                }
            } else if kind.is_file() {
                out.push(p);
                if out.len() >= MAX_FILES {
                    return out;
                }
            }
        }
    }
    out.sort();
    out
}

fn string<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Missing \"{key}\" (text)."))
}

fn number(args: &Value, key: &str) -> Option<usize> {
    let v = args.get(key)?;
    v.as_u64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
        .map(|n| n as usize)
}

/// The open tab of a file.
pub(crate) fn tab_of(app: &App, path: &Path) -> Option<usize> {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    app.tabs
        .iter()
        .position(|t| t.doc.path.as_deref() == Some(canonical.as_path()))
}

/// Lines numbered as Zed's read_file numbers them.
pub fn numbered(text: &str, start: usize, end: usize) -> String {
    let mut out = String::new();
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        if n < start {
            continue;
        }
        if n > end {
            break;
        }
        out.push_str(&format!("{n:>6}\t{line}\n"));
    }
    out
}

/// The path is in the thread's copy of the project: its files are changed
/// on disk, without a tab.
fn in_copy(app: &App, path: &Path) -> bool {
    super::copies::inside(&app.agent.thread.trees, path)
}

/// Whether everything a call works on is in the thread's copy.
pub fn stays_in_copy(app: &App, args: &Value) -> bool {
    let roots = roots(app);
    let mut paths = ["path", "source_path", "destination_path"]
        .iter()
        .filter_map(|k| args.get(*k).and_then(Value::as_str))
        .peekable();
    paths.peek().is_some() && paths.all(|p| resolve(&roots, p).is_ok_and(|p| in_copy(app, &p)))
}

/// edit_file without a tab: all the edits, or none.
fn edit_on_disk(path: &Path, edits: &[Value]) -> Result<(), String> {
    let mut doc = nex_core::Document::load(path)
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    for (n, e) in edits.iter().enumerate() {
        crate::mcp::tools::replace_text(&mut doc, e)
            .map_err(|e| format!("Edit {} of {}: {e} No edit was made.", n + 1, edits.len()))?;
    }
    doc.save()
        .map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

const MAX_FILE: u64 = 4 * 1024 * 1024;
/// Lines read_file gives without a range.
const MAX_LINES: usize = 1500;

pub(crate) fn read_text(app: &App, path: &Path) -> Result<String, String> {
    if let Some(i) = tab_of(app, path).filter(|_| !in_copy(app, path)) {
        return Ok(app.tabs[i].doc.text());
    }
    let meta =
        std::fs::metadata(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    if meta.is_dir() {
        return Err(format!(
            "{} is a folder: use list_directory.",
            path.display()
        ));
    }
    if meta.len() > MAX_FILE {
        return Err(format!(
            "{} is too large to read ({} bytes).",
            path.display(),
            meta.len()
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    String::from_utf8(bytes).map_err(|_| format!("{} is not a text file.", path.display()))
}

/// Runs a tool.
pub fn call(
    app: &mut App,
    ctx: &egui::Context,
    name: &str,
    args: &Value,
) -> Result<String, String> {
    let roots = roots(app);
    let path = |key: &str| -> Result<PathBuf, String> { resolve(&roots, string(args, key)?) };
    match name {
        "read_file" => {
            let p = path("path")?;
            let text = read_text(app, &p)?;
            let lines = text.lines().count();
            let start = number(args, "start_line").unwrap_or(1).max(1);
            let ranged = args.get("end_line").is_some() || args.get("start_line").is_some();
            let end = number(args, "end_line")
                .unwrap_or(if ranged { usize::MAX } else { MAX_LINES })
                .max(start);
            let mut out = numbered(&text, start, end);
            if !ranged && lines > MAX_LINES {
                out.push_str(&format!(
                    "\n[The file has {lines} lines; this is lines 1-{MAX_LINES}. Read more with start_line and end_line.]\n"
                ));
            }
            if out.is_empty() {
                out = if lines == 0 {
                    "[The file is empty.]".into()
                } else {
                    format!("[No lines in that range; the file has {lines} lines.]")
                };
            }
            Ok(out)
        }
        "write_file" => {
            let p = path("path")?;
            let content = string(args, "content")?;
            if p.is_dir() {
                return Err(format!("{} is a folder.", p.display()));
            }
            let existed = p.exists();
            if let Some(dir) = p.parent() {
                std::fs::create_dir_all(dir)
                    .map_err(|e| format!("Cannot make the folder {}: {e}", dir.display()))?;
            }
            nex_core::safe_write::write(&p, content)
                .map_err(|e| format!("Cannot write {}: {e}", p.display()))?;
            match tab_of(app, &p) {
                _ if in_copy(app, &p) => {}
                Some(i) => {
                    app.tabs[i].doc.set_text(content);
                    app.tabs[i].doc.mark_clean();
                    let id = app.tabs[i].id;
                    app.watch.synced(id, p.clone());
                    app.activate(i);
                }
                None => crate::opening::open_now(app, &p),
            }
            Ok(format!(
                "{} {}.",
                if existed { "Overwrote" } else { "Created" },
                display(&roots, &p)
            ))
        }
        "edit_file" => {
            let p = path("path")?;
            let edits = args
                .get("edits")
                .and_then(Value::as_array)
                .cloned()
                .ok_or("Missing \"edits\" (a list of old_text and new_text).")?;
            if edits.is_empty() {
                return Err("No edits.".into());
            }
            let count = format!(
                "Applied {} edit{} to {}",
                edits.len(),
                if edits.len() == 1 { "" } else { "s" },
                display(&roots, &p)
            );
            if in_copy(app, &p) && p.is_file() {
                edit_on_disk(&p, &edits)?;
                return Ok(format!("{count} and saved it."));
            }
            if tab_of(app, &p).is_none() {
                if !p.is_file() {
                    return Err(format!(
                        "{} does not exist: create it with write_file.",
                        display(&roots, &p)
                    ));
                }
                crate::opening::open_now(app, &p);
            }
            let i =
                tab_of(app, &p).ok_or_else(|| format!("{} could not be opened.", p.display()))?;
            if app.tabs[i].view.read_only {
                return Err(format!("{} is read-only in NotepadEX.", app.tabs[i].name()));
            }
            let was_clean = !app.tabs[i].doc.is_dirty();
            let id = app.tabs[i].id;
            let before = app.tabs[i].doc.text();
            for (n, e) in edits.iter().enumerate() {
                let r = crate::mcp::tools::call(
                    app,
                    ctx,
                    "replace_text",
                    &json!({ "document": id, "old_text": e["old_text"], "new_text": e["new_text"] }),
                    true,
                );
                if let Err(err) = r {
                    // all or nothing
                    if app.tabs[i].doc.text() != before {
                        app.tabs[i].doc.set_text(&before);
                        if was_clean {
                            app.tabs[i].doc.mark_clean();
                        }
                    }
                    return Err(format!(
                        "Edit {} of {}: {err} No edit was made.",
                        n + 1,
                        edits.len()
                    ));
                }
            }
            app.activate(i);
            let saved = was_clean && app.save_tab(i, false);
            Ok(format!(
                "{count}{}.",
                if saved {
                    " and saved it"
                } else {
                    " (not saved: it had unsaved changes)"
                }
            ))
        }
        "list_directory" => {
            let given = string(args, "path")?;
            if roots.len() > 1 && matches!(given.trim(), "" | "." | "/") {
                return Ok(format!(
                    "# Folders:\n{}",
                    roots
                        .iter()
                        .map(|r| root_name(r))
                        .collect::<Vec<_>>()
                        .join("\n")
                ));
            }
            let p = resolve(&roots, given)?;
            let mut dirs = Vec::new();
            let mut files = Vec::new();
            for e in std::fs::read_dir(&p)
                .map_err(|e| format!("Cannot list {}: {e}", p.display()))?
                .flatten()
            {
                let shown = display(&roots, &e.path());
                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    dirs.push(shown);
                } else {
                    files.push(shown);
                }
            }
            dirs.sort();
            files.sort();
            let mut out = String::new();
            if !dirs.is_empty() {
                out.push_str("# Folders:\n");
                out.push_str(&dirs.join("\n"));
                out.push('\n');
            }
            if !files.is_empty() {
                out.push_str("\n# Files:\n");
                out.push_str(&files.join("\n"));
                out.push('\n');
            }
            Ok(if out.is_empty() {
                format!("{} is empty.", display(&roots, &p))
            } else {
                out
            })
        }
        "find_path" => {
            let glob = string(args, "glob")?;
            let re = fancy_regex::Regex::new(&glob_regex(glob)).map_err(|e| e.to_string())?;
            let offset = number(args, "offset").unwrap_or(0);
            let matches: Vec<String> = files(&roots)
                .iter()
                .map(|p| display(&roots, p))
                .filter(|shown| {
                    let rest = shown.split_once('/').map(|(_, r)| r).unwrap_or(shown);
                    re.is_match(shown).unwrap_or(false) || re.is_match(rest).unwrap_or(false)
                })
                .collect();
            if matches.is_empty() {
                return Ok("No files matched.".into());
            }
            let page: Vec<&String> = matches.iter().skip(offset).take(50).collect();
            let mut out = format!(
                "Found {} files (showing {}-{}):\n",
                matches.len(),
                offset + 1,
                offset + page.len()
            );
            for m in page {
                out.push_str(m);
                out.push('\n');
            }
            if matches.len() > offset + 50 {
                out.push_str(&format!("\nMore with offset {}.", offset + 50));
            }
            Ok(out)
        }
        "grep" => {
            let pattern = string(args, "regex")?;
            let case = args
                .get("case_sensitive")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let re = fancy_regex::Regex::new(&if case {
                pattern.to_string()
            } else {
                format!("(?i){pattern}")
            })
            .map_err(|e| format!("Invalid regular expression: {e}"))?;
            let include = match args.get("include_pattern").and_then(Value::as_str) {
                Some(g) if !g.trim().is_empty() => {
                    Some(fancy_regex::Regex::new(&glob_regex(g)).map_err(|e| e.to_string())?)
                }
                _ => None,
            };
            let offset = number(args, "offset").unwrap_or(0);
            let mut found = 0usize;
            let mut out = String::new();
            for p in files(&roots) {
                let shown = display(&roots, &p);
                if let Some(inc) = &include {
                    let rest = shown.split_once('/').map(|(_, r)| r).unwrap_or(&shown);
                    if !inc.is_match(&shown).unwrap_or(false)
                        && !inc.is_match(rest).unwrap_or(false)
                    {
                        continue;
                    }
                }
                let Ok(text) = read_text(app, &p) else {
                    continue;
                };
                let lines: Vec<&str> = text.lines().collect();
                let mut header = false;
                for (n, line) in lines.iter().enumerate() {
                    if !re.is_match(line).unwrap_or(false) {
                        continue;
                    }
                    found += 1;
                    if found <= offset || found > offset + 20 {
                        continue;
                    }
                    if !header {
                        out.push_str(&format!("\n## Matches in {shown}\n"));
                        header = true;
                    }
                    let a = n.saturating_sub(1);
                    let b = (n + 1).min(lines.len() - 1);
                    out.push_str(&format!("\n### L{}-{}\n```\n", a + 1, b + 1));
                    for l in &lines[a..=b] {
                        out.push_str(l);
                        out.push('\n');
                    }
                    out.push_str("```\n");
                }
            }
            Ok(if found == 0 {
                "No matches found.".into()
            } else {
                let mut head = format!("Found {found} matches");
                if found > offset + 20 {
                    head.push_str(&format!(" (more with offset {})", offset + 20));
                }
                format!("{head}:\n{out}")
            })
        }
        "create_directory" => {
            let p = path("path")?;
            std::fs::create_dir_all(&p)
                .map_err(|e| format!("Cannot create {}: {e}", p.display()))?;
            Ok(format!("Created the folder {}.", display(&roots, &p)))
        }
        "copy_path" => {
            let (from, to) = (path("source_path")?, path("destination_path")?);
            if to.exists() {
                return Err(format!("{} already exists.", display(&roots, &to)));
            }
            copy(&from, &to).map_err(|e| format!("Cannot copy {}: {e}", from.display()))?;
            Ok(format!(
                "Copied {} to {}.",
                display(&roots, &from),
                display(&roots, &to)
            ))
        }
        "move_path" => {
            let (from, to) = (path("source_path")?, path("destination_path")?);
            if to.exists() {
                return Err(format!("{} already exists.", display(&roots, &to)));
            }
            if let Some(dir) = to.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            std::fs::rename(&from, &to)
                .map_err(|e| format!("Cannot move {}: {e}", from.display()))?;
            // an open tab follows its file
            let canonical = std::fs::canonicalize(&to).unwrap_or(to.clone());
            for t in &mut app.tabs {
                if let Some(old) = t.doc.path.clone() {
                    if let Ok(rest) = old.strip_prefix(&from) {
                        t.doc.path = Some(if rest.as_os_str().is_empty() {
                            canonical.clone()
                        } else {
                            canonical.join(rest)
                        });
                    }
                }
            }
            Ok(format!(
                "Moved {} to {}.",
                display(&roots, &from),
                display(&roots, &to)
            ))
        }
        "delete_path" => {
            let p = path("path")?;
            if !p.exists() {
                return Err(format!("{} does not exist.", display(&roots, &p)));
            }
            if roots.iter().any(|r| r == &p) {
                return Err("A root folder of the project cannot be deleted.".into());
            }
            if in_copy(app, &p) {
                // (the project still has it, until the review)
                if p.is_dir() && !p.is_symlink() {
                    std::fs::remove_dir_all(&p)
                } else {
                    std::fs::remove_file(&p)
                }
                .map_err(|e| format!("Cannot delete {}: {e}", p.display()))?;
                return Ok(format!("Deleted {}.", display(&roots, &p)));
            }
            trash::delete(&p).map_err(|e| format!("Cannot delete {}: {e}", p.display()))?;
            Ok(format!(
                "Deleted {} (it is in the Recycle Bin).",
                display(&roots, &p)
            ))
        }
        _ => {
            // a relative create_file path: in the project, as the file tools
            let mut args = args.clone();
            if name == "create_file" {
                if let Some(p) = args
                    .get("path")
                    .and_then(Value::as_str)
                    .filter(|p| !p.trim().is_empty())
                {
                    if let Ok(full) = resolve(&roots, p) {
                        args["path"] = json!(full.display().to_string());
                    }
                }
            }
            crate::mcp::tools::call(app, ctx, name, &args, true)
        }
    }
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)?.flatten() {
            copy(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::copy(from, to).map(|_| ())
    }
}

/// The project paths a call works on, resolved: for its card.
pub fn paths_of(app: &App, args: &Value) -> Vec<String> {
    let roots = roots(app);
    ["path", "source_path", "destination_path"]
        .iter()
        .filter_map(|k| args.get(*k).and_then(Value::as_str))
        .filter(|p| !p.trim().is_empty())
        .map(|p| {
            resolve(&roots, p)
                .map(|full| display(&roots, &full))
                .unwrap_or_else(|_| p.to_string())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        let m = |g: &str, p: &str| {
            fancy_regex::Regex::new(&glob_regex(g))
                .unwrap()
                .is_match(p)
                .unwrap()
        };
        assert!(m("**/*.rs", "src/main.rs"));
        assert!(m("**/*.rs", "main.rs"));
        assert!(!m("*.rs", "src/main.rs"));
        assert!(m("src/**/*.ts", "src/a/b/c.ts"));
        assert!(m("*.{md,txt}", "README.md"));
        assert!(m("file?.txt", "file1.txt"));
        assert!(!m("*.rs", "main.rsx"));
    }

    #[test]
    fn paths_start_at_a_root() {
        let roots = vec![
            PathBuf::from("/home/me/app"),
            PathBuf::from("/home/me/docs"),
        ];
        assert_eq!(
            resolve(&roots, "app/src/main.rs").unwrap(),
            PathBuf::from("/home/me/app/src/main.rs")
        );
        assert_eq!(
            resolve(&roots, "docs").unwrap(),
            PathBuf::from("/home/me/docs")
        );
        assert!(resolve(&roots, "src/main.rs").is_err());
        let one = vec![PathBuf::from("/home/me/app")];
        assert_eq!(
            resolve(&one, "src/main.rs").unwrap(),
            PathBuf::from("/home/me/app/src/main.rs")
        );
        assert_eq!(
            resolve(&one, "./notes.md").unwrap(),
            PathBuf::from("/home/me/app/notes.md")
        );
        assert!(resolve(&[], "x").is_err());
        assert_eq!(
            display(&roots, Path::new("/home/me/app/src/main.rs")),
            "app/src/main.rs"
        );
    }

    #[test]
    fn lines_are_numbered_like_zed() {
        assert_eq!(numbered("a\nb\nc", 2, 3), "     2\tb\n     3\tc\n");
    }

    #[test]
    fn profiles_choose_tools() {
        let names = |p| {
            definitions(p)
                .iter()
                .map(|t| t["function"]["name"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        let write = names(Profile::Write);
        for t in [
            "read_file",
            "write_file",
            "edit_file",
            "grep",
            "find_path",
            "create_file",
            "list_documents",
        ] {
            assert!(write.contains(&t.to_string()), "{t}");
        }
        assert!(!write.contains(&"run_command".to_string()));
        let ask = names(Profile::Ask);
        assert!(ask.contains(&"read_file".to_string()));
        assert!(!ask.iter().any(|t| writes(t)));
        assert!(names(Profile::Minimal).is_empty());
        assert_eq!(Profile::from_name("ask"), Profile::Ask);
    }

    #[test]
    fn project_tools_work_on_disk() {
        let dir = std::env::temp_dir().join(format!("nex-agent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.rs"), "fn main() {}\n").unwrap();
        std::fs::write(dir.join("notes.md"), "hello\n").unwrap();
        let roots = vec![dir.clone()];
        let names: Vec<String> = files(&roots).iter().map(|p| display(&roots, p)).collect();
        let root = root_name(&dir);
        assert_eq!(
            names,
            vec![format!("{root}/notes.md"), format!("{root}/src/a.rs")]
        );
        copy(&dir.join("src"), &dir.join("src2")).unwrap();
        assert!(dir.join("src2/a.rs").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
