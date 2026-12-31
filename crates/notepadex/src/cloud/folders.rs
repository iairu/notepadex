//! Synced folders (Settings > Cloud Sync... > Synced Folders): whole
//! folders of this device kept the same on every device, whether their
//! files are open or not. The engine does the work (`nex-sync`'s
//! `engine/folders.rs`); this names the folders, shows how they are, and
//! has the window with the older versions of their files.
//!
//! The list of folders is `sync-folders.json` of the configuration folder,
//! which every window of this device reads; one of them does the syncing.

use super::icons::{self, Icon};
use super::{arriving::apply, key, sessions, Cloud};
use crate::app::App;
use nex_sync::host::{Command, DiskFolders, Host};
use nex_sync::{merge_text, FolderHost as _, FolderInfo, FolderState, LocalFolder, Version};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const LIST_NAME: &str = "sync-folders";
/// Seconds between two looks at the list, which another window may change.
const LOOK: std::time::Duration = std::time::Duration::from_secs(2);
/// Larger files are not read while the window waits.
const MAX_READ: u64 = 4 * 1024 * 1024;

#[derive(Default)]
pub struct FolderSync {
    /// The synced folders of this device.
    list: Vec<LocalFolder>,
    /// Their roots as the paths of tabs are written: without links.
    roots: Vec<PathBuf>,
    /// The engine was told about `list`.
    sent: bool,
    /// `list` was read.
    known: bool,
    look: crate::drives::Look<Vec<LocalFolder>>,
    /// As of the last sync, those of other devices too.
    infos: Vec<FolderInfo>,
    error: Option<String>,
    /// The folder whose removal from the cloud waits for a second click.
    confirm: Option<String>,
    /// Tabs with changes that are not in their file yet.
    unsaved: Vec<u64>,
    versions: Option<Versions>,
}

/// The window with the older versions of a folder's files.
struct Versions {
    folder: LocalFolder,
    filter: String,
    /// The versions of each file, oldest first.
    files: BTreeMap<String, Vec<Version>>,
    file: Option<String>,
    next_look: f64,
}

/// What the user asked for in the Cloud Sync window.
enum Intent {
    Add,
    /// Get a folder of the cloud: its id and name.
    Get(String, String),
    Stop(String),
    Remove(String),
    Answer(String, bool),
    Versions(String),
}

fn load() -> Vec<LocalFolder> {
    Host::load(LIST_NAME)
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(list: &[LocalFolder]) {
    Host::save(
        LIST_NAME,
        &serde_json::to_string_pretty(list).unwrap_or_default(),
    );
}

/// The path with links followed, to compare it with others.
fn real(path: &Path) -> PathBuf {
    nex_core::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn overlap(a: &Path, b: &Path) -> bool {
    let (a, b) = (real(a), real(b));
    a.starts_with(&b) || b.starts_with(&a)
}

/// Why this folder cannot be synced.
fn refused(dir: &Path, list: &[LocalFolder]) -> Option<String> {
    let shown = dir.display();
    if !dir.is_dir() {
        return Some(format!("{shown} is not a folder of this computer."));
    }
    if real(dir).parent().is_none() {
        return Some("A whole drive cannot be synced. Pick a folder in it.".into());
    }
    // The settings have the link to the account in them.
    let own = [crate::app::local_config_dir(), crate::app::config_dir()];
    if own.iter().any(|c| overlap(dir, c)) {
        return Some(format!(
            "{shown} has the settings of NotepadEX in it, which must not be synced as \
             files. Pick a folder without them."
        ));
    }
    let other = list.iter().find(|f| overlap(dir, Path::new(&f.root)))?;
    Some(format!(
        "{shown} and the synced folder {} are in each other.",
        other.root
    ))
}

/// Where a folder of the cloud goes when the user picks `dir`: into it if
/// it is empty or has the folder's name, else into a new folder in it, so
/// that what else is in `dir` is not taken for a part of it.
fn place_for(dir: &Path, name: &str) -> PathBuf {
    let same = dir
        .file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name));
    let empty = std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none());
    if same || empty {
        return dir.to_path_buf();
    }
    // The name comes from another device: one plain name, whatever it is.
    let good = nex_sync::bad_name(name).is_none() && !name.contains('/');
    dir.join(if good { name } else { "Synced folder" })
}

