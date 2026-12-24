//! Extensions: the zedex (Zed) extensions installed into NotepadEX, with
//! the Zed Extensions menu and the Zed Extensions Manager.
//!
//! Extensions have their own menu, window and folder (see the `nex-ext`
//! crate). Plugins Admin manages the same extensions in Notepad++'s dialog
//! (crate::plugins_admin); the NPP Plug-Ins menu also holds the plugins
//! Notepad++ ships with (crate::bundled_plugins).

use crate::app::App;
use crate::motion::UiExt as _;
use crate::scroll_menu::UiExt as _;
use crate::theme::{Mode, Theme};
use egui::{RichText, Ui};
use nex_ext::{Provides, Store};

/// Pseudo commands of the Zed Extensions menu.
pub const CMD_EXT_MANAGER: i32 = 910_000;
pub const CMD_EXT_INSTALL_DEV: i32 = 910_001;
pub const CMD_EXT_OPEN_FOLDER: i32 = 910_002;
pub const CMD_EXT_RELOAD: i32 = 910_003;
/// Zed Extensions > Extension Settings: what extension code reads
/// (`extension-settings.json`).
pub const CMD_EXT_SETTINGS: i32 = 910_004;
/// Zed Extensions > Slash Commands...: the palette in `/` mode.
pub const CMD_EXT_SLASH: i32 = 910_005;
/// Zed Extensions > Context Servers...
pub const CMD_EXT_CONTEXT_SERVERS: i32 = 910_006;
/// Zed Extensions > Extension Permissions...
pub const CMD_EXT_PERMISSIONS: i32 = 910_013;
/// Zed Extensions > Theme > NotepadEX (Preferences > Dark Mode).
pub const CMD_EXT_THEME_BUILT_IN: i32 = 910_010;
/// Zed Extensions > Theme > Default (Catppuccin Latte / Frappé).
pub const CMD_EXT_THEME_DEFAULT: i32 = 910_012;
/// Zed Extensions > Theme > the n-th extension theme.
pub const CMD_EXT_THEME_FIRST: i32 = 911_000;
/// Zed Extensions > Icon Theme > None.
pub const CMD_EXT_ICON_THEME_NONE: i32 = 910_011;
/// Zed Extensions > Icon Theme > the n-th extension icon theme.
pub const CMD_EXT_ICON_THEME_FIRST: i32 = 911_500;
const CMD_EXT_LAST: i32 = 911_999;

pub const MENU_TITLE: &str = "Zed Extensions";
pub const MANAGER_TITLE: &str = "Zed Extensions Manager...";

pub fn handles(id: i32) -> bool {
    (CMD_EXT_MANAGER..=CMD_EXT_LAST).contains(&id)
}

/// The commands for the command palette and the toolbar tips.
pub fn titles() -> Vec<(i32, &'static str)> {
    vec![
        (CMD_EXT_MANAGER, MANAGER_TITLE),
        (CMD_EXT_INSTALL_DEV, "Install Dev Extension..."),
        (CMD_EXT_OPEN_FOLDER, "Open Extensions Folder"),
        (CMD_EXT_RELOAD, "Reload Extensions"),
        (CMD_EXT_SETTINGS, "Extension Settings"),
        (CMD_EXT_PERMISSIONS, "Extension Permissions..."),
        (CMD_EXT_SLASH, "Slash Commands..."),
        (CMD_EXT_CONTEXT_SERVERS, "Context Servers..."),
    ]
    .into_iter()
    .chain(crate::debugger::COMMANDS.iter().copied())
    .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Installed,
    Browse,
}

#[cfg(any(target_arch = "wasm32", feature = "registry"))]
enum Done {
    Search(Result<Vec<nex_ext::registry::Entry>, String>),
    #[cfg(not(target_arch = "wasm32"))]
    Install(String, Result<String, String>),
    /// The archives of extensions, by name (the web app).
    #[cfg(target_arch = "wasm32")]
    Download(String, Vec<(String, Result<Vec<u8>, String>)>),
}

pub struct Extensions {
    pub store: Store,
    /// There is a place for extensions.
    pub available: bool,
    pub window_open: bool,
    page: Page,
    search: String,
    filter: Option<Provides>,
    #[cfg(any(target_arch = "wasm32", feature = "registry"))]
    results: Option<Vec<nex_ext::registry::Entry>>,
    #[cfg(any(target_arch = "wasm32", feature = "registry"))]
    job: Option<std::sync::mpsc::Receiver<Done>>,
    /// What is running, shown in the window.
    busy: Option<String>,
    /// The last outcome, and whether it is an error.
    message: Option<(String, bool)>,
    /// The theme that was last applied: extension theme name and mode.
    applied: Option<(Option<String>, Mode)>,
    /// The choices last written to the browser's storage (the web app).
    #[cfg(target_arch = "wasm32")]
    kept: nex_ext::State,
}

/// The extensions of the web app, with the choices of the profile in use.
#[cfg(target_arch = "wasm32")]
fn web_store() -> Store {
    let state = crate::profiles::extension_choices(&crate::profiles::active());
    Store::in_browser(state)
}

