//! The tools the MCP server offers, and how the window runs them.

use crate::app::App;
use nex_core::Document;
use serde_json::{json, Value};

/// Tools that change documents or files: refused unless Preferences >
/// MCP Server > "Allow changes to documents" is checked.
pub const CHANGING: &[&str] = &[
    "create_file",
    "replace_text",
    "insert_text",
    "replace_selection",
    "set_document_text",
    "save_document",
    "run_command",
];

/// The most text one read returns.
const MAX_READ: usize = 400_000;

const DOCUMENT: &str = "The document: its id from list_documents, its full path, or its tab name. Default: the active document.";

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required })
}

/// The tools, as `tools/list` gives them.
pub fn definitions() -> Vec<Value> {
    let doc = json!({ "type": ["string", "integer"], "description": DOCUMENT });
    let tool = |name: &str, title: &str, description: &str, input: Value| {
        let changes = CHANGING.contains(&name);
        json!({
            "name": name,
            "title": title,
            "description": description,
            "inputSchema": input,
            "annotations": {
                "title": title,
                "readOnlyHint": !changes && !matches!(name, "open_file" | "new_document" | "activate_document" | "select_range" | "close_document"),
                "destructiveHint": matches!(name, "set_document_text" | "save_document" | "run_command" | "create_file"),
                "openWorldHint": false,
            }
        })
    };
    vec![
        tool(
            "list_documents",
            "List open documents",
            "Lists the documents open in NotepadEX (its tabs): id, name, path, language, whether they have unsaved changes, and which one is active.",
            schema(json!({}), &[]),
        ),
        tool(
            "read_document",
            "Read a document",
            "Returns the text of an open document as it is in the editor, unsaved changes included. Optionally only lines start_line..=end_line, and with line numbers.",
            schema(
                json!({
                    "document": doc,
                    "start_line": { "type": "integer", "minimum": 1, "description": "First line (from 1)." },
                    "end_line": { "type": "integer", "minimum": 1, "description": "Last line, included." },
                    "line_numbers": { "type": "boolean", "description": "Prefix each line with its number and a tab." }
                }),
                &[],
            ),
        ),
        tool(
            "get_selection",
            "Get the selection",
            "Returns the caret and the selected text of a document (every selection when there are several), with line and column positions.",
            schema(json!({ "document": doc }), &[]),
        ),
        tool(
            "search",
            "Search documents",
            "Finds text in the open documents (or one of them): each match with its document, line, column and the line's text.",
            schema(
                json!({
                    "query": { "type": "string", "description": "Text to find (a regular expression when regex is true)." },
                    "regex": { "type": "boolean" },
                    "match_case": { "type": "boolean" },
                    "whole_word": { "type": "boolean" },
                    "document": doc,
                    "max_results": { "type": "integer", "minimum": 1, "description": "Default 200." }
                }),
                &["query"],
            ),
        ),
        tool(
            "open_file",
            "Open a file",
            "Opens a file in NotepadEX (or switches to it when it is open) and makes it the active document.",
            schema(
                json!({ "path": { "type": "string", "description": "Absolute path of the file." } }),
                &["path"],
            ),
        ),
        tool(
            "new_document",
            "New document",
            "Opens a new, untitled document, optionally with text, and makes it active.",
            schema(json!({ "text": { "type": "string" } }), &[]),
        ),
        tool(
            "create_file",
            "Create a file",
            "Creates a new file with text and opens it in a new tab. With path, the file is written to disk (a relative path is taken from the active document's folder; missing folders are made) and an existing file is only replaced when overwrite is true. Without path, a new untitled tab is opened that the user can save later.",
            schema(
                json!({
                    "path": { "type": "string", "description": "Where to write the file: absolute, or relative to the active document's folder. Leave out for an untitled tab." },
                    "text": { "type": "string", "description": "The file's contents." },
                    "overwrite": { "type": "boolean", "description": "Replace the file when it exists. Default false." }
                }),
                &["text"],
            ),
        ),
        tool(
            "activate_document",
            "Switch to a document",
            "Makes a document the active tab.",
            schema(json!({ "document": doc }), &["document"]),
        ),
        tool(
            "select_range",
            "Select text",
            "Selects a range of a document (or puts the caret there), activates it and scrolls it into view, to show the user a place.",
            schema(
                json!({
                    "document": doc,
                    "start_line": { "type": "integer", "minimum": 1 },
                    "start_column": { "type": "integer", "minimum": 1, "description": "Default 1." },
                    "end_line": { "type": "integer", "minimum": 1, "description": "Default: start_line." },
                    "end_column": { "type": "integer", "minimum": 1, "description": "Default: start_column, or the end of the line when end_line is given." }
                }),
                &["start_line"],
            ),
        ),
        tool(
            "replace_text",
            "Replace text",
            "Replaces an exact piece of text in a document. old_text must occur exactly once, unless replace_all is true. One undo step in the editor; not saved.",
            schema(
                json!({
                    "document": doc,
                    "old_text": { "type": "string" },
                    "new_text": { "type": "string" },
                    "replace_all": { "type": "boolean" }
                }),
                &["old_text", "new_text"],
            ),
        ),
        tool(
            "insert_text",
            "Insert text",
            "Inserts text at the caret, or at a line and column (line = number of lines + 1 appends at the end). Not saved.",
            schema(
                json!({
                    "document": doc,
                    "text": { "type": "string" },
                    "line": { "type": "integer", "minimum": 1 },
                    "column": { "type": "integer", "minimum": 1, "description": "Default 1." }
                }),
                &["text"],
            ),
        ),
        tool(
            "replace_selection",
            "Replace the selection",
            "Replaces the selected text of a document (inserts at the caret when nothing is selected). Not saved.",
            schema(json!({ "document": doc, "text": { "type": "string" } }), &["text"]),
        ),
        tool(
            "set_document_text",
            "Set a document's text",
            "Replaces the whole text of a document, as one undo step. Not saved.",
            schema(json!({ "document": doc, "text": { "type": "string" } }), &["text"]),
        ),
        tool(
            "save_document",
            "Save a document",
            "Saves a document to its file, or to path (Save As) when given. An untitled document needs a path.",
            schema(
                json!({ "document": doc, "path": { "type": "string", "description": "Absolute path to save to." } }),
                &[],
            ),
        ),
        tool(
            "close_document",
            "Close a document",
            "Closes a document's tab. With unsaved changes NotepadEX asks the user whether to save them first.",
            schema(json!({ "document": doc }), &["document"]),
        ),
        tool(
            "list_commands",
            "List menu commands",
            "Lists NotepadEX's menu commands (their Notepad++ names, such as IDM_EDIT_UPPERCASE, and titles) for run_command.",
            schema(
                json!({ "filter": { "type": "string", "description": "Only commands whose name or title contains this (case ignored)." } }),
                &[],
            ),
        ),
        tool(
            "run_command",
            "Run a menu command",
            "Runs a NotepadEX menu command on the active document, as if the user chose it (for example IDM_EDIT_UPPERCASE, IDM_EDIT_TRIMTRAILING, IDM_FORMAT_TOUNIX). Commands that open a dialog wait for the user.",
            schema(
                json!({ "command": { "type": "string", "description": "The command's name from list_commands." } }),
                &["command"],
            ),
        ),
    ]
}

