//! The HTTP Response panel (crate::http_client): the environment, the
//! response with its headers, the request as it was sent, and the
//! history.

use crate::app::App;
use crate::http_client::{self, Entry};
use crate::motion::UiExt as _;
use egui::{RichText, Ui};
use nex_core::Document;
use nex_http::format::{self, Kind};
use nex_http::Exchange;
use std::sync::Arc;

/// The number the syntax highlighter knows the response by; tabs count
/// up from 0.
const VIEW_ID: u64 = u64::MAX - 17;
/// A longer body is shown as it came.
const MAX_PRETTY: usize = 10 * 1024 * 1024;
/// How much of a file that is not text is shown.
const MAX_HEX: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Body,
    Headers,
    Request,
    /// What the scripts found.
    Tests,
    History,
}

/// What the text of a page is made of.
#[derive(PartialEq, Clone, Copy)]
struct Key {
    entry: u64,
    page: Page,
    raw: bool,
}

struct Shown {
    key: Key,
    doc: Document,
    view: crate::editor::ViewState,
    language: &'static str,
    picture: Option<Result<egui::TextureHandle, String>>,
}

#[derive(Default)]
pub struct PanelState {
    entry: Option<u64>,
    page: Page,
    /// The body as it came, not laid out.
    raw: bool,
    shown: Option<Shown>,
    seen: crate::textures::Seen,
    /// The request on its way that is looked at.
    pub live: Option<u64>,
    /// What is typed for a WebSocket.
    draft: String,
}

impl PanelState {
    /// Shows a request that ended.
    pub fn show(&mut self, entry: u64) {
        self.entry = Some(entry);
        self.live = None;
        if self.page == Page::History {
            self.page = Page::Body;
        }
    }
}

/// The time of a message, and which way it went.
fn stamp(m: &nex_http::Message) -> String {
    let arrow = if m.sent { "→" } else { "←" };
    format!("{arrow} {}", format::duration(m.millis))
}

fn message_text(m: &nex_http::Message) -> String {
    if m.binary {
        format::hex(&m.data, MAX_HEX)
    } else {
        String::from_utf8_lossy(&m.data).into_owned()
    }
}

/// The messages of a WebSocket, one after the other.
fn transcript(messages: &[nex_http::Message], raw: bool) -> String {
    let mut out = String::new();
    for m in messages {
        let mut text = message_text(m);
        if !raw && !m.binary && text.len() <= MAX_PRETTY {
            text = format::pretty(&text, format::kind(None, &m.data));
        }
        out.push_str(&format!("{}\n{}\n\n", stamp(m), text.trim_end()));
    }
    out.truncate(out.trim_end().len());
    out
}

fn lines(headers: &[(String, String)]) -> String {
    headers.iter().map(|(n, v)| format!("{n}: {v}\n")).collect()
}

/// A page's text and its language.
fn text_of(x: &Exchange, page: Page, raw: bool) -> (String, &'static str) {
    let r = &x.response;
    match page {
        Page::Body if !r.messages.is_empty() => (transcript(&r.messages, raw), "normal"),
        Page::Body => {
            let kind = format::kind(r.header("content-type"), &r.body);
            if matches!(kind, Kind::Binary | Kind::Image) {
                return (format::hex(&r.body, MAX_HEX), "normal");
            }
            let text = r.text();
            let text = if raw || text.len() > MAX_PRETTY {
                text
            } else {
                format::pretty(&text, kind)
            };
            (text, kind.language())
        }
        Page::Headers => {
            let mut out = String::new();
            for (status, to) in &r.redirects {
                out.push_str(&format!("# {status} led to {to}\n"));
            }
            let version = if r.version.is_empty() {
                "HTTP"
            } else {
                &r.version
            };
            let reason = if r.reason.is_empty() {
                format::reason(r.status)
            } else {
                &r.reason
            };
            out.push_str(&format!("{version} {} {reason}\n", r.status));
            out.push_str(&lines(&r.headers));
            if !r.trailers.is_empty() {
                out.push_str("\n# After the body\n");
                out.push_str(&lines(&r.trailers));
            }
            (out, "http")
        }
        _ => {
            let p = &x.request;
            let mut out = format!("{} {}\n{}", p.method, p.url, lines(&p.headers));
            if !p.body.is_empty() {
                out.push('\n');
                match std::str::from_utf8(&p.body) {
                    Ok(t) => out.push_str(t),
                    Err(_) => out.push_str(&format::hex(&p.body, MAX_HEX)),
                }
            }
            (out, "http")
        }
    }
}

