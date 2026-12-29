//! View, Encoding, Window, Tools, Plugins and ? menu commands that were
//! still missing: window modes (Always on Top, Full Screen, Post-It,
//! Distraction Free), View Current File in a browser, the Tab submenu and
//! tab colours, Summary, character sets and conversions, sorting the
//! tabs, the hash commands and the help links.

use crate::app::App;
use crate::resources::cmd::*;
use egui::ViewportCommand;
use nex_core::Encoding;

/// NotepadEX's own pages where Notepad++ links to its pages.
pub const HOME_PAGE: &str = "https://www.notepadex.com/";
pub const PROJECT_PAGE: &str = "https://github.com/iairu/notepadex";
pub const USER_MANUAL: &str = "https://www.notepadex.com/docs/";
/// NotepadEX's support: its GitHub issues. Open a new issue and we will
/// get back to you.
pub const COMMUNITY: &str = "https://github.com/iairu/notepadex/issues";
/// ? > Submit Feedback...: the feedback form of a new GitHub issue.
pub const NEW_FEEDBACK: &str =
    "https://github.com/iairu/notepadex/issues/new?template=feedback.yml";
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub const RELEASES: &str = "https://github.com/iairu/notepadex/releases/latest";

/// Window modes of the View menu.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowModes {
    pub always_on_top: bool,
    pub full_screen: bool,
    /// Post-It: no title bar, menu, toolbar, tab bar or status bar.
    pub post_it: bool,
    /// Distraction Free: full screen, Post-It and the text in a column.
    pub distraction_free: bool,
    /// Zen Mode: full screen and the text alone (crate::zen).
    pub zen: bool,
    /// Zoom > Synchronize Across Views.
    pub zoom_sync: bool,
}

impl WindowModes {
    /// Whether the window's bars are hidden.
    pub fn bare(&self) -> bool {
        self.post_it || self.distraction_free || self.zen
    }

    /// Whether the window fills the screen.
    pub fn fills_screen(&self) -> bool {
        self.full_screen || self.distraction_free || self.zen
    }
}