pub fn exists(name: &str) -> bool {
    definitions().iter().any(|t| t["name"] == name)
}

/// Runs a tool: its text, or the error to show.
pub fn call(
    app: &mut App,
    ctx: &egui::Context,
    name: &str,
    args: &Value,
    allow_edit: bool,
) -> Result<String, String> {
    if CHANGING.contains(&name) && !allow_edit {
        return Err("Changes are turned off in NotepadEX (Preferences > MCP Server > Allow changes to documents). Ask the user to allow them.".into());
    }
    if app.tabs.is_empty()
        && !matches!(
            name,
            "open_file" | "new_document" | "create_file" | "list_commands" | "list_documents"
        )
    {
        return Err("No document is open.".into());
    }
    let r = match name {
        "list_documents" => Ok(to_text(&json!({
            "documents": (0..app.tabs.len()).map(|i| info(app, i)).collect::<Vec<_>>()
        }))),
        "read_document" => {
            let i = document(app, args)?;
            read(&app.tabs[i].doc, args)
        }
        "get_selection" => {
            let i = document(app, args)?;
            Ok(to_text(&json!({
                "document": brief(app, i),
                "selections": selections(&app.tabs[i].doc),
            })))
        }
        "search" => search(app, args),
        "open_file" => open_file(app, args),
        "new_document" => {
            app.new_document();
            let i = app.active;
            if let Some(text) = args.get("text").and_then(Value::as_str) {
                app.tabs[i].doc.insert(text);
            }
            Ok(to_text(&info(app, i)))
        }
        "create_file" => create_file(app, args),
        "activate_document" => {
            let i = document(app, args)?;
            app.activate(i);
            Ok(to_text(&info(app, i)))
        }
        "select_range" => {
            let i = document(app, args)?;
            let (a, c) = range(&app.tabs[i].doc, args)?;
            app.activate(i);
            app.tabs[i].doc.select(a, c);
            app.tabs[i].view.reveal_caret = true;
            Ok(to_text(
                &json!({ "selections": selections(&app.tabs[i].doc) }),
            ))
        }
        "replace_text" | "insert_text" | "replace_selection" | "set_document_text" => {
            let i = document(app, args)?;
            if app.tabs[i].view.read_only {
                return Err(format!("{} is read-only in NotepadEX.", app.tabs[i].name()));
            }
            let doc = &mut app.tabs[i].doc;
            let r = match name {
                "replace_text" => replace_text(doc, args),
                "insert_text" => insert_text(doc, args),
                "replace_selection" => {
                    let text = string(args, "text")?;
                    doc.begin_undo_group();
                    doc.insert(text);
                    doc.end_undo_group();
                    Ok("Replaced the selection.".to_string())
                }
                _ => {
                    let text = string(args, "text")?;
                    doc.set_text(text);
                    Ok(format!("The document now has {} lines.", doc.len_lines()))
                }
            };
            app.tabs[i].view.reveal_caret = true;
            r
        }
        "save_document" => save(app, args),
        "close_document" => {
            let i = document(app, args)?;
            let dirty = app.tabs[i].doc.is_dirty();
            let id = app.tabs[i].id;
            app.request_close([id]);
            Ok(if dirty {
                "The document has unsaved changes: NotepadEX asks the user whether to save them before closing.".to_string()
            } else {
                "Closed.".to_string()
            })
        }
        "list_commands" => Ok(list_commands(app, args)),
        "run_command" => {
            let name = string(args, "command")?.trim();
            let id = crate::resources::command_id(name)
                .ok_or_else(|| format!("No command {name}; list_commands lists them."))?;
            app.run_command(ctx, id);
            Ok(format!("Ran {name} ({}).", app.command_title(id)))
        }
        _ => Err(format!("Unknown tool: {name}")),
    };
    ctx.request_repaint();
    r
}

