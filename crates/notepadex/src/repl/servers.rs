//! Run > Select Kernel…: the kernels of this computer, those of the server
//! the document is on, and those of running Jupyter servers.
//!
//! The addresses of the Jupyter servers are kept in `jupyter-servers.json`
//! in the settings folder; their tokens only in the system's credential
//! store, and without one for as long as the program runs.

use super::desktop;
use crate::agent::secrets;
use crate::app::App;
use nex_kernel::kernelspec::{KernelSpec, Place, WebServer};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

const FILE: &str = "jupyter-servers.json";

/// What is known of a server's kernels.
#[derive(Clone)]
enum List {
    Asking,
    Found(Vec<KernelSpec>),
    Failed(String),
}

type Lists = Arc<Mutex<Vec<(Place, List)>>>;

#[derive(Default)]
pub struct Servers {
    lists: Lists,
    /// The Jupyter servers, their tokens as far as they are known.
    web: Option<Vec<WebServer>>,
    /// The fields for another one.
    address: String,
    token: String,
    error: Option<String>,
}

fn load() -> Vec<WebServer> {
    let text = crate::app::read_config(FILE).unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    let list = v["servers"].as_array().into_iter().flatten();
    list.filter_map(|s| WebServer::parse(s.as_str()?)).collect()
}

fn save(servers: &[WebServer]) -> Result<(), String> {
    let list: Vec<&str> = servers.iter().map(|s| s.url.as_str()).collect();
    let text = serde_json::to_string_pretty(&json!({ "servers": list })).unwrap_or_default();
    crate::app::write_config(FILE, &(text + "\n")).map_err(|e| e.to_string())
}

/// The name a server's token has in the credential store.
fn account(url: &str) -> String {
    format!("jupyter-{url}")
}

/// The names of all tokens there may be, for a backup.
pub fn accounts() -> Vec<String> {
    load().iter().map(|s| account(&s.url)).collect()
}

impl Servers {
    /// Asks the servers again the next time the window shows them.
    pub fn forget(&mut self) {
        // (what is being asked answers into the old list)
        self.lists = Lists::default();
        self.error = None;
    }

    /// Whether the server was asked already.
    fn asked(&self, place: &Place) -> bool {
        let lists = self.lists.lock().unwrap_or_else(|e| e.into_inner());
        lists.iter().any(|(p, _)| p == place)
    }

    /// The kernels of a server, asked for the first time.
    fn list(
        &self,
        ctx: &egui::Context,
        place: &Place,
        ask: impl FnOnce() -> Result<Vec<KernelSpec>, String> + Send + 'static,
    ) -> List {
        let mut lists = self.lists.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, l)) = lists.iter().find(|(p, _)| p == place) {
            return l.clone();
        }
        lists.push((place.clone(), List::Asking));
        let (to, ctx, place) = (self.lists.clone(), ctx.clone(), place.clone());
        std::thread::spawn(move || {
            let found = match ask() {
                Ok(l) => List::Found(l),
                Err(e) => List::Failed(e),
            };
            let mut lists = to.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((_, l)) = lists.iter_mut().find(|(p, _)| *p == place) {
                *l = found;
            }
            ctx.request_repaint();
        });
        List::Asking
    }

    /// Adds the server of the fields, or gives it another token.
    fn add(&mut self) {
        let Some(mut s) = WebServer::parse(&self.address) else {
            self.error = Some("This is no web address.".into());
            return;
        };
        if !self.token.trim().is_empty() {
            s.token = self.token.trim().to_string();
        }
        self.error = None;
        if !s.token.is_empty() && !secrets::file_only() {
            let (url, token) = (s.url.clone(), s.token.clone());
            std::thread::spawn(move || {
                let label = format!("NotepadEX Jupyter server {url}");
                secrets::store_password(&account(&url), &token, &label)
            });
        }
        let web = self.web.get_or_insert_with(load);
        let place = Place::Web(WebServer {
            url: s.url.clone(),
            ..Default::default()
        });
        web.retain(|w| w.url != s.url);
        web.push(s);
        if let Err(e) = save(web) {
            self.error = Some(e);
        }
        let mut lists = self.lists.lock().unwrap_or_else(|e| e.into_inner());
        lists.retain(|(p, _)| *p != place);
        self.address.clear();
        self.token.clear();
    }

    fn remove(&mut self, url: &str) {
        let web = self.web.get_or_insert_with(load);
        web.retain(|w| w.url != url);
        if let Err(e) = save(web) {
            self.error = Some(e);
        }
        let account = account(url);
        std::thread::spawn(move || secrets::delete_password(&account));
    }
}

/// The kernels of one place; the one that was clicked.
fn kernels(ui: &mut egui::Ui, list: &List, current: Option<&KernelSpec>) -> Option<KernelSpec> {
    let mut pick = None;
    match list {
        List::Asking => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Looking for kernels...");
            });
        }
        List::Failed(e) => {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        List::Found(l) if l.is_empty() => {
            ui.weak("No kernels found.");
        }
        List::Found(l) => {
            for k in l {
                let on = current.is_some_and(|c| c.name == k.name && same(&c.place, &k.place));
                let label = if k.language.is_empty() {
                    k.display_name.clone()
                } else {
                    format!("{}    ({})", k.display_name, k.language)
                };
                if ui.radio(on, label).clicked() {
                    pick = Some(k.clone());
                }
            }
        }
    }
    pick
}

