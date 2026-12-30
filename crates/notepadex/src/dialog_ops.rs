//! What the dialogs drawn from their templates do: the hash generators,
//! Find Characters in Range, Run, Windows, Debug Info and Command Line
//! Arguments. `dialogs::show_generic` draws them and hands their events
//! here.

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};
use crate::hash::Kind;

pub const HASH_TEXT: &str = "IDD_HASHFROMTEXT_DLG";
pub const HASH_FILES: &str = "IDD_HASHFROMFILES_DLG";
pub const FIND_CHARS: &str = "IDD_FINDCHARACTERS";
pub const RUN: &str = "IDD_RUN_DLG";
pub const WINDOWS: &str = "IDD_WINDOWS";
pub const DEBUG_INFO: &str = "IDD_DEBUGINFOBOX";
pub const CMDLINE: &str = "IDD_COMMANDLINEARGSBOX";

/// Where a dialog keeps the hash it makes.
const KIND: &str = "#kind";

fn kind_of(state: &DialogState) -> Kind {
    match state.text(KIND) {
        "SHA-1" => Kind::Sha1,
        "SHA-256" => Kind::Sha256,
        "SHA-512" => Kind::Sha512,
        _ => Kind::Md5,
    }
}

/// A title other than the template's caption: the hash dialogs name the
/// hash they make, as Notepad++ does.
pub fn title(name: &str, state: &DialogState) -> Option<String> {
    match name {
        HASH_TEXT => Some(crate::said!("Generate {} digest", kind_of(state).name())),
        HASH_FILES => Some(format!(
            "Generate {} digest from files",
            kind_of(state).name()
        )),
        crate::udl::STRING | crate::udl::STYLER => crate::udl::title(name, state),
        crate::netpath::DIALOG => crate::netpath::title(state),
        _ => None,
    }
}

/// A template other than the one of the resources.
pub fn template(name: &str) -> Option<&'static nex_rc::Dialog> {
    match name {
        crate::shortcuts::MAPPER => Some(crate::shortcuts::mapper_template()),
        crate::shortcuts::EDIT_KEY => Some(crate::shortcuts::key_template()),
        crate::shortcuts::EDIT_SCINT => Some(crate::shortcuts::press::scintilla_template()),
        crate::styler::DIALOG => Some(crate::styler::template()),
        crate::plugins_admin::DIALOG => Some(crate::plugins_admin::template()),
        crate::udl::DIALOG => Some(crate::udl::template()),
        crate::udl::STYLER => Some(crate::udl::styler_template()),
        _ => None,
    }
}

/// Controls to leave out for now.
pub fn hidden(name: &str, state: &DialogState) -> Vec<String> {
    let names = match name {
        crate::styler::DIALOG => crate::styler::hidden(state),
        crate::plugins_admin::DIALOG => crate::plugins_admin::hidden(state),
        crate::udl::DIALOG => return crate::udl::hidden(state),
        crate::udl::STYLER => return crate::udl::styler_hidden(state),
        _ => crate::shortcuts::hidden(name, state),
    };
    names.into_iter().map(String::from).collect()
}

/// A template dialog closed (by its buttons or the title bar).
pub fn closed(app: &mut App, name: &str) {
    if name == crate::styler::DIALOG && app.styler.model.take().is_some() {
        // closed without Save & Close: the theme as it was
        app.syntax.set_preview(None);
    }
    if name == crate::netpath::DIALOG {
        crate::netpath::closed();
    }
    if name == crate::app::SAVE_OR_NOT && !app.close_queue.is_empty() {
        // the title bar's close button: Cancel
        app.save_or_not_answer
            .get_or_insert(crate::app::SaveOrNot::Cancel);
    }
}

/// The buttons of the Save box for several files: Yes, No, Cancel,
/// Yes to all (`IDRETRY`) and No to all (`IDIGNORE`), as Notepad++ has them.
fn save_or_not(app: &mut App, events: &DialogEvents) -> bool {
    use crate::app::SaveOrNot;
    let answer = match events.clicked.as_deref() {
        Some("IDYES") => SaveOrNot::Yes,
        Some("IDNO") => SaveOrNot::No,
        Some("IDCANCEL") => SaveOrNot::Cancel,
        Some("IDRETRY") => SaveOrNot::YesToAll,
        Some("IDIGNORE") => SaveOrNot::NoToAll,
        _ => return false,
    };
    app.save_or_not_answer = Some(answer);
    app.dialogs.close_generic(crate::app::SAVE_OR_NOT);
    true
}

