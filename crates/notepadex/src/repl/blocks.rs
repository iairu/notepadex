//! The outputs that are more than rows of text or a picture: tables (of
//! HTML, as pandas shows a DataFrame), formatted text, and widgets. The
//! editor keeps a place for each under its cell, as tall as it was drawn
//! last, and they are drawn there after the text.

use crate::theme::Theme;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui};
use nex_convert::Block as Part;
use nex_kernel::Output;
use serde_json::Value;

/// What drawing an output asks the program to do, once it is drawn.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// Opens a table as a CSV document.
    Csv(String),
    /// Opens a file with the system: a page in the browser, a sound.
    File(&'static str, Vec<u8>),
    /// Picks files for a FileUpload widget.
    Upload(String),
    /// Answers `input()`.
    Answer(String),
}

pub struct Block {
    pub kind: Kind,
    /// In points, as it was drawn last; a guess before that.
    pub height: f32,
}

pub enum Kind {
    Table(Box<Table>),
    Markdown(String),
    /// A widget, by its model's id, and what to show without the model.
    Widget(String, String),
    /// A page with scripts (Plotly, Bokeh, Folium).
    Page(String),
}

/// The blocks an output is shown as; none: as text or a picture.
pub fn of_output(o: &Output) -> Vec<Block> {
    if let Some(id) = o.widget() {
        let text = o.text_of("text/plain").unwrap_or("").to_string();
        return vec![Block {
            kind: Kind::Widget(id.to_string(), text),
            height: 28.0,
        }];
    }
    if o.image().is_some() {
        return Vec::new();
    }
    let markdown = |text: String| Block {
        height: 20.0 * (text.lines().count() as f32 + 0.5),
        kind: Kind::Markdown(text),
    };
    if let Some(html) = o.text_of("text/html") {
        return of_html(html);
    }
    // all that Plotly tells of a figure in some environments (no nbformat)
    if let Some(figure) = o.json_of("application/vnd.plotly.v1+json") {
        return vec![Block {
            kind: Kind::Page(plotly_page(figure)),
            height: 26.0,
        }];
    }
    if let Some(m) = o.text_of("text/markdown").filter(|m| !m.trim().is_empty()) {
        return vec![markdown(m.to_string())];
    }
    if let Some(tex) = o.text_of("text/latex").filter(|t| !t.trim().is_empty()) {
        return vec![markdown(formula(tex))];
    }
    Vec::new()
}

/// A page that draws a Plotly figure, as Plotly's own pages do: with its
/// library from its site, in exactly this version.
fn plotly_page(figure: &Value) -> String {
    // nothing in the figure ends the script
    let figure = figure.to_string().replace('<', "\\u003c");
    format!(
        r#"<script src="https://cdn.plot.ly/plotly-4.4.0.min.js" integrity="sha256-SykJdFShghKpPIB5RvR1cUu8GMVMraiuBiWJFWMwAT8=" crossorigin="anonymous"></script>
<div id="figure" style="height:95vh"></div>
<script>
const figure = {figure};
Plotly.newPlot("figure", figure.data, figure.layout, Object.assign({{responsive: true}}, figure.config));
</script>"#
    )
}

/// LaTeX as Jupyter has it (`$\displaystyle x$`) as a block of Markdown.
fn formula(tex: &str) -> String {
    let t = tex.trim();
    if t.starts_with("$$") {
        return t.to_string();
    }
    let inner = t
        .strip_prefix('$')
        .and_then(|t| t.strip_suffix('$'))
        .filter(|t| !t.contains('$'));
    match inner {
        Some(i) => format!("$$\n{i}\n$$"),
        None if t.contains('$') => t.to_string(),
        None => format!("$$\n{t}\n$$"),
    }
}

/// The blocks of a piece of HTML.
pub fn of_html(html: &str) -> Vec<Block> {
    let lower = html.to_ascii_lowercase();
    if ["<script", "<iframe", "<video", "<audio"]
        .iter()
        .any(|t| lower.contains(t))
    {
        return vec![Block {
            kind: Kind::Page(html.to_string()),
            height: 26.0,
        }];
    }
    let import = nex_convert::html::read_file(html.as_bytes());
    let mut out = Vec::new();
    let mut text = Vec::new();
    split(import.document.blocks, &mut text, &mut out);
    flush(&mut text, &mut out);
    out
}

