//! The cells of a notebook as fields to type in: a box around each cell's
//! text, a button beside it that runs the cell, and, on the line of its
//! `# %%` marker, buttons that add a cell below. The text stays the
//! document's: the caret, search, undo and everything else go through all of
//! it. A marker shows as text while the caret or the selection is on it.
//!
//! What works in a cell but not in a Python file is not underlined there
//! ([`Known::expected`]): IPython's own commands (`%matplotlib inline`,
//! `!pip install`), the value on the last line, and remarks on style.

use super::{jobs_of, notebook_of, store_of, RunState, CMD_REPL_RUN};
use crate::app::App;
use crate::theme::Theme;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui};
use nex_core::{Document, TextState};
use nex_kernel::cells::{self, Cell};
use nex_kernel::CellKind;
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

/// The room left of the text, for the button.
pub const INDENT: f32 = 34.0;
/// How far the box goes past the text.
pub const EDGE: f32 = 6.0;

/// What the editor draws of the cells in a view (set before each frame).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Drawn {
    /// The boxes, from top to bottom.
    pub boxes: Vec<Field>,
    /// The lines of markers whose text is not drawn.
    pub markers: BTreeSet<usize>,
    pub fill: Color32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    /// The line its cell starts on.
    pub cell: usize,
    /// The first and last line in the box.
    pub first: usize,
    pub last: usize,
}

/// Where the editor put a box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldSpot {
    pub field: Field,
    pub rect: Rect,
    /// The part of the text area that is seen.
    pub clip: Rect,
    /// The height of a row of text.
    pub row_h: f32,
    /// The editor has the keyboard.
    pub focused: bool,
}

/// What is known of a notebook's text.
pub struct Known {
    of: TextState,
    cells: Arc<Vec<(Cell, usize)>>,
    /// Lines that are for IPython, not for Python.
    magic: HashSet<usize>,
}

impl Known {
    fn read(doc: &Document, python: bool) -> Known {
        let text = doc.text();
        let lines: Vec<&str> = text.split('\n').collect();
        let cells = cells::split_lines(&lines);
        let mut magic = HashSet::new();
        for c in cells
            .iter()
            .filter(|c| python && c.kind == CellKind::Code && c.body < c.end)
        {
            magic.extend(magic_lines(&lines[c.body..c.end]).map(|l| c.body + l));
        }
        let cells = cells.into_iter().map(|c| {
            let last = c.last_line(&lines);
            (c, last)
        });
        Known {
            of: doc.text_state(),
            cells: Arc::new(cells.collect()),
            magic,
        }
    }

    pub fn is_magic(&self, line: usize) -> bool {
        self.magic.contains(&line)
    }

    /// Whether a language server's remark `code` on lines `first..=last` is
    /// about what is as it should be in a notebook.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn expected(&self, code: Option<&str>, first: usize, last: usize) -> bool {
        if self.is_magic(first) {
            return true;
        }
        let Some(code) = code else { return false };
        // the value a cell shows
        let shows = |line| self.cells.iter().any(|(_, l)| *l == line);
        is_style(code) || (is_unused_value(code) && shows(last))
    }
}

/// The lines of a cell that are IPython's: `%magic`, `!command`, `name?`,
/// and all of a `%%bash` cell.
fn magic_lines<'a>(lines: &'a [&'a str]) -> impl Iterator<Item = usize> + 'a {
    let first = lines.iter().find(|l| !l.trim().is_empty());
    let whole = first
        .and_then(|l| l.trim_start().strip_prefix("%%"))
        .is_some_and(|l| {
            let name = l.split_whitespace().next().unwrap_or("");
            // those that are followed by Python
            !["time", "timeit", "capture", "prun", "python", "python3"].contains(&name)
        });
    let named = |t: &str| t.starts_with(|c: char| c.is_alphabetic() || c == '_');
    let own = move |line: &str| {
        let t = line.trim();
        // also `files = !ls` and `spent = %timeit -o f()`
        let from_it = t.split_once('=').is_some_and(|(to, from)| {
            let to = to.trim();
            let from = from.trim_start();
            !to.is_empty()
                && to.chars().all(|c| c.is_alphanumeric() || "_, ".contains(c))
                && (from.starts_with('!') || from.strip_prefix('%').is_some_and(named))
        });
        from_it
            || (t.starts_with('!') && !t.starts_with("!="))
            || t.strip_prefix('%')
                .is_some_and(|r| named(r.strip_prefix('%').unwrap_or(r)))
            || (!t.contains(['#', '"', '\'']) && (t.starts_with('?') || t.ends_with('?')))
    };
    (0..lines.len()).filter(move |&i| whole || own(lines[i]))
}

/// Rules about how code is laid out, not about what it does: isort's,
/// pycodestyle's and the like. The order of the imports, a `;`.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn is_style(code: &str) -> bool {
    let digits = code.trim_start_matches(|c: char| c.is_ascii_uppercase());
    let set = &code[..code.len() - digits.len()];
    if digits.len() < 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    match set {
        // (W6 is about code that will not work)
        "W" => !digits.starts_with('6'),
        // E7 and E9 have mistakes among them
        "E" => digits.starts_with(['1', '2', '3', '4', '5']) || digits.starts_with("70"),
        "I" | "D" | "Q" | "COM" => true,
        _ => false,
    }
}

