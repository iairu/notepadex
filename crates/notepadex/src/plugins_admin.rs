//! Plugins > Plugins Admin and Settings > Import > Import plugin(s).
//!
//! NotepadEX is extended by zedex extensions rather than Windows plugin
//! DLLs, so Plugins Admin manages those, in Notepad++'s dialog: the
//! extension registry is the plugin list (Available, Updates), the
//! installed extensions are the Installed tab, and extensions that cannot
//! be read are Incompatible.

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};

pub const DIALOG: &str = "IDD_PLUGINSADMIN_DLG";
const TABS: &str = "#tabs";
const LIST: &str = "#list";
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

#[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
type Job = std::sync::mpsc::Receiver<Result<Option<Vec<nex_ext::registry::Entry>>, String>>;

#[derive(Default)]
pub struct PluginsAdmin {
    /// The registry's list, once it came.
    #[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
    list: Option<Vec<nex_ext::registry::Entry>>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
    job: Option<Job>,
    /// What is going on, or went wrong, for the box below the list.
    status: Option<String>,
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
        d.controls
            .push(custom(TABS, "SysTabControl32", 8, 2, 484, 12, &[]));
        d.controls.push(custom(
            LIST,
            "SysListView32",
            8,
            38,
            484,
            124,
            &["LVS_REPORT"],
        ));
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
    s.set_items(&format!("{LIST}#cols"), &["Plugin", "Version"]);
    s.set_items(&format!("{LIST}#widths"), &["4", "1"]);
    fetch(app, ctx);
    fill(app);
}

/// Asks the registry for its list, off the UI thread.
fn fetch(app: &mut App, ctx: &egui::Context) {
    #[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
    {
        if app.plugins_admin.list.is_some() || app.plugins_admin.job.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(nex_ext::registry::search("", None).map(Some));
            ctx.request_repaint();
        });
        app.plugins_admin.job = Some(rx);
        app.plugins_admin.status = Some("Loading the plugin list...".into());
    }
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "registry")))]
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
    #[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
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
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "registry")))]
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
            #[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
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
            #[cfg(not(all(not(target_arch = "wasm32"), feature = "registry")))]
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
    #[cfg(all(not(target_arch = "wasm32"), feature = "registry"))]
    let count = app
        .plugins_admin
        .list
        .as_ref()
        .map(|l| l.len().to_string())
        .unwrap_or_default();
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "registry")))]
    let count = String::new();
    let status = app.plugins_admin.status.clone();
    let Some(s) = app.dialogs.generic_state(DIALOG) else {
        return;
    };
    s.items.insert(
        LIST.into(),
        rows.iter()
            .map(|r| format!("{}\t{}", r.name, r.version))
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
        .and_then(|&i| app_enabled(&app.extensions.store, &rows[i].id));
    if let Some(s) = app.dialogs.generic_state(DIALOG) {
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
    let keep: &[&str] = match tab {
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

fn chosen_ids(s: &DialogState) -> Vec<String> {
    let ids = s.items.get("#ids").cloned().unwrap_or_default();
    s.multi
        .get(LIST)
        .map(|m| m.iter().filter_map(|&i| ids.get(i).cloned()).collect())
        .unwrap_or_default()
}

pub fn handle(app: &mut App, ctx: &egui::Context, s: &mut DialogState, ev: &DialogEvents) -> bool {
    let mut refill = poll(app);
    if ev.changed.as_deref() == Some(TABS) {
        s.multi.insert(LIST.into(), Default::default());
        app.plugins_admin.status = None;
        refill = true;
    }
    if ev.changed.as_deref() == Some(LIST) {
        app.plugins_admin.status = None;
        refill = true;
    }
    let ids = chosen_ids(s);
    match ev.clicked.as_deref() {
        Some("IDC_PLUGINADM_RESEARCH_NEXT") => {
            // the next plugin whose name holds the search text
            let needle = s.text("IDC_PLUGINADM_SEARCH_EDIT").to_lowercase();
            let names = s.items.get(LIST).cloned().unwrap_or_default();
            let from = s.selected.get(LIST).map_or(0, |i| i + 1);
            let n = names.len();
            if let Some(i) = (0..n)
                .map(|k| (from + k) % n.max(1))
                .find(|&i| names[i].to_lowercase().contains(&needle))
            {
                s.multi.insert(LIST.into(), [i].into());
                s.selected.insert(LIST.into(), i);
                refill = true;
            }
        }
        Some("IDC_PLUGINADM_INSTALL" | "IDC_PLUGINADM_UPDATE") if !ids.is_empty() => {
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
                if let Err(e) = app.extensions.store.uninstall(id) {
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

/// Settings > Import > Import plugin(s)...: an extension from its folder.
pub fn import(app: &mut App, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(dir) = rfd::FileDialog::new()
            .set_title("Import plugin(s): choose the folder with extension.toml")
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
            Err(e) => app.dialogs.message("Import plugin(s)", e),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        app.dialogs.message(
            "Import plugin(s)",
            "Plugins (extensions) are imported in the desktop app.",
        );
    }
}
