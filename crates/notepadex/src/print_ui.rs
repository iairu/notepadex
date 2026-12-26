//! File > Print..., Print Now and Export to PDF.
//!
//! - Windows: Print... shows the system's Print dialog (printer, Properties,
//!   page range, selection, copies), as Notepad++ does with `PrintDlg`, and
//!   the pages are drawn on the printer's device context (`print_win`).
//!   Print Now prints on the default printer without asking.
//! - macOS and Linux: Print... shows NotepadEX's Print dialog with the
//!   printers of the system (CUPS), the pages, copies, paper and
//!   orientation; the pages go to the printer as a PDF through `lp`. Print
//!   Now sends them to the default printer.
//! - Web app: the PDF opens in the browser's print dialog, which lists the
//!   printers of the device.
//!
//! Export to PDF (beyond Notepad++) saves the pages as a PDF file with the
//! fonts embedded; in the web app the file is downloaded.

// The Print dialog of macOS and Linux uses the paper sizes and page
// ranges; Windows and the web app leave them to the system's dialog.
#![cfg_attr(not(all(unix, not(target_arch = "wasm32"))), allow(dead_code))]

use crate::app::App;
use crate::print::{ColourMode, Font, Line, Options, PageRanges, Paper, Run, Sheet};
use crate::print_pdf::{FontChoice, FontFile};

/// File > Export to PDF...
pub const CMD_EXPORT_PDF: i32 = 904_700;
pub const EXPORT_PDF_TITLE: &str = "Export to PDF...";

pub fn handles(id: i32) -> bool {
    id == CMD_EXPORT_PDF
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [("File: Export to PDF", CMD_EXPORT_PDF)]
        .into_iter()
        .map(|(l, id)| (l.to_string(), id))
}

/// What is printed: the document's lines and how.
#[derive(Clone)]
pub struct Job {
    /// The document's name, the title of the printed document.
    pub title: String,
    pub lines: Vec<Line>,
    /// The lines of the selection, when there is one.
    pub selection: Option<Vec<Line>>,
    pub options: Options,
    /// The editor's font as it is loaded (regular, bold), and its name.
    pub editor_faces: Option<(FontFile, FontFile)>,
    pub editor_font: String,
    /// A drawing (SVG) printed instead of the lines: a UMLet diagram.
    pub drawing: Option<String>,
}

/// The lines `first..=last` of the active document with their colours;
/// with `cut` the first and last are cut to the columns given.
fn coloured(app: &mut App, first: usize, last: usize, cut: Option<(usize, usize)>) -> Vec<Line> {
    let index = app.active.min(app.tabs.len() - 1);
    let language = crate::lsp::language_of(app, index);
    let fg = app.settings.colors.fg;
    let style = app.settings.font_style;
    let theme = app.extensions.store.theme();
    let tab = &app.tabs[index];
    let n = tab.doc.len_lines();
    let last = last.min(n.saturating_sub(1));
    let runs = if let Some(name) = language.name.strip_prefix("udl:") {
        app.udl.lines(tab.id, name, &tab.doc, first, last + 1)
    } else {
        app.syntax.wait(language, &tab.doc);
        app.syntax
            .lines(tab.id, language, &tab.doc, theme, first, last + 1, &|_| {
                0..usize::MAX
            })
    };
    let plain = style.plain(fg);
    let run = |text: String, p: crate::syntax::Paint| Run {
        text,
        colour: p.color,
        bold: p.bold,
        italic: p.italic,
        underline: p.underline,
    };
    (first..=last)
        .map(|l| {
            let chars: Vec<char> = tab
                .doc
                .line_text(l)
                .trim_end_matches(['\r', '\n'])
                .chars()
                .collect();
            let (from, to) = match cut {
                Some((a, b)) => (
                    if l == first { a.min(chars.len()) } else { 0 },
                    if l == last {
                        b.min(chars.len())
                    } else {
                        chars.len()
                    },
                ),
                None => (0, chars.len()),
            };
            let mut out = Vec::new();
            let mut at = from;
            for r in runs.get(l - first).cloned().unwrap_or_default() {
                let (a, b) = (r.start.clamp(from, to), r.end.clamp(from, to));
                if a > at {
                    out.push(run(chars[at..a].iter().collect(), plain));
                }
                if b > a.max(at) {
                    out.push(run(
                        chars[a.max(at)..b].iter().collect(),
                        style.apply(r.paint),
                    ));
                }
                at = at.max(b);
            }
            if at < to {
                out.push(run(chars[at..to].iter().collect(), plain));
            }
            Line {
                number: l + 1,
                runs: out,
            }
        })
        .collect()
}

