//! Beyond Notepad++: Go to File and recent folders, as in VS Code and Zed.
//!
//! Ctrl+P opens the palette on its plain-text mode, which finds the files of
//! the Folder as Workspace folders besides the open documents. The folders
//! opened as workspace are remembered (with the recent files, in
//! `file_history.txt`); File > Recent Folders and the palette's `~` mode
//! open one again as the workspace.

use crate::app::App;
use crate::palette::{FileEntry, Mode};
use crate::scroll_menu::UiExt as _;
use nex_core::fs::SKIPPED;
use std::path::{Path, PathBuf};

pub const CMD_GO_TO_FILE: i32 = 902_100;
pub const CMD_OPEN_RECENT_FOLDER: i32 = 902_101;
pub const CMD_CLEAR_RECENT_FOLDERS: i32 = 902_102;
/// File > Recent Folders: folder `n` is `ID_RECENT_FOLDER + n`.
pub const ID_RECENT_FOLDER: i32 = 902_110;
pub const MAX_RECENT_FOLDERS: usize = 15;

/// The most files Go to File lists: a home folder opened by mistake stays
/// usable.
const MAX_FILES: usize = if cfg!(target_arch = "wasm32") {
    MAX_LISTED
} else {
    500_000
};
/// The most files listed for what goes through all of them.
const MAX_LISTED: usize = 50_000;
/// A list older than this is made again when the palette opens.
const RESCAN_SECONDS: f64 = 15.0;

pub fn handles(id: i32) -> bool {
    (CMD_GO_TO_FILE..=CMD_CLEAR_RECENT_FOLDERS).contains(&id)
        || (ID_RECENT_FOLDER..ID_RECENT_FOLDER + MAX_RECENT_FOLDERS as i32).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("File: Go to File", CMD_GO_TO_FILE),
        ("File: Open Recent Folder", CMD_OPEN_RECENT_FOLDER),
        ("File: Clear Recent Folders", CMD_CLEAR_RECENT_FOLDERS),
    ]
    .into_iter()
    .map(|(l, id)| (l.to_string(), id))
}

/// The listing of the workspace's files.
#[derive(Debug, Default)]
pub struct Finder {
    /// The folders `palette.files` lists.
    roots: Vec<PathBuf>,
    /// When the list was asked for (egui time).
    asked_at: Option<f64>,
    /// The listing under way.
    #[cfg(not(target_arch = "wasm32"))]
    pending: Option<(Vec<PathBuf>, std::sync::mpsc::Receiver<Vec<FileEntry>>)>,
    /// Find in Files: which files need not be read.
    #[cfg(not(target_arch = "wasm32"))]
    index: Option<crate::search_index::SearchIndex>,
}

/// The search index of the workspace folders.
#[cfg(not(target_arch = "wasm32"))]
pub fn index(app: &mut App) -> Option<crate::search_index::SearchIndex> {
    let make = || {
        let store = crate::app::local_config_dir().join("search-index");
        crate::search_index::SearchIndex::new(store)
    };
    let index = app.finder.index.get_or_insert_with(make);
    index.set_roots(&app.panels.folders);
    Some(index.clone())
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_GO_TO_FILE => go_to_file(app),
        CMD_OPEN_RECENT_FOLDER => {
            crate::file_prefs::load(app);
            app.palette.show("~");
        }
        CMD_CLEAR_RECENT_FOLDERS => {
            crate::file_prefs::load(app);
            app.file_prefs.folders.clear();
            crate::file_prefs::store(app);
        }
        _ => {
            crate::file_prefs::load(app);
            let i = (id - ID_RECENT_FOLDER) as usize;
            if let Some(dir) = app.file_prefs.folders.get(i).cloned() {
                open_recent(app, ctx, &dir);
            }
        }
    }
}

/// Ctrl+P: the palette on documents and files, or closed again.
pub fn go_to_file(app: &mut App) {
    if app.palette.open && app.palette.mode() == Mode::Documents {
        app.palette.close();
        app.tab().view.focus = true;
    } else {
        crate::file_prefs::load(app);
        app.palette.show("");
    }
}

