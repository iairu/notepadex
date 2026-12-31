//! Charts of the CSV table, or of its pivot table.

use super::formula::show_number;
use super::pivot::{short, Sum};
use super::scene::{Mark, Round, Scene};
use super::Rows;
use crate::theme::Theme;
use egui::{pos2, vec2, Align2, Color32, Pos2, Rect, RichText, Ui, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Column,
    Bar,
    Line,
    Area,
    Pie,
    Scatter,
}

impl Kind {
    const ALL: [Kind; 6] = [
        Kind::Column,
        Kind::Bar,
        Kind::Line,
        Kind::Area,
        Kind::Pie,
        Kind::Scatter,
    ];

    fn label(self) -> &'static str {
        match self {
            Kind::Column => "Columns",
            Kind::Bar => "Bars",
            Kind::Line => "Lines",
            Kind::Area => "Area",
            Kind::Pie => "Pie",
            Kind::Scatter => "Scatter",
        }
    }

    /// The most columns it can show apart.
    fn series(self) -> usize {
        match self {
            Kind::Pie => 1,
            // points of more colours can't be told apart by everyone
            Kind::Scatter => 3,
            _ => LIGHT.len(),
        }
    }

    fn stacks(self) -> bool {
        matches!(self, Kind::Column | Kind::Bar | Kind::Area)
    }
}

/// Told apart also by people who are colour-blind, in this order.
const LIGHT: [u32; 8] = [
    0x257de0, 0xf47230, 0x00b894, 0xf2a600, 0xee7fac, 0x008a17, 0x6a4ce2, 0xec4647,
];
const DARK: [u32; 8] = [
    0x338ced, 0xe76624, 0x00a888, 0xd28e05, 0xe24d8b, 0x0aac23, 0x9887ef, 0xeb6263,
];

/// More groups than these are left out.
const MOST_BARS: usize = 200;
const MOST_POINTS: usize = 20_000;
/// A pie has no more slices: the smallest are one.
const SLICES: usize = 8;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chart {
    pub kind: Kind,
    /// The column with the names of the groups, or the horizontal axis.
    pub x: Option<usize>,
    pub series: Vec<usize>,
    pub title: String,
    /// Of the pivot table instead of the table.
    pub pivot: bool,
    pub stacked: bool,
    /// What becomes of rows with the same name; none: each is shown.
    pub join: Option<Sum>,
    pub values: bool,
}

impl Default for Chart {
    fn default() -> Self {
        Chart {
            kind: Kind::Column,
            x: None,
            series: Vec::new(),
            title: String::new(),
            pivot: false,
            stacked: false,
            join: None,
            values: true,
        }
    }
}

/// The numbers of a chart.
#[derive(Default)]
pub struct Plot {
    pub labels: Vec<String>,
    /// Horizontal places of a scatter chart.
    xs: Vec<f64>,
    x_name: String,
    /// Each with its colour, which stays when another is taken away.
    series: Vec<(String, usize, Vec<Option<f64>>)>,
    pub note: Option<String>,
}

impl Chart {
    /// The first column with texts against the first with numbers.
    pub fn guess(data: &dyn Rows, pivot: bool) -> Chart {
        let numbers = super::number_columns(data);
        let x = (0..data.columns()).find(|c| !numbers.contains(c));
        let series: Vec<usize> = match pivot {
            true => numbers.iter().copied().take(LIGHT.len()).collect(),
            false => numbers.iter().copied().take(1).collect(),
        };
        let mut out = Chart {
            x,
            series,
            pivot,
            ..Default::default()
        };
        if let Some(x) = x {
            let mut seen = std::collections::HashSet::new();
            if !(0..data.len()).all(|r| seen.insert(data.text(r, x))) {
                out.join = Some(Sum::Total);
            }
            let dates = (0..data.len().min(50)).all(|r| super::pivot::is_date(data.text(r, x)));
            if dates && data.len() > 1 {
                out.kind = Kind::Line;
            }
        }
        out
    }

    pub fn moved(&mut self, to: &dyn Fn(usize) -> Option<usize>) {
        self.x = self.x.and_then(to);
        self.series.retain_mut(|c| to(*c).map(|n| *c = n).is_some());
    }

    pub fn fit(&mut self, columns: usize) {
        self.moved(&|c| (c < columns).then_some(c));
    }