/// The print job of the active document, as Preferences > Print sets it.
pub fn job(app: &mut App) -> Job {
    let p = app.dialogs.preference_page("Print").clone();
    let num = |id: &str| p.text(id).trim().parse::<f32>().unwrap_or(0.0).max(0.0);
    let colours = match p.radio("IDC_RADIO_WYSIWYG").as_str() {
        "IDC_RADIO_INVERT" => ColourMode::Invert,
        "IDC_RADIO_BW" => ColourMode::BlackOnWhite,
        "IDC_RADIO_NOBG" => ColourMode::NoBackground,
        _ => ColourMode::Wysiwyg,
    };
    let n = app.tab().doc.len_lines();
    let lines = coloured(app, 0, n.saturating_sub(1), None);
    let sel = app.tab().doc.sel;
    let selection = (!sel.is_empty()).then(|| {
        let doc = &app.tab().doc;
        let (a, b) = (sel.start(), sel.end());
        let (la, lb) = (doc.line_of(a), doc.line_of(b));
        let cut = (a - doc.line_start(la), b - doc.line_start(lb));
        coloured(app, la, lb, Some(cut))
    });
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    let (full, name) = (tab.full_name(), tab.name());
    let dir = tab
        .doc
        .path
        .as_ref()
        .and_then(|p| p.parent())
        .map(|d| d.display().to_string())
        .unwrap_or_default();
    let short = crate::commands::date_time(false);
    let long = crate::commands::date_time(true);
    let (time, short_date) = short.split_once(' ').unwrap_or((&short, ""));
    let long_date = long.split_once(' ').map_or("", |(_, d)| d);
    let vars = crate::print::Vars {
        full_path: &full,
        name: &name,
        dir: &dir,
        short_date,
        long_date,
        time,
    };
    let part = |id: &str| crate::print::expand(p.text(id).trim(), &vars);
    let font = |name: &str, size: &str, bold: &str, italic: &str| Font {
        name: p
            .items
            .get(name)
            .and_then(|i| i.get(crate::prefs::choice(&p, name)))
            .cloned()
            .unwrap_or_default(),
        size: p
            .items
            .get(size)
            .and_then(|i| i.get(crate::prefs::choice(&p, size)))
            .and_then(|s| s.parse().ok())
            .unwrap_or(0.0),
        bold: p.checked(bold),
        italic: p.checked(italic),
    };
    let spec = crate::font_prefs::read(app).spec(app.syntax.editor_font());
    let options = Options {
        line_numbers: p.checked("IDC_CHECK_PRINTLINENUM"),
        margins_mm: [
            num("IDC_EDIT_MT"),
            num("IDC_EDIT_ML"),
            num("IDC_EDIT_MR"),
            num("IDC_EDIT_MB"),
        ],
        header: [
            part("IDC_EDIT_HLEFT"),
            part("IDC_EDIT_HMIDDLE"),
            part("IDC_EDIT_HRIGHT"),
        ],
        footer: [
            part("IDC_EDIT_FLEFT"),
            part("IDC_EDIT_FMIDDLE"),
            part("IDC_EDIT_FRIGHT"),
        ],
        header_font: font(
            "IDC_COMBO_HFONTNAME",
            "IDC_COMBO_HFONTSIZE",
            "IDC_CHECK_HBOLD",
            "IDC_CHECK_HITALIC",
        ),
        footer_font: font(
            "IDC_COMBO_FFONTNAME",
            "IDC_COMBO_FFONTSIZE",
            "IDC_CHECK_FBOLD",
            "IDC_CHECK_FITALIC",
        ),
        body_font: Font {
            name: spec.name.clone(),
            size: spec.points.unwrap_or(10.0),
            bold: false,
            italic: false,
        },
        tab_width: crate::lang_prefs::active_tab_width(app),
        colours,
        bg: app.settings.colors.bg,
        formfeed_breaks: p.checked("IDC_CHECK_PRINTFORMFEED"),
    };
    let editor_faces = app
        .editor_font
        .faces()
        .filter(|_| app.editor_font.ready() && !spec.name.is_empty())
        .map(|f| {
            let mut bold = FontFile::from_egui(&f.bold);
            bold.bold = !std::sync::Arc::ptr_eq(&f.bold, &f.regular);
            (FontFile::from_egui(&f.regular), bold)
        });
    Job {
        title: name,
        lines,
        selection,
        options,
        editor_faces,
        editor_font: spec.name,
        drawing: crate::umlet::drawing(app).or_else(|| crate::diagram::drawing(app)),
    }
}