/// "This value is not used", as Ruff, Pyright and Pylint call it.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn is_unused_value(code: &str) -> bool {
    const RULES: [&str; 7] = [
        "B015",
        "B018",
        "reportUnusedExpression",
        "reportUnusedCallResult",
        "W0104",
        "W0106",
        "pointless-statement",
    ];
    RULES.contains(&code)
}

/// What is known of the notebook in tab `di`; None: it is none.
pub fn known(app: &mut App, di: usize) -> Option<Arc<Known>> {
    let tab = app.tabs.get(di)?;
    let nb = notebook_of(&tab.doc)?;
    let now = tab.doc.text_state();
    if let Some(k) = app.repl.known.get(&tab.id).filter(|k| k.of == now) {
        return Some(k.clone());
    }
    let k = Arc::new(Known::read(&tab.doc, nb.notebook.language() == "python"));
    app.repl.known.insert(tab.id, k.clone());
    Some(k)
}

/// Before view `index` of tab `di`'s document is drawn.
pub fn prepare(app: &mut App, index: usize, di: usize) {
    let known = known(app, di);
    // right to left, or beside another version: as text
    let view = &app.tabs[index].view;
    let Some(known) = known.filter(|_| !view.rtl && view.compare.is_none()) else {
        app.tabs[index].view.cells = None;
        return;
    };
    let doc = &app.tabs[di].doc;
    let sel = (di != index)
        .then_some(app.tabs[index].split.saved_sel)
        .flatten()
        .unwrap_or(doc.sel);
    let (from, to) = (doc.line_of(sel.start()), doc.line_of(sel.end()));
    let caret = doc.line_of(sel.caret);
    let c = &app.theme.editor;
    let mut drawn = Drawn {
        fill: mix(c.bg, c.fg, if app.theme.is_dark() { 0.06 } else { 0.035 }),
        ..Drawn::default()
    };
    for (cell, last) in known.cells.iter() {
        if cell.marked && !(from..=to).contains(&cell.start) {
            drawn.markers.insert(cell.start);
        }
        if cell.body >= cell.end {
            continue;
        }
        // a line is added to the end of a cell: in the box as well
        let typed = if cell.contains(caret) { caret } else { 0 };
        drawn.boxes.push(Field {
            cell: cell.start,
            first: cell.body,
            last: typed.max(*last).max(cell.body),
        });
    }
    let view = &mut app.tabs[index].view;
    if view.cells.as_deref() != Some(&drawn) {
        view.cells = Some(Arc::new(drawn));
    }
}

fn mix(a: Color32, b: Color32, part: f32) -> Color32 {
    let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * part).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

enum Do {
    Run,
    Stop,
    Add(CellKind),
}

