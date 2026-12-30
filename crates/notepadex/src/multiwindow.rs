//! Several NotepadEX windows, and tabs dragged between them.
//!
//! On the desktop every window is its own process (the same model as cloud
//! sessions, which open as `notepadex --session <id>`). The windows find each
//! other through a registry: a folder with one small file per running
//! window, holding the port its listener is on, a secret token, the
//! window's place on the screen and when it was last focused.
//!
//! A tab dragged out of its window and dropped:
//! - on another NotepadEX window moves there, unsaved changes included: to
//!   its place in the tab bar, into a view, or into a new view at an edge
//!   ([`Arrival`]). While the tab is over that window, the window shows
//!   where it would go. A window whose last tab leaves closes, so this also
//!   joins windows;
//! - anywhere else, or in the middle of its own view, opens in a new window
//!   at the drop point.
//!
//! Windows tell each other places on the screen in pixels: on screens of
//! different scales their points differ.
//!
//! The tab itself travels as JSON ([`TabPayload`]): over a localhost socket
//! to a running window, or in a file handed to a new process with
//! `--tab-file`. The web app has a single window, so there a dragged tab
//! only changes its place in the tab bar.

// The web app has one window: most of this is for the desktop.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::app::{App, Tab};
use nex_core::{Document, Encoding, Eol};
use serde_json::{json, Value};
use std::path::PathBuf;

/// A document on its way to another window.
#[derive(Debug, Clone, PartialEq)]
pub struct TabPayload {
    pub path: Option<PathBuf>,
    /// "new 1"... for a document without a file.
    pub untitled: String,
    pub text: String,
    pub encoding: Encoding,
    pub eol: Eol,
    pub dirty: bool,
    pub anchor: usize,
    pub caret: usize,
    /// The page of a tab that shows the Help Book (crate::help).
    pub help: Option<String>,
}

fn encoding_name(e: Encoding) -> String {
    match e {
        Encoding::Ansi => "ansi".into(),
        Encoding::Utf8 => "utf8".into(),
        Encoding::Utf8Bom => "utf8bom".into(),
        Encoding::Utf16BeBom => "utf16be".into(),
        Encoding::Utf16LeBom => "utf16le".into(),
        Encoding::CodePage(cp) => format!("cp{cp}"),
    }
}

fn encoding_from(name: &str) -> Encoding {
    match name {
        "ansi" => Encoding::Ansi,
        "utf8bom" => Encoding::Utf8Bom,
        "utf16be" => Encoding::Utf16BeBom,
        "utf16le" => Encoding::Utf16LeBom,
        _ => match name.strip_prefix("cp").and_then(|n| n.parse().ok()) {
            Some(cp) => Encoding::CodePage(cp),
            None => Encoding::Utf8,
        },
    }
}

fn eol_name(e: Eol) -> &'static str {
    match e {
        Eol::Windows => "crlf",
        Eol::Unix => "lf",
        Eol::Mac => "cr",
    }
}

fn eol_from(name: &str) -> Eol {
    match name {
        "crlf" => Eol::Windows,
        "cr" => Eol::Mac,
        _ => Eol::Unix,
    }
}

impl TabPayload {
    /// Tab `index`, with its document: its clone may have that.
    pub fn of(app: &App, index: usize) -> Self {
        Self::from_tab(&app.tabs[crate::views::document_index(app, index)])
    }

    pub fn from_tab(tab: &Tab) -> Self {
        let doc = &tab.doc;
        TabPayload {
            path: doc.path.clone(),
            untitled: tab.untitled.clone(),
            text: doc.text(),
            encoding: doc.encoding,
            eol: doc.eol,
            dirty: doc.is_dirty(),
            anchor: doc.sel.anchor,
            caret: doc.sel.caret,
            help: None,
        }
    }

    /// The document, with its unsaved state and caret. The undo history
    /// stays behind in the window the tab came from.
    pub fn into_document(self) -> (Document, String) {
        let mut doc = Document::from_text(&self.text);
        doc.encoding = self.encoding;
        doc.eol = self.eol;
        doc.path = self.path;
        if self.dirty {
            doc.mark_restored_unsaved();
        }
        let len = doc.len_chars();
        doc.select(self.anchor.min(len), self.caret.min(len));
        (doc, self.untitled)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "path": self.path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            "untitled": self.untitled,
            "text": self.text,
            "encoding": encoding_name(self.encoding),
            "eol": eol_name(self.eol),
            "dirty": self.dirty,
            "anchor": self.anchor,
            "caret": self.caret,
            "help": self.help,
        })
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let num = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0) as usize;
        Some(TabPayload {
            path: v.get("path").and_then(Value::as_str).map(PathBuf::from),
            untitled: v.get("untitled")?.as_str()?.to_string(),
            text: v.get("text")?.as_str()?.to_string(),
            encoding: encoding_from(v.get("encoding").and_then(Value::as_str).unwrap_or("")),
            eol: eol_from(v.get("eol").and_then(Value::as_str).unwrap_or("")),
            dirty: v.get("dirty").and_then(Value::as_bool).unwrap_or(false),
            anchor: num("anchor"),
            caret: num("caret"),
            help: v.get("help").and_then(Value::as_str).map(str::to_string),
        })
    }
}