/// The installed extensions, with the choices of the profile in use.
#[cfg(not(target_arch = "wasm32"))]
fn open_store(root: std::path::PathBuf) -> Store {
    let mut store = Store {
        root,
        profile: crate::profiles::store_choices(),
        ..Store::default()
    };
    store.reload();
    store
}

/// Another settings profile: its switched off extensions and themes.
pub fn reload_choices(app: &mut App, ctx: &egui::Context) {
    crate::file_icons::clear(ctx);
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.extensions.store.profile = crate::profiles::store_choices();
        app.extensions.store.reload();
    }
    #[cfg(target_arch = "wasm32")]
    {
        app.extensions.store = web_store();
        app.extensions.kept = app.extensions.store.state.clone();
    }
}

impl Extensions {
    pub fn new() -> Extensions {
        #[cfg(target_arch = "wasm32")]
        let (available, store) = (true, web_store());
        #[cfg(not(target_arch = "wasm32"))]
        let (available, store) = match Store::default_root() {
            _ if crate::safe_start::on() => (false, Store::builtin_only()),
            Some(root) => (true, open_store(root)),
            None => (false, Store::builtin_only()),
        };
        Extensions {
            available,
            #[cfg(target_arch = "wasm32")]
            kept: store.state.clone(),
            store,
            window_open: false,
            page: Page::Installed,
            search: String::new(),
            filter: None,
            #[cfg(any(target_arch = "wasm32", feature = "registry"))]
            results: None,
            #[cfg(any(target_arch = "wasm32", feature = "registry"))]
            job: None,
            busy: None,
            message: None,
            applied: None,
        }
    }

    fn set_message(&mut self, text: impl Into<String>, error: bool) {
        self.message = Some((text.into(), error));
    }
}

/// Makes the window use the chosen extension theme, or else the theme of
/// Preferences > Dark Mode (`mode`).
pub fn sync_theme(app: &mut App, ctx: &egui::Context, mode: Mode) {
    // which default theme: Catppuccin Frappé in dark mode, Latte in light
    app.extensions.store.dark = mode != Mode::Light;
    // a Notepad++ theme picked before the default themes came keeps its
    // place, with the colours of Preferences > Dark Mode
    if app.syntax.npp_theme.is_some() && app.extensions.store.is_default_theme() {
        app.extensions.store.state.built_in = true;
    }
    #[cfg(target_arch = "wasm32")]
    if app.extensions.kept != app.extensions.store.state {
        app.extensions.kept = app.extensions.store.state.clone();
        crate::profiles::store_extension_choices(&app.extensions.kept);
    }
    let def = app.extensions.store.theme();
    let wanted = (def.map(|d| d.name.clone()), mode);
    if app.extensions.applied.as_ref() == Some(&wanted) {
        return;
    }
    app.theme = match def {
        Some(def) => Theme::from_extension(def),
        None => Theme::new(mode),
    };
    app.theme.apply(ctx);
    app.settings.colors = app.theme.editor;
    app.extensions.applied = Some(wanted);
    #[cfg(target_arch = "wasm32")]
    {
        let hex = |c: egui::Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
        crate::platform::set_page_colours(&hex(app.theme.bg), &hex(app.theme.text));
    }
}

/// The Zed Extensions menu, after Plugins in the menu bar.
/// The menus Theme and Icon Theme, for the command palette.
pub fn palette_themes(app: &App) -> Vec<(String, i32)> {
    let store = &app.extensions.store;
    let mut out = vec![
        (
            format!(
                "{MENU_TITLE}: Theme: Default ({} / {})",
                nex_ext::DEFAULT_LIGHT_THEME,
                nex_ext::DEFAULT_DARK_THEME
            ),
            CMD_EXT_THEME_DEFAULT,
        ),
        (
            format!("{MENU_TITLE}: Theme: NotepadEX (Preferences > Dark Mode)"),
            CMD_EXT_THEME_BUILT_IN,
        ),
        (
            format!("{MENU_TITLE}: Icon Theme: None (document state icons)"),
            CMD_EXT_ICON_THEME_NONE,
        ),
    ];
    for (id, (_, _, t)) in (CMD_EXT_THEME_FIRST..CMD_EXT_ICON_THEME_FIRST).zip(store.themes()) {
        out.push((format!("{MENU_TITLE}: Theme: {}", t.name), id));
    }
    for (id, (_, t)) in (CMD_EXT_ICON_THEME_FIRST..=CMD_EXT_LAST).zip(store.icon_themes()) {
        out.push((format!("{MENU_TITLE}: Icon Theme: {}", t.name), id));
    }
    out
}

