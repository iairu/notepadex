//! NPP Plug-Ins > Plugins Admin and Settings > Import > Import Zed Extension(s).
//!
//! Plugins Admin manages two kinds of plugins in Notepad++'s dialog:
//!
//! * zedex extensions: the extension registry is their list (Available,
//!   Updates), the installed extensions are in Installed, and extensions
//!   that cannot be read are Incompatible;
//! * on Windows, Notepad++ plugin DLLs (crate::npp): nppPluginList is
//!   their list, as in Notepad++, and they are installed into `plugins`
//!   of the settings folder, loaded at the next start. Their ids here
//!   start with `npp:`. The ones that do what NotepadEX does itself
//!   (crate::native_for) are listed as built in, and open that instead.

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};

pub const DIALOG: &str = "IDD_PLUGINSADMIN_DLG";
const TABS: &str = "#tabs";
const LIST: &str = "#list";
/// Beyond Notepad++, for the plugin DLLs: whether one runs in a process of
/// its own. In the place next to Activate.
const APART: &str = "#apart";
const INSIDE: &str = "#inside";
/// Beyond Notepad++, for a plugin that does what NotepadEX does itself: opens
/// that, or installs the DLL all the same.
const OPEN: &str = "#open";
const ANYWAY: &str = "#anyway";
const TAB_NAMES: [&str; 4] = ["Available", "Updates", "Installed", "Incompatible"];
const AVAILABLE: usize = 0;
const UPDATES: usize = 1;
const INSTALLED: usize = 2;

/// One row of a tab: id, name, version, and the text of the box below.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    id: String,
    name: String,
    version: String,
    about: String,
}

#[cfg(any(target_arch = "wasm32", feature = "registry"))]
type Job = std::sync::mpsc::Receiver<Result<Option<Vec<nex_ext::registry::Entry>>, String>>;

#[derive(Default)]
pub struct PluginsAdmin {
    /// The registry's list, once it came.
    #[cfg(any(target_arch = "wasm32", feature = "registry"))]
    list: Option<Vec<nex_ext::registry::Entry>>,
    #[cfg(any(target_arch = "wasm32", feature = "registry"))]
    job: Option<Job>,
    /// The Zed Extensions Manager installs what was chosen here.
    #[cfg(target_arch = "wasm32")]
    installing: bool,
    /// What is going on, or went wrong, for the box below the list.
    status: Option<String>,
    /// nppPluginList, once it came (Windows).
    #[cfg(not(target_arch = "wasm32"))]
    npp_list: Option<Vec<crate::npp::list::Entry>>,
    /// Fetching nppPluginList, or installing from it: the list, or what
    /// to say when done.
    #[cfg(not(target_arch = "wasm32"))]
    npp_job: Option<std::sync::mpsc::Receiver<NppDone>>,
}

#[cfg(not(target_arch = "wasm32"))]
type NppDone = Result<Result<Vec<crate::npp::list::Entry>, String>, String>;

/// Notepad++ plugins are offered where they run.
const NPP_PLUGINS: bool = cfg!(windows);
const NPP_PREFIX: &str = "npp:";

/// The Notepad++ plugins installed: folder name, DLL.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn npp_installed() -> Vec<(String, std::path::PathBuf)> {
    if !NPP_PLUGINS {
        return Vec::new();
    }
    crate::npp::installed()
        .into_iter()
        .filter_map(|dll| {
            let folder = dll.parent()?.file_name()?.to_string_lossy().into_owned();
            Some((folder, dll))
        })
        .collect()
}

