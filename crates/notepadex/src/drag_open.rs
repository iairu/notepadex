//! Opens what is dropped on the editor: a file or a whole folder dragged
//! there from the Explorer's tree, and the folders dropped onto the window
//! when Preferences > Default Directory opens their files.
//!
//! A folder stands for every file in it and in its subfolders. When these
//! are more than [`MANY`], Notepad++'s question comes first.

use crate::app::App;
use crate::folder_ops::Dragged;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// More files than this are asked about, as in Notepad++.
pub const MANY: usize = 200;

/// Which files of a folder count.
#[derive(Clone, Copy)]
pub struct Which {
    /// Those whose names, or whose folders' names, begin with a dot.
    pub hidden: bool,
    /// Links, and what is in the folders they lead to.
    pub links: bool,
}

/// The files that wait for the answer to "Are you sure you want to open
/// them?".
#[derive(Default)]
pub struct Question(Option<Vec<PathBuf>>);

#[cfg(test)]
impl Question {
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }
}

/// Every frame, after the views are drawn: something of the tree held over
/// them, or dropped there.
pub fn over_editor(app: &mut App, ctx: &egui::Context) {
    if !egui::DragAndDrop::has_payload_of_type::<Dragged>(ctx) {
        return;
    }
    let Some(p) = ctx.pointer_interact_pos() else {
        return;
    };
    // a panel or a window that floats over the editor
    if ctx
        .layer_id_at(p)
        .is_some_and(|l| l.order != egui::Order::Background)
    {
        return;
    }
    let bar = app.single_tab_bar();
    let pane = (app.views.panes.iter())
        .find(|pane| pane.rect.contains(p) || bar.contains(p))
        .copied();
    let Some(pane) = pane else {
        return;
    };
    app.paint_drop(ctx, pane.rect);
    if !ctx.input(|i| i.pointer.any_released()) {
        return;
    }
    let Some(dragged) = egui::DragAndDrop::take_payload::<Dragged>(ctx) else {
        return;
    };
    // the files open in the view they are dropped on
    if let Some(index) = crate::views::shown_in(app, pane.view) {
        if index != app.active {
            app.activate(index);
        }
    }
    open(app, ctx, dragged.path.clone());
}