/// The fonts of the PDF of `job`.
fn font_choice(job: &Job) -> (FontChoice, Box<dyn crate::print_pdf::Fallback + Send>) {
    let builtin = FontFile::builtin();
    let o = &job.options;
    let (hf, ff) = (o.header_font(), o.footer_font());
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut sys = crate::print_pdf::system::System::new();
        let (body, body_bold) = match &job.editor_faces {
            Some((r, b)) => (vec![r.clone()], Some(b.clone())),
            None if !job.editor_font.is_empty() => (
                sys.family(&job.editor_font, false, false)
                    .into_iter()
                    .collect(),
                sys.family(&job.editor_font, true, false),
            ),
            None => (Vec::new(), None),
        };
        let sans = [
            "Arial",
            "Helvetica",
            "Liberation Sans",
            "Arimo",
            "DejaVu Sans",
        ];
        let mut header = sys.first(&[&hf.name], hf.bold, hf.italic);
        if header.is_empty() {
            header = sys.first(&sans, hf.bold, hf.italic);
        }
        let mut footer = sys.first(&[&ff.name], ff.bold, ff.italic);
        if footer.is_empty() {
            footer = sys.first(&sans, ff.bold, ff.italic);
        }
        let mut body = body;
        body.push(builtin[0].clone());
        header.push(builtin[1].clone());
        footer.push(builtin[1].clone());
        (
            FontChoice {
                body,
                body_bold,
                header,
                footer,
                fallbacks: builtin,
                body_size: o.body_font().size,
                header_size: hf.size,
                footer_size: ff.size,
                header_style: (hf.bold, hf.italic),
                footer_style: (ff.bold, ff.italic),
            },
            Box::new(sys),
        )
    }
    #[cfg(target_arch = "wasm32")]
    {
        let (body, body_bold) = match &job.editor_faces {
            Some((r, b)) => (vec![r.clone(), builtin[0].clone()], Some(b.clone())),
            None => (vec![builtin[0].clone()], None),
        };
        (
            FontChoice {
                body,
                body_bold,
                header: vec![builtin[1].clone()],
                footer: vec![builtin[1].clone()],
                fallbacks: builtin,
                body_size: o.body_font().size,
                header_size: hf.size,
                footer_size: ff.size,
                header_style: (hf.bold, hf.italic),
                footer_style: (ff.bold, ff.italic),
            },
            Box::new(crate::print_pdf::NoFallback),
        )
    }
}

/// The PDF of `job` on `sheet`: the selection only with `selection`, the
/// pages of `ranges`.
pub fn pdf(
    job: &Job,
    sheet: &Sheet,
    ranges: &PageRanges,
    selection: bool,
) -> Result<Vec<u8>, String> {
    if let Some(svg) = &job.drawing {
        return crate::umlet::pdf(svg, &job.title, Some(sheet));
    }
    let (choice, fallback) = font_choice(job);
    let mut fonts =
        crate::print_pdf::Fonts::new(choice, fallback).ok_or("no font could be loaded")?;
    let lines = match (&job.selection, selection) {
        (Some(s), true) => s,
        _ => &job.lines,
    };
    let pages = crate::print::layout(lines, &job.options, sheet, ranges, &mut fonts);
    crate::print_pdf::write(&job.title, sheet.size, &pages, &mut fonts)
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

/// The Print dialog of macOS and Linux, and the printers it lists.
#[derive(Default)]
pub struct PrintUi {
    pub open: bool,
    /// The job the dialog prints, taken when it opened.
    job: Option<Job>,
    /// The printers, once `lpstat` has answered.
    printers: Option<Printers>,
    #[cfg(not(target_arch = "wasm32"))]
    listing: Option<std::sync::mpsc::Receiver<Printers>>,
    /// The chosen printer; None: Save as PDF.
    printer: Option<String>,
    /// Pages: 0 all, 1 selection, 2 the ranges typed.
    range: u8,
    ranges: String,
    copies: u32,
    collate: bool,
    paper: Option<Paper>,
    landscape: bool,
    error: Option<String>,
}

/// The printers of the system and the default one.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Printers {
    /// Name and state ("idle", "printing", "disabled").
    pub list: Vec<(String, String)>,
    pub default: Option<String>,
    /// Why there are none (no CUPS).
    pub problem: Option<String>,
}

