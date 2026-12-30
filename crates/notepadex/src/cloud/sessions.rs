//! Synced sessions: every window is a session, and every session with
//! documents is in the cloud (see `nex-sync`'s `engine/sessions.rs`).
//!
//! * Desktop: each window has a session of its own (`app.session.id`, see
//!   `session.rs`), which is also its id in the cloud. At launch, the
//!   first window looks for sessions of the cloud that this device has
//!   never had: one opens in a window of its own (`notepadex --session
//!   <id>`); several open the session manager instead, where the user
//!   picks what to open, merge or delete. A window closed while others
//!   stay open marks its session closed, and no device opens a closed
//!   session on its own again.
//! * Web (one window, as on a phone): when the cloud is linked and the cloud
//!   has sessions, the session manager comes first: continue a session,
//!   open another one, merge several, start a new one, or delete some.
//!
//! Sessions with nothing but empty documents are neither listed nor
//! opened, and the sync engine removes them from the cloud.

use super::Cloud;
use crate::app::App;
use crate::motion::UiExt as _;
use nex_sync::host::{Command, Host};
use nex_sync::{DocId, SessionId, SessionInfo};
use std::collections::{BTreeSet, HashMap, HashSet};

/// Desktop: true when NotepadEX was started without `--session` or
/// `--new-window`; that window opens the sessions of the cloud.
fn plain_launch() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        !std::env::args().any(|a| a == "--session" || a == "--new-window")
    }
    #[cfg(target_arch = "wasm32")]
    {
        false
    }
}

/// The session manager: Settings > Synced Sessions..., and what a launch
/// shows when the cloud has several sessions to pick from.
#[derive(Default)]
pub struct Manager {
    pub open: bool,
    /// Ticked rows, for the actions on several sessions at once.
    selected: BTreeSet<SessionId>,
    /// Shows only sessions whose device or documents contain it.
    filter: String,
    /// The document shown in a session's preview.
    preview: Option<(SessionId, DocId)>,
    /// The beginning of documents, as the cloud sent it.
    previews: HashMap<DocId, String>,
    requested: HashSet<DocId>,
    /// Sessions whose deletion waits for a second click.
    confirm_delete: Option<Vec<SessionId>>,
    /// Sessions this device sees for the first time (launch).
    fresh: HashSet<SessionId>,
    /// Desktop: sessions shown by another window of this device.
    held: HashSet<SessionId>,
    /// What the last action did.
    notice: Option<String>,
}

/// What the user asked for in the session manager.
enum Intent {
    Open(Vec<SessionId>),
    /// Into the window's own session.
    MergeHere(Vec<SessionId>),
    /// Into the most recent of them.
    MergeTogether(Vec<SessionId>),
    Delete(Vec<SessionId>),
    NewSession,
    Preview(SessionId, DocId),
}