/// Fetches nppPluginList, or runs an install, off the UI thread.
#[cfg(not(target_arch = "wasm32"))]
fn npp_start(
    app: &mut App,
    ctx: &egui::Context,
    what: Option<String>,
    work: impl FnOnce() -> NppDone + Send + 'static,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(work());
        ctx.request_repaint();
    });
    app.plugins_admin.npp_job = Some(rx);
    if what.is_some() {
        app.plugins_admin.status = what;
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn npp_poll(app: &mut App) -> bool {
    let Some(rx) = &app.plugins_admin.npp_job else {
        return false;
    };
    let Ok(done) = rx.try_recv() else {
        return false;
    };
    app.plugins_admin.npp_job = None;
    match done {
        Ok(Ok(list)) => app.plugins_admin.npp_list = Some(list),
        Ok(Err(said)) => app.plugins_admin.status = Some(said),
        Err(e) => app.plugins_admin.status = Some(e),
    }
    true
}

#[cfg(target_arch = "wasm32")]
fn npp_poll(_app: &mut App) -> bool {
    false
}

/// The rows of the Notepad++ plugins for a tab.
fn npp_rows(app: &App, tab: usize) -> Vec<Row> {
    if !NPP_PLUGINS {
        return Vec::new();
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use crate::npp::list;
        let installed = npp_installed();
        let entries = app.plugins_admin.npp_list.as_deref().unwrap_or_default();
        let entry = |folder: &str| {
            entries
                .iter()
                .find(|e| e.folder.eq_ignore_ascii_case(folder))
        };
        let root = crate::npp::user_plugin_dir();
        let row = |e: &list::Entry| Row {
            id: format!("{NPP_PREFIX}{}", e.folder),
            name: e.name.clone(),
            version: e.version.clone(),
            about: about(
                &e.name,
                &e.version,
                &[e.author.clone()]
                    .into_iter()
                    .filter(|a| !a.is_empty())
                    .collect::<Vec<_>>(),
                &e.description,
                &e.homepage,
            ),
        };
        let npp = list::npp_version();
        let failures = crate::npp::failures(app);
        match tab {
            AVAILABLE => entries
                .iter()
                .filter(|e| {
                    !installed
                        .iter()
                        .any(|(f, _)| f.eq_ignore_ascii_case(&e.folder))
                })
                .filter(|e| list::compatible(&e.compatible, &npp))
                .map(|e| {
                    let mut row = row(e);
                    if let Some(n) = crate::native_for::of(&e.folder) {
                        row.about = format!(
                            "NotepadEX has this built in: {}\r\n\r\n{}",
                            n.place, row.about
                        );
                    }
                    row
                })
                .collect(),
            UPDATES => installed
                .iter()
                .filter_map(|(folder, dll)| {
                    let e = entry(folder)?;
                    let have = list::installed_version(dll)?;
                    (list::compare(&e.version, &have).is_gt()
                        && list::compatible(&e.compatible, &npp))
                    .then(|| row(e))
                })
                .collect(),
            INSTALLED => installed
                .iter()
                .filter(|(folder, dll)| {
                    !failures.iter().any(|(p, _)| p == dll) && !list::removing(&root, folder)
                })
                .map(|(folder, dll)| {
                    let version = list::installed_version(dll).unwrap_or_default();
                    let mut row = match entry(folder) {
                        Some(e) => Row { version, ..row(e) },
                        None => Row {
                            id: format!("{NPP_PREFIX}{folder}"),
                            name: folder.clone(),
                            about: format!("{folder}\r\n{}\r\n", dll.display()),
                            version,
                        },
                    };
                    if let Some(why) = crate::npp::left_out(dll) {
                        row.about = format!("{}\r\n\r\n{}", why.text(), row.about);
                    }
                    row
                })
                .collect(),
            _ => failures
                .iter()
                .map(|(dll, why)| {
                    let folder = dll
                        .parent()
                        .and_then(|p| p.file_name())
                        .map(|f| f.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    Row {
                        id: format!("{NPP_PREFIX}{folder}"),
                        name: folder.clone(),
                        version: String::new(),
                        about: format!("{folder}\r\n{why}\r\n{}", dll.display()),
                    }
                })
                .collect(),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (app, tab);
        Vec::new()
    }
}

/// The template with the tabs and the list Notepad++ makes at run time.
pub fn template() -> &'static nex_rc::Dialog {
    static T: std::sync::OnceLock<nex_rc::Dialog> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut d = crate::resources::dialog(DIALOG).clone();
        let custom = |name: &str, class: &str, x, y, w, h, styles: &[&str]| nex_rc::Control {
            kind: nex_rc::ControlKind::Custom,
            class: class.into(),
            text: String::new(),
            id_name: name.into(),
            id: 0,
            x,
            y,
            w,
            h,
            styles: styles.iter().map(|s| s.to_string()).collect(),
            not_styles: Vec::new(),
            ex_styles: Vec::new(),
        };
        // the tabs above the search, the list from under it to the
        // description
        let search = d.control("IDC_PLUGINADM_SEARCH_EDIT").map(|c| c.y);
        let edit = d.control("IDC_PLUGINADM_EDIT").map(|c| (c.x, c.y, c.w));
        let (tabs_y, list, w) = match (search, edit) {
            (Some(sy), Some((ex, ey, ew))) if sy > 16 => {
                (sy - 20, (ex, sy + 18, ey - 6 - (sy + 18)), ew)
            }
            _ => (2, (8, 38, 124), 484),
        };
        d.controls
            .push(custom(TABS, "SysTabControl32", list.0, tabs_y, w, 14, &[]));
        d.controls.push(custom(
            LIST,
            "SysListView32",
            list.0,
            list.1,
            w,
            list.2,
            &["LVS_REPORT"],
        ));
        if let Some(b) = d.control("IDC_PLUGINADM_ACTIVATE").cloned() {
            for (id, text) in [(APART, "Run Separately"), (INSIDE, "Run Inside")] {
                d.controls.push(nex_rc::Control {
                    id_name: id.into(),
                    id: 0,
                    text: text.into(),
                    x: b.x - b.w - 4,
                    ..b.clone()
                });
            }
        }
        if let Some(b) = d.control("IDC_PLUGINADM_INSTALL").cloned() {
            for (id, text, x) in [
                (OPEN, "Open Built-In", b.x),
                (ANYWAY, "Install Anyway", b.x - b.w - 4),
            ] {
                d.controls.push(nex_rc::Control {
                    id_name: id.into(),
                    id: 0,
                    text: text.into(),
                    x,
                    ..b.clone()
                });
            }
        }
        for c in &mut d.controls {
            if c.id_name == "IDC_PLUGINLIST_ADDR" {
                c.kind = nex_rc::ControlKind::Custom;
                c.class = "SysLink".into();
            }
        }
        d
    })
}

