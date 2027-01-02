//! Automated tests of the whole interface.
//!
//! The program itself runs here, [`crate::app::App`] as `main` makes it,
//! frame after frame, without a window: egui_kittest gives it a pointer and
//! a keyboard, and its accessibility tree (what a screen reader reads) says
//! what is on the screen and where. The tests open the menus, press the
//! buttons and read what happened; nothing calls the commands directly.
//!
//! - `menus` clicks every entry of every menu, and compares what the editing
//!   commands did with `cases`.
//! - `autoscroll` scrolls with a middle click.
//! - `backup` backs everything up, and restores it on another computer.
//! - `build_errors` runs tasks, whose errors are underlined.
//! - `cells` opens a notebook with a plot and a long output.
//! - `clones` shows a document in two views.
//! - `synced_media` syncs the pictures and handwriting of notes.
//! - `cloud_sync` syncs long documents with another device, through a Dropbox
//!   in memory.
//! - `closing` closes the window with something to store, to save or to ask.
//! - `conceal` compares windows that differ only in a hidden password.
//! - `csv_table` edits a CSV file as a spreadsheet.
//! - `database` changes the rows of a table in the Database panel.
//! - `dead_drive` uses the menus while the drive of the files does not answer.
//! - `copilot` signs in to a stand-in for GitHub Copilot and takes completions.
//! - `collab` shares a folder between two of them.
//! - `compare` types in both sides of a comparison.
//! - `contrast` lists every text that is hard to read, in the window, its
//!   panels, menus and dialogs, and turns high contrast on and off.
//! - `deceptive` opens files with hidden and look-alike characters.
//! - `diagram` draws in Excalidraw and draw.io files.
//! - `dialogs` opens every dialog and every page of Preferences, in light
//!   and in dark: names, places, legible text, check boxes, closing.
//! - `drag_open` drags files and folders of the Explorer onto the editor.
//! - `extensions` updates a Zed extension from a stand-in for the registry,
//!   and goes back.
//! - `fields` edits input fields with the keyboard, the document behind them
//!   left alone.
//! - `folders` syncs a folder with another device, through a Dropbox in memory.
//! - `fonts` picks the font of the editor from the list, and types to find it.
//! - `graph` looks at linked notes in the Graph View.
//! - `graphics` chooses what the window is drawn with, and cannot choose what
//!   failed.
//! - `git_panel` opens the Git Panel for folders and files with and without a
//!   repository, and turns inline blame off in Preferences.
//! - `help` reads the Help Book in its window, its panel and its tab.
//! - `idle_disk` lets the window draw while nothing it does by itself may ask
//!   a disk or work for long.
//! - `install_offer` answers whether to install a language server.
//! - `languages` looks for English texts that have a translation.
//! - `leaks` does things again and again, and looks at what is left behind.
//! - `live_markdown` types, formats and clicks in a note shown rendered.
//! - `long_lines` compares a very long line with a shorter one.
//! - `lost_drive` saves, stores and starts while a drive is broken, gone or
//!   full, and looks for damaged and lost text.
//! - `macros` records searches in the Find dialog and plays them.
//! - `many` opens many files: git marks, followed and changed files of tabs
//!   out of sight.
//! - `away` locks NotepadEX, and looks for what still shows of the files.
//! - `master_password` sets, enters, changes, removes and forgets the master
//!   password.
//! - `motion` turns the animations off, and looks for any left.
//! - `notes_media` writes by hand and records audio in a note.
//! - `next_edit` takes the edits predicted by a stand-in for Ollama.
//! - `no_memory` types and saves until the memory runs out, and looks for
//!   damaged and lost text.
//! - `note_links` renames notes, and their links follow.
//! - `panel_keys` goes round the panels and moves them with the keyboard.
//! - `offline` looks that no built-in AI model is downloaded unasked, and
//!   completes and searches with the real ones.
//! - `panes` scrolls two views together, and to a line and the caret at once.
//! - `pdf` reads a PDF, comments on it and fills in its form.
//! - `pixel_cats` lets the cats run after the pointer, beside the text only.
//! - `interface_zoom` zooms all but the text, and the text alone.
//! - `caret_timing` types and moves the caret with Power Mode and the Pixel
//!   Cats on: it is where and as it is without them, in the same frame.
//! - `power_mode` types with the effects on, one by one and all of them.
//! - `prefs_styles` sets things up on the first start, and changes settings in
//!   Preferences as Zed and VS Code show them.
//! - `profiles` imports from VS Code and Notepad++, and switches between
//!   profiles.
//! - `project` opens folders and files as the command line and a second
//!   launch do.
//! - `proportional` clicks, scrolls and wraps in fonts that are not
//!   monospaced.
//! - `python_packages` installs what a notebook imports, and makes an
//!   environment from a template.
//! - `quick_note` adds notes to the daily note, the Scratchpad and the tasks.
//! - `reminders` waits until tasks are due, and answers the notifications.
//! - `replace_files` replaces in files, and undoes it.
//! - `kanban` makes a Kanban board, and shows it as text and back.
//! - `robot` uses the program at random, kills it, and looks for lost text.
//! - `restricted` runs a task that reads other files, in Restricted Mode.
//! - `saving` types, closes and fails while a file is being written.
//! - `screen_reader` reads a long note as a screen reader does.
//! - `search` finds and replaces in files of other encodings.
//! - `session` types in a large document while the session is stored.
//! - `settings_json` changes settings in `settings.json` and in the program,
//!   and gives a command a key in one place.
//! - `sleep` leaves tabs unused until they sleep, and comes back to them.
//! - `slow_files` opens files of a drive that does not answer for a while.
//! - `status_bar` shows a message of several lines in the status bar, and its
//!   fields in every language.
//! - `sticky` has sticky scroll off, and turns it on for new documents.
//! - `submenus` opens sub-menus at the right edge of the window.
//! - `styles` changes a Zed theme in the Style Configurator and saves it.
//! - `syntax_errors` types mistakes and puts them right, and turns the
//!   underlines off.
//! - `tabs` drags tabs along the tab bar, into views and out of the window.
//! - `terminals` ends NotepadEX and starts it again while a shell runs.
//! - `zed_servers` gets a missing language server from a Zed extension.
//! - `waits` is part of every test: the window's thread waits for no disk,
//!   network or program in a place that is not known.
//! - `toolbar` puts commands on the toolbar and takes them off.
//! - `toolbars_wrap` makes the window narrower, and looks for each button of
//!   the toolbars above PDF files, pictures and other views.
//! - `phone` opens every dialog on a screen as narrow as a phone's: all of it
//!   is on the screen.
//! - `plugin_ink` draws what Notepad++ plugins paint on the text, and asks
//!   where the text is, as they do.
//! - `plugin_popups` uses the lists and call tips Notepad++ plugins open.
//! - `umlet` makes a UMLet diagram: adds, moves, joins, types, exports.
//! - `update` downloads a new version in the updater's window.
//!
//! The tests that go through a whole menu take minutes and are ignored by
//! `cargo test` and CI. By hand, here or as the workflow Interface tests:
//! `cargo test -p notepadex uitest:: -- --include-ignored`.
//!
//! Each test runs in a process of its own, with an empty home folder
//! ([`isolated`]): the settings of one test, or of whoever runs them, never
//! reach another. Programs, the browser, the clipboard and the system's
//! file boxes are kept in ([`outside`], crate `nex-dialogs`).

