//! The Help Book (Shift+F1, `?` > Help Book): the documentation inside the
//! program, laid out as Settings > Preferences is. It shows in a window of
//! its own, in a panel that docks and floats as every panel does
//! (crate::panels), or in a tab beside the documents, and moves from one to
//! another at the page it is on.
//!
//! - [`book`]: the pages, the documentation of the website in the language of
//!   the interface, or in English where it has none.
//! - [`reference`]: the pages made from the running program: its keys,
//!   menus and settings as they are now.
//! - [`view`]: draws the book.

pub mod book;
pub mod reference;
pub mod view;

use crate::app::App;
use crate::panels::Panel;
use book::Book;
use egui::{vec2, Rect, Sense, Stroke, Ui};
use std::collections::HashMap;
use std::rc::Rc;
use view::{Act, View};

pub const CMD_HELP: i32 = 948_000;
pub const CMD_PANEL: i32 = 948_001;
pub const CMD_TAB: i32 = 948_002;
/// Not commands of their own: Find and Zoom in a tab of the book.
const CMD_FIND: i32 = 948_003;
const CMD_ZOOM_IN: i32 = 948_004;
const CMD_ZOOM_OUT: i32 = 948_005;
const CMD_ZOOM_RESTORE: i32 = 948_006;
/// Saving and printing: a tab of the book has no document.
const CMD_NOTHING: i32 = 948_007;

pub const TITLE: &str = "Help Book";
/// The window's key (crate::os_window).
const WINDOW: &str = "help-book";

/// Where the book is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Host {
    Window,
    Panel,
    Tab,
}

#[derive(Default)]
pub struct Help {
    pub window_open: bool,
    pub window: View,
    pub panel: View,
    /// The tabs that show the book, by id.
    pub tabs: HashMap<u64, View>,
    pictures: Pictures,
    guides: Guides,
    /// The guides and the reference, and the keys it was made for.
    book: Option<(u64, Rc<Book>)>,
    /// How many books were made.
    made: u64,
    checked_at: f64,
    /// The book moves there, and out of this tab, once the frame is drawn.
    opening: Option<(Host, View)>,
    closing: Option<u64>,
    /// Where the panel is, and when it was drawn: it takes Ctrl+F while the
    /// pointer is on it.
    panel_at: Option<(Rect, u64)>,
}

#[cfg(test)]
impl Help {
    /// The book as it was drawn last.
    pub fn book_now(&self) -> Rc<Book> {
        self.book.as_ref().expect("the book was drawn").1.clone()
    }
}

pub fn handles(id: i32) -> bool {
    (CMD_HELP..=CMD_NOTHING).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("Help: Help Book", CMD_HELP),
        ("Help: Help Book in a Panel", CMD_PANEL),
        ("Help: Help Book in a Tab", CMD_TAB),
    ]
    .into_iter()
    .map(|(t, id)| (t.to_string(), id))
}

pub fn default_key(id: i32) -> Option<egui::KeyboardShortcut> {
    (id == CMD_HELP).then(|| egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::F1))
}

/// Find, Zoom and Save while a tab of the book has the focus.
pub fn translate(app: &App, id: i32) -> Option<i32> {
    use crate::resources::cmd::*;
    if app.help.tabs.is_empty() || app.active >= app.tabs.len() || !shows(app, app.active) {
        return None;
    }
    Some(match id {
        IDM_SEARCH_FIND | IDM_SEARCH_REPLACE | IDM_SEARCH_FINDINCREMENT => CMD_FIND,
        IDM_VIEW_ZOOMIN => CMD_ZOOM_IN,
        IDM_VIEW_ZOOMOUT => CMD_ZOOM_OUT,
        IDM_VIEW_ZOOMRESTORE => CMD_ZOOM_RESTORE,
        IDM_FILE_SAVE | IDM_FILE_SAVEAS | IDM_FILE_SAVECOPYAS | IDM_FILE_PRINT
        | IDM_FILE_PRINTNOW => CMD_NOTHING,
        _ => return None,
    })
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if let Some(v) = app
        .tabs
        .get(app.active)
        .map(|t| t.id)
        .and_then(|t| app.help.tabs.get_mut(&t))
    {
        match id {
            CMD_FIND => v.find = true,
            CMD_ZOOM_IN => v.zoom_by(1.0),
            CMD_ZOOM_OUT => v.zoom_by(-1.0),
            CMD_ZOOM_RESTORE => v.zoom = 1.0,
            _ => {}
        }
    }
    match id {
        CMD_HELP => open(app, ctx, Host::Window, None),
        CMD_PANEL => app.panels.toggle(Panel::Help),
        CMD_TAB => open(app, ctx, Host::Tab, None),
        _ => {}
    }
}