pub fn menu(app: &App, ui: &mut Ui, clicked: &mut Option<i32>) {
    ui.scroll_menu_button(crate::native_lang::ui(MENU_TITLE).as_ref(), |ui| {
        let ext = &app.extensions;
        let mut item = |ui: &mut Ui, id: i32, text: &str, enabled: bool| {
            let label = crate::native_lang::ui(text);
            if ui
                .add_enabled(enabled, egui::Button::new(label.as_ref()))
                .clicked()
            {
                *clicked = Some(id);
            }
        };
        item(ui, CMD_EXT_MANAGER, MANAGER_TITLE, true);
        ui.separator();
        let desktop = ext.available && !crate::platform::IS_WEB;
        let folders = ext.available && has_folders();
        item(ui, CMD_EXT_INSTALL_DEV, "Install Dev Extension...", folders);
        item(ui, CMD_EXT_OPEN_FOLDER, "Open Extensions Folder", desktop);
        item(ui, CMD_EXT_RELOAD, "Reload Extensions", ext.available);
        item(ui, CMD_EXT_SETTINGS, "Extension Settings", desktop);
        item(
            ui,
            CMD_EXT_PERMISSIONS,
            "Extension Permissions...",
            desktop,
        );
        ui.separator();
        item(ui, CMD_EXT_SLASH, "Slash Commands...", desktop);
        item(ui, CMD_EXT_CONTEXT_SERVERS, "Context Servers...", desktop);
        crate::debugger::menu(app, ui, clicked);
        ui.separator();
        ui.scroll_menu_button(crate::native_lang::ui("Theme").as_ref(), |ui| {
            let current = ext.store.theme().map(|t| t.name.as_str());
            let mark = |on: bool, text: &str| {
                if on {
                    format!("✔ {text}")
                } else {
                    text.to_string()
                }
            };
            let default = format!(
                "{} ({} / {})",
                crate::native_lang::ui("Default"),
                nex_ext::DEFAULT_LIGHT_THEME,
                nex_ext::DEFAULT_DARK_THEME
            );
            if ui
                .button(mark(ext.store.is_default_theme(), &default))
                .on_hover_text(
                    crate::native_lang::ui(
                        "Follows Preferences > Dark Mode: the first in light mode, the second in dark mode",
                    )
                    .as_ref(),
                )
                .clicked()
            {
                *clicked = Some(CMD_EXT_THEME_DEFAULT);
            }
            if ui
                .button(mark(
                    current.is_none(),
                    crate::native_lang::ui("NotepadEX (Preferences > Dark Mode)").as_ref(),
                ))
                .clicked()
            {
                *clicked = Some(CMD_EXT_THEME_BUILT_IN);
            }
            let themes = ext.store.themes();
            if !themes.is_empty() {
                ui.separator();
            }
            let chosen = current.filter(|_| !ext.store.is_default_theme());
            for (i, (_, _, t)) in themes.iter().enumerate().take(500) {
                if ui
                    .button(mark(chosen == Some(t.name.as_str()), &t.name))
                    .clicked()
                {
                    *clicked = Some(CMD_EXT_THEME_FIRST + i as i32);
                }
            }
            if themes.is_empty() {
                ui.add_enabled(
                    false,
                    egui::Button::new(
                        crate::native_lang::ui("No extension themes installed").as_ref(),
                    ),
                );
            }
        });
        ui.scroll_menu_button(crate::native_lang::ui("Icon Theme").as_ref(), |ui| {
            let current = ext.store.icon_theme().map(|t| t.name.as_str());
            let mark = |on: bool, text: &str| {
                if on {
                    format!("✔ {text}")
                } else {
                    text.to_string()
                }
            };
            if ui
                .button(mark(
                    current.is_none(),
                    crate::native_lang::ui("None (document state icons)").as_ref(),
                ))
                .clicked()
            {
                *clicked = Some(CMD_EXT_ICON_THEME_NONE);
            }
            let themes = ext.store.icon_themes();
            if !themes.is_empty() {
                ui.separator();
            }
            for (i, (_, t)) in themes.iter().enumerate().take(500) {
                if ui
                    .button(mark(current == Some(t.name.as_str()), &t.name))
                    .clicked()
                {
                    *clicked = Some(CMD_EXT_ICON_THEME_FIRST + i as i32);
                }
            }
            if themes.is_empty() {
                ui.add_enabled(
                    false,
                    egui::Button::new(
                        crate::native_lang::ui("No extension icon themes installed").as_ref(),
                    ),
                );
            }
        });
        let installed = ext.store.extensions.len();
        ui.separator();
        ui.add_enabled(
            false,
            egui::Button::new(crate::native_lang::ui_extensions_installed(installed)),
        );
    });
}

/// A folder can be chosen (not in every browser).
fn has_folders() -> bool {
    #[cfg(target_arch = "wasm32")]
    return crate::platform::has_folders();
    #[cfg(not(target_arch = "wasm32"))]
    true
}

