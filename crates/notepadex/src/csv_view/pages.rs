//! The other pages of the CSV table: a chart of its rows, and a pivot
//! table. Both are of the rows that the filters let through, and are kept
//! for each file.

use super::chart::{self, Artist, Chart, Hint, Look, Plot};
use super::grid::TableView;
use super::pivot::{Pivot, Table};
use super::scene::Scene;
use super::{escape, excel, Rows};
use crate::app::App;
use egui::{vec2, Sense, Ui};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Page {
    #[default]
    Table,
    Chart,
    Pivot,
}

impl Page {
    pub const ALL: [Page; 3] = [Page::Table, Page::Chart, Page::Pivot];

    pub fn label(self) -> &'static str {
        match self {
            Page::Table => "Table",
            Page::Chart => "Chart",
            Page::Pivot => "Pivot Table",
        }
    }
}

/// What the pages show of the file.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Setup {
    pub chart: Option<Chart>,
    pub pivot: Option<Pivot>,
}

/// The numbers worked out, until the table or the setup changes.
#[derive(Default)]
pub struct Done {
    pivot: Option<(u64, Pivot, Table)>,
    plot: Option<(u64, Chart, Option<Pivot>, Plot)>,
}

// ----- kept for each file -----------------------------------------------

const FILE: &str = "csv-views.json";
/// The setups of no more files than these are kept.
const FILES: usize = 200;

#[derive(Default, Serialize, Deserialize)]
struct Entry {
    /// The last one written has the highest number.
    turn: u64,
    #[serde(flatten)]
    setup: Setup,
}