/// The name a response is saved under: the last part of its address.
fn file_name(url: &str, kind: Kind) -> String {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let path = path.split_once("://").map_or(path, |(_, p)| p);
    let last = match path.split_once('/') {
        Some((_, p)) => p.rsplit('/').next().unwrap_or(""),
        None => "",
    };
    let clean: String = last
        .chars()
        .filter(|c| c.is_alphanumeric() || "-_.".contains(*c))
        .take(80)
        .collect();
    let clean = clean.trim_matches('.');
    match clean {
        "" => format!("response.{}", kind.extension()),
        n if n.contains('.') => n.to_string(),
        n => format!("{n}.{}", kind.extension()),
    }
}

enum Do {
    Run(i32),
    Copy,
    OpenInTab,
    Save,
    GoTo(u64),
    ClearHistory,
    ClearVariables,
    Disconnect(u64),
    Say(u64, String),
}

pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    app.http.load();
    let ctx = ui.ctx().clone();
    let mut todo = None;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            top(app, ui, &mut todo);
        });
    let entry = app
        .http
        .panel
        .entry
        .and_then(|id| app.http.entry(id))
        .cloned();
    let live = live(app);
    if app.http.panel.page == Page::History {
        history(app, ui, &mut todo);
    } else if let Some(id) = live {
        conversation(app, ui, id, &mut todo);
    } else if let Some(e) = &entry {
        page(app, ui, e, &mut todo);
    } else {
        ui.vertical_centered(|ui| {
            ui.add_space(24.0);
            ui.label("Nothing sent yet");
            ui.label(
                RichText::new(
                    "Open a .http or .rest file and click ▶ beside a request, or start with a new one.",
                )
                .weak(),
            );
            ui.add_space(6.0);
            if ui.button("New HTTP Request").clicked() {
                todo = Some(Do::Run(http_client::CMD_NEW));
            }
        });
    }
    let exchange = entry.and_then(|e| e.exchange);
    match todo {
        None => {}
        Some(Do::Run(id)) => http_client::run(app, &ctx, id),
        Some(Do::GoTo(id)) => http_client::go_to(app, &ctx, id),
        Some(Do::ClearHistory) => {
            app.http.history.clear();
            app.http.panel.entry = None;
            app.http.panel.shown = None;
            app.http.save();
        }
        Some(Do::ClearVariables) => app.http.globals.clear(),
        Some(Do::Disconnect(id)) => http_client::disconnect(app, id),
        Some(Do::Say(id, text)) => http_client::say(app, id, text),
        Some(Do::Copy) => {
            if let Some(s) = &app.http.panel.shown {
                ctx.copy_text(s.doc.text());
                app.notify(&ctx, "Copied");
            }
        }
        Some(Do::OpenInTab) => {
            if let Some(s) = &app.http.panel.shown {
                let (text, language) = (s.doc.text(), s.language);
                http_client::new_document(app, &text, language);
            }
        }
        Some(Do::Save) => {
            if let Some(x) = exchange {
                save(app, &ctx, &x);
            }
        }
    }
}

/// The request on its way that the panel shows, once it has something to
/// show.
fn live(app: &App) -> Option<u64> {
    let id = app.http.panel.live?;
    let p = app.http.pending.iter().find(|p| p.id == id)?;
    p.live().map(|_| id)
}