fn open_url(app: &mut App, ctx: &egui::Context, url: &str) {
    if let Err(e) = crate::platform::open_url(ctx, url) {
        app.notify(ctx, format!("{url}: {e}"));
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) -> bool {
    match id {
        // ----- window modes ------------------------------------------------
        IDM_VIEW_ALWAYSONTOP => {
            app.modes.always_on_top = !app.modes.always_on_top;
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if app.modes.always_on_top {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            }));
        }
        IDM_VIEW_FULLSCREENTOGGLE => {
            app.modes.full_screen = !app.modes.full_screen;
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(app.modes.fills_screen()));
        }
        IDM_VIEW_POSTIT => {
            if app.modes.zen {
                crate::zen::leave(app, ctx);
                return true;
            }
            if app.modes.distraction_free {
                // leaves Distraction Free, as Notepad++ does
                return run(app, ctx, IDM_VIEW_DISTRACTIONFREE);
            }
            app.modes.post_it = !app.modes.post_it;
        }
        IDM_VIEW_DISTRACTIONFREE => {
            if app.modes.zen {
                crate::zen::leave(app, ctx);
            }
            app.modes.distraction_free = !app.modes.distraction_free;
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(app.modes.fills_screen()));
        }
        IDM_VIEW_ZOOM_SYNC => app.modes.zoom_sync = !app.modes.zoom_sync,

        // ----- View Current File in ---------------------------------------
        IDM_VIEW_IN_FIREFOX | IDM_VIEW_IN_CHROME | IDM_VIEW_IN_EDGE | IDM_VIEW_IN_IE => {
            let Some(path) = app.tab().doc.path.clone() else {
                return true;
            };
            #[cfg(not(target_arch = "wasm32"))]
            if let Err(e) = view_in_browser(id, &path, &crate::integrations::chrome(app)) {
                let name = match id {
                    IDM_VIEW_IN_FIREFOX => "Firefox",
                    IDM_VIEW_IN_CHROME => "Chrome",
                    IDM_VIEW_IN_EDGE => "Edge",
                    _ => "IE",
                };
                app.dialogs.message(
                    "Program not found",
                    format!("{name} is not installed on your system.\n{e}"),
                );
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = path;
                app.notify(ctx, "The web app cannot hand files to other programs");
            }
        }

        // ----- Tab -------------------------------------------------------
        IDM_VIEW_TAB1..=IDM_VIEW_TAB9 => {
            let i = (id - IDM_VIEW_TAB1) as usize;
            // no tab there: the last one
            let i = if i < app.tabs.len() {
                i
            } else {
                app.tabs.len() - 1
            };
            app.activate(i);
        }
        IDM_VIEW_TAB_START => app.activate(0),
        IDM_VIEW_TAB_END => {
            let n = app.tabs.len() - 1;
            app.activate(n);
        }
        IDM_VIEW_GOTO_START | IDM_VIEW_GOTO_END => {
            let from = app.active;
            // pinned tabs keep their place in front
            let pinned = app.tabs.iter().filter(|t| t.pinned).count();
            let to = if id == IDM_VIEW_GOTO_START {
                if app.tabs[from].pinned {
                    0
                } else {
                    pinned
                }
            } else if app.tabs[from].pinned {
                pinned.saturating_sub(1)
            } else {
                app.tabs.len() - 1
            };
            app.move_tab(from, to);
        }
        IDM_VIEW_TAB_COLOUR_NONE..=IDM_VIEW_TAB_COLOUR_5 => {
            let colour = id - IDM_VIEW_TAB_COLOUR_NONE - 1;
            app.tab().colour = (colour >= 0).then_some(colour as u8);
        }

        IDM_VIEW_SUMMARY => {
            let text = summary(app);
            app.dialogs.message("Summary", text);
        }

        // ----- Encoding --------------------------------------------------
        IDM_FORMAT_CONV2_ANSI
        | IDM_FORMAT_CONV2_AS_UTF_8
        | IDM_FORMAT_CONV2_UTF_8
        | IDM_FORMAT_CONV2_UTF_16BE
        | IDM_FORMAT_CONV2_UTF_16LE => {
            // the text stays; it is saved in the new encoding
            let enc = match id {
                IDM_FORMAT_CONV2_ANSI => Encoding::Ansi,
                IDM_FORMAT_CONV2_AS_UTF_8 => Encoding::Utf8,
                IDM_FORMAT_CONV2_UTF_8 => Encoding::Utf8Bom,
                IDM_FORMAT_CONV2_UTF_16BE => Encoding::Utf16BeBom,
                _ => Encoding::Utf16LeBom,
            };
            let doc = app.doc();
            if doc.encoding != enc {
                // Notepad++ makes what ANSI cannot hold "?" now; here it
                // stays, and saving asks (crate::lossy_save)
                doc.encoding = enc;
                doc.mark_dirty();
            }
        }
        _ if character_set(id).is_some() => {
            let cp = character_set(id).unwrap();
            reinterpret(app, cp);
        }

        // ----- Window ----------------------------------------------------
        IDM_WINDOW_SORT_FN_ASC..=IDM_WINDOW_SORT_FD_DSC => sort_tabs(app, id),
        IDM_WINDOW_MRU_FIRST..=IDM_WINDOW_MRU_LIMIT => {
            app.activate((id - IDM_WINDOW_MRU_FIRST) as usize);
        }
        IDM_WINDOW_COPY_NAME | IDM_WINDOW_COPY_PATH => {
            let text = if id == IDM_WINDOW_COPY_NAME {
                app.tab().name()
            } else {
                app.tab().full_name()
            };
            ctx.copy_text(text);
        }

        // ----- Tools: hashes into the clipboard -----------------------------
        IDM_TOOL_MD5_GENERATEINTOCLIPBOARD
        | IDM_TOOL_SHA1_GENERATEINTOCLIPBOARD
        | IDM_TOOL_SHA256_GENERATEINTOCLIPBOARD
        | IDM_TOOL_SHA512_GENERATEINTOCLIPBOARD => {
            let doc = &app.tab().doc;
            if doc.has_multiple() || doc.sel.is_empty() {
                return true;
            }
            let kind = match id {
                IDM_TOOL_MD5_GENERATEINTOCLIPBOARD => crate::hash::Kind::Md5,
                IDM_TOOL_SHA1_GENERATEINTOCLIPBOARD => crate::hash::Kind::Sha1,
                IDM_TOOL_SHA256_GENERATEINTOCLIPBOARD => crate::hash::Kind::Sha256,
                _ => crate::hash::Kind::Sha512,
            };
            // the bytes of the selection as the document holds them
            let bytes = nex_core::encode(&doc.selected_text(), doc.encoding);
            let bytes = strip_bom(&bytes, doc.encoding);
            ctx.copy_text(crate::hash::hex(kind, bytes));
        }

        // ----- Plugins, Settings ---------------------------------------
        IDM_SETTING_OPENPLUGINSDIR => {
            // where Notepad++ plugin DLLs go (see crate::npp)
            #[cfg(not(target_arch = "wasm32"))]
            let dir = crate::npp::user_plugin_dir();
            #[cfg(target_arch = "wasm32")]
            let dir = crate::app::config_dir().join("plugins");
            open_folder(app, ctx, &dir);
        }
        IDM_LANG_OPENUDLDIR => {
            let dir = crate::app::config_dir().join("userDefineLangs");
            open_folder(app, ctx, &dir);
        }
        IDM_LANG_UDLCOLLECTION_PROJECT_SITE => open_url(
            app,
            ctx,
            "https://github.com/notepad-plus-plus/userDefinedLanguages",
        ),
        IDM_SETTING_EDITCONTEXTMENU => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let path = crate::context_menu::user_file();
                if !path.exists() {
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = nex_core::safe_write::write(&path, crate::context_menu::default_xml());
                }
                app.dialogs.message(
                    "Editing contextMenu",
                    "Editing contextMenu.xml allows you to modify your NotepadEX popup context menu on edit zone.\nYou have to restart your NotepadEX to take effect after modifying contextMenu.xml.",
                );
                app.open_path(&path);
            }
            #[cfg(target_arch = "wasm32")]
            app.notify(ctx, "The web app keeps the default context menu");
        }

        // ----- ? ------------------------------------------------------------
        IDM_HOMESWEETHOME => open_url(app, ctx, HOME_PAGE),
        IDM_PROJECTPAGE => open_url(app, ctx, PROJECT_PAGE),
        IDM_ONLINEDOCUMENT => open_url(app, ctx, USER_MANUAL),
        IDM_FORUM => open_url(app, ctx, COMMUNITY),
        crate::resources::IDM_SUBMIT_FEEDBACK => open_url(app, ctx, &feedback_url()),
        IDM_UPDATE_NPP => crate::update::check(app, ctx),
        IDM_CONFUPDATERPROXY => crate::update::open_proxy_dialog(app),
        _ => return false,
    }
    true
}