    pub fn plot(&self, data: &dyn Rows) -> Plot {
        let mut out = Plot {
            x_name: self.x.map_or(String::new(), |x| data.name(x)),
            ..Default::default()
        };
        let shown: Vec<usize> = self
            .series
            .iter()
            .copied()
            .take(self.kind.series())
            .collect();
        if shown.len() < self.series.len() {
            out.note = Some(match self.kind {
                Kind::Pie => "A pie shows one column: the first of those chosen".into(),
                k => format!("Only the first {} columns are shown", k.series()),
            });
        }
        if self.kind == Kind::Scatter {
            let x = |r: usize| match self.x {
                Some(c) => data.number(r, c),
                None => Some(r as f64 + 1.0),
            };
            let rows: Vec<usize> = (0..data.len())
                .filter(|r| x(*r).is_some())
                .take(MOST_POINTS)
                .collect();
            if rows.is_empty() && data.len() > 0 {
                out.note = Some("Choose a column with numbers for the horizontal axis".into());
            } else if rows.len() == MOST_POINTS {
                out.note = Some(format!("Only the first {MOST_POINTS} rows are shown"));
            }
            out.xs = rows.iter().filter_map(|r| x(*r)).collect();
            for (i, c) in shown.iter().enumerate() {
                let values = rows.iter().map(|r| data.number(*r, *c)).collect();
                out.series.push((data.name(*c), i, values));
            }
            return out;
        }
        let label = |r: usize| match self.x {
            Some(c) => data.text(r, c).trim().to_string(),
            None => (r + 1).to_string(),
        };
        let mut groups: Vec<Vec<usize>> = Vec::new();
        match self.join.filter(|_| self.x.is_some()) {
            Some(_) => {
                let mut places: HashMap<String, usize> = HashMap::new();
                for r in 0..data.len() {
                    let name = label(r);
                    let place = *places.entry(name.clone()).or_insert_with(|| {
                        out.labels.push(name);
                        groups.push(Vec::new());
                        groups.len() - 1
                    });
                    groups[place].push(r);
                }
            }
            None => {
                out.labels = (0..data.len()).map(label).collect();
                groups = (0..data.len()).map(|r| vec![r]).collect();
            }
        }
        let most = match self.kind {
            Kind::Line | Kind::Area => MOST_POINTS,
            Kind::Pie => usize::MAX,
            _ => MOST_BARS,
        };
        if groups.len() > most {
            out.note = Some(format!(
                "Only the first {most} of {} groups are shown. A filter or a pivot table makes fewer.",
                groups.len()
            ));
            groups.truncate(most);
            out.labels.truncate(most);
        }
        for (i, c) in shown.iter().enumerate() {
            let values = groups
                .iter()
                .map(|rows| {
                    let filled = || {
                        rows.iter()
                            .filter(|r| !data.text(**r, *c).trim().is_empty())
                    };
                    let numbers = || rows.iter().filter_map(|r| data.number(*r, *c));
                    let n = numbers().count();
                    match self.join {
                        Some(Sum::Count) => Some(filled().count() as f64),
                        Some(Sum::Different) => {
                            let all: std::collections::HashSet<&str> =
                                filled().map(|r| data.text(*r, *c).trim()).collect();
                            Some(all.len() as f64)
                        }
                        _ if n == 0 => None,
                        Some(Sum::Average) => Some(numbers().sum::<f64>() / n as f64),
                        Some(Sum::Smallest) => numbers().reduce(f64::min),
                        Some(Sum::Largest) => numbers().reduce(f64::max),
                        Some(Sum::Total) | None => Some(numbers().sum()),
                    }
                })
                .collect();
            let name = match self.join.filter(|j| *j != Sum::Total) {
                Some(j) => format!("{} of {}", j.label(), data.name(*c)),
                None => data.name(*c),
            };
            out.series.push((name, i, values));
        }
        out
    }

    /// What the chart shows and how.
    pub fn controls(&mut self, ui: &mut Ui, data: &dyn Rows, has_pivot: bool) -> bool {
        let mut other = false;
        let names: Vec<String> = (0..data.columns()).map(|c| data.name(c)).collect();
        let name = |c: usize| short(names.get(c).map_or("", String::as_str));
        ui.horizontal_wrapped(|ui| {
            ui.label("Chart:");
            egui::ComboBox::from_id_salt("csv_chart_kind")
                .selected_text(self.kind.label())
                .width(90.0)
                .show_ui(ui, |ui| {
                    for k in Kind::ALL {
                        ui.selectable_value(&mut self.kind, k, k.label());
                    }
                });
            if has_pivot || self.pivot {
                ui.label("of the");
                egui::ComboBox::from_id_salt("csv_chart_of")
                    .selected_text(if self.pivot { "pivot table" } else { "table" })
                    .width(90.0)
                    .show_ui(ui, |ui| {
                        for (of, text) in [(false, "table"), (true, "pivot table")] {
                            other |= ui.selectable_value(&mut self.pivot, of, text).changed();
                        }
                    });
            }
            let scatter = self.kind == Kind::Scatter;
            ui.label(if scatter { "Across:" } else { "Groups:" });
            egui::ComboBox::from_id_salt("csv_chart_x")
                .selected_text(
                    self.x
                        .map_or(crate::native_lang::ui("Row numbers").into_owned(), name),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.x, None, "Row numbers");
                    for c in 0..names.len() {
                        ui.selectable_value(&mut self.x, Some(c), name(c));
                    }
                });
            ui.label("Values:");
            let chosen = match self.series.as_slice() {
                [] => crate::native_lang::ui("None").into_owned(),
                [one] => name(*one),
                many => crate::said!("{} columns", many.len()),
            };
            // stays open for several ticks
            egui::ComboBox::from_id_salt("csv_chart_series")
                .selected_text(chosen)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    for c in 0..names.len() {
                        let mut on = self.series.contains(&c);
                        if ui.checkbox(&mut on, name(c)).clicked() {
                            if on {
                                self.series.push(c);
                            } else {
                                self.series.retain(|s| *s != c);
                            }
                        }
                    }
                });
            if !scatter && self.x.is_some() {
                ui.label("Same name:");
                let label = |j: Option<Sum>| j.map_or("Show each", Sum::label);
                egui::ComboBox::from_id_salt("csv_chart_join")
                    .selected_text(label(self.join))
                    .width(90.0)
                    .show_ui(ui, |ui| {
                        for j in std::iter::once(None).chain(Sum::ALL.map(Some)) {
                            ui.selectable_value(&mut self.join, j, label(j));
                        }
                    });
            }
            if self.kind.stacks() && self.series.len() > 1 {
                ui.checkbox(&mut self.stacked, "Stacked");
            }
            if !scatter {
                ui.checkbox(&mut self.values, "Show values");
            }
            ui.label("Title:");
            let edit = egui::TextEdit::singleline(&mut self.title).desired_width(140.0);
            let resp = ui.add(edit);
            crate::a11y::rename(&resp, "Title of the chart");
        });
        other
    }
}