impl FolderSync {
    /// The host is new, or the account was linked again.
    pub(super) fn reset(&mut self) {
        self.sent = false;
        self.look.forget();
        self.infos.clear();
    }

    pub(super) fn arrived(&mut self, infos: Vec<FolderInfo>) {
        self.infos = infos;
    }

    fn set_list(&mut self, list: Vec<LocalFolder>) {
        self.list = list;
        self.find_roots();
    }

    fn find_roots(&mut self) {
        self.roots = self.list.iter().map(|f| real(Path::new(&f.root))).collect();
    }

    /// The synced folder the file of a tab is in, and its path there.
    fn of(&self, path: &Path) -> Option<(&LocalFolder, String)> {
        self.list.iter().zip(&self.roots).find_map(|(f, root)| {
            let inside = path.strip_prefix(root).ok()?;
            let parts: Option<Vec<&str>> = inside.iter().map(|p| p.to_str()).collect();
            Some((f, parts?.join("/")))
        })
    }
}

/// Changes the list, from what is saved: another window may have changed
/// it.
fn change(cloud: &mut Cloud, change: impl FnOnce(&mut Vec<LocalFolder>)) {
    let mut list = load();
    change(&mut list);
    save(&list);
    cloud.folders.set_list(list);
    cloud.folders.sent = false;
    cloud.folders.known = true;
    cloud.folders.look.done();
    cloud.next_sync = 0.0;
}

/// Unlinking stops the folders: another account must not get them. Their
/// files stay, here and in the cloud.
pub(super) fn stop_all(cloud: &mut Cloud) {
    change(cloud, Vec::clear);
}

/// Another device removed a folder from the cloud.
pub(super) fn gone(app: &mut App, cloud: &mut Cloud, ctx: &egui::Context, id: &str, name: &str) {
    change(cloud, |list| list.retain(|f| f.id != id));
    app.notify(
        ctx,
        format!(
            "\"{name}\" was removed from the cloud: its files are still here, no longer synced"
        ),
    );
}

/// Once a frame while linked: tells the engine about the folders. Returns
/// true when there is something to send.
pub(super) fn report(app: &App, cloud: &mut Cloud) -> bool {
    let folders = &mut cloud.folders;
    let mut dirty = false;
    // Another window may have changed the list.
    let file = crate::app::config_dir().join(format!("{LIST_NAME}.json"));
    let old = folders.known.then(|| folders.list.clone());
    let list = folders.look.again(&file, LOOK, || {
        move || Some(load()).filter(|new| old.as_ref() != Some(new))
    });
    if let Some(list) = list {
        folders.known = true;
        folders.set_list(list);
        folders.sent = false;
    }
    if folders.known && !folders.sent {
        folders.sent = true;
        let command = Command::SetFolders {
            folders: folders.list.clone(),
            device: sessions::device_name(),
        };
        cloud.send(command);
        dirty = true;
    }
    let folders = &mut cloud.folders;
    if folders.list.is_empty() {
        folders.unsaved.clear();
        return dirty;
    }
    // A file that was just saved is synced at once.
    let unsaved: Vec<u64> = app
        .tabs
        .iter()
        .filter(|t| t.doc.is_dirty())
        .filter(|t| t.doc.path.as_ref().is_some_and(|p| folders.of(p).is_some()))
        .map(|t| t.id)
        .collect();
    dirty |= folders
        .unsaved
        .iter()
        .any(|id| !unsaved.contains(id) && app.tabs.iter().any(|t| t.id == *id));
    folders.unsaved = unsaved;
    dirty
}