/// A WebSocket or a gRPC stream while it goes on: its messages, the latest
/// at the bottom, and a box to send one.
fn conversation(app: &mut App, ui: &mut Ui, id: u64, todo: &mut Option<Do>) {
    let theme = app.theme;
    let Some(p) = app.http.pending.iter().find(|p| p.id == id) else {
        return;
    };
    let Some(call) = p.live() else {
        return;
    };
    if call.open && !p.closing {
        let draft = &mut app.http.panel.draft;
        egui::Panel::bottom("http_say")
            .resizable(false)
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let send =
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let button = ui
                                .add_enabled(!draft.is_empty(), egui::Button::new("Send"))
                                .on_hover_text(crate::shortcuts::shown("Ctrl+Enter"))
                                .clicked();
                            let edit = ui.add(
                                egui::TextEdit::multiline(draft)
                                    .desired_rows(2)
                                    .desired_width(ui.available_width())
                                    .hint_text("Message"),
                            );
                            crate::a11y::rename(&edit, "Message");
                            let key = edit.has_focus()
                                && ui.input_mut(|i| {
                                    i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter)
                                });
                            button || key
                        });
                    if send.inner && !draft.is_empty() {
                        *todo = Some(Do::Say(id, std::mem::take(draft)));
                    }
                });
                ui.add_space(4.0);
            });
    }
    if call.messages.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(16.0);
            ui.label(RichText::new("No messages yet").weak());
        });
        return;
    }
    let row = ui.text_style_height(&egui::TextStyle::Body) * 2.0 + 8.0;
    egui::ScrollArea::vertical()
        .id_salt(("http_messages", id))
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show_rows(ui, row, call.messages.len(), |ui, range| {
            for m in range.filter_map(|i| call.messages.get(i)) {
                let (r, resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), row),
                    egui::Sense::click(),
                );
                // the whole of it is under the pointer, and on the Body
                // page when the connection ends
                let start = &m.data[..m.data.len().min(2000)];
                let text = if m.binary {
                    format!("{} of binary data", format::size(m.data.len()))
                } else {
                    let text = String::from_utf8_lossy(start);
                    text.split_whitespace().collect::<Vec<_>>().join(" ")
                };
                crate::a11y::item(&resp, &format!("{} {text}", stamp(m)), false);
                if resp.hovered() {
                    ui.painter().rect_filled(r, 0.0, theme.hot_bg);
                }
                let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                p.text(
                    r.min + egui::vec2(8.0, 3.0),
                    egui::Align2::LEFT_TOP,
                    stamp(m),
                    egui::FontId::proportional(11.0),
                    theme.dim_text,
                );
                p.text(
                    r.min + egui::vec2(8.0, row / 2.0),
                    egui::Align2::LEFT_TOP,
                    text,
                    egui::TextStyle::Body.resolve(ui.style()),
                    theme.text,
                );
                resp.context_menu(|ui| {
                    if ui.button("Copy").clicked() {
                        ui.ctx().copy_text(message_text(m));
                        ui.close();
                    }
                });
            }
        });
}

/// The Tests page: how each went, what the scripts said, and the
/// variables they set.
fn tests(app: &mut App, ui: &mut Ui, e: Option<&Entry>, todo: &mut Option<Do>) {
    let dark = app.theme.is_dark();
    let (good, bad) = (http_client::pass(dark), http_client::fail(dark));
    egui::ScrollArea::vertical()
        .id_salt("http_tests")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    if let Some(err) = e.and_then(|e| e.script_error.as_ref()) {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("The script failed: {err}")).color(bad),
                            )
                            .wrap(),
                        );
                    }
                    let results = e.map_or(&[][..], |e| &e.results);
                    for t in results {
                        let (mark, colour) = match &t.error {
                            None => ("✔", good),
                            Some(_) => ("✖", bad),
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(mark).color(colour));
                            ui.label(&t.name);
                        });
                        if let Some(err) = &t.error {
                            ui.indent("why", |ui| {
                                ui.add(egui::Label::new(RichText::new(err).color(bad)).wrap());
                            });
                        }
                    }
                    if results.is_empty() && e.is_none_or(|e| e.script_error.is_none()) {
                        ui.label(RichText::new("No tests ran").weak());
                        ui.label(
                            RichText::new(
                                "A script after a request checks its answer:\n\n> {%\n  client.test(\"OK\", () => {\n    client.assert(response.status === 200);\n  });\n%}",
                            )
                            .weak(),
                        );
                    }
                    if let Some(e) = e.filter(|e| !e.log.is_empty()) {
                        ui.add_space(8.0);
                        ui.strong("Log");
                        for l in &e.log {
                            ui.add(egui::Label::new(RichText::new(l).monospace()).wrap());
                        }
                    }
                    if !app.http.globals.is_empty() {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.strong("Variables set by scripts");
                            if ui.button("Clear").clicked() {
                                *todo = Some(Do::ClearVariables);
                            }
                        });
                        for (name, value) in &app.http.globals {
                            let value = match value {
                                serde_json::Value::String(s) => s.clone(),
                                v => v.to_string(),
                            };
                            ui.add(egui::Label::new(format!("{name} = {value}")).truncate());
                        }
                    }
                });
        });
}