/// Tables on their own, and what is between them as Markdown.
fn split(parts: Vec<Part>, text: &mut Vec<Part>, out: &mut Vec<Block>) {
    for p in parts {
        match p {
            Part::Center(inner) => split(inner, text, out),
            Part::Table(t) => {
                flush(text, out);
                let t = Table::new(&t);
                out.push(Block {
                    height: t.guess(),
                    kind: Kind::Table(Box::new(t)),
                });
            }
            p => text.push(p),
        }
    }
}

fn flush(text: &mut Vec<Part>, out: &mut Vec<Block>) {
    let md = markdown_of(std::mem::take(text));
    if !md.trim().is_empty() {
        out.push(Block {
            height: 20.0 * (md.lines().count() as f32 + 0.5),
            kind: Kind::Markdown(md),
        });
    }
}

fn markdown_of(blocks: Vec<Part>) -> String {
    if blocks.is_empty() {
        return String::new();
    }
    let import = nex_convert::Import {
        document: nex_convert::Document {
            blocks,
            ..Default::default()
        },
        media: Vec::new(),
    };
    import.to_markdown(&|name| name.to_string())
}

/// Formatted text, with its formulas.
pub fn markdown(ui: &mut Ui, cache: &mut egui_commonmark::CommonMarkCache, text: &str) {
    let math = |ui: &mut Ui, tex: &str, inline: bool| crate::md_math::show(ui, tex, inline);
    egui_commonmark::CommonMarkViewer::new()
        .max_image_width(Some(ui.available_width().max(16.0) as usize))
        .render_math_fn(Some(&math))
        .show(ui, cache, text.trim());
}

/// A page with scripts: only a browser shows it.
pub fn page(ui: &mut Ui, html: &str, acts: &mut Vec<Act>) {
    ui.horizontal(|ui| {
        ui.label("This output is an interactive web page.");
        let open = ui
            .button("Open in Browser")
            .on_hover_text("Runs the scripts in it: only for notebooks you trust");
        if open.clicked() {
            let whole = html.to_ascii_lowercase().contains("<html");
            let page = if whole {
                html.to_string()
            } else {
                format!("<!DOCTYPE html>\n<html>\n<head><meta charset=\"utf-8\"><title>Output</title></head>\n<body>\n{html}\n</body>\n</html>\n")
            };
            acts.push(Act::File("html", page.into_bytes()));
        }
    });
}

// ---- tables -------------------------------------------------------------------

/// Rows of a table shown until all of it is asked for.
const ROWS: usize = 30;
const ROW: f32 = 20.0;
const HEAD: f32 = 22.0;
/// The widest a column gets.
const WIDEST: f32 = 340.0;
const PAD: f32 = 8.0;

pub struct Table {
    head: Vec<String>,
    rows: Vec<Vec<String>>,
    /// Columns of numbers stand to the right.
    numbers: Vec<bool>,
    /// The rows as they show.
    order: Vec<usize>,
    /// The column they are sorted by, and whether from the top down.
    sort: Option<(usize, bool)>,
    all: bool,
    widths: Vec<f32>,
}

