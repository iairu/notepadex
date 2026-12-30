//! File > Print..., Print Now and Print to File (PDF).
//!
//! Print... opens the Print window: a preview of the pages beside what can
//! be chosen about them. What Preferences > Print has too (line numbers,
//! colours, margins) is changed there; the rest is a [`Setup`], kept from
//! one time to the next.
//!
//! - Windows: the system's Print dialog follows (printer, Properties,
//!   copies), as Notepad++ shows it, and the pages go to its device context
//!   (`print_win`). Print Now prints on the default printer.
//! - macOS and Linux: the window lists the printers of the system (CUPS);
//!   the pages go to one as a PDF through `lp`.
//! - Web app: the PDF opens in the browser's print dialog, which lists the
//!   printers of the device.
//!
//! Print to File (PDF) (beyond Notepad++) is the same window, set to save
//! the pages as a PDF file; in the web app the file is downloaded.

use crate::app::App;
use crate::pdf_view::reader::Doc;
use crate::print::{ColourMode, PageRanges, Paper};
#[cfg(all(unix, not(target_arch = "wasm32")))]
use crate::print_setup::Duplex;
use crate::print_setup::{custom, Fit, PaperChoice, Parity, Setup, Standard, TextFont, PER_SHEET};
use crate::print_source::{Form, Job, Kept, Made, Making, Order};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

/// File > Print to File (PDF)...
pub const CMD_EXPORT_PDF: i32 = 904_700;
pub const EXPORT_PDF_TITLE: &str = "Print to File (PDF)...";

pub fn handles(id: i32) -> bool {
    id == CMD_EXPORT_PDF
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("File: Print to File (PDF)", CMD_EXPORT_PDF),
        ("File: Export to PDF", CMD_EXPORT_PDF),
    ]
    .into_iter()
    .map(|(l, id)| (l.to_string(), id))
}

/// The file name of the PDF of a document named `name`.
pub fn pdf_name(name: &str) -> String {
    let stem = std::path::Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "document".into());
    format!("{stem}.pdf")
}

/// The paper of the user's region.
pub fn default_paper() -> Paper {
    #[cfg(windows)]
    {
        crate::print_win::locale_paper()
    }
    #[cfg(target_os = "macos")]
    {
        let locale = std::process::Command::new("defaults")
            .args(["read", "-g", "AppleLocale"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        Paper::of_locale(&locale)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let locale = ["LC_ALL", "LC_PAPER", "LANG"]
            .iter()
            .filter_map(|v| std::env::var(v).ok())
            .find(|v| !v.is_empty())
            .unwrap_or_default();
        Paper::of_locale(&locale)
    }
    #[cfg(target_arch = "wasm32")]
    {
        Paper::of_locale(&crate::platform::language())
    }
}

/// The printers of the system and the default one.
#[cfg(all(unix, not(target_arch = "wasm32")))]
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Printers {
    /// Name and state ("idle", "printing", "disabled").
    pub list: Vec<(String, String)>,
    pub default: Option<String>,
    /// Why there are none (no CUPS).
    pub problem: Option<String>,
}

/// What becomes of a PDF that is being made.
enum Then {
    #[cfg(not(target_arch = "wasm32"))]
    Save(std::path::PathBuf),
    #[cfg(target_arch = "wasm32")]
    Download,
    #[cfg(target_arch = "wasm32")]
    Browser,
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    Printer(Option<String>, cups::Ticket),
    /// The sheets are ready for the printer that was asked for.
    #[cfg(windows)]
    Spool(crate::print_win::Printer),
}

/// How the work beside the window ended: a note, or what went wrong.
type Outcome = Result<Option<String>, String>;

/// The Print window, and what is being printed.
#[derive(Default)]
pub struct PrintUi {
    /// What was chosen the last time.
    pub setup: Setup,
    window: Option<Window>,
    making: Vec<(Making, Then)>,
    /// Pages on their way to a printer or a file.
    sending: Vec<Receiver<Outcome>>,
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    system: System,
}

/// The printers of macOS and Linux, and what was chosen of them.
#[cfg(all(unix, not(target_arch = "wasm32")))]
struct System {
    /// Once `lpstat` has answered.
    printers: Option<Printers>,
    listing: Option<Receiver<Printers>>,
    printer: Option<String>,
    copies: u32,
    collate: bool,
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
impl Default for System {
    fn default() -> System {
        System {
            printers: None,
            listing: None,
            printer: None,
            copies: 1,
            collate: true,
        }
    }
}

impl PrintUi {
    /// Whether something is still on its way to a printer or a file.
    pub fn busy(&self) -> bool {
        !self.making.is_empty() || !self.sending.is_empty()
    }

    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.window.is_some()
    }
}

/// Which pages are printed.
#[derive(Clone, Copy, PartialEq, Default)]
enum Range {
    #[default]
    All,
    Selection,
    Typed,
}

struct Window {
    job: Arc<Job>,
    /// A PDF file is made, nothing is printed.
    file: bool,
    region: Paper,
    range: Range,
    ranges: String,
    /// The preview that is being made.
    making: Option<Making>,
    kept: Option<Kept>,
    /// What the preview was made, or is being made, of.
    order: Option<Order>,
    /// When something was last changed: the preview waits for the end of it.
    changed: f64,
    preview: Option<Preview>,
    page: usize,
    error: Option<String>,
}

/// The sheets as they will be printed.
struct Preview {
    bytes: Arc<Vec<u8>>,
    pages: usize,
    sheets: usize,
    cut: bool,
    doc: Option<Arc<Doc>>,
    drawing: Option<Receiver<Result<(Arc<Doc>, egui::ColorImage), String>>>,
    /// The sheet that is drawn, and the one that is shown.
    asked: Option<usize>,
    texture: Option<egui::TextureHandle>,
    seen: crate::textures::Seen,
}

impl Preview {
    fn new(made: Made, old: Option<Preview>) -> Preview {
        Preview {
            bytes: Arc::new(made.bytes),
            pages: made.pages,
            sheets: made.sheets,
            cut: made.cut,
            doc: None,
            drawing: None,
            asked: None,
            // (until the new one is drawn)
            texture: old.and_then(|p| p.texture),
            seen: Default::default(),
        }
    }

    /// Draws sheet `page` beside the window.
    fn poll(&mut self, ctx: &egui::Context, page: usize) -> Result<(), String> {
        if self.seen.lost() {
            self.asked = None;
        }
        if let Some(done) = self.drawing.as_ref().and_then(|d| d.try_recv().ok()) {
            self.drawing = None;
            let (doc, image) = done?;
            self.doc = Some(doc);
            let options = egui::TextureOptions::LINEAR;
            self.texture = Some(ctx.load_texture("print-preview", image, options));
        }
        if self.drawing.is_some() || self.asked == Some(page) {
            return Ok(());
        }
        self.asked = Some(page);
        let (send, receive) = channel();
        self.drawing = Some(receive);
        let (doc, bytes, ctx) = (self.doc.clone(), self.bytes.clone(), ctx.clone());
        let work = move || {
            let draw = || {
                let doc = match doc {
                    Some(doc) => doc,
                    None => Arc::new(Doc::open(bytes.to_vec())?),
                };
                let (w, h) = doc.sizes.get(page).copied().unwrap_or((1.0, 1.0));
                let scale = 1400.0 / w.max(h).max(1.0);
                let image = doc.page(page, scale).ok_or("The page cannot be shown.")?;
                Ok((doc, image))
            };
            let _ = send.send(draw());
            ctx.request_repaint();
        };
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(work);
        #[cfg(target_arch = "wasm32")]
        work();
        Ok(())
    }
}

/// File > Print...
pub fn print(app: &mut App, ctx: &egui::Context) {
    open(app, ctx, false);
}

/// File > Print to File (PDF)...
pub fn export_pdf(app: &mut App, ctx: &egui::Context) {
    open(app, ctx, true);
}

fn open(app: &mut App, ctx: &egui::Context, file: bool) {
    let job = Arc::new(crate::print_source::job(app));
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    {
        let (tx, rx) = channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(cups::printers());
            c.request_repaint();
        });
        app.print_ui.system.listing = Some(rx);
    }
    app.print_ui.window = Some(Window {
        job,
        file,
        region: default_paper(),
        range: Range::All,
        ranges: String::new(),
        making: None,
        kept: None,
        order: None,
        changed: f64::NEG_INFINITY,
        preview: None,
        page: 0,
        error: None,
    });
    ctx.request_repaint();
}

