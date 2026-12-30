//! Notepad++ plugins: the plugin DLLs of Notepad++ (`plugins\<Name>\<Name>.dll`),
//! loaded and run against NotepadEX on Windows.
//!
//! A plugin gets the handles of `NppData` (setInfo), gives its menu entries
//! (getFuncsArray) and is told what happens (beNotified). It talks back with
//! window messages: `NPPM_*` to the main window, `SCI_*` to the two
//! Scintilla windows. NotepadEX has no Win32 editor, so:
//!
//! * the main window of NotepadEX is the Notepad++ window: its window
//!   procedure is subclassed to answer the `NPPM_*` messages and the
//!   `WM_COMMAND`s of menu commands ([`win`]);
//! * the two Scintilla handles are hidden windows of the class "Scintilla"
//!   whose window procedure answers the `SCI_*` messages from the document
//!   each view shows ([`sci`]);
//! * the Plugins menu is a real menu (`HMENU`), which plugins may change
//!   (check marks, new entries), drawn as the egui Plugins menu.
//!
//! Plugins are found where Notepad++ looks for them, the `plugins` folder
//! next to the program, and in `plugins` of the settings folder, where
//! Plugins Admin installs them. Their settings go to `plugins\Config` of the
//! settings folder (`NPPM_GETPLUGINSCONFIGDIR`).
//!
//! Off Windows there are no plugins: the module only keeps the parts that do
//! not depend on Windows, and its tests.

#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(not(target_arch = "wasm32"))]
pub mod guard;
#[cfg(not(target_arch = "wasm32"))]
pub mod limit;
#[cfg(not(target_arch = "wasm32"))]
pub mod list;
pub mod msgs;
pub mod panels;
pub mod popup;
pub mod sci;
#[cfg(any(windows, test))]
pub mod wire;

#[cfg(windows)]
pub mod apart;
#[cfg(any(windows, test))]
mod door;
#[cfg(windows)]
mod host;
#[cfg(any(windows, test))]
pub mod ink;
#[cfg(windows)]
mod ink_window;
#[cfg(any(windows, test))]
mod late;
#[cfg(windows)]
mod link;
#[cfg(windows)]
mod menubar;
#[cfg(any(windows, test))]
mod own;
#[cfg(windows)]
mod own_window;
#[cfg(windows)]
mod place;
#[cfg(windows)]
mod win;

/// What the process of a plugin is started with.
#[cfg(windows)]
pub use link::ARGUMENT as PLUGIN_ARGUMENT;

use crate::app::App;

/// `-pluginMessage="..."`: told to the plugins once they are ready
/// (`NPPN_CMDLINEPLUGINMSG`).
#[cfg(windows)]
static PLUGIN_MESSAGE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

#[cfg(windows)]
pub fn set_plugin_message(message: String) {
    let _ = PLUGIN_MESSAGE.set(message);
}

/// The `-pluginMessage` of a second launch: told to the plugins now, or
/// once they are ready.
#[cfg(windows)]
pub fn send_plugin_message(app: &mut App, message: String) {
    if app.npp.host.is_some() {
        win::plugin_message(app, &message);
    } else {
        set_plugin_message(message);
    }
}
use std::collections::HashMap;

/// The commands of the plugins' menu entries (`ID_PLUGINS_CMD` of Notepad++
/// starts at 22000; the plugins NotepadEX has built in take 22000 to 22099).
pub const ID_FIRST: i32 = 22100;
pub const ID_LAST: i32 = 22999;
/// `NPPM_ALLOCATECMDID` (`ID_PLUGINS_CMD_DYNAMIC`).
pub const ID_DYNAMIC: i32 = 23000;
pub const ID_DYNAMIC_LAST: i32 = 24999;

/// The Notepad++ version NotepadEX answers `NPPM_GETNPPVERSION` with: the
/// one its menus, dialogs and messages are taken from.
pub const NPP_VERSION: (u32, u32) = (8, 991);