/// Handles the events of a template dialog. True when the dialog took care
/// of its buttons itself (then OK does not close it).
pub fn handle(
    app: &mut App,
    ctx: &egui::Context,
    name: &str,
    state: &mut DialogState,
    events: &DialogEvents,
) -> bool {
    match name {
        HASH_TEXT => hash_text(ctx, state, events),
        HASH_FILES => hash_files(app, ctx, state, events),
        FIND_CHARS => find_chars(app, ctx, state, events),
        RUN => run(app, ctx, state, events),
        WINDOWS => windows(app, ctx, state, events),
        crate::shortcuts::MAPPER | crate::shortcuts::EDIT_KEY | crate::shortcuts::EDIT_SCINT => {
            crate::shortcuts::handle(app, name, state, events)
        }
        crate::styler::DIALOG => crate::styler::handle(app, ctx, state, events),
        crate::plugins_admin::DIALOG => crate::plugins_admin::handle(app, ctx, state, events),
        crate::udl::DIALOG | crate::udl::STRING | crate::udl::STYLER => {
            crate::udl::handle(app, ctx, name, state, events)
        }
        crate::prefs::SAVE_ALL => crate::prefs::save_all_box(app, events),
        crate::app::SAVE_OR_NOT => save_or_not(app, events),
        crate::netpath::DIALOG => crate::netpath::handle(app, events),
        crate::find_ops::FIND_IN => crate::find_ops::handle_find_in(app, ctx, state, events),
        DEBUG_INFO => {
            if events.clicked.as_deref() == Some("IDC_DEBUGINFO_COPYLINK") {
                ctx.copy_text(state.text("IDC_DEBUGINFO_EDIT").to_string());
            }
            false
        }
        _ => false,
    }
}

// ----- hashes ----------------------------------------------------------------

pub fn open_hash_text(app: &mut App, kind: Kind) {
    let s = app.dialogs.open_generic(HASH_TEXT);
    *s = DialogState::default();
    s.set_text(KIND, kind.name());
    s.focus = Some("IDC_HASH_TEXT_EDIT".into());
}

pub fn open_hash_files(app: &mut App, kind: Kind) {
    let s = app.dialogs.open_generic(HASH_FILES);
    *s = DialogState::default();
    s.set_text(KIND, kind.name());
}

/// The digests of a text: of all of it, or of each line followed by the
/// line, as Notepad++'s HashFromTextDlg writes them.
pub fn hash_of_text(kind: Kind, text: &str, each_line: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    if !each_line {
        return crate::hash::hex(kind, text.as_bytes());
    }
    let mut out = String::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        out += &crate::hash::hex(kind, line.as_bytes());
        out += "  ";
        out += line;
        out += "\n";
    }
    out
}

fn hash_text(ctx: &egui::Context, state: &mut DialogState, events: &DialogEvents) -> bool {
    if events.changed.is_some() {
        let result = hash_of_text(
            kind_of(state),
            state.text("IDC_HASH_TEXT_EDIT"),
            state.checked("IDC_HASH_EACHLINE_CHECK"),
        );
        state.set_text("IDC_HASH_RESULT_FOMTEXT_EDIT", result);
    }
    if events.clicked.as_deref() == Some("IDC_HASH_FROMTEXT_TOCLIPBOARD_BUTTON") {
        let text = state.text("IDC_HASH_RESULT_FOMTEXT_EDIT").to_string();
        if !text.is_empty() {
            ctx.copy_text(text);
        }
    }
    false
}

fn hash_files(
    app: &mut App,
    ctx: &egui::Context,
    state: &mut DialogState,
    events: &DialogEvents,
) -> bool {
    match events.clicked.as_deref() {
        Some("IDC_HASH_FILEBROWSER_BUTTON") => {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(files) = rfd::FileDialog::new().pick_files() {
                let kind = kind_of(state);
                let mut paths = String::new();
                let mut hashes = String::new();
                for f in files {
                    match std::fs::read(&f) {
                        Ok(bytes) => {
                            paths += &format!("{}\n", f.display());
                            hashes +=
                                &format!("{}  {}\n", crate::hash::hex(kind, &bytes), f.display());
                        }
                        Err(e) => app.notify(ctx, format!("{}: {e}", f.display())),
                    }
                }
                state.set_text("IDC_HASH_PATH_EDIT", paths);
                state.set_text("IDC_HASH_RESULT_EDIT", hashes);
            }
            #[cfg(target_arch = "wasm32")]
            {
                // the open documents stand for the files of the browser
                let kind = kind_of(state);
                let mut paths = String::new();
                let mut hashes = String::new();
                for t in &app.tabs {
                    let bytes = t.doc.to_bytes();
                    paths += &format!("{}\n", t.full_name());
                    hashes += &format!("{}  {}\n", crate::hash::hex(kind, &bytes), t.full_name());
                }
                let _ = ctx;
                state.set_text("IDC_HASH_PATH_EDIT", paths);
                state.set_text("IDC_HASH_RESULT_EDIT", hashes);
            }
        }
        Some("IDC_HASH_TOCLIPBOARD_BUTTON") => {
            let text = state.text("IDC_HASH_RESULT_EDIT").to_string();
            if !text.is_empty() {
                ctx.copy_text(text);
            }
        }
        _ => {}
    }
    false
}