/// A new feedback issue with its Environment field filled in: the version
/// and the platform, nothing that names the user or their files.
pub fn feedback_url() -> String {
    let platform = if cfg!(target_arch = "wasm32") {
        "web app".to_string()
    } else {
        format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
    };
    let environment = format!(
        "{} v{} on {platform}",
        crate::app::APP_NAME,
        env!("CARGO_PKG_VERSION")
    );
    format!("{NEW_FEEDBACK}&environment={}", query_escape(&environment))
}

/// Percent-encodes a query string value.
fn query_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

fn strip_bom(bytes: &[u8], enc: Encoding) -> &[u8] {
    let n = match enc {
        Encoding::Utf8Bom => 3,
        Encoding::Utf16BeBom | Encoding::Utf16LeBom => 2,
        _ => 0,
    };
    &bytes[n.min(bytes.len())..]
}

fn open_folder(app: &mut App, ctx: &egui::Context, dir: &std::path::Path) {
    let _ = std::fs::create_dir_all(dir);
    if let Err(e) = crate::platform::open_with_system(&dir.display().to_string()) {
        app.notify(ctx, format!("{}: {e}", dir.display()));
    }
}

/// The code page of an Encoding > Character sets command.
pub fn character_set(id: i32) -> Option<u16> {
    // by number: IDM_FORMAT_WIN_1250 is IDM_FORMAT_ENCODE too, so its
    // number has two names
    nex_core::CHARACTER_SETS
        .iter()
        .find(|c| crate::resources::command_id(c.0) == Some(id))
        .map(|c| c.1)
}

