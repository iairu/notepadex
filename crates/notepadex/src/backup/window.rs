//! The windows of Settings > Back Up NotepadEX... and Restore a Backup...
//! ([`auto`] has its own).

use super::archive::{self, Report};
use super::auto;
use super::restore::{self, Prepared};
use super::{Manifest, Part, Progress, Roots, CANCELLED, EXTENSION};
use crate::app::App;
use crate::encryption::wipe;
use egui::{RichText, Ui};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

pub const CMD_BACK_UP: i32 = 909_100;
pub const CMD_RESTORE: i32 = 909_101;
pub const CMD_AUTOMATIC: i32 = 909_102;
const ITEMS: [(&str, i32); 3] = [
    ("Back Up NotepadEX...", CMD_BACK_UP),
    ("Automatic Backups...", CMD_AUTOMATIC),
    ("Restore a Backup...", CMD_RESTORE),
];
pub(super) const WIDTH: f32 = 520.0;
/// The file has everything in it, and may lie around for years.
pub(super) const SHORTEST: usize = 8;
pub(super) const WARN_NOT_OPEN: &str = "Some text is encrypted with a key that could not be read from {}. It opens on this computer only.";

pub fn handles(id: i32) -> bool {
    (CMD_BACK_UP..=CMD_AUTOMATIC).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    ITEMS
        .into_iter()
        .map(|(t, id)| (format!("Settings: {t}"), id))
}

/// The entries of the Settings menu.
pub fn menu(app: &App, ui: &mut Ui, clicked: &mut Option<i32>) {
    for (title, id) in ITEMS {
        let mut button = egui::Button::new(title);
        if let Some(s) = app.shortcut_text.get(&id) {
            button = button.shortcut_text(s.as_str());
        }
        if ui.add(button).clicked() {
            *clicked = Some(id);
        }
    }
}

/// Work on another thread, and what comes of it.
pub(super) struct Job<T> {
    pub(super) progress: Arc<Progress>,
    result: Receiver<T>,
}

impl<T: Send + 'static> Job<T> {
    pub(super) fn start(
        ctx: &egui::Context,
        work: impl FnOnce(&Progress) -> T + Send + 'static,
    ) -> Job<T> {
        let progress = Arc::new(Progress::default());
        let (send, result) = channel();
        let (ctx, p) = (ctx.clone(), progress.clone());
        // without a thread, the channel closes, which tells it
        let _ = std::thread::Builder::new()
            .name("backup".into())
            .spawn(move || {
                let _ = send.send(work(&p));
                ctx.request_repaint();
            });
        Job { progress, result }
    }

    /// None while it goes on.
    pub(super) fn poll(&self) -> Option<Result<T, String>> {
        match self.result.try_recv() {
            Ok(t) => Some(Ok(t)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("It stopped with an error.".into())),
        }
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

#[derive(Default)]
pub struct State {
    back_up: Option<BackUp>,
    restore: Option<Restore>,
    pub(super) auto: auto::State,
}

struct BackUp {
    parts: BTreeSet<Part>,
    password: String,
    confirm: String,
    sizes: BTreeMap<Part, u64>,
    sizing: Option<Job<BTreeMap<Part, u64>>>,
    error: Option<String>,
    dest: PathBuf,
    writing: Option<Job<Result<Report, String>>>,
    done: Option<Report>,
}

#[derive(Default)]
struct Restore {
    path: PathBuf,
    password: String,
    error: Option<String>,
    opening: Option<Job<Result<Manifest, String>>>,
    manifest: Option<Manifest>,
    parts: BTreeSet<Part>,
    unpacking: Option<Job<Result<Prepared, String>>>,
    ready: Option<Prepared>,
}

impl Drop for BackUp {
    fn drop(&mut self) {
        wipe(&mut self.password);
        wipe(&mut self.confirm);
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        wipe(&mut self.password);
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_BACK_UP if app.backup.back_up.is_none() => {
            app.backup.back_up = Some(BackUp {
                parts: Part::ALL.into(),
                password: String::new(),
                confirm: String::new(),
                sizes: BTreeMap::new(),
                sizing: Some(Job::start(ctx, |_| archive::sizes(&Roots::here()))),
                error: None,
                dest: PathBuf::new(),
                writing: None,
                done: None,
            });
        }
        CMD_RESTORE if app.backup.restore.is_none() => {
            let picked = rfd::FileDialog::new()
                .set_title("Restore a Backup")
                .add_filter("NotepadEX backup", &[EXTENSION])
                .pick_file();
            if let Some(path) = picked {
                open(app, path);
            }
        }
        CMD_AUTOMATIC => auto::run(app, ctx),
        _ => {}
    }
}

/// Asks for the password of a backup.
pub fn open(app: &mut App, path: PathBuf) {
    let mut w = Restore::default();
    w.path = path;
    app.backup.restore = Some(w);
}

/// Says what the start restored.
pub fn startup(app: &mut App) {
    if let Some(told) = restore::done() {
        app.dialogs.message("Restore a Backup", told);
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    auto::work(app, ctx);
    auto::show(app, ctx);
    if let Some(mut w) = app.backup.back_up.take() {
        if show_back_up(app, ctx, &mut w) {
            app.backup.back_up = Some(w);
        }
    }
    if let Some(mut w) = app.backup.restore.take() {
        if show_restore(app, ctx, &mut w) {
            app.backup.restore = Some(w);
        }
    }
}

pub(super) fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => crate::said!("{bytes} bytes"),
        1024..1_048_576 => format!("{} KB", bytes / 1024),
        1_048_576..1_073_741_824 => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
        _ => format!("{:.2} GB", bytes as f64 / 1_073_741_824.0),
    }
}