pub fn open(app: &mut App, ctx: &egui::Context) {
    let s = app.dialogs.open_generic(DIALOG);
    *s = DialogState::default();
    s.set_items(TABS, &TAB_NAMES);
    s.set_items(&format!("{LIST}#cols"), &["Plugin", "Type", "Version"]);
    s.set_items(&format!("{LIST}#widths"), &["4", "1", "1"]);
    fetch(app, ctx);
    fill(app);
}

/// What does the same as the plugin with this id, on the Available tab.
fn native_of(tab: usize, id: &str) -> Option<crate::native_for::Native> {
    (tab == AVAILABLE)
        .then(|| id.strip_prefix(NPP_PREFIX))
        .flatten()
        .and_then(crate::native_for::of)
}

impl Row {
    /// The Type column: which of the two kinds this is, or that NotepadEX
    /// does it itself.
    fn kind(&self, tab: usize) -> &'static str {
        if native_of(tab, &self.id).is_some() {
            "Built In"
        } else if self.id.starts_with(NPP_PREFIX) {
            "NPP Plug-In"
        } else {
            "Zed Extension"
        }
    }
}

/// The name in a line of the list, without the other columns.
fn name_of(line: &str) -> &str {
    line.split('\t').next().unwrap_or(line)
}

/// Asks the registry for its list, off the UI thread.
fn fetch(app: &mut App, ctx: &egui::Context) {
    #[cfg(any(target_arch = "wasm32", feature = "registry"))]
    {
        if app.plugins_admin.list.is_some() || app.plugins_admin.job.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        crate::extensions::find("", None, move |list| {
            let _ = tx.send(list.map(Some));
            ctx.request_repaint();
        });
        app.plugins_admin.job = Some(rx);
        app.plugins_admin.status = Some("Loading the plugin list...".into());
    }
    #[cfg(not(target_arch = "wasm32"))]
    if NPP_PLUGINS && app.plugins_admin.npp_list.is_none() && app.plugins_admin.npp_job.is_none() {
        npp_start(app, ctx, None, || Ok(crate::npp::list::fetch()));
    }
    #[cfg(not(any(target_arch = "wasm32", feature = "registry")))]
    {
        let _ = ctx;
        app.plugins_admin.status = Some("The plugin list is available in the desktop app.".into());
    }
}

