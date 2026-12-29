//! What is printed of a tab. Most files are printed as their text or, when
//! the Print window says so, as what they mean: Markdown and web pages as
//! formatted text, CSV and workbooks as tables, notebooks with their
//! results. Pictures, drawings, Word files, books and PDFs are printed as
//! what they show, and files that are no text as their bytes.
//!
//! [`job`] takes from the tab what it needs, on the window's thread. A
//! [`Making`] then makes the PDF of it beside the window.

use crate::app::App;
use crate::md_images::Loader;
use crate::print::{ColourMode, Font, Line, Options, PageRanges, Paper, Run, Sheet, MM};
use crate::print_flow::{Shown, PX};
use crate::print_pdf::{FontChoice, FontFile, Info};
#[cfg(not(target_arch = "wasm32"))]
use crate::print_setup::TextFont;
use crate::print_setup::{arrange, chosen, Setup};
use egui::Color32;
use nex_convert::{Block, Document, Format, Image, Inline};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

/// More lines than this are not laid out for the preview.
const PREVIEW_LINES: usize = 6000;
/// More rows than this of a table are not either.
const PREVIEW_ROWS: usize = 1500;
/// The most bytes that are printed as numbers.
const MOST_BYTES: usize = 4 << 20;
/// Pixels to the em that formulas are drawn with.
const FORMULA: f32 = 64.0;

/// Where a file's bytes are.
#[derive(Clone)]
pub enum Source {
    File(PathBuf),
    Bytes(Arc<Vec<u8>>),
}

impl Source {
    /// Of tab `index`: its file, or what the document has become since.
    fn of(app: &App, index: usize) -> Source {
        let doc = &app.tabs[index].doc;
        let path = doc.path.clone().filter(|_| !doc.is_dirty());
        match path.filter(|p| !crate::platform::IS_WEB && p.is_file()) {
            Some(path) => Source::File(path),
            None => Source::Bytes(Arc::new(doc.to_bytes())),
        }
    }

    fn read(&self) -> Result<Vec<u8>, String> {
        match self {
            Source::File(p) => std::fs::read(p).map_err(|e| format!("{}: {e}", p.display())),
            Source::Bytes(b) => Ok(b.to_vec()),
        }
    }
}

/// What a file is besides its text.
#[derive(Clone)]
pub enum Form {
    Markdown {
        text: Arc<String>,
        selection: Option<Arc<String>>,
    },
    Web(Arc<String>),
    /// CSV, and what is between its fields.
    Table(Arc<String>, char),
    /// Its cells and their language.
    Notebook(Arc<Vec<nex_kernel::notebook::NbCell>>, String),
    /// A Word file or a book.
    Office(Source, Format),
    /// A picture, and whether it is SVG or TGA.
    Picture(Source, Kind),
    /// Drawings as SVG, one to a page.
    Drawings(Arc<Vec<String>>),
    Pdf(Source),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Svg,
    Tga,
    Other,
}

/// What is printed of a tab.
#[derive(Clone)]
pub struct Job {
    /// The document's name, the title of the printed document.
    pub title: String,
    pub lines: Arc<Vec<Line>>,
    /// The lines of the selection, when there is one.
    pub selection: Option<Arc<Vec<Line>>>,
    /// The lines are the bytes of a file that is no text.
    pub hex: bool,
    pub form: Option<Form>,
    pub options: Options,
    /// The editor's font as it is loaded (regular, bold), and its name.
    pub editor_faces: Option<(FontFile, FontFile)>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub editor_font: String,
    /// Where the pictures of the document are ([`crate::md_images::base_uri`]).
    base: String,
}

impl Job {
    /// The form it is printed in with `setup`; None: its text.
    pub fn form(&self, setup: &Setup) -> Option<&Form> {
        self.form.as_ref().filter(|f| match f {
            Form::Markdown { .. } => setup.markdown,
            Form::Web(_) => setup.web,
            Form::Table(..) => setup.tables,
            Form::Notebook(..) => setup.notebooks,
            _ => true,
        })
    }

    /// Whether its pages have a size of their own.
    pub fn own_size(&self, setup: &Setup) -> bool {
        matches!(
            self.form(setup),
            Some(Form::Picture(..) | Form::Drawings(_) | Form::Pdf(_))
        )
    }

    /// Whether it is printed as formatted text.
    pub fn formatted(&self, setup: &Setup) -> bool {
        self.form(setup).is_some() && !self.own_size(setup)
    }

    pub fn is_pdf(&self) -> bool {
        matches!(self.form, Some(Form::Pdf(_)))
    }

    /// Whether some of it is selected that can be printed alone.
    pub fn has_selection(&self, setup: &Setup) -> bool {
        match self.form(setup) {
            None => self.selection.is_some(),
            Some(Form::Markdown { selection, .. }) => selection.is_some(),
            _ => false,
        }
    }
}

// ----- the text and its colours --------------------------------------------------