/// The file of tab `index` changed on disk. When that was a change of
/// another device, which the sync wrote, the tab takes it without a
/// question; text that is not saved yet is merged with it. False: it was
/// something else, or cannot be merged.
pub fn file_changed(app: &mut App, index: usize) -> bool {
    let Some(path) = app.tabs[index].doc.path.clone() else {
        return false;
    };
    // (a folder on a drive that was away has its path only now)
    app.cloud.folders.find_roots();
    let Some((folder, inside)) = app.cloud.folders.of(&path) else {
        return false;
    };
    let (Some(store), true) = (
        Host::folders(),
        std::fs::metadata(&path).is_ok_and(|m| m.len() <= MAX_READ),
    ) else {
        return false;
    };
    let kept = |v: &Version| store.kept(&folder.id, v.content.as_ref()?);
    let mut versions = store.versions(&folder.id);
    versions.retain(|v| v.path == inside);
    let Some(last) = versions.pop().filter(|v| v.arrived) else {
        return false;
    };
    let disk = std::fs::read(&path).ok();
    if disk.is_none() || kept(&last) != disk {
        return false;
    }
    let disk = disk.unwrap_or_default();
    let before = versions.last().and_then(kept);
    let doc = &mut app.tabs[index].doc;
    if !doc.is_dirty() {
        return crate::file_watch::reload(app, index, false);
    }
    let ours = doc.to_bytes();
    if ours != disk {
        let Some(merged) = before.and_then(|b| merge_text(&b, &ours, &disk)) else {
            // Text that came from another device as a document is newer
            // than its file: nothing typed here is at stake.
            let state = key(doc);
            let tracked = app.cloud.tracked.get(&app.tabs[index].id);
            return tracked.is_some_and(|t| t.from_cloud == Some(state));
        };
        apply(doc, &merged);
        if merged != disk {
            return true;
        }
    }
    doc.mark_clean();
    true
}

fn size_text(bytes: u64) -> String {
    sessions::size_text(bytes)
}

fn state_text(state: &FolderState, info: &FolderInfo) -> String {
    match state {
        FolderState::Waiting => "Waiting for the next sync...".into(),
        FolderState::Elsewhere => format!(
            "{} files in the cloud. Synced by another NotepadEX window.",
            info.files
        ),
        FolderState::UpToDate => {
            format!(
                "Up to date: {} files, {}",
                info.files,
                size_text(info.bytes)
            )
        }
        FolderState::Left(n) => format!("Syncing... {n} files left"),
        FolderState::Emptied(n) => {
            format!("All {n} files are gone from this folder on this device.")
        }
        FolderState::Failed(e) => e.clone(),
    }
}

/// The Synced Folders part of the Cloud Sync window.
pub(super) fn ui(ui: &mut egui::Ui, cloud: &mut Cloud) {
    let provider = cloud.provider;
    let mut intent = None;
    icons::head(ui, Icon::Folder, "Synced Folders", |ui| {
        if ui
            .add(icons::button(Icon::AddFolder, "Add Folder..."))
            .on_hover_text(
                "Its files go to the cloud and to every device that gets the folder. Left \
                 out: .git and node_modules folders, and what the folder's .gitignore names.",
            )
            .clicked()
        {
            intent = Some(Intent::Add);
        }
    });
    ui.label(format!(
        "Whole folders kept the same on every device, in {provider}, whether their files \
         are open or not. Closing a file changes nothing there."
    ));
    ui.add_space(4.0);
    let paused = cloud.pause.on;
    let folders = &mut cloud.folders;
    egui::ScrollArea::vertical()
        .id_salt("synced-folders")
        .max_height(250.0)
        .show(ui, |ui| {
            for info in &folders.infos {
                let confirm = folders.confirm.as_deref();
                let asked = ui.push_id(&info.id, |ui| {
                    icons::card(ui, |ui| folder_ui(ui, info, confirm, paused))
                });
                intent = asked.inner.or(intent.take());
            }
        });
    if let Some(e) = &folders.error {
        let red = ui.visuals().error_fg_color;
        icons::line(ui, Icon::Warning, red, egui::RichText::new(e).color(red));
    }
    if let Some(intent) = intent {
        run(cloud, intent);
    }
}

