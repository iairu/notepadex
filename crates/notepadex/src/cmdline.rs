//! Notepad++'s command-line switches beyond the ones the session needs
//! (those are in `platform::Launch`): where to go in the files opened
//! (`-n -c -p`), their language (`-l -udl=`), read-only and monitoring
//! (`-ro -monitor -fullReadOnly -fullReadOnlySavingForbidden`), the
//! window (`-x -y -notabbar -alwaysOnTop -titleAdd=`), sessions and
//! wildcards (`-openSession -r`), ghost typing (`-qn= -qt= -qf=
//! -qSpeed`), `-quickPrint`, `-loadingTime`, `-settingsDir=`,
//! `-pluginMessage=`, `-z` and `-notepadStyleCmdline`.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::app::App;
use std::path::{Path, PathBuf};

/// What to ghost type (`-qn`, `-qt`, `-qf`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ghost {
    /// An easter egg by name.
    Name(String),
    Text(String),
    File(PathBuf),
}

/// The switches of one launch.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Options {
    /// `-n<line>` (from 1).
    pub line: Option<usize>,
    /// `-c<column>` (from 1).
    pub column: Option<usize>,
    /// `-p<position>`: a byte offset, from 0.
    pub position: Option<usize>,
    /// `-l<language>`: a `langs.xml` name (`-lpython`, `-lcpp`).
    pub language: Option<String>,
    /// `-udl="name"`: a User Defined Language.
    pub udl: Option<String>,
    /// `-x<left>` and `-y<top>`: the window's place on the screen.
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub monitor: bool,
    pub read_only: bool,
    /// `-fullReadOnly` (false) or `-fullReadOnlySavingForbidden` (true).
    pub full_read_only: Option<bool>,
    pub no_tabbar: bool,
    pub always_on_top: bool,
    /// `-openSession`: the files are session files.
    pub open_session: bool,
    /// `-r`: wildcards match in subfolders too.
    pub recursive: bool,
    pub loading_time: bool,
    pub quick_print: bool,
    /// `-export=functionList`: write the Function List of the file to
    /// `<file>.result.json`, then close.
    pub export_function_list: bool,
    pub ghost: Option<Ghost>,
    /// `-qSpeed1` (slow) to `-qSpeed3` (fastest); 2 by default.
    pub ghost_speed: u8,
    pub settings_dir: Option<PathBuf>,
    /// `-profile="name"`: the settings profile of the window (NotepadEX).
    pub profile: Option<String>,
    /// `-graphics=opengl|directx|software`: what to draw with (NotepadEX,
    /// crate::graphics).
    pub graphics: Option<String>,
    pub title_add: Option<String>,
    pub plugin_message: Option<String>,
}

/// `-name=value` or `-name"value"`, with the quotes a shell leaves.
fn value<'a>(arg: &'a str, name: &str) -> Option<&'a str> {
    let rest = arg.strip_prefix(name)?;
    let rest = rest.strip_prefix('=').unwrap_or(rest);
    Some(rest.trim_matches('"'))
}

