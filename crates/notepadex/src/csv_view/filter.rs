//! The filters of the CSV table's columns: a condition, and the values that
//! are ticked. A row is shown when it passes those of all columns.

use super::formula;
use crate::theme::Theme;
use egui::{Key, RichText, Ui};
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Op {
    #[default]
    Any,
    Contains,
    Lacks,
    Is,
    IsNot,
    Starts,
    Ends,
    More,
    AtLeast,
    Less,
    AtMost,
    Between,
    Empty,
    Filled,
}

impl Op {
    const ALL: [Op; 14] = [
        Op::Any,
        Op::Contains,
        Op::Lacks,
        Op::Is,
        Op::IsNot,
        Op::Starts,
        Op::Ends,
        Op::More,
        Op::AtLeast,
        Op::Less,
        Op::AtMost,
        Op::Between,
        Op::Empty,
        Op::Filled,
    ];

    fn label(self) -> &'static str {
        match self {
            Op::Any => "Any value",
            Op::Contains => "Contains",
            Op::Lacks => "Does not contain",
            Op::Is => "Is",
            Op::IsNot => "Is not",
            Op::Starts => "Starts with",
            Op::Ends => "Ends with",
            Op::More => "Is more than",
            Op::AtLeast => "Is at least",
            Op::Less => "Is less than",
            Op::AtMost => "Is at most",
            Op::Between => "Is between",
            Op::Empty => "Is empty",
            Op::Filled => "Is not empty",
        }
    }

    /// How many values it compares with.
    fn values(self) -> usize {
        match self {
            Op::Any | Op::Empty | Op::Filled => 0,
            Op::Between => 2,
            _ => 1,
        }
    }
}

/// The filter of one column.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Filter {
    pub op: Op,
    pub a: String,
    pub b: String,
    /// The values ticked; none when all are.
    pub only: Option<BTreeSet<String>>,
}

impl Filter {
    pub fn is_on(&self) -> bool {
        // a condition without its value lets all rows through
        let waits = self.op.values() > 0 && self.a.is_empty() && self.b.is_empty();
        self.only.is_some() || (self.op != Op::Any && !waits)
    }

    pub fn passes(&self, shown: &str, number: Option<f64>, comma: bool) -> bool {
        if self.only.as_ref().is_some_and(|o| !o.contains(shown)) {
            return false;
        }
        let low = || shown.trim().to_lowercase();
        let (a, b) = (self.a.trim().to_lowercase(), self.b.trim().to_lowercase());
        if self.op.values() > 0 && a.is_empty() && b.is_empty() {
            return true;
        }
        // numbers as numbers; texts, and dates such as 2026-12-24, by letter
        let order = |with: &str| match (number, formula::number(with, comma)) {
            (Some(x), Some(y)) => x.partial_cmp(&y),
            (None, None) if !shown.trim().is_empty() => Some(low().as_str().cmp(with)),
            _ => None,
        };
        let is = |with: &str| match (number, formula::number(with, comma)) {
            (Some(x), Some(y)) => x == y,
            _ => low() == with,
        };
        match self.op {
            Op::Any => true,
            Op::Contains => low().contains(&a),
            Op::Lacks => !low().contains(&a),
            Op::Is => is(&a),
            Op::IsNot => !is(&a),
            Op::Starts => low().starts_with(&a),
            Op::Ends => low().ends_with(&a),
            Op::More => order(&a).is_some_and(|o| o.is_gt()),
            Op::AtLeast => order(&a).is_some_and(|o| o.is_ge()),
            Op::Less => order(&a).is_some_and(|o| o.is_lt()),
            Op::AtMost => order(&a).is_some_and(|o| o.is_le()),
            Op::Between => {
                (a.is_empty() || order(&a).is_some_and(|o| o.is_ge()))
                    && (b.is_empty() || order(&b).is_some_and(|o| o.is_le()))
            }
            Op::Empty => shown.trim().is_empty(),
            Op::Filled => !shown.trim().is_empty(),
        }
    }
}

/// The values of a column with how often each is there.
pub fn distinct<'a>(cells: impl Iterator<Item = (&'a str, Option<f64>)>) -> Vec<(String, usize)> {
    let mut found: HashMap<&str, (usize, Option<f64>)> = HashMap::new();
    for (text, number) in cells {
        found.entry(text).or_insert((0, number)).0 += 1;
    }
    let mut all: Vec<_> = found.into_iter().collect();
    // numbers, then texts, then what is empty
    let kind = |t: &str, n: Option<f64>| match n {
        _ if t.trim().is_empty() => 2,
        Some(_) => 0,
        None => 1,
    };
    all.sort_by_cached_key(|(t, _)| t.to_lowercase());
    all.sort_by(|(a, (_, x)), (b, (_, y))| {
        kind(a, *x)
            .cmp(&kind(b, *y))
            .then(x.unwrap_or(0.0).total_cmp(&y.unwrap_or(0.0)))
    });
    all.into_iter()
        .map(|(t, (n, _))| (t.to_string(), n))
        .collect()
}

