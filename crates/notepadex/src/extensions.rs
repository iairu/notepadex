//! Extensions: the zedex (Zed) extensions installed into NotepadEX, with
//! the Zed Extensions menu and the Zed Extensions Manager.
//!
//! Extensions have their own menu, window and folder (see the `nex-ext`
//! crate). Plugins Admin manages the same extensions in Notepad++'s dialog
//! (crate::plugins_admin); the Plugins menu also holds the plugins
//! Notepad++ ships with (crate::bundled_plugins).

use crate::app::App;
use crate::ext_host::HostStatus;
use crate::ext_review::{self, Review};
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

/// What came of extensions that were downloaded.
#[cfg(any(target_arch = "wasm32", feature = "registry"))]
#[derive(Default)]
struct Arrived {
    installed: Vec<String>,
    /// Those that change something: the user looks at it first.
    reviews: Vec<Review>,
    failed: Vec<String>,
}

#[cfg(any(target_arch = "wasm32", feature = "registry"))]
impl Arrived {
    fn take(&mut self, store: &mut Store, id: &str, name: String, got: Result<Vec<u8>, String>) {
        let pending = got.and_then(|archive| prepare(store, Some(id), archive));
        let done = pending.and_then(|p| match Review::install(Box::new(p)) {
            Ok(review) => {
                self.reviews.push(review);
                Ok(false)
            }
            Err(new) => apply(store, *new).map(|()| true),
        });
        match done {
            Ok(true) => self.installed.push(name),
            Ok(false) => {}
            Err(e) => self.failed.push(format!("{name} was not installed: {e}")),
        }
    }
}

#[cfg(any(target_arch = "wasm32", feature = "registry"))]
enum Done {
    Search(Result<Vec<nex_ext::registry::Entry>, String>),
    #[cfg(not(target_arch = "wasm32"))]
    Install(Arrived),
    /// The archives of extensions, by id and name (the web app).
    #[cfg(target_arch = "wasm32")]
    Download(Vec<(String, String, Result<Vec<u8>, String>)>),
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
    /// Updates that wait for the user's answer, the one shown first.
    reviews: Vec<Review>,
    /// The extension whose details are shown, and they.
    details: Option<(String, Vec<(String, bool)>)>,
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
    let mut store = Store::default();
    store.root = root;
    store.profile = crate::profiles::store_choices();
    store.tidy();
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
            reviews: Vec::new(),
            details: None,
            applied: None,
        }
    }

    pub(crate) fn set_message(&mut self, text: impl Into<String>, error: bool) {
        self.message = Some((text.into(), error));
        // they may be of another version now
        self.details = None;
    }

    /// Takes the question to show.
    pub(crate) fn next_review(&mut self) -> Option<Review> {
        (!self.reviews.is_empty()).then(|| self.reviews.remove(0))
    }

    /// Puts it back: there is no answer yet.
    pub(crate) fn keep_review(&mut self, review: Review) {
        self.reviews.insert(0, review);
    }

    /// Asks about an extension; an older question about it is void.
    fn ask(&mut self, review: Review) {
        // (its files are gone already: the new ones took their place)
        self.reviews.retain(|r| r.id() != review.id());
        self.reviews.push(review);
    }
}