/// The buttons, how it went, and the pages.
fn top(app: &mut App, ui: &mut Ui, todo: &mut Option<Do>) {
    ui.horizontal_wrapped(|ui| {
        let open = live(app).and_then(|id| {
            let p = app.http.pending.iter().find(|p| p.id == id)?;
            p.open()
                .map(|c| (id, p.closing, c.messages.len(), p.entry.url.clone()))
        });
        if let Some((id, closing, messages, url)) = open {
            if ui
                .add_enabled(!closing, egui::Button::new("Disconnect"))
                .clicked()
            {
                *todo = Some(Do::Disconnect(id));
            }
            let said = crate::said!("Connected to {url} · {}", http_client::messages(messages));
            ui.add(egui::Label::new(said).truncate());
        } else if app.http.pending.iter().any(|p| p.open().is_none()) {
            if ui.button("Cancel").clicked() {
                *todo = Some(Do::Run(http_client::CMD_CANCEL));
            }
            ui.busy();
            let what = app
                .http
                .pending
                .iter()
                .find(|p| p.open().is_none())
                .map(|p| p.label.clone());
            ui.add(
                egui::Label::new(crate::said!("Sending {}", what.unwrap_or_default())).truncate(),
            );
        } else if ui
            .button("▶ Send")
            .on_hover_text("Send the request at the caret (Run > Run Cell or Selection does too)")
            .clicked()
        {
            *todo = Some(Do::Run(http_client::CMD_SEND));
        }
        // a connection that is open behind the response that is shown
        let shown = app.http.panel.live;
        let other = app
            .http
            .pending
            .iter()
            .find(|p| p.open().is_some() && Some(p.id) != shown);
        if let Some(p) = other {
            if ui
                .button("Show Connection")
                .on_hover_text(&p.label)
                .clicked()
            {
                app.http.panel.live = Some(p.id);
                if app.http.panel.page == Page::History {
                    app.http.panel.page = Page::Body;
                }
            }
        }
        // the environment
        let names = http_client::environment_names(app);
        let chosen = app.http.env.clone();
        let label = match &chosen {
            Some(n) => n.as_str(),
            None => "No environment",
        };
        let combo = egui::ComboBox::from_id_salt("http_env")
            .selected_text(label)
            .show_ui(ui, |ui| {
                let mut pick = None;
                if ui
                    .selectable_label(chosen.is_none(), "No environment")
                    .clicked()
                {
                    pick = Some(None);
                }
                for n in &names {
                    if ui.selectable_label(chosen.as_ref() == Some(n), n).clicked() {
                        pick = Some(Some(n.clone()));
                    }
                }
                ui.separator();
                if ui.selectable_label(false, "Edit Environments…").clicked() {
                    *todo = Some(Do::Run(http_client::CMD_ENVIRONMENTS));
                }
                pick
            });
        crate::a11y::rename(&combo.response, "Environment");
        if let Some(pick) = combo.inner.flatten() {
            app.http.env = pick;
            app.http.save();
        }
    });
    let live = live(app);
    if app.http.panel.page != Page::History && live.is_none() {
        let id = app.http.panel.entry;
        if let Some(e) = id.and_then(|id| app.http.entry(id)) {
            let colour = http_client::colour(e, app.theme.is_dark());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(e.outcome()).strong().color(colour));
                if e.error.is_none() {
                    let mut s =
                        format!("{} · {}", format::duration(e.millis), format::size(e.size));
                    let version = e.exchange.as_ref().map(|x| x.response.version.as_str());
                    if let Some(v) = version.filter(|v| !v.is_empty()) {
                        s.push_str(&format!(" · {v}"));
                    }
                    ui.label(RichText::new(s).weak());
                    if let Some(t) = e.tests_said() {
                        let dark = app.theme.is_dark();
                        let well = e.script_error.is_none() && e.passed == e.tests;
                        let colour = if well {
                            http_client::pass(dark)
                        } else {
                            http_client::fail(dark)
                        };
                        ui.label(RichText::new(t).color(colour));
                    }
                }
            });
            ui.add(
                egui::Label::new(RichText::new(format!("{} {}", e.method, e.url)).weak())
                    .truncate(),
            );
            let x = e.exchange.as_ref().map(|x| &x.response);
            let grpc = x.and_then(|r| r.grpc.as_ref());
            let wrong = [
                grpc.map(|g| &g.message).filter(|m| !m.is_empty()),
                x.and_then(|r| r.trouble.as_ref()),
            ];
            for w in wrong.into_iter().flatten() {
                ui.add(egui::Label::new(RichText::new(w).color(app.theme.error)).wrap());
            }
            for n in &e.notes {
                ui.label(RichText::new(n).weak());
            }
            if x.is_some_and(|r| r.truncated) {
                ui.label(RichText::new("The response is not complete.").color(app.theme.error));
            }
        }
    }
    ui.horizontal_wrapped(|ui| {
        for (p, title) in [
            (Page::Body, "Body"),
            (Page::Headers, "Headers"),
            (Page::Request, "Request"),
            (Page::Tests, "Tests"),
            (Page::History, "History"),
        ] {
            let on = app.http.panel.page == p;
            // of a connection there are only the messages yet
            if live.is_some() && !matches!(p, Page::Body | Page::History) {
                continue;
            }
            if ui.selectable_label(on, title).clicked() {
                app.http.panel.page = p;
            }
        }
        let has = app
            .http
            .panel
            .entry
            .and_then(|id| app.http.entry(id))
            .is_some_and(|e| e.exchange.is_some());
        if app.http.panel.page == Page::History {
            if !app.http.history.is_empty() && ui.button("Clear").clicked() {
                *todo = Some(Do::ClearHistory);
            }
        } else if has && live.is_none() && app.http.panel.page != Page::Tests {
            ui.separator();
            if app.http.panel.page == Page::Body {
                ui.toggle_value(&mut app.http.panel.raw, "Raw")
                    .on_hover_text("Show the body as it came, not indented");
            }
            if ui.button("Copy").clicked() {
                *todo = Some(Do::Copy);
            }
            if ui.button("Open in Tab").clicked() {
                *todo = Some(Do::OpenInTab);
            }
            if app.http.panel.page == Page::Body && ui.button("Save…").clicked() {
                *todo = Some(Do::Save);
            }
        }
    });
}