/// Runs a Zed Extensions menu command.
pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_EXT_MANAGER => app.extensions.window_open = true,
        CMD_EXT_INSTALL_DEV => install_dev(app, ctx),
        CMD_EXT_OPEN_FOLDER => open_folder(app),
        CMD_EXT_RELOAD => {
            app.extensions.store.reload();
            #[cfg(not(target_arch = "wasm32"))]
            crate::ext_host::unload_all();
            let n = app.extensions.store.extensions.len();
            app.notify(ctx, format!("{n} Zed extension(s) loaded"));
        }
        CMD_EXT_SETTINGS => open_settings(app),
        #[cfg(not(target_arch = "wasm32"))]
        CMD_EXT_PERMISSIONS => crate::ext_permissions::open_window(),
        CMD_EXT_SLASH => app.palette.show("/"),
        CMD_EXT_CONTEXT_SERVERS => crate::ext_tools::open_context_servers(app),
        crate::debugger::CMD_DEBUGGER..=crate::debugger::CMD_LAST
            if crate::debugger::COMMANDS.iter().any(|(c, _)| *c == id) =>
        {
            crate::debugger::command(app, ctx, id)
        }
        CMD_EXT_THEME_BUILT_IN => set_theme(app, None),
        CMD_EXT_THEME_DEFAULT => use_default_theme(app),
        CMD_EXT_ICON_THEME_NONE => set_icon_theme(app, ctx, None),
        _ if id >= CMD_EXT_ICON_THEME_FIRST => {
            let name = app
                .extensions
                .store
                .icon_themes()
                .get((id - CMD_EXT_ICON_THEME_FIRST) as usize)
                .map(|(_, t)| t.name.clone());
            if let Some(name) = name {
                set_icon_theme(app, ctx, Some(&name));
            }
        }
        _ if id >= CMD_EXT_THEME_FIRST => {
            let name = app
                .extensions
                .store
                .themes()
                .get((id - CMD_EXT_THEME_FIRST) as usize)
                .map(|(_, _, t)| t.name.clone());
            if let Some(name) = name {
                set_theme(app, Some(&name));
            }
        }
        _ => {}
    }
}

fn set_icon_theme(app: &mut App, ctx: &egui::Context, name: Option<&str>) {
    crate::file_icons::clear(ctx);
    if let Err(e) = app.extensions.store.set_icon_theme(name) {
        app.dialogs
            .message(MENU_TITLE, format!("The icon theme was not saved: {e}"));
    }
}

/// Back to the default themes (Catppuccin Latte / Frappé), which also
/// colour the syntax in place of a Notepad++ theme.
fn use_default_theme(app: &mut App) {
    if let Err(e) = app.extensions.store.use_default_theme() {
        app.dialogs
            .message(MENU_TITLE, format!("The theme was not saved: {e}"));
    }
    if app.syntax.npp_theme.take().is_some() {
        crate::syntax::save_choice(None);
        app.syntax.reload();
    }
}

fn set_theme(app: &mut App, name: Option<&str>) {
    if let Err(e) = app.extensions.store.set_theme(name) {
        app.dialogs
            .message(MENU_TITLE, format!("The theme was not saved: {e}"));
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn install_dev(app: &mut App, _ctx: &egui::Context) {
    let Some(dir) = rfd::FileDialog::new()
        .set_title("Install Dev Extension: choose the folder with extension.toml")
        .pick_folder()
    else {
        return;
    };
    match app.extensions.store.install_dir(&dir, true) {
        Ok(id) => {
            let name = app
                .extensions
                .store
                .get(&id)
                .map_or(id.clone(), |e| e.manifest.name.clone());
            app.extensions
                .set_message(format!("Installed {name} from {}", dir.display()), false);
            app.extensions.window_open = true;
        }
        Err(e) => app.dialogs.message("Install Dev Extension", e),
    }
}

/// The browser asks for the folder; its files are packed as a downloaded
/// extension is.
#[cfg(target_arch = "wasm32")]
pub fn install_dev(app: &mut App, ctx: &egui::Context) {
    use nex_core::fs;
    crate::platform::pick_folder_then(app, ctx, |_, _, dir| {
        let root = dir.clone();
        crate::platform::web_fs::when_listed(&dir, move |app| {
            let mut paths = Vec::new();
            let mut folders = vec![root.clone()];
            while let Some(d) = folders.pop() {
                for item in fs::list(&d).unwrap_or_default() {
                    match item.dir {
                        true if fs::SKIPPED.contains(&item.name.as_str()) => {}
                        true => folders.push(item.path),
                        false => paths.push(item.path),
                    }
                }
            }
            let wanted = paths.clone();
            crate::platform::with_files(app, paths, move |app| {
                let files: Vec<_> = wanted
                    .iter()
                    .filter_map(|p| {
                        let inside = p.strip_prefix(&root).ok()?.to_path_buf();
                        Some((inside, fs::read(p).ok()?))
                    })
                    .collect();
                let store = &mut app.extensions.store;
                let done = nex_ext::archive::pack(&files).and_then(|a| install_archive(store, &a));
                match done {
                    Ok(id) => {
                        store.state.dev.insert(id.clone());
                        store.reload();
                        let name = store.get(&id).map_or(id, |e| e.manifest.name.clone());
                        let text = format!("Installed {name} from {}", root.display());
                        app.extensions.set_message(text, false);
                        app.extensions.window_open = true;
                    }
                    Err(e) => app.dialogs.message("Install Dev Extension", e),
                }
            });
        });
    });
}

/// Opens `extension-settings.json`, made from a template the first time.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn open_settings(app: &mut App) {
    let path = crate::ext_host::settings_path();
    if !path.exists() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&path, crate::ext_host::SETTINGS_TEMPLATE);
    }
    app.open_path(&path);
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn open_settings(_app: &mut App) {}

#[cfg(not(target_arch = "wasm32"))]
fn open_folder(app: &mut App) {
    let dir = app.extensions.store.installed_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        app.dialogs.message(MENU_TITLE, e.to_string());
        return;
    }
    if let Err(e) = crate::platform::open_with_system(&dir.display().to_string()) {
        app.dialogs
            .message(MENU_TITLE, format!("{}\n{e}", dir.display()));
    }
}

#[cfg(target_arch = "wasm32")]
fn open_folder(_app: &mut App) {}

