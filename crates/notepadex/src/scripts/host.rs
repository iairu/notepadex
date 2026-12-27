//! What scripts ask of the app (`npp` and the documents), by name. The
//! text of a document is crate::scripts::docops.

use super::docops::{self, Args};
use super::engine::Val;
use crate::app::App;
use crate::find::Mode;
use crate::find_macro::{Button, FindStep};
use crate::shortcuts;
use egui::{Key, Modifiers};
use nex_core::Encoding;
use std::path::PathBuf;

/// The answer to a call: now, or when the user has given it.
pub enum Outcome {
    Now(Result<Val, String>),
    Later(Later),
}

/// What a script waits for.
#[derive(Debug, Clone)]
pub enum Later {
    Message {
        title: String,
        text: String,
    },
    Confirm {
        title: String,
        text: String,
    },
    Prompt {
        title: String,
        text: String,
        value: String,
    },
    Choose {
        title: String,
        items: Vec<String>,
        filter: String,
    },
    /// The document is closed, or stays open.
    Closed(u64),
}

const ENCODINGS: &[(&str, Encoding)] = &[
    ("ansi", Encoding::Ansi),
    ("utf-8", Encoding::Utf8),
    ("utf-8-bom", Encoding::Utf8Bom),
    ("utf-16be", Encoding::Utf16BeBom),
    ("utf-16le", Encoding::Utf16LeBom),
];

/// "Ctrl+Shift+Right" as a key press.
pub fn parse_key(text: &str) -> Result<(Key, Modifiers), String> {
    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    let mut rest = text.trim();
    while let Some((m, r)) = rest.split_once('+') {
        match m.trim().to_lowercase().as_str() {
            "ctrl" | "cmd" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            _ => break,
        }
        rest = r.trim();
    }
    let named = match rest.to_lowercase().as_str() {
        "delete" => Some(Key::Delete),
        "insert" => Some(Key::Insert),
        "escape" => Some(Key::Escape),
        "space" => Some(Key::Space),
        "pageup" => Some(Key::PageUp),
        "pagedown" => Some(Key::PageDown),
        _ => shortcuts::KEYS
            .iter()
            .find(|(_, _, n)| n.eq_ignore_ascii_case(rest))
            .map(|(_, k, _)| *k)
            .or_else(|| Key::from_name(rest)),
    };
    match named {
        Some(k) => Ok((k, shortcuts::modifiers(ctrl, alt, shift))),
        None => Err(format!("there is no key \"{text}\"")),
    }
}

/// A command's name without what tells nothing apart: case, "...", the
/// way menu levels are written, and the old name of the Plugins menu.
fn plain(name: &str) -> String {
    let name = name.replace(" > ", ": ");
    crate::native_lang::current_label(&name)
        .replace(['…', '&'], "")
        .replace("...", "")
        .trim()
        .to_lowercase()
}

/// The command `name` stands for: "IDM_EDIT_UPPERCASE", its menu path
/// ("Edit > Convert Case to > UPPERCASE") or its number.
fn command_id(app: &App, name: &str) -> Option<i32> {
    if let Some(id) = crate::resources::command_id(name).or_else(|| name.parse().ok()) {
        return Some(id);
    }
    let wanted = plain(name);
    let commands = || {
        app.palette.entries.iter().filter_map(|e| match e.action {
            crate::palette::Action::Command(id) => Some((plain(&e.label), id)),
            _ => None,
        })
    };
    commands().find(|(l, _)| *l == wanted).map(|(_, id)| id)
}

/// How a script names command `id`, and the command's title.
pub fn command_name(app: &App, id: i32) -> (String, String) {
    let label = app
        .palette
        .entries
        .iter()
        .find(|e| e.action == crate::palette::Action::Command(id))
        .map(|e| e.label.replace(": ", " > "));
    if let Some(name) = crate::resources::npp().command_names.get(&id) {
        return (name.clone(), label.unwrap_or_default());
    }
    match label {
        Some(l) => (l, String::new()),
        None => (id.to_string(), String::new()),
    }
}

/// The tab a script means by `id` (0: the active one): the one that holds
/// the document, when it is a clone.
fn tab_index(app: &App, id: i64) -> Result<usize, String> {
    let i = if id == 0 {
        app.active.min(app.tabs.len() - 1)
    } else {
        app.tabs
            .iter()
            .position(|t| t.id as i64 == id)
            .ok_or("the document is closed")?
    };
    Ok(crate::views::document_index(app, i))
}