/// Adds a folder to Folder as Workspace, as File > Open Folder as
/// Workspace does, and remembers it.
pub fn add_folder(app: &mut App, dir: PathBuf) {
    remember(app, &dir);
    app.panels.add_folder(dir);
}

/// Puts a folder first in the recent folders.
pub fn remember(app: &mut App, dir: &Path) {
    crate::file_prefs::load(app);
    push_recent(&mut app.file_prefs.folders, dir);
    crate::file_prefs::store(app);
}

fn push_recent(list: &mut Vec<PathBuf>, dir: &Path) {
    list.retain(|d| d != dir);
    list.insert(0, dir.to_path_buf());
    list.truncate(MAX_RECENT_FOLDERS);
}

/// Opens a recent folder as the workspace, in place of the folders there
/// (as VS Code and Zed switch projects). One that is gone leaves the list.
pub fn open_recent(app: &mut App, ctx: &egui::Context, dir: &Path) {
    if crate::drives::refuses(app, dir) {
        return;
    }
    if crate::drives::is_dir(dir) != Some(true) {
        app.file_prefs.folders.retain(|d| d != dir);
        crate::file_prefs::store(app);
        app.notify(
            ctx,
            format!(
                "\"{}\" doesn't exist anymore; it is removed from the recent folders",
                dir.display()
            ),
        );
        return;
    }
    // the web app asks the browser's leave for a folder of another visit
    #[cfg(target_arch = "wasm32")]
    if crate::platform::web_fs::locked(dir) {
        crate::platform::web_fs::unlock(dir);
    }
    crate::saved_workspaces::leave(app);
    app.panels.folders.clear();
    add_folder(app, dir.to_path_buf());
    // Go to File in the new folder
    app.palette.show("");
}

/// File > Recent Folders, after Open Folder as Workspace.
pub fn recent_menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    let folders = &app.file_prefs.folders;
    ui.add_enabled_ui(!folders.is_empty(), |ui| {
        ui.scroll_menu_button("Recent Folders", |ui| {
            for (i, dir) in folders.iter().enumerate() {
                let name = dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| dir.display().to_string());
                let label = if i < 9 {
                    format!("{}: {name}", i + 1)
                } else {
                    name
                };
                if ui
                    .button(label)
                    .on_hover_text(dir.display().to_string())
                    .clicked()
                {
                    *clicked = Some(ID_RECENT_FOLDER + i as i32);
                }
            }
            ui.separator();
            if ui.button("Clear Recent Folders").clicked() {
                *clicked = Some(CMD_CLEAR_RECENT_FOLDERS);
            }
        });
    });
}

/// Once a frame: keeps the palette's files and recent folders up to date
/// while it is open on them.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    // (made with the first folder of the workspace, or the first search)
    #[cfg(not(target_arch = "wasm32"))]
    if app.finder.index.is_some() || !app.panels.folders.is_empty() {
        index(app);
    }
    if !app.palette.open {
        return;
    }
    match app.palette.mode() {
        Mode::RecentFolders => {
            crate::file_prefs::load(app);
            if app.palette.recent_folders != app.file_prefs.folders {
                app.palette.recent_folders = app.file_prefs.folders.clone();
            }
        }
        Mode::Documents => {
            if app.palette.recent_folders != app.file_prefs.folders {
                app.palette.recent_folders = app.file_prefs.folders.clone();
            }
            refresh_files(app, ctx);
        }
        _ => {}
    }
}