/// Folders in the window without a service, for the pictures of the
/// documentation: the first is on this device, the others are not.
#[cfg(test)]
pub(super) fn pose(cloud: &mut Cloud, roots: &[PathBuf]) {
    let info = |(i, root): (usize, &PathBuf)| {
        let files = std::fs::read_dir(root).unwrap().flatten();
        let sizes: Vec<u64> = files
            .filter_map(|f| Some(f.metadata().ok()?.len()))
            .collect();
        FolderInfo {
            id: i.to_string(),
            name: root.file_name().unwrap().to_string_lossy().into_owned(),
            device: "Laptop".into(),
            files: sizes.len(),
            bytes: sizes.iter().sum(),
            here: (i == 0).then(|| nex_sync::FolderHere {
                root: root.to_string_lossy().into_owned(),
                state: FolderState::UpToDate,
                problems: Vec::new(),
            }),
        }
    };
    cloud.folders.infos = roots.iter().enumerate().map(info).collect();
}

fn folder_ui(
    ui: &mut egui::Ui,
    info: &FolderInfo,
    confirm: Option<&str>,
    paused: bool,
) -> Option<Intent> {
    let mut intent = None;
    let id = || info.id.clone();
    let weak = ui.visuals().weak_text_color();
    ui.horizontal(|ui| {
        let colour = match info.here {
            Some(_) => ui.visuals().hyperlink_color,
            None => weak,
        };
        icons::show(ui, Icon::Folder, 18.0, colour);
        ui.strong(&info.name);
        if let Some(here) = &info.here {
            let path = egui::RichText::new(&here.root).weak();
            ui.add(egui::Label::new(path).truncate());
        }
    });
    match &info.here {
        Some(_) if paused => {
            let warn = ui.visuals().warn_fg_color;
            icons::line(ui, Icon::Pause, warn, "Paused with the rest of the sync.");
        }
        Some(here) => {
            let text = egui::RichText::new(state_text(&here.state, info));
            let red = ui.visuals().error_fg_color;
            let (icon, colour, text) = match here.state {
                FolderState::Failed(_) | FolderState::Emptied(_) => {
                    (Icon::Warning, red, text.color(red))
                }
                FolderState::UpToDate => (Icon::Check, icons::fine(ui), text),
                FolderState::Waiting | FolderState::Left(_) => (Icon::Sync, weak, text),
                FolderState::Elsewhere => (Icon::Windows, weak, text),
            };
            icons::line(ui, icon, colour, text);
            if matches!(here.state, FolderState::Emptied(_)) {
                ui.horizontal(|ui| {
                    if ui
                        .add(icons::button(Icon::Restore, "Bring Them Back"))
                        .clicked()
                    {
                        intent = Some(Intent::Answer(id(), false));
                    }
                    if ui
                        .add(icons::button(Icon::Trash, "Delete Everywhere"))
                        .on_hover_text("In the cloud and on the other devices too")
                        .clicked()
                    {
                        intent = Some(Intent::Answer(id(), true));
                    }
                });
            }
            if !here.problems.is_empty() {
                egui::CollapsingHeader::new(crate::said!("Not synced: {}", here.problems.len()))
                    .id_salt("problems")
                    .show(ui, |ui| {
                        for (path, why) in here.problems.iter().take(100) {
                            ui.label(format!("{path}: {why}"));
                        }
                    });
            }
        }
        None => {
            let text = format!(
                "Not on this device: {} files, {}, from {}",
                info.files,
                size_text(info.bytes),
                info.device
            );
            icons::line(ui, Icon::Cloud, weak, text);
        }
    }
    ui.horizontal(|ui| {
        if confirm == Some(info.id.as_str()) {
            if ui
                .add(icons::button(Icon::Trash, "Remove From the Cloud"))
                .on_hover_text("Every device keeps its files and stops syncing them")
                .clicked()
            {
                intent = Some(Intent::Remove(id()));
            }
            ui.label("Files on your devices stay.");
            return;
        }
        if info.here.is_some() {
            if ui
                .add(icons::button(Icon::History, "Older Versions..."))
                .clicked()
            {
                intent = Some(Intent::Versions(id()));
            }
            if ui
                .add(icons::button(Icon::Pause, "Stop Syncing"))
                .on_hover_text("On this device. The files stay, here and in the cloud.")
                .clicked()
            {
                intent = Some(Intent::Stop(id()));
            }
        } else if ui
            .add(icons::button(Icon::Download, "Sync Here..."))
            .on_hover_text(
                "Pick where it goes. In a folder that has other files, it gets a folder \
                 of its own.",
            )
            .clicked()
        {
            intent = Some(Intent::Get(id(), info.name.clone()));
        }
        if ui.add(icons::button(Icon::Trash, "Remove...")).clicked() {
            intent = Some(Intent::Remove(id()));
        }
    });
    intent
}