/// `-noPlugin`: no plugin DLL is loaded.
pub static DISABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Plugins, and what NotepadEX keeps for them.
#[derive(Default)]
pub struct NppPlugins {
    /// The loaded plugins and their windows (Windows only).
    #[cfg(windows)]
    pub host: Option<win::Host>,
    /// Scintilla's state of the main view and the second view.
    pub views: [sci::ViewExtra; 2],
    /// Scintilla's state of each document, by tab id.
    pub docs: HashMap<u64, sci::DocExtra>,
    /// The second view while it shows nothing: Notepad++ always has a
    /// document in it.
    pub blank: Option<Box<crate::app::Tab>>,
    /// Scintilla windows plugins made for themselves
    /// (`NPPM_CREATESCINTILLAHANDLE`): view 2 and on.
    pub extra: Vec<(Box<crate::app::Tab>, sci::ViewExtra)>,
    /// The windows of those views, some in the process of their plugin: to
    /// have them painted again.
    #[cfg(windows)]
    pub own_windows: HashMap<usize, windows_sys::Win32::Foundation::HWND>,
    /// What plugins painted straight onto the text.
    #[cfg(any(windows, test))]
    pub ink: ink::Ink,
    /// What a plugin asks now needs no new frame.
    pub quiet: bool,
    /// `NPPM_SETSTATUSBAR`: a text for a field of the status bar, until the
    /// field changes.
    pub status: [Option<StatusText>; 6],
    /// What was told to the plugins, to tell them what changed.
    pub seen: Seen,
    /// The last frame's context, for messages that come between frames.
    pub ctx: Option<egui::Context>,
    /// Messages no plugin got an answer to, by number (for the log).
    pub unanswered: HashMap<u32, u32>,
    /// Characters typed last frame, for `SCN_CHARADDED`.
    pub typed: Vec<char>,
    /// The plugins' toolbar buttons (`NPPM_ADDTOOLBARICON_FORDARKMODE`).
    pub toolbar: Vec<ToolbarButton>,
    /// The sizes of the plugin panels' docks and frames, kept in
    /// config.xml.
    pub docking: PluginDocking,
    /// The plugin panels that are open, as config.xml has them.
    pub open_panels: String,
    /// Where the plugin panels shown in docks were drawn this frame.
    pub bodies: Vec<(u16, egui::Rect)>,
    /// What plugins were told of lists and call tips.
    #[cfg(test)]
    pub told: Vec<popup::Notice>,
    /// Entries of plugin menus, for the tests: a plugin itself needs
    /// Windows.
    #[cfg(test)]
    pub commands: Vec<(String, i32)>,
}

/// The sizes the user gave the docks of plugin panels, and where their
/// floating frames are: Notepad++'s `<GUIConfig name="DockingManager">`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginDocking {
    /// Width of the left and right docks, height of the top and bottom
    /// ones, in points; `None` until the user resizes one.
    pub sizes: [Option<f32>; 4],
    /// Floating panels' frames by panel name: x, y, width, height in
    /// screen pixels.
    pub floats: std::collections::BTreeMap<String, [i32; 4]>,
    /// The panels open at the last exit, until the plugins are loaded
    /// ([`panels::open_value`]).
    pub reopen: Option<String>,
}

impl PluginDocking {
    /// The sizes the docks start at: left, right, top, bottom.
    pub const DEFAULT: [f32; 4] = [260.0, 260.0, 180.0, 180.0];

    /// The size a dock has when a plugin's panel opens it.
    pub fn size(&self, side: usize) -> f32 {
        self.sizes[side].unwrap_or(Self::DEFAULT[side])
    }

    /// A dock's size for config.xml: empty while it has its first size.
    pub fn size_value(&self, side: usize) -> String {
        self.sizes[side].map_or(String::new(), |v| format!("{}", v.round() as i32))
    }

    pub fn set_size(&mut self, side: usize, v: &str) {
        self.sizes[side] = v
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| (60.0..=900.0).contains(v));
    }

    /// The floating frames for config.xml: `name=x,y,w,h|...`.
    pub fn floats_value(&self) -> String {
        self.floats
            .iter()
            .map(|(name, r)| {
                format!(
                    "{}={},{},{},{}",
                    name.replace(['|', '='], " "),
                    r[0],
                    r[1],
                    r[2],
                    r[3]
                )
            })
            .collect::<Vec<_>>()
            .join("|")
    }

    pub fn set_floats(&mut self, v: &str) {
        self.floats.clear();
        for item in v.split('|') {
            let Some((name, rect)) = item.rsplit_once('=') else {
                continue;
            };
            let n: Vec<i32> = rect
                .split(',')
                .filter_map(|x| x.trim().parse().ok())
                .collect();
            if let [x, y, w, h] = n[..] {
                self.floats.insert(name.to_string(), [x, y, w, h]);
            }
        }
    }
}

