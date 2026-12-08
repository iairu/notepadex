//! Synced sessions: every window is a session, and every session with
//! documents is in Dropbox (see `nex-sync`'s `engine/sessions.rs`).
//!
//! * Desktop: each window has a session of its own (`app.session.id`, see
//!   `session.rs`), which is also its id in the cloud. At launch, the
//!   first window opens one more window (`notepadex --session <id>`) for
//!   each session of the cloud that this device has never had.
//! * Web (one window, as on a phone): when Dropbox is linked and the cloud
//!   has sessions, a picker comes first: continue a session, open another
//!   one, start a new one, or remove one.

use super::{bytes, content_hash, Cloud};
use crate::app::App;
use nex_sync::host::{Command, Host};
use nex_sync::{DocId, SessionId, SessionInfo};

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

#[derive(Default)]
pub struct Picker {
    pub open: bool,
    /// The session whose removal waits for a second click.
    confirm_remove: Option<SessionId>,
}

/// A name for this device, shown in the session pickers of the others.
fn device_name() -> String {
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
        format!("{kind}, web app")
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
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
    }
}

fn now_ms() -> u64 {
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

fn ago(ms: u64) -> String {
    let s = now_ms().saturating_sub(ms) / 1000;
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        _ => format!("{} days ago", s / 86_400),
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
    if cloud.session.is_none() && !cloud.picker.open && cloud.initialized {
        if cloud.sessions.is_empty() {
            // Nothing to pick from: the window's session continues.
            let sid = cloud.previous_session.clone();
            choose(app, cloud, sid);
        } else {
            cloud.picker.open = true;
        }
    }
    if cloud.home && !cloud.windows_launched {
        cloud.windows_launched = true;
        launch_windows(cloud);
    }
}

/// Desktop, at launch: a window for each session of the cloud this device
/// has never had. Sessions it had are its own business (`session.rs`
/// reopens the windows of the last run; a session whose window the user
/// closed stays closed).
fn launch_windows(cloud: &Cloud) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let store = nex_session::store::Store::open_default();
        let mut seen = load_set("seen-sessions");
        let own = cloud.session.clone().unwrap_or_default();
        for session in &cloud.sessions {
            let sid = &session.id;
            let local = store.as_ref().is_some_and(|s| s.load(sid).is_some());
            if *sid != own && !seen.contains(sid) && !local {
                crate::platform::reopen(sid);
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
        Some(link) => link.hash != content_hash(&bytes(&tab.doc)),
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
    cloud.picker = Picker::default();
    cloud.next_sync = 0.0;
}

/// The session picker of the web app.
pub(super) fn show_picker(app: &mut App, ctx: &egui::Context) {
    if !app.cloud.picker.open {
        return;
    }
    let mut picked: Option<Option<SessionId>> = None;
    let mut remove: Option<SessionId> = None;
    {
        let cloud = &mut app.cloud;
        egui::Modal::new(egui::Id::unique("session_picker")).show(ctx, |ui| {
            ui.set_width(420.0_f32.min(ctx.content_rect().width() - 40.0));
            ui.heading("Pick a session");
            ui.add_space(4.0);
            ui.label(
                "Each session is the set of documents open in one window, on this device \
                 or another one, kept in your Dropbox.",
            );
            ui.add_space(8.0);
            egui::ScrollArea::vertical()
                .max_height(ctx.content_rect().height() * 0.6)
                .show(ui, |ui| {
                    for session in &cloud.sessions {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let mut title =
                                format!("{} · {}", session.device, ago(session.updated_ms));
                            if Some(&session.id) == cloud.previous_session.as_ref() {
                                title.push_str(" · last used here");
                            }
                            ui.strong(title);
                            let names: Vec<&str> =
                                session.docs.iter().map(|(_, n)| n.as_str()).collect();
                            let mut list = names.join(", ");
                            if list.chars().count() > 90 {
                                list = list.chars().take(87).collect::<String>() + "...";
                            }
                            ui.label(format!("{} document(s): {list}", names.len()));
                            ui.horizontal(|ui| {
                                if cloud.picker.confirm_remove.as_ref() == Some(&session.id) {
                                    ui.label("Remove these documents from Dropbox?");
                                    if ui.button("Remove").clicked() {
                                        remove = Some(session.id.clone());
                                    }
                                    if ui.button("Keep").clicked() {
                                        cloud.picker.confirm_remove = None;
                                    }
                                } else {
                                    if ui.button("Open").clicked() {
                                        picked = Some(Some(session.id.clone()));
                                    }
                                    if ui.button("Remove...").clicked() {
                                        cloud.picker.confirm_remove = Some(session.id.clone());
                                    }
                                }
                            });
                        });
                        ui.add_space(4.0);
                    }
                });
            ui.add_space(8.0);
            if ui.button("New session").clicked() {
                picked = Some(None);
            }
        });
    }
    if let Some(sid) = remove {
        let cloud = &mut app.cloud;
        cloud.send(Command::RemoveSession {
            session: sid.clone(),
        });
        cloud.sessions.retain(|s| s.id != sid);
        cloud.picker.confirm_remove = None;
        cloud.next_sync = 0.0;
        if cloud.sessions.is_empty() {
            picked = Some(None);
        }
    }
    if let Some(sid) = picked {
        let mut cloud = std::mem::take(&mut app.cloud);
        choose(app, &mut cloud, sid);
        app.cloud = cloud;
        // Sync now rather than at the next frame that happens to come.
        ctx.request_repaint();
    }
}