mod agent;
#[cfg(target_os = "linux")]
mod app_menu;
mod autosave;
mod autoscroll;
mod away;
mod backdrop;
mod backup;
mod build_errors;
mod caret_timing;
mod cases;
mod cells;
mod clones;
mod closing;
mod cloud_sync;
mod collab;
mod compare;
mod completion;
mod conceal;
#[cfg(target_os = "linux")]
mod connections;
mod context_menu;
mod contrast;
mod copilot;
mod crash_count;
mod cropping;
mod csv_table;
mod database;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod dead_drive;
mod debugger;
mod deceptive;
mod diagram;
mod dialogs;
mod docs;
mod document_font;
mod drag_open;
mod driver;
mod encryption;
mod extensions;
mod faded_text;
mod fields;
mod find_files;
mod folders;
mod fonts;
mod frame_rate;
mod git_panel;
mod graph;
mod graphics;
mod help;
#[cfg(unix)]
mod helpers;
mod hex_view;
mod huge_edits;
mod icon_themes;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod idle_disk;
mod image_copy;
mod inline_assist;
mod inline_find;
mod install_offer;
mod integrations;
mod interface_zoom;
mod kanban;
mod languages;
mod large;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod leaks;
mod line_notes;
mod live_markdown;
mod live_page;
mod long_lines;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod lost_drive;
mod mac_keys;
mod macros;
mod many;
mod master_password;
mod mcp;
mod menu_bar;
mod menus;
mod motion;
mod next_edit;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod no_memory;
mod note_links;
mod notes_media;
mod offline;
mod panel_keys;
mod panes;
mod pdf;
mod phone;
mod pixel_cats;
mod pixels;
mod plugin_access;
mod plugin_ink;
mod plugin_popups;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod power_cuts;
mod power_mode;
mod prefs_styles;
mod printing;
mod profiler;
mod profiles;
mod project;
mod proportional;
mod python_env;
mod python_packages;
mod quick_note;
mod reminders;
mod replace_files;
mod resting;
#[cfg(unix)]
mod restricted;
mod robot;
mod saved_workspaces;
mod saving;
mod screen_reader;
mod scrolling;
mod search;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod server_files;
mod session;
mod settings_json;
mod shared;
mod shortcut_keys;
mod sleep;
mod slow_files;
mod snippets;
mod status_bar;
mod sticky;
mod styles;
mod submenus;
mod synced_media;
mod syntax_errors;
mod tab_order;
mod tabs;
#[cfg(unix)]
mod terminals;
mod toolbar;
mod toolbars_wrap;
mod toolchains;
mod umlet;
mod undo_history;
mod update;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod waits;
mod word_wrap;
mod zed_servers;
mod zen;

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