impl Options {
    /// Takes the switch `arg` (and the argument after it for `-z`); false
    /// when it is not one of these.
    pub fn take(&mut self, arg: &str, next: &mut dyn FnMut() -> Option<String>) -> bool {
        let num = |s: &str| s.trim().parse::<i64>().ok();
        match arg {
            "-monitor" => self.monitor = true,
            "-ro" => self.read_only = true,
            "-fullReadOnly" => self.full_read_only = Some(false),
            "-fullReadOnlySavingForbidden" => self.full_read_only = Some(true),
            "-notabbar" => self.no_tabbar = true,
            "-alwaysOnTop" => self.always_on_top = true,
            "-openSession" => self.open_session = true,
            "-r" => self.recursive = true,
            "-loadingTime" => self.loading_time = true,
            "-quickPrint" => self.quick_print = true,
            "-export=functionList" => self.export_function_list = true,
            // Notepad++ replacing notepad.exe: the next argument is ignored
            "-z" => {
                next();
            }
            _ => {
                if let Some(v) = value(arg, "-udl") {
                    self.udl = Some(v.to_string());
                } else if let Some(v) = value(arg, "-titleAdd") {
                    self.title_add = Some(v.to_string());
                } else if let Some(v) = value(arg, "-settingsDir") {
                    self.settings_dir = Some(PathBuf::from(v));
                } else if let Some(v) = value(arg.strip_prefix('-').unwrap_or(arg), "-profile")
                    .or_else(|| value(arg, "-profile"))
                {
                    self.profile = Some(v.to_string());
                } else if let Some(v) = value(arg, "-graphics") {
                    self.graphics = Some(v.to_string());
                } else if let Some(v) = value(arg, "-pluginMessage") {
                    self.plugin_message = Some(v.to_string());
                } else if let Some(v) = value(arg, "-qn") {
                    self.ghost = Some(Ghost::Name(v.to_string()));
                } else if let Some(v) = value(arg, "-qt") {
                    self.ghost = Some(Ghost::Text(v.to_string()));
                } else if let Some(v) = value(arg, "-qf") {
                    self.ghost = Some(Ghost::File(PathBuf::from(v)));
                } else if let Some(v) = arg.strip_prefix("-qSpeed") {
                    self.ghost_speed = num(v).unwrap_or(2).clamp(1, 3) as u8;
                } else if let Some(v) = arg.strip_prefix("-n").and_then(num) {
                    self.line = Some(v.max(1) as usize);
                } else if let Some(v) = arg.strip_prefix("-c").and_then(num) {
                    self.column = Some(v.max(1) as usize);
                } else if let Some(v) = arg.strip_prefix("-p").and_then(num) {
                    self.position = Some(v.max(0) as usize);
                } else if let Some(v) = arg.strip_prefix("-x").and_then(num) {
                    self.x = Some(v as i32);
                } else if let Some(v) = arg.strip_prefix("-y").and_then(num) {
                    self.y = Some(v as i32);
                } else if let Some(v) = arg.strip_prefix("-l").filter(|v| !v.is_empty()) {
                    self.language = Some(v.to_string());
                } else {
                    return false;
                }
            }
        }
        true
    }

    /// The switches a second launch hands to the running NotepadEX. The
    /// ones for the window or the whole run stay behind, as in Notepad++
    /// (its `CmdLineParamsDTO`).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn handed_over(switches: &[String]) -> Options {
        let mut all = Options::default();
        for s in switches {
            all.take(s, &mut || None);
        }
        Options {
            line: all.line,
            column: all.column,
            position: all.position,
            language: all.language,
            udl: all.udl,
            monitor: all.monitor,
            read_only: all.read_only,
            open_session: all.open_session,
            plugin_message: all.plugin_message,
            ..Options::default()
        }
    }

    /// The window's place from `-x` and `-y`.
    pub fn window_pos(&self) -> Option<[f32; 2]> {
        match (self.x, self.y) {
            (None, None) => None,
            (x, y) => Some([x.unwrap_or(0) as f32, y.unwrap_or(0) as f32]),
        }
    }
}

/// `*` and `?` in a file name, as Windows matches them (case ignored).
pub fn wildcard_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut ni) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub fn has_wildcard(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.contains(['*', '?']))
}

/// The files a path with wildcards names: in its folder, and in the
/// folders below with `-r`; sorted. Other paths are kept as they are.
pub fn expand(files: Vec<PathBuf>, recursive: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for f in files {
        if !has_wildcard(&f) {
            out.push(f);
            continue;
        }
        let pattern = f
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let dir = f.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut found = Vec::new();
        walk(&dir, &pattern, recursive, &mut found);
        found.sort();
        out.extend(found);
    }
    out
}

fn walk(dir: &Path, pattern: &str, recursive: bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut dirs = Vec::new();
    for e in entries.flatten() {
        let path = e.path();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            dirs.push(path);
        } else if e
            .file_name()
            .to_str()
            .is_some_and(|n| wildcard_match(pattern, n))
        {
            out.push(path);
        }
    }
    if recursive {
        dirs.sort();
        for d in dirs {
            walk(&d, pattern, recursive, out);
        }
    }
}

/// `-notepadStyleCmdline`: everything after it is one file name, as
/// Notepad takes it.
pub fn notepad_style(args: &[String]) -> Option<String> {
    let i = args.iter().position(|a| a == "-notepadStyleCmdline")?;
    let rest = args[i + 1..].join(" ");
    let rest = rest.trim().trim_matches('"').to_string();
    (!rest.is_empty()).then_some(rest)
}