/// File > Print Now: the whole document on the default printer, as the
/// Print window was set the last time.
pub fn print_now(app: &mut App, ctx: &egui::Context) {
    let job = Arc::new(crate::print_source::job(app));
    let order = Order {
        setup: app.print_ui.setup.clone(),
        ranges: PageRanges::default(),
        selection: false,
        region: default_paper(),
        sheet: None,
        file: false,
        preview: false,
    };
    send_to_printer(app, ctx, job, order, None, false);
}

/// Prints `job`: on Windows with the system's Print dialog if `ask`.
fn send_to_printer(
    app: &mut App,
    ctx: &egui::Context,
    job: Arc<Job>,
    order: Order,
    kept: Option<&Kept>,
    ask: bool,
) {
    #[cfg(windows)]
    {
        // (the default printer may ask for the name of a file)
        if crate::outside::kept_in("print", &job.title) {
            return;
        }
        let size = order.setup.paper_size(order.region, false);
        let sheet = size.map(|s| order.setup.sheet(s));
        let printer = match crate::print_win::choose(&order.setup, sheet, ask) {
            Ok(Some(printer)) => printer,
            Ok(None) => return,
            Err(e) => return report(app, ctx, Err(e)),
        };
        let order = Order {
            sheet: Some(printer.sheet()),
            ..order
        };
        if crate::print_win::as_text(&job, &order.setup) {
            send(app, ctx, move || printer.text(&job, &order));
            return;
        }
        let making = Making::new(job, order, kept);
        app.print_ui.making.push((making, Then::Spool(printer)));
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ask;
        let making = Making::new(job, order, kept);
        app.print_ui.making.push((making, Then::Browser));
    }
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    {
        let system = &app.print_ui.system;
        let ticket = cups::Ticket {
            copies: if ask { system.copies.max(1) } else { 1 },
            collate: system.collate,
            duplex: order.setup.duplex,
            paper: match order.setup.paper {
                PaperChoice::Automatic => PaperChoice::Named(order.region),
                chosen => chosen,
            },
        };
        let printer = system.printer.clone().filter(|_| ask);
        let making = Making::new(job, order, kept);
        let then = Then::Printer(printer, ticket);
        app.print_ui.making.push((making, then));
    }
    go_on(app, ctx);
}