/// The theme that text is printed in: the editor's when that is light or
/// when it is printed as on the screen; else NotepadEX's light one.
fn paper_theme(app: &App, colours: ColourMode) -> Option<nex_ext::ThemeDef> {
    let bg = app.settings.colors.bg;
    let dark = crate::print::grey(bg).r() < 0x80;
    let as_shown = matches!(colours, ColourMode::Wysiwyg | ColourMode::Invert);
    if !dark || as_shown {
        return None;
    }
    let themes = app.extensions.store.themes();
    let light = themes
        .into_iter()
        .find(|(_, _, t)| t.name == nex_ext::DEFAULT_LIGHT_THEME);
    light.map(|(_, _, t)| t.clone())
}

/// The lines `first..=last` of the active document with their colours;
/// with `cut` the first and last are cut to the columns given. `light`: the
/// theme they are in, when it is not the editor's.
fn coloured(
    app: &mut App,
    light: Option<&nex_ext::ThemeDef>,
    first: usize,
    last: usize,
    cut: Option<(usize, usize)>,
) -> Vec<Line> {
    let index = app.active.min(app.tabs.len() - 1);
    let language = crate::lsp::language_of(app, index);
    let own = light.and_then(|t| t.style.get("editor.foreground"));
    let fg = match (light, own) {
        (Some(_), Some(c)) => Color32::from_rgb(c.r, c.g, c.b),
        (Some(_), None) => Color32::from_gray(0x20),
        _ => app.settings.colors.fg,
    };
    let style = app.settings.font_style;
    let theme = light.or(app.extensions.store.theme());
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

/// Bytes as numbers and characters, sixteen to a line.
fn dump(bytes: &[u8]) -> Vec<Line> {
    let run = |text: String, colour| Run {
        text,
        colour,
        bold: false,
        italic: false,
        underline: false,
    };
    let faint = Color32::from_gray(0x60);
    let shown = &bytes[..bytes.len().min(MOST_BYTES)];
    let mut lines: Vec<Line> = shown
        .chunks(16)
        .enumerate()
        .map(|(i, row)| {
            let mut numbers = String::new();
            for k in 0..16 {
                if k == 8 {
                    numbers.push(' ');
                }
                match row.get(k) {
                    Some(b) => numbers.push_str(&format!("{b:02X} ")),
                    None => numbers.push_str("   "),
                }
            }
            let seen = |b: &u8| match b {
                0x20..=0x7e => char::from(*b),
                _ => '.',
            };
            Line {
                number: i + 1,
                runs: vec![
                    run(format!("{:08X}  ", i * 16), faint),
                    run(numbers, Color32::BLACK),
                    run(
                        format!(" {}", row.iter().map(seen).collect::<String>()),
                        faint,
                    ),
                ],
            }
        })
        .collect();
    let left = bytes.len() - shown.len();
    if left > 0 {
        lines.push(Line {
            number: lines.len() + 1,
            runs: vec![run(format!("... {left} more bytes"), faint)],
        });
    }
    lines
}

// ----- the job -------------------------------------------------------------------

/// What tab `index` is besides its text.
fn form_of(app: &App, index: usize) -> Option<Form> {
    let doc = &app.tabs[index].doc;
    let path = app.tabs[index].kind_path();
    let name = app.tabs[index].name();
    if crate::hex_view::shows(app, index) {
        return None;
    }
    let source = || Source::of(app, index);
    if crate::pdf_view::is_pdf(path) && (crate::pdf_view::shows(app, index) || no_text(doc)) {
        return Some(Form::Pdf(source()));
    }
    if let Some(format) = crate::image_view::format_of(path) {
        let kind = match format {
            "SVG" => Kind::Svg,
            "TGA" => Kind::Tga,
            _ => Kind::Other,
        };
        if crate::image_view::shows(app, index) || no_text(doc) {
            return Some(Form::Picture(source(), kind));
        }
    }
    if crate::umlet::shows(app, index) || crate::diagram::shows(app, index) {
        let drawio = crate::diagram::is_drawio(app, index);
        let all = drawio.and_then(|d| crate::diagram::svgs(&doc.text(), d).ok());
        let shown = || crate::umlet::drawing(app).or_else(|| crate::diagram::drawing(app));
        let drawings = all.or_else(|| Some(vec![shown()?]))?;
        return Some(Form::Drawings(Arc::new(drawings)));
    }
    if crate::canvas::shows(app, index) {
        let board = crate::canvas::parse(&doc.text()).ok()?;
        return Some(Form::Drawings(Arc::new(vec![crate::canvas::svg(&board)?])));
    }
    if let Some((cells, language)) = crate::repl::printed(app, index) {
        return Some(Form::Notebook(Arc::new(cells), language));
    }
    if crate::markdown::is_markdown(app, index) {
        let sel = doc.sel;
        let part = (!sel.is_empty()).then(|| Arc::new(doc.slice(sel.start(), sel.end())));
        return Some(Form::Markdown {
            text: Arc::new(doc.text()),
            selection: part,
        });
    }
    if crate::csv_view::is_table(app, index) {
        let text = doc.text();
        let ext = path.extension();
        let ext = ext.map(|e| e.to_string_lossy().to_ascii_lowercase());
        let excel = crate::csv_view::excel::of(doc).is_some();
        let delim = match excel {
            true => ',',
            false => crate::csv_view::sniff(&text, ext.as_deref()),
        };
        return Some(Form::Table(Arc::new(text), delim));
    }
    match Format::of_name(&name)? {
        Format::Html => Some(Form::Web(Arc::new(doc.text()))),
        format => Some(Form::Office(source(), format)),
    }
}

/// Whether the file is no text.
fn no_text(doc: &nex_core::Document) -> bool {
    doc.slice(0, doc.len_chars().min(8000)).contains('\0')
}

/// The print job of the active document, as Preferences > Print sets it.
pub fn job(app: &mut App) -> Job {
    let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    let p = app.dialogs.preference_page("Print").clone();
    let num = |id: &str| p.text(id).trim().parse::<f32>().unwrap_or(0.0).max(0.0);
    let colours = match p.radio("IDC_RADIO_WYSIWYG").as_str() {
        "IDC_RADIO_INVERT" => ColourMode::Invert,
        "IDC_RADIO_BW" => ColourMode::BlackOnWhite,
        "IDC_RADIO_NOBG" => ColourMode::NoBackground,
        _ => ColourMode::Wysiwyg,
    };
    let form = form_of(app, index);
    // the settings may still turn these into their text
    let textual = matches!(
        form,
        None | Some(Form::Markdown { .. } | Form::Web(_) | Form::Table(..) | Form::Notebook(..))
    );
    let doc = &app.tabs[index].doc;
    let hex = form.is_none() && (crate::hex_view::shows(app, index) || no_text(doc));
    let light = paper_theme(app, colours);
    let (lines, selection) = if hex {
        (dump(&app.tabs[index].doc.to_bytes()), None)
    } else if !textual {
        (Vec::new(), None)
    } else {
        if let Some(t) = &light {
            let paper = crate::theme::Theme::new(crate::theme::Mode::Light);
            app.syntax.sync_theme(Some(t), &paper);
        }
        let light = light.as_ref();
        let n = app.tab().doc.len_lines();
        let lines = coloured(app, light, 0, n.saturating_sub(1), None);
        let sel = app.tab().doc.sel;
        let selection = (!sel.is_empty()).then(|| {
            let doc = &app.tab().doc;
            let (a, b) = (sel.start(), sel.end());
            let (la, lb) = (doc.line_of(a), doc.line_of(b));
            let cut = (a - doc.line_start(la), b - doc.line_start(lb));
            coloured(app, light, la, lb, Some(cut))
        });
        if light.is_some() {
            let own = app.extensions.store.theme();
            app.syntax.sync_theme(own, &app.theme);
        }
        (lines, selection)
    };
    let tab = &app.tabs[index];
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
        // (the lines of bytes say themselves where they are)
        line_numbers: p.checked("IDC_CHECK_PRINTLINENUM") && !hex,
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
        colours: match hex {
            true => ColourMode::NoBackground,
            false => colours,
        },
        bg: app.settings.colors.bg,
        formfeed_breaks: p.checked("IDC_CHECK_PRINTFORMFEED"),
        grey: false,
    };
    let editor_faces = app
        .editor_font
        .faces()
        .filter(|_| app.editor_font.ready() && !spec.name.is_empty())
        .map(|f| {
            let mut bold = FontFile::from_egui(&f.bold);
            bold.bold = !Arc::ptr_eq(&f.bold, &f.regular);
            (FontFile::from_egui(&f.regular), bold)
        });
    Job {
        title: name,
        lines: Arc::new(lines),
        selection: selection.map(Arc::new),
        hex,
        form,
        options,
        editor_faces,
        editor_font: spec.name,
        base: crate::cloud::embedded::base(app, index),
    }
}

