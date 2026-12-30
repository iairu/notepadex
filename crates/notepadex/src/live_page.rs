//! Beyond Notepad++: View > Live Preview in Browser: a web page in the
//! browser that updates as it is typed, before it is saved, and as its style
//! sheets, scripts and pictures change. (View > View Current File in opens
//! the file itself, as in Notepad++.)
//!
//! The server is crate nex-live-page. It serves the folder of the page to
//! the browsers of this computer. The window can let phones and other
//! devices of the local network in: that is off, and off again with every
//! new preview.

use crate::app::App;
use crate::devcontainer::plain_path;
use nex_live_page::{Preview, Text};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const CMD_LIVE_PAGE: i32 = 942_310;
pub const TITLE: &str = "Live Preview in Browser";

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [(format!("View: {TITLE}"), CMD_LIVE_PAGE)].into_iter()
}

#[derive(Default)]
pub struct LivePage {
    preview: Option<Preview>,
    /// The page shown last, by its name in the folder.
    page: String,
    window: bool,
    error: Option<String>,
    /// The files with changes and their revisions, as the server has them.
    sent: Vec<(PathBuf, u64)>,
    /// Paths of documents as the server has them; None outside its folder.
    places: HashMap<PathBuf, Option<PathBuf>>,
    /// The folder, port and key of the preview that was stopped: started
    /// again, its pages in the browser go on.
    again: Option<(PathBuf, (u16, String))>,
    phones: Option<Phones>,
    /// It goes on when NotepadEX is unlocked.
    paused: bool,
}

/// Devices of the local network are let in.
struct Phones {
    /// The addresses of this computer there, the most likely one first.
    addresses: Vec<Ipv4Addr>,
    chosen: usize,
    /// The link that `code` is of.
    link: String,
    code: Option<qrcodegen::QrCode>,
}

impl LivePage {
    pub fn is_on(&self) -> bool {
        self.preview.is_some()
    }

    fn start(&mut self, folder: &Path) -> Result<(), String> {
        self.stop();
        crate::drives::check(folder)?;
        let folder = folder.canonicalize().map_err(|e| e.to_string())?;
        let again = self.again.take().filter(|(f, _)| *f == folder);
        let preview = Preview::start(&folder, again.map(|(_, a)| a))
            .map_err(|e| format!("The live preview cannot start: {e}"))?;
        self.preview = Some(preview);
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(p) = self.preview.take() {
            self.again = Some((p.root().to_path_buf(), p.again()));
        }
        self.phones = None;
        self.error = None;
        self.sent.clear();
        self.places.clear();
    }

    /// NotepadEX locks: the browser gets nothing more, and phones stay out
    /// until they are let in again.
    pub fn pause(&mut self) {
        if self.is_on() {
            self.stop();
            self.paused = true;
        }
    }

    /// The pages in the browser go on by themselves.
    pub fn resume(&mut self) {
        if !std::mem::take(&mut self.paused) {
            return;
        }
        if let Some((folder, _)) = self.again.clone() {
            // (it failed: as if it had been stopped)
            let _ = self.start(&folder);
        }
    }

    fn let_phones_in(&mut self, on: bool) {
        self.phones = None;
        self.error = None;
        let Some(p) = &mut self.preview else {
            return;
        };
        if !on {
            p.keep_phones_out();
            return;
        }
        let addresses = addresses();
        if addresses.is_empty() {
            self.error = Some("This computer is not in a home or office network.".into());
            return;
        }
        self.phones = Some(Phones {
            addresses,
            chosen: 0,
            link: String::new(),
            code: None,
        });
        self.open_door();
    }

    /// At the address that is chosen.
    fn open_door(&mut self) {
        let (Some(p), Some(phones)) = (&mut self.preview, &self.phones) else {
            return;
        };
        let ip = phones.addresses[phones.chosen];
        self.error = (p.let_phones_in(ip).err())
            .map(|e| format!("Other devices cannot be let in at {ip}: {e}"));
    }
}