fn page(app: &mut App, ui: &mut Ui, e: &Entry, todo: &mut Option<Do>) {
    if app.http.panel.page == Page::Tests {
        tests(app, ui, Some(e), todo);
        return;
    }
    let Some(x) = &e.exchange else {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                match &e.error {
                    Some(err) => {
                        ui.add(egui::Label::new(RichText::new(err).color(app.theme.error)).wrap());
                    }
                    None => {
                        ui.label("Responses are kept only while NotepadEX runs. Send it again to see one.");
                    }
                }
                ui.add_space(6.0);
                if ui.button("Go to Request").clicked() {
                    *todo = Some(Do::GoTo(e.id));
                }
            });
        return;
    };
    let key = Key {
        entry: e.id,
        page: app.http.panel.page,
        raw: app.http.panel.raw && app.http.panel.page == Page::Body,
    };
    if app.http.panel.seen.lost() || app.http.panel.shown.as_ref().is_none_or(|s| s.key != key) {
        app.syntax.forget(VIEW_ID);
        app.http.panel.shown = Some(make(ui.ctx(), x, key));
    }
    let nothing = x.response.body.is_empty() && x.response.messages.is_empty();
    if nothing && key.page == Page::Body {
        ui.vertical_centered(|ui| {
            ui.add_space(16.0);
            let socket = x.request.kind == nex_http::Kind::WebSocket && x.response.status == 101;
            ui.label(
                RichText::new(if socket {
                    "The server and you said nothing"
                } else {
                    "The response has no body"
                })
                .weak(),
            );
        });
        return;
    }
    let mut shown = app.http.panel.shown.take().expect("just made");
    match &shown.picture {
        Some(Ok(t)) => {
            egui::ScrollArea::both()
                .id_salt("http_picture")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // never larger than it is
                    ui.add(
                        egui::Image::new(t).max_size(ui.available_size().min(t.resolution_vec2())),
                    );
                });
        }
        other => {
            if let Some(Err(e)) = other {
                ui.label(RichText::new(format!("The picture cannot be shown: {e}")).weak());
            }
            text_view(app, ui, &mut shown)
        }
    }
    app.http.panel.shown = Some(shown);
}