/// Shows the book there, as `view` had it if it comes from another place.
fn open(app: &mut App, ctx: &egui::Context, host: Host, view: Option<View>) {
    match host {
        Host::Window => {
            if app.help.window_open {
                ctx.send_viewport_cmd_to(
                    crate::os_window::viewport_id(WINDOW),
                    egui::ViewportCommand::Focus,
                );
            }
            app.help.window_open = true;
            if let Some(v) = view {
                app.help.window = v;
            }
        }
        Host::Panel => {
            app.panels.show(Panel::Help);
            if let Some(v) = view {
                app.help.panel = v;
            }
        }
        Host::Tab => {
            let there = app
                .tabs
                .iter()
                .position(|t| app.help.tabs.contains_key(&t.id));
            match there {
                Some(i) => app.activate(i),
                None => {
                    add_tab(app, View::at(&app.help.window.page.clone()));
                }
            }
            if let Some(v) = view {
                let id = app.tab().id;
                app.help.tabs.insert(id, v);
            }
        }
    }
}

fn add_tab(app: &mut App, view: View) {
    app.push_tab(nex_core::Document::new(), TITLE.into());
    let tab = app.tab();
    tab.view.read_only = true;
    let id = tab.id;
    app.help.tabs.insert(id, view);
}

/// The page kept in config.xml: the book opens there the next time.
pub fn page(app: &App) -> String {
    app.help.window.page.clone()
}

pub fn set_page(app: &mut App, key: &str) {
    if !key.is_empty() {
        app.help.window = View::at(key);
        app.help.panel = View::at(key);
    }
}

// ----- a tab -----------------------------------------------------------------------

pub fn shows(app: &App, index: usize) -> bool {
    app.help.tabs.contains_key(&app.tabs[index].id)
}

/// Whether a tab only shows the book: it has no document to keep.
pub fn is_view(app: &App, tab: u64) -> bool {
    app.help.tabs.contains_key(&tab)
}

/// The page tab `index` shows, which goes with it to another window.
#[cfg(not(target_arch = "wasm32"))]
pub fn page_of(app: &App, index: usize) -> Option<String> {
    let view = app.help.tabs.get(&app.tabs[index].id)?;
    Some(view.page.clone())
}

/// The tab just added came from another window with the book in it.
pub fn arrived(app: &mut App, page: &str) {
    let tab = app.tab();
    tab.view.read_only = true;
    tab.untitled = TITLE.into();
    let id = tab.id;
    app.help.tabs.insert(id, View::at(page));
}

pub fn tab_ui(app: &mut App, ui: &mut Ui, index: usize) {
    let id = app.tabs[index].id;
    let book = the_book(app, ui.ctx());
    let keys = index == app.active && !app.palette.open;
    let rect = ui.available_rect_before_wrap();
    ui.allocate_rect(rect, Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, ui.visuals().window_fill);
    let help = &mut app.help;
    let Some(view) = help.tabs.get_mut(&id) else {
        return;
    };
    let act = ui
        .push_id(("help-tab", id), |ui| {
            view::show(ui, rect, view, &book, &mut help.pictures, Host::Tab, keys)
        })
        .inner;
    if act.is_some() || ui.input(|i| i.pointer.any_pressed()) {
        help.window.page.clone_from(&view.page);
    }
    done(app, ui.ctx(), Host::Tab, Some(id), act);
}

// ----- the panel ---------------------------------------------------------------------

pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let book = the_book(app, ui.ctx());
    let rect = ui.available_rect_before_wrap();
    ui.allocate_rect(rect, Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, ui.visuals().window_fill);
    let line = ui.visuals().widgets.noninteractive.bg_stroke.color;
    ui.painter()
        .hline(rect.x_range(), rect.top(), Stroke::new(1.0, line));
    let help = &mut app.help;
    help.panel_at = Some((rect, ui.ctx().cumulative_frame_nr()));
    let act = view::show(
        ui,
        rect,
        &mut help.panel,
        &book,
        &mut help.pictures,
        Host::Panel,
        false,
    );
    done(app, ui.ctx(), Host::Panel, None, act);
}