/// A name for this device, shown in the session pickers of the others.
pub fn device_name() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        let agent = web_sys::window()
            .and_then(|w| w.navigator().user_agent().ok())
            .unwrap_or_default();
        let kind = [
            ("iPhone", "iPhone"),
            ("iPad", "iPad"),
            ("Android", "Android"),
            ("Mac OS X", "Mac"),
            ("Windows", "Windows"),
            ("Linux", "Linux"),
        ]
        .iter()
        .find(|(needle, _)| agent.contains(needle))
        .map(|(_, name)| *name)
        .unwrap_or("Browser");
        crate::said!("{kind}, web app")
    }
    // (asked for again and again, and its file is on a disk)
    #[cfg(not(target_arch = "wasm32"))]
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    #[cfg(not(target_arch = "wasm32"))]
    let find = || {
        let os = match std::env::consts::OS {
            "windows" => "Windows",
            "macos" => "Mac",
            "linux" => "Linux",
            other => other,
        };
        let host = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .ok()
            .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
            .map(|h| h.trim().to_owned())
            .filter(|h| !h.is_empty());
        match host {
            Some(host) => format!("{os}, {host}"),
            None => os.to_owned(),
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    NAME.get_or_init(find).clone()
}

pub fn now_ms() -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now() as u64
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

pub fn ago(ms: u64) -> String {
    let s = now_ms().saturating_sub(ms) / 1000;
    match s {
        0..=59 => "just now".into(),
        60..=3599 => crate::said!("{} min ago", s / 60),
        3600..=86_399 => crate::said!("{} h ago", s / 3600),
        86_400..=172_799 => "1 day ago".into(),
        _ => crate::native_lang::ago((s / 86_400) as i64, "day"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn load_set(name: &str) -> Vec<SessionId> {
    Host::load(name)
        .map(|t| {
            t.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
fn save_set(name: &str, set: &[SessionId]) {
    Host::save(name, &set.join("\n"));
}

/// Before the first sync: nothing is opened until the window's session is
/// known (desktop: at the first frame; web: when the user has picked one).
pub(super) fn start(cloud: &mut Cloud, host: &Host) {
    cloud.links_name = "links".into();
    // each tab of the browser has a session of its own
    #[cfg(target_arch = "wasm32")]
    {
        cloud.links_name = format!("links-{}", crate::platform::web_store::place());
    }
    host.send(Command::Attach { session: None });
}

/// At the first frame, when the window's session is known.
pub(super) fn init(app: &App, cloud: &mut Cloud) {
    cloud.initialized = true;
    let sid = app.session.id.clone();
    if cfg!(target_arch = "wasm32") {
        // The session this browser had; the picker offers it first.
        cloud.previous_session = Some(sid);
        return;
    }
    cloud.home = plain_launch();
    cloud.links_name = format!("links-{sid}");
    cloud.links = Host::load(&cloud.links_name)
        .map(|t| super::links_from_text(&t))
        .unwrap_or_default();
    cloud.saved_links = cloud.links.clone();
    cloud.previous_session = Some(sid.clone());
    cloud.send(Command::Attach {
        session: Some(sid.clone()),
    });
    cloud.send(Command::SetSession {
        order: Vec::new(),
        active: None,
        device: device_name(),
    });
    cloud.session = Some(sid);
}

/// The sessions of the cloud after a sync.
pub(super) fn arrived(app: &mut App, cloud: &mut Cloud, list: Vec<SessionInfo>) {
    cloud.sessions = list;
    let ids: HashSet<&SessionId> = cloud.sessions.iter().map(|s| &s.id).collect();
    let manager = &mut cloud.manager;
    manager.selected.retain(|s| ids.contains(s));
    if manager
        .preview
        .as_ref()
        .is_some_and(|(s, _)| !ids.contains(s))
    {
        manager.preview = None;
    }
    manager.held = held_elsewhere(&cloud.sessions, cloud.session.as_deref());
    if cloud.session.is_none() && !cloud.manager.open && cloud.initialized {
        if cloud.sessions.is_empty() {
            // Nothing to pick from: the window's session continues.
            let sid = cloud.previous_session.clone();
            choose(app, cloud, sid);
        } else {
            open_manager(cloud);
        }
    }
    if cloud.home && !cloud.windows_launched {
        cloud.windows_launched = true;
        launch_windows(cloud);
    }
}

/// Desktop: the sessions that a running window of this device shows.
fn held_elsewhere(sessions: &[SessionInfo], own: Option<&str>) -> HashSet<SessionId> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(store) = nex_session::store::Store::open_default() else {
            return HashSet::new();
        };
        sessions
            .iter()
            .filter(|s| Some(s.id.as_str()) != own && store.is_held(&s.id))
            .map(|s| s.id.clone())
            .collect()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (sessions, own);
        HashSet::new()
    }
}

/// Desktop, at launch: the sessions of the cloud this device has never
/// had, that are not closed. Sessions it had are its own business
/// (`session.rs` reopens the windows of the last run; a session whose
/// window the user closed stays closed). One opens in a window of its own;
/// several open the session manager, so that a launch never brings up a
/// pile of windows.
fn launch_windows(cloud: &mut Cloud) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let store = nex_session::store::Store::open_default();
        let mut seen = load_set("seen-sessions");
        let own = cloud.session.clone().unwrap_or_default();
        let new: Vec<SessionId> = cloud
            .sessions
            .iter()
            .filter(|s| {
                let local = store.as_ref().is_some_and(|st| st.load(&s.id).is_some());
                s.id != own && !s.closed && !seen.contains(&s.id) && !local
            })
            .map(|s| s.id.clone())
            .collect();
        match new.as_slice() {
            [] => {}
            [one] => crate::platform::reopen(one),
            _ => {
                cloud.manager.fresh = new.iter().cloned().collect();
                open_manager(cloud);
            }
        }
        for sid in cloud.sessions.iter().map(|s| &s.id).chain([&own]) {
            if !seen.contains(sid) {
                seen.push(sid.clone());
            }
        }
        save_set("seen-sessions", &seen);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = cloud;
}

fn open_manager(cloud: &mut Cloud) {
    let manager = &mut cloud.manager;
    manager.open = true;
    manager.notice = None;
    manager.confirm_delete = None;
    manager.held = held_elsewhere(&cloud.sessions, cloud.session.as_deref());
}

/// Settings > Synced Sessions...
pub(super) fn show_manager(cloud: &mut Cloud) {
    open_manager(cloud);
    // A fresh list.
    cloud.next_sync = 0.0;
}

/// Made-up sessions in the manager, for screenshots of it.
pub(super) fn demo(cloud: &mut Cloud) {
    let now = now_ms();
    let session =
        |id: &str, device: &str, mins: u64, docs: &[(&str, u64)], closed: bool| SessionInfo {
            id: id.into(),
            device: device.into(),
            updated_ms: now - mins * 60_000,
            docs: docs
                .iter()
                .enumerate()
                .map(|(i, (n, _))| (format!("{id}{i}"), n.to_string()))
                .collect(),
            sizes: docs.iter().map(|(_, s)| *s).collect(),
            active: Some(format!("{id}0")),
            closed,
        };
    cloud.initialized = true;
    cloud.max_mb = 20;
    cloud.session = Some("own".into());
    cloud.sessions = vec![
        session("own", "Mac, studio", 0, &[("notes.md", 2210)], false),
        session(
            "a1",
            "Windows, DESKTOP-7Q",
            12,
            &[("todo.txt", 840), ("main.rs", 12_400), ("new 3", 96)],
            false,
        ),
        session("b2", "iPhone, web app", 190, &[("groceries", 120)], false),
        session(
            "c3",
            "Windows, DESKTOP-7Q",
            60 * 26,
            &[
                ("draft.md", 5_300),
                ("scan.pdf", 48_000_000),
                ("config.toml", 410),
            ],
            true,
        ),
        session(
            "d4",
            "Linux, thinkpad",
            60 * 24 * 4,
            &[("new 1", 18)],
            false,
        ),
    ];
    let manager = &mut cloud.manager;
    manager.open = true;
    manager.fresh = ["a1", "b2", "d4"].iter().map(|s| s.to_string()).collect();
    manager.selected = ["b2", "d4"].iter().map(|s| s.to_string()).collect();
    manager.preview = Some(("a1".into(), "a10".into()));
    manager.previews.insert(
        "a10".into(),
        "- [x] session manager\n- [ ] discard empty sessions\n- [ ] merge sessions\n\nShip it \
         to develop first."
            .into(),
    );
}

/// The beginning of documents, for the previews.
pub(super) fn previews_arrived(cloud: &mut Cloud, previews: Vec<(DocId, String)>) {
    for (doc, text) in previews {
        cloud.manager.previews.insert(doc, text);
    }
}

/// Tells the engine the order of the tabs. Returns true when it changed.
pub(super) fn report(app: &App, cloud: &mut Cloud) -> bool {
    let order: Vec<DocId> = app
        .tabs
        .iter()
        .filter_map(|t| cloud.tracked.get(&t.id).map(|tr| tr.doc.clone()))
        .collect();
    let active = app
        .tabs
        .get(app.active)
        .and_then(|t| cloud.tracked.get(&t.id))
        .map(|tr| tr.doc.clone());
    let state = (order, active);
    if cloud.sent_session.as_ref() == Some(&state) {
        return false;
    }
    cloud.send(Command::SetSession {
        order: state.0.clone(),
        active: state.1.clone(),
        device: device_name(),
    });
    cloud.sent_session = Some(state);
    true
}

/// True for a tab whose content may be nowhere but here: it is carried
/// into the session the user picks.
fn unsynced(cloud: &Cloud, tab: &crate::app::Tab) -> bool {
    if tab.doc.path.is_none() && tab.doc.len_chars() == 0 {
        return false;
    }
    let link = cloud
        .restored
        .get(&tab.id)
        .and_then(|doc| cloud.links.iter().find(|l| l.doc == *doc));
    match link {
        Some(link) => link.hash != cloud.hash(&tab.doc.to_bytes()),
        None => true,
    }
}

/// Makes `session` (a new one for `None`) the session of the window.
fn choose(app: &mut App, cloud: &mut Cloud, session: Option<SessionId>) {
    let sid = session.unwrap_or_else(crate::session::new_id);
    if cloud.previous_session.as_ref() != Some(&sid) {
        // The tabs restored here belong to the previous session, which
        // keeps them in the cloud. What the cloud may not have yet comes
        // along, as new documents of the picked session.
        let keep: Vec<u64> = app
            .tabs
            .iter()
            .filter(|t| unsynced(cloud, t))
            .map(|t| t.id)
            .collect();
        for id in &keep {
            if let Some(doc) = cloud.restored.remove(id) {
                cloud.links.retain(|l| l.doc != doc);
            }
        }
        cloud.restored.clear();
        app.tabs.retain(|t| keep.contains(&t.id));
        if app.tabs.is_empty() {
            app.new_document();
        }
        app.activate(app.active.min(app.tabs.len() - 1));
    }
    app.session.id = sid.clone();
    cloud.previous_session = Some(sid.clone());
    cloud.send(Command::Attach {
        session: Some(sid.clone()),
    });
    cloud.session = Some(sid);
    cloud.sent_session = None;
    cloud.manager.open = false;
    cloud.next_sync = 0.0;
}

pub(super) fn size_text(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{:.1} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// A short badge next to a session's title.
fn badge(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    // the colour of a selection is made to be behind text, not to be text
    let v = ui.visuals();
    let color = crate::theme::legible(color, v.window_fill, v.text_color());
    egui::Frame::new()
        .fill(color.gamma_multiply(0.18))
        .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.6)))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.add(egui::Label::new(egui::RichText::new(text).small().color(color)).extend());
        });
}