// ----- what is ordered -------------------------------------------------------------

/// How a [`Job`] is printed this time.
#[derive(Clone, PartialEq)]
pub struct Order {
    pub setup: Setup,
    pub ranges: PageRanges,
    pub selection: bool,
    /// The paper of the region.
    pub region: Paper,
    /// The sheet the printer has.
    pub sheet: Option<Sheet>,
    /// A PDF file is made: its pages can have sizes of their own.
    pub file: bool,
    /// Only the first pages of what is long.
    pub preview: bool,
}

impl Order {
    /// The sheet it is printed on; None: the pages keep their own size.
    pub fn sheet(&self, job: &Job) -> Option<Sheet> {
        let own = self.file && job.own_size(&self.setup);
        self.sheet.or_else(|| {
            let size = self.setup.paper_size(self.region, own)?;
            Some(self.setup.sheet(size))
        })
    }

    /// The options of Preferences > Print, with those of the Print window.
    pub fn options(&self, job: &Job) -> Options {
        let mut o = job.options.clone();
        let s = &self.setup;
        o.grey = s.grey;
        if !s.margins_text {
            (o.header, o.footer) = Default::default();
        }
        if s.page_numbers && o.footer[1].is_empty() {
            o.footer[1] = crate::print::PAGE.to_string();
        }
        o.body_font.size = o.body_font().size * s.scale as f32 / 100.0;
        o
    }

    /// The lines that are printed as text, and whether some are left out.
    pub fn lines<'a>(&self, job: &'a Job) -> (&'a [Line], bool) {
        let lines = match (&job.selection, self.selection) {
            (Some(s), true) => s,
            _ => &job.lines,
        };
        let cut = self.preview && lines.len() > PREVIEW_LINES;
        (&lines[..if cut { PREVIEW_LINES } else { lines.len() }], cut)
    }
}