// ----- drawing ----------------------------------------------------------

pub struct Look {
    pub ground: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub line: Color32,
    pub dark: bool,
    /// In high contrast, as the window. Paper is not.
    pub high: bool,
    /// Decimals are written `2,5`.
    pub comma: bool,
}

impl Look {
    pub fn of(t: &Theme, comma: bool) -> Look {
        let ground = t.ctrl_bg;
        let light = u32::from(ground.r()) + u32::from(ground.g()) + u32::from(ground.b());
        Look {
            ground,
            text: t.text,
            dim: t.dim_text,
            line: t.line,
            dark: light < 384,
            high: t.high_contrast,
            comma,
        }
    }

    /// On white, for documents and paper.
    pub fn paper(comma: bool) -> Look {
        Look {
            ground: Color32::WHITE,
            text: Color32::from_gray(25),
            dim: Color32::from_gray(102),
            line: Color32::from_gray(224),
            dark: false,
            high: false,
            comma,
        }
    }

    fn colour(&self, i: usize) -> Color32 {
        if self.high {
            let lanes = &crate::roles::roles_on(self.dark).lanes;
            return lanes[i % lanes.len()];
        }
        let v = if self.dark { DARK } else { LIGHT }[i % LIGHT.len()];
        Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    fn wash(&self, c: Color32, stacked: bool) -> Color32 {
        c.gamma_multiply(if stacked { 0.55 } else { 0.14 })
    }

    fn number(&self, v: f64) -> String {
        let s = show_number(v, self.comma);
        // 1,234,567 in the way of the file
        let (point, group) = if self.comma { (',', '.') } else { ('.', ',') };
        let (sign, rest) = s.strip_prefix('-').map_or(("", s.as_str()), |r| ("−", r));
        let whole = rest.find(point).unwrap_or(rest.len());
        if rest.contains('E') {
            return format!("{sign}{rest}");
        }
        let mut out = String::from(sign);
        for (i, c) in rest[..whole].chars().enumerate() {
            if i > 0 && (whole - i) % 3 == 0 {
                out.push(group);
            }
            out.push(c);
        }
        // sums like 0.30000000000000004 have been rounded; so are thirds
        let tail: String = rest[whole..].chars().take(5).collect();
        out + tail.trim_end_matches(|c| whole < rest.len() && c == '0' && tail.len() == 5)
    }

    /// A number of an axis that reaches `most`.
    fn tick(&self, v: f64, most: f64) -> String {
        for (from, by, unit) in [(1e10, 1e9, "B"), (1e7, 1e6, "M"), (1e4, 1e3, "K")] {
            if most >= from {
                return match v == 0.0 {
                    true => "0".into(),
                    false => format!("{}{unit}", self.number(v / by)),
                };
            }
        }
        self.number(v)
    }
}

/// Round numbers from below `min` to above `max`, about `count` of them.
fn ticks(min: f64, max: f64, count: usize) -> Vec<f64> {
    let (min, max) = if min == max {
        (min - 1.0, max + 1.0)
    } else {
        (min, max)
    };
    let raw = (max - min) / count.max(1) as f64;
    let size = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .map(|m| m * size)
        .find(|s| *s >= raw * 0.999)
        .unwrap_or(raw);
    if !step.is_finite() || step <= 0.0 {
        return vec![min, max];
    }
    let (a, b) = ((min / step).floor(), (max / step).ceil());
    (0..=((b - a).min(100.0) as usize))
        .map(|i| (a + i as f64) * step)
        .collect()
}

/// What the pointer shows at a place.
pub struct Hint {
    at: Where,
    pub text: String,
}

enum Where {
    In(Rect),
    Near(Pos2),
    Slice(Pos2, f32, (f32, f32)),
}

impl Hint {
    /// How far `p` is from it; none when it is not there.
    fn reach(&self, p: Pos2) -> Option<f32> {
        match &self.at {
            Where::In(r) => r.contains(p).then_some(0.0),
            Where::Near(q) => Some(p.distance(*q)).filter(|d| *d < 14.0),
            Where::Slice(c, r, (a, b)) => {
                let v = p - *c;
                let angle = v.x.atan2(-v.y).rem_euclid(std::f32::consts::TAU);
                (v.length() <= *r && (*a..*b).contains(&angle)).then_some(0.0)
            }
        }
    }

    pub fn find(all: &[Hint], p: Pos2) -> Option<&Hint> {
        all.iter()
            .filter_map(|h| Some((h.reach(p)?, h)))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, h)| h)
    }

    /// The group under the pointer, to mark it.
    pub fn band(&self) -> Option<Rect> {
        match self.at {
            Where::In(r) => Some(r),
            _ => None,
        }
    }
}