impl NppPlugins {
    /// The plugins' panels that are open, for config.xml.
    pub fn open_panels_value(&self) -> String {
        let pending = self.docking.reopen.clone();
        pending.unwrap_or_else(|| self.open_panels.clone())
    }
}

/// A toolbar button of a plugin: its command, tooltip and icons (light,
/// dark).
pub struct ToolbarButton {
    pub command: i32,
    pub tip: String,
    pub icons: [egui::TextureHandle; 2],
}

/// A status bar text a plugin set, and the state it was set in.
#[derive(Clone, Debug)]
pub struct StatusText {
    pub text: String,
    pub buffer: usize,
    pub revision: u64,
    pub caret: usize,
}

/// The state of the documents as the plugins last heard of it.
#[derive(Default, Debug)]
pub struct Seen {
    pub ready: bool,
    /// Buffer id, path, dirty, language of each open document.
    pub buffers: Vec<(usize, Option<std::path::PathBuf>, bool, u32)>,
    pub active: usize,
    /// Revision and selection of the active document.
    pub revision: u64,
    pub sel: (usize, usize),
    pub dark: bool,
    /// Frames since the plugins were loaded.
    pub frames: u32,
}

/// The App, boxed by eframe: plugins' windows reach it between frames.
pub fn register(app: &mut App) {
    #[cfg(windows)]
    win::register(app as *mut App);
    #[cfg(not(windows))]
    let _ = app;
}

/// eframe runs a frame of the App.
pub fn ui_begin() {
    #[cfg(windows)]
    win::ui_begin();
}

pub fn ui_end() {
    #[cfg(windows)]
    win::ui_end();
}

/// Whether command `id` belongs to a plugin.
pub fn handles(id: i32) -> bool {
    (ID_FIRST..=ID_DYNAMIC_LAST).contains(&id)
}

/// Runs a plugin's menu command.
pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    #[cfg(windows)]
    win::run(app, ctx, id);
    #[cfg(not(windows))]
    let _ = (app, ctx, id);
}

/// Once a frame: loads the plugins on the first one, tells them what
/// changed and places the windows they look at.
pub fn frame(app: &mut App, ctx: &egui::Context, frame: &eframe::Frame) {
    app.npp.ctx = Some(ctx.clone());
    #[cfg(windows)]
    win::frame(app, ctx, frame);
    #[cfg(not(windows))]
    {
        let _ = frame;
        popups_frame(app, &mut tell);
    }
    // the debugger's breakpoints are drawn like a plugin's markers
    decorate(app);
}

/// The Notepad++ plugins found, by folder name, and the DLLs that would
/// not load (Windows) with why.
pub fn installed() -> Vec<std::path::PathBuf> {
    find_plugins(&plugin_dirs())
}

/// Why the plugin `dll` is not loaded, if NotepadEX leaves it out.
#[cfg(not(target_arch = "wasm32"))]
pub fn left_out(dll: &std::path::Path) -> Option<guard::Why> {
    guard::skipped(&user_plugin_dir())
        .into_iter()
        .find(|s| s.dll == dll)
        .map(|s| s.why)
}

/// Whether the plugin `dll` runs in a process of its own.
#[cfg(not(target_arch = "wasm32"))]
pub fn runs_apart(dll: &std::path::Path) -> bool {
    guard::places(&user_plugin_dir()).apart(dll)
}

/// Leaves out the plugin that ended the last run, and says so.
#[cfg(windows)]
fn leave_out(app: &mut App) {
    let blamed = guard::collect(&user_plugin_dir());
    if !blamed.is_empty() {
        crate::crash::plugins_left_out(app, blamed);
    }
}

/// The plugin DLLs that would not load, and why.
pub fn failures(app: &App) -> Vec<(std::path::PathBuf, String)> {
    #[cfg(windows)]
    if let Some(h) = &app.npp.host {
        return h.failures.clone();
    }
    let _ = app;
    Vec::new()
}

/// The room of plugin panel `n` in its dock: its window is put there at
/// the end of the frame ([`frame_end`]).
pub fn panel_ui(app: &mut App, ui: &mut egui::Ui, n: u16) {
    let body = ui.available_rect_before_wrap();
    ui.allocate_rect(body, egui::Sense::hover());
    app.npp.bodies.push((n, body));
}