/// The PDF of a job.
pub struct Made {
    pub bytes: Vec<u8>,
    /// How many pages the document has, and on how many sheets they are.
    pub pages: usize,
    pub sheets: usize,
    /// It is a preview, and the document goes on.
    pub cut: bool,
}

/// What was read of a job, for as long as only its [`Order`] changes.
pub enum Read {
    Lines,
    Document {
        doc: Document,
        pictures: HashMap<String, Shown>,
        cut: bool,
    },
    Pictures(Vec<Shown>),
    Pdf(crate::pdf_view::reader::Doc),
}

/// What reading depends on: the form is printed or not, of the selection or
/// of all, and whether it is a preview.
type Key = (bool, bool, bool);

fn key(job: &Job, order: &Order) -> Key {
    let long = matches!(job.form, Some(Form::Table(..)));
    let formatted = job.form(&order.setup).is_some();
    (formatted, order.selection, order.preview && long)
}

/// A document that still lacks its pictures.
struct Lacking {
    doc: Document,
    media: HashMap<String, Vec<u8>>,
    cut: bool,
}

enum Step {
    Lacking(Box<Lacking>),
    Read(Arc<Read>),
    Made(Made),
}

/// Reads `job`, but for the pictures it names.
fn read(job: &Job, order: &Order) -> Result<Step, String> {
    let done = |r: Read| Ok(Step::Read(Arc::new(r)));
    let Some(form) = job.form(&order.setup) else {
        return done(Read::Lines);
    };
    let lacking = |doc, media, cut| Ok(Step::Lacking(Box::new(Lacking { doc, media, cut })));
    match form {
        Form::Markdown { text, selection } => {
            let text = match selection {
                Some(s) if order.selection => s,
                _ => text,
            };
            // with all that Live Markdown Editing shows
            let doc = nex_convert::markdown::read_events(text, &crate::md_rich::print);
            lacking(doc, HashMap::new(), false)
        }
        Form::Web(text) => {
            let bytes = text.as_bytes().to_vec();
            let import = crate::apart::office::import(bytes, Format::Html)?;
            lacking(import.document, media(import.media), false)
        }
        Form::Office(source, format) => {
            let import = crate::apart::office::import(source.read()?, *format)?;
            lacking(import.document, media(import.media), false)
        }
        Form::Table(text, delim) => {
            let table = crate::csv_view::parse(text, *delim);
            let most = if order.preview {
                PREVIEW_ROWS
            } else {
                usize::MAX
            };
            let cut = table.len() > most;
            let rows = table.records().take(most);
            let rows = rows.map(|r| (0..r.len()).map(|c| r.text(c).to_string()).collect());
            let doc = crate::print_flow::table_document(rows.collect());
            lacking(doc, HashMap::new(), cut)
        }
        Form::Notebook(cells, language) => {
            let (doc, media) = notebook(cells, language);
            lacking(doc, media, false)
        }
        Form::Picture(source, kind) => {
            let shown = picture(&source.read()?, *kind).ok_or("The picture could not be read.")?;
            done(Read::Pictures(vec![shown]))
        }
        Form::Drawings(svgs) => {
            let shown = svgs.iter().filter_map(|s| drawing(s.clone()).ok());
            let shown: Vec<Shown> = shown.collect();
            if shown.is_empty() {
                return Err("The drawing is empty.".into());
            }
            done(Read::Pictures(shown))
        }
        Form::Pdf(source) => {
            let doc = crate::pdf_view::reader::Doc::open(source.read()?)?;
            done(Read::Pdf(doc))
        }
    }
}

fn media(files: Vec<(String, Vec<u8>)>) -> HashMap<String, Vec<u8>> {
    let name = |n: String| format!("{}{n}", nex_convert::MEDIA);
    files.into_iter().map(|(n, b)| (name(n), b)).collect()
}