/// File > Print...
pub fn print(app: &mut App, ctx: &egui::Context) {
    #[cfg(windows)]
    {
        let job = job(app);
        report(app, ctx, crate::print_win::print(&job, true));
    }
    #[cfg(target_arch = "wasm32")]
    {
        print_now(app, ctx);
    }
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    {
        let job = job(app);
        let ui = &mut app.print_ui;
        ui.range = 0;
        ui.copies = ui.copies.max(1);
        ui.error = None;
        ui.job = Some(job);
        ui.open = true;
        let (tx, rx) = std::sync::mpsc::channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(cups::printers());
            c.request_repaint();
        });
        ui.listing = Some(rx);
        let _ = ctx;
    }
}

/// File > Print Now: the whole document on the default printer.
pub fn print_now(app: &mut App, ctx: &egui::Context) {
    let job = job(app);
    #[cfg(windows)]
    {
        report(app, ctx, crate::print_win::print(&job, false));
    }
    #[cfg(target_arch = "wasm32")]
    {
        let sheet = Sheet::pdf(app.print_ui.paper.unwrap_or_else(default_paper), false);
        let result = pdf(&job, &sheet, &PageRanges::default(), false).and_then(|bytes| {
            crate::platform::print_pdf(&job.title, &bytes).map_err(|e| e.to_string())
        });
        report(
            app,
            ctx,
            result.map(|_| Some("Print: the browser's print dialog lists the printers".into())),
        );
    }
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    {
        let paper = *app.print_ui.paper.get_or_insert_with(default_paper);
        let sheet = Sheet::pdf(paper, false);
        let result = pdf(&job, &sheet, &PageRanges::default(), false)
            .and_then(|bytes| cups::submit(None, &job.title, &bytes, 1, false, paper));
        report(app, ctx, result.map(Some));
    }
}

/// File > Export to PDF...: asks for a file name and saves the PDF.
pub fn export_pdf(app: &mut App, ctx: &egui::Context) {
    let job = job(app);
    let paper = *app.print_ui.paper.get_or_insert_with(default_paper);
    let sheet = Sheet::pdf(paper, app.print_ui.landscape);
    save_pdf(app, ctx, &job, &sheet, &PageRanges::default(), false);
}

fn save_pdf(
    app: &mut App,
    ctx: &egui::Context,
    job: &Job,
    sheet: &Sheet,
    ranges: &PageRanges,
    selection: bool,
) {
    let name = pdf_name(&job.title);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut dlg = rfd::FileDialog::new()
            .set_title("Export to PDF")
            .set_file_name(&name)
            .add_filter("PDF document", &["pdf"]);
        if let Some(dir) = app
            .tab()
            .doc
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .or_else(|| crate::file_prefs::dialog_dir(app))
        {
            dlg = dlg.set_directory(dir);
        }
        let Some(path) = dlg.save_file() else {
            return;
        };
        let result = pdf(job, sheet, ranges, selection).and_then(|bytes| {
            nex_core::safe_write::write(&path, bytes)
                .map(|_| Some(format!("Exported to {}", path.display())))
                .map_err(|e| format!("{}: {e}", path.display()))
        });
        report(app, ctx, result);
    }
    #[cfg(target_arch = "wasm32")]
    {
        let result = pdf(job, sheet, ranges, selection).map(|bytes| {
            crate::platform::download(&name, &bytes);
            Some(format!("{name} downloaded"))
        });
        report(app, ctx, result);
    }
}