fn pick(title: &str) -> Option<PathBuf> {
    let dir = rfd::FileDialog::new().set_title(title).pick_folder()?;
    Some(std::path::absolute(&dir).unwrap_or(dir))
}

fn run(cloud: &mut Cloud, intent: Intent) {
    cloud.folders.error = None;
    let confirmed = cloud.folders.confirm.take();
    match intent {
        Intent::Add => {
            if let Some(dir) = pick("Folder to Sync") {
                let name = dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                add(cloud, Host::new_id(), name, dir);
            }
        }
        Intent::Get(id, name) => {
            if let Some(dir) = pick(&format!("Where to Keep \"{name}\"")) {
                let dir = place_for(&dir, &name);
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    cloud.folders.error = Some(format!("{}: {e}", dir.display()));
                    return;
                }
                add(cloud, id, name, dir);
            }
        }
        Intent::Stop(id) => change(cloud, |list| list.retain(|f| f.id != id)),
        Intent::Remove(id) if confirmed.as_ref() == Some(&id) => {
            change(cloud, |list| list.retain(|f| f.id != id));
            cloud.folders.infos.retain(|i| i.id != id);
            cloud.send(Command::RemoveFolder { id });
        }
        Intent::Remove(id) => cloud.folders.confirm = Some(id),
        Intent::Answer(id, delete) => {
            cloud.send(Command::AnswerFolder { id, delete });
            cloud.next_sync = 0.0;
        }
        Intent::Versions(id) => {
            let folder = cloud.folders.list.iter().find(|f| f.id == id).cloned();
            cloud.folders.versions = folder.map(|folder| Versions {
                folder,
                filter: String::new(),
                files: BTreeMap::new(),
                file: None,
                next_look: 0.0,
            });
        }
    }
}

fn add(cloud: &mut Cloud, id: String, name: String, dir: PathBuf) {
    if let Some(why) = refused(&dir, &load()) {
        cloud.folders.error = Some(why);
        return;
    }
    let folder = LocalFolder {
        id,
        name,
        root: dir.to_string_lossy().into_owned(),
        since: sessions::now_ms(),
    };
    change(cloud, |list| list.push(folder));
}

/// What to do with a version.
enum Do {
    Open,
    Compare,
    Restore,
}

/// The Older Versions window.
pub(super) fn show_versions(app: &mut App, ctx: &egui::Context) {
    let Some(mut window) = app.cloud.folders.versions.take() else {
        return;
    };
    let Some(store) = Host::folders() else {
        return;
    };
    let now = ctx.input(|i| i.time);
    if now >= window.next_look {
        window.next_look = now + 3.0;
        window.files.clear();
        for v in store.versions(&window.folder.id) {
            window.files.entry(v.path.clone()).or_default().push(v);
        }
    }
    let mut open = true;
    let mut chosen = None;
    let title = crate::said!("Older Versions: {}", window.folder.name);
    crate::os_window::simple(ctx, "folder-versions", title, 700.0, &mut open, |ui| {
        let about = "The versions of the last 30 days, kept on this device each time a file \
                     was synced, replaced or deleted.";
        icons::line(ui, Icon::History, ui.visuals().weak_text_color(), about);
        ui.add_space(6.0);
        let (side, height) = if crate::narrow::phone(ui.ctx()) {
            (ui.available_width(), 200.0)
        } else {
            (230.0, 320.0)
        };
        crate::narrow::beside(ui, |ui| {
            ui.allocate_ui(egui::vec2(side, height), |ui| {
                ui.vertical(|ui| {
                    ui.set_min_size(egui::vec2(side, height));
                    files_ui(ui, &mut window);
                });
            });
            ui.separator();
            ui.vertical(|ui| chosen = versions_ui(ui, &window, height));
        });
    });
    if let Some((version, what)) = chosen {
        act(app, ctx, &store, &window.folder, &version, what);
        window.next_look = 0.0;
    }
    if open {
        app.cloud.folders.versions = Some(window);
    }
}