/// Where the docking manager keeps the session manager pane.
const DOCK_KEY: &str = "synced_sessions";

/// While the web app has no session yet, the session manager is a modal
/// that has to be answered.
pub(super) fn show_manager_window(app: &mut App, ctx: &egui::Context) {
    if !app.cloud.manager.open || app.cloud.session.is_some() {
        return;
    }
    let mut intents = Vec::new();
    crate::a11y::modal(ctx, egui::Id::unique("session_manager_pick"), |ui| {
        ui.set_width(560.0_f32.min(ctx.content_rect().width() - 40.0));
        ui.heading("Pick a session");
        let height = (ctx.content_rect().height() * 0.55).max(160.0);
        body(ui, ctx, &mut app.cloud, true, height, &mut intents);
    });
    for intent in intents {
        apply(app, ctx, intent);
    }
}

/// Otherwise it is a pane like the others: floating over the editor at
/// first (as a window), and docked on any side of the main window from
/// its caption's menu or by dragging the caption to an edge.
pub(super) fn panel_ui(app: &mut App, ui: &mut egui::Ui) {
    if !app.cloud.manager.open || app.cloud.session.is_none() {
        return;
    }
    let ctx = ui.ctx().clone();
    let place = app.panels.dock.place(DOCK_KEY, crate::dock::Place::Float);
    let mut dock = std::mem::take(&mut app.panels.dock);
    let fill = app.theme.bg;
    let theme = app.theme;
    let mut intents = Vec::new();
    let mut close = false;
    let cloud = &mut app.cloud;
    if place == crate::dock::Place::Float && !dock_has_float(&dock) {
        // A window's size, in the middle, the first time.
        let screen = ctx.content_rect();
        dock.set_float(
            DOCK_KEY,
            egui::Rect::from_center_size(
                screen.center(),
                egui::vec2(
                    600.0_f32.min(screen.width() - 40.0),
                    520.0_f32.min(screen.height() - 60.0),
                ),
            ),
        );
    }
    dock.show(ui, DOCK_KEY, place, 380.0, fill, |ui, dock| {
        if dock
            .caption(ui, DOCK_KEY, "Synced Sessions", place, &theme)
            .close
        {
            close = true;
        }
        egui::Frame::new().inner_margin(8).show(ui, |ui| {
            // The list takes what the pane has left, less the actions below.
            body(ui, &ctx, cloud, false, -110.0, &mut intents);
        });
    });
    app.panels.dock = dock;
    if close {
        let manager = &mut app.cloud.manager;
        manager.open = false;
        manager.fresh.clear();
        manager.confirm_delete = None;
    }
    for intent in intents {
        apply(app, &ctx, intent);
    }
}

