//! The desktop side: native dialogs and the file system.

use crate::app::App;
use nex_session::instance::Listener;
use nex_session::store::Store;
use std::path::PathBuf;

/// True in the web app.
pub const IS_WEB: bool = false;

/// File > Open: asks for files and opens them.
pub fn open_dialog(app: &mut App) {
    let mut dlg = rfd::FileDialog::new().set_title("Open");
    if let Some(dir) = app.tab().doc.path.as_ref().and_then(|p| p.parent()) {
        dlg = dlg.set_directory(dir);
    }
    for path in dlg.pick_files().unwrap_or_default() {
        app.open_path(&path);
    }
}

/// File > Print: writes the print page to a temporary file and opens it
/// in the default browser, which shows its print dialog.
pub fn print_page(name: &str, html: &str) -> std::io::Result<()> {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = std::env::temp_dir().join(format!("notepadex-print-{safe}.html"));
    std::fs::write(&path, html)?;
    let mut command = if cfg!(target_os = "windows") {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    command.arg(&path).spawn().map(|_| ())
}

/// File > Open Folder as Workspace: asks for a folder.
pub fn pick_folder() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Open Folder as Workspace")
        .pick_folder()
}

/// Opens the files that were dropped onto the window.
pub fn open_dropped(app: &mut App, _ctx: &egui::Context, files: Vec<egui::DroppedFileHandle>) {
    for file in files {
        app.open_path(file.path());
    }
}

/// Saves a document, asking for a file name when it has none or when `ask`
/// is set. Returns false when the user cancelled or it failed.
pub fn save_tab(app: &mut App, index: usize, ask: bool) -> bool {
    let tab = &mut app.tabs[index];
    let result = if tab.doc.path.is_none() || ask {
        let mut dlg = rfd::FileDialog::new()
            .set_title("Save As")
            .set_file_name(tab.name());
        if let Some(dir) = tab.doc.path.as_ref().and_then(|p| p.parent()) {
            dlg = dlg.set_directory(dir);
        }
        match dlg.save_file() {
            Some(path) => tab.doc.save_as(&path),
            None => return false,
        }
    } else {
        tab.doc.save()
    };
    match result {
        Ok(()) => true,
        Err(e) => {
            let name = app.tabs[index].full_name();
            app.dialogs
                .message("Save failed", format!("Cannot save file \"{name}\".\n{e}"));
            false
        }
    }
}

/// File > Save a Copy As.
pub fn save_copy(app: &mut App) {
    let name = app.tab().name();
    if let Some(path) = rfd::FileDialog::new()
        .set_title("Save a Copy As")
        .set_file_name(name)
        .save_file()
    {
        if let Err(e) = app.tab().doc.write_to(&path) {
            app.dialogs.message("Save failed", e.to_string());
        }
    }
}

/// Seconds since 1970-01-01 in local time.
pub fn clock_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + utc_offset_secs()
}

/// How this process was started (see `main.rs`).
#[derive(Default, Clone, Debug)]
pub struct Launch {
    /// Files of the command line, absolute.
    pub files: Vec<PathBuf>,
    /// `--session <id>`: show this stored session.
    pub session: Option<String>,
    /// `--new-window`: an empty window with a session of its own.
    pub new_window: bool,
    /// `-multiInst`: no hand-over to a running NotepadEX.
    pub multi_inst: bool,
    /// `-nosession`: do not read or write the session.
    pub no_session: bool,
}