// ----- Find Characters in Range ----------------------------------------------

pub fn open_find_chars(app: &mut App) {
    let s = app.dialogs.open_generic(FIND_CHARS);
    if s.texts.is_empty() {
        s.texts.insert(
            "radio:ID_FINDCHAR_DIRUP".into(),
            "ID_FINDCHAR_DIRDOWN".into(),
        );
        s.set_checked("ID_FINDCHAR_WRAP", true);
        s.set_text("IDC_RANGESTART_EDIT", "");
        s.set_text("IDC_RANGEEND_EDIT", "");
    }
}

/// The bytes a character is made of in the editor: UTF-8 for Unicode
/// documents, the code page otherwise (Notepad++ searches Scintilla's
/// bytes).
fn char_bytes(c: char, enc: nex_core::Encoding) -> Vec<u8> {
    use nex_core::Encoding::*;
    match enc {
        Utf8 | Utf8Bom | Utf16BeBom | Utf16LeBom => c.to_string().into_bytes(),
        other => nex_core::encode(&c.to_string(), other),
    }
}

/// The first character after (or before, going up) the caret with a byte
/// in `lo..=hi`; the search starts again at the other end with `wrap`.
pub fn find_char_in_range(
    doc: &nex_core::Document,
    lo: u8,
    hi: u8,
    up: bool,
    wrap: bool,
) -> Option<usize> {
    let chars: Vec<char> = doc.text().chars().collect();
    let hit = |i: usize| {
        char_bytes(chars[i], doc.encoding)
            .iter()
            .any(|b| (lo..=hi).contains(b))
    };
    let n = chars.len();
    if up {
        let from = doc.sel.start();
        (0..from)
            .rev()
            .find(|&i| hit(i))
            .or_else(|| wrap.then(|| (from..n).rev().find(|&i| hit(i))).flatten())
    } else {
        let from = doc.sel.end();
        (from..n)
            .find(|&i| hit(i))
            .or_else(|| wrap.then(|| (0..from).find(|&i| hit(i))).flatten())
    }
}

fn find_chars(
    app: &mut App,
    ctx: &egui::Context,
    state: &mut DialogState,
    events: &DialogEvents,
) -> bool {
    if events.clicked.as_deref() != Some("ID_FINDCHAR_NEXT") {
        return false;
    }
    let (lo, hi) = match state.radio("IDC_NONASCCI_RADIO").as_str() {
        "IDC_ASCCI_RADIO" => (0u8, 127u8),
        "IDC_MYRANGE_RADIO" => {
            let a = state.text("IDC_RANGESTART_EDIT").trim().parse::<u16>();
            let b = state.text("IDC_RANGEEND_EDIT").trim().parse::<u16>();
            match (a, b) {
                (Ok(a), Ok(b)) if a <= 255 && b <= 255 && a <= b => (a as u8, b as u8),
                _ => {
                    app.dialogs
                        .message("Range Value problem", "You should type between 0 and 255.");
                    return true;
                }
            }
        }
        _ => (128, 255),
    };
    let up = state.radio("ID_FINDCHAR_DIRUP") == "ID_FINDCHAR_DIRUP";
    let wrap = state.checked("ID_FINDCHAR_WRAP");
    let tab = app.tab();
    match find_char_in_range(&tab.doc, lo, hi, up, wrap) {
        Some(i) => {
            tab.doc.select(i, i + 1);
            tab.view.reveal_caret = true;
        }
        None => app.notify(ctx, "Find Characters in Range: no character found"),
    }
    true
}

// ----- Run -------------------------------------------------------------------

/// The variables of Run, the Run menu commands and Print headers.
pub const VARIABLES: [&str; 11] = [
    "$(FULL_CURRENT_PATH)",
    "$(CURRENT_DIRECTORY)",
    "$(FILE_NAME)",
    "$(NAME_PART)",
    "$(EXT_PART)",
    "$(CURRENT_WORD)",
    "$(CURRENT_LINE)",
    "$(CURRENT_COLUMN)",
    "$(CURRENT_LINESTR)",
    "$(NPP_DIRECTORY)",
    "$(NPP_FULL_FILE_PATH)",
];