/// Tells how printing went: a note when it worked, a message box when not.
fn report(app: &mut App, ctx: &egui::Context, result: Result<Option<String>, String>) {
    match result {
        Ok(Some(note)) => app.notify(ctx, note),
        Ok(None) => {}
        Err(e) => app.dialogs.message("Print", e),
    }
}

/// The Print dialog, each frame (macOS and Linux).
pub fn frame(app: &mut App, ctx: &egui::Context) {
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    dialog(app, ctx);
    let _ = (app, ctx);
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
fn dialog(app: &mut App, ctx: &egui::Context) {
    use egui::{Align, Layout};
    let ui_state = &mut app.print_ui;
    if !ui_state.open {
        return;
    }
    if let Some(rx) = &ui_state.listing {
        if let Ok(p) = rx.try_recv() {
            if ui_state
                .printer
                .as_ref()
                .is_none_or(|n| !p.list.iter().any(|(x, _)| x == n))
            {
                ui_state.printer = p
                    .default
                    .clone()
                    .or_else(|| p.list.first().map(|(n, _)| n.clone()));
            }
            ui_state.printers = Some(p);
            ui_state.listing = None;
        }
    }
    let paper = *ui_state.paper.get_or_insert_with(default_paper);
    let has_selection = ui_state.job.as_ref().is_some_and(|j| j.selection.is_some());
    let mut action: Option<bool> = None; // Some(true): print, Some(false): cancel
    let style = ctx.global_style();
    let frame = egui::Frame::central_panel(&style)
        .fill(style.visuals.window_fill)
        .inner_margin(14);
    let mut spec = crate::os_window::Spec::new("print-dialog", "Print", egui::vec2(420.0, 300.0));
    spec.modal = true;
    spec.auto_height = true;
    let mut open = true;
    let (_, shown) = crate::os_window::show(ctx, spec, &mut open, frame, |ui| {
        let s = &mut app.print_ui;
        ui.set_width(crate::narrow::width(ui.ctx(), 420.0));
        egui::Grid::new("print-grid")
            .num_columns(2)
            .spacing([12.0, 10.0])
            .show(ui, |ui| {
                ui.label("Printer:");
                ui.vertical(|ui| {
                    let label = s.printer.clone().unwrap_or_else(|| "Save as PDF".into());
                    crate::narrow::combo(ui.ctx(), egui::ComboBox::from_id_salt("print-printer"))
                        .width(crate::narrow::field(ui.ctx(), 300.0))
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            if let Some(p) = &s.printers {
                                for (name, state) in &p.list {
                                    let mut text = name.clone();
                                    if p.default.as_deref() == Some(name) {
                                        text.push_str("  (default)");
                                    }
                                    if !state.is_empty() {
                                        text.push_str(&format!(" · {state}"));
                                    }
                                    ui.selectable_value(&mut s.printer, Some(name.clone()), text);
                                }
                            }
                            ui.selectable_value(&mut s.printer, None, "Save as PDF");
                        });
                    match &s.printers {
                        None => {
                            ui.weak("Looking for printers…");
                        }
                        Some(p) if p.list.is_empty() => {
                            ui.weak(
                                p.problem
                                    .clone()
                                    .unwrap_or_else(|| "No printers found".into()),
                            );
                        }
                        _ => {}
                    }
                });
                ui.end_row();

                ui.label("Pages:");
                ui.vertical(|ui| {
                    ui.radio_value(&mut s.range, 0, "All");
                    ui.add_enabled_ui(has_selection, |ui| {
                        ui.radio_value(&mut s.range, 1, "Selection");
                    });
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut s.range, 2, "Pages:");
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut s.ranges)
                                .hint_text("e.g. 1-3, 5")
                                .desired_width(120.0),
                        );
                        if r.changed() {
                            s.range = 2;
                        }
                    });
                });
                ui.end_row();

                let to_printer = s.printer.is_some();
                ui.label("Copies:");
                ui.add_enabled_ui(to_printer, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut s.copies).range(1..=999));
                        ui.checkbox(&mut s.collate, "Collate");
                    });
                });
                ui.end_row();

                ui.label("Paper:");
                ui.horizontal(|ui| {
                    let mut p = paper;
                    egui::ComboBox::from_id_salt("print-paper")
                        .selected_text(p.name())
                        .show_ui(ui, |ui| {
                            for each in Paper::ALL {
                                ui.selectable_value(&mut p, each, each.name());
                            }
                        });
                    s.paper = Some(p);
                    ui.add_space(12.0);
                    ui.radio_value(&mut s.landscape, false, "Portrait");
                    ui.radio_value(&mut s.landscape, true, "Landscape");
                });
                ui.end_row();
            });
        if let Some(e) = &s.error {
            ui.add_space(6.0);
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        ui.add_space(12.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_sized([75.0, 22.0], egui::Button::new("Cancel"))
                .clicked()
            {
                action = Some(false);
            }
            let ok = if s.printer.is_some() {
                "Print"
            } else {
                "Save..."
            };
            if ui.add_sized([75.0, 22.0], egui::Button::new(ok)).clicked() {
                action = Some(true);
            }
        });
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            action = Some(true);
        }
    });
    if !open || shown.escape {
        action = Some(false);
    }
    match action {
        Some(false) => {
            app.print_ui.open = false;
            app.print_ui.job = None;
        }
        Some(true) => {
            let s = &mut app.print_ui;
            let ranges = if s.range == 2 {
                match PageRanges::parse(&s.ranges) {
                    Some(r) => r,
                    None => {
                        s.error =
                            Some("Type the pages as numbers and ranges, such as 1-3, 5".into());
                        return;
                    }
                }
            } else {
                PageRanges::default()
            };
            let selection = s.range == 1;
            let Some(job) = s.job.clone() else {
                s.open = false;
                return;
            };
            let paper = s.paper.unwrap_or(paper);
            let sheet = Sheet::pdf(paper, s.landscape);
            match s.printer.clone() {
                None => {
                    s.open = false;
                    s.job = None;
                    save_pdf(app, ctx, &job, &sheet, &ranges, selection);
                }
                Some(printer) => {
                    let (copies, collate) = (s.copies.max(1), s.collate);
                    let result = pdf(&job, &sheet, &ranges, selection).and_then(|bytes| {
                        cups::submit(Some(&printer), &job.title, &bytes, copies, collate, paper)
                    });
                    match result {
                        Ok(note) => {
                            app.print_ui.open = false;
                            app.print_ui.job = None;
                            app.notify(ctx, note);
                        }
                        Err(e) => app.print_ui.error = Some(e),
                    }
                }
            }
        }
        None => {}
    }
}