impl Launch {
    /// Reads the command line: Notepad++'s `-multiInst` and `-nosession`,
    /// NotepadEX's `--session <id>` and `--new-window`; other options are
    /// left for their owners and the rest are files.
    pub fn parse(args: impl IntoIterator<Item = std::ffi::OsString>) -> Launch {
        let mut launch = Launch::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("-multiInst") => launch.multi_inst = true,
                Some("-nosession") => launch.no_session = true,
                Some("--new-window") => launch.new_window = true,
                Some("--session") => {
                    launch.session = args.next().and_then(|a| a.into_string().ok())
                }
                // options of other features that take a value
                Some("--tab-file" | "--pos") => {
                    args.next();
                }
                Some(a) if a.starts_with('-') && a.len() > 1 => {}
                _ => launch
                    .files
                    .push(nex_session::instance::absolute(std::path::Path::new(&arg))),
            }
        }
        launch
    }

    /// A plain launch: it continues the previous session, opens the other
    /// windows of the last run and hands its files to a running NotepadEX.
    pub fn is_plain(&self) -> bool {
        self.session.is_none() && !self.new_window && !self.no_session
    }

    /// Hands the files to the running NotepadEX. True when it took them:
    /// then this process has nothing more to do.
    pub fn hand_over(&self) -> bool {
        if self.multi_inst || self.new_window || self.session.is_some() {
            return false;
        }
        let Some(dir) = nex_session::store::config_dir() else {
            return false;
        };
        let files = self.files.iter().map(|f| f.display().to_string()).collect();
        nex_session::instance::hand_over(&dir, &nex_session::instance::Request { files })
    }
}

/// The desktop side of the session: the stored sessions, the lock on this
/// window's one, and the hand-over listener.
#[derive(Default)]
pub struct SessionHost {
    store: Option<Store>,
    claim: Option<nex_session::store::Claim>,
    listener: Option<Listener>,
    /// Try to become the listener; off with `-multiInst`.
    listen: bool,
    next_listen_try: f64,
}

impl SessionHost {
    pub fn save(&self, session: &nex_session::Session) -> bool {
        match (&self.store, &self.claim) {
            (Some(store), Some(claim)) if claim.id == session.id => store.save(session).is_ok(),
            _ => false,
        }
    }
}

fn start_listener(app: &mut App, ctx: &egui::Context) {
    let Some(dir) = nex_session::store::config_dir() else {
        return;
    };
    let ctx = ctx.clone();
    app.session.desktop.listener = Listener::try_start(&dir, move || ctx.request_repaint());
}

/// Called once when the program starts, before the command line files are
/// opened: brings back the session of this window and the other windows of
/// the last run.
pub fn startup(app: &mut App, ctx: &egui::Context, launch: &Launch) {
    app.session.desktop.listen = !launch.multi_inst;
    if launch.no_session {
        app.session.persist = false;
    } else if let Some(store) = Store::open_default() {
        let wanted = match &launch.session {
            Some(id) => store.load(id).or_else(|| {
                nex_session::is_valid_id(id).then(|| nex_session::Session::new(id.clone()))
            }),
            None if launch.new_window => None,
            None => store.previous(),
        };
        match wanted.and_then(|s| store.claim(&s.id).map(|c| (s, c))) {
            Some((session, claim)) => {
                crate::session::apply(app, &session);
                app.session.id = session.id.clone();
                app.session.desktop.claim = Some(claim);
            }
            None => {
                let id = crate::session::new_id();
                app.session.desktop.claim = store.claim(&id);
                app.session.id = id;
            }
        }
        if launch.is_plain() {
            for other in store.others_to_reopen(&app.session.id) {
                reopen(&other.id);
            }
        }
        app.session.desktop.store = Some(store);
    }
    if app.session.desktop.listen {
        start_listener(app, ctx);
    }
}

/// Opens a stored session in a window of its own.
pub fn reopen(id: &str) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe)
            .arg("--session")
            .arg(id)
            .spawn();
    }
}

/// Called once per frame: opens what other launches handed over and keeps
/// the session stored.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    let requests = app
        .session
        .desktop
        .listener
        .as_ref()
        .map(|l| l.take())
        .unwrap_or_default();
    for request in requests {
        for file in &request.files {
            app.open_path(std::path::Path::new(file));
        }
        // Bring the window to the front, as Notepad++ does.
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }
    // The window that listened quit: this one takes over.
    let host = &mut app.session.desktop;
    if host.listen && host.listener.is_none() {
        let now = ctx.input(|i| i.time);
        if now >= host.next_listen_try {
            host.next_listen_try = now + 2.0;
            start_listener(app, ctx);
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(2));
    }
    crate::session::autosave(app, ctx);
}