fn make(ctx: &egui::Context, x: &Arc<Exchange>, key: Key) -> Shown {
    let r = &x.response;
    let kind = format::kind(r.header("content-type"), &r.body);
    let of_picture = kind == Kind::Image && r.messages.is_empty();
    let picture = (key.page == Page::Body && of_picture).then(|| {
        let (image, _) = crate::image_view::decode(&r.body, "")?;
        let most = ctx.input(|i| i.max_texture_side);
        if image.resolution()[0] > most || image.resolution()[1] > most {
            return Err("The picture is too large to show.".to_string());
        }
        Ok(ctx.load_texture("http-response", image, egui::TextureOptions::LINEAR))
    });
    let (text, language) = text_of(x, key.page, key.raw);
    let doc = Document::from_bytes_as(text.as_bytes(), Some(nex_core::Encoding::Utf8));
    Shown {
        key,
        doc,
        view: crate::editor::ViewState {
            read_only: true,
            ..Default::default()
        },
        language,
        picture,
    }
}

/// The text, in an editor that changes nothing: it scrolls, selects and
/// copies as the documents do.
fn text_view(app: &mut App, ui: &mut Ui, shown: &mut Shown) {
    let language =
        nex_core::lang::by_name(shown.language).unwrap_or_else(nex_core::lang::normal_text);
    let mut settings = app.settings;
    settings.prefs = crate::editing_prefs::read(&app.dialogs);
    settings.backdrop = None;
    settings.cats.look = crate::pixel_cats::Look::Off;
    settings.power.on = false;
    settings.word_wrap = true;
    settings.wrap.center = false;
    settings.rainbow = false;
    shown.view.touch = app.touch;
    shown.view.fold_levels(&shown.doc, language, None);
    let syntax = &mut app.syntax;
    let theme = app.extensions.store.theme();
    let mut highlight =
        |doc: &Document, first: usize, last: usize, shown: &crate::syntax::Shown| {
            syntax.lines(VIEW_ID, language, doc, theme, first, last, shown)
        };
    let id = egui::Id::unique("http_response_text");
    let mut copy = None;
    let mut copy_all = false;
    let selected = shown.doc.selected_text();
    crate::editor::show(
        ui,
        &mut shown.doc,
        &mut shown.view,
        &settings,
        id,
        &mut highlight,
        |ui, _| {
            if ui
                .add_enabled(!selected.is_empty(), egui::Button::new("Copy"))
                .clicked()
            {
                copy = Some(selected.clone());
                ui.close();
            }
            if ui.button("Copy All").clicked() {
                copy_all = true;
                ui.close();
            }
        },
    );
    if copy_all {
        copy = Some(shown.doc.text());
    }
    if let Some(t) = copy {
        ui.ctx().copy_text(t);
    }
}