/// Asks for a file name and saves the PDF there.
fn save(
    app: &mut App,
    ctx: &egui::Context,
    job: Arc<Job>,
    order: Order,
    kept: Option<&Kept>,
) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    let then = {
        let mut dlg = rfd::FileDialog::new()
            .set_title("Print to File (PDF)")
            .set_file_name(pdf_name(&job.title))
            .add_filter("PDF document", &["pdf"]);
        let path = app.tab().doc.path.clone();
        let own = path.as_deref().and_then(|p| p.parent());
        let own = own.map(|p| p.to_path_buf());
        if let Some(dir) = own.or_else(|| crate::file_prefs::dialog_dir(app)) {
            dlg = dlg.set_directory(dir);
        }
        let Some(path) = dlg.save_file() else {
            return false;
        };
        Then::Save(path)
    };
    #[cfg(target_arch = "wasm32")]
    let then = Then::Download;
    let making = Making::new(job, order, kept);
    app.print_ui.making.push((making, then));
    go_on(app, ctx);
    true
}

/// Does `work` beside the window; [`go_on`] tells how it went.
#[cfg(not(target_arch = "wasm32"))]
fn send(app: &mut App, ctx: &egui::Context, work: impl FnOnce() -> Outcome + Send + 'static) {
    let (send, receive) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = send.send(work());
        ctx.request_repaint();
    });
    app.print_ui.sending.push(receive);
}

/// Goes on with what is being printed or saved.
fn go_on(app: &mut App, ctx: &egui::Context) {
    for (mut making, then) in std::mem::take(&mut app.print_ui.making) {
        let title = making.job.title.clone();
        let made = match making.poll(ctx) {
            None => {
                app.print_ui.making.push((making, then));
                continue;
            }
            Some(Ok(made)) => made,
            Some(Err(e)) => {
                report(app, ctx, Err(e));
                continue;
            }
        };
        match then {
            #[cfg(not(target_arch = "wasm32"))]
            Then::Save(path) => {
                let saved = nex_core::safe_write::write(&path, made.bytes);
                let open = saved.is_ok() && app.print_ui.setup.open_after;
                let note = saved
                    .map(|_| Some(crate::said!("Saved as {}", path.display())))
                    .map_err(|e| format!("{}: {e}", path.display()));
                report(app, ctx, note);
                if open {
                    app.open_path(&path);
                }
            }
            #[cfg(target_arch = "wasm32")]
            Then::Download => {
                let name = pdf_name(&title);
                crate::platform::download(&name, &made.bytes);
                report(app, ctx, Ok(Some(crate::said!("{name} downloaded"))));
            }
            #[cfg(target_arch = "wasm32")]
            Then::Browser => {
                let sent = crate::platform::print_pdf(&title, &made.bytes);
                let note = "Print: the browser's print dialog lists the printers";
                let sent = sent.map(|_| Some(note.into()));
                report(app, ctx, sent.map_err(|e| e.to_string()));
            }
            #[cfg(all(unix, not(target_arch = "wasm32")))]
            Then::Printer(printer, ticket) => send(app, ctx, move || {
                cups::submit(printer.as_deref(), &title, &made.bytes, &ticket).map(Some)
            }),
            #[cfg(windows)]
            Then::Spool(printer) => send(app, ctx, move || printer.sheets(&title, made.bytes)),
        }
    }
    use std::sync::mpsc::TryRecvError;
    for work in std::mem::take(&mut app.print_ui.sending) {
        match work.try_recv() {
            Ok(outcome) => report(app, ctx, outcome),
            Err(TryRecvError::Empty) => app.print_ui.sending.push(work),
            Err(TryRecvError::Disconnected) => {
                report(app, ctx, Err("The document could not be printed.".into()));
            }
        }
    }
}

/// Tells how printing went: a note when it worked, a message box when not.
fn report(app: &mut App, ctx: &egui::Context, result: Outcome) {
    match result {
        Ok(Some(note)) => app.notify(ctx, note),
        Ok(None) => {}
        Err(e) => app.dialogs.message("Print", e),
    }
}

/// Each frame: the Print window, and what is being printed.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if app.print_ui.busy() {
        go_on(app, ctx);
    }
    if app.print_ui.window.is_some() {
        window(app, ctx);
    }
}

/// What was clicked in the window.
#[derive(PartialEq)]
enum Action {
    Go,
    Close,
}

/// The names of the colour options, as Preferences > Print has them.
const COLOURS: [(ColourMode, &str, &str); 4] = [
    (
        ColourMode::NoBackground,
        "IDC_RADIO_NOBG",
        "Light theme, for paper",
    ),
    (ColourMode::BlackOnWhite, "IDC_RADIO_BW", "Black on white"),
    (ColourMode::Wysiwyg, "IDC_RADIO_WYSIWYG", "As on the screen"),
    (ColourMode::Invert, "IDC_RADIO_INVERT", "Inverted"),
];

const MARGINS: [(&str, &str); 4] = [
    ("Top", "IDC_EDIT_MT"),
    ("Left", "IDC_EDIT_ML"),
    ("Right", "IDC_EDIT_MR"),
    ("Bottom", "IDC_EDIT_MB"),
];

/// The width from which the preview is beside the options.
const WIDE: f32 = 660.0;