/// True once the pane has had a floating place.
fn dock_has_float(dock: &crate::dock::Docking) -> bool {
    dock.has_float(DOCK_KEY)
}

fn body(
    ui: &mut egui::Ui,
    _ctx: &egui::Context,
    cloud: &mut Cloud,
    picking: bool,
    // Negative: fill the room left but that much.
    list_height: f32,
    intents: &mut Vec<Intent>,
) {
    let own = cloud.session.clone();
    let desktop = !cfg!(target_arch = "wasm32");
    let max_mb = cloud.max_mb;
    let manager = &mut cloud.manager;
    let sessions = &cloud.sessions;
    let total_docs: usize = sessions.iter().map(|s| s.docs.len()).sum();
    ui.label(
        "Each session is the set of documents open in one window, on this device or \
         another one, kept in the cloud. Sessions with nothing but empty documents \
         are removed by themselves.",
    );
    if !manager.fresh.is_empty() {
        ui.add_space(4.0);
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!(
                "{} sessions from other devices are new here. Pick what to open, merge \
                 or delete; closing this window leaves them in the cloud.",
                manager.fresh.len()
            ),
        );
    }
    if cloud.pause.on {
        ui.add_space(4.0);
        let warn = ui.visuals().warn_fg_color;
        let text = "Cloud sync is paused: this list is of before, and what you do here happens \
                    in the cloud once you resume it.";
        super::icons::line(ui, super::Icon::Pause, warn, text);
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(crate::said!(
            "{} session(s), {} document(s)",
            sessions.len(),
            total_docs
        ));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut manager.filter)
                    .hint_text("Filter by device or document")
                    .desired_width(200.0),
            );
        });
    });
    let needle = manager.filter.trim().to_lowercase();
    let shown: Vec<&SessionInfo> = sessions
        .iter()
        .filter(|s| {
            needle.is_empty()
                || s.device.to_lowercase().contains(&needle)
                || s.docs
                    .iter()
                    .any(|(_, n)| n.to_lowercase().contains(&needle))
        })
        .collect();
    // Sessions an action on several may touch: not this window's, not one
    // another window of this device shows.
    let free = |s: &SessionInfo| Some(&s.id) != own.as_ref() && !manager.held.contains(&s.id);
    ui.horizontal_wrapped(|ui| {
        if ui.small_button("Select all").clicked() {
            manager.selected = shown
                .iter()
                .filter(|s| free(s))
                .map(|s| s.id.clone())
                .collect();
        }
        if ui.small_button("Select closed").clicked() {
            manager.selected = shown
                .iter()
                .filter(|s| s.closed && free(s))
                .map(|s| s.id.clone())
                .collect();
        }
        if !manager.fresh.is_empty() && ui.small_button("Select new").clicked() {
            manager.selected = shown
                .iter()
                .filter(|s| manager.fresh.contains(&s.id) && free(s))
                .map(|s| s.id.clone())
                .collect();
        }
        if ui.small_button("Select none").clicked() {
            manager.selected.clear();
        }
    });
    ui.separator();

    // Negative: all the room left but that much.
    let list_height = if list_height < 0.0 {
        (ui.available_height() + list_height).max(120.0)
    } else {
        list_height
    };
    egui::ScrollArea::vertical()
        .max_height(list_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if shown.is_empty() {
                ui.weak(if sessions.is_empty() {
                    "The cloud holds no other session."
                } else {
                    "No session matches the filter."
                });
            }
            for session in &shown {
                let sid = &session.id;
                let is_own = Some(sid) == own.as_ref();
                let held = manager.held.contains(sid);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        let mut ticked = manager.selected.contains(sid);
                        let enabled = !is_own && !held;
                        if ui
                            .add_enabled(enabled, egui::Checkbox::without_text(&mut ticked))
                            .changed()
                        {
                            if ticked {
                                manager.selected.insert(sid.clone());
                            } else {
                                manager.selected.remove(sid);
                            }
                        }
                        ui.strong(&session.device);
                        ui.weak(crate::said!(
                            "· {} · {} tab(s) · {}",
                            ago(session.updated_ms),
                            session.docs.len(),
                            size_text(session.bytes())
                        ));
                        let accent = ui.visuals().selection.bg_fill;
                        let warn = ui.visuals().warn_fg_color;
                        let weak = ui.visuals().weak_text_color();
                        if is_own {
                            badge(ui, "This window", accent);
                        } else if picking && Some(sid) == cloud.previous_session.as_ref() {
                            badge(ui, "Last used here", accent);
                        }
                        if held {
                            badge(ui, "Open in another window", accent);
                        }
                        if manager.fresh.contains(sid) {
                            badge(ui, "New", warn);
                        }
                        if session.closed {
                            badge(ui, "Closed", weak);
                        }
                    });
                    // The tabs, in order; a click shows the beginning of one.
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let limit = u64::from(max_mb) * 1024 * 1024;
                        for (i, (doc, name)) in session.docs.iter().enumerate() {
                            let too_large = session.sizes.get(i).is_some_and(|s| *s > limit);
                            let active = session.active.as_ref() == Some(doc);
                            let current = manager
                                .preview
                                .as_ref()
                                .is_some_and(|(s, d)| s == sid && d == doc);
                            let mut text = egui::RichText::new(name);
                            if active {
                                text = text.strong();
                            }
                            if too_large {
                                text = text.weak().strikethrough();
                            }
                            let tip = if too_large {
                                "Larger than the size limit of synced files \
                                 (Settings > Cloud Sync...): it does not open here."
                            } else if active {
                                "The active tab. Click for a preview."
                            } else {
                                "Click for a preview."
                            };
                            let response = ui.selectable_label(current, text).on_hover_text(tip);
                            if response.clicked() {
                                if current {
                                    manager.preview = None;
                                } else {
                                    intents.push(Intent::Preview(sid.clone(), doc.clone()));
                                }
                            }
                        }
                    });
                    if let Some((_, doc)) = manager.preview.as_ref().filter(|(s, _)| s == sid) {
                        egui::Frame::new()
                            .fill(ui.visuals().extreme_bg_color)
                            .inner_margin(6.0)
                            .corner_radius(4.0)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                match manager.previews.get(doc) {
                                    Some(text) if text.trim().is_empty() => {
                                        ui.weak("(empty)");
                                    }
                                    Some(text) => {
                                        let lines: Vec<&str> = text.lines().take(12).collect();
                                        let mut shown = lines.join("\n");
                                        if text.lines().nth(12).is_some() {
                                            shown.push_str("\n...");
                                        }
                                        ui.label(egui::RichText::new(shown).monospace().small());
                                    }
                                    None => {
                                        ui.horizontal(|ui| {
                                            ui.busy();
                                            ui.weak("Loading the preview...");
                                        });
                                    }
                                }
                            });
                    }
                    if !is_own {
                        ui.horizontal_wrapped(|ui| {
                            let open_tip = if held {
                                "Already open in another window of this device."
                            } else if desktop {
                                "Opens the session in a window of its own."
                            } else {
                                "Continues this session in this tab."
                            };
                            if ui
                                .add_enabled(!held, egui::Button::new("Open"))
                                .on_hover_text(open_tip)
                                .on_disabled_hover_text(open_tip)
                                .clicked()
                            {
                                intents.push(Intent::Open(vec![sid.clone()]));
                            }
                            let here = if picking {
                                "Merge into a new session"
                            } else {
                                "Merge into this window"
                            };
                            if ui
                                .add_enabled(!held, egui::Button::new(here))
                                .on_hover_text(
                                    "Moves its documents here and removes the session; \
                                     nothing is deleted.",
                                )
                                .clicked()
                            {
                                intents.push(Intent::MergeHere(vec![sid.clone()]));
                            }
                            if ui
                                .add_enabled(!held, egui::Button::new("Delete..."))
                                .clicked()
                            {
                                manager.confirm_delete = Some(vec![sid.clone()]);
                            }
                        });
                    }
                });
                ui.add_space(4.0);
            }
        });

    ui.separator();
    if let Some(doomed) = manager.confirm_delete.clone() {
        let docs: usize = sessions
            .iter()
            .filter(|s| doomed.contains(&s.id))
            .map(|s| s.docs.len())
            .sum();
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!(
                "Delete {} session(s) and their {docs} document(s) from the cloud? Their tabs \
                 close on every device. Files of a device stay where they are.",
                doomed.len()
            ),
        );
        ui.horizontal_wrapped(|ui| {
            if ui.button("Delete").clicked() {
                intents.push(Intent::Delete(doomed.clone()));
            }
            if ui.button("Keep").clicked() {
                manager.confirm_delete = None;
            }
        });
        return;
    }
    if let Some(notice) = &manager.notice {
        ui.label(notice.as_str());
    }
    let picked: Vec<SessionId> = sessions
        .iter()
        .filter(|s| manager.selected.contains(&s.id))
        .map(|s| s.id.clone())
        .collect();
    ui.horizontal_wrapped(|ui| {
        let n = picked.len();
        ui.label(crate::said!("{n} selected:"));
        if desktop
            && ui
                .add_enabled(n > 0, egui::Button::new("Open"))
                .on_hover_text("Each in a window of its own.")
                .clicked()
        {
            intents.push(Intent::Open(picked.clone()));
        }
        let here = if picking {
            "Merge into a new session"
        } else {
            "Merge into this window"
        };
        if ui.add_enabled(n > 0, egui::Button::new(here)).clicked() {
            intents.push(Intent::MergeHere(picked.clone()));
        }
        if ui
            .add_enabled(n > 1, egui::Button::new("Merge together"))
            .on_hover_text(
                "Makes one session of them: the most recent one, with the documents of the others.",
            )
            .clicked()
        {
            intents.push(Intent::MergeTogether(picked.clone()));
        }
        if ui
            .add_enabled(n > 0, egui::Button::new("Delete..."))
            .clicked()
        {
            manager.confirm_delete = Some(picked.clone());
        }
    });
    if picking {
        ui.add_space(6.0);
        if ui.button("New session").clicked() {
            intents.push(Intent::NewSession);
        }
    }
}