thread_local! {
    static RAN: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
}

/// What was kept in, from any thread: "open https://...".
static OUTSIDE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Called by `App::run_command` for every command that runs.
pub fn ran(id: i32) {
    RAN.with(|r| r.borrow_mut().push(id));
}

/// Called before `bytes` are written into the file `path`, from any thread.
pub fn writes(path: &std::path::Path, bytes: &[u8]) {
    robot::writes(path, bytes);
}

/// Called before the session is stored as `app` is now.
pub fn stores(app: &crate::app::App) {
    robot::stores(app);
}

/// Whether this process runs an interface test.
pub fn running() -> bool {
    std::env::var_os(CHILD).is_some()
}

/// Called by [`crate::outside::kept_in`]. Only the interface tests keep
/// things in; the other tests run as before.
pub fn outside(what: &str, detail: &str) -> bool {
    if !running() {
        return false;
    }
    OUTSIDE
        .lock()
        .unwrap()
        .push(format!("{what} {detail}").trim().to_string());
    true
}

/// The commands that ran since the last call.
pub fn take_ran() -> Vec<i32> {
    RAN.with(|r| std::mem::take(&mut *r.borrow_mut()))
}

/// What was asked of the system since the last call, file boxes included.
pub fn take_outside() -> Vec<String> {
    let mut out = std::mem::take(&mut *OUTSIDE.lock().unwrap());
    out.extend(rfd::script::take_asked());
    out
}

/// How much longer everything may take: with the ThreadSanitizer
/// (tools/sanitize.py) all is many times slower, and the computers of GitHub
/// are not equally fast.
pub const SLOWER: u32 = if cfg!(thread_sanitizer) { 4 } else { 1 };