/// The addresses of this computer in local networks. The one it uses to
/// reach others comes first: virtual networks have some too.
fn addresses() -> Vec<Ipv4Addr> {
    // (not every computer that runs the tests is in such a network)
    if cfg!(test) {
        return vec![Ipv4Addr::LOCALHOST];
    }
    let used = || {
        let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
        // (sends nothing: the system only looks up the way)
        s.connect("192.0.2.1:9").ok()?;
        Some(s.local_addr().ok()?.ip())
    };
    let mut found = Vec::new();
    for ip in used()
        .into_iter()
        .chain(nex_collab::reach::local_addresses())
    {
        if let IpAddr::V4(a) = ip {
            if nex_live_page::is_private(ip) && !found.contains(&a) {
                found.push(a);
            }
        }
    }
    found
}

pub fn run(app: &mut App, ctx: &egui::Context) {
    let doc = &app.tab().doc;
    let problem = match &doc.path {
        None => Some("Save the page first: the preview needs its folder for pictures, style sheets and scripts."),
        Some(p) if nex_core::ssh::locate(p).is_some() => {
            Some("The live preview shows pages of this computer, not of a server.")
        }
        Some(p) if !nex_live_page::is_page(p) => {
            Some("Open an HTML page first. Its style sheets and scripts are then followed too.")
        }
        Some(_) if doc.is_encrypted() => {
            Some("A password-protected file is not shown in the browser.")
        }
        _ => None,
    };
    if let Some(problem) = problem {
        // from a style sheet, say: the window of the preview that is on
        if app.live_page.is_on() {
            app.live_page.window = true;
        } else {
            app.dialogs.message(TITLE, problem);
        }
        return;
    }
    let path = doc.path.clone().unwrap_or_default();
    let mut name = name_in(&app.live_page, &path);
    if name.is_none() {
        let started = path
            .parent()
            .ok_or_else(|| "The page has no folder.".to_string())
            .and_then(|folder| app.live_page.start(folder));
        if let Err(e) = started {
            app.dialogs.message(TITLE, e);
            return;
        }
        name = name_in(&app.live_page, &path);
    }
    let Some(name) = name else {
        app.live_page.stop();
        app.dialogs.message(
            TITLE,
            "This file cannot be shown: it is hidden, or it is gone from the disk.",
        );
        return;
    };
    app.live_page.page = name;
    app.live_page.window = true;
    send_changes(app);
    open(app, ctx);
}

fn name_in(live: &LivePage, path: &Path) -> Option<String> {
    live.preview.as_ref()?.name_of(path)
}

fn open(app: &mut App, ctx: &egui::Context) {
    let live = &mut app.live_page;
    if let Some(p) = &live.preview {
        live.error = (crate::platform::open_url(ctx, &p.link(&live.page)).err())
            .map(|e| format!("The browser cannot be opened: {e}"));
    }
}

/// Gives the server the texts of files with unsaved changes.
fn send_changes(app: &mut App) {
    let live = &mut app.live_page;
    let Some(preview) = &live.preview else {
        return;
    };
    let raw = nex_core::Document::raw_encoding();
    let mut now = Vec::new();
    let mut docs = Vec::new();
    for tab in &app.tabs {
        let doc = &tab.doc;
        let Some(path) = doc.path.as_ref().filter(|_| doc.is_dirty()) else {
            continue;
        };
        // what is in the editor is not what the file has
        if doc.is_encrypted() || doc.format.is_some() || doc.encoding == raw {
            continue;
        }
        if !live.places.contains_key(path) {
            let place = match preview.name_of(path) {
                Some(_) => {
                    let asked = path.clone();
                    let real = move || asked.canonicalize().ok();
                    // (one whose drive does not answer is asked for again)
                    let Some(real) = crate::drives::ask(path, real) else {
                        continue;
                    };
                    real
                }
                None => None,
            };
            live.places.insert(path.clone(), place);
        }
        if let Some(Some(place)) = live.places.get(path) {
            now.push((place.clone(), doc.revision()));
            docs.push(doc);
        }
    }
    if now == live.sent {
        return;
    }
    let open = now.iter().zip(docs).map(|((place, revision), doc)| {
        let text = doc.frozen_text();
        (
            place.clone(),
            Text::new(*revision, move || text.into_text()),
        )
    });
    preview.set_open(open.collect());
    live.sent = now;
}