/// `svg` with the pictures in it as PNG files that the process apart wrote:
/// they came from the user's file, and the PDF writer reads them here.
fn safe_pictures(svg: &str) -> String {
    use base64::Engine;
    const START: &str = "=\"data:";
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(at) = rest.find(START) {
        let (before, link) = rest.split_at(at + START.len());
        let (data, after) = link.split_at(link.find('"').unwrap_or(link.len()));
        out.push_str(before);
        let base64 = &base64::engine::general_purpose::STANDARD;
        let bytes = data.split_once(";base64,");
        let bytes = bytes.and_then(|(_, d)| base64.decode(d.trim()).ok());
        match bytes.and_then(|b| picture(&b, Kind::Other)?.picture.png()) {
            Some(png) => {
                out.push_str("image/png;base64,");
                base64.encode_string(&*png, &mut out);
            }
            None => out.push(','),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// An SVG drawing of NotepadEX's own.
fn drawing(svg: String) -> Result<Shown, String> {
    let svg = safe_pictures(&svg);
    let size = crate::apart::svg_size(svg.as_bytes())?;
    Ok(Shown {
        size: (size.x * PX, size.y * PX),
        picture: crate::print::Picture::Svg(Arc::new(svg)),
    })
}

/// A picture of a file (read by a process of its own).
fn picture(bytes: &[u8], kind: Kind) -> Option<Shown> {
    use crate::apart::How;
    match kind {
        Kind::Svg => {
            // as sharp as a printer needs it
            let size = crate::apart::svg_size(bytes).ok()?;
            let scale = (3000.0 / size.max_elem().max(1.0)).clamp(0.05, 4.0);
            let png = crate::convert_ui::svg_to_png(bytes, scale).ok()?;
            crate::print_flow::png(png, PX / scale)
        }
        Kind::Tga => {
            let how = How {
                tga: true,
                ..How::whole()
            };
            let image = crate::apart::picture(bytes, how).ok()?.colours();
            crate::print_flow::png(crate::convert_ui::to_png(&image).ok()?, PX)
        }
        Kind::Other => {
            let svg = std::str::from_utf8(&bytes[..bytes.len().min(4096)])
                .is_ok_and(|t| t.trim_start().starts_with('<') && t.contains("<svg"));
            if svg {
                return picture(bytes, Kind::Svg);
            }
            crate::print_flow::png(crate::apart::to_png(bytes).ok()?, PX)
        }
    }
}

/// A notebook as a document: its text, its code, and what that printed and
/// drew.
fn notebook(
    cells: &[nex_kernel::notebook::NbCell],
    language: &str,
) -> (Document, HashMap<String, Vec<u8>>) {
    use nex_kernel::Output;
    let mut doc = Document::default();
    let mut media = HashMap::new();
    let code = |lang: &str, text: &str| Block::Code {
        lang: lang.to_string(),
        text: text.trim_end().to_string(),
    };
    let add = |doc: &mut Document, text: &str| {
        let mut part = nex_convert::markdown::read(text);
        doc.blocks.append(&mut part.blocks);
        doc.notes.append(&mut part.notes);
    };
    for cell in cells {
        match cell.kind {
            nex_kernel::CellKind::Markdown => {
                add(&mut doc, &cell.source);
                continue;
            }
            nex_kernel::CellKind::Raw => {
                doc.blocks.push(code("", &cell.source));
                continue;
            }
            nex_kernel::CellKind::Code => {}
        }
        if !cell.source.trim().is_empty() {
            doc.blocks.push(code(language, &cell.source));
        }
        for output in &cell.outputs {
            if let Some((mime, _)) = output.image() {
                if let Some(bytes) = output.image_bytes(mime) {
                    let src = format!("{}output{}", nex_convert::MEDIA, media.len());
                    media.insert(src.clone(), bytes);
                    doc.blocks.push(Block::Para(vec![Inline::Image(Image {
                        src,
                        ..Image::default()
                    })]));
                    continue;
                }
            }
            if let Some(text) = output.text_of("text/markdown") {
                add(&mut doc, text);
                continue;
            }
            if let Some(tex) = output.text_of("text/latex") {
                let tex = tex.trim().trim_matches('$').trim();
                doc.blocks.push(Block::Math(tex.to_string()));
                continue;
            }
            // the tables of data frames
            let html = output.text_of("text/html").filter(|h| h.contains("<table"));
            let import =
                html.map(|h| crate::apart::office::import(h.as_bytes().to_vec(), Format::Html));
            if let Some(Ok(import)) = import {
                doc.blocks.extend(import.document.blocks);
                continue;
            }
            let text = match output {
                Output::Stream { text, .. } => text.clone(),
                Output::Data { .. } => output.text_of("text/plain").unwrap_or("").to_string(),
                Output::Error { .. } => {
                    let rows = output.rows();
                    rows.iter().map(|r| format!("{}\n", r.text)).collect()
                }
            };
            let text = nex_kernel::output::strip_ansi(&text);
            if !text.trim().is_empty() {
                doc.blocks.push(code("", &text));
            }
        }
    }
    (doc, media)
}

/// Gives the document its pictures.
fn furnish(lacking: Lacking, found: HashMap<String, Vec<u8>>) -> Read {
    let Lacking { doc, media, cut } = lacking;
    let pictures = media
        .into_iter()
        .chain(found)
        .filter_map(|(src, bytes)| Some((src, picture(&bytes, Kind::Other)?)))
        .collect();
    Read::Document { doc, pictures, cut }
}

// ----- the pages ---------------------------------------------------------------------

/// Code in the colours of paper.
fn code_lines(known: &mut crate::publish::Highlighter, lang: &str, text: &str) -> Vec<Line> {
    let colour = |class: &str| match class {
        "c" => (Color32::from_rgb(0x5f, 0x6b, 0x7a), true),
        "s" => (Color32::from_rgb(0x0a, 0x6b, 0x2d), false),
        "n" => (Color32::from_rgb(0x9a, 0x4a, 0x00), false),
        "k" => (Color32::from_rgb(0xa3, 0x20, 0x8f), false),
        "f" => (Color32::from_rgb(0x0b, 0x57, 0xc2), false),
        "t" => (Color32::from_rgb(0x6a, 0x3f, 0xc4), false),
        _ => (Color32::from_rgb(0xa5, 0x43, 0x2d), false),
    };
    let mut lines = vec![Line {
        number: 1,
        runs: Vec::new(),
    }];
    let mut push = |text: &str, (colour, italic): (Color32, bool)| {
        for (i, part) in text.split('\n').enumerate() {
            if i > 0 {
                let number = lines.len() + 1;
                lines.push(Line {
                    number,
                    runs: Vec::new(),
                });
            }
            let part = part.trim_end_matches('\r');
            if let Some(line) = lines.last_mut().filter(|_| !part.is_empty()) {
                line.runs.push(Run {
                    text: part.to_string(),
                    colour,
                    bold: false,
                    italic,
                    underline: false,
                });
            }
        }
    };
    let plain = (Color32::from_rgb(0x1f, 0x23, 0x28), false);
    let mut at = 0;
    for (span, class) in known.spans(lang, text).unwrap_or_default() {
        let (Some(before), Some(inside)) = (text.get(at..span.start), text.get(span.clone()))
        else {
            continue;
        };
        push(before, plain);
        push(inside, colour(class));
        at = span.end;
    }
    push(&text[at..], plain);
    lines
}

/// The formula `tex` with `size` points to the em, and how far its baseline
/// is from its top.
fn formula(tex: &str, display: bool, size: f32) -> Option<(Shown, f32)> {
    let list = crate::md_math::layout(tex, display).ok()?;
    let black = Color32::from_rgb(0x1f, 0x23, 0x28);
    let (image, baseline) = crate::md_math::rasterize(&list, FORMULA, black)?;
    let points = size / FORMULA;
    let png = crate::convert_ui::to_png(&image).ok()?;
    Some((crate::print_flow::png(png, points)?, baseline * points))
}

/// Now (UTC): year, month, day, hour, minute and second.
fn now() -> [u16; 6] {
    let secs = crate::http_client::now_ms() / 1000;
    let (y, m, d) = crate::commands::civil_from_days(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    [y, m.into(), d.into(), s / 3600, s / 60 % 60, s % 60].map(|v: i64| v as u16)
}

/// The PDF of what was `read` of `job`.
fn make(job: &Job, read: &Read, order: &Order) -> Result<Made, String> {
    let setup = &order.setup;
    let options = order.options(job);
    let (choice, fallback) = font_choice(job, &options, setup);
    let mut fonts =
        crate::print_pdf::Fonts::new(choice, fallback).ok_or("No font could be loaded.")?;
    let sheet = order.sheet(job);
    let mut info = Info {
        title: job.title.clone(),
        author: setup.author.clone(),
        date: Some(now()),
        ..Info::default()
    };
    // of text and formatted text
    let laid = |pages: Vec<crate::print::Page>, info: &Info, fonts: &mut _, cut: bool| {
        let sheet = sheet.unwrap_or_else(|| setup.sheet(order.region.points()));
        let size = setup.page_on(&sheet).size;
        let order = chosen(pages.len(), &order.ranges, setup);
        if order.is_empty() {
            return Err(NO_PAGES.to_string());
        }
        let sheets = arrange(&order, &|_| size, Some(&sheet), setup, true);
        let bytes = crate::print_pdf::write(info, setup, size, &pages, &sheets, fonts)?;
        Ok(Made {
            bytes,
            pages: pages.len(),
            sheets: sheets.len(),
            cut,
        })
    };
    let page = sheet.map(|s| setup.page_on(&s));
    let page = page.unwrap_or_else(|| Sheet::pdf(order.region, false));
    match read {
        Read::Lines => {
            let (lines, cut) = order.lines(job);
            let all = PageRanges::default();
            let pages = crate::print::layout(lines, &options, &page, &all, &mut fonts);
            laid(pages, &info, &mut fonts, cut)
        }
        Read::Document { doc, pictures, cut } => {
            let mut known = crate::publish::Highlighter::default();
            let mut assets = crate::print_flow::Assets {
                pictures,
                code: &mut |lang, text| code_lines(&mut known, lang, text),
                diagram: &|source| crate::md_mermaid::to_svg(source, false).and_then(drawing),
                math: &formula,
            };
            let mut pages =
                crate::print_flow::layout(doc, &mut assets, &options, setup, &page, &mut fonts);
            crate::print_flow::name_marks(&mut pages);
            info.title = doc.meta.title.clone().unwrap_or(info.title);
            if info.author.trim().is_empty() {
                info.author = doc.meta.authors.join(", ");
            }
            info.language = doc.meta.language.clone();
            info.subject = doc.meta.description.clone().unwrap_or_default();
            laid(pages, &info, &mut fonts, *cut)
        }
        Read::Pictures(shown) => {
            let [top, left, right, bottom] = options.margins_mm.map(|m| m * MM);
            let sheet = sheet.map(|mut s| {
                let most = [top, left, right, bottom];
                for (side, asked) in s.unprintable.iter_mut().zip(most) {
                    *side = side.max(asked.min(s.size.0.min(s.size.1) / 3.0));
                }
                s
            });
            let pages: Vec<crate::print::Page> = shown
                .iter()
                .enumerate()
                .map(|(i, s)| crate::print::Page {
                    number: i + 1,
                    pictures: vec![(0.0, 0.0, s.size.0, s.size.1, s.picture.clone())],
                    ..Default::default()
                })
                .collect();
            let sizes = |i: usize| shown[i].size;
            let order = chosen(pages.len(), &order.ranges, setup);
            if order.is_empty() {
                return Err(NO_PAGES.into());
            }
            let sheets = arrange(&order, &sizes, sheet.as_ref(), setup, false);
            let bytes =
                crate::print_pdf::write_sized(&info, setup, &sizes, &pages, &sheets, &mut fonts)?;
            Ok(Made {
                bytes,
                pages: pages.len(),
                sheets: sheets.len(),
                cut: false,
            })
        }
        Read::Pdf(doc) => {
            let sizes = |i: usize| doc.sizes.get(i).copied().unwrap_or((595.0, 842.0));
            let count = doc.sizes.len();
            let order = chosen(count, &order.ranges, setup);
            if order.is_empty() {
                return Err(NO_PAGES.into());
            }
            let sheets = arrange(&order, &sizes, sheet.as_ref(), setup, false);
            let over = crate::print_pdf::stamps(&sheets, &sizes, setup, &mut fonts)?;
            let whole = order.len() == count && !setup.reverse && setup.notes;
            let as_it_is = sheet.is_none() && setup.each_sheet() == 1 && !setup.landscape;
            let bytes = if whole && as_it_is && !setup.grey && over.is_none() {
                // nothing is asked of it: its links and bookmarks stay
                doc.data.to_vec()
            } else {
                let plan = crate::pdf_view::arrange::Plan {
                    sheets: sheets.clone(),
                    grey: setup.grey,
                    notes: setup.notes,
                    title: doc.title.clone().unwrap_or(info.title),
                    author: info.author,
                };
                doc.arrange(plan, over.unwrap_or_default())?
            };
            Ok(Made {
                bytes,
                pages: count,
                sheets: sheets.len(),
                cut: false,
            })
        }
    }
}

const NO_PAGES: &str = "None of the pages asked for is in the document.";

/// The fonts of the PDF of `job`.
fn font_choice(
    job: &Job,
    o: &Options,
    setup: &Setup,
) -> (FontChoice, Box<dyn crate::print_pdf::Fallback + Send>) {
    let builtin = FontFile::builtin();
    let (hf, ff) = (o.header_font(), o.footer_font());
    let mut choice = FontChoice {
        body: Vec::new(),
        body_bold: None,
        header: Vec::new(),
        footer: Vec::new(),
        prose: Default::default(),
        fallbacks: builtin.clone(),
        body_size: o.body_font().size,
        header_size: hf.size,
        footer_size: ff.size,
        header_style: (hf.bold, hf.italic),
        footer_style: (ff.bold, ff.italic),
    };
    if let Some((regular, bold)) = &job.editor_faces {
        choice.body.push(regular.clone());
        choice.body_bold = Some(bold.clone());
    }
    #[cfg(not(target_arch = "wasm32"))]
    let fallback = {
        let mut sys = crate::print_pdf::system::System::new();
        if job.editor_faces.is_none() && !job.editor_font.is_empty() {
            choice
                .body
                .extend(sys.family(&job.editor_font, false, false));
            choice.body_bold = sys.family(&job.editor_font, true, false);
        }
        const SANS: [&str; 7] = [
            "Arial",
            "Helvetica",
            "Liberation Sans",
            "Arimo",
            "Noto Sans",
            "DejaVu Sans",
            "Roboto",
        ];
        const TEXT: [&str; 9] = [
            "Segoe UI",
            "Helvetica Neue",
            "Helvetica",
            "Open Sans",
            "Noto Sans",
            "Liberation Sans",
            "Arimo",
            "DejaVu Sans",
            "Arial",
        ];
        const SERIF: [&str; 8] = [
            "Georgia",
            "Cambria",
            "Charter",
            "Noto Serif",
            "Liberation Serif",
            "Tinos",
            "DejaVu Serif",
            "Times New Roman",
        ];
        let named = |sys: &mut crate::print_pdf::system::System, name: &str, bold, italic| {
            let mut names = vec![name];
            names.extend(SANS);
            sys.first(&names, bold, italic)
        };
        choice.header = named(&mut sys, &hf.name, hf.bold, hf.italic);
        choice.footer = named(&mut sys, &ff.name, ff.bold, ff.italic);
        let names: &[&str] = match setup.text_font {
            TextFont::Serif => &SERIF,
            _ => &TEXT,
        };
        // (all four of one family)
        let family = names.iter().find(|n| sys.family(n, false, false).is_some());
        for (i, list) in choice.prose.iter_mut().enumerate() {
            let (bold, italic) = (i & 1 != 0, i & 2 != 0);
            *list = match family {
                Some(name) => sys.family(name, bold, italic).into_iter().collect(),
                None => sys.first(&[], bold, italic),
            };
        }
        Box::new(sys)
    };
    #[cfg(target_arch = "wasm32")]
    let fallback = {
        let _ = setup;
        Box::new(crate::print_pdf::NoFallback)
    };
    choice.body.push(builtin[0].clone());
    choice.header.push(builtin[1].clone());
    choice.footer.push(builtin[1].clone());
    choice
        .prose
        .iter_mut()
        .for_each(|l| l.push(builtin[1].clone()));
    (choice, fallback)
}

// ----- beside the window ---------------------------------------------------------------

/// The PDF of a job, as it is being made. On the desktop another thread
/// does the work; a browser does it at once.
pub struct Making {
    pub job: Arc<Job>,
    pub order: Order,
    read: Option<Arc<Read>>,
    work: Option<Receiver<Result<Step, String>>>,
    loader: Loader,
    lacking: Option<Box<Lacking>>,
    waiting: Vec<String>,
    found: HashMap<String, Vec<u8>>,
}

/// What a [`Making`] read, to be used again.
#[derive(Clone)]
pub struct Kept(Key, Arc<Read>);

impl Making {
    pub fn new(job: Arc<Job>, order: Order, kept: Option<&Kept>) -> Making {
        let k = key(&job, &order);
        let read = kept.filter(|r| r.0 == k).map(|r| r.1.clone());
        Making {
            job,
            order,
            read,
            work: None,
            loader: Loader::default(),
            lacking: None,
            waiting: Vec::new(),
            found: HashMap::new(),
        }
    }

    pub fn kept(&self) -> Option<Kept> {
        Some(Kept(key(&self.job, &self.order), self.read.clone()?))
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        work: impl FnOnce() -> Result<Step, String> + Send + 'static,
    ) {
        let (send, receive) = channel();
        self.work = Some(receive);
        let ctx = ctx.clone();
        let run = move || {
            // a damaged file must not leave the window waiting for ever
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                .unwrap_or_else(|_| Err("The document could not be printed.".into()));
            let _ = send.send(done);
            ctx.request_repaint();
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            // lists and quotes can lie deep in each other
            let thread = std::thread::Builder::new().name("print".into());
            let _ = thread.stack_size(32 << 20).spawn(run);
        }
        #[cfg(target_arch = "wasm32")]
        run();
    }

    /// Goes on with it; Some when it is done.
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<Result<Made, String>> {
        // (a browser does all steps in one go)
        loop {
            if let Some(work) = &self.work {
                use std::sync::mpsc::TryRecvError;
                let step = match work.try_recv() {
                    Ok(step) => step,
                    Err(TryRecvError::Empty) => return None,
                    Err(TryRecvError::Disconnected) => {
                        Err("The document could not be printed.".into())
                    }
                };
                self.work = None;
                match step {
                    Err(e) => return Some(Err(e)),
                    Ok(Step::Made(made)) => return Some(Ok(made)),
                    Ok(Step::Read(read)) => self.read = Some(read),
                    Ok(Step::Lacking(l)) => {
                        let wanted = l.doc.image_sources().into_iter();
                        self.waiting = wanted.filter(|s| !l.media.contains_key(s)).collect();
                        self.lacking = Some(l);
                    }
                }
            }
            let (job, order) = (self.job.clone(), self.order.clone());
            if let Some(read) = self.read.clone() {
                self.start(ctx, move || make(&job, &read, &order).map(Step::Made));
                continue;
            }
            if self.lacking.is_none() {
                self.start(ctx, move || read(&job, &order));
                continue;
            }
            let (loader, found) = (&self.loader, &mut self.found);
            self.waiting.retain(|src| {
                let uri = crate::md_images::resolve(src, &job.base);
                match loader.bytes_of(ctx, &uri) {
                    Some(bytes) => {
                        found.extend(bytes.ok().map(|b| (src.clone(), b)));
                        false
                    }
                    None => true,
                }
            });
            if !self.waiting.is_empty() {
                return None;
            }
            let lacking = self.lacking.take()?;
            let found = std::mem::take(&mut self.found);
            self.start(ctx, move || {
                Ok(Step::Read(Arc::new(furnish(*lacking, found))))
            });
        }
    }

    /// Makes it here and now, for the tests.
    #[cfg(test)]
    pub fn now(mut self, ctx: &egui::Context) -> Result<Made, String> {
        loop {
            if let Some(made) = self.poll(ctx) {
                return made;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    #[test]
    fn pictures_in_drawings_are_written_anew() {
        let mut gif = std::io::Cursor::new(Vec::new());
        let dot = image::RgbaImage::from_pixel(3, 2, image::Rgba([9, 8, 7, 255]));
        dot.write_to(&mut gif, image::ImageFormat::Gif).unwrap();
        let gif = base64::engine::general_purpose::STANDARD.encode(gif.into_inner());
        let svg = format!(
            "<svg><image href=\"data:image/gif;base64,{gif}\"/>\
             <image href=\"data:image/png;base64,AAAA\"/><g id=\"a\"/></svg>"
        );
        let safe = safe_pictures(&svg);
        assert!(
            safe.contains("href=\"data:image/png;base64,iVBOR"),
            "{safe}"
        );
        assert!(
            safe.contains("href=\"data:,\"/><g id=\"a\"/></svg>"),
            "{safe}"
        );
        assert!(!safe.contains("gif") && !safe.contains("AAAA\""), "{safe}");
    }
}