// ----- the window --------------------------------------------------------------------

fn window(app: &mut App, ctx: &egui::Context) {
    if !app.help.window_open {
        return;
    }
    let book = the_book(app, ctx);
    let native = crate::os_window::native(ctx);
    let style = ctx.global_style();
    let frame = if native {
        egui::Frame::NONE.fill(style.visuals.window_fill)
    } else {
        egui::Frame::window(&style).inner_margin(0.0)
    };
    let screen = ctx.content_rect().size();
    let size = if native {
        vec2(980.0, 700.0)
    } else {
        vec2(
            (screen.x - 48.0).clamp(300.0, 980.0),
            (screen.y - 80.0).clamp(300.0, 700.0),
        )
    };
    let mut spec = crate::os_window::Spec::new(WINDOW, TITLE, size);
    spec.resizable = true;
    let mut open = true;
    let help = &mut app.help;
    let (act, shown) = crate::os_window::show(ctx, spec, &mut open, frame, |ui| {
        let rect = ui.available_rect_before_wrap();
        ui.allocate_rect(rect, Sense::hover());
        if native && crate::prefs_window::take_find_key(ui.ctx()) {
            help.window.find = true;
        }
        let pictures = &mut help.pictures;
        view::show(
            ui,
            rect,
            &mut help.window,
            &book,
            pictures,
            Host::Window,
            native,
        )
    });
    if shown.escape || !open {
        app.help.window_open = false;
    }
    done(app, ctx, Host::Window, None, act.flatten());
}

/// Ctrl+F is the book's while its window, drawn inside the main one, is in
/// front, and while the pointer is on its panel: call before the main
/// window's shortcuts, one of which is Find.
pub fn take_keys(app: &mut App, ctx: &egui::Context) {
    let front = app.help.window_open
        && !crate::os_window::native(ctx)
        && crate::os_window::in_front(ctx, crate::os_window::embedded_id(WINDOW));
    let on_panel = app.help.panel_at.is_some_and(|(r, frame)| {
        frame + 1 >= ctx.cumulative_frame_nr()
            && ctx.pointer_hover_pos().is_some_and(|p| r.contains(p))
    });
    if (front || on_panel) && crate::prefs_window::take_find_key(ctx) {
        if front {
            app.help.window.find = true;
        } else {
            app.help.panel.find = true;
        }
    }
}

// ----- all three -----------------------------------------------------------------------

/// Does what was asked for in the book.
fn done(app: &mut App, ctx: &egui::Context, host: Host, tab: Option<u64>, act: Option<Act>) {
    match act {
        None => {}
        Some(Act::Close) => app.help.window_open = false,
        Some(Act::Web(url)) => {
            if let Err(e) = crate::platform::open_url(ctx, &url) {
                app.notify(ctx, format!("{url}: {e}"));
            }
        }
        Some(Act::Setting(page, control)) => {
            let now = ctx.input(|i| i.time);
            app.dialogs.open_preference(page, Some(control), now);
        }
        Some(Act::Move(to)) => {
            let view = match (host, tab) {
                (Host::Window, _) => app.help.window.clone(),
                (Host::Panel, _) => app.help.panel.clone(),
                (Host::Tab, tab) => tab
                    .and_then(|t| app.help.tabs.get(&t).cloned())
                    .unwrap_or_default(),
            };
            match host {
                Host::Window => app.help.window_open = false,
                Host::Panel => app.panels.close(Panel::Help),
                // after this frame: the tabs are being drawn
                Host::Tab => app.help.closing = tab,
            }
            app.help.opening = Some((to, view.moved()));
        }
    }
}

/// After the main window is drawn: the book's window, and what became of
/// its tabs.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if let Some((host, view)) = app.help.opening.take() {
        open(app, ctx, host, Some(view));
        ctx.request_repaint();
    }
    if let Some(id) = app.help.closing.take() {
        app.remove_tab(id);
    }
    if !app.help.tabs.is_empty() {
        let tabs = &app.tabs;
        app.help
            .tabs
            .retain(|id, _| tabs.iter().any(|t| t.id == *id));
    }
    window(app, ctx);
    app.help.pictures.forget(ctx);
}