fn to_text(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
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

/// The tab a tool works on.
fn document(app: &App, args: &Value) -> Result<usize, String> {
    let Some(v) = args.get("document").filter(|v| !v.is_null()) else {
        return Ok(app.active.min(app.tabs.len().saturating_sub(1)));
    };
    let by_id = v
        .as_u64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()));
    if let Some(id) = by_id {
        if let Some(i) = app.tabs.iter().position(|t| t.id == id) {
            return Ok(i);
        }
    }
    let wanted = v.as_str().unwrap_or_default().trim();
    let path = std::fs::canonicalize(wanted).ok();
    app.tabs
        .iter()
        .position(|t| match (&t.doc.path, &path) {
            (Some(p), Some(w)) if p == w => true,
            _ => t.full_name() == wanted || t.name() == wanted,
        })
        .ok_or_else(|| format!("No open document {v}; list_documents lists them."))
}

fn brief(app: &App, i: usize) -> Value {
    let t = &app.tabs[i];
    json!({ "id": t.id, "name": t.name(), "path": t.doc.path.as_ref().map(|p| p.display().to_string()) })
}

fn info(app: &App, i: usize) -> Value {
    let t = &app.tabs[i];
    let lang = crate::lsp::language_of(app, i);
    json!({
        "id": t.id,
        "name": t.name(),
        "path": t.doc.path.as_ref().map(|p| p.display().to_string()),
        "language": lang.short_name,
        "modified": t.doc.is_dirty(),
        "read_only": t.view.read_only,
        "active": i == app.active,
        "lines": t.doc.len_lines(),
        "characters": t.doc.len_chars(),
    })
}