// ----- the registry, off the UI thread ----------------------------------

#[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
fn start(
    ext: &mut Extensions,
    ctx: &egui::Context,
    busy: String,
    work: impl FnOnce() -> Done + Send + 'static,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(work());
        ctx.request_repaint();
    });
    ext.job = Some(rx);
    ext.busy = Some(busy);
    ext.message = None;
}

#[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
fn search(ext: &mut Extensions, ctx: &egui::Context) {
    let filter = ext.search.clone();
    let provides = ext.filter;
    start(ext, ctx, "Searching...".into(), move || {
        Done::Search(nex_ext::registry::search(&filter, provides))
    });
}

#[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
fn install(ext: &mut Extensions, ctx: &egui::Context, id: String, name: String) {
    let root = ext.store.root.clone();
    start(ext, ctx, format!("Installing {name}..."), move || {
        let mut store = Store::open(root);
        let result = nex_ext::registry::install(&mut store, &id);
        Done::Install(name, result)
    });
}

/// Installs the extensions an imported profile was used with.
#[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
pub fn install_all(app: &mut App, ctx: &egui::Context, wanted: Vec<(String, String)>) {
    let ext = &mut app.extensions;
    if wanted.is_empty() || !ext.available || ext.job.is_some() {
        return;
    }
    let root = ext.store.root.clone();
    let names: Vec<String> = wanted.iter().map(|(_, name)| name.clone()).collect();
    let names = names.join(", ");
    ext.window_open = true;
    start(ext, ctx, format!("Installing {names}..."), move || {
        let mut store = Store::open(root);
        let failed: Vec<String> = wanted
            .iter()
            .filter_map(|(id, name)| {
                let e = nex_ext::registry::install(&mut store, id).err()?;
                Some(format!("{name}: {e}"))
            })
            .collect();
        let result = if failed.is_empty() {
            Ok(String::new())
        } else {
            Err(failed.join("; "))
        };
        Done::Install(names, result)
    });
}

/// Asks the registry for the extensions that match `query`, off the UI
/// thread.
#[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
pub fn find(
    query: &'static str,
    filter: Option<Provides>,
    done: impl FnOnce(Result<Vec<nex_ext::registry::Entry>, String>) + Send + 'static,
) {
    std::thread::spawn(move || done(nex_ext::registry::search(query, filter)));
}

#[cfg(not(any(target_arch = "wasm32", feature = "registry")))]
pub fn install_all(_app: &mut App, _ctx: &egui::Context, _wanted: Vec<(String, String)>) {}

// The web app sends the requests with the browser's fetch: the registry
// answers pages of any origin.

#[cfg(target_arch = "wasm32")]
fn get(url: &str, done: impl FnOnce(Result<Vec<u8>, String>) + 'static) {
    let answered = move |status: u16, reason: String, _, _, body: Vec<u8>| {
        done(match status {
            200..=299 => Ok(body),
            0 => Err(reason),
            code => Err(format!("it answered {code} {reason}")),
        })
    };
    crate::platform::http_send("GET", url, "[]", None, true, 120_000.0, answered);
}

#[cfg(target_arch = "wasm32")]
pub fn find(
    query: &str,
    filter: Option<Provides>,
    done: impl FnOnce(Result<Vec<nex_ext::registry::Entry>, String>) + 'static,
) {
    get(&nex_ext::registry::search_url(query, filter), move |r| {
        done(r.and_then(|b| nex_ext::registry::parse_search(&String::from_utf8_lossy(&b))));
    });
}

#[cfg(target_arch = "wasm32")]
fn search(ext: &mut Extensions, ctx: &egui::Context) {
    let (tx, rx) = std::sync::mpsc::channel();
    let wake = ctx.clone();
    find(&ext.search, ext.filter, move |list| {
        let _ = tx.send(Done::Search(list));
        wake.request_repaint();
    });
    ext.job = Some(rx);
    ext.busy = Some("Searching...".into());
    ext.message = None;
}

#[cfg(target_arch = "wasm32")]
fn install(ext: &mut Extensions, ctx: &egui::Context, id: String, name: String) {
    download(ext, ctx, vec![(id, name)]);
}

/// Installs the extensions an imported profile was used with.
#[cfg(target_arch = "wasm32")]
pub fn install_all(app: &mut App, ctx: &egui::Context, wanted: Vec<(String, String)>) {
    if !wanted.is_empty() && app.extensions.job.is_none() {
        download(&mut app.extensions, ctx, wanted);
    }
}

/// Downloads extensions (id, name) at the same time, and installs them
/// once all have arrived.
#[cfg(target_arch = "wasm32")]
fn download(ext: &mut Extensions, ctx: &egui::Context, wanted: Vec<(String, String)>) {
    use std::cell::RefCell;
    use std::rc::Rc;
    let names: Vec<&str> = wanted.iter().map(|(_, n)| n.as_str()).collect();
    let names = names.join(", ");
    let (tx, rx) = std::sync::mpsc::channel();
    let arrived = Rc::new(RefCell::new(Vec::new()));
    let count = wanted.len();
    ext.busy = Some(format!("Installing {names}..."));
    ext.message = None;
    ext.job = Some(rx);
    for (id, name) in wanted {
        let (arrived, tx, names, wake) = (arrived.clone(), tx.clone(), names.clone(), ctx.clone());
        let got = move |r| {
            arrived.borrow_mut().push((name, r));
            if arrived.borrow().len() == count {
                let _ = tx.send(Done::Download(names, arrived.take()));
                wake.request_repaint();
            }
        };
        match nex_ext::registry::download_url(&id) {
            Ok(url) => get(&url, got),
            Err(e) => got(Err(e)),
        }
    }
}