const SMALL: f32 = 12.0;
const TITLE: f32 = 16.0;

/// Draws charts of one size and look.
pub struct Artist<'a> {
    pub look: Look,
    /// The width of a text of a size.
    pub measure: &'a dyn Fn(&str, f32) -> f32,
}

impl Artist<'_> {
    fn cut(&self, text: &str, size: f32, width: f32) -> String {
        let text = text.lines().next().unwrap_or("");
        if (self.measure)(text, size) <= width {
            return text.to_string();
        }
        let mut chars: Vec<char> = text.chars().take(200).collect();
        while chars.pop().is_some() {
            let t: String = chars.iter().collect::<String>().trim_end().to_string() + "…";
            if (self.measure)(&t, size) <= width {
                return t;
            }
        }
        "…".into()
    }

    /// `chart` with its numbers in `size`.
    pub fn draw(&self, chart: &Chart, plot: &Plot, size: Vec2) -> (Scene, Vec<Hint>) {
        let look = &self.look;
        let mut s = Scene {
            size,
            ground: look.ground,
            marks: Vec::new(),
        };
        let mut hints = Vec::new();
        let mut area = Rect::from_min_size(Pos2::ZERO, size).shrink(12.0);
        if !chart.title.trim().is_empty() {
            let text = self.cut(chart.title.trim(), TITLE, area.width());
            s.text(area.min, Align2::LEFT_TOP, text, TITLE, look.text);
            area.min.y += TITLE + 12.0;
        }
        let numbers = plot.series.iter().flat_map(|s| s.2.iter().flatten());
        if numbers.clone().next().is_none() {
            let text = if chart.series.is_empty() {
                "Choose the columns to show under Values"
            } else {
                "There are no numbers to show in the chosen columns"
            };
            s.text(
                area.center(),
                Align2::CENTER_CENTER,
                text,
                SMALL + 1.0,
                look.dim,
            );
            return (s, hints);
        }
        if chart.kind != Kind::Pie {
            self.legend(&mut s, plot, &mut area);
        }
        match chart.kind {
            Kind::Pie => self.pie(&mut s, plot, chart, area, &mut hints),
            Kind::Scatter => self.scatter(&mut s, plot, area, &mut hints),
            Kind::Bar => self.bars(&mut s, plot, chart, area, &mut hints),
            _ => self.columns(&mut s, plot, chart, area, &mut hints),
        }
        (s, hints)
    }

    fn legend(&self, s: &mut Scene, plot: &Plot, area: &mut Rect) {
        if plot.series.len() < 2 {
            // one needs no key, only its name
            let name = self.cut(&plot.series[0].0, SMALL, area.width());
            s.text(area.min, Align2::LEFT_TOP, name, SMALL, self.look.dim);
            area.min.y += SMALL + 14.0;
            return;
        }
        let mut at = area.min;
        for (name, i, _) in &plot.series {
            let text = self.cut(name, SMALL, (area.width() - 18.0).min(220.0));
            let w = (self.measure)(&text, SMALL) + 32.0;
            if at.x > area.left() && at.x + w > area.right() {
                at = pos2(area.left(), at.y + SMALL + 8.0);
            }
            let key = Rect::from_min_size(at + vec2(0.0, 3.0), vec2(10.0, 10.0));
            s.marks
                .push(Mark::Bar(key, self.look.colour(*i), Round::None));
            s.text(
                at + vec2(16.0, 0.0),
                Align2::LEFT_TOP,
                text,
                SMALL,
                self.look.text,
            );
            at.x += w;
        }
        area.min.y = at.y + SMALL + 14.0;
    }

    /// The smallest and the largest value that is drawn.
    fn range(&self, plot: &Plot, stacked: bool, zero: bool) -> (f64, f64) {
        let (mut min, mut max) = (f64::MAX, f64::MIN);
        if stacked {
            for g in 0..plot.labels.len() {
                let values = || plot.series.iter().filter_map(|s| s.2[g]);
                min = min.min(values().filter(|v| *v < 0.0).sum());
                max = max.max(values().filter(|v| *v > 0.0).sum());
            }
        } else {
            for v in plot.series.iter().flat_map(|s| s.2.iter().flatten()) {
                min = min.min(*v);
                max = max.max(*v);
            }
        }
        if zero {
            (min, max) = (min.min(0.0), max.max(0.0));
        }
        (min, max)
    }

    fn group_hint(&self, plot: &Plot, g: usize) -> String {
        let mut text = plot.labels[g].lines().next().unwrap_or("").to_string();
        for (name, _, v) in &plot.series {
            if let Some(v) = v[g] {
                text.push_str(&format!("\n{name}: {}", self.look.number(v)));
            }
        }
        text
    }

    /// Columns, lines and areas: groups from left to right.
    fn columns(
        &self,
        s: &mut Scene,
        plot: &Plot,
        chart: &Chart,
        area: Rect,
        hints: &mut Vec<Hint>,
    ) {
        let look = &self.look;
        let columns = chart.kind == Kind::Column;
        let stacked = chart.stacked && chart.kind.stacks() && plot.series.len() > 1;
        let (min, max) = self.range(plot, stacked, chart.kind != Kind::Line);
        let ys = ticks(min, max, ((area.height() / 50.0) as usize).clamp(2, 8));
        let (low, high) = (ys[0], ys[ys.len() - 1]);
        let most = low.abs().max(high.abs());
        let labels: Vec<String> = ys.iter().map(|v| look.tick(*v, most)).collect();
        let wide = labels
            .iter()
            .map(|l| (self.measure)(l, SMALL))
            .fold(0.0, f32::max);
        let plane = Rect::from_min_max(
            area.min + vec2(wide + 8.0, 6.0),
            area.max - vec2(0.0, SMALL + 12.0),
        );
        if plane.width() < 20.0 || plane.height() < 20.0 {
            return;
        }
        let y = |v: f64| plane.bottom() - ((v - low) / (high - low)) as f32 * plane.height();
        for (v, label) in ys.iter().zip(labels) {
            let at = y(*v);
            s.line(
                pos2(plane.left(), at),
                pos2(plane.right(), at),
                1.0,
                look.line,
            );
            s.text(
                pos2(plane.left() - 8.0, at),
                Align2::RIGHT_CENTER,
                label,
                SMALL,
                look.dim,
            );
        }
        let n = plot.labels.len();
        // points of a line go from edge to edge
        let band = plane.width() / if columns { n } else { n.max(2) - 1 } as f32;
        let x = |g: usize| {
            if columns {
                plane.left() + band * (g as f32 + 0.5)
            } else if n == 1 {
                plane.center().x
            } else {
                plane.left() + band * g as f32
            }
        };
        self.group_names(s, plot, &x, band, plane);
        let base = y(0.0f64.clamp(low, high));
        if columns {
            let many = if stacked { 1 } else { plot.series.len() };
            let gap = if band > 12.0 * many as f32 { 2.0 } else { 0.0 };
            let thick = ((band * 0.76 - gap * (many - 1) as f32) / many as f32).clamp(0.5, 48.0);
            for g in 0..n {
                let (mut up, mut down) = (0.0, 0.0);
                let left = x(g) - (thick * many as f32 + gap * (many - 1) as f32) / 2.0;
                let last = |sign: bool| {
                    plot.series
                        .iter()
                        .rposition(|s| s.2[g].is_some_and(|v| v != 0.0 && (v > 0.0) == sign))
                };
                for (k, (_, i, values)) in plot.series.iter().enumerate() {
                    let Some(v) = values[g] else { continue };
                    let (from, to, left, end) = if stacked {
                        let sum = if v < 0.0 { &mut down } else { &mut up };
                        let from = *sum;
                        *sum += v;
                        (y(from), y(*sum), left, last(v > 0.0) == Some(k))
                    } else {
                        (base, y(v), left + (thick + gap) * k as f32, true)
                    };
                    let mut rect =
                        Rect::from_x_y_ranges(left..=left + thick, from.min(to)..=from.max(to));
                    if stacked && !end && rect.height() > 4.0 {
                        // the space between the parts
                        if v < 0.0 {
                            rect.max.y -= 2.0;
                        } else {
                            rect.min.y += 2.0;
                        }
                    }
                    let round = match (end, v < 0.0) {
                        (false, _) => Round::None,
                        (true, false) => Round::Top,
                        (true, true) => Round::Bottom,
                    };
                    s.marks.push(Mark::Bar(rect, look.colour(*i), round));
                    if chart.values && !stacked {
                        let text = look.number(v);
                        let room = if many == 1 { band } else { thick + gap };
                        if (self.measure)(&text, SMALL) + 4.0 <= room {
                            let (at, align) = match v < 0.0 {
                                true => (rect.center_bottom() + vec2(0.0, 3.0), Align2::CENTER_TOP),
                                false => {
                                    (rect.center_top() - vec2(0.0, 3.0), Align2::CENTER_BOTTOM)
                                }
                            };
                            s.text(at, align, text, SMALL, look.text);
                        }
                    }
                }
            }
        } else {
            self.lines(s, plot, chart, (&x, &y), base, stacked);
        }
        let hot = |g: usize| {
            let half = band / 2.0;
            Rect::from_x_y_ranges(x(g) - half..=x(g) + half, plane.y_range())
                .intersect(plane.expand2(vec2(8.0, 0.0)))
        };
        if n <= 4000 {
            hints.extend((0..n).map(|g| Hint {
                at: Where::In(hot(g)),
                text: self.group_hint(plot, g),
            }));
        }
        if low < 0.0 && high > 0.0 {
            s.line(
                pos2(plane.left(), base),
                pos2(plane.right(), base),
                1.0,
                look.dim,
            );
        }
    }

    fn lines(
        &self,
        s: &mut Scene,
        plot: &Plot,
        chart: &Chart,
        (x, y): (&dyn Fn(usize) -> f32, &dyn Fn(f64) -> f32),
        base: f32,
        stacked: bool,
    ) {
        let look = &self.look;
        let n = plot.labels.len();
        let mut sums = vec![0.0; n];
        let mut over = Vec::new();
        for (_, i, values) in &plot.series {
            let colour = look.colour(*i);
            // a value that is missing is a gap, but nothing in a stack
            let mut runs: Vec<Vec<(Pos2, f32)>> = vec![Vec::new()];
            for (g, v) in values.iter().enumerate() {
                let v = if stacked { Some(v.unwrap_or(0.0)) } else { *v };
                match v {
                    Some(v) => {
                        let from = if stacked { y(sums[g]) } else { base };
                        sums[g] += v;
                        let to = y(if stacked { sums[g] } else { v });
                        if let Some(run) = runs.last_mut() {
                            run.push((pos2(x(g), to), from));
                        }
                    }
                    None if runs.last().is_some_and(|r| !r.is_empty()) => runs.push(Vec::new()),
                    None => {}
                }
            }
            for run in runs.into_iter().filter(|r| !r.is_empty()) {
                let points: Vec<Pos2> = run.iter().map(|p| p.0).collect();
                if n <= 40 || points.len() == 1 {
                    for p in &points {
                        over.push(Mark::Dot(*p, 6.0, look.ground));
                        over.push(Mark::Dot(*p, 4.0, colour));
                    }
                }
                if chart.kind == Kind::Area {
                    s.marks.push(Mark::Area(run, look.wash(colour, stacked)));
                }
                if points.len() > 1 {
                    s.marks.push(Mark::Line(points, 2.0, colour));
                }
            }
            if chart.values && plot.series.len() == 1 && n <= 40 {
                // the first, the last, the smallest and the largest
                let filled = || {
                    values
                        .iter()
                        .enumerate()
                        .filter_map(|(g, v)| Some((g, (*v)?)))
                };
                let by = |a: &(usize, f64), b: &(usize, f64)| a.1.total_cmp(&b.1);
                let mut marked: Vec<(usize, f64)> = [
                    filled().next(),
                    filled().next_back(),
                    filled().min_by(by),
                    filled().max_by(by),
                ]
                .into_iter()
                .flatten()
                .collect();
                marked.sort_by_key(|m| m.0);
                marked.dedup_by_key(|m| m.0);
                let mut end = f32::MIN;
                for (g, v) in marked {
                    let text = look.number(v);
                    let w = (self.measure)(&text, SMALL);
                    let at = x(g).clamp(w / 2.0 + 2.0, s.size.x - w / 2.0 - 2.0);
                    if at - w / 2.0 > end {
                        let at = pos2(at, y(v) - 9.0);
                        over.push(Mark::Text(
                            at,
                            Align2::CENTER_BOTTOM,
                            text,
                            SMALL,
                            look.text,
                        ));
                        end = at.x + w / 2.0 + 4.0;
                    }
                }
            }
        }
        s.marks.append(&mut over);
    }

    /// The names under the groups: as many as there is room for.
    fn group_names(
        &self,
        s: &mut Scene,
        plot: &Plot,
        x: &dyn Fn(usize) -> f32,
        band: f32,
        plane: Rect,
    ) {
        let n = plot.labels.len();
        let widest = plot
            .labels
            .iter()
            .take(500)
            .map(|l| (self.measure)(l.lines().next().unwrap_or(""), SMALL))
            .fold(0.0, f32::max)
            .clamp(8.0, 110.0);
        // names are cut before some of them are left out, down to this
        let width = if band >= 56.0 {
            widest.min(band - 8.0)
        } else {
            widest
        };
        let every = ((width + 8.0) / band).ceil().max(1.0) as usize;
        for g in (0..n).step_by(every) {
            let text = self.cut(&plot.labels[g], SMALL, width);
            let w = (self.measure)(&text, SMALL);
            let at = x(g).min(s.size.x - w / 2.0 - 4.0).max(w / 2.0 + 4.0);
            s.text(
                pos2(at, plane.bottom() + 8.0),
                Align2::CENTER_TOP,
                text,
                SMALL,
                self.look.dim,
            );
        }
    }

    /// Bars: groups from top to bottom, for long names.
    fn bars(&self, s: &mut Scene, plot: &Plot, chart: &Chart, area: Rect, hints: &mut Vec<Hint>) {
        let look = &self.look;
        let stacked = chart.stacked && plot.series.len() > 1;
        let (min, max) = self.range(plot, stacked, true);
        let names = plot
            .labels
            .iter()
            .map(|l| (self.measure)(l.lines().next().unwrap_or(""), SMALL))
            .fold(0.0, f32::max)
            .min(area.width() * 0.35);
        // room for a value after the longest bar
        let after = if chart.values && !stacked {
            let long = plot.series.iter().flat_map(|s| s.2.iter().flatten());
            long.map(|v| (self.measure)(&look.number(*v), SMALL))
                .fold(0.0, f32::max)
                + 6.0
        } else {
            12.0
        };
        let plane = Rect::from_min_max(
            area.min + vec2(names + 10.0, 0.0),
            area.max - vec2(after, SMALL + 10.0),
        );
        if plane.width() < 20.0 || plane.height() < 20.0 {
            return;
        }
        let xs = ticks(min, max, ((plane.width() / 90.0) as usize).clamp(2, 8));
        let (low, high) = (xs[0], xs[xs.len() - 1]);
        let most = low.abs().max(high.abs());
        let x = |v: f64| plane.left() + ((v - low) / (high - low)) as f32 * plane.width();
        for v in &xs {
            s.line(
                pos2(x(*v), plane.top()),
                pos2(x(*v), plane.bottom()),
                1.0,
                look.line,
            );
            let label = look.tick(*v, most);
            let at = pos2(x(*v), plane.bottom() + 6.0);
            s.text(at, Align2::CENTER_TOP, label, SMALL, look.dim);
        }
        let n = plot.labels.len();
        let band = plane.height() / n as f32;
        let every = ((SMALL + 3.0) / band).ceil().max(1.0) as usize;
        let many = if stacked { 1 } else { plot.series.len() };
        let gap = if band > 12.0 * many as f32 { 2.0 } else { 0.0 };
        let thick = ((band * 0.76 - gap * (many - 1) as f32) / many as f32).clamp(0.5, 24.0);
        for g in 0..n {
            let middle = plane.top() + band * (g as f32 + 0.5);
            if g % every == 0 {
                let name = self.cut(&plot.labels[g], SMALL, names + 1.0);
                let at = pos2(plane.left() - 8.0, middle);
                s.text(at, Align2::RIGHT_CENTER, name, SMALL, look.dim);
            }
            let top = middle - (thick * many as f32 + gap * (many - 1) as f32) / 2.0;
            let (mut up, mut down) = (0.0, 0.0);
            let last = |sign: bool| {
                plot.series
                    .iter()
                    .rposition(|s| s.2[g].is_some_and(|v| v != 0.0 && (v > 0.0) == sign))
            };
            for (k, (_, i, values)) in plot.series.iter().enumerate() {
                let Some(v) = values[g] else { continue };
                let (from, to, top, end) = if stacked {
                    let sum = if v < 0.0 { &mut down } else { &mut up };
                    let from = *sum;
                    *sum += v;
                    (x(from), x(*sum), top, last(v > 0.0) == Some(k))
                } else {
                    (x(0.0), x(v), top + (thick + gap) * k as f32, true)
                };
                let mut rect =
                    Rect::from_x_y_ranges(from.min(to)..=from.max(to), top..=top + thick);
                if stacked && !end && rect.width() > 4.0 {
                    if v < 0.0 {
                        rect.min.x += 2.0;
                    } else {
                        rect.max.x -= 2.0;
                    }
                }
                let round = match (end, v < 0.0) {
                    (false, _) => Round::None,
                    (true, false) => Round::Right,
                    (true, true) => Round::Left,
                };
                s.marks.push(Mark::Bar(rect, look.colour(*i), round));
                if chart.values && !stacked && thick + gap >= SMALL {
                    let at = pos2(rect.right().max(x(0.0)) + 5.0, rect.center().y);
                    s.text(at, Align2::LEFT_CENTER, look.number(v), SMALL, look.text);
                }
            }
            hints.push(Hint {
                at: Where::In(Rect::from_x_y_ranges(
                    plane.x_range(),
                    middle - band / 2.0..=middle + band / 2.0,
                )),
                text: self.group_hint(plot, g),
            });
        }
        if low < 0.0 && high > 0.0 {
            s.line(
                pos2(x(0.0), plane.top()),
                pos2(x(0.0), plane.bottom()),
                1.0,
                look.dim,
            );
        }
    }

    fn scatter(&self, s: &mut Scene, plot: &Plot, area: Rect, hints: &mut Vec<Hint>) {
        let look = &self.look;
        let (min, max) = self.range(plot, false, false);
        let left = plot.xs.iter().copied().fold(f64::MAX, f64::min);
        let right = plot.xs.iter().copied().fold(f64::MIN, f64::max);
        let ys = ticks(min, max, ((area.height() / 50.0) as usize).clamp(2, 8));
        let xs = ticks(left, right, ((area.width() / 90.0) as usize).clamp(2, 10));
        let ((x0, x1), (y0, y1)) = ((xs[0], xs[xs.len() - 1]), (ys[0], ys[ys.len() - 1]));
        let most = y0.abs().max(y1.abs());
        let labels: Vec<String> = ys.iter().map(|v| look.tick(*v, most)).collect();
        let wide = labels
            .iter()
            .map(|l| (self.measure)(l, SMALL))
            .fold(0.0, f32::max);
        let plane = Rect::from_min_max(
            area.min + vec2(wide + 8.0, 6.0),
            area.max - vec2(12.0, 2.0 * SMALL + 18.0),
        );
        if plane.width() < 20.0 || plane.height() < 20.0 {
            return;
        }
        let x = |v: f64| plane.left() + ((v - x0) / (x1 - x0)) as f32 * plane.width();
        let y = |v: f64| plane.bottom() - ((v - y0) / (y1 - y0)) as f32 * plane.height();
        for (v, label) in ys.iter().zip(labels) {
            s.line(
                pos2(plane.left(), y(*v)),
                pos2(plane.right(), y(*v)),
                1.0,
                look.line,
            );
            let at = pos2(plane.left() - 8.0, y(*v));
            s.text(at, Align2::RIGHT_CENTER, label, SMALL, look.dim);
        }
        for v in &xs {
            s.line(
                pos2(x(*v), plane.top()),
                pos2(x(*v), plane.bottom()),
                1.0,
                look.line,
            );
            let label = look.tick(*v, x0.abs().max(x1.abs()));
            s.text(
                pos2(x(*v), plane.bottom() + 6.0),
                Align2::CENTER_TOP,
                label,
                SMALL,
                look.dim,
            );
        }
        let name = if plot.x_name.is_empty() {
            "Row"
        } else {
            &plot.x_name
        };
        let at = pos2(plane.center().x, area.bottom());
        s.text(
            at,
            Align2::CENTER_BOTTOM,
            self.cut(name, SMALL, plane.width()),
            SMALL,
            look.dim,
        );
        // many points are small and let each other through
        let few = plot.xs.len() <= 300;
        for (series, i, values) in &plot.series {
            for (px, v) in plot.xs.iter().zip(values) {
                let Some(v) = v else { continue };
                let at = pos2(x(*px), y(*v));
                if few {
                    s.marks.push(Mark::Dot(at, 6.0, look.ground));
                }
                let c = look.colour(*i);
                s.marks.push(match few {
                    true => Mark::Dot(at, 4.0, c),
                    false => Mark::Dot(at, 2.5, c.gamma_multiply(0.6)),
                });
                hints.push(Hint {
                    at: Where::Near(at),
                    text: format!(
                        "{name}: {}\n{series}: {}",
                        look.number(*px),
                        look.number(*v)
                    ),
                });
            }
        }
    }

    fn pie(&self, s: &mut Scene, plot: &Plot, chart: &Chart, area: Rect, hints: &mut Vec<Hint>) {
        let look = &self.look;
        let (series, _, values) = &plot.series[0];
        let mut parts: Vec<(String, f64)> = plot
            .labels
            .iter()
            .zip(values)
            .filter_map(|(l, v)| Some((l.clone(), v.filter(|v| *v > 0.0)?)))
            .collect();
        let left_out = values.iter().flatten().filter(|v| **v < 0.0).count();
        let total: f64 = parts.iter().map(|p| p.1).sum();
        let name = self.cut(series, SMALL, area.width());
        let name = match left_out {
            0 => name,
            n => format!("{name} ({n} negative left out)"),
        };
        s.text(area.min, Align2::LEFT_TOP, name, SMALL, look.dim);
        let area = Rect::from_min_max(area.min + vec2(0.0, SMALL + 10.0), area.max);
        if total <= 0.0 {
            let text = "A pie needs numbers above zero";
            s.text(
                area.center(),
                Align2::CENTER_CENTER,
                text,
                SMALL + 1.0,
                look.dim,
            );
            return;
        }
        parts.sort_by(|a, b| b.1.total_cmp(&a.1));
        if parts.len() > SLICES {
            let rest = parts.split_off(SLICES - 1);
            let n = rest.len();
            parts.push((crate::said!("{n} others"), rest.iter().map(|p| p.1).sum()));
        }
        let share = |v: f64| {
            let p = v / total * 100.0;
            let p = if p < 10.0 {
                (p * 10.0).round() / 10.0
            } else {
                p.round()
            };
            format!("{}%", look.number(p))
        };
        let line = |(_, v): &(String, f64)| match chart.values {
            true => format!("{} ({})", look.number(*v), share(*v)),
            false => share(*v),
        };
        let numbers = parts
            .iter()
            .map(|p| (self.measure)(&line(p), SMALL))
            .fold(0.0, f32::max);
        let names = parts
            .iter()
            .map(|p| (self.measure)(&p.0, SMALL))
            .fold(0.0, f32::max)
            .min((area.width() * 0.5 - numbers).max(40.0));
        let list = 18.0 + names + 14.0 + numbers;
        let r = ((area.width() - list - 32.0) / 2.0)
            .min(area.height() / 2.0)
            .min(220.0);
        if r < 16.0 {
            return;
        }
        let middle = pos2(
            area.left() + (area.width() - list - 32.0) / 2.0,
            area.center().y,
        );
        let mut from = 0.0;
        let top = area.center().y - parts.len() as f32 * 11.0;
        for (i, p) in parts.iter().enumerate() {
            let to = from + (p.1 / total) as f32 * std::f32::consts::TAU;
            let others = i + 1 == SLICES && p.0.ends_with(" others");
            let c = if others { look.dim } else { look.colour(i) };
            s.marks
                .push(Mark::Slice(middle, (r * 0.55, r), (from, to), c));
            hints.push(Hint {
                at: Where::Slice(middle, r, (from, to)),
                text: format!("{}\n{} ({})", p.0, look.number(p.1), share(p.1)),
            });
            let at = pos2(middle.x + r + 32.0, top + 22.0 * i as f32);
            let key = Rect::from_min_size(at + vec2(0.0, 3.0), vec2(10.0, 10.0));
            s.marks.push(Mark::Bar(key, c, Round::None));
            let name = self.cut(
                if p.0.is_empty() { "(empty)" } else { &p.0 },
                SMALL,
                names + 1.0,
            );
            s.text(
                at + vec2(18.0, 0.0),
                Align2::LEFT_TOP,
                name,
                SMALL,
                look.text,
            );
            s.text(
                at + vec2(list, 0.0),
                Align2::RIGHT_TOP,
                line(p),
                SMALL,
                look.dim,
            );
            from = to;
        }
        // the whole, in the middle
        let text = look.number(total);
        if (self.measure)(&text, 18.0) < r {
            s.text(middle, Align2::CENTER_CENTER, text, 18.0, look.text);
        }
    }
}

/// The note under a chart.
pub fn note(ui: &mut Ui, plot: &Plot) {
    if let Some(n) = &plot.note {
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.label(RichText::new(n).weak());
        });
    }
}