/// The menu of a column's filter while it is open.
#[derive(Default)]
pub struct Menu {
    pub col: usize,
    /// What the values are of.
    pub stamp: u64,
    pub values: Vec<(String, usize)>,
    search: String,
}

/// Lists no more values than this; the search finds the others.
const LISTED: usize = 500;

impl Menu {
    /// The menu of another column, or of other rows.
    pub fn turn_to(&mut self, col: usize, stamp: u64) {
        if self.col != col {
            self.search.clear();
        }
        (self.col, self.stamp) = (col, stamp);
    }

    /// Returns what to sort by, when that was clicked.
    pub fn show(&mut self, ui: &mut Ui, f: &mut Filter, name: &str, t: &Theme) -> Option<bool> {
        let mut sort = None;
        ui.set_width(250.0);
        ui.label(RichText::new(name).strong());
        ui.horizontal(|ui| {
            for (text, up) in [("Sort Ascending", true), ("Sort Descending", false)] {
                if ui.button(text).clicked() {
                    sort = Some(up);
                    ui.close();
                }
            }
        });
        ui.separator();
        egui::ComboBox::from_id_salt("csv_filter_op")
            .selected_text(f.op.label())
            .width(234.0)
            .height(400.0)
            .show_ui(ui, |ui| {
                for op in Op::ALL {
                    ui.selectable_value(&mut f.op, op, op.label());
                }
            });
        let field = |ui: &mut Ui, text: &mut String, hint: &str| {
            let edit = egui::TextEdit::singleline(text)
                .hint_text(hint)
                .desired_width(226.0);
            let resp = ui.add(edit);
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                ui.close();
            }
            crate::a11y::rename(&resp, hint);
        };
        match f.op.values() {
            0 => {}
            1 => field(ui, &mut f.a, "Value"),
            _ => {
                field(ui, &mut f.a, "From");
                field(ui, &mut f.b, "To");
            }
        }
        ui.separator();
        field(ui, &mut self.search, "Search values");
        let needle = self.search.trim().to_lowercase();
        let found: Vec<&(String, usize)> = self
            .values
            .iter()
            .filter(|(v, _)| needle.is_empty() || v.to_lowercase().contains(&needle))
            .collect();
        let ticked = |f: &Filter, v: &str| f.only.as_ref().is_none_or(|o| o.contains(v));
        // the first tick taken away leaves the others
        let every = || self.values.iter().map(|(v, _)| v.clone()).collect();
        let on = found.iter().filter(|(v, _)| ticked(f, v)).count();
        let mut all = on == found.len();
        let label = if needle.is_empty() {
            "All values"
        } else {
            "All values found"
        };
        let some = on > 0 && !all;
        if ui
            .add(egui::Checkbox::new(&mut all, label).indeterminate(some))
            .clicked()
        {
            let only = f.only.get_or_insert_with(every);
            for (v, _) in &found {
                if all {
                    only.insert(v.clone());
                } else {
                    only.remove(v);
                }
            }
        }
        egui::ScrollArea::vertical()
            .max_height(220.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (v, n) in found.iter().take(LISTED) {
                    let mut tick = ticked(f, v);
                    let text: String = match v.trim() {
                        "" => "(empty)".into(),
                        _ => v.lines().next().unwrap_or("").chars().take(60).collect(),
                    };
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut tick, text).clicked() {
                            let only = f.only.get_or_insert_with(every);
                            if tick {
                                only.insert(v.clone());
                            } else {
                                only.remove(v);
                            }
                        }
                        ui.label(RichText::new(n.to_string()).color(t.dim_text));
                    });
                }
                if found.len() > LISTED {
                    let more = found.len() - LISTED;
                    ui.label(RichText::new(format!("and {more} more: search for them")).weak());
                }
                if found.is_empty() {
                    ui.label(RichText::new("No values found").weak());
                }
            });
        // all ticked again is no filter
        let whole = |o: &BTreeSet<String>| self.values.iter().all(|(v, _)| o.contains(v));
        if f.only.as_ref().is_some_and(whole) {
            f.only = None;
        }
        ui.separator();
        ui.horizontal(|ui| {
            let button = egui::Button::new("Clear Filter");
            if ui.add_enabled(*f != Filter::default(), button).clicked() {
                *f = Filter::default();
                self.search.clear();
            }
            if ui.button("Close").clicked() {
                ui.close();
            }
        });
        sort
    }
}