/// Line and column (from 1) of a char position.
fn line_col(doc: &Document, pos: usize) -> (usize, usize) {
    let line = doc.line_of(pos);
    (line + 1, pos - doc.line_start(line) + 1)
}

fn position(doc: &Document, pos: usize) -> Value {
    let (line, column) = line_col(doc, pos);
    json!({ "line": line, "column": column })
}

/// The char position of a line and column (from 1), kept in the line.
fn pos_of(doc: &Document, line: usize, column: usize) -> Result<usize, String> {
    let lines = doc.len_lines();
    if line == 0 || line > lines + 1 {
        return Err(format!(
            "Line {line} is outside the document (1..={lines})."
        ));
    }
    if line == lines + 1 {
        return Ok(doc.len_chars());
    }
    let start = doc.line_start(line - 1);
    let end = doc.line_end(line - 1);
    Ok(start.saturating_add(column.max(1) - 1).min(end))
}

fn selections(doc: &Document) -> Vec<Value> {
    doc.selections_in_order()
        .iter()
        .map(|s| {
            json!({
                "start": position(doc, s.start()),
                "end": position(doc, s.end()),
                "caret": position(doc, s.caret),
                "text": doc.slice(s.start(), s.end()),
            })
        })
        .collect()
}

fn read(doc: &Document, args: &Value) -> Result<String, String> {
    let lines = doc.len_lines();
    let first = number(args, "start_line").unwrap_or(1).max(1);
    let last = number(args, "end_line").unwrap_or(lines).min(lines);
    if first > last {
        return if lines == 0 || doc.len_chars() == 0 {
            Ok(String::new())
        } else {
            Err(format!(
                "No lines {first}..={last}; the document has {lines}."
            ))
        };
    }
    let numbers = args
        .get("line_numbers")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut out = String::new();
    for line in first - 1..last {
        if numbers {
            out.push_str(&format!("{}\t", line + 1));
        }
        out.push_str(&doc.slice(doc.line_start(line), doc.line_full_end(line)));
        if out.len() > MAX_READ {
            out.push_str(&format!(
                "\n[cut at line {}; read on with start_line {}]",
                line + 1,
                line + 2
            ));
            break;
        }
    }
    Ok(out)
}

/// `old_text` as the document has it: with its CRLF line breaks when the
/// text given has LFs.
fn as_in_document(doc_text: &str, text: &str) -> String {
    if doc_text.contains("\r\n") && text.contains('\n') && !text.contains("\r\n") {
        text.replace('\n', "\r\n")
    } else {
        text.to_string()
    }
}

fn replace_text(doc: &mut Document, args: &Value) -> Result<String, String> {
    let old = string(args, "old_text")?;
    let new = string(args, "new_text")?;
    let all = args
        .get("replace_all")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if old.is_empty() {
        return Err("old_text is empty.".into());
    }
    let text = doc.text();
    let mut old = old.to_string();
    let mut new = new.to_string();
    if !text.contains(&old) {
        old = as_in_document(&text, &old);
        new = as_in_document(&text, &new);
    }
    let hits: Vec<usize> = text.match_indices(&old).map(|(b, _)| b).collect();
    match hits.len() {
        0 => return Err("old_text was not found in the document.".into()),
        n if n > 1 && !all => {
            return Err(format!(
            "old_text occurs {n} times; give more context to make it unique, or set replace_all."
        ))
        }
        _ => {}
    }
    // byte offsets to char positions
    let mut chars = Vec::with_capacity(hits.len());
    let (mut byte, mut char_pos) = (0, 0);
    for &h in &hits {
        char_pos += text[byte..h].chars().count();
        byte = h;
        chars.push(char_pos);
    }
    let len = old.chars().count();
    doc.begin_undo_group();
    for &start in chars.iter().rev() {
        doc.replace_range(start, start + len, &new);
    }
    doc.end_undo_group();
    let (line, _) = line_col(doc, chars[0]);
    Ok(format!(
        "Replaced {} occurrence{} (the first at line {line}).",
        hits.len(),
        if hits.len() == 1 { "" } else { "s" }
    ))
}