fn apply(app: &mut App, ctx: &egui::Context, intent: Intent) {
    let mut cloud = std::mem::take(&mut app.cloud);
    let picking = cloud.session.is_none();
    match intent {
        Intent::Preview(sid, doc) => {
            let manager = &mut cloud.manager;
            manager.preview = Some((sid.clone(), doc));
            // The whole session at once: the next tab is there already.
            let docs: Vec<DocId> = cloud
                .sessions
                .iter()
                .find(|s| s.id == sid)
                .map(|s| s.docs.iter().map(|(d, _)| d.clone()).collect())
                .unwrap_or_default();
            let missing: Vec<DocId> = docs
                .into_iter()
                .filter(|_| !cloud.pause.on)
                .filter(|d| {
                    !manager.previews.contains_key(d) && manager.requested.insert(d.clone())
                })
                .collect();
            if !missing.is_empty() {
                cloud.send(Command::Preview { docs: missing });
            }
        }
        Intent::Open(list) => {
            if picking || cfg!(target_arch = "wasm32") {
                // One tab, one session: the first one picked.
                if let Some(sid) = list.into_iter().next() {
                    choose(app, &mut cloud, Some(sid));
                }
            } else {
                #[cfg(not(target_arch = "wasm32"))]
                for sid in &list {
                    crate::platform::reopen(sid);
                }
                let manager = &mut cloud.manager;
                for sid in &list {
                    manager.selected.remove(sid);
                    manager.fresh.remove(sid);
                    manager.held.insert(sid.clone());
                }
                manager.notice = Some(format!("Opened {} session(s) in new windows.", list.len()));
                if manager.fresh.is_empty() && cloud.sessions.len() <= list.len() + 1 {
                    manager.open = false;
                }
            }
        }
        Intent::MergeHere(list) => {
            if picking {
                choose(app, &mut cloud, None);
            }
            cloud.send(Command::MergeSessions {
                into: None,
                from: list.clone(),
            });
            forget(&mut cloud, &list);
            cloud.manager.notice = Some(format!(
                "Merged {} session(s) into this window: their documents open in a moment.",
                list.len()
            ));
            cloud.next_sync = 0.0;
        }
        Intent::MergeTogether(list) => {
            // The most recent one stays (the list is most recent first).
            let into = cloud
                .sessions
                .iter()
                .find(|s| list.contains(&s.id))
                .map(|s| s.id.clone());
            if let Some(into) = into {
                let from: Vec<SessionId> = list.iter().filter(|s| **s != into).cloned().collect();
                cloud.send(Command::MergeSessions {
                    into: Some(into.clone()),
                    from: from.clone(),
                });
                forget(&mut cloud, &from);
                cloud.manager.selected = [into].into_iter().collect();
                cloud.manager.notice =
                    Some(format!("Merged {} sessions into one.", from.len() + 1));
                cloud.next_sync = 0.0;
            }
        }
        Intent::Delete(list) => {
            for sid in &list {
                cloud.send(Command::RemoveSession {
                    session: sid.clone(),
                });
            }
            forget(&mut cloud, &list);
            cloud.manager.confirm_delete = None;
            cloud.manager.notice = Some(crate::said!("Deleted {} session(s).", list.len()));
            cloud.next_sync = 0.0;
            if picking && cloud.sessions.is_empty() {
                choose(app, &mut cloud, None);
            }
        }
        Intent::NewSession => choose(app, &mut cloud, None),
    }
    app.cloud = cloud;
    // Sync now rather than at the next frame that happens to come.
    ctx.request_repaint();
}

/// Takes sessions off the list until the next sync tells how they are.
fn forget(cloud: &mut Cloud, list: &[SessionId]) {
    cloud.sessions.retain(|s| !list.contains(&s.id));
    let manager = &mut cloud.manager;
    for sid in list {
        manager.selected.remove(sid);
        manager.fresh.remove(sid);
    }
    if manager
        .preview
        .as_ref()
        .is_some_and(|(s, _)| list.contains(s))
    {
        manager.preview = None;
    }
}