/// A few well-known sayings for `-qn`, by name (`-qn=random` picks one).
pub const EASTER_EGGS: &[(&str, &str)] = &[
    ("Linus Torvalds", "Talk is cheap. Show me the code."),
    (
        "Donald Knuth",
        "Beware of bugs in the above code; I have only proved it correct, not tried it.",
    ),
    ("Edsger Dijkstra", "Simplicity is prerequisite for reliability."),
    ("Alan Kay", "The best way to predict the future is to invent it."),
    (
        "Brian Kernighan",
        "Debugging is twice as hard as writing the code in the first place. Therefore, if you write the code as cleverly as possible, you are, by definition, not smart enough to debug it.",
    ),
    (
        "Bjarne Stroustrup",
        "There are only two kinds of languages: the ones people complain about and the ones nobody uses.",
    ),
    (
        "Antoine de Saint-Exupery",
        "Perfection is achieved, not when there is nothing more to add, but when there is nothing left to take away.",
    ),
];

/// The text an easter egg name types, with its author.
pub fn easter_egg(name: &str, seed: u64) -> Option<String> {
    let found = if name.eq_ignore_ascii_case("random") {
        EASTER_EGGS.get(seed as usize % EASTER_EGGS.len())
    } else {
        EASTER_EGGS
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
    };
    found.map(|(n, q)| format!("{q}\n\n- {n}\n"))
}

// ---- in the running app ----------------------------------------------------

/// Ghost typing in progress.
struct Typing {
    tab: u64,
    text: Vec<char>,
    at: usize,
    next: f64,
    /// Seconds between characters.
    interval: f64,
}

/// What the switches leave for the whole run.
#[derive(Default)]
pub struct State {
    pub no_tabbar: bool,
    pub title_add: Option<String>,
    /// `-fullReadOnly`: every file opens read-only; `Some(true)` also
    /// forbids turning it off and saving.
    pub full_read_only: Option<bool>,
    typing: Option<Typing>,
    /// `-quickPrint`: print, then close (after this many frames).
    quit_after_print: Option<u8>,
    loading_time: bool,
}

/// `-fullReadOnlySavingForbidden` forbids saving and turning read-only off.
pub fn saving_forbidden(app: &App) -> bool {
    app.cmdline.full_read_only == Some(true)
}

/// Opens `folders` as the project (`nex .`), in Folder as Workspace. They
/// take the place of the folders there, as File > Recent Folders does, so that the terminal, tasks and
/// searches work in them; with `add` (`-openFoldersAsWorkspace`) they join
/// them. (Notepad++ opens every file of a folder instead.)
pub fn open_folders(app: &mut App, folders: Vec<PathBuf>, add: bool) {
    if !add && !folders.is_empty() {
        app.panels.folders.clear();
    }
    for f in folders {
        // C:\x, as the folder picker names it, not \\?\C:\x
        #[cfg(not(target_arch = "wasm32"))]
        let f = PathBuf::from(crate::devcontainer::plain_path(&f));
        crate::file_finder::add_folder(app, f);
    }
}

/// What another launch hands to this running NotepadEX: its folders and
/// files, with the switches Notepad++ passes on as well.
#[cfg(not(target_arch = "wasm32"))]
pub fn handed_over(app: &mut App, request: nex_session::instance::Request) {
    let o = Options::handed_over(&request.switches);
    let files = request.files.into_iter().map(PathBuf::from).collect();
    open_files(app, &o, files, request.add_folders, |_, _| ());
    #[cfg(windows)]
    if let Some(m) = o.plugin_message {
        crate::npp::send_plugin_message(app, m);
    }
}