fn cell_text(blocks: &[Part]) -> String {
    let parts: Vec<String> = blocks
        .iter()
        .map(|b| match b {
            Part::Para(t) => nex_convert::plain(t),
            b => markdown_of(vec![b.clone()]),
        })
        .collect();
    let text = parts.join(" ");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A number as pandas and people write it: `-1,234.5`, `12%`, `NaN`.
fn number(s: &str) -> Option<f64> {
    let t = s.trim().trim_end_matches('%').replace([',', '\u{a0}'], "");
    t.replace('\u{2212}', "-").parse().ok()
}

impl Table {
    fn new(t: &nex_convert::Table) -> Table {
        let n = t.columns();
        let row = |cells: &Vec<Vec<Part>>| -> Vec<String> {
            let mut r: Vec<String> = cells.iter().map(|c| cell_text(c)).collect();
            r.resize(n, String::new());
            r
        };
        let rows: Vec<Vec<String>> = t.rows.iter().map(row).collect();
        let numbers = (0..n)
            .map(|c| {
                let mut any = false;
                rows.iter().all(|r| {
                    let blank = matches!(r[c].as_str(), "" | "..." | "\u{2026}" | "None" | "NaT");
                    let is = number(&r[c]).is_some();
                    any |= is;
                    is || blank
                }) && any
            })
            .collect();
        Table {
            head: row(&t.head),
            order: (0..rows.len()).collect(),
            rows,
            numbers,
            sort: None,
            all: false,
            widths: Vec::new(),
        }
    }

    fn shown(&self) -> usize {
        if self.all {
            self.rows.len()
        } else {
            self.rows.len().min(ROWS)
        }
    }

    fn guess(&self) -> f32 {
        HEAD + self.shown() as f32 * ROW + 34.0
    }

    /// The first click sorts up, the second down, the third not at all.
    fn sort_by(&mut self, c: usize) {
        self.sort = match self.sort {
            Some((s, true)) if s == c => Some((c, false)),
            Some((s, false)) if s == c => None,
            _ => Some((c, true)),
        };
        self.order = (0..self.rows.len()).collect();
        let Some((c, up)) = self.sort else { return };
        let (rows, numbers) = (&self.rows, self.numbers[c]);
        self.order.sort_by(|&a, &b| {
            let (a, b) = (&rows[a][c], &rows[b][c]);
            if !numbers {
                let o = a.to_lowercase().cmp(&b.to_lowercase());
                return if up { o } else { o.reverse() };
            }
            // what is no number is last either way
            match (
                number(a).filter(|n| !n.is_nan()),
                number(b).filter(|n| !n.is_nan()),
            ) {
                (Some(a), Some(b)) if up => a.total_cmp(&b),
                (Some(a), Some(b)) => b.total_cmp(&a),
                (a, b) => b.is_some().cmp(&a.is_some()),
            }
        });
    }

    fn csv(&self) -> String {
        let field = |s: &String| {
            if s.contains([',', '"', '\n']) {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.clone()
            }
        };
        let rows = self.order.iter().map(|&r| &self.rows[r]);
        std::iter::once(&self.head)
            .chain(rows)
            .map(|r| r.iter().map(field).collect::<Vec<_>>().join(",") + "\n")
            .collect()
    }

    fn measure(&mut self, ui: &Ui, font: &FontId) {
        if self.widths.len() == self.head.len() {
            return;
        }
        let width = |s: &str| {
            let g = ui
                .painter()
                .layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE);
            g.size().x
        };
        self.widths = (0..self.head.len())
            .map(|c| {
                // the longest texts, not each one: a table can be long
                let longest = self.rows.iter().map(|r| r[c].as_str());
                let longest = longest.max_by_key(|s| s.chars().count()).unwrap_or("");
                // (room for the arrow of the sorted column)
                let w = width(longest).max(width(&self.head[c]) + 12.0);
                w.clamp(16.0, WIDEST) + 2.0 * PAD
            })
            .collect();
    }

    pub fn show(&mut self, ui: &mut Ui, t: &Theme, acts: &mut Vec<Act>) {
        let font = FontId::proportional(13.0);
        self.measure(ui, &font);
        let total: f32 = self.widths.iter().sum();
        let shown = self.shown();
        let size = vec2(total, HEAD + shown as f32 * ROW);
        let mut sort = None;
        egui::ScrollArea::horizontal()
            .id_salt("table")
            .auto_shrink([true, true])
            .show(ui, |ui| {
                let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
                let seen = ui.clip_rect();
                let p = ui.painter().clone();
                p.rect_filled(rect, 0.0, t.ctrl_bg);
                let head = Rect::from_min_size(rect.min, vec2(total, HEAD));
                p.rect_filled(head, 0.0, t.soft_bg);
                let pointer = resp.hover_pos();
                let first = ((seen.top() - rect.top() - HEAD) / ROW).floor().max(0.0) as usize;
                let last = ((seen.bottom() - rect.top() - HEAD) / ROW).ceil().max(0.0) as usize;
                let last = last.min(shown);
                for i in first..last {
                    let y = rect.top() + HEAD + i as f32 * ROW;
                    let row = Rect::from_min_size(pos2(rect.left(), y), vec2(total, ROW));
                    if pointer.is_some_and(|p| row.contains(p)) {
                        p.rect_filled(row, 0.0, t.hot_bg);
                    } else if i % 2 == 1 {
                        p.rect_filled(row, 0.0, t.soft_bg.gamma_multiply(0.5));
                    }
                }
                let mut x = rect.left();
                for c in 0..self.head.len() {
                    let w = self.widths[c];
                    let column = Rect::from_min_size(pos2(x, rect.top()), vec2(w, size.y));
                    x += w;
                    if !column.intersects(seen) {
                        continue;
                    }
                    let top = Rect::from_min_size(column.min, vec2(w, HEAD));
                    let r = ui.interact(top, ui.scope_id().with(("head", c)), Sense::click());
                    let name = match self.head[c].as_str() {
                        "" => "the first column",
                        n => n,
                    };
                    crate::a11y::button(&r, &crate::said!("Sort by {name}"));
                    if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        sort = Some(c);
                    }
                    let inner = column.shrink2(vec2(PAD - 2.0, 0.0)).intersect(seen);
                    let clip = p.with_clip_rect(inner);
                    let (at, align) = if self.numbers[c] {
                        (column.right() - PAD, Align2::RIGHT_CENTER)
                    } else {
                        (column.left() + PAD, Align2::LEFT_CENTER)
                    };
                    let arrow = match self.sort {
                        Some((s, up)) if s == c => [" \u{25BC}", " \u{25B2}"][up as usize],
                        _ => "",
                    };
                    let title = format!("{}{arrow}", self.head[c]);
                    let bold = FontId::proportional(13.0);
                    clip.text(pos2(at, top.center().y), align, title, bold, t.dim_text);
                    for i in first..last {
                        let y = rect.top() + HEAD + (i as f32 + 0.5) * ROW;
                        let text = &self.rows[self.order[i]][c];
                        let end = text.char_indices().nth(400).map_or(text.len(), |(i, _)| i);
                        clip.text(pos2(at, y), align, &text[..end], font.clone(), t.text);
                    }
                }
                let line = Stroke::new(1.0, t.edge);
                p.hline(rect.x_range(), head.bottom(), line);
                p.rect_stroke(rect, 0.0, line, egui::StrokeKind::Inside);
                // all of a cell that is cut
                if let Some(at) = pointer {
                    let mut x = rect.left();
                    let c = self.widths.iter().position(|w| {
                        x += w;
                        at.x < x
                    });
                    let i = ((at.y - rect.top() - HEAD) / ROW).floor();
                    let row = (i >= 0.0 && (i as usize) < shown).then(|| self.order[i as usize]);
                    if let (Some(c), Some(r)) = (c, row) {
                        let text = &self.rows[r][c];
                        if self.widths[c] >= WIDEST && text.chars().count() > 40 {
                            resp.on_hover_text_at_pointer(text);
                        }
                    }
                }
            });
        if let Some(c) = sort {
            self.sort_by(c);
        }
        ui.horizontal(|ui| {
            let n = self.rows.len();
            if n > ROWS {
                let text = if self.all {
                    crate::native_lang::ui("Show less").into_owned()
                } else {
                    format!("Show all {n} rows")
                };
                if ui.small_button(text).clicked() {
                    self.all = !self.all;
                }
            }
            if ui.small_button("Open as CSV").clicked() {
                acts.push(Act::Csv(self.csv()));
            }
        });
    }
}

/// The colour a widget names: `#0af`, `#00aaff`, or a common name.
pub fn colour(v: Option<&Value>) -> Option<Color32> {
    let s = v?.as_str()?.trim();
    if s.starts_with('#') {
        return Color32::from_hex(s).ok();
    }
    let hex = match s.to_ascii_lowercase().as_str() {
        "black" => 0x000000,
        "white" => 0xFFFFFF,
        "red" => 0xFF0000,
        "green" => 0x008000,
        "lightgreen" => 0x90EE90,
        "lime" => 0x00FF00,
        "blue" => 0x0000FF,
        "lightblue" => 0xADD8E6,
        "navy" => 0x000080,
        "yellow" => 0xFFFF00,
        "orange" => 0xFFA500,
        "purple" => 0x800080,
        "pink" => 0xFFC0CB,
        "brown" => 0xA52A2A,
        "cyan" | "aqua" => 0x00FFFF,
        "teal" => 0x008080,
        "magenta" | "fuchsia" => 0xFF00FF,
        "gray" | "grey" => 0x808080,
        "lightgray" | "lightgrey" => 0xD3D3D3,
        _ => return None,
    };
    let [_, r, g, b] = u32::to_be_bytes(hex);
    Some(Color32::from_rgb(r, g, b))
}