fn insert_text(doc: &mut Document, args: &Value) -> Result<String, String> {
    let text = string(args, "text")?;
    let at = match number(args, "line") {
        Some(line) => pos_of(doc, line, number(args, "column").unwrap_or(1))?,
        None => doc.selections_in_order().first().map_or(0, |s| s.caret),
    };
    doc.begin_undo_group();
    doc.replace_range(at, at, text);
    doc.end_undo_group();
    let (line, column) = line_col(doc, at);
    Ok(format!("Inserted at line {line}, column {column}."))
}

/// The anchor and caret of select_range.
fn range(doc: &Document, args: &Value) -> Result<(usize, usize), String> {
    let start_line = number(args, "start_line").ok_or("Missing \"start_line\".")?;
    let start_col = number(args, "start_column").unwrap_or(1);
    let start = pos_of(doc, start_line, start_col)?;
    let end = match (number(args, "end_line"), number(args, "end_column")) {
        (None, None) => start,
        (line, col) => {
            let line = line.unwrap_or(start_line);
            pos_of(doc, line, col.unwrap_or(usize::MAX))?
        }
    };
    Ok((start, end))
}

fn search(app: &App, args: &Value) -> Result<String, String> {
    let query = string(args, "query")?;
    if query.is_empty() {
        return Err("query is empty.".into());
    }
    let flag = |k: &str| args.get(k).and_then(Value::as_bool).unwrap_or(false);
    let mut pattern = if flag("regex") {
        query.to_string()
    } else {
        fancy_regex::escape(query).into_owned()
    };
    if flag("whole_word") {
        pattern = format!(r"\b(?:{pattern})\b");
    }
    if !flag("match_case") {
        pattern = format!("(?i){pattern}");
    }
    let re =
        fancy_regex::Regex::new(&pattern).map_err(|e| format!("Bad regular expression: {e}"))?;
    let max = number(args, "max_results").unwrap_or(200).max(1);
    let tabs: Vec<usize> = if args.get("document").is_some_and(|v| !v.is_null()) {
        vec![document(app, args)?]
    } else {
        (0..app.tabs.len()).collect()
    };
    let mut out = String::new();
    let mut count = 0;
    'tabs: for i in tabs {
        let t = &app.tabs[i];
        let name = t.full_name();
        for line in 0..t.doc.len_lines() {
            let text = t.doc.line_text(line);
            let text = text.trim_end_matches(['\r', '\n']);
            for m in re.find_iter(text).flatten() {
                count += 1;
                if count > max {
                    out.push_str(&format!("[more matches; raise max_results above {max}]\n"));
                    break 'tabs;
                }
                let column = text[..m.start()].chars().count() + 1;
                out.push_str(&format!(
                    "{name} (id {}):{}:{column}: {text}\n",
                    t.id,
                    line + 1
                ));
            }
        }
    }
    if count == 0 {
        return Ok("No matches.".into());
    }
    Ok(out)
}