/// Installs an extension from its archive, and keeps that for the next
/// visits. Returns its id.
#[cfg(target_arch = "wasm32")]
fn install_archive(store: &mut Store, archive: &[u8]) -> Result<String, String> {
    let id = store.put_archive(archive)?;
    crate::platform::web_extensions::keep(&id, archive, |why| {
        web_sys::console::warn_1(&format!("NotepadEX: the extension is not stored: {why}").into());
        STORE_FAILED.with(|f| *f.borrow_mut() = Some(why));
    });
    Ok(id)
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    /// Why the browser did not store an extension.
    static STORE_FAILED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Uninstalls an extension.
pub fn uninstall(store: &mut Store, id: &str) -> Result<(), String> {
    #[cfg(target_arch = "wasm32")]
    crate::platform::web_extensions::forget(id);
    store.uninstall(id)?;
    #[cfg(not(target_arch = "wasm32"))]
    crate::ext_permissions::forget(id);
    Ok(())
}

/// What came of the installs under way, once they are done.
#[cfg(target_arch = "wasm32")]
pub fn finished(app: &mut App) -> Option<String> {
    poll(&mut app.extensions);
    match app.extensions.job {
        Some(_) => None,
        None => Some(app.extensions.message.clone().unwrap_or_default().0),
    }
}

/// Extensions can be downloaded here.
pub fn can_install() -> bool {
    cfg!(any(target_arch = "wasm32", feature = "registry"))
}

#[cfg(any(target_arch = "wasm32", feature = "registry"))]
fn poll(ext: &mut Extensions) {
    #[cfg(target_arch = "wasm32")]
    if let Some(why) = STORE_FAILED.with(|f| f.borrow_mut().take()) {
        ext.set_message(
            format!("The browser did not store the extension: it is gone when you close this page ({why})."),
            true,
        );
    }
    let Some(rx) = &ext.job else { return };
    let Ok(done) = rx.try_recv() else { return };
    ext.job = None;
    ext.busy = None;
    match done {
        Done::Search(Ok(list)) => ext.results = Some(list),
        Done::Search(Err(e)) => ext.set_message(format!("The registry did not answer: {e}"), true),
        #[cfg(not(target_arch = "wasm32"))]
        Done::Install(name, Ok(_)) => {
            ext.store.reload();
            ext.set_message(format!("Installed {name}."), false);
        }
        #[cfg(not(target_arch = "wasm32"))]
        Done::Install(name, Err(e)) => {
            ext.store.reload();
            ext.set_message(format!("{name} was not installed: {e}"), true)
        }
        #[cfg(target_arch = "wasm32")]
        Done::Download(names, archives) => {
            let mut failed = Vec::new();
            for (name, archive) in archives {
                if let Err(e) = archive.and_then(|a| install_archive(&mut ext.store, &a)) {
                    failed.push(format!("{name} was not installed: {e}"));
                }
            }
            ext.store.reload();
            if failed.is_empty() {
                ext.set_message(format!("Installed {names}."), false);
            } else {
                ext.set_message(failed.join("\n"), true);
            }
        }
    }
}

// ----- the Zed Extensions Manager window -------------------------------------

fn chips(ui: &mut Ui, provides: &[Provides]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for p in provides {
            let (text, tip) = if p.is_supported() {
                (RichText::new(p.to_string()).small(), "Used by NotepadEX")
            } else {
                (
                    RichText::new(p.to_string()).small().weak(),
                    "Read from the extension, not used by NotepadEX yet",
                )
            };
            egui::Frame::new()
                .stroke(egui::Stroke::new(
                    1.0,
                    ui.visuals().widgets.noninteractive.bg_stroke.color,
                ))
                .corner_radius(3)
                .inner_margin(egui::Margin::symmetric(4, 0))
                .show(ui, |ui| ui.label(text))
                .response
                .on_hover_text(tip);
        }
    });
}