fn history(app: &mut App, ui: &mut Ui, todo: &mut Option<Do>) {
    if app.http.history.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(16.0);
            ui.label(RichText::new("No requests in the history").weak());
        });
        return;
    }
    let dark = app.theme.is_dark();
    let offset = http_client::utc_offset();
    let row_h = 40.0;
    let mut pick = None;
    let t = app.theme;
    let list = &app.http.history;
    let current = app.http.panel.entry;
    egui::ScrollArea::vertical()
        .id_salt("http_history")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, list.len(), |ui, range| {
            for i in range {
                let e = &list[list.len() - 1 - i];
                let (r, resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), row_h),
                    egui::Sense::click(),
                );
                let on = current == Some(e.id);
                if on {
                    ui.painter().rect_filled(r, 0.0, t.selection);
                } else if resp.hovered() {
                    ui.painter().rect_filled(r, 0.0, t.hot_bg);
                }
                let when = nex_http::time::format(e.when * 1000, offset, "D MMM HH:mm:ss");
                let mut second = when;
                if e.error.is_none() {
                    second.push_str(&format!(" · {}", format::duration(e.millis)));
                }
                for extra in [e.name.as_deref(), e.env.as_deref()].into_iter().flatten() {
                    second.push_str(&format!(" · {extra}"));
                }
                crate::a11y::item(
                    &resp,
                    &format!("{} {}, {}, {second}", e.method, e.url, e.outcome()),
                    on,
                );
                let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                let font = egui::FontId::proportional(12.5);
                let small = egui::FontId::proportional(11.0);
                let status = if e.error.is_some() {
                    "✖".to_string()
                } else {
                    e.status.to_string()
                };
                p.text(
                    r.min + egui::vec2(8.0, 5.0),
                    egui::Align2::LEFT_TOP,
                    status,
                    font.clone(),
                    http_client::colour(e, dark),
                );
                p.text(
                    r.min + egui::vec2(40.0, 5.0),
                    egui::Align2::LEFT_TOP,
                    format!("{} {}", e.method, e.url),
                    font,
                    t.text,
                );
                p.text(
                    r.min + egui::vec2(40.0, 22.0),
                    egui::Align2::LEFT_TOP,
                    second,
                    small,
                    t.dim_text,
                );
                resp.context_menu(|ui| {
                    if ui.button("Go to Request").clicked() {
                        *todo = Some(Do::GoTo(e.id));
                        ui.close();
                    }
                    if ui.button("Copy Address").clicked() {
                        ui.ctx().copy_text(e.url.clone());
                        ui.close();
                    }
                });
                if resp
                    .on_hover_text(e.error.as_deref().unwrap_or(&e.url))
                    .clicked()
                {
                    pick = Some(e.id);
                }
            }
        });
    if let Some(id) = pick {
        app.http.panel.show(id);
    }
}

/// Save…: the body exactly as it came.
fn save(app: &mut App, ctx: &egui::Context, x: &Exchange) {
    let r = &x.response;
    let (name, bytes) = if r.messages.is_empty() {
        let name = file_name(&r.url, format::kind(r.header("content-type"), &r.body));
        (name, r.body.clone())
    } else {
        let text = transcript(&r.messages, true);
        ("messages.txt".to_string(), text.into_bytes())
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Save Response")
            .set_file_name(&name)
            .save_file()
        else {
            return;
        };
        match nex_core::safe_write::write(&path, &bytes) {
            Ok(()) => app.notify(ctx, crate::said!("Saved to {}", path.display())),
            Err(e) => app
                .dialogs
                .message(http_client::TITLE, format!("{}: {e}", path.display())),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        crate::platform::download(&name, &bytes);
        app.notify(ctx, crate::said!("Downloaded {name}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_as_text() {
        let x = Exchange {
            request: nex_http::Prepared {
                method: "POST".into(),
                url: "http://a/".into(),
                headers: vec![("A".into(), "b".into())],
                body: b"hi".to_vec(),
                ..Default::default()
            },
            response: nex_http::Response {
                status: 201,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: b"{\"a\":1}".to_vec(),
                redirects: vec![(302, "http://b/".into())],
                ..Default::default()
            },
        };
        let t = |p, raw| text_of(&x, p, raw).0;
        assert_eq!(t(Page::Body, false), "{\n  \"a\": 1\n}");
        assert_eq!(t(Page::Body, true), "{\"a\":1}");
        assert_eq!(t(Page::Request, false), "POST http://a/\nA: b\n\nhi");
        assert_eq!(
            t(Page::Headers, false),
            "# 302 led to http://b/\nHTTP 201 Created\nContent-Type: application/json\n"
        );
    }

    #[test]
    fn names_for_saved_responses() {
        let n = |u: &str| file_name(u, Kind::Json);
        assert_eq!(n("http://a.test/v1/items?x=1"), "items.json");
        assert_eq!(n("http://a.test/x.csv"), "x.csv");
        assert_eq!(n("http://a.test"), "response.json");
        assert_eq!(n("http://a.test/.."), "response.json");
    }
}