/// Runs `work` (an install or an update) off the UI thread; the list is
/// read again when it is done.
#[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
fn start(
    app: &mut App,
    ctx: &egui::Context,
    what: String,
    work: impl FnOnce() -> Result<(), String> + Send + 'static,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(work().map(|_| None));
        ctx.request_repaint();
    });
    app.plugins_admin.job = Some(rx);
    app.plugins_admin.status = Some(what);
}

fn poll(app: &mut App) -> bool {
    #[cfg(target_arch = "wasm32")]
    if app.plugins_admin.installing {
        let Some(said) = crate::extensions::finished(app) else {
            return false;
        };
        app.plugins_admin.installing = false;
        app.plugins_admin.status = Some(said);
        return true;
    }
    #[cfg(any(target_arch = "wasm32", feature = "registry"))]
    {
        let Some(rx) = &app.plugins_admin.job else {
            return false;
        };
        let Ok(done) = rx.try_recv() else {
            return false;
        };
        app.plugins_admin.job = None;
        match done {
            Ok(Some(list)) => {
                app.plugins_admin.list = Some(list);
                app.plugins_admin.status = None;
            }
            Ok(None) => {
                app.extensions.store.reload();
                app.plugins_admin.status = Some("Done.".into());
            }
            Err(e) => app.plugins_admin.status = Some(e),
        }
        true
    }
    #[cfg(not(any(target_arch = "wasm32", feature = "registry")))]
    {
        let _ = app;
        false
    }
}

fn about(name: &str, version: &str, authors: &[String], desc: &str, repo: &str) -> String {
    let mut s = format!("{name}\r\nVersion: {version}\r\n");
    if !authors.is_empty() {
        s += &format!("Author: {}\r\n", authors.join(", "));
    }
    if !desc.is_empty() {
        s += &format!("{desc}\r\n");
    }
    if !repo.is_empty() {
        s += &format!("Homepage: {repo}\r\n");
    }
    s
}

fn rows(app: &App, tab: usize) -> Vec<Row> {
    let mut rows = extension_rows(app, tab);
    rows.extend(npp_rows(app, tab));
    rows
}

fn extension_rows(app: &App, tab: usize) -> Vec<Row> {
    let store = &app.extensions.store;
    match tab {
        INSTALLED => store
            .extensions
            .iter()
            .map(|e| {
                let m = &e.manifest;
                let state = if e.enabled { "" } else { " (deactivated)" };
                Row {
                    id: e.id().to_string(),
                    name: format!("{}{state}", m.name),
                    version: m.version.clone(),
                    about: about(
                        &m.name,
                        &m.version,
                        &m.authors,
                        m.description.as_deref().unwrap_or_default(),
                        m.repository.as_deref().unwrap_or_default(),
                    ),
                }
            })
            .collect(),
        3 => store
            .broken
            .iter()
            .map(|(dir, why)| {
                let name = dir
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                Row {
                    id: name.clone(),
                    name: name.clone(),
                    version: String::new(),
                    about: format!("{name}\r\n{why}\r\n{}", dir.display()),
                }
            })
            .collect(),
        _ => {
            #[cfg(any(target_arch = "wasm32", feature = "registry"))]
            {
                let Some(list) = &app.plugins_admin.list else {
                    return Vec::new();
                };
                list.iter()
                    .filter(|r| {
                        let installed = store.get(&r.id).map(|e| e.manifest.version.clone());
                        match tab {
                            AVAILABLE => installed.is_none(),
                            _ => installed.is_some_and(|v| v != r.version),
                        }
                    })
                    .map(|r| Row {
                        id: r.id.clone(),
                        name: r.name.clone(),
                        version: r.version.clone(),
                        about: about(
                            &r.name,
                            &r.version,
                            &r.authors,
                            r.description.as_deref().unwrap_or_default(),
                            &r.repository,
                        ),
                    })
                    .collect()
            }
            #[cfg(not(any(target_arch = "wasm32", feature = "registry")))]
            Vec::new()
        }
    }
}