fn installed_page(app: &mut App, ui: &mut Ui) {
    let ext = &mut app.extensions;
    if !ext.available {
        ui.label(if crate::platform::IS_WEB {
            "Zed extensions are available in the desktop app."
        } else {
            "NotepadEX started without its extensions."
        });
        return;
    }
    let needle = ext.search.to_lowercase();
    let filter = ext.filter;
    let mut toggle = None;
    let mut remove = None;
    let mut theme = None;
    let current_theme = ext.store.theme().map(|t| t.name.clone());
    let mut icon_theme = None;
    let current_icons = ext.store.icon_theme().map(|t| t.name.clone());
    let shown: Vec<usize> = (0..ext.store.extensions.len())
        .filter(|&i| {
            let e = &ext.store.extensions[i];
            let m = &e.manifest;
            (needle.is_empty()
                || m.name.to_lowercase().contains(&needle)
                || m.id.contains(&needle)
                || m.description
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&needle))
                && filter.is_none_or(|f| m.provides().contains(&f))
        })
        .collect();
    if ext.store.extensions.is_empty() {
        ui.label("No Zed extensions are installed. Find some under Browse, or install one from a folder with Install Dev Extension.");
    } else if shown.is_empty() {
        ui.label("No installed extension matches.");
    }
    egui::ScrollArea::vertical()
        .id_salt("ext_installed")
        .max_height(360.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for i in shown {
                let e = &ext.store.extensions[i];
                let m = &e.manifest;
                ui.horizontal(|ui| {
                    let mut title = RichText::new(&m.name).strong();
                    if !e.enabled {
                        title = title.weak();
                    }
                    ui.label(title);
                    ui.label(RichText::new(format!("v{}", m.version)).weak());
                    if e.dev {
                        ui.label(RichText::new("dev").small().italics());
                    }
                    if e.builtin {
                        ui.label(RichText::new("built-in").small().italics())
                            .on_hover_text(
                                "Comes with NotepadEX: it can be disabled, not uninstalled",
                            );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !e.builtin && ui.button("Uninstall").clicked() {
                            remove = Some(m.id.clone());
                        }
                        let label = if e.enabled { "Disable" } else { "Enable" };
                        if ui.button(label).clicked() {
                            toggle = Some((m.id.clone(), !e.enabled));
                        }
                    });
                });
                if !m.authors.is_empty() {
                    ui.label(RichText::new(m.authors.join(", ")).small().weak());
                }
                if let Some(d) = &m.description {
                    ui.label(d);
                }
                chips(ui, &m.provides());
                if e.enabled {
                    for fam in &e.themes {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Themes:").small());
                            for t in &fam.themes {
                                let on = current_theme.as_deref() == Some(t.name.as_str());
                                if ui.selectable_label(on, &t.name).clicked() {
                                    theme = Some(if on { None } else { Some(t.name.clone()) });
                                }
                            }
                        });
                    }
                    for fam in &e.icon_themes {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Icon themes:").small());
                            for t in &fam.themes {
                                let on = current_icons.as_deref() == Some(t.name.as_str());
                                if ui.selectable_label(on, &t.name).clicked() {
                                    icon_theme = Some(if on { None } else { Some(t.name.clone()) });
                                }
                            }
                        });
                    }
                    if !e.languages.is_empty() {
                        let names: Vec<String> = e
                            .languages
                            .iter()
                            .map(|l| {
                                let suffixes = l.path_suffixes.join(", ");
                                if suffixes.is_empty() {
                                    l.name.clone()
                                } else {
                                    format!("{} ({suffixes})", l.name)
                                }
                            })
                            .collect();
                        ui.label(RichText::new(format!("Languages: {}", names.join("; "))).small());
                    }
                    if !m.language_servers.is_empty() {
                        let names: Vec<&str> =
                            m.language_servers.keys().map(String::as_str).collect();
                        ui.label(
                            RichText::new(format!("Language servers: {}", names.join(", ")))
                                .small()
                                .weak(),
                        );
                    }
                    if !e.snippets.is_empty() {
                        ui.label(RichText::new(format!("{} snippet(s)", e.snippets.len())).small());
                    }
                }
                // a browser starts no programs
                #[cfg(target_arch = "wasm32")]
                if m.has_wasm && !e.builtin {
                    ui.label(
                        RichText::new(
                            "Its language servers, commands and debuggers need the desktop app.",
                        )
                        .small()
                        .italics(),
                    );
                }
                #[cfg(not(target_arch = "wasm32"))]
                match crate::ext_host::status_of(&m.id) {
                    Some(nex_ext_host::HostStatus::Busy(s)) => {
                        ui.label(RichText::new(s).small().italics());
                    }
                    Some(nex_ext_host::HostStatus::Failed(s)) => {
                        ui.colored_label(ui.visuals().warn_fg_color, RichText::new(s).small());
                    }
                    _ => {}
                }
                for p in &e.problems {
                    ui.colored_label(ui.visuals().warn_fg_color, RichText::new(p).small());
                }
                ui.separator();
            }
            for (dir, why) in &ext.store.broken {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("{}: {why}", dir.display()),
                );
            }
        });
    if let Some((id, on)) = toggle {
        if let Err(e) = ext.store.set_enabled(&id, on) {
            ext.set_message(e.to_string(), true);
        }
    }
    if let Some(id) = remove {
        let name = ext
            .store
            .get(&id)
            .map_or(id.clone(), |e| e.manifest.name.clone());
        match uninstall(&mut ext.store, &id) {
            Ok(()) => ext.set_message(format!("Uninstalled {name}."), false),
            Err(e) => ext.set_message(e, true),
        }
    }
    match theme {
        Some(Some(name)) => set_theme(app, Some(&name)),
        // the theme in use clicked again: back to the default themes
        Some(None) => use_default_theme(app),
        None => {}
    }
    if let Some(name) = icon_theme {
        set_icon_theme(app, ui.ctx(), name.as_deref());
    }
}