/// Every frame.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if app.live_page.is_on() {
        send_changes(app);
        if app.live_page.window {
            window(app, ctx);
        }
    }
}

enum Asked {
    Open,
    Folder,
    Phones(bool),
    Address(usize),
    Stop,
}

fn window(app: &mut App, ctx: &egui::Context) {
    let id = egui::Id::unique("live_page");
    let mut shown = !crate::os_window::escaped(ctx, id);
    let mut asked = None;
    let mut close = false;
    egui::Window::new(TITLE)
        .id(id)
        .open(&mut shown)
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        // the text stays in view
        .default_pos(ctx.content_rect().right_top() + egui::vec2(-500.0, 100.0))
        .show(ctx, |ui| {
            asked = content(ui, &mut app.live_page);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Stop Preview").clicked() {
                    asked = Some(Asked::Stop);
                }
                close = ui
                    .button("Close")
                    .on_hover_text("The preview goes on")
                    .clicked();
            });
        });
    // how many browsers show the page
    ctx.request_repaint_after(Duration::from_secs(1));
    app.live_page.window = shown && !close;
    match asked {
        None => {}
        Some(Asked::Open) => open(app, ctx),
        Some(Asked::Phones(on)) => app.live_page.let_phones_in(on),
        Some(Asked::Address(n)) => {
            if let Some(p) = &mut app.live_page.phones {
                p.chosen = n;
            }
            app.live_page.open_door();
        }
        Some(Asked::Stop) => {
            app.live_page.stop();
            app.live_page.window = false;
            app.notify(ctx, "Live preview stopped");
        }
        Some(Asked::Folder) => {
            crate::platform::pick_folder_then(app, ctx, |app, ctx, folder| {
                change_folder(app, ctx, &folder);
            });
        }
    }
}

/// Serves another folder, which must have the page in it.
fn change_folder(app: &mut App, ctx: &egui::Context, folder: &Path) {
    let live = &mut app.live_page;
    let Some(p) = &live.preview else {
        return;
    };
    let page = p.root().join(&live.page);
    let inside = page.starts_with(crate::drives::real(folder));
    if !inside {
        live.error = Some("Choose a folder that has the page in it.".into());
        return;
    }
    let started = live.start(folder);
    match (started, name_in(live, &page)) {
        (Ok(()), Some(name)) => {
            live.page = name;
            send_changes(app);
            open(app, ctx);
        }
        (started, _) => {
            live.stop();
            let why = started
                .err()
                .unwrap_or_else(|| "The page is in a hidden folder.".into());
            app.dialogs.message(TITLE, why);
        }
    }
}