/// The window is closing. Returns true when it may close without asking
/// about unsaved documents, because the session keeps them: the last
/// window comes back at the next launch with all of them. A window closed
/// while others stay open leaves the session (it is kept, closed, for the
/// session list), so its unsaved documents are asked about as usual.
pub fn closing(app: &mut App, asked: bool) -> bool {
    if !app.session.persist {
        return false;
    }
    let others = match &app.session.desktop.store {
        Some(store) => store.other_window_running(&app.session.id),
        None => return false,
    };
    if !others {
        return crate::session::write(app, true);
    }
    if !asked && app.tabs.iter().any(|t| t.doc.is_dirty()) {
        return false;
    }
    let session = crate::session::snapshot(app);
    if session.is_empty() {
        if let Some(store) = &app.session.desktop.store {
            store.remove(&app.session.id);
        }
    } else {
        crate::session::write(app, false);
    }
    true
}

/// Opens a file, folder or URL with the program the system picks for it
/// (Open in Default Viewer, Search on Internet, the help links).
pub fn open_with_system(target: &str) -> std::io::Result<()> {
    if is_web_address(target) {
        // The default browser, through the system's own call for it
        // (ShellExecute on Windows). Not through cmd, where `&` ends the
        // command and cut every address with a query at its first
        // parameter.
        return webbrowser::open(target);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // Without a console window flashing up.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // Quoted for cmd, so `&` and spaces in a path stay in it.
        return std::process::Command::new("cmd")
            .raw_arg(format!("/C start \"\" \"{target}\""))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ());
    }
    #[allow(unreachable_code)]
    let mut command = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    command.arg(target).spawn().map(|_| ())
}

/// True for an address a browser opens (`https://...`, `mailto:...`).
fn is_web_address(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    ["http://", "https://", "mailto:", "ftp://"]
        .iter()
        .any(|p| lower.starts_with(p))
}

/// Opens `url` in the default browser.
pub fn open_url(_ctx: &egui::Context, url: &str) -> std::io::Result<()> {
    open_with_system(url)
}

/// File > Open Containing Folder > Explorer: the system's file manager,
/// with the file selected where it can do that.
pub fn reveal_in_file_manager(path: &std::path::Path) -> std::io::Result<()> {
    if cfg!(target_os = "windows") {
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn()
            .map(|_| ())
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .map(|_| ())
    } else {
        let dir = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        open_with_system(&dir.display().to_string())
    }
}