#[cfg(any(target_arch = "wasm32", feature = "registry"))]
fn browse_page(app: &mut App, ui: &mut Ui, ctx: &egui::Context) {
    let ext = &mut app.extensions;
    if ext.results.is_none() && ext.job.is_none() && ext.message.is_none() {
        search(ext, ctx);
    }
    let mut chosen = None;
    egui::ScrollArea::vertical()
        .id_salt("ext_browse")
        .max_height(360.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let Some(list) = &ext.results else { return };
            if list.is_empty() {
                ui.label("Nothing found.");
            }
            for r in list {
                let installed = ext.store.get(&r.id).map(|e| e.manifest.version.clone());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&r.name).strong());
                    ui.label(RichText::new(format!("v{}", r.version)).weak());
                    ui.label(
                        RichText::new(format!("{} downloads", r.download_count))
                            .small()
                            .weak(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let busy = ext.job.is_some();
                        let label = match &installed {
                            None => Some("Install"),
                            Some(v) if *v != r.version => Some("Update"),
                            Some(_) => None,
                        };
                        match label {
                            Some(label) => {
                                if ui.add_enabled(!busy, egui::Button::new(label)).clicked() {
                                    chosen = Some((r.id.clone(), r.name.clone()));
                                }
                            }
                            None => {
                                ui.add_enabled(false, egui::Button::new("Installed"));
                            }
                        }
                    });
                });
                if !r.authors.is_empty() {
                    ui.label(RichText::new(r.authors.join(", ")).small().weak());
                }
                if let Some(d) = &r.description {
                    ui.label(d);
                }
                chips(ui, &r.provides());
                if !r.repository.is_empty() {
                    ui.hyperlink_to(RichText::new(&r.repository).small(), &r.repository);
                }
                ui.separator();
            }
        });
    if let Some((id, name)) = chosen {
        install(ext, ctx, id, name);
    }
}

#[cfg(not(any(target_arch = "wasm32", feature = "registry")))]
fn browse_page(_app: &mut App, ui: &mut Ui, _ctx: &egui::Context) {
    ui.label("Browsing the Zed extension registry is available in the desktop app.");
}

/// The Zed Extensions Manager window.
pub fn show(app: &mut App, ctx: &egui::Context) {
    #[cfg(any(target_arch = "wasm32", feature = "registry"))]
    poll(&mut app.extensions);
    if !app.extensions.window_open {
        return;
    }
    let mut open = true;
    let mut command = None;
    crate::os_window::simple(
        ctx,
        "extensions-manager",
        "Zed Extensions Manager",
        560.0,
        &mut open,
        |ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                let ext = &mut app.extensions;
                let before = ext.page;
                ui.selectable_value(&mut ext.page, Page::Installed, "Installed");
                ui.selectable_value(&mut ext.page, Page::Browse, "Browse");
                ui.separator();
                let field = ui.add(
                    egui::TextEdit::singleline(&mut ext.search)
                        .hint_text("Search Zed extensions")
                        .desired_width(200.0),
                );
                let old_filter = ext.filter;
                egui::ComboBox::from_id_salt("ext_filter")
                    .width(130.0)
                    .selected_text(
                        ext.filter
                            .map_or("Everything".to_string(), |p| p.to_string()),
                    )
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut ext.filter, None, "Everything");
                        for p in Provides::ALL {
                            ui.selectable_value(&mut ext.filter, Some(p), p.to_string());
                        }
                    });
                #[cfg(any(target_arch = "wasm32", feature = "registry"))]
                if ext.page == Page::Browse {
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let go = ui.button("Search").clicked();
                    if (enter || go || old_filter != ext.filter || before != ext.page)
                        && ext.job.is_none()
                    {
                        search(ext, ctx);
                    }
                }
                let _ = (field, old_filter, before);
            });
            ui.separator();
            match app.extensions.page {
                Page::Installed => installed_page(app, ui),
                Page::Browse => browse_page(app, ui, ctx),
            }
            let ext = &app.extensions;
            if let Some(busy) = &ext.busy {
                ui.horizontal(|ui| {
                    ui.busy();
                    ui.label(busy);
                });
            } else if let Some((text, error)) = &ext.message {
                let colour = if *error {
                    ui.visuals().error_fg_color
                } else {
                    ui.visuals().text_color()
                };
                ui.colored_label(colour, text);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let desktop = ext.available && !crate::platform::IS_WEB;
                if ui
                    .add_enabled(
                        ext.available && has_folders(),
                        egui::Button::new("Install Dev Extension..."),
                    )
                    .clicked()
                {
                    command = Some(CMD_EXT_INSTALL_DEV);
                }
                if ui
                    .add_enabled(desktop, egui::Button::new("Open Folder"))
                    .clicked()
                {
                    command = Some(CMD_EXT_OPEN_FOLDER);
                }
                if ui
                    .add_enabled(ext.available, egui::Button::new("Reload"))
                    .clicked()
                {
                    command = Some(CMD_EXT_RELOAD);
                }
            });
            ui.label(
                RichText::new(
                    "Zed extensions have an extension.toml and come from Zed's registry. \
                     Notepad++ plugins are separate: NPP Plug-Ins > Plugins Admin.",
                )
                .small()
                .weak(),
            );
        },
    );
    if !open {
        app.extensions.window_open = false;
    }
    if let Some(id) = command {
        run(app, ctx, id);
    }
}