/// After everything is drawn: puts the windows of plugins where their
/// panels are, below the menus and dialogs over them.
pub fn frame_end(app: &mut App, ctx: &egui::Context) {
    let bodies = std::mem::take(&mut app.npp.bodies);
    #[cfg(windows)]
    {
        place::sync(app, ctx, bodies);
        win::paint_views(app, ctx);
    }
    #[cfg(any(windows, test))]
    ink::draw(app, ctx);
    #[cfg(not(windows))]
    let _ = (bodies, ctx);
}

/// Gives a command of NotepadEX to the plugins that took over the window's
/// messages, as Notepad++'s menu does. True when that ran it, or a plugin
/// had something else in mind for it.
pub fn intercept(app: &mut App, id: i32) -> bool {
    #[cfg(windows)]
    return menubar::intercept(app, id);
    #[cfg(not(windows))]
    {
        let _ = (app, id);
        false
    }
}

/// The plugins' submenus in the Plugins menu.
pub fn menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    #[cfg(windows)]
    win::menu(app, ui, clicked);
    #[cfg(not(windows))]
    let _ = (app, ui, clicked);
}

/// The commands of the plugins' DLLs, for the command palette.
pub fn palette_entries(app: &App) -> Vec<(String, i32)> {
    #[cfg(test)]
    if !app.npp.commands.is_empty() {
        return app.npp.commands.clone();
    }
    #[cfg(windows)]
    return win::palette_entries(app);
    #[cfg(not(windows))]
    {
        let _ = app;
        Vec::new()
    }
}

/// The name a plugin gave command `id` when it was loaded, after the
/// plugin's own ("Plugins: Compare: Set as First"): its menu entry can
/// say something else later.
pub fn command_name(app: &App, id: i32) -> Option<String> {
    #[cfg(windows)]
    return win::command_name(app, id);
    #[cfg(not(windows))]
    {
        let _ = (app, id);
        None
    }
}

/// Whether the entry of a plugin's command is checked in its menu.
pub fn command_checked(app: &App, id: i32) -> bool {
    #[cfg(windows)]
    return win::checked(app, id);
    #[cfg(not(windows))]
    {
        let _ = (app, id);
        false
    }
}

/// Before document `index` is saved, and after (`saved`): NPPN_FILEBEFORESAVE
/// and NPPN_FILESAVED.
pub fn saving(app: &mut App, index: usize, saved: Option<bool>) {
    // (an error in there must not end the saving)
    #[cfg(windows)]
    crate::crash::always("plugins", || win::saving(app, index, saved));
    #[cfg(not(windows))]
    let _ = (app, index, saved);
}

/// The window is closing: NPPN_SHUTDOWN.
pub fn shutdown(app: &mut App) {
    #[cfg(windows)]
    crate::crash::always("plugins", || win::shutdown(app));
    #[cfg(not(windows))]
    let _ = app;
}

/// The plugins' folders: next to the program, and in the settings folder.
pub fn plugin_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Some(exe) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()))
    {
        dirs.push(exe.join("plugins"));
    }
    #[cfg(not(target_arch = "wasm32"))]
    dirs.push(user_plugin_dir());
    dirs.dedup();
    dirs
}

/// Where Plugins Admin installs plugins: `plugins` of the settings folder.
#[cfg(not(target_arch = "wasm32"))]
pub fn user_plugin_dir() -> std::path::PathBuf {
    crate::app::local_config_dir().join("plugins")
}

/// The web app has no plugins folder; Plugins Admin finds nothing there.
#[cfg(target_arch = "wasm32")]
pub fn user_plugin_dir() -> std::path::PathBuf {
    std::path::PathBuf::from("plugins")
}

/// `NPPM_GETPLUGINSCONFIGDIR`: `plugins\Config` of the settings folder.
#[cfg(not(target_arch = "wasm32"))]
pub fn config_dir() -> std::path::PathBuf {
    crate::app::config_dir().join("plugins").join("Config")
}

/// The DLL of each plugin folder: `<dir>\<Name>\<Name>.dll`, skipping
/// `Config` and `disabled` as Notepad++ does. Sorted by name, case
/// ignored; a name found twice is loaded from the first folder only.
pub fn find_plugins(dirs: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
    let mut found: Vec<(String, std::path::PathBuf)> = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !e.path().is_dir()
                || name.eq_ignore_ascii_case("config")
                || name.eq_ignore_ascii_case("disabled")
            {
                continue;
            }
            let dll = e.path().join(format!("{name}.dll"));
            if dll.is_file() && !found.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                found.push((name, dll));
            }
        }
    }
    found.sort_by_key(|(n, _)| n.to_lowercase());
    found.into_iter().map(|(_, p)| p).collect()
}