/// The left side of the Older Versions window: the files.
fn files_ui(ui: &mut egui::Ui, window: &mut Versions) {
    ui.add(
        egui::TextEdit::singleline(&mut window.filter)
            .hint_text("Find a file")
            .desired_width(f32::INFINITY),
    );
    ui.add_space(4.0);
    let filter = window.filter.to_lowercase();
    let shown: Vec<(&String, &Vec<Version>)> = window
        .files
        .iter()
        .filter(|(path, _)| path.to_lowercase().contains(&filter))
        .collect();
    if shown.is_empty() {
        ui.weak("No versions yet.");
    }
    let row = ui.spacing().interact_size.y;
    egui::ScrollArea::vertical()
        .id_salt("files")
        .auto_shrink([false, false])
        .show_rows(ui, row, shown.len(), |ui, rows| {
            let left = egui::Layout::top_down_justified(egui::Align::LEFT);
            ui.with_layout(left, |ui| {
                for (path, versions) in &shown[rows] {
                    let deleted = versions.last().is_some_and(|v| v.content.is_none());
                    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
                    let mut name = egui::RichText::new(name);
                    if deleted {
                        name = name.strikethrough();
                    }
                    let icon = match deleted {
                        true => Icon::Trash,
                        false => Icon::Document,
                    };
                    let selected = window.file.as_ref() == Some(path);
                    let mut atoms = egui::Atoms::new((icons::atom(icon), name));
                    if !folder.is_empty() {
                        atoms.push_right(egui::RichText::new(folder).weak());
                    }
                    let button = egui::Button::selectable(selected, atoms)
                        .truncate()
                        .min_size(egui::vec2(0.0, row));
                    let hover = match deleted {
                        true => format!("{path} (deleted)"),
                        false => (*path).clone(),
                    };
                    if ui.add(button).on_hover_text(hover).clicked() {
                        window.file = Some((*path).clone());
                    }
                }
            });
        });
}

/// The right side: the versions of the picked file, the latest first.
fn versions_ui(ui: &mut egui::Ui, window: &Versions, height: f32) -> Option<(Version, Do)> {
    let picked = window.file.as_ref();
    let Some((path, versions)) = picked.and_then(|f| window.files.get_key_value(f)) else {
        ui.weak("Pick a file to see its versions.");
        return None;
    };
    let mut chosen = None;
    ui.add(egui::Label::new(egui::RichText::new(path).strong()).truncate());
    ui.add_space(4.0);
    let there = file_of(&window.folder, path).is_file();
    egui::ScrollArea::vertical()
        .id_salt("versions")
        .max_height(height - 24.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for (n, v) in versions.iter().rev().enumerate() {
                if n > 0 {
                    ui.separator();
                }
                ui.push_id(n, |ui| {
                    if let Some(what) = version_ui(ui, v, there) {
                        chosen = Some((v.clone(), what));
                    }
                });
            }
        });
    chosen
}

fn version_ui(ui: &mut egui::Ui, v: &Version, there: bool) -> Option<Do> {
    let mut chosen = None;
    let (icon, from) = match v.arrived {
        true => (Icon::Cloud, "another device"),
        false => (Icon::Computer, "this device"),
    };
    let weak = ui.visuals().weak_text_color();
    ui.horizontal(|ui| {
        let icon = if v.content.is_some() {
            icon
        } else {
            Icon::Trash
        };
        icons::show(ui, icon, 18.0, weak);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(crate::file_prefs::when(v.at_ms as i64));
            ui.weak(match v.content {
                Some(_) => format!("{}, {from}", size_text(v.size)),
                None => crate::said!("Deleted on {from}"),
            });
        });
        if v.content.is_none() {
            return;
        }
        // from the right: Open is the first
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(icons::button(Icon::Restore, "Restore")).clicked() {
                chosen = Some(Do::Restore);
            }
            if ui
                .add_enabled(there, icons::button(Icon::Compare, "Compare"))
                .on_hover_text("With the file as it is now")
                .clicked()
            {
                chosen = Some(Do::Compare);
            }
            if ui.add(icons::button(Icon::Open, "Open")).clicked() {
                chosen = Some(Do::Open);
            }
        });
    });
    chosen
}