fn window(app: &mut App, ctx: &egui::Context) {
    let Some(mut w) = app.print_ui.window.take() else {
        return;
    };
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    app.print_ui.system.poll();
    let native = crate::os_window::native(ctx);
    let style = ctx.global_style();
    let frame = if native {
        egui::Frame::central_panel(&style)
            .fill(style.visuals.window_fill)
            .inner_margin(12)
    } else {
        egui::Frame::window(&style)
    };
    // in the main window it is never larger than that
    let screen = ctx.content_rect().size();
    let most = match native {
        true => egui::Vec2::INFINITY,
        false => (screen - egui::vec2(28.0, 64.0)).max(egui::vec2(200.0, 160.0)),
    };
    let size = egui::vec2(880.0, 640.0).min(most);
    let title = if w.file {
        "Print to File (PDF)"
    } else {
        "Print"
    };
    let mut spec = crate::os_window::Spec::new("print-dialog", title, size);
    spec.modal = true;
    spec.resizable = native;
    let mut open = true;
    let mut action = None;
    let mut again = false;
    let (_, shown) = crate::os_window::show(ctx, spec, &mut open, frame, |ui| {
        let size = match native {
            true => ui.available_size(),
            false => size,
        };
        ui.set_width(size.x);
        ui.set_height(size.y);
        let foot = 34.0;
        let inside = egui::vec2(size.x, size.y - foot - 8.0);
        let wide = size.x >= WIDE;
        ui.allocate_ui(inside, |ui| {
            ui.set_min_size(inside);
            if wide {
                ui.horizontal_top(|ui| {
                    let side = egui::vec2(330.0, inside.y);
                    ui.allocate_ui(side, |ui| {
                        ui.set_min_size(side);
                        ui.vertical(|ui| again |= options(app, &mut w, ui, side));
                    });
                    ui.separator();
                    let rest = egui::vec2(ui.available_width(), inside.y);
                    ui.allocate_ui(rest, |ui| {
                        ui.set_min_size(rest);
                        ui.vertical_centered(|ui| preview(&mut w, ui, rest));
                    });
                });
            } else {
                let above = egui::vec2(inside.x, (inside.y * 0.42).min(380.0));
                ui.vertical(|ui| {
                    ui.allocate_ui(above, |ui| {
                        ui.set_min_size(above);
                        ui.vertical_centered(|ui| preview(&mut w, ui, above));
                    });
                    ui.separator();
                    let below = egui::vec2(inside.x, inside.y - above.y - 14.0);
                    again |= options(app, &mut w, ui, below);
                });
            }
        });
        ui.add_space(4.0);
        ui.allocate_ui_with_layout(
            egui::vec2(size.x, foot),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                let button = |text: &str| egui::Button::new(text).min_size(egui::vec2(80.0, 24.0));
                if ui.add(button("Cancel")).clicked() {
                    action = Some(Action::Close);
                }
                let go = match (w.file, cfg!(windows)) {
                    (true, _) if crate::platform::IS_WEB => "Download",
                    (true, _) => "Save as PDF...",
                    (false, true) => "Print...",
                    (false, false) => "Print",
                };
                let fill = ui.visuals().selection.bg_fill;
                if ui.add(button(go).fill(fill)).clicked() {
                    action = Some(Action::Go);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if let Some(e) = &w.error {
                        let red = ui.visuals().error_fg_color;
                        ui.add(egui::Label::new(egui::RichText::new(e).color(red)).truncate())
                            .on_hover_text(e);
                    }
                });
            },
        );
        let popup = egui::Popup::is_any_open(ui.ctx());
        if !popup && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            action = action.take().or(Some(Action::Go));
        }
    });
    if again {
        // something of Preferences > Print, or of the document, is new
        w.job = Arc::new(crate::print_source::job(app));
        w.order = None;
    }
    keep_up(app, ctx, &mut w);
    if !open || shown.escape {
        action = Some(Action::Close);
    }
    match action {
        Some(Action::Close) => return,
        Some(Action::Go) => match w.order(&app.print_ui.setup, false) {
            Err(e) => w.error = Some(e),
            Ok(order) => {
                let (job, kept) = (w.job.clone(), w.kept.clone());
                if w.file {
                    if save(app, ctx, job, order, kept.as_ref()) {
                        return;
                    }
                } else {
                    send_to_printer(app, ctx, job, order, kept.as_ref(), true);
                    return;
                }
            }
        },
        None => {}
    }
    app.print_ui.window = Some(w);
}

impl Window {
    /// What is asked for now.
    fn order(&self, setup: &Setup, preview: bool) -> Result<Order, String> {
        let ranges = match self.range {
            Range::Typed => PageRanges::parse(&self.ranges)
                .ok_or("Type the pages as numbers and ranges, such as 1-3, 5")?,
            _ => PageRanges::default(),
        };
        Ok(Order {
            setup: setup.clone(),
            ranges,
            selection: self.range == Range::Selection && self.job.has_selection(setup),
            region: self.region,
            sheet: None,
            file: self.file,
            preview,
        })
    }
}

/// Makes the preview what the options say.
fn keep_up(app: &App, ctx: &egui::Context, w: &mut Window) {
    /// How long nothing changes before a new preview is made.
    const REST: f64 = 0.25;
    let now = ctx.input(|i| i.time);
    match w.order(&app.print_ui.setup, true) {
        Err(e) => w.error = Some(e),
        Ok(order) if w.order.as_ref() != Some(&order) => {
            // the first one at once
            let first = w.order.is_none();
            w.order = Some(order);
            w.changed = if first { f64::NEG_INFINITY } else { now };
            w.making = None;
            w.error = None;
        }
        Ok(order) => {
            let wait = w.changed + REST - now;
            if wait.is_finite() && wait > 0.0 {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
                return;
            }
            if w.changed.is_finite() || (w.making.is_none() && w.preview.is_none()) {
                if w.error.is_none() {
                    w.making = Some(Making::new(w.job.clone(), order, w.kept.as_ref()));
                }
                w.changed = f64::NEG_INFINITY;
            }
        }
    }
    if let Some(making) = &mut w.making {
        if let Some(made) = making.poll(ctx) {
            w.kept = making.kept();
            w.making = None;
            match made {
                Ok(made) => {
                    w.page = w.page.min(made.sheets.saturating_sub(1));
                    w.preview = Some(Preview::new(made, w.preview.take()));
                    w.error = None;
                }
                Err(e) => w.error = Some(e),
            }
        }
    }
    if let Some(p) = &mut w.preview {
        if let Err(e) = p.poll(ctx, w.page) {
            w.error = Some(e);
        }
    }
}