/// Opens folders and files, and applies the switches for the files. `done`
/// has the tabs of the files, once all are open.
fn open_files(
    app: &mut App,
    o: &Options,
    paths: Vec<PathBuf>,
    add_folders: bool,
    done: impl FnOnce(&mut App, Vec<u64>) + 'static,
) {
    let (o, recursive) = (o.clone(), o.recursive);
    // (they can be on a slow drive)
    let look = move || -> (Vec<PathBuf>, Vec<PathBuf>) {
        let real = |p: PathBuf| match nex_core::fs::canonicalize(&p) {
            Ok(real) => nex_core::wsl::normalize(&real),
            Err(_) => p,
        };
        let paths = expand(paths, recursive).into_iter().map(real);
        paths.partition(|p| nex_core::fs::is_dir(p))
    };
    crate::opening::aside(app, look, move |app, (folders, files)| {
        open_folders(app, folders, add_folders);
        if o.open_session {
            for f in files {
                open_session(app, f);
            }
            return done(app, Vec::new());
        }
        let files = files.into_iter().map(|f| {
            let o = o.clone();
            let apply = move |app: &mut App| {
                let i = app.active;
                apply_to_tab(app, &o, i);
            };
            (f, Some(Box::new(apply) as crate::opening::Then))
        });
        crate::opening::open_each(app, files.collect(), done);
    });
}

/// `-openSession`: opens the documents of a session file.
fn open_session(app: &mut App, file: PathBuf) {
    let path = file.clone();
    let read = move || std::fs::read_to_string(path);
    crate::opening::aside(app, read, move |app, xml| match xml {
        Ok(xml) => {
            crate::file_ops::open_session(app, &xml);
        }
        Err(e) => app
            .dialogs
            .message("Could not load session", format!("{}: {e}", file.display())),
    });
}