pub(super) fn check_parts(
    ui: &mut Ui,
    chosen: &mut BTreeSet<Part>,
    there: &BTreeSet<Part>,
    sizes: &BTreeMap<Part, u64>,
) {
    for part in Part::ALL.into_iter().filter(|p| there.contains(p)) {
        let mut on = chosen.contains(&part);
        let mut label = crate::native_lang::ui(part.label()).into_owned();
        if let Some(s) = sizes.get(&part).filter(|_| part != Part::Passwords) {
            label += &format!(" ({})", size(*s));
        }
        if ui.checkbox(&mut on, label).changed() {
            match on {
                true => chosen.insert(part),
                false => chosen.remove(&part),
            };
        }
        ui.indent(part.label(), |ui| {
            ui.label(RichText::new(part.about()).small().weak());
        });
    }
}

pub(super) fn password_field(ui: &mut Ui, label: &str, value: &mut String, focus: bool) -> bool {
    let name = ui.label(label);
    let field = egui::TextEdit::singleline(value)
        .password(true)
        .desired_width(crate::narrow::field(ui.ctx(), 260.0));
    let r = ui.add(field).labelled_by(name.id);
    if focus && ui.memory(|m| m.focused().is_none()) {
        r.request_focus();
    }
    r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

pub(super) fn error_label(ui: &mut Ui, error: Option<&String>) {
    if let Some(e) = error {
        ui.add_space(4.0);
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
}

pub(super) fn bar(ui: &mut Ui, what: &str, progress: &Progress) -> bool {
    ui.label(what);
    ui.add(egui::ProgressBar::new(progress.part()).show_percentage());
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(100));
    ui.add_space(8.0);
    ui.button("Cancel").clicked()
}

// ----- backing up -----------------------------------------------------------

/// The documents whose unsaved changes no session has, so no backup either.
fn left_out(app: &App) -> Vec<String> {
    let kept = app.session.persist && crate::file_prefs::snapshot_mode(app);
    let is_out = |t: &&crate::app::Tab| {
        let is_lost = t.doc.is_outside() && !crate::huge_view::kept::is_kept(app, t.id);
        t.doc.is_dirty() && (!kept || is_lost)
    };
    app.tabs.iter().filter(is_out).map(|t| t.name()).collect()
}

fn show_back_up(app: &mut App, ctx: &egui::Context, w: &mut BackUp) -> bool {
    if let Some(sizes) = w.sizing.as_ref().and_then(Job::poll) {
        w.sizes = sizes.unwrap_or_default();
        w.sizing = None;
    }
    if let Some(result) = w.writing.as_ref().and_then(Job::poll) {
        w.writing = None;
        match result.and_then(|r| r) {
            Ok(report) => {
                wipe(&mut w.password);
                wipe(&mut w.confirm);
                w.done = Some(report);
            }
            Err(e) if e == CANCELLED => {}
            Err(e) => w.error = Some(format!("The backup was not made: {e}")),
        }
    }
    let mut open = true;
    let (mut begin, mut close) = (false, false);
    let title = "Back Up NotepadEX";
    let out = left_out(app);
    crate::os_window::simple(ctx, "back-up", title, WIDTH, &mut open, |ui| {
        if let Some(job) = &w.writing {
            if bar(
                ui,
                "Writing the backup, and reading it back...",
                &job.progress,
            ) {
                job.progress.cancel();
            }
            return;
        }
        if let Some(report) = &w.done {
            ui.strong("The backup is made.");
            ui.label(crate::said!(
                "{} files, {}: {}",
                report.files,
                size(report.bytes),
                w.dest.display()
            ));
            ui.add_space(4.0);
            ui.label(
                "On the new computer, install NotepadEX and choose Settings > Restore a Backup...",
            );
            let warn = ui.visuals().warn_fg_color;
            if report.no_key > 0 {
                ui.add_space(4.0);
                let store = crate::vault::store_name();
                ui.colored_label(warn, WARN_NOT_OPEN.replace("{}", store));
            }
            if report.no_password > 0 {
                ui.add_space(4.0);
                ui.colored_label(
                    warn,
                    format!(
                        "{} database passwords could not be read and are not in the backup.",
                        report.no_password
                    ),
                );
            }
            ui.add_space(10.0);
            close = ui.button("Close").clicked();
            return;
        }
        ui.label("Everything NotepadEX keeps for you, in one encrypted file. Restore it on a new computer, or here.");
        ui.add_space(8.0);
        check_parts(ui, &mut w.parts, &Part::ALL.into(), &w.sizes);
        ui.add_space(8.0);
        let mut enter = false;
        egui::Grid::new("back-up-password")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                enter |= password_field(ui, "Password", &mut w.password, true);
                ui.end_row();
                enter |= password_field(ui, "Confirm", &mut w.confirm, false);
                ui.end_row();
            });
        ui.label("Without this password nobody can open the backup, not even you.");
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Files of your own are not in it, only which ones are open. Copy those yourself.",
            )
            .weak(),
        );
        if !out.is_empty() && w.parts.contains(&Part::Documents) {
            ui.add_space(4.0);
            let warn = ui.visuals().warn_fg_color;
            ui.colored_label(
                warn,
                format!(
                    "Save these first, their unsaved changes will not be in the backup: {}",
                    out.join(", ")
                ),
            );
        }
        error_label(ui, w.error.as_ref());
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let can = !w.parts.is_empty();
            begin = ui
                .add_enabled(can, egui::Button::new("Back Up..."))
                .clicked()
                || (enter && can);
            close = ui.button("Cancel").clicked();
        });
    });
    if begin {
        w.error = None;
        if w.password.chars().count() < SHORTEST {
            w.error = Some(format!(
                "The password needs at least {SHORTEST} characters."
            ));
        } else if w.password != w.confirm {
            w.error = Some("The passwords do not match.".into());
            wipe(&mut w.confirm);
        } else if let Some(dest) = pick_dest() {
            start_back_up(app, ctx, w, dest);
        }
    }
    open && !close
}

