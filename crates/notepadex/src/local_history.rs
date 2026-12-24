//! Local history, as VS Code keeps it: every save of a file leaves a copy
//! in the settings folder (`history/<hash of the path>/`, with an
//! `entries.json` naming the file and its versions), whether or not the
//! file is in git.
//!
//! * File > Local History lists the versions of the active file, newest
//!   first: compare one with the document (View > Compare), restore it
//!   (one undo step, not saved until you save), or delete it.
//! * File > Compare with Previous Version compares with the last version
//!   saved before the current one.
//! * Saves within 10 seconds of the last one replace it; a file keeps 50
//!   versions and files over 1 MB are skipped (VS Code's
//!   `workbench.localHistory` defaults are 50 and 256 KB).
//! * File > Local History > Keep Local History turns it off (config.xml).
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::app::App;
use crate::scroll_menu::ResponseExt as _;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const CMD_SHOW: i32 = 901_100;
pub const CMD_COMPARE_PREVIOUS: i32 = 901_101;
pub const CMD_TOGGLE: i32 = 901_102;

pub fn handles(id: i32) -> bool {
    (CMD_SHOW..=CMD_TOGGLE).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("Local History: Show Versions of This File", CMD_SHOW),
        (
            "Local History: Compare with Previous Version",
            CMD_COMPARE_PREVIOUS,
        ),
        ("Local History: Keep Local History", CMD_TOGGLE),
    ]
    .into_iter()
    .map(|(t, id)| (t.to_string(), id))
}

/// Versions kept per file.
pub const MAX_ENTRIES: usize = 50;
/// Files larger than this are not kept.
pub const MAX_BYTES: usize = 1024 * 1024;
/// A save this soon after the last one replaces it (milliseconds).
pub const MERGE_WINDOW_MS: i64 = 10_000;

/// One version of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its file name in the history folder.
    pub id: String,
    /// Milliseconds since 1970 (UTC).
    pub timestamp: i64,
    /// "save", "restore" or "replace" (what was there before a restore or
    /// Replace in Files).
    pub source: String,
}

/// A 64-bit FNV-1a hash of the path, as the history folder's name.
pub fn folder_name(path: &Path) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.to_string_lossy().as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

pub fn root() -> PathBuf {
    crate::app::config_dir().join("history")
}

fn folder_of(root: &Path, path: &Path) -> PathBuf {
    root.join(folder_name(path))
}

/// The versions of `path`, oldest first.
pub fn entries(root: &Path, path: &Path) -> Vec<Entry> {
    let dir = folder_of(root, path);
    let Ok(text) = std::fs::read_to_string(dir.join("entries.json")) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    v["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            Some(Entry {
                id: e["id"].as_str()?.to_string(),
                timestamp: e["timestamp"].as_i64()?,
                source: e["source"].as_str().unwrap_or("save").to_string(),
            })
        })
        .filter(|e| dir.join(&e.id).is_file())
        .collect()
}

fn write_entries(root: &Path, path: &Path, list: &[Entry]) -> std::io::Result<()> {
    let dir = folder_of(root, path);
    let v = json!({
        "version": 1,
        "resource": path.to_string_lossy(),
        "entries": list.iter().map(|e| json!({
            "id": e.id, "timestamp": e.timestamp, "source": e.source,
        })).collect::<Vec<_>>(),
    });
    nex_core::safe_write::write_quick(
        dir.join("entries.json"),
        serde_json::to_string_pretty(&v).unwrap_or_default(),
    )
}

/// The file of a version.
pub fn entry_path(root: &Path, path: &Path, e: &Entry) -> PathBuf {
    folder_of(root, path).join(&e.id)
}