fn read_all() -> BTreeMap<String, Entry> {
    crate::app::read_config(FILE)
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// What a file, or a sheet of a workbook, is kept by.
fn name_of(app: &App, index: usize) -> Option<String> {
    let doc = &app.tabs[index].doc;
    let path = doc.path.as_ref()?.to_string_lossy().into_owned();
    Some(match excel::of(doc) {
        Some(f) => format!("{path}#{}", f.name()),
        None => path,
    })
}

pub fn load(app: &App, index: usize) -> Setup {
    name_of(app, index)
        .and_then(|n| read_all().remove(&n))
        .map(|e| e.setup)
        .unwrap_or_default()
}

fn store(app: &App, index: usize) {
    let Some(name) = name_of(app, index) else {
        return;
    };
    let mut all = read_all();
    let turn = all.values().map(|e| e.turn).max().unwrap_or(0) + 1;
    let setup = app.table_view.setup.clone();
    all.insert(name, Entry { turn, setup });
    while all.len() > FILES {
        let oldest = all.iter().min_by_key(|(_, e)| e.turn);
        let Some(name) = oldest.map(|(n, _)| n.clone()) else {
            break;
        };
        all.remove(&name);
    }
    if let Ok(text) = serde_json::to_string_pretty(&all) {
        let _ = crate::app::write_config(FILE, &text);
    }
}

// ----- the pages --------------------------------------------------------

/// A chart and a pivot table are not lower than this: in a low tab the
/// page scrolls instead.
const LOWEST: f32 = 170.0;

/// The size that is left of a page `height` points high.
fn left(ui: &Ui, height: f32) -> egui::Vec2 {
    let used = ui.cursor().top() - ui.min_rect().top();
    // (less than all of it, or a scroll bar comes and goes)
    let height = (height - used - 1.0).max(LOWEST);
    vec2(ui.available_width().max(160.0), height).floor()
}

/// Something a button asks for.
enum Ask {
    Copy(Vec<Vec<String>>),
    Open(Vec<Vec<String>>),
    Chart,
    Picture(Scene, How),
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    Copy,
    Png,
    Svg,
}

pub fn ui(app: &mut App, ui: &mut Ui, index: usize) {
    let mut setup = std::mem::take(&mut app.table_view.setup);
    let before = setup.clone();
    let mut done = std::mem::take(&mut app.table_view.done);
    let mut asks = Vec::new();
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let mut page = ui.new_child(egui::UiBuilder::new().max_rect(full.shrink2(vec2(6.0, 4.0))));
    page.set_clip_rect(full.intersect(ui.clip_rect()));
    // bars that are always in sight, as those of the table
    page.spacing_mut().scroll = egui::style::ScrollStyle {
        bar_width: crate::scroll_bar::BAR - 4.0,
        ..egui::style::ScrollStyle::solid()
    };
    egui::ScrollArea::vertical()
        .id_salt(("csv_page", app.table_view.page.label()))
        .auto_shrink([false, false])
        .show_viewport(&mut page, |ui, view| match app.table_view.page {
            Page::Pivot => pivot_page(app, ui, &mut setup, &mut done, &mut asks, view.height()),
            _ => chart_page(app, ui, &mut setup, &mut done, &mut asks, view.height()),
        });
    let tv = &mut app.table_view;
    // one that was only guessed is guessed again another time
    let guessed = |now: bool, was: bool| now && !was;
    let new = guessed(setup.chart.is_some(), before.chart.is_some())
        || guessed(setup.pivot.is_some(), before.pivot.is_some());
    if setup != before && !new {
        tv.changed_at = Some(ui.input(|i| i.time));
    }
    tv.setup = setup;
    tv.done = done;
    if let Some(at) = tv.changed_at {
        // not at each letter of a title
        let wait = at + 0.8 - ui.input(|i| i.time);
        if wait <= 0.0 {
            tv.changed_at = None;
            store(app, index);
        } else {
            let wait = std::time::Duration::from_secs_f64(wait);
            ui.ctx().request_repaint_after(wait);
        }
    }
    let ctx = ui.ctx().clone();
    for ask in asks {
        answer(app, &ctx, index, ask);
    }
}

fn answer(app: &mut App, ctx: &egui::Context, index: usize, ask: Ask) {
    match ask {
        Ask::Copy(lines) => {
            ctx.copy_text(super::edits::write_block(&lines));
            app.notify(ctx, "Copied the pivot table");
        }
        Ask::Open(lines) => {
            let delim = if app.table_view.comma() { ';' } else { ',' };
            let mut text = String::new();
            for line in lines {
                let line: Vec<String> = line.iter().map(|v| escape(v, delim)).collect();
                text.push_str(&line.join(&delim.to_string()));
                text.push('\n');
            }
            app.new_document();
            let tab = app.tab();
            tab.doc.insert(&text);
            tab.doc.set_caret(0, false);
            tab.untitled = "pivot table.csv".into();
            let id = tab.id;
            app.tables.on.insert(id);
            if let Some(l) = nex_core::lang::by_name("csv") {
                app.lsp.chosen.insert(id, l);
            }
        }
        Ask::Chart => {
            let tv = &mut app.table_view;
            tv.setup.chart = None;
            tv.chart_pivot = true;
            tv.page = Page::Chart;
        }
        Ask::Picture(scene, how) => {
            let svg = scene.svg();
            let result = match how {
                How::Svg => {
                    excel::export(app, ctx, index, svg.as_bytes(), ("SVG picture", "svg"));
                    Ok(())
                }
                How::Png => crate::convert_ui::svg_to_png(svg.as_bytes(), 2.0).map(|png| {
                    excel::export(app, ctx, index, &png, ("PNG picture", "png"));
                }),
                How::Copy => crate::md_images::parse_svg(svg.as_bytes())
                    .and_then(|tree| crate::md_images::rasterize_svg(&tree, 2.0))
                    .map(|picture| {
                        ctx.copy_image(picture);
                        app.notify(ctx, "Copied the chart as a picture");
                    }),
            };
            if let Err(e) = result {
                let text = format!("The picture of the chart could not be made: {e}");
                app.dialogs.message(super::TITLE, text);
            }
        }
    }
    ctx.request_repaint();
}

/// The pivot table of `pivot`, worked out again when something changed.
fn worked_out<'a>(
    tv: &TableView,
    data: &dyn Rows,
    pivot: &Pivot,
    done: &'a mut Option<(u64, Pivot, Table)>,
) -> &'a Table {
    let old = done
        .take()
        .filter(|(stamp, p, _)| *stamp == tv.stamp && p == pivot);
    let now = old.unwrap_or_else(|| {
        let table = pivot.work_out(data, tv.comma());
        (tv.stamp, pivot.clone(), table)
    });
    &done.insert(now).2
}

fn pivot_page(
    app: &App,
    ui: &mut Ui,
    setup: &mut Setup,
    done: &mut Done,
    asks: &mut Vec<Ask>,
    height: f32,
) {
    let tv = &app.table_view;
    let data = tv.data();
    let pivot = setup.pivot.get_or_insert_with(|| Pivot::guess(&data));
    pivot.fit(data.columns());
    pivot.controls(ui, &data);
    let table = worked_out(tv, &data, pivot, &mut done.pivot);
    let filled = !table.cells.is_empty();
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut pivot.totals, "Totals");
        if !filled {
            ui.disable();
        }
        if ui.button("Chart It").clicked() {
            asks.push(Ask::Chart);
        }
        if ui.button("Copy").clicked() {
            asks.push(Ask::Copy(table.lines()));
        }
        let open = ui.button("Open as CSV");
        if open.on_hover_text("In a new tab").clicked() {
            asks.push(Ask::Open(table.lines()));
        }
    });
    ui.separator();
    if let Some(note) = &table.note {
        ui.label(note);
    } else if !filled {
        ui.label("Choose the columns whose values make the rows, and what to add up under Values.");
    } else {
        let layout = egui::Layout::top_down(egui::Align::Min);
        let size = left(ui, height);
        ui.allocate_ui_with_layout(size, layout, |ui| table.show(ui, &app.theme));
    }
}

