//! The tools the MCP server offers, and how the window runs them.

use crate::agent::hide::{self, Caller};
use crate::app::App;
use crate::leaks::Hidden;
use nex_core::{fs, Document};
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

/// Tools that work without an open document.
const WITHOUT_DOCUMENT: &[&str] = &[
    "open_file",
    "new_document",
    "create_file",
    "list_commands",
    "list_documents",
];

/// Whether a tool may run now: changing tools need "Allow changes to
/// documents", and most tools need an open document.
fn gate(name: &str, allow_edit: bool, has_documents: bool) -> Result<(), String> {
    if CHANGING.contains(&name) && !allow_edit {
        return Err("Changes are turned off in NotepadEX (Preferences > MCP Server > Allow changes to documents). Ask the user to allow them.".into());
    }
    if !has_documents && !WITHOUT_DOCUMENT.contains(&name) {
        return Err("No document is open.".into());
    }
    Ok(())
}

/// The most text one read returns.
const MAX_READ: usize = 400_000;

const DOCUMENT: &str = "The document: its id from list_documents, its full path, or its tab name. Default: the active document.";

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required })
}

/// The tools, as `tools/list` gives them. Each has all four of MCP's
/// behaviour hints, so that hosts can warn the user before a call:
/// - readOnlyHint: changes nothing, neither documents, tabs, selection nor files
/// - destructiveHint: may replace or remove what is there, not only add to it
/// - idempotentHint: the same call again has no further effect
/// - openWorldHint: reaches beyond NotepadEX and the files it is pointed at
///
/// They are written out in each tool, not looked up in a table, so that
/// directories that read the source without running it find them.
pub fn definitions() -> Vec<Value> {
    let doc = json!({ "type": ["string", "integer"], "description": DOCUMENT });
    let tool = |name: &str, title: &str, description: &str, annotations: Value, input: Value| {
        let mut annotations = annotations;
        annotations["title"] = json!(title);
        json!({
            "name": name,
            "title": title,
            "description": description,
            "inputSchema": input,
            "annotations": annotations,
        })
    };
    vec![
        tool(
            "list_documents",
            "List open documents",
            "Lists the documents open in NotepadEX (its tabs): id, name, path, language, whether they have unsaved changes, and which one is active.",
            json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }),
            schema(json!({}), &[]),
        ),
        tool(
            "read_document",
            "Read a document",
            "Returns the text of an open document as it is in the editor, unsaved changes included. Optionally only lines start_line..=end_line, and with line numbers.",
            json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }),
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
            json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }),
            schema(json!({ "document": doc }), &[]),
        ),
        tool(
            "search",
            "Search documents",
            "Finds text in the open documents (or one of them): each match with its document, line, column and the line's text.",
            json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }),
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
            // opens a tab, or switches to the open one
            json!({
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }),
            schema(
                json!({ "path": { "type": "string", "description": "Absolute path of the file." } }),
                &["path"],
            ),
        ),
        tool(
            "new_document",
            "New document",
            "Opens a new, untitled document, optionally with text, and makes it active.",
            // a new tab each call
            json!({
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            }),
            schema(json!({ "text": { "type": "string" } }), &[]),
        ),
        tool(
            "create_file",
            "Create a file",
            "Creates a new file with text and opens it in a new tab. With path, the file is written to disk (a relative path is taken from the active document's folder; missing folders are made) and an existing file is only replaced when overwrite is true. Without path, a new untitled tab is opened that the user can save later.",
            // overwrite: true replaces a file on disk; a new tab each call
            json!({
                "readOnlyHint": false,
                "destructiveHint": true,
                "idempotentHint": false,
                "openWorldHint": false
            }),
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
            json!({
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }),
            schema(json!({ "document": doc }), &["document"]),
        ),
        tool(
            "select_range",
            "Select text",
            "Selects a range of a document (or puts the caret there), activates it and scrolls it into view, to show the user a place.",
            json!({
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }),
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
            json!({
                "readOnlyHint": false,
                "destructiveHint": true,
                "idempotentHint": false,
                "openWorldHint": false
            }),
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
            // only adds text, but again adds it again
            json!({
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            }),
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
            json!({
                "readOnlyHint": false,
                "destructiveHint": true,
                "idempotentHint": false,
                "openWorldHint": false
            }),
            schema(json!({ "document": doc, "text": { "type": "string" } }), &["text"]),
        ),
        tool(
            "set_document_text",
            "Set a document's text",
            "Replaces the whole text of a document, as one undo step. Not saved.",
            json!({
                "readOnlyHint": false,
                "destructiveHint": true,
                "idempotentHint": true,
                "openWorldHint": false
            }),
            schema(json!({ "document": doc, "text": { "type": "string" } }), &["text"]),
        ),
        tool(
            "save_document",
            "Save a document",
            "Saves a document to its file, or to path (Save As) when given. An untitled document needs a path.",
            // writes the file on disk over what was there
            json!({
                "readOnlyHint": false,
                "destructiveHint": true,
                "idempotentHint": true,
                "openWorldHint": false
            }),
            schema(
                json!({ "document": doc, "path": { "type": "string", "description": "Absolute path to save to." } }),
                &[],
            ),
        ),
        tool(
            "close_document",
            "Close a document",
            "Closes a document's tab. With unsaved changes NotepadEX asks the user whether to save them first.",
            // asks the user first when there are unsaved changes
            json!({
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }),
            schema(json!({ "document": doc }), &["document"]),
        ),
        tool(
            "list_commands",
            "List menu commands",
            "Lists NotepadEX's menu commands (their Notepad++ names, such as IDM_EDIT_UPPERCASE, and titles) for run_command.",
            json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }),
            schema(
                json!({ "filter": { "type": "string", "description": "Only commands whose name or title contains this (case ignored)." } }),
                &[],
            ),
        ),
        tool(
            "run_command",
            "Run a menu command",
            "Runs a NotepadEX menu command on the active document, as if the user chose it (for example IDM_EDIT_UPPERCASE, IDM_EDIT_TRIMTRAILING, IDM_FORMAT_TOUNIX). Commands that open a dialog wait for the user.",
            // any menu command, including ones that open the browser
            // (Search on Internet) or run programs (Run...)
            json!({
                "readOnlyHint": false,
                "destructiveHint": true,
                "idempotentHint": false,
                "openWorldHint": true
            }),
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
    by: Caller,
) -> Result<String, String> {
    let allow_edit = matches!(by, Caller::Agent | Caller::Mcp { allow_edit: true });
    gate(name, allow_edit, !app.tabs.is_empty())?;
    let r = match name {
        "list_documents" => Ok(to_text(&json!({
            "documents": (0..app.tabs.len()).map(|i| info(app, i)).collect::<Vec<_>>()
        }))),
        "read_document" => {
            let i = document(app, args)?;
            let hidden = hide::of_tab(app, i, by);
            read(&app.tabs[i].doc, args, hidden.as_ref())
        }
        "get_selection" => {
            let i = document(app, args)?;
            let hidden = hide::of_tab(app, i, by);
            Ok(to_text(&json!({
                "document": brief(app, i),
                "selections": selections(&app.tabs[i].doc, hidden.as_ref()),
            })))
        }
        "search" => search_tabs(&app.tabs, app.active, args, &|t| hide::hides(app, t, by)),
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
            let hidden = hide::of_tab(app, i, by);
            Ok(to_text(
                &json!({ "selections": selections(&app.tabs[i].doc, hidden.as_ref()) }),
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
            let (name, id) = command_of(args)?;
            app.run_command(ctx, id);
            crate::saving::wait_all(app);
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
pub(crate) fn document(app: &App, args: &Value) -> Result<usize, String> {
    find_document(&app.tabs, app.active, args)
}

/// The tab of `args`' "document" among `tabs`, the active one by default.
fn find_document(tabs: &[crate::app::Tab], active: usize, args: &Value) -> Result<usize, String> {
    let Some(v) = args.get("document").filter(|v| !v.is_null()) else {
        return Ok(active.min(tabs.len().saturating_sub(1)));
    };
    let by_id = v
        .as_u64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()));
    if let Some(id) = by_id {
        if let Some(i) = tabs.iter().position(|t| t.id == id) {
            return Ok(i);
        }
    }
    let wanted = v.as_str().unwrap_or_default().trim();
    let wanted_path = std::path::Path::new(wanted);
    // (only looking for a path on another computer signs in there)
    let path = match crate::agent::reach::network(wanted_path) {
        Some(_) => None,
        None => fs::canonicalize(wanted_path).ok(),
    };
    tabs.iter()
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

/// A part of the document, its secrets hidden.
fn part(doc: &Document, start: usize, end: usize, hidden: Option<&Hidden>) -> String {
    match hidden {
        Some(h) => h.part(doc.char_to_offset(start)..doc.char_to_offset(end)),
        None => doc.slice(start, end),
    }
}

fn selections(doc: &Document, hidden: Option<&Hidden>) -> Vec<Value> {
    doc.selections_in_order()
        .iter()
        .map(|s| {
            json!({
                "start": position(doc, s.start()),
                "end": position(doc, s.end()),
                "caret": position(doc, s.caret),
                "text": part(doc, s.start(), s.end(), hidden),
            })
        })
        .collect()
}

fn read(doc: &Document, args: &Value, hidden: Option<&Hidden>) -> Result<String, String> {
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
        out.push_str(&part(
            doc,
            doc.line_start(line),
            doc.line_full_end(line),
            hidden,
        ));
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

pub fn replace_text(doc: &mut Document, args: &Value) -> Result<String, String> {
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
    let edits: Vec<_> = hits
        .iter()
        .map(|&at| (at..at + old.len(), new.clone()))
        .collect();
    doc.replace_many(&edits);
    let (line, _) = line_col(doc, doc.offset_to_char(hits[0]));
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

fn search_tabs(
    tabs: &[crate::app::Tab],
    active: usize,
    args: &Value,
    hides: &dyn Fn(&crate::app::Tab) -> bool,
) -> Result<String, String> {
    let which: Vec<usize> = if args.get("document").is_some_and(|v| !v.is_null()) {
        vec![find_document(tabs, active, args)?]
    } else {
        (0..tabs.len()).collect()
    };
    search_in(tabs, which, args, hides)
}

/// `search` in some of the tabs. The secrets of those that `hides` names
/// are hidden.
pub(crate) fn search_in(
    tabs: &[crate::app::Tab],
    which: Vec<usize>,
    args: &Value,
    hides: &dyn Fn(&crate::app::Tab) -> bool,
) -> Result<String, String> {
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
    let mut out = String::new();
    let mut count = 0;
    'tabs: for i in which {
        let t = &tabs[i];
        if t.doc.is_sealed() {
            // NotepadEX is locked
            continue;
        }
        let name = t.full_name();
        // (once something is found)
        let mut hidden: Option<Option<Hidden>> = None;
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
                let hidden = hidden
                    .get_or_insert_with(|| hides(t).then(|| Hidden::of(t.doc.text())).flatten());
                let start = t.doc.line_start(line);
                let shown = part(&t.doc, start, t.doc.line_end(line), hidden.as_ref());
                out.push_str(&format!(
                    "{name} (id {}):{}:{column}: {shown}\n",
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

/// The file open_file opens: an absolute path of a file that exists.
fn open_target(args: &Value) -> Result<std::path::PathBuf, String> {
    let path = std::path::PathBuf::from(string(args, "path")?.trim());
    if !fs::is_absolute(&path) {
        return Err("Give an absolute path.".into());
    }
    if !fs::is_file(&path) {
        return Err(format!("{} is not a file.", path.display()));
    }
    Ok(path)
}

fn open_file(app: &mut App, args: &Value) -> Result<String, String> {
    let path = open_target(args)?;
    crate::opening::open_now(app, &path);
    let canonical = fs::canonicalize(&path).unwrap_or(path.clone());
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
    let base = app
        .tabs
        .get(app.active)
        .and_then(|t| t.doc.path.as_ref())
        .and_then(|p| p.parent());
    resolve_in(base, path)
}

fn resolve_in(base: Option<&std::path::Path>, path: &str) -> Result<std::path::PathBuf, String> {
    let path = std::path::PathBuf::from(path.trim());
    if path.as_os_str().is_empty() {
        return Err("The path is empty.".into());
    }
    if fs::is_absolute(&path) {
        return Ok(path);
    }
    let base = base.ok_or_else(|| {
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
    let existed = write_new_file(&app.tabs, &path, text, overwrite)?;
    crate::opening::open_now(app, &path);
    let canonical = fs::canonicalize(&path).unwrap_or(path.clone());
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

/// Writes create_file's file: only over an existing one with `overwrite`,
/// and never over one open with unsaved changes. Whether it existed.
fn write_new_file(
    tabs: &[crate::app::Tab],
    path: &std::path::Path,
    text: &str,
    overwrite: bool,
) -> Result<bool, String> {
    if fs::is_dir(path) {
        return Err(format!("{} is a folder.", path.display()));
    }
    let existed = fs::exists(path);
    if existed && !overwrite {
        return Err(format!(
            "{} already exists. Set overwrite to replace it, or choose another path.",
            path.display()
        ));
    }
    // an open tab of the file with unsaved changes would lose them
    if existed {
        let canonical = fs::canonicalize(path).unwrap_or(path.to_path_buf());
        if tabs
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
        fs::create_dir_all(dir)
            .map_err(|e| format!("Cannot make the folder {}: {e}", dir.display()))?;
    }
    nex_core::safe_write::write(path, text)
        .map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
    Ok(existed)
}

/// save_document's Save As path: `None` to save to the document's own file.
fn save_as_target(args: &Value) -> Result<Option<std::path::PathBuf>, String> {
    match args.get("path").and_then(Value::as_str).map(str::trim) {
        Some(p) if !p.is_empty() => {
            let path = std::path::PathBuf::from(p);
            if !fs::is_absolute(&path) {
                return Err("Give an absolute path.".into());
            }
            Ok(Some(path))
        }
        _ => Ok(None),
    }
}

/// run_command's command: its name and id.
fn command_of(args: &Value) -> Result<(&str, i32), String> {
    let name = string(args, "command")?.trim();
    let id = crate::resources::command_id(name)
        .ok_or_else(|| format!("No command {name}; list_commands lists them."))?;
    Ok((name, id))
}

fn save(app: &mut App, args: &Value) -> Result<String, String> {
    let i = document(app, args)?;
    match save_as_target(args)? {
        Some(path) => {
            crate::csv_view::excel::saved_to(app, i, &path, |doc| doc.save_as(&path))
                .map_err(|e| format!("Cannot save {}: {e}", path.display()))?;
            crate::csv_view::excel::became(app, i);
            let id = app.tabs[i].id;
            app.watch.synced(id, path.clone());
            Ok(format!("Saved as {}.", path.display()))
        }
        None => {
            if app.tabs[i].doc.path.is_none() {
                return Err("The document is untitled: give a path to save it to.".into());
            }
            if app.save_tab(i, false) {
                Ok(format!("Saved {}.", app.tabs[i].full_name()))
            } else if crate::overwrite::asks(app, i) {
                Err(format!(
                    "{} was not saved yet: another program changed the file, and the user is asked what to do.",
                    app.tabs[i].full_name()
                ))
            } else if let Some(lost) = app.tabs[i].doc.lost_characters() {
                Err(format!(
                    "{} was not saved yet, the user is asked first. {lost}",
                    app.tabs[i].full_name()
                ))
            } else {
                Err(format!("{} was not saved.", app.tabs[i].full_name()))
            }
        }
    }
}

fn list_commands(app: &App, args: &Value) -> String {
    command_list(|id| app.command_title(id), args)
}

fn command_list(title_of: impl Fn(i32) -> String, args: &Value) -> String {
    let filter = args
        .get("filter")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_lowercase();
    let mut names: Vec<(&i32, &String)> = crate::resources::npp().command_names.iter().collect();
    names.sort_by_key(|(_, n)| n.as_str());
    let mut out = String::new();
    for (id, name) in names {
        let title = title_of(*id);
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
            None,
        )
        .unwrap();
        assert_eq!(r, "2\tb\n3\tc\n");
        assert_eq!(read(&d, &json!({}), None).unwrap(), "a\nb\nc\n");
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

    /// Every tool, by name, so each one has a test that names it.
    const ALL: [&str; 17] = [
        "list_documents",
        "read_document",
        "get_selection",
        "search",
        "open_file",
        "new_document",
        "create_file",
        "activate_document",
        "select_range",
        "replace_text",
        "insert_text",
        "replace_selection",
        "set_document_text",
        "save_document",
        "close_document",
        "list_commands",
        "run_command",
    ];

    fn tab(id: u64, text: &str, path: Option<std::path::PathBuf>) -> crate::app::Tab {
        let mut d = doc(text);
        d.path = path;
        crate::app::Tab {
            id,
            doc: d,
            view: Default::default(),
            untitled: format!("new {id}"),
            pinned: false,
            colour: None,
            split: Default::default(),
        }
    }

    /// A fresh folder under the temp folder.
    fn scratch(name: &str) -> std::path::PathBuf {
        // only characters every file system takes (Debug of SystemTime
        // has ':' and braces, which Windows refuses in a name)
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "notepadex-mcp-{name}-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn every_tool_is_listed_and_tested() {
        let defs = definitions();
        let listed: Vec<&str> = defs.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(
            listed, ALL,
            "a tool was added or removed: update ALL and its tests"
        );
    }

    #[test]
    fn every_tool_has_all_four_boolean_hints() {
        for t in definitions() {
            let name = t["name"].as_str().unwrap();
            let a = &t["annotations"];
            for key in [
                "readOnlyHint",
                "destructiveHint",
                "idempotentHint",
                "openWorldHint",
            ] {
                assert!(a[key].is_boolean(), "{name}: {key} is not true/false");
            }
            assert_eq!(a["title"], t["title"], "{name}");
            let read_only = a["readOnlyHint"] == true;
            // a read-only tool cannot also be destructive
            assert!(!(read_only && a["destructiveHint"] == true), "{name}");
            // a tool gated by "Allow changes" is never read-only
            if CHANGING.contains(&name) {
                assert!(!read_only, "{name} changes documents");
            }
        }
    }

    #[test]
    fn hints_match_what_each_tool_does() {
        let defs = definitions();
        let hint = |n: &str, key: &str| {
            let t = defs.iter().find(|t| t["name"] == n).unwrap();
            t["annotations"][key].as_bool().unwrap()
        };
        let ro = |n: &str| hint(n, "readOnlyHint");
        let destructive = |n: &str| hint(n, "destructiveHint");
        let idem = |n: &str| hint(n, "idempotentHint");
        for n in [
            "list_documents",
            "read_document",
            "get_selection",
            "search",
            "list_commands",
        ] {
            assert!(ro(n) && idem(n) && !destructive(n), "{n}");
        }
        for n in [
            "open_file",
            "activate_document",
            "select_range",
            "close_document",
        ] {
            assert!(!ro(n) && !destructive(n) && idem(n), "{n}");
        }
        assert!(!ro("new_document") && !idem("new_document"));
        assert!(!ro("insert_text") && !destructive("insert_text") && !idem("insert_text"));
        for n in [
            "create_file",
            "replace_text",
            "replace_selection",
            "set_document_text",
            "save_document",
            "run_command",
        ] {
            assert!(destructive(n), "{n}");
        }
        assert!(idem("set_document_text") && idem("save_document"));
        assert!(!idem("replace_text") && !idem("replace_selection") && !idem("create_file"));
        for n in ALL {
            assert_eq!(hint(n, "openWorldHint"), n == "run_command", "{n}");
        }
    }

    #[test]
    fn changes_are_refused_unless_allowed() {
        for name in ALL {
            let changing = CHANGING.contains(&name);
            assert_eq!(gate(name, false, true).is_err(), changing, "{name}");
            assert!(gate(name, true, true).is_ok(), "{name}");
        }
        assert!(gate("save_document", false, true)
            .unwrap_err()
            .contains("Allow changes"));
    }

    #[test]
    fn tools_that_need_a_document() {
        for name in ALL {
            let without = matches!(
                name,
                "open_file" | "new_document" | "create_file" | "list_commands" | "list_documents"
            );
            assert_eq!(gate(name, true, false).is_ok(), without, "{name}");
        }
        assert_eq!(
            gate("read_document", true, false).unwrap_err(),
            "No document is open."
        );
    }

    #[test]
    fn schemas_require_what_each_tool_needs() {
        let required = |n: &str| -> Vec<String> {
            let t = definitions().into_iter().find(|t| t["name"] == n).unwrap();
            assert_eq!(t["inputSchema"]["type"], "object", "{n}");
            t["inputSchema"]["required"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect()
        };
        assert!(required("list_documents").is_empty());
        assert!(required("read_document").is_empty());
        assert!(required("get_selection").is_empty());
        assert_eq!(required("search"), ["query"]);
        assert_eq!(required("open_file"), ["path"]);
        assert!(required("new_document").is_empty());
        assert_eq!(required("create_file"), ["text"]);
        assert_eq!(required("activate_document"), ["document"]);
        assert_eq!(required("select_range"), ["start_line"]);
        assert_eq!(required("replace_text"), ["old_text", "new_text"]);
        assert_eq!(required("insert_text"), ["text"]);
        assert_eq!(required("replace_selection"), ["text"]);
        assert_eq!(required("set_document_text"), ["text"]);
        assert!(required("save_document").is_empty());
        assert_eq!(required("close_document"), ["document"]);
        assert!(required("list_commands").is_empty());
        assert_eq!(required("run_command"), ["command"]);
    }

    #[test]
    fn list_documents_activate_and_close_find_tabs() {
        // the tab lookup behind list_documents' ids, activate_document and
        // close_document
        let tabs = [tab(7, "a", None), tab(9, "b", None)];
        assert_eq!(find_document(&tabs, 1, &json!({})).unwrap(), 1);
        assert_eq!(find_document(&tabs, 5, &json!({})).unwrap(), 1);
        assert_eq!(find_document(&tabs, 0, &json!({"document": 9})).unwrap(), 1);
        assert_eq!(
            find_document(&tabs, 0, &json!({"document": "9"})).unwrap(),
            1
        );
        assert_eq!(
            find_document(&tabs, 1, &json!({"document": "new 7"})).unwrap(),
            0
        );
        assert!(find_document(&tabs, 0, &json!({"document": 3}))
            .unwrap_err()
            .contains("list_documents"));
    }

    #[test]
    fn get_selection_and_select_range() {
        let mut d = doc("one\ntwo\nthree");
        let (a, c) = range(
            &d,
            &json!({"start_line": 2, "start_column": 2, "end_column": 4}),
        )
        .unwrap();
        d.select(a, c);
        let s = selections(&d, None);
        assert_eq!(s.len(), 1);
        let text = serde_json::to_string(&s[0]).unwrap();
        assert!(text.contains("\"wo\""), "{text}");
        assert!(range(&d, &json!({"start_line": 9})).is_err());
        assert!(range(&d, &json!({})).is_err());
    }

    #[test]
    fn search_finds_matches_with_options() {
        let tabs = [
            tab(1, "Alpha beta\nalphabet", None),
            tab(2, "nothing", None),
        ];
        let r = search_tabs(&tabs, 0, &json!({"query": "alpha"}), &|_| true).unwrap();
        assert_eq!(r.lines().count(), 2, "{r}");
        assert!(r.starts_with("new 1 (id 1):1:1: Alpha beta"), "{r}");
        let r = search_tabs(
            &tabs,
            0,
            &json!({"query": "alpha", "match_case": true}),
            &|_| true,
        )
        .unwrap();
        assert_eq!(r.lines().count(), 1, "{r}");
        let r = search_tabs(
            &tabs,
            0,
            &json!({"query": "alpha", "whole_word": true}),
            &|_| true,
        )
        .unwrap();
        assert_eq!(r.lines().count(), 1, "{r}");
        let r = search_tabs(&tabs, 0, &json!({"query": "b[ae]", "regex": true}), &|_| {
            true
        })
        .unwrap();
        assert_eq!(r.lines().count(), 2, "{r}");
        let r = search_tabs(&tabs, 0, &json!({"query": "a", "max_results": 1}), &|_| {
            true
        })
        .unwrap();
        assert!(r.contains("raise max_results"), "{r}");
        assert_eq!(
            search_tabs(&tabs, 0, &json!({"query": "zzz"}), &|_| true).unwrap(),
            "No matches."
        );
        assert_eq!(
            search_tabs(
                &tabs,
                0,
                &json!({"query": "nothing", "document": 1}),
                &|_| true
            )
            .unwrap(),
            "No matches."
        );
        assert!(search_tabs(&tabs, 0, &json!({"query": ""}), &|_| true).is_err());
        assert!(search_tabs(&tabs, 0, &json!({"query": "(", "regex": true}), &|_| true).is_err());
    }

    #[test]
    fn open_file_needs_an_existing_absolute_file() {
        let dir = scratch("open");
        let file = dir.join("a.txt");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(
            open_target(&json!({"path": file.to_str().unwrap()})).unwrap(),
            file
        );
        assert!(open_target(&json!({"path": "relative.txt"})).is_err());
        assert!(open_target(&json!({"path": dir.to_str().unwrap()})).is_err());
        assert!(open_target(&json!({"path": dir.join("missing").to_str().unwrap()})).is_err());
        assert!(open_target(&json!({})).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn create_file_writes_without_clobbering() {
        let dir = scratch("create");
        // a relative path goes in the active document's folder
        let file = resolve_in(Some(&dir), "sub/new.txt").unwrap();
        assert_eq!(file, dir.join("sub").join("new.txt"));
        assert!(resolve_in(None, "new.txt").is_err());
        assert!(resolve_in(None, "  ").is_err());

        assert!(!write_new_file(&[], &file, "one", false).unwrap());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one");
        // an existing file needs overwrite
        assert!(write_new_file(&[], &file, "two", false)
            .unwrap_err()
            .contains("overwrite"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one");
        assert!(write_new_file(&[], &file, "two", true).unwrap());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two");
        // never over a folder, or a tab with unsaved changes
        assert!(write_new_file(&[], &dir, "x", true).is_err());
        let mut open = tab(1, "", Some(nex_core::fs::canonicalize(&file).unwrap()));
        open.doc.insert("unsaved");
        assert!(write_new_file(&[open], &file, "three", true)
            .unwrap_err()
            .contains("unsaved"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn new_document_and_set_document_text() {
        // what new_document does with its text, and set_document_text
        let mut d = Document::new();
        d.insert("hello");
        assert_eq!(d.text(), "hello");
        d.set_text("a\nb");
        assert_eq!(d.text(), "a\nb");
        assert_eq!(d.len_lines(), 2);
    }

    #[test]
    fn replace_selection_and_insert_text() {
        let mut d = doc("abc");
        d.select(1, 2);
        d.begin_undo_group();
        d.insert("X");
        d.end_undo_group();
        assert_eq!(d.text(), "aXc");
        insert_text(&mut d, &json!({"text": "!", "line": 1, "column": 1})).unwrap();
        assert_eq!(d.text(), "!aXc");
        assert!(insert_text(&mut d, &json!({})).is_err());
    }

    #[test]
    fn save_document_takes_an_absolute_path() {
        assert_eq!(save_as_target(&json!({})).unwrap(), None);
        assert_eq!(save_as_target(&json!({"path": "  "})).unwrap(), None);
        assert!(save_as_target(&json!({"path": "rel.txt"})).is_err());
        let dir = scratch("save");
        let file = dir.join("saved.txt");
        let target = save_as_target(&json!({"path": file.to_str().unwrap()}))
            .unwrap()
            .unwrap();
        let mut d = doc("saved text");
        d.save_as(&target).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "saved text");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn list_commands_and_run_command() {
        let all = command_list(|_| String::new(), &json!({}));
        assert!(
            all.lines().any(|l| l == "IDM_EDIT_UPPERCASE"),
            "list_commands misses it"
        );
        let some = command_list(|_| String::new(), &json!({"filter": "edit_upper"}));
        assert!(
            some.lines()
                .all(|l| l.to_lowercase().contains("edit_upper")),
            "{some}"
        );
        assert!(!some.is_empty());
        // titles are searched too
        let titled = command_list(
            |id| {
                if Some(id) == crate::resources::command_id("IDM_EDIT_UPPERCASE") {
                    "Make Shouty".into()
                } else {
                    String::new()
                }
            },
            &json!({"filter": "shouty"}),
        );
        assert_eq!(titled, "IDM_EDIT_UPPERCASE - Make Shouty\n");
        assert_eq!(
            command_list(|_| String::new(), &json!({"filter": "zzzz-none"})),
            "No commands match."
        );

        let args = json!({"command": " IDM_EDIT_UPPERCASE "});
        let (name, id) = command_of(&args).unwrap();
        assert_eq!(name, "IDM_EDIT_UPPERCASE");
        assert_eq!(Some(id), crate::resources::command_id("IDM_EDIT_UPPERCASE"));
        assert!(command_of(&json!({"command": "IDM_NOPE"}))
            .unwrap_err()
            .contains("list_commands"));
        assert!(command_of(&json!({})).is_err());
    }
}