/// The preview, in a room of `size`.
fn preview(w: &mut Window, ui: &mut egui::Ui, size: egui::Vec2) {
    let bar = 28.0;
    let room = egui::vec2(size.x, (size.y - bar).max(40.0));
    let (rect, _) = ui.allocate_exact_size(room, egui::Sense::hover());
    let ground = ui
        .visuals()
        .extreme_bg_color
        .lerp_to_gamma(egui::Color32::GRAY, 0.35);
    ui.painter().rect_filled(rect, 4.0, ground);
    let texture = w.preview.as_ref().and_then(|p| p.texture.as_ref());
    if let Some(t) = texture {
        let own = t.resolution_vec2();
        let scale = ((room - egui::Vec2::splat(20.0)) / own)
            .min_elem()
            .max(0.01);
        let sheet = egui::Rect::from_center_size(rect.center(), own * scale);
        let shade = egui::Shadow {
            offset: [0, 2],
            blur: 8,
            spread: 0,
            color: egui::Color32::from_black_alpha(90),
        };
        ui.painter().add(shade.as_shape(sheet, 0.0));
        let all = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter().image(t.id(), sheet, all, egui::Color32::WHITE);
    }
    let busy = w.making.is_some() || w.changed.is_finite();
    if w.error.is_none() && (busy || texture.is_none()) {
        let at = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(28.0));
        egui::Spinner::new().paint_at(ui, at);
    }
    let sheets = w.preview.as_ref().map_or(0, |p| p.sheets);
    ui.allocate_ui_with_layout(
        egui::vec2(size.x, bar),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            let Some(p) = &w.preview else {
                return;
            };
            ui.add_enabled_ui(w.page > 0, |ui| {
                if ui.button("◀").on_hover_text("Previous sheet").clicked() {
                    w.page -= 1;
                }
            });
            let mut shown = w.page + 1;
            let field = egui::DragValue::new(&mut shown).range(1..=sheets.max(1));
            if ui.add(field).on_hover_text("Sheet").changed() {
                w.page = shown.max(1) - 1;
            }
            ui.add_enabled_ui(w.page + 1 < sheets, |ui| {
                if ui.button("▶").on_hover_text("Next sheet").clicked() {
                    w.page += 1;
                }
            });
            let many = |n: usize, what: &str| match (n, what) {
                (1, "page") => crate::said!("{n} page"),
                (_, "page") => crate::said!("{n} pages"),
                (1, _) => crate::said!("{n} sheet"),
                _ => crate::said!("{n} sheets"),
            };
            let said = match (p.cut, p.pages == p.sheets) {
                (true, _) => crate::said!("The first {}", many(p.pages, "page")),
                (false, true) => crate::said!("of {}", many(p.pages, "page")),
                (false, false) => {
                    let sheets = many(p.sheets, "sheet");
                    crate::said!("of {sheets}, {}", many(p.pages, "page"))
                }
            };
            ui.add(egui::Label::new(said).truncate());
        },
    );
    w.page = w.page.min(sheets.saturating_sub(1));
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(egui::RichText::new(text).strong());
    ui.add_space(2.0);
}

/// A list of choices with its name before it.
fn choice<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    name: &str,
    value: &mut T,
    choices: &[(T, &str)],
) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        let label = ui.label(name);
        let shown = choices.iter().find(|(c, _)| c == value);
        egui::ComboBox::from_id_salt(name)
            .width(150.0)
            .selected_text(shown.map_or("", |(_, n)| n))
            .show_ui(ui, |ui| {
                for (c, n) in choices {
                    changed |= ui.selectable_value(value, *c, *n).changed();
                }
            })
            .response
            .labelled_by(label.id);
    });
    changed
}

/// What can be chosen, in a room of `size`. True when the document has to be
/// read again.
fn options(app: &mut App, w: &mut Window, ui: &mut egui::Ui, size: egui::Vec2) -> bool {
    egui::ScrollArea::vertical()
        .id_salt("print-options")
        .max_height(size.y)
        .min_scrolled_height(size.y)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width() - 8.0);
            let mut s = std::mem::take(&mut app.print_ui.setup);
            let again = choices(app, w, &mut s, ui);
            app.print_ui.setup = s;
            again
        })
        .inner
}