/// The document is shown as something else than text: its text must not be
/// changed under that.
fn not_text(app: &App, i: usize) -> bool {
    crate::hex_view::shows(app, i)
        || crate::image_view::shows(app, i)
        || crate::pdf_view::shows(app, i)
        || crate::canvas::shows(app, i)
        || crate::umlet::shows(app, i)
        || crate::diagram::shows(app, i)
}

/// A script is about to change tab `i`: refused when it is read-only,
/// else what the script does there becomes one undo step.
fn begin_change(app: &mut App, i: usize) -> Result<(), String> {
    if app.tabs[i].view.read_only {
        return Err("the document is read-only".into());
    }
    if not_text(app, i) {
        return Err("the document is not shown as text".into());
    }
    let tab = &mut app.tabs[i];
    if !tab.doc.in_undo_group() {
        tab.doc.begin_undo_group();
        app.scripts.groups.push(tab.id);
    }
    Ok(())
}

/// Ends the undo steps [`begin_change`] opened.
pub fn end_changes(app: &mut App) {
    for id in std::mem::take(&mut app.scripts.groups) {
        if let Some(t) = app.tabs.iter_mut().find(|t| t.id == id) {
            t.doc.end_undo_group();
        }
    }
}

fn absolute(path: &str) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.into())
}

/// Does what a script asked for. `nested`: the app waits for the script,
/// so nothing can be asked of the user.
pub fn call(app: &mut App, ctx: &egui::Context, op: &str, args: &[Val], nested: bool) -> Outcome {
    let a = Args(args);
    let later = match op {
        "message" => a.str(0, "the text").map(|text| Later::Message {
            text,
            title: a.str(1, "").unwrap_or_else(|_| "Script".into()),
        }),
        "confirm" => a.str(0, "the question").map(|text| Later::Confirm {
            text,
            title: a.str(1, "").unwrap_or_else(|_| "Script".into()),
        }),
        "prompt" => a.str(0, "the question").map(|text| Later::Prompt {
            text,
            value: a.str(1, "").unwrap_or_default(),
            title: a.str(2, "").unwrap_or_else(|_| "Script".into()),
        }),
        "choose" => match a.get(0) {
            Val::List(v) => (0..v.len())
                .map(|i| Args(v).str(i, "each choice"))
                .collect::<Result<Vec<_>, _>>()
                .map(|items| Later::Choose {
                    items,
                    title: a.str(1, "").unwrap_or_else(|_| "Script".into()),
                    filter: String::new(),
                }),
            _ => Err("the choices must be a list of texts".into()),
        },
        "close" => match tab_index(app, a.int(0, "the document").unwrap_or(0)) {
            Ok(i) => {
                let id = app.tabs[i].id;
                if a.bool(1, false) {
                    end_changes(app);
                    app.tabs[i].doc.mark_clean();
                }
                if !nested {
                    app.request_close([id]);
                }
                Ok(Later::Closed(id))
            }
            Err(e) => Err(e),
        },
        _ => return Outcome::Now(now(app, ctx, op, args)),
    };
    match later {
        Ok(_) if nested => Outcome::Now(Err(format!(
            "{op} cannot be used here: NotepadEX is waiting for the script"
        ))),
        Ok(l) => Outcome::Later(l),
        Err(e) => Outcome::Now(Err(e)),
    }
}

/// `npp.search(button, options)`: a button of the Find dialog.
fn search_step(a: &Args) -> Result<FindStep, String> {
    let name = a.str(0, "the button")?;
    let button = Button::by_name(&name).ok_or_else(|| {
        let all: Vec<&str> = Button::names().collect();
        format!("there is no search \"{name}\": they are {}", all.join(", "))
    })?;
    let mut step = FindStep::new(button);
    let options = match a.get(1) {
        Val::Map(options) => options.as_slice(),
        Val::Nil => &[],
        _ => return Err("the options must be a table, such as { find = \"a\" }".into()),
    };
    for (key, v) in options {
        let on = !matches!(v, Val::Nil | Val::Bool(false));
        let text = || Args(std::slice::from_ref(v)).str(0, key);
        match key.as_str() {
            "find" => step.find = text()?,
            "replace" => step.replace = text()?,
            "folder" => step.folder = text()?,
            "filters" => step.filters = text()?,
            "regex" if on => step.mode = Mode::Regex,
            "extended" if on => step.mode = Mode::Extended,
            "regex" | "extended" => {}
            _ if step.set_option(key, on) => {}
            _ => return Err(format!("\"{name}\" has no option \"{key}\"")),
        }
    }
    Ok(step)
}