/// The printers of macOS and Linux: CUPS, through `lpstat` and `lp`.
#[cfg(all(unix, not(target_arch = "wasm32")))]
pub mod cups {
    use super::Printers;
    use crate::print::Paper;
    use std::process::Command;

    fn run(args: &[&str]) -> Option<String> {
        let out = Command::new("lpstat").args(args).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// The printers `lpstat` lists, with their state, and the default.
    pub fn printers() -> Printers {
        let Some(states) = run(&["-p"]) else {
            return Printers {
                problem: Some("No printing system (CUPS) found: Save as PDF only".into()),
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

    /// Prints the PDF `bytes` on `printer` (None: the default one).
    /// Returns what to tell the user.
    pub fn submit(
        printer: Option<&str>,
        title: &str,
        bytes: &[u8],
        copies: u32,
        collate: bool,
        paper: Paper,
    ) -> Result<String, String> {
        let path = std::env::temp_dir().join(format!(
            "notepadex-print-{}-{}.pdf",
            std::process::id(),
            crate::platform::clock_secs()
        ));
        nex_core::safe_write::write(&path, bytes)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut cmd = Command::new("lp");
        if let Some(p) = printer {
            cmd.args(["-d", p]);
        }
        cmd.args(["-n", &copies.max(1).to_string(), "-t", title]);
        let media = match paper {
            Paper::A4 => "A4",
            Paper::A3 => "A3",
            Paper::A5 => "A5",
            Paper::Letter => "Letter",
            Paper::Legal => "Legal",
            Paper::Tabloid => "Tabloid",
        };
        cmd.args(["-o", &format!("media={media}")]);
        if copies > 1 {
            cmd.args([
                "-o",
                if collate {
                    "collate=true"
                } else {
                    "collate=false"
                },
            ]);
        }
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
        let to = printer.map_or("the default printer".to_string(), str::to_string);
        Ok(format!("Sent \"{title}\" to {to}"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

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