fn chart_page(
    app: &App,
    ui: &mut Ui,
    setup: &mut Setup,
    done: &mut Done,
    asks: &mut Vec<Ask>,
    height: f32,
) {
    let tv = &app.table_view;
    let data = tv.data();
    let of_pivot = setup.chart.as_ref().map_or(tv.chart_pivot, |c| c.pivot);
    if of_pivot && setup.pivot.is_none() {
        setup.pivot = Some(Pivot::guess(&data));
    }
    if let Some(p) = &mut setup.pivot {
        p.fit(data.columns());
    }
    let table = match (&setup.pivot, of_pivot) {
        (Some(p), true) => Some(worked_out(tv, &data, p, &mut done.pivot)),
        _ => None,
    };
    let rows: &dyn Rows = match table {
        Some(t) => t,
        None => &data,
    };
    let chart = setup
        .chart
        .get_or_insert_with(|| Chart::guess(rows, of_pivot));
    // a pivot table that is empty for a moment takes no column away
    if rows.columns() > 0 {
        chart.fit(rows.columns());
    }
    let other = chart.controls(ui, rows, setup.pivot.is_some());
    if other {
        // the columns of the other table are guessed in the next frame
        let to = Chart::default();
        *chart = Chart {
            kind: chart.kind,
            title: std::mem::take(&mut chart.title),
            pivot: chart.pivot,
            series: Vec::new(),
            ..to
        };
        ui.ctx().request_repaint();
        ui.data_mut(|d| d.insert_temp(tv.id("chart_other"), true));
        return;
    }
    let again = tv.id("chart_other");
    if ui.data_mut(|d| d.remove_temp::<bool>(again)) == Some(true) {
        let new = Chart::guess(rows, of_pivot);
        chart.x = new.x;
        chart.series = new.series;
        chart.join = new.join;
    }
    let of = of_pivot.then(|| setup.pivot.clone()).flatten();
    let old = done
        .plot
        .take()
        .filter(|(stamp, c, p, _)| *stamp == tv.stamp && c == chart && *p == of);
    let now = old.unwrap_or_else(|| (tv.stamp, chart.clone(), of, chart.plot(rows)));
    let plot = &done.plot.insert(now).3;

    let mut how = None;
    ui.horizontal_wrapped(|ui| {
        for (text, h) in [
            ("Copy Picture", How::Copy),
            ("Save as PNG…", How::Png),
            ("Save as SVG…", How::Svg),
        ] {
            if ui.button(text).clicked() {
                how = Some(h);
            }
        }
    });
    chart::note(ui, plot);
    ui.separator();

    let size = left(ui, height);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let ctx = ui.ctx().clone();
    let measure = |text: &str, size: f32| {
        let font = egui::FontId::proportional(size);
        ctx.fonts_mut(|f| {
            f.layout_no_wrap(text.to_owned(), font, egui::Color32::WHITE)
                .size()
                .x
        })
    };
    let artist = Artist {
        look: Look::of(&app.theme, tv.comma()),
        measure: &measure,
    };
    let (scene, hints) = artist.draw(chart, plot, size);
    let p = ui.painter_at(rect);
    scene.paint(&p, rect.min);
    let name = match chart.title.trim() {
        "" => crate::native_lang::ui("Chart").into_owned(),
        t => crate::said!("Chart: {t}"),
    };
    crate::a11y::label(ui, tv.id("chart"), rect, &name);
    if let Some(at) = resp.hover_pos() {
        if let Some(hint) = Hint::find(&hints, at - rect.min.to_vec2()) {
            if let Some(band) = hint.band() {
                let band = band.translate(rect.min.to_vec2());
                p.rect_filled(band, 0.0, app.theme.text.gamma_multiply(0.06));
            }
            resp.on_hover_ui_at_pointer(|ui| {
                let mut lines = hint.text.lines();
                ui.strong(lines.next().unwrap_or(""));
                for line in lines {
                    ui.label(line);
                }
            });
        }
    }
    if let Some(how) = how {
        // for a document, whatever the colours of the window are
        let artist = Artist {
            look: Look::paper(tv.comma()),
            measure: &measure,
        };
        let size = size.max(vec2(480.0, 320.0));
        asks.push(Ask::Picture(artist.draw(chart, plot, size).0, how));
    }
}