fn fill(app: &mut App) {
    let tab = app
        .dialogs
        .generic_state(DIALOG)
        .and_then(|s| s.selected.get(TABS).copied())
        .unwrap_or(0);
    let rows = rows(app, tab);
    #[cfg(any(target_arch = "wasm32", feature = "registry"))]
    let count = app
        .plugins_admin
        .list
        .as_ref()
        .map(|l| l.len().to_string())
        .unwrap_or_default();
    #[cfg(not(any(target_arch = "wasm32", feature = "registry")))]
    let count = String::new();
    #[cfg(not(target_arch = "wasm32"))]
    let count = match (&app.plugins_admin.npp_list, NPP_PLUGINS) {
        (Some(l), true) => {
            let npp = format!("nppPluginList {}", l.len());
            if count.is_empty() {
                npp
            } else {
                format!("{count} + {npp}")
            }
        }
        _ => count,
    };
    let status = app.plugins_admin.status.clone();
    let Some(s) = app.dialogs.generic_state(DIALOG) else {
        return;
    };
    s.items.insert(
        LIST.into(),
        rows.iter()
            .map(|r| format!("{}\t{}\t{}", r.name, r.kind(tab), r.version))
            .collect(),
    );
    s.items
        .insert("#ids".into(), rows.iter().map(|r| r.id.clone()).collect());
    s.set_text("IDC_PLUGINLIST_VERSIONNUMBER_STATIC", count);
    let chosen: Vec<usize> = s
        .multi
        .get(LIST)
        .map(|m| m.iter().copied().filter(|&i| i < rows.len()).collect())
        .unwrap_or_default();
    let text = match (status, chosen.first()) {
        (Some(st), _) => st,
        (None, Some(&i)) => rows[i].about.clone(),
        (None, None) => String::new(),
    };
    s.set_text("IDC_PLUGINADM_EDIT", text);
    s.set_text("#tab", tab.to_string());
    let enabled = chosen
        .first()
        .and_then(|&i| match rows[i].id.strip_prefix(NPP_PREFIX) {
            Some(folder) => npp_dll(folder).map(|dll| npp_enabled(&dll)),
            None => app_enabled(&app.extensions.store, &rows[i].id),
        });
    let runs = chosen
        .first()
        .and_then(|&i| rows[i].id.strip_prefix(NPP_PREFIX))
        .and_then(npp_dll)
        .map_or("", |dll| if npp_apart(&dll) { "apart" } else { "inside" });
    // one plugin chosen that NotepadEX does itself
    let native = match chosen[..] {
        [i] => match native_of(tab, &rows[i].id) {
            Some(n) if n.command.is_some() => "open",
            Some(_) => "says",
            None => "",
        },
        _ => "",
    };
    if let Some(s) = app.dialogs.generic_state(DIALOG) {
        s.set_text("#runs", runs);
        s.set_text("#native", native);
        s.set_text(
            "#enabled",
            match enabled {
                Some(true) => "1",
                Some(false) => "0",
                None => "",
            },
        );
    }
}

/// The DLL of the Notepad++ plugin in `folder`.
fn npp_dll(folder: &str) -> Option<std::path::PathBuf> {
    npp_installed()
        .into_iter()
        .find(|(f, _)| f == folder)
        .map(|(_, dll)| dll)
}

/// Whether the next start runs a Notepad++ plugin in a process of its own.
#[cfg(not(target_arch = "wasm32"))]
fn npp_apart(dll: &std::path::Path) -> bool {
    crate::npp::runs_apart(dll)
}

#[cfg(target_arch = "wasm32")]
fn npp_apart(_dll: &std::path::Path) -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
fn npp_set_apart(dll: &std::path::Path, on: bool) -> std::io::Result<()> {
    let root = crate::npp::user_plugin_dir();
    let mut places = crate::npp::guard::places(&root);
    places.choose(dll, on);
    places.store(&root)
}