/// What the command line asks of a window that a dragged tab opened.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Launch {
    /// `--new-window`: an extra window, which does not restore the previous
    /// session.
    pub new_window: bool,
    /// `--tab-file <path>`: a tab to open, see [`TabPayload`].
    pub tab_file: Option<PathBuf>,
    /// `--pos <x>,<y>`: where the window's top left corner goes, in points.
    pub pos: Option<[f32; 2]>,
    /// `--pos-px <x>,<y>`: the same place in pixels, which the window takes
    /// once it knows the scale of its screen.
    pub pos_px: Option<[f32; 2]>,
}

impl Launch {
    /// Takes the window options out of the command line arguments and
    /// leaves the rest (files to open, other options) in place.
    pub fn take_from(args: &mut Vec<std::ffi::OsString>) -> Launch {
        let mut out = Launch::default();
        let mut rest = Vec::new();
        let mut it = std::mem::take(args).into_iter();
        let point = |v: Option<std::ffi::OsString>| {
            let v = v?.to_str()?.to_string();
            let (x, y) = v.split_once(',')?;
            Some([x.trim().parse().ok()?, y.trim().parse().ok()?])
        };
        while let Some(a) = it.next() {
            match a.to_str() {
                Some("--new-window") => out.new_window = true,
                Some("--tab-file") => out.tab_file = it.next().map(PathBuf::from),
                Some("--pos") => out.pos = point(it.next()),
                Some("--pos-px") => out.pos_px = point(it.next()),
                _ => rest.push(a),
            }
        }
        *args = rest;
        out
    }
}

/// Reads the tab of `--tab-file` and deletes the file.
pub fn read_tab_file(path: &std::path::Path) -> Option<TabPayload> {
    let text = std::fs::read_to_string(path).ok()?;
    let _ = std::fs::remove_file(path);
    TabPayload::from_json(&serde_json::from_str(&text).ok()?)
}

/// The window has nothing but an untouched "new 1", which makes room for the
/// next document.
pub fn is_untouched(app: &App) -> bool {
    app.tabs.len() == 1
        && app.tabs[0].doc.path.is_none()
        && !app.tabs[0].doc.is_dirty()
        && app.tabs[0].doc.len_chars() == 0
        && !crate::help::shows(app, 0)
}

/// Where in a window a tab of another one is dropped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Arrival {
    /// At this place in the tab bar.
    Tab(usize),
    /// Into a view, or into a new one.
    View(crate::views::Drop),
}

/// Where a tab pulled out of the tab bar was dropped.
#[derive(Debug, Clone, Copy)]
pub struct Dropped {
    /// The pointer on the screen, in pixels.
    pub screen: egui::Pos2,
    /// Where it held the tab, from the window's top left corner, in pixels.
    pub grab: egui::Vec2,
    /// Out of the tab's own window.
    pub outside_window: bool,
    /// It opens a new window there, unless another NotepadEX window takes it.
    pub new_window: bool,
}

/// Adds a tab that came from another window. An untouched "new 1" makes
/// room for it, as for an opened file. `at` is where it goes; None puts it at
/// the end of the tab bar.
pub fn receive_tab(app: &mut App, mut payload: TabPayload, at: Option<Arrival>) {
    // The same file already open here: show it rather than open it twice.
    if let Some(path) = payload.path.clone() {
        let has = |t: &Tab| t.doc.path.as_ref() == Some(&path) && !t.split.shadow;
        let what = |p: &TabPayload| (p.text.clone(), p.encoding, p.eol);
        // (the text of a file held on demand is not in the document)
        let same = |t: &Tab| {
            t.doc.is_dirty()
                && !t.doc.is_outside()
                && what(&TabPayload::from_tab(t)) == what(&payload)
        };
        let shown = |t: &Tab| has(t) && (!payload.dirty || same(t));
        if let Some(i) = app.tabs.iter().position(shown) {
            app.activate(i);
            return;
        }
        if app.tabs.iter().any(|t| has(t) && t.doc.is_dirty()) {
            // other changes in both, and the window it came from has let it
            // go: "a (2).txt", not saved yet
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let ext = path.extension().unwrap_or_default().to_string_lossy();
            let dot = if ext.is_empty() { "" } else { "." };
            payload.untitled = (2..)
                .map(|n| format!("{stem} ({n}){dot}{ext}"))
                .find(|name| app.tabs.iter().all(|t| t.name() != *name))
                .unwrap_or_default();
            payload.path = None;
        } else {
            // ours is unchanged, the arriving one is not: ours gives way (a
            // clone has the document next, and gives way too)
            while let Some(id) = app.tabs.iter().find(|t| has(t)).map(|t| t.id) {
                app.remove_tab(id);
            }
            // (closing them put the file among the recent ones)
            crate::file_prefs::opened(app, &path);
        }
    }
    let help = payload.help.clone();
    let (doc, mut untitled) = payload.into_document();
    if is_untouched(app) {
        app.tabs.clear();
    }
    // An untitled "new 1" keeps its name unless one is taken here already.
    if doc.path.is_none() {
        let taken = |name: &str| {
            app.tabs
                .iter()
                .any(|t| t.doc.path.is_none() && t.untitled == name)
        };
        if untitled.is_empty() || taken(&untitled) {
            let mut n = 1;
            while taken(&format!("new {n}")) {
                n += 1;
            }
            untitled = format!("new {n}");
        }
    }
    app.push_tab(doc, untitled);
    if let Some(page) = help {
        crate::help::arrived(app, &page);
    }
    match at {
        Some(Arrival::Tab(index)) => {
            let index = index.min(app.tabs.len() - 1);
            let tab = app.tabs.pop().expect("just pushed");
            app.tabs.insert(index, tab);
            app.active = app.active.min(index);
            app.activate(index);
            // vertical tabs with split views: the bar is the main view's
            if crate::views::is_split(app) {
                let id = app.tabs[index].id;
                crate::views::normalize(app);
                crate::views::drop_tab(app, id, crate::views::Drop::Into(crate::views::MAIN));
            }
        }
        Some(Arrival::View(drop)) => {
            let id = app.tabs[app.active].id;
            // it is in the focused view first, as every new tab
            crate::views::normalize(app);
            crate::views::drop_tab(app, id, drop);
        }
        None => {}
    }
}