/// Opens what the command line names and applies its switches: called
/// once at startup, after the session is restored.
pub fn startup(
    app: &mut App,
    ctx: &egui::Context,
    o: &Options,
    files: &[PathBuf],
    folders_as_workspace: bool,
) {
    // the profile itself was picked before the window was built
    if let Some(name) = &o.profile {
        if crate::profiles::by_name(name).is_none() {
            app.notify(ctx, format!("There is no profile named {name}"));
        }
    }
    app.cmdline.no_tabbar = o.no_tabbar;
    app.cmdline.title_add = o.title_add.clone();
    app.cmdline.full_read_only = o.full_read_only;
    app.cmdline.loading_time = o.loading_time;
    if o.full_read_only.is_some() {
        for t in &mut app.tabs {
            t.view.read_only = true;
        }
    }
    let (export, print) = (o.export_function_list, o.quick_print);
    let context = ctx.clone();
    let done = move |app: &mut App, opened: Vec<u64>| {
        #[cfg(not(target_arch = "wasm32"))]
        if export {
            // the current document's list, then Notepad++ exits
            if !opened.is_empty() {
                let i = app.active.min(app.tabs.len().saturating_sub(1));
                crate::function_list::export(app, i);
            }
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (export, &context);
        if print && !opened.is_empty() {
            app.pending_commands
                .push(crate::resources::cmd::IDM_FILE_PRINTNOW);
            app.cmdline.quit_after_print = Some(3);
        }
    };
    open_files(app, o, files.to_vec(), folders_as_workspace, done);
    if o.always_on_top && !app.modes.always_on_top {
        app.pending_commands
            .push(crate::resources::cmd::IDM_VIEW_ALWAYSONTOP);
    }
    if let Some(g) = &o.ghost {
        let text = match g {
            Ghost::Text(t) => Some(t.replace("\\n", "\n")),
            Ghost::File(p) => match std::fs::read_to_string(p) {
                Ok(t) => Some(t),
                Err(e) => {
                    app.notify(ctx, format!("{}: {e}", p.display()));
                    None
                }
            },
            Ghost::Name(n) => {
                let seed = web_time::SystemTime::now()
                    .duration_since(web_time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let t = easter_egg(n, seed);
                if t.is_none() {
                    app.notify(ctx, format!("No easter egg is called \"{n}\""));
                }
                t
            }
        };
        if let Some(text) = text {
            app.new_document();
            let i = app.active;
            if let Some(l) = language_of_switches(app, o) {
                let id = app.tabs[i].id;
                app.lsp.chosen.insert(id, l);
            }
            let interval = match o.ghost_speed {
                1 => 0.12,
                3 => 0.0,
                _ => 0.03,
            };
            app.cmdline.typing = Some(Typing {
                tab: app.tabs[i].id,
                text: text.chars().collect(),
                at: 0,
                next: ctx.input(|i| i.time) + 0.3,
                interval,
            });
        }
    }
    #[cfg(windows)]
    if let Some(m) = &o.plugin_message {
        crate::npp::set_plugin_message(m.clone());
    }
}

fn language_of_switches(app: &mut App, o: &Options) -> Option<&'static nex_core::Language> {
    if let Some(name) = &o.udl {
        app.udl.load();
        if let Some(l) = app.udl.get(name) {
            let name = l.name.clone();
            return Some(crate::udl::language(&name));
        }
    }
    o.language.as_deref().and_then(nex_core::lang::by_name)
}

/// The switches that apply to each file of the command line.
fn apply_to_tab(app: &mut App, o: &Options, i: usize) {
    if let Some(l) = language_of_switches(app, o) {
        let id = app.tabs[i].id;
        app.lsp.chosen.insert(id, l);
    }
    let tab = &mut app.tabs[i];
    if o.read_only || o.full_read_only.is_some() {
        tab.view.read_only = true;
    }
    if o.monitor {
        if let Some(path) = tab.doc.path.clone() {
            tab.view.monitoring = true;
            tab.view.read_only = true;
            tab.view.monitor_stamp = crate::drives::stamp(&path);
        }
    }
    if tab.doc.is_outside() {
        use crate::huge_view::Place;
        let place = if let Some(p) = o.position {
            Place::Select(p as u64, p as u64)
        } else if o.line.is_some() || o.column.is_some() {
            let line = o.line.unwrap_or(1).max(1) - 1;
            Place::Line(line as u64, o.column.unwrap_or(1).max(1) - 1)
        } else if o.monitor {
            Place::End
        } else {
            return;
        };
        crate::huge_view::place(app, i, place);
        return;
    }
    let doc = &mut tab.doc;
    let target = if let Some(p) = o.position {
        // a byte offset, as Scintilla counts
        let text = doc.text();
        let mut byte = p.min(text.len());
        while !text.is_char_boundary(byte) {
            byte -= 1;
        }
        Some(text[..byte].chars().count())
    } else if o.line.is_some() || o.column.is_some() {
        let line = o.line.unwrap_or(1).min(doc.len_lines()) - 1;
        let start = doc.line_start(line);
        let len = doc
            .line_text(line)
            .trim_end_matches(['\r', '\n'])
            .chars()
            .count();
        Some(start + (o.column.unwrap_or(1) - 1).min(len))
    } else if o.monitor {
        Some(doc.len_chars())
    } else {
        None
    };
    if let Some(at) = target {
        doc.set_caret(at, false);
        tab.view.reveal_caret = true;
        tab.view.desired_col = None;
    }
}

/// A file opened while `-fullReadOnly` is on.
pub fn opened(app: &mut App, index: usize) {
    if app.cmdline.full_read_only.is_some() {
        if let Some(t) = app.tabs.get_mut(index) {
            t.view.read_only = true;
        }
    }
}

/// Once a frame: ghost typing, `-quickPrint`'s quit, `-loadingTime`.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if std::mem::take(&mut app.cmdline.loading_time) {
        if let Some(s) = crate::startup::elapsed() {
            app.dialogs.message(
                "Notepad++ loading time",
                format!("Loading time : {s:.2} seconds"),
            );
        }
    }
    let printing = app.print_ui.busy();
    if let Some(n) = app.cmdline.quit_after_print.as_mut() {
        if printing {
            // (it repaints when the pages are made)
        } else if *n == 0 {
            app.cmdline.quit_after_print = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            *n -= 1;
            ctx.request_repaint();
        }
    }
    let Some(t) = app.cmdline.typing.as_mut() else {
        return;
    };
    let now = ctx.input(|i| i.time);
    if now < t.next {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(t.next - now));
        return;
    }
    // the fastest speed types a line a frame
    let count = if t.interval == 0.0 {
        t.text[t.at..]
            .iter()
            .position(|c| *c == '\n')
            .map_or(t.text.len() - t.at, |p| p + 1)
    } else {
        1
    };
    let chunk: String = t.text[t.at..(t.at + count).min(t.text.len())]
        .iter()
        .collect();
    t.at += count;
    t.next = now + t.interval;
    let (tab, finished) = (t.tab, t.at >= t.text.len());
    if finished {
        app.cmdline.typing = None;
    } else {
        ctx.request_repaint();
    }
    if let Some(i) = app.tabs.iter().position(|x| x.id == tab) {
        let doc = &mut app.tabs[i].doc;
        let end = doc.len_chars();
        doc.set_caret(end, false);
        doc.insert(&chunk);
        app.tabs[i].view.reveal_caret = true;
    } else {
        app.cmdline.typing = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> (Options, Vec<String>) {
        let mut o = Options::default();
        let mut rest = Vec::new();
        let mut it = args.iter().map(|s| s.to_string());
        while let Some(a) = it.next() {
            let mut next = || it.next();
            if !o.take(&a, &mut next) {
                rest.push(a);
            }
        }
        (o, rest)
    }

    #[test]
    fn switches() {
        let (o, rest) = parse(&[
            "-n12",
            "-c5",
            "-lpython",
            "-x100",
            "-y-20",
            "-ro",
            "-monitor",
            "-notabbar",
            "-alwaysOnTop",
            "-titleAdd=Build 7",
            "-udl=\"My UDL\"",
            "-settingsDir=/tmp/s",
            "-pluginMessage=hello plugins",
            "-qSpeed3",
            "-qt=Hello",
            "-z",
            "ignored.exe",
            "file.txt",
            "-multiInst",
        ]);
        assert_eq!(o.line, Some(12));
        assert_eq!(o.column, Some(5));
        assert_eq!(o.language.as_deref(), Some("python"));
        assert_eq!(o.window_pos(), Some([100.0, -20.0]));
        assert!(o.read_only && o.monitor && o.no_tabbar && o.always_on_top);
        assert_eq!(o.title_add.as_deref(), Some("Build 7"));
        assert_eq!(o.udl.as_deref(), Some("My UDL"));
        assert_eq!(o.settings_dir, Some(PathBuf::from("/tmp/s")));
        assert_eq!(o.plugin_message.as_deref(), Some("hello plugins"));
        assert_eq!(o.ghost_speed, 3);
        assert_eq!(o.ghost, Some(Ghost::Text("Hello".into())));
        // -z eats the next one; files and other switches are left
        assert_eq!(rest, vec!["file.txt", "-multiInst"]);
        let (o, rest) = parse(&[
            "-p42",
            "-fullReadOnlySavingForbidden",
            "-openSession",
            "-r",
            "-quickPrint",
            "-export=functionList",
            "-loadingTime",
            "-qn=random",
            "-qf=q.txt",
            "-L",
        ]);
        assert_eq!(o.position, Some(42));
        assert_eq!(o.full_read_only, Some(true));
        assert!(o.open_session && o.recursive && o.quick_print && o.loading_time);
        assert!(o.export_function_list);
        assert_eq!(o.ghost, Some(Ghost::File("q.txt".into())));
        assert_eq!(rest, vec!["-L"]);
        let (o, _) = parse(&["-fullReadOnly", "-n0"]);
        assert_eq!(o.full_read_only, Some(false));
        assert_eq!(o.line, Some(1));
        assert_eq!(o.window_pos(), None);
    }

    #[test]
    fn wildcards() {
        assert!(wildcard_match("*.txt", "a.TXT"));
        assert!(wildcard_match("a?c.*", "abc.rs"));
        assert!(!wildcard_match("*.txt", "a.txt.bak"));
        assert!(wildcard_match("*", ""));
        assert!(wildcard_match("*a*b", "xxaxxb"));
        let dir = std::env::temp_dir().join(format!("nex-cmdline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for f in ["a.txt", "b.txt", "c.rs", "sub/d.txt"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let flat = expand(vec![dir.join("*.txt"), dir.join("c.rs")], false);
        assert_eq!(
            flat,
            vec![dir.join("a.txt"), dir.join("b.txt"), dir.join("c.rs")]
        );
        let deep = expand(vec![dir.join("*.txt")], true);
        assert_eq!(
            deep,
            vec![
                dir.join("a.txt"),
                dir.join("b.txt"),
                dir.join("sub").join("d.txt")
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn notepad_style_and_easter_eggs() {
        let args: Vec<String> = ["-notepadStyleCmdline", "C:\\My", "Documents\\a.txt"]
            .map(String::from)
            .to_vec();
        assert_eq!(
            notepad_style(&args).as_deref(),
            Some("C:\\My Documents\\a.txt")
        );
        assert!(easter_egg("linus torvalds", 0)
            .unwrap()
            .contains("Show me the code"));
        assert!(easter_egg("random", 3).is_some());
        assert!(easter_egg("nobody", 0).is_none());
    }
}