/// A status bar field with the text a plugin put there, if it still holds.
pub fn status_text(
    app: &App,
    part: usize,
    buffer: usize,
    revision: u64,
    caret: usize,
) -> Option<String> {
    let s = app.npp.status.get(part)?.as_ref()?;
    // the document type, line ending and encoding hold until another
    // document comes; the position and size until they change
    let holds = s.buffer == buffer
        && match part as u32 {
            msgs::STATUSBAR_DOC_SIZE => s.revision == revision,
            msgs::STATUSBAR_CUR_POS => s.revision == revision && s.caret == caret,
            _ => true,
        };
    holds.then(|| s.text.clone())
}

/// The buffer id of tab `index` as plugins see it (Notepad++'s `BufferID`
/// is a pointer: never 0). A clone has the id of the tab that holds the
/// document.
pub fn buffer_id(app: &App, index: usize) -> usize {
    let tab = &app.tabs[index];
    let id = match (tab.split.shadow, tab.split.twin) {
        (true, Some(twin)) => twin,
        _ => tab.id,
    };
    id as usize + 1
}

/// The tab that holds the document of a buffer id.
pub fn tab_of_buffer(app: &App, buffer: usize) -> Option<usize> {
    let id = (buffer as u64).checked_sub(1)?;
    app.tabs
        .iter()
        .position(|t| t.id == id && !t.split.shadow)
        .or_else(|| app.tabs.iter().position(|t| t.id == id))
}