/// The bytes of a document's text: of its file when it is unchanged, unless
/// the file holds something else (a password-protected file, a notebook).
fn raw_bytes(doc: &nex_core::Document) -> Vec<u8> {
    match &doc.path {
        Some(p) if !doc.is_dirty() && !doc.is_encrypted() && doc.format.is_none() => {
            crate::drives::read(p)
        }
        _ => None,
    }
    .unwrap_or_else(|| doc.to_bytes())
}

/// Encoding > ANSI, UTF-8, UTF-16: from or to ANSI or a character set the
/// bytes are read again, as Notepad++ does; between the Unicode encodings
/// only the file changes. Notepad++ keeps bytes that are no text in the new
/// encoding. A document here cannot, so it stays as it is then.
pub fn read_as(app: &mut App, ctx: &egui::Context, to: Encoding) {
    const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
    let page = |e| match e {
        Encoding::Ansi => Some(nex_core::ansi_code_page()),
        Encoding::CodePage(cp) => Some(cp),
        _ => None,
    };
    if app.doc().encoding == to {
        return;
    }
    if app.tab().view.read_only {
        app.notify(ctx, "The document is read-only");
        return;
    }
    // the web app: once the browser has read the file
    #[cfg(target_arch = "wasm32")]
    if let Some(path) = app.doc().path.clone().filter(|_| !app.doc().is_dirty()) {
        let (tab, ctx) = (app.tab().id, ctx.clone());
        if crate::platform::web_fs::wait_for(&path, move |app| {
            if app.tab().id == tab {
                read_as(app, &ctx, to);
            }
        }) {
            return;
        }
    }
    let doc = app.doc();
    let from = doc.encoding;
    let clean = !doc.is_dirty();
    let old = raw_bytes(doc);
    let read_again = match (page(from), page(to)) {
        (None, None) => false,
        // not when characters were typed that the code page does not have
        (Some(cp), _) => {
            old != doc.to_bytes() || nex_core::decode_code_page(&old, cp) == doc.text()
        }
        (None, Some(_)) => true,
    };
    if read_again {
        let bytes = match from {
            // Unicode text is UTF-8 in Notepad++'s memory, without a mark
            Encoding::Utf16LeBom | Encoding::Utf16BeBom => doc.text().into_bytes(),
            // but U+FEFF may be part of the text
            Encoding::Utf8 | Encoding::Utf8Bom => old
                .strip_prefix(UTF8_BOM)
                .filter(|rest| *rest == doc.text().as_bytes())
                .unwrap_or(&old)
                .to_vec(),
            _ => old.clone(),
        };
        // a Unicode file that was read in a character set
        let marked = matches!(from, Encoding::CodePage(_))
            && clean
            && doc.path.is_some()
            && [UTF8_BOM, &[0xFF, 0xFE], &[0xFE, 0xFF]]
                .iter()
                .any(|mark| bytes.starts_with(mark));
        let text = if let Some(cp) = page(to) {
            let text = nex_core::decode_code_page(&bytes, cp);
            (nex_core::encode_code_page(&text, cp) == bytes).then_some(text)
        } else if marked {
            let (text, encoding) = nex_core::decode(&bytes);
            (nex_core::encode(&text, encoding) == bytes).then_some(text)
        } else {
            String::from_utf8(bytes).ok()
        };
        let Some(text) = text else {
            let name = to.display_name();
            app.dialogs.message(
                "Encoding",
                format!(
                    "Reading this text as {name} would lose characters, so nothing was changed.\n\n\
                     To save it as {name}, use Encoding > Convert to {name}."
                ),
            );
            return;
        };
        doc.set_text(&text);
    }
    doc.encoding = to;
    if clean && doc.to_bytes() == old {
        doc.mark_clean();
    } else {
        doc.mark_dirty();
    }
}