/// Over the text of view `index`, once it is drawn.
pub fn overlay(app: &mut App, ui: &mut Ui, index: usize, di: usize) {
    let spots = app.tabs[index].view.cell_spots.clone();
    if spots.is_empty() {
        return;
    }
    let Some(known) = known(app, di) else { return };
    let theme = app.theme;
    let caret = app.tabs[di].doc.line_of(app.tabs[di].doc.sel.caret);
    let read_only = app.tabs[index].view.read_only || app.tabs[index].view.watching;
    let shortcut = app.shortcut_text(CMD_REPL_RUN);
    // the lines with a run that has not ended
    let running: Vec<usize> = store_of(app, di)
        .map(|s| {
            let s = super::lock(&s);
            let doc = &app.tabs[di].doc;
            s.runs
                .iter()
                .filter(|r| matches!(r.state, RunState::Queued | RunState::Running))
                .map(|r| doc.line_of_mark(&r.mark))
                .collect()
        })
        .unwrap_or_default();
    let mut wanted = None;
    for s in spots {
        let Some((cell, _)) = known.cells.iter().find(|(c, _)| c.start == s.field.cell) else {
            continue;
        };
        let id = egui::Id::unique(("repl_cell", index, cell.start));
        let inside = s.focused && cell.contains(caret);
        let painter = ui.painter().with_clip_rect(s.clip);
        let edge = if inside { theme.accent } else { theme.edge };
        let width = if inside { 1.5 } else { 1.0 };
        painter.rect_stroke(
            s.rect,
            4.0,
            Stroke::new(width, edge),
            egui::StrokeKind::Inside,
        );
        let size = s.row_h.clamp(16.0, 24.0);
        if cell.kind == CellKind::Code && cfg!(not(target_arch = "wasm32")) {
            let at = pos2(
                s.rect.left() - 4.0 - size / 2.0,
                s.rect.top() + s.row_h / 2.0,
            );
            let r = Rect::from_center_size(at, vec2(size, size));
            let stops = running.iter().any(|l| cell.contains(*l));
            if r.intersect(s.clip).is_positive() && run_button(ui, &theme, r, s.clip, id, stops) {
                wanted = Some((cell.clone(), if stops { Do::Stop } else { Do::Run }));
            }
            let tip = match (stops, &shortcut) {
                (true, _) => crate::native_lang::ui("Interrupt Kernel").into_owned(),
                (false, Some(k)) => crate::said!("Run Cell ({k})"),
                (false, None) => crate::native_lang::ui("Run Cell").into_owned(),
            };
            if let Some(resp) = ui.ctx().read_response(id) {
                resp.on_hover_text(tip);
            }
        }
        // the row of the marker, when that is not drawn as text
        let drawn = app.tabs[index].view.cells.as_ref();
        if !drawn.is_some_and(|d| d.markers.contains(&cell.start)) {
            continue;
        }
        let row = Rect::from_min_max(
            pos2(s.rect.left(), s.rect.top() - s.row_h),
            pos2(s.rect.right(), s.rect.top()),
        );
        if !row.intersect(s.clip).is_positive() {
            continue;
        }
        let kind = match cell.kind {
            CellKind::Code => "",
            CellKind::Markdown => "Markdown",
            CellKind::Raw => "Raw text",
        };
        let label = match (kind, cell.title.as_str()) {
            ("", t) => t.to_string(),
            (k, "") => k.to_string(),
            (k, t) => format!("{k}: {t}"),
        };
        let font = FontId::proportional((s.row_h * 0.72).clamp(9.0, 14.0));
        let left = row.left_center() + vec2(2.0, 0.0);
        let wide = painter
            .text(
                left,
                Align2::LEFT_CENTER,
                label,
                font.clone(),
                theme.dim_text,
            )
            .width();
        let over = ui.rect_contains_pointer(row.union(s.rect).intersect(s.clip));
        if read_only || !(over || inside) {
            continue;
        }
        let mut right = row.right();
        for (name, kind, tip) in [
            ("+ Text", CellKind::Markdown, "Add a Markdown cell below"),
            ("+ Code", CellKind::Code, "Add a code cell below"),
        ] {
            let g = painter.layout_no_wrap(name.into(), font.clone(), theme.dim_text);
            let r = Rect::from_min_max(
                pos2(right - g.size().x - 10.0, row.top() + 1.0),
                pos2(right, row.bottom() - 2.0),
            );
            if r.left() < left.x + wide {
                break;
            }
            right = r.left() - 4.0;
            let resp = ui
                .interact(r.intersect(s.clip), id.with(name), Sense::click_and_drag())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tip);
            crate::a11y::button(&resp, tip);
            let fore = if resp.hovered() {
                painter.rect_filled(r, 3.0, theme.hot_bg);
                theme.text
            } else {
                theme.dim_text
            };
            let at = r.center() - g.size() / 2.0;
            painter.galley_with_override_text_color(at, g, fore);
            if resp.clicked() {
                wanted = Some((cell.clone(), Do::Add(kind)));
            }
        }
    }
    let ctx = ui.ctx().clone();
    match wanted {
        Some((cell, Do::Add(kind))) => add(app, index, di, &cell, kind),
        #[cfg(not(target_arch = "wasm32"))]
        Some((cell, Do::Run)) => {
            let jobs = jobs_of(&app.tabs[di].doc, &cell);
            super::desktop::execute(app, &ctx, di, jobs);
        }
        #[cfg(not(target_arch = "wasm32"))]
        Some((_, Do::Stop)) => super::desktop::run(app, &ctx, super::CMD_REPL_INTERRUPT, di),
        #[cfg(target_arch = "wasm32")]
        Some((cell, Do::Run | Do::Stop)) => drop(jobs_of(&app.tabs[di].doc, &cell)),
        None => return,
    }
    ctx.request_repaint();
}