fn pick_dest() -> Option<PathBuf> {
    let picked = rfd::FileDialog::new()
        .set_title("Back Up NotepadEX")
        .set_file_name(format!("NotepadEX.{EXTENSION}"))
        .add_filter("NotepadEX backup", &[EXTENSION])
        .save_file()?;
    let named = picked.extension().is_some_and(|e| e == EXTENSION);
    let with_ending = || {
        let mut name = picked.clone().into_os_string();
        name.push(format!(".{EXTENSION}"));
        PathBuf::from(name)
    };
    // (the system asked about replacing the name it knew)
    Some(match named {
        true => picked,
        false if with_ending().exists() => picked,
        false => with_ending(),
    })
}

fn start_back_up(app: &mut App, ctx: &egui::Context, w: &mut BackUp, dest: PathBuf) {
    // what was changed a moment ago is in it
    crate::config::Config::flush(app, ctx.input(|i| i.time));
    if w.parts.contains(&Part::Documents)
        && app.session.persist
        && !crate::session::write(app, true)
    {
        w.error = Some("The open documents could not be stored, so they would be missing.".into());
        return;
    }
    crate::huge_view::kept::flush(app);
    w.dest = dest.clone();
    let parts = w.parts.clone();
    let mut password = w.password.clone();
    w.writing = Some(Job::start(ctx, move |progress| {
        let r = archive::write(&Roots::here(), &parts, &dest, &password, progress);
        wipe(&mut password);
        r
    }));
}

// ----- restoring ------------------------------------------------------------