/// Encoding > Character sets: reads the document again in that character
/// set (from the file when it is unchanged, otherwise from its bytes).
fn reinterpret(app: &mut App, cp: u16) {
    let doc = app.doc();
    let text = nex_core::decode_code_page(&raw_bytes(doc), cp);
    let clean = !doc.is_dirty();
    doc.set_text(&text);
    doc.encoding = Encoding::CodePage(cp);
    if clean {
        doc.mark_clean();
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn view_in_browser(id: i32, path: &std::path::Path, chrome: &str) -> std::io::Result<()> {
    use std::process::Command;
    // the one chosen in Preferences > Integrations
    if id == IDM_VIEW_IN_CHROME && !chrome.is_empty() {
        if crate::outside::kept_in("browser", &format!("{chrome} {}", path.display())) {
            return Ok(());
        }
        // (an app of macOS is a folder, which only `open` starts)
        let mut command = if cfg!(target_os = "macos") && chrome.ends_with(".app") {
            let mut open = Command::new("open");
            open.args(["-a", chrome]);
            open
        } else {
            Command::new(chrome)
        };
        let child = command
            .arg(path)
            .spawn()
            .map_err(|e| std::io::Error::new(e.kind(), format!("{chrome}: {e}")))?;
        crate::platform::let_go(child);
        return Ok(());
    }
    if crate::outside::kept_in("browser", &path.display().to_string()) {
        return Ok(());
    }
    let candidates: &[&str] = match id {
        IDM_VIEW_IN_FIREFOX => &["firefox", "firefox-esr"],
        IDM_VIEW_IN_CHROME => &[
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
        ],
        IDM_VIEW_IN_EDGE => &["microsoft-edge", "microsoft-edge-stable", "msedge"],
        _ => &["iexplore"],
    };
    if cfg!(target_os = "windows") {
        let exe = match id {
            IDM_VIEW_IN_FIREFOX => "firefox",
            IDM_VIEW_IN_CHROME => "chrome",
            IDM_VIEW_IN_EDGE => "msedge",
            _ => "iexplore",
        };
        let status = Command::new("cmd")
            .args(["/C", "start", "", exe])
            .arg(path)
            .status()?;
        return if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other(format!("{exe} could not be started")))
        };
    }
    if cfg!(target_os = "macos") {
        let app = match id {
            IDM_VIEW_IN_FIREFOX => "Firefox",
            IDM_VIEW_IN_CHROME => "Google Chrome",
            IDM_VIEW_IN_EDGE => "Microsoft Edge",
            _ => {
                return Err(std::io::Error::other(
                    "Internet Explorer exists only on Windows",
                ))
            }
        };
        let status = Command::new("open").args(["-a", app]).arg(path).status()?;
        return if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other(format!("{app} could not be started")))
        };
    }
    let mut last = std::io::Error::other("not found");
    for c in candidates {
        match Command::new(c).arg(path).spawn() {
            Ok(child) => {
                crate::platform::let_go(child);
                return Ok(());
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// "1,234,567"
fn commafy(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// View > Summary... (the text of Notepad++'s message box).
pub fn summary(app: &mut App) -> String {
    let doc = &app.tab().doc;
    let mut out = String::new();
    let there = |p: &&std::path::PathBuf| crate::drives::exists(p) == Some(true);
    if let Some(path) = doc.path.as_ref().filter(there) {
        out.push_str(&format!("Full file path: {}\n", path.display()));
        let asked = path.clone();
        let times = move || {
            let m = std::fs::metadata(&asked).ok()?;
            Some((m.created().ok(), m.modified().ok()))
        };
        let times = crate::drives::ask(path, times).flatten();
        let fmt = |t: Option<std::time::SystemTime>| {
            t.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| {
                    let local = d.as_secs() as i64 + crate::platform::clock_secs()
                        - web_time::SystemTime::now()
                            .duration_since(web_time::UNIX_EPOCH)
                            .map(|n| n.as_secs() as i64)
                            .unwrap_or(0);
                    crate::edit_ops::format_date_time("yyyy-MM-dd HH:mm:ss", local)
                })
                .unwrap_or_default()
        };
        out.push_str(&format!(
            "Created: {}\n",
            fmt(times.and_then(|(created, _)| created))
        ));
        out.push_str(&format!(
            "Modified: {}\n",
            fmt(times.and_then(|(_, modified)| modified))
        ));
    }
    let text = doc.text();
    let chars = text.chars().filter(|c| *c != '\r' && *c != '\n').count();
    let words = word_count(&text);
    let bytes = nex_core::encode(&text, doc.encoding).len() - strip_bom_len(doc.encoding);
    let sel_chars: usize = doc.selections().iter().map(|s| s.end() - s.start()).sum();
    let sel_bytes: usize = doc
        .selections()
        .iter()
        .map(|s| doc.slice(s.start(), s.end()).len())
        .sum();
    let ranges = doc.selections().iter().filter(|s| !s.is_empty()).count();
    out.push_str(&format!(
        "Characters (without line endings): {}\nWords: {}\nLines: {}\nDocument length: {}\n{} selected characters ({} bytes) in {} ranges",
        commafy(chars),
        commafy(words),
        commafy(doc.len_lines()),
        commafy(bytes),
        commafy(sel_chars),
        commafy(sel_bytes),
        commafy(ranges),
    ));
    out
}

fn strip_bom_len(enc: Encoding) -> usize {
    match enc {
        Encoding::Utf8Bom => 3,
        Encoding::Utf16BeBom | Encoding::Utf16LeBom => 2,
        _ => 0,
    }
}

/// `Notepad_plus::wordCount`: runs of word characters.
pub fn word_count(text: &str) -> usize {
    let mut n = 0;
    let mut in_word = false;
    for c in text.chars() {
        let w = c.is_alphanumeric() || c == '_';
        if w && !in_word {
            n += 1;
        }
        in_word = w;
    }
    n
}

/// Window > Sort By.
fn sort_tabs(app: &mut App, id: i32) {
    let active_id = app.tab().id;
    let (pinned, mut rest): (Vec<_>, Vec<_>) = std::mem::take(&mut app.tabs)
        .into_iter()
        .partition(|t| t.pinned);
    let ext = |t: &crate::app::Tab| {
        std::path::Path::new(&t.name())
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    let modified = |t: &crate::app::Tab| {
        t.doc
            .path
            .as_ref()
            .and_then(|p| crate::drives::stamp(p))
            .map(|(modified, _)| modified)
    };
    match id {
        IDM_WINDOW_SORT_FN_ASC | IDM_WINDOW_SORT_FN_DSC => {
            rest.sort_by_key(|t| t.name().to_lowercase())
        }
        IDM_WINDOW_SORT_FP_ASC | IDM_WINDOW_SORT_FP_DSC => {
            rest.sort_by_key(|t| t.full_name().to_lowercase())
        }
        IDM_WINDOW_SORT_FT_ASC | IDM_WINDOW_SORT_FT_DSC => rest.sort_by_key(ext),
        IDM_WINDOW_SORT_FS_ASC | IDM_WINDOW_SORT_FS_DSC => rest.sort_by_key(|t| t.doc.len_bytes()),
        _ => rest.sort_by_key(modified),
    }
    let descending = matches!(
        id,
        IDM_WINDOW_SORT_FN_DSC
            | IDM_WINDOW_SORT_FP_DSC
            | IDM_WINDOW_SORT_FT_DSC
            | IDM_WINDOW_SORT_FS_DSC
            | IDM_WINDOW_SORT_FD_DSC
    );
    if descending {
        rest.reverse();
    }
    app.tabs = pinned.into_iter().chain(rest).collect();
    app.active = app.tabs.iter().position(|t| t.id == active_id).unwrap_or(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(commafy(1234567), "1,234,567");
        assert_eq!(commafy(12), "12");
        assert_eq!(word_count("hello, big_world 42"), 3);
        assert_eq!(character_set(IDM_FORMAT_WIN_1251), Some(1251));
        assert_eq!(character_set(IDM_FORMAT_DOS_437), Some(437));
        assert_eq!(character_set(IDM_FILE_NEW), None);
        assert_eq!(
            character_set(crate::resources::IDM_FORMAT_ISO_8859_10),
            Some(28600)
        );
    }

    #[test]
    fn feedback_opens_a_new_issue() {
        assert_eq!(
            query_escape("NotepadEX v1.0 on a/b"),
            "NotepadEX%20v1.0%20on%20a%2Fb"
        );
        let url = feedback_url();
        assert!(url.starts_with("https://github.com/iairu/notepadex/issues/new?template=feedback.yml&environment=NotepadEX%20v"));
        assert!(url.contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn ids_are_ranges() {
        assert_eq!(IDM_VIEW_TAB9, IDM_VIEW_TAB1 + 8);
        assert_eq!(IDM_VIEW_TAB_COLOUR_5, IDM_VIEW_TAB_COLOUR_NONE + 5);
        assert_eq!(IDM_WINDOW_SORT_FD_DSC, IDM_WINDOW_SORT_FN_ASC + 9);
    }
}