/// The round button beside a cell; true: it was clicked.
fn run_button(ui: &Ui, theme: &Theme, r: Rect, clip: Rect, id: egui::Id, stops: bool) -> bool {
    let resp = ui
        .interact(r.intersect(clip), id, Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    crate::a11y::button(
        &resp,
        if stops {
            "Interrupt Kernel"
        } else {
            "Run Cell"
        },
    );
    let painter = ui.painter().with_clip_rect(clip);
    if resp.hovered() {
        painter.circle_filled(r.center(), r.width() / 2.0, theme.hot_bg);
    }
    let (c, h) = (r.center(), r.width() * 0.24);
    if stops {
        painter.rect_filled(
            Rect::from_center_size(c, vec2(h, h) * 2.0),
            1.0,
            theme.error,
        );
    } else {
        let go = if theme.is_dark() {
            Color32::from_rgb(0x5C, 0xC8, 0x6A)
        } else {
            Color32::from_rgb(0x1E, 0x7E, 0x34)
        };
        painter.add(egui::Shape::convex_polygon(
            vec![
                c + vec2(-h * 0.8, -h * 1.1),
                c + vec2(h * 1.2, 0.0),
                c + vec2(-h * 0.8, h * 1.1),
            ],
            go,
            Stroke::NONE,
        ));
    }
    resp.clicked()
}

/// Puts an empty cell under `cell`, with the caret in it.
fn add(app: &mut App, index: usize, di: usize, cell: &Cell, kind: CellKind) {
    let Some(nb) = notebook_of(&app.tabs[di].doc) else {
        return;
    };
    let c = nb.notebook.comment();
    let (tag, body) = match kind {
        CellKind::Markdown => (" [markdown]", format!("{c} ")),
        _ => ("", String::new()),
    };
    let doc = &mut app.tabs[di].doc;
    let cell_text = format!("{c} %%{tag}\n{body}");
    let caret = if cell.end < doc.len_lines() {
        let at = doc.line_start(cell.end);
        // a blank line between the cells, as there is between all
        doc.replace_range(at, at, &format!("{cell_text}\n\n"));
        at + cell_text.chars().count()
    } else {
        let at = doc.len_chars();
        let apart = if doc.line_start(doc.len_lines() - 1) == at {
            "\n"
        } else {
            "\n\n"
        };
        doc.replace_range(at, at, &format!("{apart}{cell_text}"));
        doc.len_chars()
    };
    if di == index {
        doc.set_caret(caret, false);
    }
    let view = &mut app.tabs[index].view;
    view.reveal_caret = di == index;
    view.focus = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_ipython_reads_is_not_python() {
        let of = |text: &str| -> Vec<usize> {
            let lines: Vec<&str> = text.split('\n').collect();
            magic_lines(&lines).collect()
        };
        let text = "%matplotlib inline\nimport os\n!pip install x\nfiles = !ls\n\
                    t = %timeit -o f()\nos.path?\nx = (a\n  % b)\nx != 1\nprint('why?')\nx = 5 % 2";
        assert_eq!(of(text), [0, 2, 3, 4, 5]);
        assert_eq!(of("\n%%bash\nls | wc\n"), [0, 1, 2, 3]);
        assert_eq!(of("%%time\nf()"), [0]);
    }

    #[test]
    fn what_a_notebook_does_is_expected() {
        let doc = Document::from_text("# %%\n%matplotlib inline\nx\ndf\n\n# %%\nimport b, a\n");
        let k = Known::read(&doc, true);
        assert!(k.expected(None, 1, 1));
        // only the last value of a cell shows
        assert!(!k.expected(Some("B018"), 2, 2));
        assert!(k.expected(Some("B018"), 3, 3));
        assert!(k.expected(Some("reportUnusedExpression"), 3, 3));
        assert!(k.expected(Some("I001"), 6, 6));
        for style in ["E401", "E702", "W291", "COM812"] {
            assert!(k.expected(Some(style), 6, 6), "{style}");
        }
        for mistake in [
            "F821",
            "E999",
            "E711",
            "W605",
            "INP001",
            "invalid-syntax",
            "SIM102",
        ] {
            assert!(!k.expected(Some(mistake), 6, 6), "{mistake}");
        }
        assert!(!k.expected(None, 6, 6));
        // in other languages these lines are code
        assert!(!Known::read(&doc, false).is_magic(1));
    }
}