fn choices(app: &mut App, w: &mut Window, s: &mut Setup, ui: &mut egui::Ui) -> bool {
    let mut again = false;
    let job = w.job.clone();
    // ----- where to -----
    ui.horizontal_wrapped(|ui| {
        ui.label("To:");
        ui.radio_value(&mut w.file, false, "Printer");
        ui.radio_value(&mut w.file, true, "PDF file");
    });
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    if !w.file {
        app.print_ui.system.show(ui, s);
    }
    #[cfg(any(windows, target_arch = "wasm32"))]
    if !w.file {
        ui.weak(match cfg!(windows) {
            true => "Windows asks for the printer and the copies next.",
            false => "The browser asks for the printer and the copies next.",
        });
    }

    // ----- what -----
    let form = job.form.as_ref();
    let switch = match form {
        Some(Form::Markdown { .. }) => Some((
            &mut s.markdown,
            "Print the Markdown preview",
            "Headings, lists, tables, pictures and diagrams as the preview shows them. \
             Unchecked, the Markdown source is printed.",
        )),
        Some(Form::Web(_)) => Some((
            &mut s.web,
            "Print the page, not its source",
            "The text of the page with its headings, tables and pictures",
        )),
        Some(Form::Table(..)) => Some((
            &mut s.tables,
            "Print as a table",
            "Unchecked, the text of the file is printed.",
        )),
        Some(Form::Notebook(..)) => Some((
            &mut s.notebooks,
            "Print the notebook with its results",
            "Unchecked, the code of the cells is printed.",
        )),
        _ => None,
    };
    if let Some((on, text, tip)) = switch {
        heading(ui, "Document");
        ui.checkbox(on, text).on_hover_text(tip);
    } else if job.hex {
        ui.weak("This file is no text: its bytes are printed.");
    }
    if job.formatted(s) {
        let fonts = [
            (TextFont::Sans, "Sans serif"),
            (TextFont::Serif, "Serif"),
            (TextFont::Editor, "The editor's font"),
        ];
        choice(ui, "Font:", &mut s.text_font, &fonts);
        if !matches!(form, Some(Form::Table(..))) {
            ui.checkbox(&mut s.contents, "Table of contents first");
            ui.checkbox(
                &mut s.break_at_headings,
                "Start a page at each main heading",
            );
            ui.checkbox(&mut s.addresses, "Show the addresses of links");
            ui.checkbox(&mut s.pictures, "Print pictures");
        }
    }

    // ----- which pages -----
    heading(ui, "Pages");
    ui.horizontal_wrapped(|ui| {
        ui.radio_value(&mut w.range, Range::All, "All");
        ui.add_enabled_ui(job.has_selection(s), |ui| {
            ui.radio_value(&mut w.range, Range::Selection, "Selection");
        });
        ui.radio_value(&mut w.range, Range::Typed, "Pages:");
        let field = egui::TextEdit::singleline(&mut w.ranges)
            .hint_text("e.g. 1-3, 5")
            .desired_width(90.0);
        if ui.add(field).changed() {
            w.range = Range::Typed;
        }
    });
    if w.range == Range::Selection && !job.has_selection(s) {
        w.range = Range::All;
    }
    let parities = [
        (Parity::All, "Odd and even pages"),
        (Parity::Odd, "Odd pages only"),
        (Parity::Even, "Even pages only"),
    ];
    choice(ui, "Print:", &mut s.parity, &parities);
    ui.add_enabled(
        !s.booklet,
        egui::Checkbox::new(&mut s.reverse, "Last page first"),
    );

    // ----- the paper -----
    heading(ui, "Paper");
    let own = w.file && job.own_size(s);
    paper(ui, s, own, w.region);
    let mut each = s.per_sheet;
    let names = PER_SHEET.map(|n| (n, n.to_string()));
    let names: Vec<(u32, &str)> = names.iter().map(|(n, t)| (*n, t.as_str())).collect();
    ui.add_enabled_ui(!s.booklet, |ui| {
        choice(ui, "Pages on a sheet:", &mut each, &names);
    });
    s.per_sheet = each;
    ui.checkbox(&mut s.booklet, "Booklet").on_hover_text(
        "Two pages on each side in the order of a booklet: \
         print on both sides, flip on the short edge, and fold.",
    );
    if s.each_sheet() > 1 {
        ui.checkbox(&mut s.frames, "Draw a line around each page");
    }

    // ----- how it looks -----
    heading(ui, "Look");
    let text = !job.own_size(s);
    if text && !job.hex {
        let page = app.dialogs.preference_page_mut("Print");
        let known = page.radio("IDC_RADIO_WYSIWYG");
        let mut now = known.as_str();
        let names = COLOURS.map(|(_, id, name)| (id, name));
        // (formatted text is always printed for paper)
        let formatted = job.formatted(s);
        let names = if formatted { &names[..2] } else { &names[..] };
        if formatted && now != "IDC_RADIO_BW" {
            now = "IDC_RADIO_NOBG";
        }
        if choice(ui, "Colours:", &mut now, names) {
            let now = now.to_string();
            page.texts.insert("radio:IDC_RADIO_WYSIWYG".into(), now);
            again = true;
        }
        if !formatted {
            let mut on = page.checked("IDC_CHECK_PRINTLINENUM");
            if ui.checkbox(&mut on, "Line numbers").changed() {
                page.set_checked("IDC_CHECK_PRINTLINENUM", on);
                again = true;
            }
        }
    }
    ui.checkbox(&mut s.grey, "Greyscale");
    if job.own_size(s) {
        let fits = [
            (Fit::Shrink, "Shrink to the paper"),
            (Fit::Fit, "Fill the paper"),
            (Fit::Actual, "Actual size"),
        ];
        let sheet = s.paper_size(w.region, own).is_some();
        ui.add_enabled_ui(sheet && s.each_sheet() == 1, |ui| {
            choice(ui, "Size:", &mut s.fit, &fits);
        });
        if sheet {
            ui.checkbox(&mut s.turn, "Turn pages that fit better so");
        }
        if job.is_pdf() {
            ui.checkbox(&mut s.notes, "Print comments and form fields");
        }
    } else {
        ui.checkbox(&mut s.margins_text, "Header and footer")
            .on_hover_text("As Preferences > Print has them");
    }
    ui.checkbox(&mut s.page_numbers, "Page numbers");
    ui.horizontal_wrapped(|ui| {
        ui.label("Scale:");
        let scale = egui::DragValue::new(&mut s.scale)
            .range(25..=400)
            .suffix(" %");
        ui.add(scale);
        if s.scale != 100 && ui.small_button("100 %").clicked() {
            s.scale = 100;
        }
    });
    ui.horizontal_wrapped(|ui| {
        let label = ui.label("Watermark:");
        let field = egui::TextEdit::singleline(&mut s.watermark)
            .hint_text("e.g. Draft")
            .char_limit(60)
            .desired_width(130.0);
        ui.add(field).labelled_by(label.id);
    });
    let page = app.dialogs.preference_page_mut("Print");
    ui.horizontal_wrapped(|ui| {
        ui.label("Margins (mm):");
        for (name, id) in MARGINS {
            let mut mm: f32 = page.text(id).trim().parse().unwrap_or(0.0);
            let field = egui::DragValue::new(&mut mm).range(0.0..=100.0).speed(0.2);
            if ui.add(field.max_decimals(1)).on_hover_text(name).changed() {
                page.set_text(id, mm.to_string());
                again = true;
            }
        }
    });

    // ----- the file -----
    if w.file {
        heading(ui, "PDF");
        if !job.is_pdf() {
            if job.formatted(s) {
                ui.checkbox(&mut s.bookmarks, "Bookmarks from the headings");
                ui.checkbox(&mut s.links, "Links can be clicked");
            }
            choice(ui, "Version:", &mut s.standard, &Standard::ALL);
            ui.checkbox(&mut s.compress, "Compress");
        }
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Author:");
            let field = egui::TextEdit::singleline(&mut s.author)
                .char_limit(200)
                .desired_width(150.0);
            ui.add(field).labelled_by(label.id);
        });
        if !crate::platform::IS_WEB {
            ui.checkbox(&mut s.open_after, "Open the PDF when it is saved");
        }
    }
    ui.add_space(10.0);
    if ui.button("Restore defaults").clicked() {
        *s = Setup::default();
    }
    ui.add_space(6.0);
    again
}