/// Versions are kept from more than one thread.
static CHANGING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Keeps `bytes` as a version of `path` made at `now` (ms). Nothing is
/// kept when it is the same as the last version or too large.
pub fn record(
    root: &Path,
    path: &Path,
    bytes: &[u8],
    now: i64,
    source: &str,
) -> std::io::Result<bool> {
    if bytes.len() > MAX_BYTES {
        return Ok(false);
    }
    let _alone = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let dir = folder_of(root, path);
    std::fs::create_dir_all(&dir)?;
    let mut list = entries(root, path);
    if let Some(last) = list.last() {
        if std::fs::read(dir.join(&last.id)).ok().as_deref() == Some(bytes) {
            return Ok(false);
        }
        // a quick second save replaces the first
        if source == "save" && last.source == "save" && now - last.timestamp < MERGE_WINDOW_MS {
            let last = list.pop().expect("last");
            let _ = std::fs::remove_file(dir.join(&last.id));
        }
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let mut id = format!("{now}{ext}");
    let mut n = 1;
    while dir.join(&id).exists() {
        id = format!("{now}-{n}{ext}");
        n += 1;
    }
    nex_core::safe_write::write_quick(dir.join(&id), bytes)?;
    list.push(Entry {
        id,
        timestamp: now,
        source: source.to_string(),
    });
    while list.len() > MAX_ENTRIES {
        let old = list.remove(0);
        let _ = std::fs::remove_file(dir.join(&old.id));
    }
    write_entries(root, path, &list)?;
    Ok(true)
}

/// Deletes one version.
pub fn delete(root: &Path, path: &Path, id: &str) -> std::io::Result<()> {
    let _alone = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = entries(root, path);
    list.retain(|e| e.id != id);
    let _ = std::fs::remove_file(folder_of(root, path).join(id));
    write_entries(root, path, &list)
}

/// "2026-12-11 14:03:22", local time.
pub fn when(timestamp_ms: i64) -> String {
    #[cfg(not(target_arch = "wasm32"))]
    let offset = crate::platform::utc_offset_secs();
    #[cfg(target_arch = "wasm32")]
    let offset = 0;
    let s = crate::file_prefs::stamp(timestamp_ms.div_euclid(1000) + offset);
    // YYYY-MM-DD_HHMMSS
    match s.split_once('_') {
        Some((d, t)) if t.len() == 6 => format!("{d} {}:{}:{}", &t[..2], &t[2..4], &t[4..]),
        _ => s,
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// ---- the editor's side ------------------------------------------------------

#[derive(Default)]
pub struct LocalHistory {
    /// Off with File > Local History > Keep Local History.
    pub disabled: bool,
    /// The window listing the versions of this file.
    pub showing: Option<PathBuf>,
    selected: Option<String>,
}

/// Keeps a file about to be replaced by something other than a save, as it
/// is on disk.
pub fn keep(path: &Path, source: &str) {
    if let Ok(bytes) = std::fs::read(path) {
        let _ = record(&root(), path, &bytes, now_ms(), source);
    }
}

/// Another part of the program is about to change `path`, a file that is
/// not open: keeps what is in it.
#[cfg(not(target_arch = "wasm32"))]
pub fn before_change(app: &App, path: &Path) {
    if app.local_history.disabled {
        return;
    }
    if let Ok(bytes) = std::fs::read(path) {
        let _ = record(&root(), path, &bytes, now_ms(), "task");
    }
}

/// A file that is not open is about to be changed on disk: keep what it
/// is now.
pub fn keep_before_change(path: &Path) {
    if let Ok(bytes) = std::fs::read(path) {
        let _ = record(&root(), path, &bytes, now_ms(), "restore");
    }
}

/// Keeps `bytes`, what is in `path` before it is changed on disk. Too large
/// a file is not kept, which is no error.
pub fn keep_bytes(path: &Path, bytes: &[u8], source: &str) -> std::io::Result<()> {
    record(&root(), path, bytes, now_ms(), source).map(|_| ())
}

fn read_version(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(nex_core::Document::from_bytes(&bytes).text())
}

/// Puts a version's text in the document of `index` as one undo step,
/// keeping what was there as a version first.
fn restore(app: &mut App, ctx: &egui::Context, index: usize, file: &Path, e: &Entry) {
    if crate::csv_view::excel::is_excel(file) {
        let version = std::fs::read(entry_path(&root(), file, e));
        let doc = version
            .map_err(|e| e.to_string())
            .and_then(|b| crate::csv_view::excel::document(b, file));
        match doc {
            Ok(mut doc) => {
                if let Ok(bytes) = app.tabs[index].doc.file_bytes() {
                    let _ = record(&root(), file, &bytes, now_ms(), "restore");
                }
                doc.mark_dirty();
                app.tabs[index].doc = doc;
                let when = when(e.timestamp);
                app.notify(
                    ctx,
                    format!("Restored the version of {when} (not saved yet)"),
                );
            }
            Err(e) => app.notify(ctx, format!("That version could not be read: {e}")),
        }
        return;
    }
    let Some(text) = read_version(&entry_path(&root(), file, e)) else {
        app.notify(ctx, "That version could not be read");
        return;
    };
    let current = app.tabs[index].doc.text();
    let _ = record(&root(), file, current.as_bytes(), now_ms(), "restore");
    let doc = &mut app.tabs[index].doc;
    doc.begin_undo_group();
    let len = doc.len_chars();
    doc.replace_range(0, len, &text);
    doc.end_undo_group();
    doc.set_caret(0, false);
    app.tabs[index].view.reveal_caret = true;
    app.notify(
        ctx,
        format!(
            "Restored the version of {} (not saved yet)",
            when(e.timestamp)
        ),
    );
}

pub fn compare(app: &mut App, file: &Path, e: &Entry) {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let title = format!("{name} (local history, {})", when(e.timestamp));
    crate::compare::compare_with_file_titled(app, entry_path(&root(), file, e), title);
}

pub fn checked(app: &App, id: i32) -> bool {
    id == CMD_TOGGLE && !app.local_history.disabled
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if crate::platform::IS_WEB {
        app.notify(ctx, "Local history is kept by the desktop app only");
        return;
    }
    if id == CMD_TOGGLE {
        app.local_history.disabled = !app.local_history.disabled;
        let on = !app.local_history.disabled;
        app.notify(
            ctx,
            format!("Local history {}", if on { "on" } else { "off" }),
        );
        return;
    }
    if app.tabs.is_empty() {
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    let Some(path) = app.tabs[index].doc.path.clone() else {
        app.notify(ctx, "The document has no file, so no local history");
        return;
    };
    match id {
        CMD_SHOW => {
            app.local_history.showing = Some(path);
            app.local_history.selected = None;
        }
        CMD_COMPARE_PREVIOUS => {
            let list = entries(&root(), &path);
            // the newest version that differs from the file on disk
            let disk = std::fs::read(&path).ok();
            let previous = list
                .iter()
                .rev()
                .find(|e| std::fs::read(entry_path(&root(), &path, e)).ok() != disk);
            match previous {
                Some(e) => compare(app, &path, &e.clone()),
                None => app.notify(ctx, "No earlier version of this file is kept"),
            }
        }
        _ => {}
    }
}

/// The Local History window.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(file) = app.local_history.showing.clone() else {
        return;
    };
    let list = entries(&root(), &file);
    let mut open = true;
    let mut action: Option<(&'static str, Entry)> = None;
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if crate::os_window::escaped(ctx, egui::Id::unique("local_history")) {
        open = false;
    }
    egui::Window::new(format!("Local History: {name}"))
        .id(egui::Id::unique("local_history"))
        .open(&mut open)
        .default_size([460.0, 360.0])
        .collapsible(false)
        .show(ctx, |ui| {
            ui.label(file.display().to_string());
            if app.local_history.disabled {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "Local history is off: File > Local History > Keep Local History.",
                );
            }
            ui.separator();
            if list.is_empty() {
                ui.label("No versions yet: each save keeps one.");
                return;
            }
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    for e in list.iter().rev() {
                        let size = std::fs::metadata(entry_path(&root(), &file, e))
                            .map(|m| m.len())
                            .unwrap_or(0);
                        let label = format!(
                            "{}   {}   {} bytes",
                            when(e.timestamp),
                            match e.source.as_str() {
                                "restore" => "before a restore",
                                "replace" => "before Replace in Files",
                                _ => "saved",
                            },
                            size
                        );
                        let selected = app.local_history.selected.as_deref() == Some(&e.id);
                        let r = ui.selectable_label(selected, label);
                        if r.clicked() {
                            app.local_history.selected = Some(e.id.clone());
                        }
                        if r.double_clicked() {
                            action = Some(("compare", e.clone()));
                        }
                        r.scroll_context_menu(|ui| {
                            if ui.button("Compare with Document").clicked() {
                                action = Some(("compare", e.clone()));
                                ui.close();
                            }
                            if ui.button("Restore").clicked() {
                                action = Some(("restore", e.clone()));
                                ui.close();
                            }
                            if ui.button("Delete").clicked() {
                                action = Some(("delete", e.clone()));
                                ui.close();
                            }
                        });
                    }
                });
            ui.separator();
            let chosen = app
                .local_history
                .selected
                .as_ref()
                .and_then(|id| list.iter().find(|e| &e.id == id))
                .cloned();
            ui.horizontal(|ui| {
                let some = chosen.is_some();
                if ui
                    .add_enabled(some, egui::Button::new("Compare with Document"))
                    .clicked()
                {
                    action = chosen.clone().map(|e| ("compare", e));
                }
                if ui.add_enabled(some, egui::Button::new("Restore")).clicked() {
                    action = chosen.clone().map(|e| ("restore", e));
                }
                if ui.add_enabled(some, egui::Button::new("Delete")).clicked() {
                    action = chosen.clone().map(|e| ("delete", e));
                }
            });
        });
    if !open {
        app.local_history.showing = None;
    }
    let Some((what, e)) = action else {
        return;
    };
    // the document of that file: open it if it is not
    let at = file.clone();
    match what {
        "compare" => app.open_path_then(&at, move |app| compare(app, &file, &e)),
        "restore" => {
            let ctx = ctx.clone();
            app.open_path_then(&at, move |app| {
                let index = app.active;
                restore(app, &ctx, index, &file, &e);
            });
        }
        _ => {
            if let Err(err) = delete(&root(), &file, &e.id) {
                app.notify(ctx, err.to_string());
            }
            app.local_history.selected = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_kept_merged_and_capped() {
        let root = std::env::temp_dir().join(format!("nex-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let file = Path::new("/project/src/main.rs");
        assert!(record(&root, file, b"one", 1_000_000, "save").unwrap());
        // the same text again: nothing new
        assert!(!record(&root, file, b"one", 1_100_000, "save").unwrap());
        assert!(record(&root, file, b"two", 1_200_000, "save").unwrap());
        // within 10 s: replaces "two"
        assert!(record(&root, file, b"three", 1_205_000, "save").unwrap());
        let list = entries(&root, file);
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].timestamp, 1_205_000);
        assert!(list[1].id.ends_with(".rs"));
        assert_eq!(
            std::fs::read(entry_path(&root, file, &list[1])).unwrap(),
            b"three"
        );
        // a restore is never merged
        assert!(record(&root, file, b"four", 1_206_000, "restore").unwrap());
        assert_eq!(entries(&root, file).len(), 3);
        // other files have their own folder
        assert!(entries(&root, Path::new("/project/other.rs")).is_empty());
        // at most MAX_ENTRIES, the oldest go
        for i in 0..60 {
            record(
                &root,
                file,
                format!("v{i}").as_bytes(),
                2_000_000 + i * 20_000,
                "save",
            )
            .unwrap();
        }
        let list = entries(&root, file);
        assert_eq!(list.len(), MAX_ENTRIES);
        assert_eq!(
            std::fs::read(entry_path(&root, file, list.last().unwrap())).unwrap(),
            b"v59"
        );
        let files = std::fs::read_dir(root.join(folder_name(file)))
            .unwrap()
            .count();
        assert_eq!(files, MAX_ENTRIES + 1, "versions and entries.json");
        delete(&root, file, &list[0].id).unwrap();
        assert_eq!(entries(&root, file).len(), MAX_ENTRIES - 1);
        // too large
        assert!(!record(&root, file, &vec![b'x'; MAX_BYTES + 1], 9_000_000, "save").unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn names_and_times() {
        assert_eq!(folder_name(Path::new("/a")), folder_name(Path::new("/a")));
        assert_ne!(folder_name(Path::new("/a")), folder_name(Path::new("/b")));
        assert_eq!(folder_name(Path::new("/a")).len(), 16);
        let w = when(0);
        assert_eq!(w.len(), "1970-01-01 00:00:00".len());
        assert_eq!(&w[4..5], "-");
        assert_eq!(&w[13..14], ":");
    }
}