fn now(app: &mut App, ctx: &egui::Context, op: &str, args: &[Val]) -> Result<Val, String> {
    let a = Args(args);
    Ok(match op {
        // ----- npp
        "documents" => Val::List(
            (0..app.tabs.len())
                .filter(|&i| crate::views::document_index(app, i) == i)
                .map(|i| app.tabs[i].id.into())
                .collect(),
        ),
        "command" => {
            let id = match a.get(0) {
                Val::Int(n) => *n as i32,
                _ => {
                    let name = a.str(0, "the command")?;
                    command_id(app, &name).ok_or_else(|| {
                        format!("there is no command \"{name}\" (npp.commands() lists them)")
                    })?
                }
            };
            if !app.command_enabled(id) {
                return Ok(Val::Bool(false));
            }
            // a macro being recorded has the script, not what it does
            let recording = std::mem::take(&mut app.macros.recording);
            app.run_command(ctx, id);
            crate::saving::wait_all(app);
            app.macros.recording = recording;
            Val::Bool(true)
        }
        "search" => {
            let step = search_step(&a)?;
            crate::find_ops::search(app, ctx, &step).into()
        }
        "commands" => {
            let filter = a.str(0, "").map(|f| plain(&f)).unwrap_or_default();
            Val::List(
                app.palette
                    .entries
                    .iter()
                    .filter(|e| matches!(e.action, crate::palette::Action::Command(_)))
                    .filter(|e| plain(&e.label).contains(&filter))
                    .map(|e| e.label.replace(": ", " > ").into())
                    .collect(),
            )
        }
        "languages" => Val::List(
            nex_core::lang::LANGUAGES
                .iter()
                .map(|l| l.name.into())
                .collect(),
        ),
        "run" => {
            let line = a.str(0, "the command line")?;
            crate::dialog_ops::launch(app, ctx, &line);
            Val::Nil
        }
        "status" => {
            app.notify(ctx, a.str(0, "the text")?);
            Val::Nil
        }
        "clipboard" => crate::platform::clipboard_text().unwrap_or_default().into(),
        "set_clipboard" => {
            ctx.copy_text(a.str(0, "the text")?);
            Val::Nil
        }
        "save_all" => {
            end_changes(app);
            crate::prefs::save_all(app);
            Val::Nil
        }
        "config_dir" => crate::app::config_dir().display().to_string().into(),
        "workspace_folders" => Val::List(
            app.panels
                .folders
                .iter()
                .map(|f| f.display().to_string().into())
                .collect(),
        ),
        "open" => {
            let name = a.str(0, "the path")?;
            if name.contains("://") {
                app.open_path(std::path::Path::new(&name));
                return Ok(Val::Nil);
            }
            let path = absolute(&name);
            if !path.is_file() {
                return Err(format!("there is no file \"{}\"", path.display()));
            }
            app.open_path(&path);
            // not when it asks something first (a password, its size)
            let path = nex_core::fs::canonicalize(&path).unwrap_or(path);
            let path = nex_core::wsl::normalize(&path);
            match app.tabs.iter().find(|t| t.doc.path.as_ref() == Some(&path)) {
                Some(t) => t.id.into(),
                None => Val::Nil,
            }
        }
        "new" => {
            app.new_document();
            if !a.is_nil(0) {
                let i = app.active.min(app.tabs.len() - 1);
                begin_change(app, i)?;
                let text = [Val::Str(a.str(0, "the text")?)];
                docops::run(&mut app.tabs[i].doc, "set_text", &text).transpose()?;
            }
            app.tab().id.into()
        }
        // ----- a document
        _ => {
            let i = tab_index(app, a.int(0, "the document")?)?;
            return document(app, ctx, i, op, args.get(1..).unwrap_or_default());
        }
    })
}