fn refresh_files(app: &mut App, ctx: &egui::Context) {
    let roots = app.panels.folders.clone();
    let now = ctx.input(|i| i.time);
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some((for_roots, rx)) = &app.finder.pending {
            match rx.try_recv() {
                Ok(files) => {
                    let for_roots = for_roots.clone();
                    app.finder.pending = None;
                    if for_roots == roots {
                        set_files(app, Some(files));
                        app.finder.roots = for_roots;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if *for_roots == roots {
                        return;
                    }
                    app.finder.pending = None; // the workspace changed
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    app.finder.pending = None;
                }
            }
        }
    }
    if roots.is_empty() {
        if app.palette.files.is_some() {
            set_files(app, None);
        }
        app.finder.roots.clear();
        app.palette.scanning = false;
        return;
    }
    let stale = app.finder.roots != roots
        || app
            .finder
            .asked_at
            .is_none_or(|t| now - t > RESCAN_SECONDS || now < t);
    if !stale {
        return;
    }
    app.finder.asked_at = Some(now);
    if app.finder.roots != roots {
        // the old folders' files are not shown for the new ones
        set_files(app, None);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.palette.scanning = app.palette.files.is_none();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        let list = roots.clone();
        std::thread::spawn(move || {
            let _ = tx.send(list_up_to(&list, MAX_FILES));
            ctx.request_repaint();
        });
        app.finder.pending = Some((roots, rx));
    }
    #[cfg(target_arch = "wasm32")]
    {
        // the web app's folders are listed in the background: what is
        // known so far, and again until they are done
        set_files(app, Some(list_up_to(&roots, MAX_FILES)));
        app.finder.roots = roots;
        if nex_core::fs::scanning() {
            app.palette.scanning = true;
            app.finder.asked_at = Some(now + 0.4 - RESCAN_SECONDS);
            ctx.request_repaint_after(std::time::Duration::from_millis(450));
        }
    }
}

fn set_files(app: &mut App, files: Option<Vec<FileEntry>>) {
    app.palette.scanning = false;
    if app.palette.files != files {
        app.palette.files = files;
        app.palette.files_generation += 1;
    }
}

/// The files under `roots`, sorted by path, without the folders of
/// [`SKIPPED`] and hidden folders.
pub fn list_files(roots: &[PathBuf]) -> Vec<FileEntry> {
    list_up_to(roots, MAX_LISTED)
}

/// The files a search goes through.
#[cfg(not(target_arch = "wasm32"))]
pub fn list_all(roots: &[PathBuf]) -> Vec<FileEntry> {
    list_up_to(roots, MAX_FILES)
}