/// Where a tab at `p` goes in the tab bar `bar`, given the rectangles of its
/// tabs in order; `skip` is the tab itself when it is one of them.
pub fn insert_index(
    tb: &crate::window_prefs::TabBar,
    bar: egui::Rect,
    rects: &[egui::Rect],
    skip: Option<usize>,
    p: egui::Pos2,
) -> usize {
    rects
        .iter()
        .enumerate()
        .filter(|(i, r)| {
            Some(*i) != skip
                && if tb.vertical {
                    r.center().y < p.y
                } else if tb.multi_line {
                    // rows above the pointer's, then along its row
                    let y = p.y.clamp(bar.top(), bar.bottom() - 1.0);
                    r.bottom() <= y || (r.top() <= y && r.center().x < p.x)
                } else {
                    r.center().x < p.x
                }
        })
        .count()
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::*;

#[cfg(target_arch = "wasm32")]
pub use web::*;

#[cfg(target_arch = "wasm32")]
mod web {
    use crate::app::App;

    /// The web app has one window.
    pub const MULTI_WINDOW: bool = false;

    #[derive(Default)]
    pub struct Windows;

    impl Windows {
        pub fn start(_ctx: &egui::Context) -> Self {
            Windows
        }
    }

    pub fn poll(_app: &mut App, _ctx: &egui::Context) {}

    pub fn over_another(
        _app: &mut App,
        _ctx: &egui::Context,
        _screen: egui::Pos2,
        _outside_window: bool,
        _tell: bool,
    ) -> bool {
        false
    }

    pub fn drop_outside(_app: &mut App, _ctx: &egui::Context, _id: u64, _place: super::Dropped) {}

    pub fn to_new_window(_app: &mut App, _ctx: &egui::Context, _index: usize, _keep: bool) {}

    pub fn open_folder(_app: &mut App, _ctx: &egui::Context, _dir: &std::path::Path) {}
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::{receive_tab, Dropped, TabPayload};
    use crate::app::App;
    use egui::{pos2, vec2, Pos2, Rect, ViewportCommand};
    use serde_json::{json, Value};
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{channel, Receiver};
    use std::time::{Duration, Instant};

    /// How often a window hears that a tab is over it, and how long it shows
    /// where the tab would go after it last heard.
    const HOVER_EVERY: Duration = Duration::from_millis(60);
    const HOVER_LASTS: Duration = Duration::from_millis(400);

    /// The desktop program can have several windows.
    pub const MULTI_WINDOW: bool = true;

    /// The folder where running windows register, one file per process.
    pub fn registry_dir() -> PathBuf {
        let base = if cfg!(windows) {
            std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join("NotepadEX")
        } else if let Some(run) = std::env::var_os("XDG_RUNTIME_DIR") {
            PathBuf::from(run).join("notepadex")
        } else if let Some(home) = std::env::var_os("HOME") {
            PathBuf::from(home).join(".cache").join("notepadex")
        } else {
            std::env::temp_dir().join("notepadex")
        };
        base.join("windows")
    }

    /// One running window, as its registry file describes it.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Entry {
        pub pid: u32,
        pub port: u16,
        pub token: String,
        /// The window on the screen, in pixels; None where the system does
        /// not say (Wayland).
        pub rect: Option<Rect>,
        /// View > Always on Top.
        pub on_top: bool,
        /// Milliseconds since 1970 at which the window was last focused.
        pub focused_at: u64,
    }

    impl Entry {
        fn to_text(&self) -> String {
            let rect = match self.rect {
                Some(r) => format!("{} {} {} {}", r.min.x, r.min.y, r.max.x, r.max.y),
                None => "-".into(),
            };
            format!(
                "notepadex-window 2\n{}\n{}\n{}\n{}\n{}\n",
                self.port, self.token, rect, self.focused_at, self.on_top
            )
        }

        fn parse(pid: u32, text: &str) -> Option<Entry> {
            let mut lines = text.lines();
            if lines.next()? != "notepadex-window 2" {
                return None;
            }
            let port = lines.next()?.trim().parse().ok()?;
            let token = lines.next()?.trim().to_string();
            let rect_line = lines.next()?;
            let n: Vec<f32> = rect_line
                .split_whitespace()
                .filter_map(|s| s.parse().ok())
                .collect();
            let rect =
                (n.len() == 4).then(|| Rect::from_min_max(pos2(n[0], n[1]), pos2(n[2], n[3])));
            let focused_at = lines.next()?.trim().parse().ok()?;
            let on_top = lines.next()?.trim() == "true";
            Some(Entry {
                pid,
                port,
                token,
                rect,
                on_top,
                focused_at,
            })
        }
    }

    fn now_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    fn random_token() -> String {
        let mut bytes = [0u8; 16];
        if getrandom::fill(&mut bytes).is_err() {
            // still unguessable enough for a local, short-lived socket
            let t = now_ms() ^ ((std::process::id() as u64) << 32);
            bytes[..8].copy_from_slice(&t.to_le_bytes());
        }
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Every other window in the registry. Files of windows that are gone
    /// are removed on the way.
    pub fn others(dir: &Path) -> Vec<Entry> {
        let me = std::process::id();
        let mut out = Vec::new();
        let Ok(read) = std::fs::read_dir(dir) else {
            return out;
        };
        for f in read.flatten() {
            let name = f.file_name();
            let Some(pid) = name
                .to_str()
                .and_then(|n| n.strip_suffix(".window"))
                .and_then(|n| n.parse::<u32>().ok())
            else {
                continue;
            };
            if pid == me {
                continue;
            }
            let Some(entry) = std::fs::read_to_string(f.path())
                .ok()
                .and_then(|t| Entry::parse(pid, &t))
            else {
                continue;
            };
            out.push(entry);
        }
        out
    }

    /// Removes the registry files of windows that no longer listen.
    fn prune(dir: &Path) {
        for e in others(dir) {
            let addr = (std::net::Ipv4Addr::LOCALHOST, e.port).into();
            if TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_err() {
                let _ = std::fs::remove_file(dir.join(format!("{}.window", e.pid)));
            }
        }
    }

    /// The window under a point of the screen; the one focused last when
    /// windows overlap there.
    pub fn window_at(entries: &[Entry], screen: Pos2) -> Option<&Entry> {
        entries
            .iter()
            .filter(|e| e.rect.is_some_and(|r| r.contains(screen)))
            .max_by_key(|e| e.focused_at)
    }

    /// The process whose window shows at a point of the screen. None where
    /// the system does not say.
    #[cfg(windows)]
    fn process_at(screen: Pos2) -> Option<u32> {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowThreadProcessId, WindowFromPoint,
        };
        let point = POINT {
            x: screen.x.round() as i32,
            y: screen.y.round() as i32,
        };
        let mut pid = 0;
        // SAFETY: both calls only read; `pid` outlives the second.
        unsafe {
            let window = WindowFromPoint(point);
            if !window.is_null() {
                GetWindowThreadProcessId(window, &mut pid);
            }
        }
        Some(pid)
    }

    #[cfg(not(windows))]
    fn process_at(_screen: Pos2) -> Option<u32> {
        None
    }

    /// The other NotepadEX window that shows at a point of the screen. Over
    /// the tab's own window, which was just clicked and is in front, that is
    /// only one that is always on top.
    fn target_at(app: &App, screen: Pos2, outside_window: bool) -> Option<Entry> {
        let mut entries = others(&app.windows.dir);
        if let Some(pid) = process_at(screen) {
            return entries.into_iter().find(|e| e.pid == pid);
        }
        entries.retain(|e| outside_window || (e.on_top && !app.modes.always_on_top));
        window_at(&entries, screen).cloned()
    }

    /// Whether a dragged tab is over another NotepadEX window; with `tell`,
    /// that window shows where the tab would go.
    pub fn over_another(
        app: &mut App,
        _ctx: &egui::Context,
        screen: Pos2,
        outside_window: bool,
        tell: bool,
    ) -> bool {
        let Some(target) = target_at(app, screen, outside_window) else {
            return false;
        };
        let due = app
            .windows
            .told
            .is_none_or(|(pid, at)| pid != target.pid || at.elapsed() >= HOVER_EVERY);
        if tell && due {
            app.windows.told = Some((target.pid, Instant::now()));
            // a window that is busy must not hold up the drag
            std::thread::spawn(move || {
                send(
                    &target,
                    json!({"kind": "hover", "screen": [screen.x, screen.y]}),
                )
            });
        }
        true
    }

    /// Something another window sent.
    enum Incoming {
        /// A tab is dragged over this window, at this point of the screen.
        Hover(Pos2),
        Tab {
            payload: TabPayload,
            /// Where on the screen it was dropped.
            screen: Option<Pos2>,
        },
        /// File > Lock NotepadEX in another window.
        Lock,
        /// Another window was unlocked, and proves it with this.
        Unlock(String),
    }

    /// This window in the registry, and its listener.
    pub struct Windows {
        dir: PathBuf,
        entry: Option<Entry>,
        incoming: Option<Receiver<Incoming>>,
        /// The registry file says what `entry` says.
        written: bool,
        /// New windows opened so far, to place each a little further.
        spawned: u32,
        focused_before: bool,
        /// Where this window goes once it is open (`--pos-px`).
        pub place: Option<[f32; 2]>,
        /// The window last told of a tab over it, and when.
        told: Option<(u32, Instant)>,
        /// The tab of another window that is over this one.
        hover: Option<(Pos2, Instant)>,
    }

    impl Windows {
        /// Registers this window and starts listening for tabs.
        pub fn start(ctx: &egui::Context) -> Self {
            let dir = registry_dir();
            let mut w = Windows {
                dir,
                entry: None,
                incoming: None,
                written: false,
                spawned: 0,
                focused_before: false,
                place: None,
                told: None,
                hover: None,
            };
            if std::env::var_os("NOTEPADEX_SCREENSHOT").is_some() {
                return w; // development screenshots stay out of the registry
            }
            let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)) else {
                return w;
            };
            let Ok(port) = listener.local_addr().map(|a| a.port()) else {
                return w;
            };
            let token = random_token();
            let (tx, rx) = channel();
            let ctx = ctx.clone();
            let expected = token.clone();
            std::thread::Builder::new()
                .name("notepadex-windows".into())
                .spawn(move || {
                    for stream in listener.incoming().flatten() {
                        if let Some(msg) = read_message(stream, &expected) {
                            if tx.send(msg).is_err() {
                                return;
                            }
                            ctx.request_repaint();
                        }
                    }
                })
                .ok();
            // windows that ended without tidying up (killed, crashed)
            let dir = w.dir.clone();
            std::thread::spawn(move || prune(&dir));
            w.entry = Some(Entry {
                pid: std::process::id(),
                port,
                token,
                rect: None,
                on_top: false,
                focused_at: now_ms(),
            });
            w.incoming = Some(rx);
            w
        }

        /// The window closes: no other one hands it a tab any more.
        pub fn leave(&mut self) {
            if self.entry.take().is_some() {
                let _ = std::fs::remove_file(self.file());
            }
            self.incoming = None;
        }

        /// The folder all windows share.
        pub fn dir(&self) -> &Path {
            &self.dir
        }

        fn file(&self) -> PathBuf {
            self.dir.join(format!("{}.window", std::process::id()))
        }

        fn write(&mut self) {
            let Some(entry) = &self.entry else { return };
            let _ = std::fs::create_dir_all(&self.dir);
            let tmp = self.dir.join(format!("{}.tmp", std::process::id()));
            if std::fs::write(&tmp, entry.to_text()).is_ok()
                && std::fs::rename(&tmp, self.file()).is_ok()
            {
                self.written = true;
            }
        }

        /// Keeps the registry file up to date with the window's place and
        /// focus.
        fn track(&mut self, ctx: &egui::Context, on_top: bool) {
            let Some(entry) = &mut self.entry else { return };
            let (rect, focused) = ctx.input(|i| {
                let v = i.viewport();
                (v.outer_rect.or(v.inner_rect), v.focused.unwrap_or(false))
            });
            let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
            let ppp = ctx.pixels_per_point();
            let rect = rect.filter(|_| !minimized).map(|r| r * ppp);
            if on_top != entry.on_top {
                entry.on_top = on_top;
                self.written = false;
            }
            if rect != entry.rect {
                entry.rect = rect;
                self.written = false;
            }
            if focused && !self.focused_before {
                entry.focused_at = now_ms();
                self.written = false;
            }
            self.focused_before = focused;
            if !self.written {
                self.write();
            }
        }
    }

    impl Drop for Windows {
        fn drop(&mut self) {
            if self.entry.is_some() {
                let _ = std::fs::remove_file(self.file());
            }
        }
    }

    fn read_message(stream: TcpStream, token: &str) -> Option<Incoming> {
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        let mut reader = BufReader::new(stream.try_clone().ok()?);
        let mut line = String::new();
        // a document can be large; the line is the whole message
        reader.read_line(&mut line).ok()?;
        let v: Value = serde_json::from_str(&line).ok()?;
        if v.get("token").and_then(Value::as_str) != Some(token) {
            return None;
        }
        let screen = v.get("screen").and_then(Value::as_array).and_then(|a| {
            Some(pos2(
                a.first()?.as_f64()? as f32,
                a.get(1)?.as_f64()? as f32,
            ))
        });
        let msg = match v.get("kind").and_then(Value::as_str)? {
            "tab" => Incoming::Tab {
                payload: TabPayload::from_json(v.get("tab")?)?,
                screen,
            },
            "hover" => Incoming::Hover(screen?),
            "lock" => Incoming::Lock,
            // (an earlier version sends no keys: this window stays locked)
            "unlock" => Incoming::Unlock(v["keys"].as_str().unwrap_or_default().to_owned()),
            _ => return None,
        };
        // the sender lets go of the tab only once it is here
        let mut stream = stream;
        stream.write_all(b"ok\n").ok()?;
        Some(msg)
    }

    /// Sends a message to another window; true once it confirmed.
    fn send(entry: &Entry, mut msg: Value) -> bool {
        msg["token"] = json!(entry.token);
        let Ok(mut stream) = TcpStream::connect_timeout(
            &(std::net::Ipv4Addr::LOCALHOST, entry.port).into(),
            Duration::from_millis(500),
        ) else {
            return false;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut line = msg.to_string();
        line.push('\n');
        if stream.write_all(line.as_bytes()).is_err() {
            return false;
        }
        let mut answer = String::new();
        BufReader::new(stream).read_line(&mut answer).is_ok() && answer.trim() == "ok"
    }

    /// Sends all other windows a message, made for each from its token.
    /// Does not wait for them.
    pub fn tell_others(app: &App, message: impl Fn(&str) -> Value + Send + 'static) {
        let dir = app.windows.dir.clone();
        crate::workers::run(move || {
            for entry in others(&dir) {
                send(&entry, message(&entry.token));
            }
        });
    }

    /// Called once per frame: takes in tabs sent by other windows and keeps
    /// the registry up to date.
    pub fn poll(app: &mut App, ctx: &egui::Context) {
        app.windows.track(ctx, app.modes.always_on_top);
        if let Some([x, y]) = app.windows.place.take() {
            let pos = pos2(x, y) / ctx.pixels_per_point();
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
        }
        let Some(rx) = &app.windows.incoming else {
            return;
        };
        let msgs: Vec<Incoming> = rx.try_iter().collect();
        for msg in msgs {
            match msg {
                Incoming::Lock => crate::away::lock_asked(app, ctx),
                Incoming::Unlock(keys) => {
                    let token = app.windows.entry.as_ref().map(|e| e.token.clone());
                    crate::away::unlock_asked(app, ctx, &keys, &token.unwrap_or_default());
                }
                Incoming::Hover(screen) => app.windows.hover = Some((screen, Instant::now())),
                Incoming::Tab { payload, screen } => {
                    app.windows.hover = None;
                    let at = screen
                        .and_then(|s| app.arrival(in_window(ctx, s)?))
                        .map(|(at, _)| at);
                    let name = payload
                        .path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| payload.untitled.clone());
                    receive_tab(app, payload, at);
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                    app.notify(ctx, format!("Moved \"{name}\" here from another window"));
                }
            }
        }
        show_hover(app, ctx);
    }

    /// A point of the screen, in pixels, in this window's coordinates.
    fn in_window(ctx: &egui::Context, screen: Pos2) -> Option<Pos2> {
        let origin = ctx.input(|i| {
            let v = i.viewport();
            v.inner_rect.or(v.outer_rect)
        })?;
        Some((screen / ctx.pixels_per_point() - origin.min).to_pos2())
    }

    /// Shows where the tab of another window goes if it is dropped now.
    fn show_hover(app: &mut App, ctx: &egui::Context) {
        if app.is_locked() {
            app.windows.hover = None;
        }
        let Some((screen, at)) = app.windows.hover else {
            return;
        };
        let Some(left) = HOVER_LASTS.checked_sub(at.elapsed()) else {
            app.windows.hover = None;
            return;
        };
        // anywhere else in the window it goes to the end of the tab bar
        let rect = in_window(ctx, screen)
            .and_then(|p| app.arrival(p))
            .map_or(app.views.area, |(_, rect)| rect);
        app.paint_drop(ctx, rect);
        ctx.request_repaint_after(left);
    }

    /// Removes a tab that now lives in another window. The last tab takes
    /// its window with it.
    fn let_go(app: &mut App, ctx: &egui::Context, id: u64) {
        if app.tabs.len() <= 1 {
            app.tabs.clear();
            app.close_window_now(ctx);
        } else {
            app.remove_tab(id);
        }
    }

    /// A tab was pulled out of the tab bar and dropped at `place`.
    pub fn drop_outside(app: &mut App, ctx: &egui::Context, id: u64, place: Dropped) {
        let Dropped {
            screen,
            grab,
            outside_window,
            new_window,
        } = place;
        let target = target_at(app, screen, outside_window);
        if target.is_none() && !new_window {
            return;
        }
        let Some(index) = app.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        if stays(app, ctx, index) {
            return;
        }
        // the other window reads and writes the file from now on
        crate::saving::wait_all(app);
        let mut payload = TabPayload::of(app, index);
        payload.help = crate::help::page_of(app, index);
        // onto another NotepadEX window?
        if let Some(target) = &target {
            let msg = json!({
                "kind": "tab",
                "tab": payload.to_json(),
                "screen": [screen.x, screen.y],
            });
            if send(target, msg) {
                let_go(app, ctx, id);
                return;
            }
            // that window is gone; its file is stale
            let _ = std::fs::remove_file(app.windows.dir.join(format!("{}.window", target.pid)));
        }
        if !new_window {
            return;
        }
        let pos = (screen - grab) / ctx.pixels_per_point();
        // a window's only tab: the window itself moves there
        if app.tabs.len() == 1 {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
            return;
        }
        if spawn(app, &payload, Some(pos), ctx) {
            let_go(app, ctx, id);
        }
    }

    /// A password-protected document stays in its window: the tab would
    /// travel to the other one as plain text (crate::encryption).
    fn stays(app: &mut App, ctx: &egui::Context, index: usize) -> bool {
        let d = crate::views::document_index(app, index);
        if app.tabs[d].doc.is_outside() {
            app.notify(ctx, "A huge file cannot move to another window");
            return true;
        }
        if !app.tabs[d].doc.is_encrypted() {
            return false;
        }
        app.notify(
            ctx,
            "A password-protected document cannot move to another window",
        );
        true
    }

    /// Tab menu "Move to New Instance" (`keep` false) and "Open in New
    /// Instance" (`keep` true).
    pub fn to_new_window(app: &mut App, ctx: &egui::Context, index: usize, keep: bool) {
        if index >= app.tabs.len() || stays(app, ctx, index) {
            return;
        }
        crate::saving::wait_all(app);
        let id = app.tabs[index].id;
        let mut payload = TabPayload::of(app, index);
        payload.help = crate::help::page_of(app, index);
        if keep {
            // a second copy of a file: from the disk, as Notepad++ does
            let there = |p: &PathBuf| crate::drives::answers(p);
            if let Some(path) = payload.path.clone().filter(there) {
                if let Ok(doc) = nex_core::Document::load(&path) {
                    payload.text = doc.text();
                    payload.encoding = doc.encoding;
                    payload.eol = doc.eol;
                    payload.dirty = false;
                }
            }
        }
        let pos = cascade(app, ctx);
        if spawn(app, &payload, pos, ctx) && !keep {
            let_go(app, ctx, id);
        }
    }

    /// The place of the next new window: a little further than the last.
    fn cascade(app: &mut App, ctx: &egui::Context) -> Option<Pos2> {
        app.windows.spawned += 1;
        let step = 30.0 * app.windows.spawned as f32;
        ctx.input(|i| i.viewport().outer_rect)
            .map(|r| r.min + vec2(step, step))
    }

    /// Opens `dir` in a new window, as the only folder of its Folder as
    /// Workspace. This window stays as it is.
    pub fn open_folder(app: &mut App, ctx: &egui::Context, dir: &std::path::Path) {
        if crate::drives::refuses(app, dir) {
            return;
        }
        if !nex_core::fs::is_dir(dir) {
            app.notify(ctx, format!("\"{}\" doesn't exist anymore", dir.display()));
            return;
        }
        let pos = cascade(app, ctx);
        if let Err(e) = start(&[dir.as_os_str()], pos, ctx) {
            cannot_open(app, e);
        }
    }

    /// Starts NotepadEX with a new window that opens `what`, at `pos` (in
    /// points of this window).
    fn start(
        what: &[&std::ffi::OsStr],
        pos: Option<Pos2>,
        ctx: &egui::Context,
    ) -> std::io::Result<()> {
        let exe = crate::appimage::program()?;
        let shown: Vec<_> = what.iter().map(|a| a.to_string_lossy()).collect();
        if crate::outside::kept_in("new window", &shown.join(" ")) {
            return Ok(());
        }
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--new-window").args(what);
        if let Some(p) = pos {
            // (it opens before the interface is zoomed)
            let at = p * ctx.zoom_factor();
            cmd.arg("--pos")
                .arg(format!("{},{}", at.x.round(), at.y.round()));
            let px = p * ctx.pixels_per_point();
            cmd.arg("--pos-px")
                .arg(format!("{},{}", px.x.round(), px.y.round()));
        }
        crate::vault::start_window(&mut cmd).map(crate::platform::let_go)
    }

    fn cannot_open(app: &mut App, e: std::io::Error) {
        app.dialogs.message(
            "New window",
            format!("Cannot open a new NotepadEX window.\n{e}"),
        );
    }

    /// Starts a new window with one tab, at `pos` (in points of this window).
    fn spawn(app: &mut App, payload: &TabPayload, pos: Option<Pos2>, ctx: &egui::Context) -> bool {
        let dir = &app.windows.dir;
        let _ = std::fs::create_dir_all(dir);
        let file = dir.join(format!(
            "tab-{}-{}.json",
            std::process::id(),
            random_token()
        ));
        let result = std::fs::write(&file, payload.to_json().to_string())
            .and_then(|_| start(&["--tab-file".as_ref(), file.as_os_str()], pos, ctx));
        match result {
            Ok(_) => true,
            Err(e) => {
                let _ = std::fs::remove_file(&file);
                cannot_open(app, e);
                false
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn registry_entry_round_trip() {
            let e = Entry {
                pid: 42,
                port: 51234,
                token: "abc".into(),
                rect: Some(Rect::from_min_max(pos2(10.0, 20.0), pos2(810.0, 620.0))),
                on_top: true,
                focused_at: 99,
            };
            assert_eq!(Entry::parse(42, &e.to_text()), Some(e.clone()));
            let none = Entry { rect: None, ..e };
            assert_eq!(Entry::parse(42, &none.to_text()), Some(none));
            assert_eq!(Entry::parse(1, "garbage"), None);
        }

        #[test]
        fn picks_the_window_focused_last() {
            let at = |x: f32, focused_at| Entry {
                pid: 1,
                port: 1,
                token: String::new(),
                rect: Some(Rect::from_min_size(pos2(x, 0.0), vec2(500.0, 500.0))),
                on_top: false,
                focused_at,
            };
            let list = vec![at(0.0, 5), at(100.0, 9), at(1000.0, 20)];
            assert_eq!(window_at(&list, pos2(200.0, 10.0)).unwrap().focused_at, 9);
            assert_eq!(window_at(&list, pos2(50.0, 10.0)).unwrap().focused_at, 5);
            assert!(window_at(&list, pos2(700.0, 10.0)).is_none());
        }

        #[test]
        fn a_tab_travels_between_windows() {
            let (tx, rx) = channel();
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            std::thread::spawn(move || {
                for s in listener.incoming().flatten() {
                    tx.send(read_message(s, "secret").is_some()).unwrap();
                }
            });
            let payload = TabPayload {
                path: None,
                untitled: "new 3".into(),
                text: "hello\nworld".into(),
                encoding: nex_core::Encoding::Utf8,
                eol: nex_core::Eol::Unix,
                dirty: true,
                anchor: 2,
                caret: 4,
                help: None,
            };
            let entry = |token: &str| Entry {
                pid: 1,
                port,
                token: token.into(),
                rect: None,
                on_top: false,
                focused_at: 0,
            };
            let msg = json!({"kind": "tab", "tab": payload.to_json()});
            assert!(!send(&entry("wrong"), msg.clone()));
            assert!(!rx.recv().unwrap());
            assert!(send(&entry("secret"), msg));
            assert!(rx.recv().unwrap());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_round_trip_keeps_unsaved_state() {
        let p = TabPayload {
            path: Some(PathBuf::from("/tmp/a.txt")),
            untitled: String::new(),
            text: "one\r\ntwo".into(),
            encoding: Encoding::Utf16LeBom,
            eol: Eol::Windows,
            dirty: true,
            anchor: 1,
            caret: 3,
            help: Some("code/git".into()),
        };
        let back = TabPayload::from_json(&p.to_json()).unwrap();
        assert_eq!(back, p);
        let (doc, _) = back.into_document();
        assert!(doc.is_dirty());
        assert_eq!(doc.encoding, Encoding::Utf16LeBom);
        assert_eq!((doc.sel.anchor, doc.sel.caret), (1, 3));
        assert_eq!(doc.text(), "one\r\ntwo");
    }

    #[test]
    fn launch_options_are_taken_out() {
        let mut args: Vec<std::ffi::OsString> = [
            "a.txt",
            "--new-window",
            "--pos",
            "10,-20",
            "--pos-px",
            "15,-30",
            "--tab-file",
            "t.json",
            "b.txt",
        ]
        .iter()
        .map(Into::into)
        .collect();
        let l = Launch::take_from(&mut args);
        assert!(l.new_window);
        assert_eq!(l.pos, Some([10.0, -20.0]));
        assert_eq!(l.pos_px, Some([15.0, -30.0]));
        assert_eq!(l.tab_file, Some(PathBuf::from("t.json")));
        assert_eq!(
            args,
            vec![std::ffi::OsString::from("a.txt"), "b.txt".into()]
        );
    }

    #[test]
    fn drop_index() {
        let r = |x: f32| egui::Rect::from_min_size(egui::pos2(x, 0.0), egui::vec2(100.0, 20.0));
        let rects = [r(0.0), r(100.0), r(200.0)];
        let bar = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(500.0, 20.0));
        let tb = crate::window_prefs::TabBar::default();
        let at = |skip, x| insert_index(&tb, bar, &rects, skip, egui::pos2(x, 10.0));
        assert_eq!(at(None, 10.0), 0);
        assert_eq!(at(None, 60.0), 1);
        assert_eq!(at(None, 260.0), 3);
        // the last of them, itself: it stays the last
        assert_eq!(at(Some(2), 260.0), 2);
    }
}