#[cfg(target_arch = "wasm32")]
fn npp_set_apart(_dll: &std::path::Path, _on: bool) -> std::io::Result<()> {
    Ok(())
}

/// Whether the next start loads a Notepad++ plugin.
#[cfg(not(target_arch = "wasm32"))]
fn npp_enabled(dll: &std::path::Path) -> bool {
    crate::npp::left_out(dll).is_none()
}

#[cfg(target_arch = "wasm32")]
fn npp_enabled(_dll: &std::path::Path) -> bool {
    true
}

#[cfg(not(target_arch = "wasm32"))]
fn npp_enable(dll: &std::path::Path, on: bool) -> std::io::Result<()> {
    use crate::npp::guard;
    let root = crate::npp::user_plugin_dir();
    if on {
        guard::allow(&root, dll)
    } else {
        guard::skip(&root, dll, guard::Why::Off)
    }
}

#[cfg(target_arch = "wasm32")]
fn npp_enable(_dll: &std::path::Path, _on: bool) -> std::io::Result<()> {
    Ok(())
}

fn app_enabled(store: &nex_ext::Store, id: &str) -> Option<bool> {
    store.get(id).map(|e| e.enabled)
}

/// The buttons of each tab, as Notepad++ shows them.
pub fn hidden(s: &DialogState) -> Vec<&'static str> {
    let tab: usize = s.text("#tab").parse().unwrap_or(0);
    let mut out = vec![
        "IDC_PLUGINADM_INSTALL",
        "IDC_PLUGINADM_UPDATE",
        "IDC_PLUGINADM_REMOVE",
        "IDC_PLUGINADM_ACTIVATE",
        "IDC_PLUGINADM_DEACTIVATE",
    ];
    // a choice for the plugin DLLs only
    if tab != INSTALLED || s.text("#runs") != "inside" {
        out.push(APART);
    }
    if tab != INSTALLED || s.text("#runs") != "apart" {
        out.push(INSIDE);
    }
    let native = s.text("#native");
    if tab != AVAILABLE || native != "open" {
        out.push(OPEN);
    }
    if tab != AVAILABLE || native.is_empty() {
        out.push(ANYWAY);
    }
    let keep: &[&str] = match tab {
        AVAILABLE if !native.is_empty() => &[],
        AVAILABLE => &["IDC_PLUGINADM_INSTALL"],
        UPDATES => &["IDC_PLUGINADM_UPDATE"],
        INSTALLED => match s.text("#enabled") {
            "0" => &["IDC_PLUGINADM_REMOVE", "IDC_PLUGINADM_ACTIVATE"],
            _ => &["IDC_PLUGINADM_REMOVE", "IDC_PLUGINADM_DEACTIVATE"],
        },
        _ => &["IDC_PLUGINADM_REMOVE"],
    };
    out.retain(|c| !keep.contains(c));
    out
}

/// What Install says of the plugins it leaves out.
fn left_out(folders: &[String]) -> String {
    let mut said = String::from("Not installed, because NotepadEX has them built in:");
    for folder in folders {
        if let Some(n) = crate::native_for::of(folder) {
            said += &format!("\r\n{folder}: {}", n.place);
        }
    }
    said
}

fn chosen_ids(s: &DialogState) -> Vec<String> {
    let ids = s.items.get("#ids").cloned().unwrap_or_default();
    s.multi
        .get(LIST)
        .map(|m| m.iter().filter_map(|&i| ids.get(i).cloned()).collect())
        .unwrap_or_default()
}