/// The guides in the language of the interface.
#[derive(Default)]
struct Guides {
    /// The nativeLang file they were made for.
    language: Option<String>,
    book: Option<Rc<Book>>,
    /// The web app loads a translation when it is first read.
    #[cfg(target_arch = "wasm32")]
    loading: Option<std::sync::mpsc::Receiver<Option<Vec<u8>>>>,
}

impl Guides {
    /// Looks whether the language is another one, or its pages arrived; true
    /// when the book has to be made again.
    fn changed(&mut self, _ctx: &egui::Context) -> bool {
        let language = crate::native_lang::current_file();
        if self.language.as_ref() != Some(&language) {
            let code = crate::native_lang::texts::code(&language);
            self.language = Some(language);
            #[cfg(not(target_arch = "wasm32"))]
            {
                let text = code.and_then(book::packed);
                self.book = text.map(|t| Rc::new(book::translated(&t)));
            }
            // in English until they are there
            #[cfg(target_arch = "wasm32")]
            {
                self.book = None;
                self.loading = code.map(|c| fetch(_ctx, format!("help/{c}.txt")));
            }
            return true;
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(rx) = &self.loading {
            use std::sync::mpsc::TryRecvError;
            let bytes = match rx.try_recv() {
                Err(TryRecvError::Empty) => return false,
                other => other.ok().flatten(),
            };
            self.loading = None;
            let text = bytes.and_then(|b| String::from_utf8(b).ok());
            self.book = text.map(|t| Rc::new(book::translated(&t)));
            return self.book.is_some();
        }
        false
    }

    fn book(&self) -> Book {
        self.book
            .as_deref()
            .unwrap_or_else(|| book::guides())
            .clone()
    }
}

/// The guides and the reference, made again when the keys or the language
/// changed.
fn the_book(app: &mut App, ctx: &egui::Context) -> Rc<Book> {
    let now = ctx.input(|i| i.time);
    if app.help.guides.changed(ctx) {
        app.help.book = None;
    }
    if let Some((_, book)) = &app.help.book {
        // (looked at once a second, not in every frame)
        if (now - app.help.checked_at).abs() < 1.0 {
            return book.clone();
        }
    }
    app.help.checked_at = now;
    let keys = reference::signature(app);
    if let Some((of, book)) = &app.help.book {
        if *of == keys {
            return book.clone();
        }
    }
    let mut book = app.help.guides.book();
    if crate::shortcuts::mac::on() {
        book::for_mac(&mut book);
    }
    reference::add(app, &mut book);
    app.help.made += 1;
    book.serial = app.help.made;
    let book = Rc::new(book);
    app.help.book = Some((keys, book.clone()));
    book
}

// ----- pictures ------------------------------------------------------------------------

enum Picture {
    Loading(std::sync::mpsc::Receiver<Option<egui::ColorImage>>),
    Ready(egui::TextureHandle),
    Failed,
}

/// The pictures on the pages read lately, and when each was last drawn.
#[derive(Default)]
pub struct Pictures {
    loaded: HashMap<&'static str, (Picture, f64)>,
    seen: crate::textures::Seen,
}

impl Pictures {
    /// Draws a picture as wide as there is room, or as it is.
    pub fn show(&mut self, ui: &mut Ui, name: &str, alt: &str) {
        if self.seen.lost() {
            self.loaded.clear();
        }
        let Some((name, w, h, bytes)) = crate::resources::HELP_PICTURES
            .iter()
            .find(|p| p.0 == name)
            .copied()
        else {
            return;
        };
        let width = ui.available_width().min(w as f32);
        let size = vec2(width, (width * h as f32 / w as f32).round());
        let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, alt));
        // the pictures just below are ready when they are scrolled to
        if !ui.is_rect_visible(rect.expand2(vec2(0.0, 400.0))) {
            return;
        }
        let now = ui.input(|i| i.time);
        let ctx = ui.ctx().clone();
        let (picture, used) = self
            .loaded
            .entry(name)
            .or_insert_with(|| (Picture::Loading(load(&ctx, name, bytes)), now));
        *used = now;
        if let Picture::Loading(rx) = picture {
            use std::sync::mpsc::TryRecvError;
            *picture = match rx.try_recv() {
                Ok(Some(image)) => {
                    let options = egui::TextureOptions::LINEAR
                        .with_mipmap_mode(Some(egui::TextureFilter::Linear));
                    Picture::Ready(ctx.load_texture(format!("help:{name}"), image, options))
                }
                Err(TryRecvError::Empty) => {
                    let line = ui.visuals().text_color().gamma_multiply(0.06);
                    ui.painter().rect_filled(rect, crate::dialog::RADIUS, line);
                    return;
                }
                _ => Picture::Failed,
            };
        }
        let line = ui.visuals().widgets.noninteractive.bg_stroke.color;
        match picture {
            Picture::Ready(texture) => {
                let uv = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                ui.painter()
                    .image(texture.id(), rect, uv, egui::Color32::WHITE);
            }
            _ => {
                // the web app offline: what the picture shows, in words
                let job = egui::text::LayoutJob::simple(
                    alt.into(),
                    crate::dialog::font(),
                    ui.visuals().weak_text_color(),
                    (width - 40.0).max(20.0),
                );
                let text = ui.painter().layout_job(job);
                let at = rect.center() - text.size() / 2.0;
                ui.painter()
                    .with_clip_rect(rect.intersect(ui.clip_rect()))
                    .galley(at, text, ui.visuals().weak_text_color());
            }
        }
        ui.painter()
            .rect_stroke(rect, 0.0, Stroke::new(1.0, line), egui::StrokeKind::Inside);
    }

    /// Lets go of the pictures not seen for half a minute.
    fn forget(&mut self, ctx: &egui::Context) {
        if !self.loaded.is_empty() {
            let now = ctx.input(|i| i.time);
            self.loaded.retain(|_, (_, used)| now - *used < 30.0);
        }
    }
}