fn open_file(app: &mut App, args: &Value) -> Result<String, String> {
    let path = std::path::PathBuf::from(string(args, "path")?.trim());
    if !path.is_absolute() {
        return Err("Give an absolute path.".into());
    }
    if !path.is_file() {
        return Err(format!("{} is not a file.", path.display()));
    }
    app.open_path(&path);
    let canonical = std::fs::canonicalize(&path).unwrap_or(path.clone());
    let i = app
        .tabs
        .iter()
        .position(|t| t.doc.path.as_deref() == Some(&canonical))
        .ok_or_else(|| {
            format!(
                "{} was not opened (NotepadEX may be asking the user about it).",
                path.display()
            )
        })?;
    Ok(to_text(&info(app, i)))
}

/// Where `create_file` writes a path: as given when absolute, otherwise
/// in the folder of the active document.
pub fn resolve_path(app: &App, path: &str) -> Result<std::path::PathBuf, String> {
    let path = std::path::PathBuf::from(path.trim());
    if path.as_os_str().is_empty() {
        return Err("The path is empty.".into());
    }
    if path.is_absolute() {
        return Ok(path);
    }
    let base = app
        .tabs
        .get(app.active)
        .and_then(|t| t.doc.path.as_ref())
        .and_then(|p| p.parent())
        .ok_or_else(|| {
            "The active document has no folder to put a relative path in: give an absolute path."
                .to_string()
        })?;
    Ok(base.join(path))
}

fn create_file(app: &mut App, args: &Value) -> Result<String, String> {
    let text = string(args, "text")?;
    let path = args
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|p| !p.is_empty());
    let Some(path) = path else {
        app.new_document();
        let i = app.active;
        app.tabs[i].doc.insert(text);
        return Ok(to_text(&json!({
            "created": "untitled",
            "document": info(app, i),
        })));
    };
    let path = resolve_path(app, path)?;
    let overwrite = args
        .get("overwrite")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if path.is_dir() {
        return Err(format!("{} is a folder.", path.display()));
    }
    let existed = path.exists();
    if existed && !overwrite {
        return Err(format!(
            "{} already exists. Set overwrite to replace it, or choose another path.",
            path.display()
        ));
    }
    // an open tab of the file with unsaved changes would lose them
    if existed {
        let canonical = std::fs::canonicalize(&path).unwrap_or(path.clone());
        if app
            .tabs
            .iter()
            .any(|t| t.doc.path.as_deref() == Some(&canonical) && t.doc.is_dirty())
        {
            return Err(format!(
                "{} is open with unsaved changes; edit that document instead.",
                path.display()
            ));
        }
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Cannot make the folder {}: {e}", dir.display()))?;
    }
    std::fs::write(&path, text).map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
    app.open_path(&path);
    let canonical = std::fs::canonicalize(&path).unwrap_or(path.clone());
    if let Some(i) = app
        .tabs
        .iter()
        .position(|t| t.doc.path.as_deref() == Some(&canonical))
    {
        // a tab that had the file open shows what was written
        if existed && app.tabs[i].doc.text() != text {
            app.tabs[i].doc.set_text(text);
            app.tabs[i].doc.mark_clean();
        }
        return Ok(to_text(&json!({
            "created": path.display().to_string(),
            "replaced": existed,
            "document": info(app, i),
        })));
    }
    Ok(format!("Wrote {}.", path.display()))
}

fn save(app: &mut App, args: &Value) -> Result<String, String> {
    let i = document(app, args)?;
    match args.get("path").and_then(Value::as_str).map(str::trim) {
        Some(p) if !p.is_empty() => {
            let path = std::path::PathBuf::from(p);
            if !path.is_absolute() {
                return Err("Give an absolute path.".into());
            }
            app.tabs[i]
                .doc
                .save_as(&path)
                .map_err(|e| format!("Cannot save {}: {e}", path.display()))?;
            Ok(format!("Saved as {}.", path.display()))
        }
        _ => {
            if app.tabs[i].doc.path.is_none() {
                return Err("The document is untitled: give a path to save it to.".into());
            }
            if app.save_tab(i, false) {
                Ok(format!("Saved {}.", app.tabs[i].full_name()))
            } else {
                Err(format!("{} was not saved.", app.tabs[i].full_name()))
            }
        }
    }
}