fn document(
    app: &mut App,
    ctx: &egui::Context,
    i: usize,
    op: &str,
    args: &[Val],
) -> Result<Val, String> {
    let a = Args(args);
    Ok(match op {
        "id" => app.tabs[i].id.into(),
        "name" => app.tabs[i].name().into(),
        "activate" => {
            app.activate(i);
            Val::Nil
        }
        "language" => crate::lsp::language_of(app, i).name.into(),
        "set_language" => {
            let name = a.str(0, "the language")?;
            let language = nex_core::lang::LANGUAGES
                .iter()
                .find(|l| {
                    l.name.eq_ignore_ascii_case(&name) || l.short_name.eq_ignore_ascii_case(&name)
                })
                .ok_or_else(|| {
                    format!("there is no language \"{name}\" (npp.languages() lists them)")
                })?;
            let id = app.tabs[i].id;
            app.lsp.chosen.insert(id, language);
            Val::Nil
        }
        "encoding" => {
            let e = app.tabs[i].doc.encoding;
            match (ENCODINGS.iter().find(|(_, x)| *x == e), e) {
                (Some((name, _)), _) => (*name).into(),
                (None, Encoding::CodePage(cp)) => format!("cp{cp}").into(),
                _ => e.display_name().into(),
            }
        }
        "set_encoding" => {
            let name = a.str(0, "the encoding")?.to_lowercase();
            let (_, e) = ENCODINGS.iter().find(|(n, _)| *n == name).ok_or_else(|| {
                let all: Vec<&str> = ENCODINGS.iter().map(|e| e.0).collect();
                format!("\"{name}\" is not one of {}", all.join(", "))
            })?;
            let doc = &mut app.tabs[i].doc;
            if doc.encoding != *e {
                doc.encoding = *e;
                doc.mark_dirty();
            }
            Val::Nil
        }
        "is_read_only" => app.tabs[i].view.read_only.into(),
        "set_read_only" => {
            app.tabs[i].view.read_only = a.bool(0, true);
            Val::Nil
        }
        "save" => {
            end_changes(app);
            app.save_tab(i, false).into()
        }
        "save_as" => {
            let path = absolute(&a.str(0, "the path")?);
            end_changes(app);
            let id = app.tabs[i].id;
            let old = app.tabs[i].doc.path.replace(path);
            let saved = app.save_tab(i, false);
            if !saved {
                if let Some(t) = app.tabs.iter_mut().find(|t| t.id == id) {
                    t.doc.path = old;
                }
            }
            saved.into()
        }
        "copy" | "cut" => {
            let line = crate::editing_prefs::read(&app.dialogs).line_copy_cut;
            if op == "copy" {
                if let Some(t) = crate::editor::copy_text(&app.tabs[i].doc, line) {
                    ctx.copy_text(t);
                }
            } else {
                begin_change(app, i)?;
                let width = crate::lang_prefs::active_tab_width(app);
                let tab = &mut app.tabs[i];
                crate::editor::cut_multi(&mut tab.doc, &mut tab.view, width, line, |t| {
                    ctx.copy_text(t)
                });
            }
            Val::Nil
        }
        "type" => {
            begin_change(app, i)?;
            let text = a.str(0, "the text")?;
            crate::macros::type_text(&mut app.tabs[i], &text);
            Val::Nil
        }
        "key" => {
            let (key, modifiers) = parse_key(&a.str(0, "the key")?)?;
            begin_change(app, i)?;
            let settings = app.settings;
            let tab = &mut app.tabs[i];
            crate::editor::handle_key(&mut tab.doc, &mut tab.view, key, modifiers, 20, &settings);
            tab.view.reveal_caret = true;
            Val::Nil
        }
        _ => {
            if docops::changes_text(op) {
                begin_change(app, i)?;
            }
            let tab = &mut app.tabs[i];
            let before = (tab.doc.sel, tab.doc.revision());
            let r = docops::run(&mut tab.doc, op, args)
                .unwrap_or_else(|| Err(format!("there is no function \"{op}\"")))?;
            if (tab.doc.sel, tab.doc.revision()) != before {
                tab.view.rect = None;
                tab.view.reveal_caret = true;
            }
            r
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_by_the_old_name_of_the_plugins_menu() {
        let new = plain("Plugins: MIME Tools: Base64 Encode");
        for name in [
            "NPP Plug-Ins > MIME Tools > Base64 Encode",
            "npp plug-ins: MIME Tools: Base64 Encode...",
        ] {
            assert_eq!(plain(name), new);
        }
    }

    #[test]
    fn keys_by_name() {
        let ctrl = shortcuts::modifiers(true, false, false);
        assert_eq!(parse_key("Right"), Ok((Key::ArrowRight, Modifiers::NONE)));
        assert_eq!(parse_key("ctrl+Home"), Ok((Key::Home, ctrl)));
        assert_eq!(
            parse_key("Ctrl+Alt+Shift+Delete"),
            Ok((Key::Delete, shortcuts::modifiers(true, true, true)))
        );
        assert!(parse_key("Ctrl+Nonsense").is_err());
        // every key a macro can hold comes back
        for (_, key, _) in shortcuts::KEYS {
            let k = egui::KeyboardShortcut::new(ctrl, *key);
            assert_eq!(parse_key(&shortcuts::written(&k)), Ok((*key, ctrl)));
        }
    }

    #[test]
    fn menu_paths_are_compared_plainly() {
        assert_eq!(
            plain("Edit > Convert Case to > UPPERCASE"),
            plain("Edit: Convert Case to: UPPERCASE")
        );
        assert_eq!(plain("File > Open..."), plain("file: open"));
    }
}