/// The same place, whatever token leads there.
fn same(a: &Place, b: &Place) -> bool {
    match (a, b) {
        (Place::Web(a), Place::Web(b)) => a.url == b.url,
        (a, b) => a == b,
    }
}

/// Select Kernel…: the kernels found, the document's checked.
pub fn picker(app: &mut App, ctx: &egui::Context) {
    let Some(tab) = app.repl.native.picking else {
        return;
    };
    let Some(di) = app.tabs.iter().position(|t| t.id == tab) else {
        app.repl.native.picking = None;
        return;
    };
    let current = desktop::current(app, di);
    let here = List::Found(desktop::here(app, di));
    let there = desktop::there(app, di);
    // (asking runs the project's own Python)
    let limits = match (&there, app.tabs[di].doc.path.as_deref()) {
        (Some((server, _)), Some(path))
            if !(app.repl.native.servers).asked(&Place::On(server.clone())) =>
        {
            let dir = path.parent().unwrap_or(path);
            crate::restricted::limits_typed_there(app, server, dir)
        }
        _ => Ok(None),
    };
    let name = app.tabs[di].name().to_string();
    let servers = &mut app.repl.native.servers;
    let web = servers.web.get_or_insert_with(load).clone();
    let mut open = true;
    let mut pick: Option<KernelSpec> = None;
    let mut refresh = false;
    let mut add = false;
    let mut remove = None;
    if crate::os_window::escaped(ctx, egui::Id::unique("Select Kernel")) {
        open = false;
    }
    egui::Window::new("Select Kernel")
        .id(egui::Id::unique("Select Kernel"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.set_max_width(crate::narrow::width(ui.ctx(), 460.0));
            ui.label(format!("Kernel for {name}:"));
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                if let Some((server, dir)) = &there {
                    ui.strong(format!("On {}", nex_core::there::label(server)));
                    let place = Place::On(server.clone());
                    let (s, d) = (server.clone(), dir.clone());
                    let list = servers.list(ctx, &place, move || {
                        nex_kernel::remote::discover(&s, Some(&d), limits?.as_ref())
                    });
                    pick = kernels(ui, &list, current.as_ref());
                    ui.add_space(6.0);
                }
                ui.strong("On this computer");
                pick = kernels(ui, &here, current.as_ref()).or(pick.take());
                for s in &web {
                    ui.add_space(6.0);
                    ui.push_id(&s.url, |ui| {
                        ui.horizontal(|ui| {
                            ui.strong(format!("Jupyter server {}", s.label()));
                            if ui.small_button("Remove").clicked() {
                                remove = Some(s.url.clone());
                            }
                        });
                        // named without its token: that comes from the store
                        let place = Place::Web(WebServer {
                            url: s.url.clone(),
                            ..Default::default()
                        });
                        let mut server = s.clone();
                        let list = servers.list(ctx, &place, move || {
                            if server.token.is_empty() {
                                let kept = secrets::read_password(&account(&server.url));
                                server.token = kept.unwrap_or_default();
                            }
                            server.kernels()
                        });
                        if let List::Failed(_) = &list {
                            if ui.small_button("Enter Its Token").clicked() {
                                servers.address = s.url.clone();
                            }
                        }
                        pick = kernels(ui, &list, current.as_ref()).or(pick.take());
                    });
                }
            });
            ui.add_space(6.0);
            ui.weak("A Python project's environments come first, then the\nJupyter kernels of the installed kernelspecs\n(jupyter kernelspec list); without Jupyter, the built-in\nREPL runs Python or Node.js.");
            ui.add_space(4.0);
            if ui.button("Refresh").clicked() {
                refresh = true;
            }
            ui.separator();
            ui.label("Use a running Jupyter server:");
            egui::Grid::new("jupyter_server").num_columns(2).show(ui, |ui| {
                let l = ui.label("Address:");
                ui.add(
                    egui::TextEdit::singleline(&mut servers.address)
                        .hint_text("http://localhost:8888/?token=...")
                        .desired_width(crate::narrow::field(ui.ctx(), 320.0)),
                )
                .labelled_by(l.id);
                ui.end_row();
                let l = ui.label("Token:");
                ui.add(
                    egui::TextEdit::singleline(&mut servers.token)
                        .password(true)
                        .hint_text("if it is not in the address")
                        .desired_width(crate::narrow::field(ui.ctx(), 320.0)),
                )
                .labelled_by(l.id);
                ui.end_row();
            });
            if let Some(e) = &servers.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            let typed = !servers.address.trim().is_empty();
            if ui.add_enabled(typed, egui::Button::new("Connect")).clicked() {
                add = true;
            }
        });
    if add {
        servers.add();
    }
    if let Some(url) = remove {
        servers.remove(&url);
    }
    if refresh {
        servers.forget();
        app.repl.native.specs = None;
        app.repl.native.environments.clear();
    }
    if let Some(spec) = pick {
        desktop::choose(app, ctx, di, spec);
        open = false;
    }
    if !open {
        app.repl.native.picking = None;
    }
}