pub fn handle(app: &mut App, ctx: &egui::Context, s: &mut DialogState, ev: &DialogEvents) -> bool {
    let mut refill = poll(app) | npp_poll(app);
    if ev.changed.as_deref() == Some(TABS) {
        s.multi.insert(LIST.into(), Default::default());
        app.plugins_admin.status = None;
        refill = true;
    }
    if ev.changed.as_deref() == Some(LIST) {
        app.plugins_admin.status = None;
        refill = true;
    }
    let all = chosen_ids(s);
    let (npp_ids, ids): (Vec<String>, Vec<String>) =
        all.into_iter().partition(|id| id.starts_with(NPP_PREFIX));
    let npp_ids: Vec<String> = npp_ids
        .into_iter()
        .map(|id| id[NPP_PREFIX.len()..].to_string())
        .collect();
    if ev.clicked.as_deref() == Some(OPEN) {
        let native = npp_ids.first().and_then(|f| crate::native_for::of(f));
        if let Some(native) = native {
            app.dialogs.close_generic(DIALOG);
            crate::native_for::open(app, ctx, native);
            return true;
        }
    }
    match ev.clicked.as_deref() {
        Some("IDC_PLUGINADM_INSTALL" | "IDC_PLUGINADM_UPDATE" | ANYWAY) if !npp_ids.is_empty() => {
            // among several, what NotepadEX does itself is left out
            let clicked = ev.clicked.as_deref();
            let (built_in, npp_ids): (Vec<String>, Vec<String>) =
                npp_ids.into_iter().partition(|f| {
                    clicked == Some("IDC_PLUGINADM_INSTALL") && crate::native_for::of(f).is_some()
                });
            if npp_ids.is_empty() {
                app.plugins_admin.status = Some(left_out(&built_in));
            }
            #[cfg(not(target_arch = "wasm32"))]
            if !npp_ids.is_empty() {
                let entries: Vec<crate::npp::list::Entry> = app
                    .plugins_admin
                    .npp_list
                    .iter()
                    .flatten()
                    .filter(|e| npp_ids.iter().any(|f| f.eq_ignore_ascii_case(&e.folder)))
                    .cloned()
                    .collect();
                let root = crate::npp::user_plugin_dir();
                npp_start(app, ctx, Some("Installing...".into()), move || {
                    for e in &entries {
                        crate::npp::list::install(e, &root)?;
                    }
                    let mut said = format!(
                        "Installed {}. Restart NotepadEX to load {}.",
                        entries
                            .iter()
                            .map(|e| e.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                        if entries.len() == 1 { "it" } else { "them" }
                    );
                    if !built_in.is_empty() {
                        said = format!("{said}\r\n\r\n{}", left_out(&built_in));
                    }
                    Ok(Err(said))
                });
            }
            s.multi.insert(LIST.into(), Default::default());
            refill = true;
        }
        Some("IDC_PLUGINADM_REMOVE") if !npp_ids.is_empty() => {
            let root = crate::npp::user_plugin_dir();
            let mut kept = Vec::new();
            for folder in &npp_ids {
                if root.join(folder).is_dir() {
                    #[cfg(not(target_arch = "wasm32"))]
                    crate::npp::list::schedule(&root, folder);
                } else {
                    // next to the program: not Plugins Admin's to remove
                    kept.push(folder.clone());
                }
            }
            app.plugins_admin.status = Some(if kept.is_empty() {
                "The plugin(s) will be removed when NotepadEX restarts.".into()
            } else {
                format!(
                    "{} is in the plugins folder of the program; remove it there.",
                    kept.join(", ")
                )
            });
            s.multi.insert(LIST.into(), Default::default());
            refill = true;
        }
        Some("IDC_PLUGINADM_RESEARCH_NEXT") => {
            // the next plugin whose name holds the search text
            let needle = s.text("IDC_PLUGINADM_SEARCH_EDIT").to_lowercase();
            let names = s.items.get(LIST).cloned().unwrap_or_default();
            let from = s.selected.get(LIST).map_or(0, |i| i + 1);
            let n = names.len();
            if let Some(i) = (0..n)
                .map(|k| (from + k) % n.max(1))
                .find(|&i| name_of(&names[i]).to_lowercase().contains(&needle))
            {
                s.multi.insert(LIST.into(), [i].into());
                s.selected.insert(LIST.into(), i);
                refill = true;
            }
        }
        Some("IDC_PLUGINADM_INSTALL" | "IDC_PLUGINADM_UPDATE") if !ids.is_empty() => {
            #[cfg(target_arch = "wasm32")]
            if !app.plugins_admin.installing {
                let wanted = ids.iter().map(|id| (id.clone(), id.clone())).collect();
                crate::extensions::install_all(app, ctx, wanted);
                app.plugins_admin.installing = true;
                app.plugins_admin.status = Some("Installing...".into());
            }
            #[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
            {
                let root = app.extensions.store.root.clone();
                let ids = ids.clone();
                start(app, ctx, "Installing...".into(), move || {
                    let mut store = nex_ext::Store::open(root);
                    for id in &ids {
                        nex_ext::registry::install(&mut store, id)?;
                    }
                    Ok(())
                });
            }
            s.multi.insert(LIST.into(), Default::default());
            refill = true;
        }
        Some("IDC_PLUGINADM_REMOVE") if !ids.is_empty() => {
            let mut errors = Vec::new();
            for id in &ids {
                if let Err(e) = crate::extensions::uninstall(&mut app.extensions.store, id) {
                    errors.push(format!("{id}: {e}"));
                }
            }
            app.plugins_admin.status = (!errors.is_empty()).then(|| errors.join("\r\n"));
            s.multi.insert(LIST.into(), Default::default());
            refill = true;
        }
        Some(b @ ("IDC_PLUGINADM_ACTIVATE" | "IDC_PLUGINADM_DEACTIVATE")) => {
            let on = b == "IDC_PLUGINADM_ACTIVATE";
            for id in &ids {
                if let Err(e) = app.extensions.store.set_enabled(id, on) {
                    app.plugins_admin.status = Some(e.to_string());
                }
            }
            // a DLL stays loaded until NotepadEX ends
            for dll in npp_ids.iter().filter_map(|f| npp_dll(f)) {
                app.plugins_admin.status = Some(match npp_enable(&dll, on) {
                    Ok(()) => "Restart NotepadEX for this to take effect.".into(),
                    Err(e) => e.to_string(),
                });
            }
            refill = true;
        }
        Some(b @ (APART | INSIDE)) => {
            for dll in npp_ids.iter().filter_map(|f| npp_dll(f)) {
                app.plugins_admin.status = Some(match npp_set_apart(&dll, b == APART) {
                    Ok(()) if b == APART => "From the next start on, a crash of this plugin does not close NotepadEX. If the plugin then misses something, choose Run Inside again.".into(),
                    Ok(()) => "From the next start on, this plugin runs inside NotepadEX. A crash of it closes NotepadEX, too, and File > Program Access cannot limit it.".into(),
                    Err(e) => e.to_string(),
                });
            }
            refill = true;
        }
        Some("IDC_PLUGINLIST_ADDR") => {
            let _ = crate::platform::open_url(ctx, "https://zed.dev/extensions");
        }
        _ => {}
    }
    if refill || ev.changed.is_some() {
        let keep = (s.selected.get(TABS).copied(), s.multi.get(LIST).cloned());
        if let Some(slot) = app.dialogs.generic_state(DIALOG) {
            *slot = s.clone();
        }
        fill(app);
        if let Some(slot) = app.dialogs.generic_state(DIALOG) {
            let mut fresh = std::mem::take(slot);
            if let Some(t) = keep.0 {
                fresh.selected.insert(TABS.into(), t);
            }
            if let Some(m) = keep.1 {
                fresh.multi.insert(LIST.into(), m);
            }
            *s = fresh;
        }
    }
    false
}

/// Settings > Import > Import Zed Extension(s)...: an extension from its folder.
pub fn import(app: &mut App, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(dir) = rfd::FileDialog::new()
            .set_title("Import Zed extension(s): choose the folder with extension.toml")
            .pick_folder()
        else {
            return;
        };
        match app.extensions.store.install_dir(&dir, false) {
            Ok(id) => {
                let name = app
                    .extensions
                    .store
                    .get(&id)
                    .map_or(id.clone(), |e| e.manifest.name.clone());
                app.notify(ctx, format!("Imported {name}"));
            }
            Err(e) => app.dialogs.message("Import Zed extension(s)", e),
        }
    }
    #[cfg(target_arch = "wasm32")]
    crate::extensions::install_dev(app, ctx);
}