/// [`list_files`], `most` of them.
fn list_up_to(roots: &[PathBuf], most: usize) -> Vec<FileEntry> {
    let mut out = Vec::new();
    let several = roots.len() > 1;
    for root in roots {
        let prefix = if several {
            let name = root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| root.display().to_string());
            format!("{name}/")
        } else {
            String::new()
        };
        // a remote folder: `find` on the server
        if let Some((server, path)) = nex_core::ssh::locate(root) {
            if !crate::platform::IS_WEB {
                remote_files(&mut out, root, &server, &path, &prefix, most);
            }
            continue;
        }
        let mut stack = vec![(root.clone(), prefix)];
        while let Some((dir, rel)) = stack.pop() {
            let Ok(entries) = nex_core::fs::list(&dir) else {
                continue;
            };
            for e in entries.into_iter().filter(|e| !e.link && !e.special) {
                let name = e.name;
                if e.dir {
                    if !name.starts_with('.') && !SKIPPED.contains(&name.as_str()) {
                        stack.push((e.path, format!("{rel}{name}/")));
                    }
                } else {
                    out.push(FileEntry::new(e.path, format!("{rel}{name}")));
                    if out.len() >= most {
                        out.sort_by(|a, b| a.rel.cmp(&b.rel));
                        return out;
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

/// The files of remote folder `path` on `server` (stand-in `root`), as
/// [`list_files`] lists local ones, in one `find` on the server.
fn remote_files(
    out: &mut Vec<FileEntry>,
    root: &Path,
    server: &nex_core::ssh::Server,
    path: &str,
    prefix: &str,
    most: usize,
) {
    let prune: Vec<String> = SKIPPED
        .iter()
        .map(|n| format!("-name {}", nex_core::ssh::quote(n)))
        .collect();
    let script = nex_core::ssh::in_dir(
        path,
        &format!(
            "find . \\( -name '.?*' -o {} \\) -prune -o -type f -print | head -n {most}",
            prune.join(" -o ")
        ),
    );
    let Ok(listing) = nex_core::ssh::run(server, &script) else {
        return;
    };
    for line in listing.lines() {
        let Some(rel) = line.strip_prefix("./") else {
            continue;
        };
        if out.len() >= most {
            break;
        }
        let mut local = root.to_path_buf();
        for seg in rel.split('/') {
            local.push(nex_core::ssh::encode_segment(seg));
        }
        out.push(FileEntry::new(local, format!("{prefix}{rel}")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::{Action, Palette};

    /// A small workspace in a temporary folder. Each test passes its own
    /// `name`, because tests run in parallel and remove their folder.
    fn tree(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("nex-finder-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for f in [
            "src/main.rs",
            "src/palette.rs",
            "src/app/mod.rs",
            "README.md",
            "target/debug/main.rs",
            ".git/config",
            "node_modules/x/index.js",
        ] {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "").unwrap();
        }
        root
    }

    #[test]
    fn lists_the_workspace_files() {
        let root = tree("list");
        let files = list_files(std::slice::from_ref(&root));
        let rel: Vec<&str> = files.iter().map(|f| f.rel.as_str()).collect();
        assert_eq!(
            rel,
            [
                "README.md",
                "src/app/mod.rs",
                "src/main.rs",
                "src/palette.rs"
            ]
        );
        assert_eq!(files[2].name_at, 4);
        // several folders: each file starts with its folder's name
        let other = root.join("src");
        let files = list_files(&[root.clone(), other]);
        let name = root.file_name().unwrap().to_string_lossy().into_owned();
        assert!(files.iter().any(|f| f.rel == format!("{name}/src/main.rs")));
        assert!(files.iter().any(|f| f.rel == "src/main.rs"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn lists_no_more_than_asked() {
        let root = tree("most");
        let files = list_up_to(std::slice::from_ref(&root), 3);
        assert_eq!(files.len(), 3);
        assert!(files.is_sorted_by(|a, b| a.rel < b.rel));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn go_to_file_matches_names_first() {
        let root = tree("match");
        let mut p = Palette::default();
        p.files = Some(list_files(std::slice::from_ref(&root)));
        p.files_generation = 1;
        let none = |_: i32| None;
        let docs = vec![(
            "main.rs".to_string(),
            // joined part by part: on Windows the open document's path
            // has backslashes only, like the listed file's
            root.join("src").join("main.rs").display().to_string(),
        )];
        p.show("");
        // the open document first, then the other files
        let rows = p.rows(&docs, 1, &none);
        assert_eq!(rows[0].action, Some(Action::Document(0)));
        assert!(rows[1].separator);
        assert_eq!(rows.len(), 4); // main.rs is not listed twice
        p.query = "pal".into();
        let rows = p.rows(&docs, 1, &none);
        assert_eq!(
            rows[0].action,
            Some(Action::File(root.join("src/palette.rs")))
        );
        assert_eq!(rows[0].label, "palette.rs");
        assert_eq!(rows[0].detail, "src");
        assert_eq!(rows[0].matched, vec![0, 1, 2]);
        // a path finds the file too
        p.query = "app/mod".into();
        let rows = p.rows(&docs, 1, &none);
        assert_eq!(
            rows[0].action,
            Some(Action::File(root.join("src/app/mod.rs")))
        );
        p.query = "zzzq".into();
        assert_eq!(p.rows(&docs, 1, &none)[0].action, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recent_folders() {
        let mut list = Vec::new();
        for i in 0..20 {
            push_recent(&mut list, Path::new(&format!("/p{i}")));
        }
        push_recent(&mut list, Path::new("/p10"));
        assert_eq!(list.len(), MAX_RECENT_FOLDERS);
        assert_eq!(list[0], PathBuf::from("/p10"));
        assert_eq!(list[1], PathBuf::from("/p19"));
        assert_eq!(list.iter().filter(|d| **d == Path::new("/p10")).count(), 1);

        let mut p = Palette::default();
        p.recent_folders = vec![PathBuf::from("/src/notepadex"), PathBuf::from("/src/zed")];
        p.show("~");
        assert_eq!(p.mode(), Mode::RecentFolders);
        let rows = p.rows(&[], 1, &|_| None);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "notepadex");
        p.query = "~zed".into();
        let rows = p.rows(&[], 1, &|_| None);
        assert_eq!(
            rows[0].action,
            Some(Action::Folder(PathBuf::from("/src/zed")))
        );
        // without a workspace, Go to File offers them
        p.show("");
        let rows = p.rows(&[], 1, &|_| None);
        assert_eq!(rows[0].action, Some(Action::SetQuery("~")));
    }
}