fn show_restore(app: &mut App, ctx: &egui::Context, w: &mut Restore) -> bool {
    if let Some(result) = w.opening.as_ref().and_then(Job::poll) {
        w.opening = None;
        match result.and_then(|r| r) {
            Ok(m) => {
                w.parts = m.parts.clone();
                w.manifest = Some(m);
            }
            Err(e) => {
                wipe(&mut w.password);
                w.error = Some(e);
            }
        }
    }
    if let Some(result) = w.unpacking.as_ref().and_then(Job::poll) {
        w.unpacking = None;
        match result.and_then(|r| r) {
            Ok(p) => {
                wipe(&mut w.password);
                w.ready = Some(p);
            }
            Err(e) if e == CANCELLED => {}
            Err(e) => w.error = Some(format!("The backup was not restored: {e}")),
        }
    }
    let others = w.ready.is_some() && crate::platform::other_windows_running(app);
    let mut open = true;
    let mut ask = None;
    let title = "Restore a Backup";
    crate::os_window::simple(ctx, "restore-backup", title, WIDTH, &mut open, |ui| {
        ask = restore_ui(ui, w, others);
    });
    match ask {
        Some(Ask::Open) => {
            w.error = None;
            let (path, password) = (w.path.clone(), w.password.clone());
            w.opening = Some(Job::start(ctx, move |_| {
                archive::manifest(&path, &password)
            }));
        }
        Some(Ask::Restore) => {
            w.error = None;
            let (path, password, parts) = (w.path.clone(), w.password.clone(), w.parts.clone());
            w.unpacking = Some(Job::start(ctx, move |progress| {
                restore::prepare(&Roots::here(), &path, &password, &parts, progress)
            }));
        }
        Some(Ask::Restart) => {
            crate::safe_start::restart(app);
            return false;
        }
        Some(Ask::Undo) => {
            restore::forget(&Roots::here());
            return false;
        }
        Some(Ask::Close) => return false,
        None => {}
    }
    open
}

enum Ask {
    Open,
    Restore,
    Restart,
    Undo,
    Close,
}

fn restore_ui(ui: &mut Ui, w: &mut Restore, others: bool) -> Option<Ask> {
    let mut ask = None;
    if let Some(ready) = &w.ready {
        ui.strong("The backup is ready.");
        ui.label("It takes the place of your settings when NotepadEX starts again. The documents open now stay, beside those of the backup.");
        for note in &ready.notes {
            ui.add_space(4.0);
            ui.label(note);
        }
        if others {
            ui.add_space(4.0);
            let warn = ui.visuals().warn_fg_color;
            ui.colored_label(warn, "Close the other NotepadEX windows first.");
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let restart = egui::Button::new("Restart Now");
            if ui.add_enabled(!others, restart).clicked() {
                ask = Some(Ask::Restart);
            }
            if ui.button("At the Next Start").clicked() {
                ask = Some(Ask::Close);
            }
            if ui.button("Don't Restore").clicked() {
                ask = Some(Ask::Undo);
            }
        });
        return ask;
    }
    if let Some(job) = &w.unpacking {
        if bar(ui, "Unpacking the backup...", &job.progress) {
            job.progress.cancel();
        }
        return None;
    }
    let name = w.path.file_name().unwrap_or_default().to_string_lossy();
    if let Some(m) = &w.manifest {
        let day = crate::cloud::ago(m.created_ms);
        ui.strong(name.as_ref());
        ui.label(format!(
            "Made {day} on \"{}\" with NotepadEX {}.",
            m.computer, m.version
        ));
        ui.add_space(8.0);
        check_parts(ui, &mut w.parts, &m.parts, &BTreeMap::new());
        ui.add_space(8.0);
        ui.label("Settings here are replaced, and kept in a folder beside the new ones. Sessions are added to those here.");
        ui.label("Restore only backups you made: they bring scripts and plugins that run on this computer.");
        error_label(ui, w.error.as_ref());
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let can = !w.parts.is_empty();
            if ui.add_enabled(can, egui::Button::new("Restore")).clicked() {
                ask = Some(Ask::Restore);
            }
            if ui.button("Cancel").clicked() {
                ask = Some(Ask::Close);
            }
        });
        return ask;
    }
    ui.label(format!("Enter the password of \"{name}\"."));
    ui.add_space(8.0);
    let busy = w.opening.is_some();
    let mut enter = false;
    ui.add_enabled_ui(!busy, |ui| {
        ui.horizontal(|ui| {
            enter = password_field(ui, "Password", &mut w.password, true);
            if busy {
                ui.spinner();
            }
        });
    });
    error_label(ui, w.error.as_ref());
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        let can = !busy && !w.password.is_empty();
        if ui.add_enabled(can, egui::Button::new("Open")).clicked() || (enter && can) {
            ask = Some(Ask::Open);
        }
        if ui.button("Cancel").clicked() {
            ask = Some(Ask::Close);
        }
    });
    ask
}

/// Whether a file is a backup by its name: opening it offers to restore it.
pub fn is_backup(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}