/// The size of the paper, and which way it lies.
fn paper(ui: &mut egui::Ui, s: &mut Setup, own: bool, region: Paper) {
    let automatic = match own {
        true => "The size of the pages".to_string(),
        false => crate::said!("Automatic ({})", region.name()),
    };
    let name = |p: &PaperChoice| match p {
        PaperChoice::Automatic => automatic.clone(),
        PaperChoice::Named(p) => p.name().to_string(),
        PaperChoice::Custom(..) => crate::native_lang::ui("Custom").into_owned(),
    };
    ui.horizontal_wrapped(|ui| {
        let label = ui.label("Size:");
        egui::ComboBox::from_id_salt("print-paper")
            .width(150.0)
            .selected_text(name(&s.paper))
            .show_ui(ui, |ui| {
                let named = Paper::ALL.map(PaperChoice::Named);
                for p in [PaperChoice::Automatic].into_iter().chain(named) {
                    ui.selectable_value(&mut s.paper, p, name(&p));
                }
                let is = matches!(s.paper, PaperChoice::Custom(..));
                if ui.selectable_label(is, "Custom").clicked() && !is {
                    let (w, h) = region.points();
                    let mm = |v: f32| (v / crate::print::MM).round();
                    s.paper = custom(mm(w), mm(h));
                }
            })
            .response
            .labelled_by(label.id);
    });
    if let PaperChoice::Custom(mut w, mut h) = s.paper {
        ui.horizontal_wrapped(|ui| {
            let field = |v| egui::DragValue::new(v).range(20.0..=5000.0).max_decimals(1);
            let wide = ui.add(field(&mut w)).on_hover_text("Width");
            ui.label("x");
            let high = ui.add(field(&mut h)).on_hover_text("Height");
            ui.label("mm");
            if wide.changed() || high.changed() {
                s.paper = custom(w, h);
            }
        });
    }
    ui.horizontal_wrapped(|ui| {
        ui.radio_value(&mut s.landscape, false, "Portrait");
        ui.radio_value(&mut s.landscape, true, "Landscape");
    });
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
impl System {
    /// Takes what `lpstat` said.
    fn poll(&mut self) {
        let Some(p) = self.listing.as_ref().and_then(|l| l.try_recv().ok()) else {
            return;
        };
        let known = |n: &String| p.list.iter().any(|(x, _)| x == n);
        if !self.printer.as_ref().is_some_and(known) {
            let first = || p.list.first().map(|(n, _)| n.clone());
            self.printer = p.default.clone().or_else(first);
        }
        self.printers = Some(p);
        self.listing = None;
    }

    fn show(&mut self, ui: &mut egui::Ui, s: &mut Setup) {
        match &self.printers {
            None => {
                ui.weak("Looking for printers…");
            }
            Some(p) if p.list.is_empty() => {
                let none = crate::native_lang::ui("No printers found").into_owned();
                ui.weak(p.problem.clone().unwrap_or(none));
            }
            Some(p) => {
                egui::ComboBox::from_id_salt("print-printer")
                    .width(ui.available_width().min(260.0))
                    .selected_text(self.printer.clone().unwrap_or_default())
                    .show_ui(ui, |ui| {
                        for (name, state) in &p.list {
                            let mut text = name.clone();
                            if p.default.as_deref() == Some(name) {
                                text.push_str("  ");
                                text.push_str(&crate::native_lang::ui("(default)"));
                            }
                            if !state.is_empty() {
                                text.push_str(&format!(" · {state}"));
                            }
                            ui.selectable_value(&mut self.printer, Some(name.clone()), text);
                        }
                    });
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Copies:");
            ui.add(egui::DragValue::new(&mut self.copies).range(1..=999));
            if self.copies > 1 {
                ui.checkbox(&mut self.collate, "Collate");
            }
        });
        let sides = [
            (Duplex::Printer, "As the printer is set"),
            (Duplex::Off, "One side"),
            (Duplex::Long, "Both, flip on the long edge"),
            (Duplex::Short, "Both, flip on the short edge"),
        ];
        choice(ui, "Sides:", &mut s.duplex, &sides);
    }
}

/// The printers of macOS and Linux: CUPS, through `lpstat` and `lp`.
#[cfg(all(unix, not(target_arch = "wasm32")))]
pub mod cups {
    use super::Printers;
    use crate::print_setup::{Duplex, PaperChoice};
    use std::process::Command;

    fn run(args: &[&str]) -> Option<String> {
        let out = Command::new("lpstat").args(args).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// The printers `lpstat` lists, with their state, and the default.
    pub fn printers() -> Printers {
        let Some(states) = run(&["-p"]) else {
            return Printers {
                problem: Some("No printing system (CUPS) found: only PDF files can be made".into()),
                ..Default::default()
            };
        };
        let mut p = parse_states(&states);
        if let Some(names) = run(&["-e"]) {
            for name in names.lines().map(str::trim).filter(|n| !n.is_empty()) {
                if !p.list.iter().any(|(n, _)| n == name) {
                    p.list.push((name.to_string(), String::new()));
                }
            }
        }
        p.default = run(&["-d"]).and_then(|d| parse_default(&d));
        p
    }

    /// `lpstat -p`: "printer NAME is idle.  enabled since ...",
    /// "printer NAME disabled since ...", "printer NAME now printing ...".
    pub fn parse_states(text: &str) -> Printers {
        let mut p = Printers::default();
        for line in text.lines() {
            let Some(rest) = line.strip_prefix("printer ") else {
                continue;
            };
            let mut words = rest.split_whitespace();
            let Some(name) = words.next() else {
                continue;
            };
            let state = if rest.contains("disabled") {
                "disabled"
            } else if rest.contains("printing") {
                "printing"
            } else {
                "idle"
            };
            p.list.push((name.to_string(), state.to_string()));
        }
        p
    }

    /// `lpstat -d`: "system default destination: NAME".
    pub fn parse_default(text: &str) -> Option<String> {
        text.lines()
            .find_map(|l| l.split_once("destination:"))
            .map(|(_, n)| n.trim().to_string())
            .filter(|n| !n.is_empty())
    }

    /// What the printer is told besides the pages.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct Ticket {
        pub copies: u32,
        pub collate: bool,
        pub duplex: Duplex,
        pub paper: PaperChoice,
    }

    impl Ticket {
        /// The arguments of `lp`.
        pub fn arguments(&self) -> Vec<String> {
            let mut out = vec!["-n".to_string(), self.copies.max(1).to_string()];
            let mut option = |o: String| out.extend(["-o".to_string(), o]);
            match self.paper {
                PaperChoice::Named(p) => option(format!("media={}", p.name())),
                PaperChoice::Custom(w, h) => option(format!("media=Custom.{w}x{h}mm")),
                PaperChoice::Automatic => {}
            }
            match self.duplex {
                Duplex::Printer => {}
                Duplex::Off => option("sides=one-sided".into()),
                Duplex::Long => option("sides=two-sided-long-edge".into()),
                Duplex::Short => option("sides=two-sided-short-edge".into()),
            }
            if self.copies > 1 {
                option(format!("collate={}", self.collate));
            }
            out
        }
    }

    /// Prints the PDF `bytes` on `printer` (None: the default one).
    /// Returns what to tell the user.
    pub fn submit(
        printer: Option<&str>,
        title: &str,
        bytes: &[u8],
        ticket: &Ticket,
    ) -> Result<String, String> {
        // (two documents can be on their way at once)
        static SENT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = SENT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("notepadex-print-{}-{n}.pdf", std::process::id());
        let path = std::env::temp_dir().join(name);
        nex_core::safe_write::write(&path, bytes)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut cmd = Command::new("lp");
        if let Some(p) = printer {
            cmd.args(["-d", p]);
        }
        cmd.args(["-t", title]).args(ticket.arguments());
        cmd.arg(&path);
        let out = cmd.output();
        let _ = std::fs::remove_file(&path);
        let out =
            out.map_err(|e| format!("The printing system (CUPS) could not be reached: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() {
                "The printer did not take the document".into()
            } else {
                err
            });
        }
        let to = printer.map_or(
            crate::native_lang::ui("the default printer").into_owned(),
            str::to_string,
        );
        Ok(crate::said!("Sent \"{title}\" to {to}"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn tells_lp_what_was_chosen() {
            let mut t = Ticket {
                copies: 2,
                collate: true,
                duplex: Duplex::Short,
                paper: PaperChoice::Named(crate::print::Paper::A5),
            };
            let said = "-n 2 -o media=A5 -o sides=two-sided-short-edge -o collate=true";
            assert_eq!(t.arguments().join(" "), said);
            t = Ticket::default();
            t.paper = PaperChoice::Custom(100.0, 150.5);
            assert_eq!(t.arguments().join(" "), "-n 1 -o media=Custom.100x150.5mm");
        }

        #[test]
        fn reads_lpstat() {
            let p = parse_states(
                "printer Office_Laser is idle.  enabled since Mon 01 Dec 2026\n\
                 printer PDF disabled since Tue 02 Dec 2026 -\n\
                 \treason unknown\n\
                 printer Home now printing Home-12.  enabled since Wed\n",
            );
            assert_eq!(
                p.list,
                vec![
                    ("Office_Laser".to_string(), "idle".to_string()),
                    ("PDF".to_string(), "disabled".to_string()),
                    ("Home".to_string(), "printing".to_string()),
                ]
            );
            assert_eq!(
                parse_default("system default destination: Office_Laser\n"),
                Some("Office_Laser".into())
            );
            assert_eq!(parse_default("no system default destination\n"), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_names() {
        assert_eq!(pdf_name("notes.txt"), "notes.pdf");
        assert_eq!(pdf_name("new 1"), "new 1.pdf");
        assert_eq!(pdf_name(""), "document.pdf");
    }
}