/// Opens the file `path`, or the files of the folder `path` that the
/// Explorer's tree shows.
fn open(app: &mut App, ctx: &egui::Context, path: PathBuf) {
    let which = Which {
        hidden: false,
        // Preferences > MISC. > "Allow loading symlinks in Folder as
        // Workspace panel"
        links: app
            .dialogs
            .preference_page("MISC.")
            .checked("IDC_CHECK_ALOOWSIMLINKFAW"),
    };
    #[cfg(target_arch = "wasm32")]
    {
        if nex_core::fs::is_dir(&path) {
            once_listed(ctx.clone(), path, which);
        } else {
            app.open_path(&path);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let name = name_of(&path);
        let looking = format!("Looking for the files in \"{name}\"...");
        let shown = ctx.clone();
        let done = std::rc::Rc::new(std::cell::Cell::new(false));
        let is_done = done.clone();
        // (it can be on a slow drive, or a server)
        let look = move || match files_of(&path, which) {
            Ok(Some(files)) => Ok((files, true)),
            Ok(None) => Ok((vec![path], false)),
            Err(e) => Err(e),
        };
        crate::opening::aside(app, look, move |app, found| {
            is_done.set(true);
            match found {
                Ok((files, true)) => found_in(app, &shown, &name, files),
                Ok((files, false)) => crate::opening::open_all(app, files),
                Err(e) => app.notify(&shown, e),
            }
        });
        if !done.get() {
            app.notify(ctx, looking);
        }
    }
}

/// The web app: the browser lists the folder, a level at a time.
#[cfg(target_arch = "wasm32")]
fn once_listed(ctx: egui::Context, dir: PathBuf, which: Which) {
    crate::platform::web_fs::when_listed(&dir.clone(), move |app| {
        let files = files_in(&dir, which);
        if nex_core::fs::scanning() {
            once_listed(ctx, dir, which);
        } else {
            found_in(app, &ctx, &name_of(&dir), files);
        }
    });
}

/// The files of the folder `path`; none when it is a file.
#[cfg(not(target_arch = "wasm32"))]
fn files_of(path: &Path, which: Which) -> Result<Option<Vec<PathBuf>>, String> {
    if !nex_core::fs::is_dir(path) {
        return Ok(None);
    }
    let Some((server, folder)) = nex_core::ssh::locate(path) else {
        return Ok(Some(files_in(path, which)));
    };
    // a folder of a server: its stand-in here has only what was opened
    let tree = crate::remote::Tree {
        server,
        path: folder,
        dir: path.to_path_buf(),
        filters: String::new(),
        recursive: true,
        hidden: which.hidden,
    };
    let mut files = tree.files()?;
    files.retain(|f| which.hidden || !name_of(f).starts_with('.'));
    Ok(Some(files))
}

fn found_in(app: &mut App, ctx: &egui::Context, name: &str, files: Vec<PathBuf>) {
    if files.is_empty() {
        app.notify(ctx, format!("There are no files to open in \"{name}\""));
    } else {
        open_or_ask(app, files);
    }
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Every file under `dir`, subfolders included, by path. A folder is gone
/// through once, however many links lead to it, and a link back to a folder
/// it is in is not followed.
pub fn files_in(dir: &Path, which: Which) -> Vec<PathBuf> {
    let real = |p: &Path| nex_core::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let top = real(dir);
    let mut seen = HashSet::from([top.clone()]);
    let mut out = Vec::new();
    // each folder as it is reached, and without links
    let mut folders = vec![(dir.to_path_buf(), top.clone())];
    // links come last: a folder is found in its own place first
    let mut links: Vec<PathBuf> = Vec::new();
    loop {
        let (dir, at) = match folders.pop() {
            Some(f) => f,
            None => {
                let Some(link) = links.pop() else { break };
                let to = real(&link);
                if top.starts_with(&to) || !seen.insert(to.clone()) {
                    continue;
                }
                (link, to)
            }
        };
        for item in nex_core::fs::list(&dir).unwrap_or_default() {
            if item.special
                || (item.link && !which.links)
                || (!which.hidden && item.name.starts_with('.'))
            {
                continue;
            }
            if !item.dir {
                out.push(item.path);
            } else if item.link {
                links.push(item.path);
            } else {
                let at = at.join(&item.name);
                if seen.insert(at.clone()) {
                    folders.push((item.path, at));
                }
            }
        }
    }
    out.sort();
    out
}

/// Opens `files`, but asks first when they are many.
pub fn open_or_ask(app: &mut App, files: Vec<PathBuf>) {
    if files.len() > MANY {
        app.open_many.0 = Some(files);
    } else {
        crate::opening::open_all(app, files);
    }
}

/// Every frame: the question that is open.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let Some(files) = &app.open_many.0 else {
        return;
    };
    let count = files.len();
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("open_many")).show(ctx, |ui| {
        ui.set_width(crate::narrow::width(ui.ctx(), 360.0));
        ui.heading("Amount of files to open is too large");
        ui.add_space(8.0);
        ui.label(format!(
            "{count} files are about to be opened.\nAre you sure you want to open them?"
        ));
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let button = |text| egui::Button::new(text).min_size(egui::vec2(75.0, 22.0));
            let no = ui.add(button("No"));
            if no.clicked() {
                answer = Some(false);
            }
            if ui.add(button("Yes")).clicked() {
                answer = Some(true);
            }
            // (Enter, typed on, opens nothing)
            if ui.memory(|m| m.focused().is_none()) {
                no.request_focus();
            }
        });
    });
    if modal.should_close() {
        answer = answer.or(Some(false));
    }
    let Some(yes) = answer else {
        return;
    };
    let files = app.open_many.0.take().unwrap_or_default();
    if yes {
        crate::opening::open_all(app, files);
    }
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Which = Which {
        hidden: true,
        links: true,
    };

    fn folder(name: &str, files: &[&str]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nex-drag-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for f in files {
            let f = dir.join(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "x").unwrap();
        }
        dir
    }

    fn names(dir: &Path, which: Which) -> Vec<String> {
        files_in(dir, which)
            .iter()
            .map(|f| {
                let rel = f.strip_prefix(dir).unwrap();
                rel.to_string_lossy().replace('\\', "/")
            })
            .collect()
    }

    #[test]
    fn subfolders_count_and_dot_files_only_if_asked() {
        let dir = folder("sub", &["b.txt", "a/deep/c.txt", ".git/index", "a/.env"]);
        let shown = Which {
            hidden: false,
            links: true,
        };
        assert_eq!(names(&dir, shown), ["a/deep/c.txt", "b.txt"]);
        assert_eq!(names(&dir, ALL).len(), 4);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_never_go_in_circles() {
        use std::os::unix::fs::symlink;
        let base = folder(
            "links",
            &["top/a/one.txt", "top/two.txt", "other/three.txt"],
        );
        let top = base.join("top");
        // to itself, to its parents, to a folder found already, to each other
        symlink(&top, top.join("a/loop")).unwrap();
        symlink(&base, top.join("up")).unwrap();
        symlink(top.join("a"), top.join("again")).unwrap();
        symlink(&top, base.join("other/back")).unwrap();
        assert_eq!(names(&top, ALL), ["a/one.txt", "two.txt"]);
        // a link to elsewhere is no circle
        symlink(base.join("other"), top.join("other")).unwrap();
        assert_eq!(
            names(&top, ALL),
            ["a/one.txt", "other/three.txt", "two.txt"]
        );
        let shown = Which {
            hidden: true,
            links: false,
        };
        assert_eq!(names(&top, shown), ["a/one.txt", "two.txt"]);
        std::fs::remove_dir_all(base).unwrap();
    }
}