fn list_commands(app: &App, args: &Value) -> String {
    let filter = args
        .get("filter")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_lowercase();
    let mut names: Vec<(&i32, &String)> = crate::resources::npp().command_names.iter().collect();
    names.sort_by_key(|(_, n)| n.as_str());
    let mut out = String::new();
    for (id, name) in names {
        let title = app.command_title(*id);
        let title = if title == *name { String::new() } else { title };
        if !filter.is_empty()
            && !name.to_lowercase().contains(&filter)
            && !title.to_lowercase().contains(&filter)
        {
            continue;
        }
        out.push_str(name);
        if !title.is_empty() {
            out.push_str(" - ");
            out.push_str(&title);
        }
        out.push('\n');
    }
    if out.is_empty() {
        "No commands match.".into()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> Document {
        let mut d = Document::new();
        d.insert(text);
        d
    }

    #[test]
    fn replaces_exact_text_once_or_everywhere() {
        let mut d = doc("let a = 1;\nlet b = 1;\n");
        let r = replace_text(&mut d, &json!({"old_text": "= 1", "new_text": "= 2"}));
        assert!(r.unwrap_err().contains("2 times"));
        let r = replace_text(&mut d, &json!({"old_text": "b = 1", "new_text": "b = 3"}));
        assert!(r.unwrap().contains("line 2"));
        assert_eq!(d.text(), "let a = 1;\nlet b = 3;\n");
        replace_text(
            &mut d,
            &json!({"old_text": "let", "new_text": "const", "replace_all": true}),
        )
        .unwrap();
        assert_eq!(d.text(), "const a = 1;\nconst b = 3;\n");
        assert!(replace_text(&mut d, &json!({"old_text": "zzz", "new_text": ""})).is_err());
    }

    #[test]
    fn replaces_across_crlf_lines() {
        let mut d = doc("one\r\ntwo\r\nthree");
        replace_text(&mut d, &json!({"old_text": "one\ntwo", "new_text": "1\n2"})).unwrap();
        assert_eq!(d.text(), "1\r\n2\r\nthree");
    }

    #[test]
    fn replaces_after_wide_characters() {
        let mut d = doc("ěščř x ěščř x");
        replace_text(
            &mut d,
            &json!({"old_text": "x", "new_text": "y", "replace_all": true}),
        )
        .unwrap();
        assert_eq!(d.text(), "ěščř y ěščř y");
    }

    #[test]
    fn reads_lines_with_numbers() {
        let d = doc("a\nb\nc\n");
        let r = read(
            &d,
            &json!({"start_line": 2, "end_line": 3, "line_numbers": true}),
        )
        .unwrap();
        assert_eq!(r, "2\tb\n3\tc\n");
        assert_eq!(read(&d, &json!({})).unwrap(), "a\nb\nc\n");
    }

    #[test]
    fn inserts_at_a_line_and_at_the_end() {
        let mut d = doc("a\nc");
        insert_text(&mut d, &json!({"text": "b\n", "line": 2})).unwrap();
        assert_eq!(d.text(), "a\nb\nc");
        insert_text(&mut d, &json!({"text": "!", "line": 4})).unwrap();
        assert_eq!(d.text(), "a\nb\nc!");
        assert!(insert_text(&mut d, &json!({"text": "x", "line": 9})).is_err());
    }

    #[test]
    fn positions_count_from_one() {
        let d = doc("ab\ncd");
        assert_eq!(line_col(&d, 4), (2, 2));
        assert_eq!(pos_of(&d, 2, 2).unwrap(), 4);
        // a column past the end stays in the line
        assert_eq!(pos_of(&d, 1, 99).unwrap(), 2);
        let (a, c) = range(&d, &json!({"start_line": 1, "end_line": 2})).unwrap();
        assert_eq!((a, c), (0, 5));
    }

    #[test]
    fn changing_tools_are_known() {
        for name in CHANGING {
            assert!(exists(name), "{name}");
        }
        let defs = definitions();
        let names: std::collections::HashSet<_> = defs.iter().map(|t| t["name"].clone()).collect();
        assert_eq!(names.len(), defs.len(), "tool names repeat");
    }
}