/// The time after which a test gives up waiting.
pub fn secs(n: u64) -> Duration {
    Duration::from_secs(n) * SLOWER
}

/// Set, to the test's name, in the process a test runs in.
const CHILD: &str = "NOTEPADEX_UITEST";

/// Runs `body` in a process of its own: this test program again, with only
/// the test `name` ("menus::file"), an empty home folder and a time limit.
pub fn isolated(name: &str, body: impl FnOnce()) {
    if std::env::var(CHILD).is_ok_and(|n| n == name) {
        body();
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        waits::finish(name);
        return;
    }
    let home = std::env::temp_dir().join(format!(
        "nex-ui-{}-{}",
        name.replace("::", "-"),
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let log = home.join("output.txt");
    let out = std::fs::File::create(&log).unwrap();
    let mut child = child(name, &home)
        .stdout(out.try_clone().unwrap())
        .stderr(out)
        .spawn()
        .unwrap();
    let started = Instant::now();
    let limit = secs(600);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let text = String::from_utf8_lossy(&std::fs::read(&log).unwrap_or_default()).into_owned();
    // a program the test started may still hold its folder on Windows
    let _ = std::fs::remove_dir_all(&home);
    println!("{text}");
    match status {
        Some(s) if s.success() => {
            assert!(text.contains("1 passed"), "no test uitest::{name} ran");
        }
        Some(s) => panic!("{name}: {s}, see its output above"),
        None => panic!("{name} did not end within {} s", limit.as_secs()),
    }
}

/// The process of a test: this test program again, with only the test
/// `name`, kept in the folder `home`.
fn child(name: &str, home: &std::path::Path) -> std::process::Command {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child
        .args([
            &format!("uitest::{name}"),
            "--exact",
            "--nocapture",
            "--include-ignored",
        ])
        .arg("--test-threads=1")
        .env(CHILD, name)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("APPDATA", home.join("AppData"))
        .env("LOCALAPPDATA", home.join("LocalAppData"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_RUNTIME_DIR", home)
        .env("NOTEPADEX_CONFIG_DIR", home.join("notepadex"))
        .env("NOTEPADEX_NO_PLUGINS", "1")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        // the network is away: what comes from it differs from run to run
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("HTTP_PROXY", "http://127.0.0.1:9")
        .env("ALL_PROXY", "http://127.0.0.1:9")
        .env("https_proxy", "http://127.0.0.1:9")
        .env("http_proxy", "http://127.0.0.1:9")
        .env("all_proxy", "http://127.0.0.1:9")
        .env_remove("NO_PROXY")
        .env_remove("no_proxy")
        .current_dir(home)
        .stdin(std::process::Stdio::null());
    child
}

/// A folder for the files of a test, in its own home. Its path is the one
/// the app shows: the temporary folder of Windows can have a short name
/// (`RUNNER~1`).
pub fn work_dir() -> PathBuf {
    let home = std::env::current_dir().unwrap();
    // (run by hand, in a debugger, a test starts where the shell is)
    assert!(
        !home.starts_with(env!("CARGO_MANIFEST_DIR")),
        "start it in an empty folder: its files do not belong in the source"
    );
    let dir = home.join("work");
    std::fs::create_dir_all(&dir).unwrap();
    nex_core::fs::canonicalize(&dir).unwrap()
}

/// Collects what is wrong, so that one run shows all of it.
#[derive(Default)]
pub struct Problems(Vec<String>);

impl Problems {
    pub fn add(&mut self, what: impl Into<String>) {
        let what = what.into();
        println!("PROBLEM {what}");
        self.0.push(what);
    }

    pub fn check(&mut self, ok: bool, what: impl FnOnce() -> String) {
        if !ok {
            self.add(what());
        }
    }

    pub fn finish(self) {
        assert!(
            self.0.is_empty(),
            "{} problems:\n{}",
            self.0.len(),
            self.0.join("\n")
        );
    }
}