/// A file of a synced folder on this device.
fn file_of(folder: &LocalFolder, path: &str) -> PathBuf {
    let mut out = PathBuf::from(&folder.root);
    out.extend(path.split('/'));
    out
}

fn act(
    app: &mut App,
    ctx: &egui::Context,
    store: &DiskFolders,
    folder: &LocalFolder,
    version: &Version,
    what: Do,
) {
    let content = version.content.as_deref().unwrap_or_default();
    let Some(bytes) = store.kept(&folder.id, content) else {
        app.notify(ctx, "That version could not be read");
        return;
    };
    let file = file_of(folder, &version.path);
    let when = crate::file_prefs::when(version.at_ms as i64);
    let name = version.path.rsplit('/').next().unwrap_or_default();
    match what {
        Do::Open => {
            let title = format!("{name} ({when})");
            app.push_tab(nex_core::Document::from_bytes(&bytes), title);
        }
        Do::Compare => {
            let Some(kept) = store.object(&folder.id, content) else {
                return;
            };
            let title = format!("{name} ({when})");
            app.open_path_then(&file, move |app| {
                crate::compare::compare_with_file_titled(app, kept, title);
            });
        }
        Do::Restore => {
            // (not through a link that leads out of the folder)
            if nex_sync::bad_name(&version.path).is_some() {
                return;
            }
            // What is there now may not have been synced yet.
            if file.is_file() {
                if let Err(e) = crate::folder_ops::to_trash(&file) {
                    app.notify(ctx, crate::said!("Not restored: {e}"));
                    return;
                }
            }
            let written = file
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| nex_core::safe_write::write(&file, &bytes));
            if let Err(e) = written {
                app.notify(ctx, format!("{}: {e}", file.display()));
                return;
            }
            let there = real(&file);
            let open = |t: &crate::app::Tab| t.doc.path.as_ref() == Some(&there);
            if let Some(i) = app.tabs.iter().position(open) {
                if !app.tabs[i].doc.is_dirty() {
                    crate::file_watch::reload(app, i, false);
                }
            }
            app.cloud.next_sync = 0.0;
            app.notify(ctx, format!("Restored {name} as of {when}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_and_refusals() {
        let base = std::env::temp_dir().join(format!("nex-folder-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (full, empty) = (base.join("full"), base.join("empty"));
        std::fs::create_dir_all(full.join("Notes")).unwrap();
        std::fs::create_dir_all(&empty).unwrap();
        assert_eq!(place_for(&empty, "Notes"), empty);
        assert_eq!(place_for(&full, "Notes"), full.join("Notes"));
        assert_eq!(place_for(&full, "Full"), full);
        assert_eq!(place_for(&full, "../x"), full.join("Synced folder"));

        let list = [LocalFolder {
            id: "aa".into(),
            name: "full".into(),
            root: full.to_string_lossy().into_owned(),
            since: 0,
        }];
        assert_eq!(refused(&empty, &list), None);
        assert!(refused(&full.join("Notes"), &list).is_some());
        assert!(refused(&base, &list).is_some());
        assert!(refused(&base.join("missing"), &[]).is_some());
        assert!(refused(Path::new("/"), &[]).is_some());

        // Tabs have the real path, the list what was picked.
        let mut folders = FolderSync::default();
        folders.set_list(list.to_vec());
        let (f, path) = folders.of(&real(&full).join("a").join("b.txt")).unwrap();
        assert_eq!((f.id.as_str(), path.as_str()), ("aa", "a/b.txt"));
        assert!(folders.of(&real(&empty).join("x")).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }
}