fn content(ui: &mut egui::Ui, live: &mut LivePage) -> Option<Asked> {
    let preview = live.preview.as_ref()?;
    let mut asked = None;
    ui.label("The page updates in the browser as you type, also before you save.");
    ui.add_space(4.0);
    egui::Grid::new("live_page_grid")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("Page:");
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(preview.address(&live.page)).truncate());
            });
            ui.end_row();
            ui.label("");
            ui.horizontal(|ui| {
                if ui.button("Open in Browser").clicked() {
                    asked = Some(Asked::Open);
                }
                if ui
                    .button("Copy Link")
                    .on_hover_text("For another browser on this computer. The address alone does not open the page.")
                    .clicked()
                {
                    ui.ctx().copy_text(preview.link(&live.page));
                }
                ui.weak(match preview.viewers().0 {
                    0 => "Not open in a browser".to_string(),
                    1 => "Open in 1 browser tab".to_string(),
                    n => format!("Open in {n} browser tabs"),
                });
            });
            ui.end_row();
            ui.label("Folder:");
            ui.horizontal(|ui| {
                if ui
                    .button("...")
                    .on_hover_text("Choose a folder above, when the page uses files from there")
                    .clicked()
                {
                    asked = Some(Asked::Folder);
                }
                let folder = plain_path(preview.root());
                ui.add(egui::Label::new(&folder).truncate())
                    .on_hover_text(&folder);
            });
            ui.end_row();
        });
    let missing = preview.missing();
    if !missing.is_empty() {
        ui.add_space(4.0);
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!("Not in this folder: {}", missing.join(", ")),
        );
    }
    ui.weak(
        "The browser gets only files in this folder, no hidden ones. The page's own scripts \
         can read them too, so preview only pages you trust.",
    );
    ui.separator();
    let mut on = live.phones.is_some();
    if ui
        .checkbox(
            &mut on,
            "Let phones and other devices on my network open it",
        )
        .changed()
    {
        asked = Some(Asked::Phones(on));
    }
    if let (Some(phones), Some(link)) = (&mut live.phones, preview.phone_link(&live.page)) {
        if phones.link != link {
            phones.code = qrcodegen::QrCode::encode_text(&link, qrcodegen::QrCodeEcc::Medium).ok();
            phones.link = link;
        }
        ui.horizontal(|ui| {
            if let Some(code) = &phones.code {
                draw(ui, code);
            }
            ui.vertical(|ui| {
                ui.label(
                    "Scan this with the phone's camera. The phone has to be in the same network.",
                );
                if phones.addresses.len() > 1 {
                    ui.horizontal(|ui| {
                        let label = ui.label("Address:");
                        egui::ComboBox::from_id_salt("live_page_address")
                            .selected_text(phones.addresses[phones.chosen].to_string())
                            .show_ui(ui, |ui| {
                                for (n, a) in phones.addresses.iter().enumerate() {
                                    let is = n == phones.chosen;
                                    if ui.selectable_label(is, a.to_string()).clicked() && !is {
                                        asked = Some(Asked::Address(n));
                                    }
                                }
                            })
                            .response
                            .labelled_by(label.id)
                            .on_hover_text("Try another one when the phone finds nothing");
                    });
                }
                ui.horizontal(|ui| {
                    if ui.button("Copy Link for Devices").clicked() {
                        ui.ctx().copy_text(phones.link.clone());
                    }
                    match preview.viewers().1 {
                        0 => {}
                        1 => drop(ui.weak("1 page open")),
                        n => drop(ui.weak(crate::said!("{n} pages open"))),
                    }
                });
                ui.weak(
                    "Whoever has this link can open the files in this folder until you turn \
                     this off. The connection is not encrypted.",
                );
                if cfg!(target_os = "windows") {
                    ui.weak("When Windows asks, allow NotepadEX on private networks.");
                }
            });
        });
    }
    if let Some(e) = &live.error {
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
    asked
}

/// Black on white in dark mode too: not all cameras read it the other way.
fn draw(ui: &mut egui::Ui, code: &qrcodegen::QrCode) {
    const MODULE: f32 = 4.0;
    const MARGIN: i32 = 4;
    let side = (code.size() + 2 * MARGIN) as f32 * MODULE;
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::hover());
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "QR code of the link"));
    let paint = ui.painter();
    paint.rect_filled(rect, 0.0, egui::Color32::WHITE);
    for y in 0..code.size() {
        // a row's neighbours in one piece: no lines between them
        let mut x = 0;
        while x < code.size() {
            let from = x;
            while code.get_module(x, y) {
                x += 1;
            }
            if x > from {
                let at = egui::vec2((from + MARGIN) as f32, (y + MARGIN) as f32) * MODULE;
                let size = egui::vec2((x - from) as f32 * MODULE, MODULE);
                paint.rect_filled(
                    egui::Rect::from_min_size(rect.min + at, size),
                    0.0,
                    egui::Color32::BLACK,
                );
            }
            x += 1;
        }
    }
}