/// The picture, smaller when it has more pixels on a side than `most`, which
/// the graphics card takes.
fn decode(bytes: &[u8], most: usize) -> Option<egui::ColorImage> {
    let mut image = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP).ok()?;
    let most = u32::try_from(most).unwrap_or(u32::MAX);
    if image.width().max(image.height()) > most {
        image = image.resize(most, most, image::imageops::FilterType::Triangle);
    }
    let image = image.to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(
        size,
        image.as_raw(),
    ))
}

#[cfg(not(target_arch = "wasm32"))]
fn load(
    ctx: &egui::Context,
    _name: &'static str,
    bytes: &'static [u8],
) -> std::sync::mpsc::Receiver<Option<egui::ColorImage>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let most = ctx.input(|i| i.max_texture_side);
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(decode(bytes, most));
        ctx.request_repaint();
    });
    rx
}

#[cfg(target_arch = "wasm32")]
async fn fetched(url: &str) -> Option<Vec<u8>> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    let window = web_sys::window()?;
    let resp = JsFuture::from(window.fetch_with_str(url));
    let resp: web_sys::Response = resp.await.ok()?.dyn_into().ok()?;
    if !resp.ok() {
        return None;
    }
    let bytes = JsFuture::from(resp.array_buffer().ok()?).await.ok()?;
    Some(js_sys::Uint8Array::new(&bytes).to_vec())
}

/// A file beside the web app (website/build-app.sh).
#[cfg(target_arch = "wasm32")]
fn fetch(ctx: &egui::Context, url: String) -> std::sync::mpsc::Receiver<Option<Vec<u8>>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    wasm_bindgen_futures::spawn_local(async move {
        let _ = tx.send(fetched(&url).await);
        ctx.request_repaint();
    });
    rx
}

/// The web app has them on its own site, beside the documentation.
#[cfg(target_arch = "wasm32")]
fn load(
    ctx: &egui::Context,
    name: &'static str,
    _bytes: &'static [u8],
) -> std::sync::mpsc::Receiver<Option<egui::ColorImage>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let most = ctx.input(|i| i.max_texture_side);
    let ctx = ctx.clone();
    wasm_bindgen_futures::spawn_local(async move {
        let bytes = fetched(&format!("/docs-img/{name}")).await;
        let image = bytes.and_then(|b| decode(&b, most));
        let _ = tx.send(image);
        ctx.request_repaint();
    });
    rx
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::decode;

    /// Some graphics cards take no more than 2048 pixels on a side.
    #[test]
    fn a_large_picture_is_made_smaller() {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(300, 150)
            .write_to(&mut bytes, image::ImageFormat::WebP)
            .unwrap();
        let bytes = bytes.into_inner();
        assert_eq!(decode(&bytes, 300).unwrap().resolution(), [300, 150]);
        assert_eq!(decode(&bytes, 200).unwrap().resolution(), [200, 100]);
    }
}