/// Makes the window use the chosen extension theme, or else the theme of
/// Preferences > Dark Mode (`mode`).
pub fn sync_theme(app: &mut App, ctx: &egui::Context, mode: Mode) {
    // which default theme: Catppuccin Frappé in dark mode, Latte in light
    app.extensions.store.dark = mode != Mode::Light;
    app.extensions.store.high_contrast = app.dialogs.high_contrast();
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
        item(ui, CMD_EXT_SETTINGS, "Extension Settings", ext.available);
        item(
            ui,
            CMD_EXT_PERMISSIONS,
            "Extension Permissions...",
            ext.available,
        );
        ui.separator();
        item(ui, CMD_EXT_SLASH, "Slash Commands...", ext.available);
        item(
            ui,
            CMD_EXT_CONTEXT_SERVERS,
            "Context Servers...",
            ext.available,
        );
        crate::debugger::menu(app, ui, clicked);
        ui.separator();
        ui.scroll_menu_button(crate::native_lang::ui("Theme").as_ref(), |ui| {
            if ext.store.high_contrast {
                // they show again without it
                ui.weak(crate::native_lang::ui("High Contrast (Preferences > Dark Mode)"));
                ui.separator();
            }
            let current = ext.store.chosen_theme().map(|t| t.name.as_str());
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
            crate::ext_host::unload_all();
            let n = app.extensions.store.extensions.len();
            app.notify(ctx, format!("{n} Zed extension(s) loaded"));
        }
        CMD_EXT_SETTINGS => open_settings(app),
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
            app.extensions.set_message(
                crate::said!("Installed {name} from {}", dir.display()),
                false,
            );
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
                let done = nex_ext::archive::pack(&files).and_then(|a| {
                    let pending = prepare(store, None, a)?;
                    let id = pending.id.clone();
                    apply(store, pending.dev())?;
                    Ok(id)
                });
                match done {
                    Ok(id) => {
                        let name = store.get(&id).map_or(id, |e| e.manifest.name.clone());
                        let text = crate::said!("Installed {name} from {}", root.display());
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
pub(crate) fn open_settings(app: &mut App) {
    let path = crate::ext_host::settings_path();
    crate::notes::open_or_make(app, &path, crate::ext_host::SETTINGS_TEMPLATE);
}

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
    start(
        ext,
        ctx,
        crate::native_lang::ui("Searching...").into_owned(),
        move || Done::Search(nex_ext::registry::search(&filter, provides)),
    );
}

#[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
fn install(ext: &mut Extensions, ctx: &egui::Context, wanted: Vec<(String, String)>) {
    let root = ext.store.root.clone();
    let names: Vec<&str> = wanted.iter().map(|(_, name)| name.as_str()).collect();
    let busy = crate::said!("Downloading {}...", names.join(", "));
    start(ext, ctx, busy, move || {
        let mut store = Store::open(root);
        let mut arrived = Arrived::default();
        for (id, name) in wanted {
            let got = nex_ext::registry::download(&id);
            arrived.take(&mut store, &id, name, got);
        }
        Done::Install(arrived)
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

/// Downloads extensions (id, name) and installs them; updates wait for the
/// user's answer.
#[cfg(any(target_arch = "wasm32", feature = "registry"))]
pub fn install_all(app: &mut App, ctx: &egui::Context, wanted: Vec<(String, String)>) {
    let ext = &mut app.extensions;
    if !wanted.is_empty() && ext.available && ext.job.is_none() {
        install(ext, ctx, wanted);
    }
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
            code => Err(crate::said!("it answered {code} {reason}")),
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
    ext.busy = Some(crate::native_lang::ui("Searching...").into_owned());
    ext.message = None;
}

/// Downloads extensions (id, name) at the same time, and installs them
/// once all have arrived.
#[cfg(target_arch = "wasm32")]
fn install(ext: &mut Extensions, ctx: &egui::Context, wanted: Vec<(String, String)>) {
    use std::cell::RefCell;
    use std::rc::Rc;
    let names: Vec<&str> = wanted.iter().map(|(_, n)| n.as_str()).collect();
    ext.busy = Some(crate::said!("Downloading {}...", names.join(", ")));
    let (tx, rx) = std::sync::mpsc::channel();
    let arrived = Rc::new(RefCell::new(Vec::new()));
    let count = wanted.len();
    ext.message = None;
    ext.job = Some(rx);
    for (id, name) in wanted {
        let (arrived, tx, wake, wanted) = (arrived.clone(), tx.clone(), ctx.clone(), id.clone());
        let got = move |r| {
            arrived.borrow_mut().push((wanted, name, r));
            if arrived.borrow().len() == count {
                let _ = tx.send(Done::Download(arrived.take()));
                wake.request_repaint();
            }
        };
        match nex_ext::registry::download_url(&id) {
            Ok(url) => get(&url, got),
            Err(e) => got(Err(e)),
        }
    }
}

/// Unpacks an archive and compares it with what is installed.
#[cfg(any(target_arch = "wasm32", feature = "registry"))]
fn prepare(
    store: &Store,
    wanted: Option<&str>,
    archive: Vec<u8>,
) -> Result<nex_ext::Pending, String> {
    let pending = store.prepare(wanted, &archive)?;
    #[cfg(target_arch = "wasm32")]
    ARCHIVES.with(|a| a.borrow_mut().insert(pending.id.clone(), archive));
    Ok(pending)
}

/// Installs what [`prepare`] unpacked.
pub(crate) fn apply(store: &mut Store, pending: nex_ext::Pending) -> Result<(), String> {
    let id = pending.id.clone();
    let kept = store.apply(pending)?;
    changed(&id);
    #[cfg(target_arch = "wasm32")]
    if let Some(archive) = ARCHIVES.with(|a| a.borrow_mut().remove(&id)) {
        // for the next visits
        crate::platform::web_extensions::keep(&id, &archive, kept, not_stored);
    }
    let _ = kept;
    Ok(())
}

/// Throws away what [`prepare`] unpacked.
pub(crate) fn discard(store: &Store, pending: &nex_ext::Pending) {
    store.discard(pending);
    #[cfg(target_arch = "wasm32")]
    ARCHIVES.with(|a| a.borrow_mut().remove(&pending.id));
}

/// Swaps an extension with its previous version.
pub(crate) fn go_back(store: &mut Store, id: &str) -> Result<(), String> {
    store.go_back(id)?;
    changed(id);
    #[cfg(target_arch = "wasm32")]
    crate::platform::web_extensions::swap(id, not_stored);
    Ok(())
}

/// The code of an extension that is replaced must not go on running.
fn changed(id: &str) {
    crate::ext_host::unload(id);
}

#[cfg(target_arch = "wasm32")]
fn not_stored(why: String) {
    web_sys::console::warn_1(&format!("NotepadEX: the extension is not stored: {why}").into());
    STORE_FAILED.with(|f| *f.borrow_mut() = Some(why));
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    /// What was downloaded and is not installed yet, by extension id.
    static ARCHIVES: std::cell::RefCell<std::collections::HashMap<String, Vec<u8>>> = Default::default();
    /// Why the browser did not store an extension.
    static STORE_FAILED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Uninstalls an extension.
pub fn uninstall(store: &mut Store, id: &str) -> Result<(), String> {
    #[cfg(target_arch = "wasm32")]
    {
        crate::platform::web_extensions::forget(id);
        let has_code = store.get(id).is_some_and(|e| e.manifest.has_wasm);
        crate::ext_host::forget(id, has_code);
    }
    store.uninstall(id)?;
    changed(id);
    crate::ext_permissions::forget(id);
    Ok(())
}

/// What came of the installs under way, once they are done.
pub fn finished(app: &mut App) -> Option<String> {
    #[cfg(any(target_arch = "wasm32", feature = "registry"))]
    {
        poll(&mut app.extensions);
        if app.extensions.job.is_some() {
            return None;
        }
    }
    Some(app.extensions.message.clone().unwrap_or_default().0)
}

/// What is being searched or downloaded.
pub fn busy(ext: &Extensions) -> Option<String> {
    ext.busy.clone()
}

/// Opens the manager with the extensions that have a language server and
/// match `text`.
pub fn browse(app: &mut App, text: &str) {
    let ext = &mut app.extensions;
    ext.window_open = true;
    ext.page = Page::Browse;
    ext.search = text.into();
    ext.filter = Some(Provides::LanguageServers);
    // (it searches when it has neither)
    ext.message = None;
    #[cfg(any(target_arch = "wasm32", feature = "registry"))]
    {
        ext.results = None;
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
        Done::Install(arrived) => take_arrived(ext, arrived),
        #[cfg(target_arch = "wasm32")]
        Done::Download(archives) => {
            let mut arrived = Arrived::default();
            for (id, name, got) in archives {
                arrived.take(&mut ext.store, &id, name, got);
            }
            take_arrived(ext, arrived);
        }
    }
}

/// Says what was installed, and asks about the rest.
#[cfg(any(target_arch = "wasm32", feature = "registry"))]
fn take_arrived(ext: &mut Extensions, arrived: Arrived) {
    ext.store.reload();
    let mut said = Vec::new();
    if !arrived.installed.is_empty() {
        said.push(crate::said!("Installed {}.", arrived.installed.join(", ")));
    }
    if !arrived.reviews.is_empty() {
        said.push("Look at what changes before it is installed.".into());
    }
    let error = !arrived.failed.is_empty();
    said.extend(arrived.failed);
    ext.set_message(said.join("\n"), error);
    for review in arrived.reviews {
        ext.ask(review);
    }
}

// ----- the Zed Extensions Manager window -------------------------------------

fn chips(ui: &mut Ui, provides: &[Provides]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for p in provides {
            let (text, tip) = if p.is_supported() {
                (
                    RichText::new(crate::native_lang::ui(&p.to_string())).small(),
                    "Used by NotepadEX",
                )
            } else {
                (
                    RichText::new(crate::native_lang::ui(&p.to_string()))
                        .small()
                        .weak(),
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
    let mut back = None;
    let mut details = None;
    let mut theme = None;
    let current_theme = ext.store.chosen_theme().map(|t| t.name.clone());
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
                        let shown = ext.details.as_ref().is_some_and(|(id, _)| *id == m.id);
                        if !e.builtin
                            && ui
                                .selectable_label(shown, "Details")
                                .on_hover_text("When and from where it was installed, and whether its files are still the same")
                                .clicked()
                        {
                            details = Some((!shown).then(|| m.id.clone()));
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
                if ext_review::previous(ui, e, &ext.store) {
                    back = Some(m.id.clone());
                }
                if let Some((_, lines)) = ext.details.as_ref().filter(|(id, _)| *id == m.id) {
                    ext_review::show_details(ui, lines);
                }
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
                        ui.label(RichText::new(crate::said!("Languages: {}", names.join("; "))).small());
                    }
                    if !m.language_servers.is_empty() {
                        let names: Vec<&str> =
                            m.language_servers.keys().map(String::as_str).collect();
                        ui.label(
                            RichText::new(crate::said!("Language servers: {}", names.join(", ")))
                                .small()
                                .weak(),
                        );
                    }
                    if !e.snippets.is_empty() {
                        ui.label(RichText::new(crate::said!("{} snippet(s)", e.snippets.len())).small());
                    }
                }
                match crate::ext_host::status_of(&m.id) {
                    Some(HostStatus::Busy(s)) => {
                        ui.label(RichText::new(s).small().italics());
                    }
                    Some(HostStatus::Failed(s)) => {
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
    if let Some(shown) = details {
        ext.details = shown.map(|id| {
            let lines = ext_review::details(&ext.store, &id);
            (id, lines)
        });
    }
    if let Some(id) = back {
        match ext.store.review_back(&id) {
            Ok(changes) => ext.ask(Review::back(changes)),
            Err(e) => ext.set_message(e, true),
        }
    }
    if let Some(id) = remove {
        let name = ext
            .store
            .get(&id)
            .map_or(id.clone(), |e| e.manifest.name.clone());
        match uninstall(&mut ext.store, &id) {
            Ok(()) => ext.set_message(crate::said!("Uninstalled {name}."), false),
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
                        RichText::new(crate::said!("{} downloads", r.download_count))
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
        install(ext, ctx, vec![(id, name)]);
    }
}

#[cfg(not(any(target_arch = "wasm32", feature = "registry")))]
fn browse_page(_app: &mut App, ui: &mut Ui, _ctx: &egui::Context) {
    ui.label("Browsing the Zed extension registry is available in the desktop app.");
}

/// The Zed Extensions Manager window, and the questions before an update.
pub fn show(app: &mut App, ctx: &egui::Context) {
    #[cfg(any(target_arch = "wasm32", feature = "registry"))]
    poll(&mut app.extensions);
    manager(app, ctx);
    // over the manager
    ext_review::frame(app, ctx);
}

fn manager(app: &mut App, ctx: &egui::Context) {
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
            ui.set_width(crate::narrow::width(ui.ctx(), 560.0));
            crate::narrow::row(ui, |ui| {
                let ext = &mut app.extensions;
                let before = ext.page;
                ui.selectable_value(&mut ext.page, Page::Installed, "Installed");
                ui.selectable_value(&mut ext.page, Page::Browse, "Browse");
                ui.separator();
                let field = ui.add(
                    egui::TextEdit::singleline(&mut ext.search)
                        .hint_text("Search Zed extensions")
                        .desired_width(crate::narrow::field(ui.ctx(), 200.0)),
                );
                let old_filter = ext.filter;
                egui::ComboBox::from_id_salt("ext_filter")
                    .width(130.0)
                    .selected_text(
                        ext.filter
                            .map_or(crate::native_lang::ui("Everything").into_owned(), |p| {
                                crate::native_lang::ui(&p.to_string()).into_owned()
                            }),
                    )
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut ext.filter, None, "Everything");
                        for p in Provides::ALL {
                            ui.selectable_value(
                                &mut ext.filter,
                                Some(p),
                                crate::native_lang::ui(&p.to_string()),
                            );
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
                     Notepad++ plugins are separate: Plugins > Plugins Admin.",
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