/// File > Open Containing Folder > cmd / PowerShell: a terminal in `dir`.
/// Other systems open their own terminal there.
pub fn open_terminal(dir: &std::path::Path, powershell: bool) -> std::io::Result<()> {
    use std::process::Command;
    if cfg!(target_os = "windows") {
        let program = if powershell { "powershell" } else { "cmd" };
        let mut c = Command::new("cmd");
        c.args(["/C", "start", "", program]);
        return c.current_dir(dir).spawn().map(|_| ());
    }
    if cfg!(target_os = "macos") {
        return Command::new("open")
            .args(["-a", "Terminal"])
            .arg(dir)
            .spawn()
            .map(|_| ());
    }
    if powershell {
        if let Ok(child) = Command::new("pwsh").current_dir(dir).spawn() {
            drop(child);
            return Ok(());
        }
    }
    let mut last = std::io::Error::other("no terminal emulator found");
    for term in [
        "x-terminal-emulator",
        "gnome-terminal",
        "konsole",
        "xfce4-terminal",
        "alacritty",
        "kitty",
        "xterm",
    ] {
        match Command::new(term).current_dir(dir).spawn() {
            Ok(_) => return Ok(()),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Moves a file to the system's recycle bin / trash.
pub fn move_to_trash(path: &std::path::Path) -> std::io::Result<()> {
    use std::process::Command;
    let status = if cfg!(target_os = "windows") {
        let script = format!(
            "Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile('{}','OnlyErrorDialogs','SendToRecycleBin')",
            path.display().to_string().replace('\'', "''")
        );
        Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .status()?
    } else if cfg!(target_os = "macos") {
        let script = format!(
            "tell application \"Finder\" to delete POSIX file \"{}\"",
            path.display().to_string().replace('"', "\\\"")
        );
        Command::new("osascript").args(["-e", &script]).status()?
    } else {
        match Command::new("gio").arg("trash").arg(path).status() {
            Ok(s) => s,
            Err(_) => Command::new("trash-put").arg(path).status()?,
        }
    };
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(
            "the file could not be moved to the trash",
        ))
    }
}

/// The local time zone's offset from UTC in seconds, as the system has it.
pub fn utc_offset_secs() -> i64 {
    static OFFSET: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OFFSET.get_or_init(|| {
        if cfg!(target_os = "windows") {
            std::process::Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-Command",
                    "[int][System.TimeZoneInfo]::Local.GetUtcOffset([DateTime]::Now).TotalSeconds",
                ])
                .output()
                .ok()
                .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
                .unwrap_or(0)
        } else {
            // "+0100"
            std::process::Command::new("date")
                .arg("+%z")
                .output()
                .ok()
                .and_then(|o| {
                    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    let sign = if s.starts_with('-') { -1 } else { 1 };
                    let digits = s.trim_start_matches(['+', '-']);
                    let h: i64 = digits.get(0..2)?.parse().ok()?;
                    let m: i64 = digits.get(2..4)?.parse().ok()?;
                    Some(sign * (h * 3600 + m * 60))
                })
                .unwrap_or(0)
        }
    })
}

thread_local! {
    static SPECIAL_PASTE: std::cell::RefCell<Option<Option<String>>> = const { std::cell::RefCell::new(None) };
}

/// Edit > Paste Special > Paste HTML / RTF Content: reads that flavour of
/// the clipboard; [`take_special_paste`] hands it over.
pub fn request_special_paste(_ctx: &egui::Context, html: bool) {
    let content = arboard::Clipboard::new().ok().and_then(|mut c| {
        if html {
            c.get().html().ok()
        } else {
            rtf_from_clipboard(&mut c)
        }
    });
    SPECIAL_PASTE.with(|p| *p.borrow_mut() = Some(content));
}

/// RTF is a flavour arboard does not read; on Linux the X11 / Wayland
/// tools can, elsewhere it is not offered.
fn rtf_from_clipboard(_c: &mut arboard::Clipboard) -> Option<String> {
    if cfg!(target_os = "linux") {
        for (program, args) in [
            ("wl-paste", &["--type", "text/rtf"][..]),
            (
                "xclip",
                &["-selection", "clipboard", "-o", "-t", "text/rtf"][..],
            ),
        ] {
            if let Ok(out) = std::process::Command::new(program).args(args).output() {
                if out.status.success() && !out.stdout.is_empty() {
                    return Some(String::from_utf8_lossy(&out.stdout).into_owned());
                }
            }
        }
    }
    if cfg!(target_os = "macos") {
        let out = std::process::Command::new("osascript")
            .args(["-e", "the clipboard as «class RTF »"])
            .output()
            .ok()?;
        // «data RTF 7B5C...»: hex
        let s = String::from_utf8_lossy(&out.stdout);
        let hex = s.trim().strip_prefix("«data RTF ")?.strip_suffix('»')?;
        let bytes: Vec<u8> = (0..hex.len() / 2)
            .filter_map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok())
            .collect();
        return Some(String::from_utf8_lossy(&bytes).into_owned());
    }
    if cfg!(target_os = "windows") {
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.Clipboard]::GetData('Rich Text Format')",
            ])
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&out.stdout).into_owned();
        return (!s.trim().is_empty()).then_some(s);
    }
    None
}

pub fn take_special_paste() -> Option<Option<String>> {
    SPECIAL_PASTE.with(|p| p.borrow_mut().take())
}