/// Replaces the variables of a command line with the current document's
/// values, and `$(SYS.NAME)` with the environment variable.
pub fn expand_variables(app: &mut App, command: &str) -> String {
    let tab = app.tab();
    let doc = &tab.doc;
    let full = tab.full_name();
    let path = doc
        .path
        .clone()
        .unwrap_or_else(|| tab.untitled.clone().into());
    let dir = path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let file = path
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    let name = path
        .file_stem()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let word = if doc.sel.is_empty() {
        let (s, e) = doc.word_at(doc.sel.caret);
        doc.slice(s, e)
    } else {
        doc.selected_text()
    };
    let line = doc.line_of(doc.sel.caret);
    let column = doc.sel.caret - doc.line_start(line);
    let line_text = doc.line_text(line);
    let exe = std::env::current_exe().unwrap_or_default();
    let exe_dir = exe
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let mut out = command
        .replace("$(FULL_CURRENT_PATH)", &full)
        .replace("$(CURRENT_DIRECTORY)", &dir)
        .replace("$(FILE_NAME)", &file)
        .replace("$(NAME_PART)", &name)
        .replace("$(EXT_PART)", &ext)
        .replace("$(CURRENT_WORD)", &word)
        .replace("$(CURRENT_LINE)", &(line + 1).to_string())
        .replace("$(CURRENT_COLUMN)", &(column + 1).to_string())
        .replace(
            "$(CURRENT_LINESTR)",
            line_text.trim_end_matches(['\r', '\n']),
        )
        .replace("$(NPP_DIRECTORY)", &exe_dir)
        .replace("$(NPP_FULL_FILE_PATH)", &exe.display().to_string());
    while let Some(start) = out.find("$(SYS.") {
        let Some(len) = out[start..].find(')') else {
            break;
        };
        let var = &out[start + 6..start + len];
        let value = std::env::var(var).unwrap_or_default();
        out.replace_range(start..start + len + 1, &value);
    }
    out
}