/// Answers a Scintilla message sent to view `view` (0 main, 1 second).
///
/// # Safety
/// The pointers in `w` and `l` are what the message expects.
pub unsafe fn sci_message(app: &mut App, view: usize, msg: u32, w: usize, l: isize) -> isize {
    if view >= 2 {
        // a Scintilla of a plugin's own: a document of its own
        let Some((tab, extra)) = app.npp.extra.get_mut(view - 2) else {
            return 0;
        };
        let data = app.npp.docs.entry(tab.id).or_default();
        data.bytes = true;
        let mut sci = sci::Sci {
            doc: &mut tab.doc,
            view: &mut tab.view,
            extra,
            data,
        };
        let mut effects = Vec::new();
        let r = sci.message(msg, w, l, &mut effects);
        for e in effects {
            match e {
                sci::Effect::Copy(text) => {
                    if let Some(ctx) = &app.npp.ctx {
                        ctx.copy_text(text);
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                sci::Effect::Paste => {
                    if let Some(text) = crate::platform::clipboard_text() {
                        sci.message(
                            msgs::SCI_ADDTEXT,
                            text.len(),
                            text.as_ptr() as isize,
                            &mut Vec::new(),
                        );
                    }
                }
                _ => {}
            }
        }
        // the plugin's window shows the text alone ([`own`])
        tab.view.popups = Default::default();
        return r;
    }
    let shown = crate::views::shown(app, view == 1);
    // the lists and call tips are the view's, not the document's
    let holder = shown.map(|i| crate::views::document_index(app, i));
    swap_popups(app, shown, holder);
    let tab_width = crate::lang_prefs::active_tab_width(app);
    let wrap = app.settings.word_wrap;
    let (fore, back) = {
        let e = &app.theme.editor;
        (colorref(e.fg), colorref(e.bg))
    };
    #[cfg(windows)]
    let replaced = place::is_replaced(app, view);
    #[cfg(not(windows))]
    let replaced = false;
    if replaced {
        if let Some(i) = holder {
            show_bytes(app, i);
        }
    }
    // the view that is on screen knows where its text is
    let drawn = shown.and_then(|i| drawn(app, i)).filter(|_| !replaced);
    let npp = &mut app.npp;
    let extra = &mut npp.views[view.min(1)];
    if let Some(d) = &drawn {
        let cell = d.area.cell * d.scale;
        extra.char_width = (cell.x.round() as i32).max(1);
        extra.line_height = (cell.y.round() as i32).max(1);
    }
    extra.drawn = drawn;
    extra.tab_width = tab_width;
    extra.wrap = wrap;
    extra.default_fore = fore;
    extra.default_back = back;
    let tab: &mut crate::app::Tab = match holder {
        // a clone's document is held by its twin
        Some(i) => &mut app.tabs[i],
        None => npp.blank.get_or_insert_with(|| blank_tab(u64::MAX)),
    };
    let data = npp.docs.entry(tab.id).or_default();
    data.bytes = replaced;
    let mut sci = sci::Sci {
        doc: &mut tab.doc,
        view: &mut tab.view,
        extra,
        data,
    };
    let mut effects = Vec::new();
    let result = sci.message(msg, w, l, &mut effects);
    swap_popups(app, shown, holder);
    if let Some(i) = shown {
        let opened = matches!(
            msg,
            msgs::SCI_AUTOCSHOW | msgs::SCI_USERLISTSHOW | msgs::SCI_CALLTIPSHOW
        );
        // a menu command opens it: the keys go to the editor again
        if opened && i == app.active {
            app.tabs[i].view.focus = true;
        }
        if app.tabs[i].view.popups.waiting() {
            settle(app, view, &mut tell);
        }
    }
    for e in effects {
        match e {
            sci::Effect::Copy(text) => {
                if let Some(ctx) = &app.npp.ctx {
                    ctx.copy_text(text);
                }
            }
            sci::Effect::Paste => {
                if let Some(ctx) = app.npp.ctx.clone() {
                    crate::editor::request_paste(&ctx);
                }
            }
            sci::Effect::Focus => {
                if let Some(i) = shown {
                    app.activate(i);
                }
            }
            sci::Effect::Command(id) => app.pending_commands.push(id),
            sci::Effect::Unsupported(m) => *app.npp.unanswered.entry(m).or_default() += 1,
        }
    }
    if let Some(ctx) = app.npp.ctx.as_ref().filter(|_| !app.npp.quiet) {
        ctx.request_repaint();
    }
    result
}

/// Where the text of tab `i` was drawn last.
fn drawn(app: &App, i: usize) -> Option<sci::Drawn> {
    let view = &app.tabs[i].view;
    let (key, layout) = view.layout.as_ref()?;
    Some(sci::Drawn {
        area: view.text_area?,
        layout: layout.clone(),
        revision: key.0,
        scale: app.npp.ctx.as_ref()?.pixels_per_point(),
    })
}

/// A plugin shows the bytes of document `i` in place of its text. Those of
/// a file in a code page are not the ones of the text in UTF-8, which is
/// all Scintilla has: the document is its bytes until the plugin is done
/// (`NPPM_ENCODESCI`). It asks for UTF-16 and byte order marks itself.
#[cfg_attr(not(windows), allow(dead_code))]
fn show_bytes(app: &mut App, i: usize) {
    use nex_core::Encoding::{Ansi, CodePage};
    let tab = &app.tabs[i];
    let raw = app.npp.docs.get(&tab.id).is_some_and(|d| d.raw.is_some());
    if raw || !matches!(tab.doc.encoding, Ansi | CodePage(_)) {
        return;
    }
    // a save on its way knows the document by its text
    crate::saving::wait_all(app);
    let tab = &mut app.tabs[i];
    let data = app.npp.docs.entry(tab.id).or_default();
    data.show_bytes(&mut tab.doc);
}

/// Tab `shown` lends its lists and call tips to `holder`, which has its
/// document, or takes them back.
fn swap_popups(app: &mut App, shown: Option<usize>, holder: Option<usize>) {
    if let (Some(a), Some(b)) = (shown, holder) {
        if a != b {
            let popups = std::mem::take(&mut app.tabs[a].view.popups);
            let other = std::mem::replace(&mut app.tabs[b].view.popups, popups);
            app.tabs[a].view.popups = other;
        }
    }
}

/// Tells the plugins `n` about view `view`.
fn tell(app: &mut App, view: usize, n: &popup::Notice) {
    #[cfg(test)]
    app.npp.told.push(n.clone());
    #[cfg(windows)]
    win::notify_popup(app, view, n);
    #[cfg(not(windows))]
    let _ = (app, view, n);
}

/// Tells the plugins what happened to the lists and call tips of view
/// `view`, and writes the entry that was chosen. `tell` may send messages
/// that change any of it.
fn settle(app: &mut App, view: usize, tell: &mut dyn FnMut(&mut App, usize, &popup::Notice)) {
    // (a plugin that answers every notice with a new list does not end)
    for _ in 0..1000 {
        let Some(i) = crate::views::shown(app, view == 1) else {
            return;
        };
        let holder = crate::views::document_index(app, i);
        let (state, doc) = crate::vim::view_and_doc(app, i, holder);
        if let Some(n) = state.popups.notices.pop_front() {
            tell(app, view, &n);
            continue;
        }
        let Some(accept) = state.popups.accept.take() else {
            return;
        };
        let Some(chosen) = popup::choose(&mut state.popups, doc, accept) else {
            continue;
        };
        tell(app, view, &chosen.notice);
        // the plugin may have closed the document
        let still = crate::views::shown(app, view == 1) == Some(i)
            && crate::views::document_index(app, i) == holder;
        if still {
            let (state, doc) = crate::vim::view_and_doc(app, i, holder);
            popup::complete(state, doc, chosen);
        }
    }
}

/// Once a frame: what the keyboard and the mouse did to the lists and
/// call tips. Those of documents no longer shown close.
fn popups_frame(app: &mut App, tell: &mut dyn FnMut(&mut App, usize, &popup::Notice)) {
    let shown = [false, true].map(|second| crate::views::shown(app, second));
    for i in 0..app.tabs.len() {
        let view = app.tabs[i].split.is_sub() as usize;
        let popups = &mut app.tabs[i].view.popups;
        if !shown.contains(&Some(i)) && (popups.list.is_some() || popups.tip.is_some()) {
            popups.cancel();
            let left = std::mem::take(popups);
            for n in left.notices {
                tell(app, view, &n);
            }
            return;
        }
    }
    for (view, i) in shown.into_iter().enumerate() {
        if i.is_some_and(|i| app.tabs[i].view.popups.waiting()) {
            settle(app, view, tell);
        }
    }
}

/// A document of no tab: the hidden second view, a plugin's own Scintilla.
pub fn blank_tab(id: u64) -> Box<crate::app::Tab> {
    Box::new(crate::app::Tab {
        id,
        doc: nex_core::Document::new(),
        view: Default::default(),
        untitled: "new 1".into(),
        pinned: false,
        colour: None,
        split: Default::default(),
    })
}

/// A colour as Windows has it: 0x00BBGGRR.
pub fn colorref(c: egui::Color32) -> u32 {
    c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16
}

/// A Windows colour (0x00BBGGRR) as egui has it.
pub fn colour_of(c: u32, alpha: u8) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(c as u8, (c >> 8) as u8, (c >> 16) as u8, alpha)
}

/// What the plugins drew on the document `data` shown in a view with
/// `extra`: indicator looks and line markers, for the editor to paint.
pub fn decor_of(
    extra: &sci::ViewExtra,
    data: Option<&sci::DocExtra>,
) -> crate::editor::PluginDecor {
    use crate::editor::{IndicatorLook, LineLook, MarginSymbol, PLUGIN_STYLE};
    let mut decor = crate::editor::PluginDecor::default();
    for (&n, i) in &extra.indicators {
        if n < 64 {
            let look = IndicatorLook::of(i.style, colour_of(i.fore, 255), i.alpha);
            decor.indicators.insert(PLUGIN_STYLE + n as u8, look);
        }
    }
    let Some(data) = data else {
        return decor;
    };
    for (&line, &mask) in &data.markers {
        let mut look = LineLook::default();
        // higher numbers are drawn over lower ones
        for m in 0..32u32 {
            if mask & (1 << m) == 0 {
                continue;
            }
            let def = extra.markers.get(&m).cloned().unwrap_or_default();
            let alpha = def.alpha.min(255) as u8;
            match def.symbol {
                msgs::SC_MARK_BACKGROUND => look.background = Some(colour_of(def.back, alpha)),
                msgs::SC_MARK_UNDERLINE => look.underline = Some(colour_of(def.back, 255)),
                msgs::SC_MARK_EMPTY | msgs::SC_MARK_AVAILABLE => {}
                shape => {
                    look.symbol = Some(MarginSymbol {
                        shape,
                        fore: colour_of(def.fore, 255),
                        back: colour_of(def.back, 255),
                    });
                    look.image = def.image.as_ref().map(|img| {
                        let key = img.key();
                        decor.images.entry(key).or_insert_with(|| img.clone());
                        key
                    });
                }
            }
        }
        if look != LineLook::default() {
            decor.lines.insert(line, look);
        }
    }
    let value = |get: u32| extra.values.get(&(get, 0)).copied().unwrap_or(0);
    for (eol, map, visible, offset) in [
        (
            false,
            &data.annotations,
            value(msgs::SCI_ANNOTATIONGETVISIBLE),
            value(msgs::SCI_ANNOTATIONGETSTYLEOFFSET),
        ),
        (
            true,
            &data.eol_annotations,
            value(msgs::SCI_EOLANNOTATIONGETVISIBLE),
            value(msgs::SCI_EOLANNOTATIONGETSTYLEOFFSET),
        ),
    ] {
        // ANNOTATION_HIDDEN / EOLANNOTATION_HIDDEN, Scintilla's default
        if visible <= 0 {
            continue;
        }
        for (&line, a) in map {
            if a.text.is_empty() {
                continue;
            }
            let look = annotation_look(extra, a, visible as u32, offset.max(0) as u32);
            if eol {
                decor.eol_annotations.insert(line, look);
            } else {
                decor.annotations.insert(line, look);
            }
        }
    }
    decor
}

/// How annotation `a` is drawn: its rows in the colours of its styles
/// (`SCI_STYLESETFORE`/`BACK` of style + the style offset).
fn annotation_look(
    extra: &sci::ViewExtra,
    a: &sci::Annotation,
    visible: u32,
    offset: u32,
) -> crate::editor::AnnotationLook {
    let colours = |style: u32| {
        let style = style + offset;
        let fore = extra
            .style_colours
            .get(&(style, false))
            .map_or(colour_of(extra.default_fore, 255), |&c| colour_of(c, 255));
        let back = extra
            .style_colours
            .get(&(style, true))
            .map(|&c| colour_of(c, 255));
        (fore, back)
    };
    let mut rows: Vec<Vec<crate::editor::AnnotationRun>> = vec![Vec::new()];
    for (i, ch) in a.text.char_indices() {
        if ch == '\n' {
            rows.push(Vec::new());
            continue;
        }
        if ch == '\r' {
            continue;
        }
        let style = a.styles.get(i).map_or(a.style, |&s| s as u32);
        let (fore, back) = colours(style);
        let row = rows.last_mut().expect("a row");
        match row.last_mut() {
            Some(run) if run.fore == fore && run.back == back => run.text.push(ch),
            _ => row.push(crate::editor::AnnotationRun {
                text: ch.to_string(),
                fore,
                back,
            }),
        }
    }
    crate::editor::AnnotationLook {
        rows: rows.into(),
        visible,
        ..Default::default()
    }
}

/// Hands the editor what the plugins drew on the documents the two views
/// show (called before each frame).
pub fn decorate(app: &mut App) {
    for second in [false, true] {
        let Some(i) = crate::views::shown(app, second) else {
            continue;
        };
        let holder = match (app.tabs[i].split.shadow, app.tabs[i].split.twin) {
            (true, Some(twin)) => twin,
            _ => app.tabs[i].id,
        };
        let extra = &app.npp.views[second as usize];
        let data = app.npp.docs.get(&holder);
        let mut decor = decor_of(extra, data);
        if app.compare_look.modern {
            crate::compare::modernise(&mut decor, app.theme.is_dark());
        }
        crate::debugger::decorate(app, i, &mut decor);
        crate::repl::decorate(app, i, &mut decor);
        crate::test_explorer::decorate(app, i, &mut decor);
        crate::profiler::decorate(app, i, &mut decor);
        crate::http_client::decorate(app, i, &mut decor);
        crate::nexplugins::decorate(app, i, &mut decor);
        let view = &mut app.tabs[i].view;
        let empty = decor.is_empty();
        let same = match &view.plugin {
            Some(old) => **old == decor,
            None => empty,
        };
        if !same {
            view.plugin = (!empty).then(|| std::sync::Arc::new(decor));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_sizes_for_config() {
        let mut d = PluginDocking::default();
        assert_eq!(d.size_value(0), "");
        d.set_size(0, "312");
        d.set_size(3, "5000");
        assert_eq!(d.sizes, [Some(312.0), None, None, None]);
        assert_eq!(d.size_value(0), "312");
        d.floats
            .insert("Compare=NavBar|x".into(), [10, 20, 300, 400]);
        d.floats.insert("Explorer".into(), [-5, 0, 200, 600]);
        let v = d.floats_value();
        let mut back = PluginDocking::default();
        back.set_floats(&v);
        assert_eq!(back.floats.get("Explorer"), Some(&[-5, 0, 200, 600]));
        assert_eq!(
            back.floats.get("Compare NavBar x"),
            Some(&[10, 20, 300, 400])
        );
    }
}