/// Splits a command line into the program and its arguments; quotes group
/// words, as Windows reads them.
pub fn split_command(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

/// Runs a command line (Run dialog, Run menu commands): a program with its
/// arguments, or a URL or document for the system to open.
pub fn launch(app: &mut App, ctx: &egui::Context, command: &str) {
    crate::saving::wait_all(app);
    let line = expand_variables(app, command);
    let parts = split_command(&line);
    let Some(program) = parts.first() else {
        return;
    };
    let looks_like_url = program.contains("://") || program.starts_with("mailto:");
    if looks_like_url {
        if let Err(e) = crate::platform::open_url(ctx, &line) {
            app.notify(ctx, crate::said!("Run: {e}"));
        }
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = app
            .tab()
            .doc
            .path
            .as_ref()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        if crate::outside::kept_in("run", &line) {
            return;
        }
        let mut c = std::process::Command::new(program);
        c.args(&parts[1..]);
        if let Some(dir) = dir.filter(|d| crate::drives::is_dir(d) == Some(true)) {
            c.current_dir(dir);
        }
        match c.spawn() {
            Ok(child) => crate::platform::let_go(child),
            // a document or folder: what the system opens it with
            Err(_) => {
                if let Err(e) = crate::platform::open_with_system(&line) {
                    app.dialogs
                        .message("Run", crate::said!("Cannot run \"{line}\".\n{e}"));
                }
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    app.dialogs.message(
        "Run",
        "The web app can open web addresses only; programs run in the desktop app.",
    );
}

pub fn open_run(app: &mut App) {
    let history = app.run_history.clone();
    let s = app.dialogs.open_generic(RUN);
    let items: Vec<&str> = history.iter().map(|s| s.as_str()).collect();
    s.set_items("IDC_COMBO_RUN_PATH", &items);
    s.focus = Some("IDC_COMBO_RUN_PATH".into());
}

fn run(app: &mut App, ctx: &egui::Context, state: &mut DialogState, events: &DialogEvents) -> bool {
    let submitted = events.submitted.as_deref() == Some("IDC_COMBO_RUN_PATH");
    match events.clicked.as_deref() {
        Some("IDOK") => {}
        _ if submitted => {}
        Some("IDC_BUTTON_FILE_BROWSER") => {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(f) = rfd::FileDialog::new().pick_file() {
                let mut p = f.display().to_string();
                if p.contains(' ') {
                    p = format!("\"{p}\"");
                }
                state.set_text("IDC_COMBO_RUN_PATH", p);
            }
            return true;
        }
        Some("IDC_BUTTON_VARIABLES") => {
            let open = state.text("#vars").is_empty();
            state.set_text("#vars", if open { "1" } else { "" });
            return true;
        }
        Some("IDC_BUTTON_SAVE") => {
            let command = state.text("IDC_COMBO_RUN_PATH").trim().to_string();
            if !command.is_empty() {
                app.dialogs.open_save_run_command(command);
            }
            return true;
        }
        _ => {
            variables_menu(ctx, state);
            return false;
        }
    }
    let command = state.text("IDC_COMBO_RUN_PATH").trim().to_string();
    if command.is_empty() {
        return true;
    }
    app.run_history.retain(|c| *c != command);
    app.run_history.insert(0, command.clone());
    app.run_history.truncate(20);
    app.dialogs.close_generic(RUN);
    launch(app, ctx, &command);
    true
}

/// The "+" button's list of variables; a click adds one to the command.
fn variables_menu(ctx: &egui::Context, state: &mut DialogState) {
    if state.text("#vars").is_empty() {
        return;
    }
    let mut chosen = None;
    let resp = egui::Window::new("Variables")
        .id(egui::Id::unique("run_variables"))
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .default_pos(ctx.pointer_latest_pos().unwrap_or_default())
        .show(ctx, |ui| {
            for v in VARIABLES {
                if ui.button(v).clicked() {
                    chosen = Some(v);
                }
            }
        });
    if let Some(v) = chosen {
        let mut text = state.text("IDC_COMBO_RUN_PATH").to_string();
        text.push_str(v);
        state.set_text("IDC_COMBO_RUN_PATH", text);
        state.set_text("#vars", "");
    } else if let Some(r) = resp {
        if ctx.input(|i| i.pointer.any_click()) && !r.response.contains_pointer() {
            state.set_text("#vars", "");
        }
    }
}

/// Command ids of the Run menu's saved commands (Notepad++'s `ID_USER_CMD`).
pub const ID_USER_CMD: i32 = 21000;
pub const ID_USER_CMD_LIMIT: i32 = 21500;

/// The Run menu command of an id: its name and command line.
pub fn user_command(app: &App, id: i32) -> Option<(String, String)> {
    if !(ID_USER_CMD..ID_USER_CMD_LIMIT).contains(&id) {
        return None;
    }
    app.user_commands.get((id - ID_USER_CMD) as usize).cloned()
}

/// The commands Notepad++'s shortcuts.xml comes with, and their keys.
pub const DEFAULT_USER_COMMANDS: [(&str, &str, egui::Key); 3] = [
    (
        "Get PHP help",
        "https://www.php.net/$(CURRENT_WORD)",
        egui::Key::F1,
    ),
    (
        "Wikipedia Search",
        "https://en.wikipedia.org/wiki/Special:Search?search=$(CURRENT_WORD)",
        egui::Key::F3,
    ),
    (
        "Open file in another instance",
        "$(NPP_FULL_FILE_PATH) $(CURRENT_WORD) -nosession -multiInst",
        egui::Key::F6,
    ),
];

/// Adds a Run menu command, with a shortcut if there is one.
pub fn add_user_command(
    app: &mut App,
    name: String,
    command: String,
    key: Option<egui::KeyboardShortcut>,
) {
    let id = ID_USER_CMD + app.user_commands.len() as i32;
    app.user_commands.push((name, command));
    crate::shortcuts::set_key(app, id, key);
    crate::shortcuts::save(app);
}

// ----- Windows ---------------------------------------------------------------

const LIST: &str = "IDC_WINDOWS_LIST";

pub fn open_windows(app: &mut App) {
    let s = app.dialogs.open_generic(WINDOWS);
    *s = DialogState::default();
    s.set_items(&format!("{LIST}#cols"), &["Name", "Path", "Type", "Size"]);
    s.set_items(&format!("{LIST}#widths"), &["3", "5", "2", "1.4"]);
    let active = app.active;
    s.multi.insert(LIST.into(), [active].into());
    s.selected.insert(LIST.into(), active);
    fill_windows(app);
}

/// The tab ids in the order the list shows them.
fn listed_ids(state: &DialogState) -> Vec<u64> {
    state
        .items
        .get("#ids")
        .map(|v| v.iter().filter_map(|s| s.parse().ok()).collect())
        .unwrap_or_default()
}

/// Fills the list with the open documents, keeping its sort order.
fn fill_windows(app: &mut App) {
    let sort = app
        .dialogs
        .generic_state(WINDOWS)
        .map(|s| s.text("#sort").to_string())
        .unwrap_or_default();
    let mut rows: Vec<(u64, [String; 4], u64)> = app
        .tabs
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let dirty = if t.doc.is_dirty() { "*" } else { "" };
            let path = t
                .doc
                .path
                .as_ref()
                .and_then(|p| p.parent())
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let size = t.doc.len_bytes() as u64;
            (
                t.id,
                [
                    format!("{}{dirty}", t.name()),
                    path,
                    crate::lsp::language_of(app, i).short_name.to_string(),
                    size.to_string(),
                ],
                size,
            )
        })
        .collect();
    if let Some((col, desc)) = sort.split_once(':') {
        let col: usize = col.parse().unwrap_or(0);
        rows.sort_by(|a, b| {
            let o = if col == 3 {
                a.2.cmp(&b.2)
            } else {
                a.1[col].to_lowercase().cmp(&b.1[col].to_lowercase())
            };
            if desc == "1" {
                o.reverse()
            } else {
                o
            }
        });
    }
    let Some(s) = app.dialogs.generic_state(WINDOWS) else {
        return;
    };
    s.items.insert(
        "#ids".into(),
        rows.iter().map(|r| r.0.to_string()).collect(),
    );
    s.items
        .insert(LIST.into(), rows.iter().map(|r| r.1.join("\t")).collect());
}

fn windows(
    app: &mut App,
    ctx: &egui::Context,
    state: &mut DialogState,
    events: &DialogEvents,
) -> bool {
    let ids = listed_ids(state);
    let chosen: Vec<u64> = state
        .multi
        .get(LIST)
        .map(|m| m.iter().filter_map(|&i| ids.get(i).copied()).collect())
        .unwrap_or_default();
    let index_of = |app: &App, id: u64| app.tabs.iter().position(|t| t.id == id);
    let clicked = events.clicked.as_deref();
    if let Some(col) = clicked.and_then(|c| c.strip_prefix(&format!("{LIST}#col"))) {
        // a click on a header sorts by it, a second click the other way
        let desc = state.text("#sort") == format!("{col}:0");
        state.set_text("#sort", format!("{col}:{}", desc as u8));
    }
    match clicked {
        Some("IDOK") => {
            if let [id] = chosen.as_slice() {
                if let Some(i) = index_of(app, *id) {
                    app.activate(i);
                }
                app.dialogs.close_generic(WINDOWS);
            }
            return true;
        }
        Some("IDC_WINDOWS_SAVE") => {
            for id in &chosen {
                if let Some(i) = index_of(app, *id) {
                    app.save_in_background(i, false);
                }
            }
        }
        Some("IDC_WINDOWS_CLOSE") => {
            app.request_close(chosen.clone());
            state.multi.insert(LIST.into(), Default::default());
        }
        Some("IDC_WINDOWS_SORT") => {
            // the tabs take the order of the list
            let mut order: Vec<_> = ids
                .iter()
                .filter_map(|id| app.tabs.iter().position(|t| t.id == *id))
                .collect();
            order.dedup();
            if order.len() == app.tabs.len() {
                let active_id = app.tab().id;
                let mut tabs: Vec<_> = std::mem::take(&mut app.tabs)
                    .into_iter()
                    .map(Some)
                    .collect();
                app.tabs = order.iter().filter_map(|&i| tabs[i].take()).collect();
                app.active = app.tabs.iter().position(|t| t.id == active_id).unwrap_or(0);
            }
        }
        _ => {}
    }
    if events.submitted.as_deref() == Some(LIST) {
        if let Some(i) = chosen.first().and_then(|id| index_of(app, *id)) {
            app.activate(i);
        }
        app.dialogs.close_generic(WINDOWS);
        return true;
    }
    let _ = ctx;
    // keep the list in step with the tabs
    let sort = state.text("#sort").to_string();
    if let Some(s) = app.dialogs.generic_state(WINDOWS) {
        s.set_text("#sort", sort.clone());
    }
    fill_windows(app);
    if let Some(s) = app.dialogs.generic_state(WINDOWS) {
        let ids = s.items.get("#ids").cloned();
        let rows = s.items.get(LIST).cloned();
        if let (Some(ids), Some(rows)) = (ids, rows) {
            // keep the same documents selected after a re-sort
            let new_ids: Vec<u64> = ids.iter().filter_map(|s| s.parse().ok()).collect();
            let sel = chosen
                .iter()
                .filter_map(|id| new_ids.iter().position(|n| n == id))
                .collect();
            state.items.insert("#ids".into(), ids);
            state.items.insert(LIST.into(), rows);
            state.multi.insert(LIST.into(), sel);
        }
    }
    false
}

// ----- Debug Info, Command Line Arguments ------------------------------------

pub fn debug_info(app: &App, ctx: &egui::Context) -> String {
    let bits = if cfg!(target_pointer_width = "64") {
        "64-bit"
    } else {
        "32-bit"
    };
    let mut s = format!(
        "{} v{}   ({bits})\n",
        crate::app::APP_NAME,
        env!("CARGO_PKG_VERSION")
    );
    #[cfg(not(target_arch = "wasm32"))]
    {
        let exe = crate::appimage::program().unwrap_or_default();
        s += &format!("Path: {}\n", exe.display());
        let args: Vec<String> = std::env::args().skip(1).collect();
        s += &format!("Command Line: {}\n", args.join(" "));
        s += &format!("Graphics: {}\n", crate::graphics::used());
        #[cfg(windows)]
        {
            s += &format!("Screen: {}\n", crate::sharpness::debug_info());
        }
        s += &format!("Start: {}\n", crate::startup::summary());
    }
    #[cfg(target_arch = "wasm32")]
    {
        s += "Path: web app\n";
    }
    if cfg!(windows) {
        s += &format!(
            "Scintilla Rendering Mode: {}\n",
            crate::rendering::debug_info()
        );
    }
    s += &format!(
        "Multi-instance Mode: {}\n",
        match app
            .dialogs
            .preference_page("Multi-Instance & Date")
            .radio("IDC_MONOINST_RADIO")
            .as_str()
        {
            "IDC_MULTIINST_RADIO" => "multiInst",
            "IDC_SESSIONININST_RADIO" => "newInstForSession",
            _ => "monoInst",
        }
    );
    s += &format!(
        "Dark Mode: {}\n",
        if ctx.global_style().visuals.dark_mode {
            "ON"
        } else {
            "OFF"
        }
    );
    let rect = ctx.content_rect();
    let ppp = ctx.pixels_per_point();
    s += &format!(
        "Display Info:\n    window: {}x{}, scaling {}%\n",
        (rect.width() * ppp).round(),
        (rect.height() * ppp).round(),
        (ppp * 100.0).round()
    );
    s += &format!(
        "OS Name: {}\nOS Architecture: {}\nCurrent ANSI codepage: {}\n",
        std::env::consts::OS,
        std::env::consts::ARCH,
        nex_core::ansi_code_page()
    );
    #[cfg(windows)]
    {
        s += &format!("Foreign Code: {}\n", crate::foreign::debug_info());
        s += &format!("Explorer Menu: {}\n", crate::shell_menu::debug_info());
    }
    s += "Extensions: ";
    let installed: Vec<String> = app
        .extensions
        .store
        .extensions
        .iter()
        .map(|e| format!("{} ({})", e.manifest.name, e.manifest.version))
        .collect();
    if installed.is_empty() {
        s += "none";
    } else {
        s += &installed.join(" ");
    }
    s += "\n";
    s
}

pub fn open_debug_info(app: &mut App, ctx: &egui::Context) {
    let text = debug_info(app, ctx);
    let s = app.dialogs.open_generic(DEBUG_INFO);
    s.set_text("IDC_DEBUGINFO_EDIT", text);
}

/// ? > Command Line Arguments: Notepad++'s help text, with the options
/// NotepadEX adds.
pub const COMMAND_LINE_HELP: &str = "Usage :\n\
\n\
notepadex [--help] [-multiInst] [-noPlugin] [-lLanguage] [-udl=\"My UDL Name\"] [-LlangCode] [-nLineNumber] [-cColumnNumber] [-pPosition] [-xLeftPos] [-yTopPos] [-monitor] [-nosession] [-safeStart] [-notabbar] [-ro] [-fullReadOnly] [-fullReadOnlySavingForbidden] [-systemtray] [-loadingTime] [-alwaysOnTop] [-openSession] [-r] [-qn=\"Easter egg name\" | -qt=\"a text to display.\" | -qf=\"D:\\my quote.txt\"] [-qSpeed1|2|3] [-quickPrint] [-settingsDir=\"d:\\your settings dir\\\"] [-openFoldersAsWorkspace] [-titleAdd=\"additional title bar text\"] [-pluginMessage=\"ArgsToPlugin\"] [-z] [-notepadStyleCmdline] [--session id] [--diff old new] [--merge current incoming base result] [--wait] [--new-window] [-profile=\"name\"] [-graphics=opengl|directx|software] [filePath]\n\
\n\
--help : This help message\n\
-multiInst : Launch another NotepadEX instance\n\
-noPlugin : Launch NotepadEX without loading any plugin\n\
-l : Open file or display ghost typing with syntax highlighting of choice\n\
-udl=\"My UDL Name\" : Open file by applying User Defined Language\n\
-L : Apply indicated localization, langCode is browser language code\n\
-n : Scroll to indicated line on filePath\n\
-c : Scroll to indicated column on filePath\n\
-p : Scroll to indicated position on filePath\n\
-x : Move NotepadEX to indicated left side position on the screen\n\
-y : Move NotepadEX to indicated top position on the screen\n\
-monitor : Open file with file monitoring enabled\n\
-nosession : Launch NotepadEX without previous session\n\
-safeStart : Launch NotepadEX without plugins, extensions and previous session (NotepadEX)\n\
-notabbar : Launch NotepadEX without tabbar\n\
-ro : Make the filePath read-only\n\
-fullReadOnly : Open all files read-only by default, toggling the R/O off and saving is allowed\n\
-fullReadOnlySavingForbidden : Open all files read-only by default, toggling the R/O off and saving is disabled\n\
-systemtray : Launch NotepadEX directly in system tray\n\
-loadingTime : Display NotepadEX loading time\n\
-alwaysOnTop : Make NotepadEX always on top\n\
-openSession : Open a session. filePath must be a session file\n\
-r : Open files recursively. This argument will be ignored\n\
     if filePath contains no wildcard character\n\
-qn=\"Easter egg name\" : Ghost type easter egg via its name\n\
-qt=\"text to display.\" : Ghost type the given text\n\
-qf=\"D:\\my quote.txt\" : Ghost type a file content via the file path\n\
-qSpeed : Ghost typing speed. Value from 1 to 3 for slow, fast and fastest\n\
-quickPrint : Print the file given as argument then quit NotepadEX\n\
-settingsDir=\"d:\\your settings dir\\\" : Override the default settings dir\n\
-openFoldersAsWorkspace : add filePath of folder(s) to the workspace\n\
-titleAdd=\"string\" : Add string to NotepadEX title bar\n\
-pluginMessage=\"string\" : pass string to plugins\n\
-z : Ignore the next argument (when NotepadEX replaces Notepad)\n\
-notepadStyleCmdline : Read the rest of the command line as one file name, as Notepad does\n\
--diff old new : Compare new with old side by side (NotepadEX, also -compare)\n\
    two folders are compared file by file\n\
--merge current incoming base result : Merge three files; base and result may be left out (NotepadEX)\n\
--wait : Run in a window of its own, for programs that wait for it, such as git (NotepadEX)\n\
--session id : Show the stored session with this id (NotepadEX)\n\
--new-window : Open an empty window with a session of its own (NotepadEX)\n\
-profile=\"name\" : Open a window with this settings profile (NotepadEX)\n\
-graphics=opengl|directx|software : Draw the window with OpenGL, with DirectX or without a graphics card;\n\
    directx and software are for Windows (NotepadEX)\n\
filePath : file or folder name to open (absolute or relative path name)\n\
    a folder opens as the project, in Folder as Workspace (NotepadEX)\n";

pub fn open_command_line_help(app: &mut App) {
    let s = app.dialogs.open_generic(CMDLINE);
    s.set_text("IDC_COMMANDLINEARGS_EDIT", COMMAND_LINE_HELP);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_of_lines() {
        assert_eq!(
            hash_of_text(Kind::Md5, "abc", false),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        assert_eq!(
            hash_of_text(Kind::Md5, "abc\r\n\nabc", true),
            "900150983cd24fb0d6963f7d28e17f72  abc\n900150983cd24fb0d6963f7d28e17f72  abc\n"
        );
        assert_eq!(hash_of_text(Kind::Md5, "", true), "");
    }

    #[test]
    fn command_lines() {
        assert_eq!(
            split_command(r#""C:\Program Files\x.exe" -a "b c" d"#),
            vec!["C:\\Program Files\\x.exe", "-a", "b c", "d"]
        );
        assert_eq!(split_command("  "), Vec::<String>::new());
        assert_eq!(split_command(r#"x """#), vec!["x", ""]);
    }

    #[test]
    fn chars_in_range() {
        let mut doc = nex_core::Document::new();
        doc.set_text("ab\u{e9}c\u{7f}");
        doc.select(0, 0);
        assert_eq!(find_char_in_range(&doc, 128, 255, false, true), Some(2));
        doc.select(3, 3);
        assert_eq!(find_char_in_range(&doc, 128, 255, false, false), None);
        assert_eq!(find_char_in_range(&doc, 128, 255, false, true), Some(2));
        assert_eq!(find_char_in_range(&doc, 127, 127, true, true), Some(4));
    }
}
