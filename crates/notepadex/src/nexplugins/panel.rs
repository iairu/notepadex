//! Draws what the plugins show: their panels, from the controls they
//! describe, and their decorations in the editor.

use super::tell;
use crate::app::App;
use crate::editor::{
    AnnotationLook, AnnotationRun, IndicatorKind, IndicatorLook, MarginSymbol, PluginDecor,
    RangeLook,
};
use crate::panels::Panel;
use crate::theme::Theme;
use egui::{Color32, RichText, Ui};
use nex_plugin_api::ui::{Item, Node};
use nex_plugin_api::{Decoration, Event, Style, Symbol};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// A colour as plugins name them: of the theme, or `#rrggbb[aa]`.
pub fn colour(t: &Theme, name: &str) -> Color32 {
    let dark = t.is_dark();
    match name {
        "accent" => t.accent,
        "error" => t.error,
        "warning" if dark => Color32::from_rgb(0xE5, 0xA5, 0x3C),
        "warning" => Color32::from_rgb(0xB3, 0x6B, 0x00),
        "info" if dark => Color32::from_rgb(0x6C, 0xB2, 0xF5),
        "info" => Color32::from_rgb(0x1A, 0x6F, 0xC4),
        "success" if dark => Color32::from_rgb(0x7F, 0xC8, 0x6E),
        "success" => Color32::from_rgb(0x2E, 0x7D, 0x32),
        "muted" => t.dim_text,
        _ => hex(name).unwrap_or(t.text),
    }
}

fn hex(s: &str) -> Option<Color32> {
    let s = s.strip_prefix('#')?;
    if !matches!(s.len(), 6 | 8) || !s.is_ascii() {
        return None;
    }
    let n = |i: usize| u8::from_str_radix(s.get(i..i + 2)?, 16).ok();
    let a = if s.len() == 8 { n(6)? } else { 255 };
    Some(Color32::from_rgba_unmultiplied(n(0)?, n(2)?, n(4)?, a))
}

// ----- decorations ----------------------------------------------------------

/// The most decorations of a set.
pub const MAX_DECORATIONS: usize = 20_000;

struct Set {
    plugin: String,
    name: String,
    /// The number of its ranges in the document.
    ranges: u64,
    items: Vec<Decoration>,
}

/// The decorations of the plugins, by document. Where they are is kept in
/// the document, whose edits move them.
#[derive(Default)]
pub struct Decorations {
    sets: BTreeMap<u64, Vec<Set>>,
    next: u64,
    /// Goes up with every change here.
    version: u64,
    /// What was drawn last, by document, and what it was made from.
    drawn: HashMap<u64, (Made, Arc<PluginDecor>)>,
}

/// The document's revision, [`Decorations::version`], and the theme's
/// colours for the text and dark mode.
type Made = (u64, u64, Color32, bool);

impl Decorations {
    /// Puts `items` in place of set `name` of `plugin`, and returns the
    /// number for its ranges in the document.
    pub fn set(
        &mut self,
        document: u64,
        plugin: &str,
        name: &str,
        items: Vec<Decoration>,
    ) -> Result<u64, String> {
        self.version += 1;
        let sets = self.sets.entry(document).or_default();
        let of_plugin = sets.iter().filter(|s| s.plugin == plugin).count();
        if let Some(s) = sets
            .iter_mut()
            .find(|s| s.plugin == plugin && s.name == name)
        {
            s.items = items;
            return Ok(s.ranges);
        }
        if of_plugin >= 32 {
            return Err("a plugin has at most 32 sets of decorations in a document".into());
        }
        self.next += 1;
        sets.push(Set {
            plugin: plugin.into(),
            name: name.into(),
            ranges: self.next,
            items,
        });
        Ok(self.next)
    }

    pub fn remove_document(&mut self, document: u64) {
        self.sets.remove(&document);
        self.drawn.remove(&document);
    }

    /// Forgets the decorations of a plugin; returns the documents and
    /// numbers of their ranges.
    pub fn remove_plugin(&mut self, plugin: &str) -> Vec<(u64, u64)> {
        self.version += 1;
        let mut out = Vec::new();
        for (&document, sets) in &mut self.sets {
            sets.retain(|s| {
                let keep = s.plugin != plugin;
                if !keep {
                    out.push((document, s.ranges));
                }
                keep
            });
        }
        self.sets.retain(|_, s| !s.is_empty());
        out
    }
}

/// Adds the plugins' decorations of the document of tab `index`.
pub fn decorate(app: &mut App, index: usize, decor: &mut PluginDecor) {
    let di = crate::views::document_index(app, index);
    let id = app.tabs[di].id;
    let all = &mut app.nexplugins.decorations;
    let Some(sets) = all.sets.get(&id) else {
        return;
    };
    let doc = &app.tabs[di].doc;
    let t = &app.theme;
    let made: Made = (doc.revision(), all.version, t.text, t.is_dark());
    let fresh = all.drawn.get(&id).is_some_and(|(m, _)| *m == made);
    if !fresh {
        let mut d = PluginDecor::default();
        for s in sets {
            build(t, doc, s, &mut d);
        }
        d.ranges.sort_by_key(|r| (r.start, r.end));
        all.drawn.insert(id, (made, Arc::new(d)));
    }
    let Some((_, ours)) = all.drawn.get(&id) else {
        return;
    };
    decor.ranges.extend(ours.ranges.iter().cloned());
    for (&line, look) in &ours.lines {
        // breakpoints and Notepad++ plugins come first
        let l = decor.lines.entry(line).or_default();
        l.background = l.background.or(look.background);
        l.symbol = l.symbol.or(look.symbol);
    }
    for (&line, note) in &ours.eol_annotations {
        decor
            .eol_annotations
            .entry(line)
            .or_insert_with(|| note.clone());
    }
}

fn build(t: &Theme, doc: &nex_core::Document, set: &Set, out: &mut PluginDecor) {
    // none when the document was read anew: the plugin decorates again
    for (&(a, b), item) in doc.ranges(set.ranges).iter().zip(&set.items) {
        match item {
            Decoration::Range {
                style,
                color,
                hover,
                ..
            } => {
                if a == b {
                    continue;
                }
                let c = colour(t, color);
                let (kind, colour) = match style {
                    Style::Underline => (IndicatorKind::Underline, c),
                    Style::Squiggle => (IndicatorKind::Squiggle, c),
                    Style::Dashes => (IndicatorKind::Dashes, c),
                    Style::Strike => (IndicatorKind::Strike, c),
                    Style::Box => (IndicatorKind::Box, c),
                    // the text stays readable
                    Style::Fill if c.is_opaque() => (IndicatorKind::Fill, c.gamma_multiply(0.3)),
                    Style::Fill => (IndicatorKind::Fill, c),
                };
                out.ranges.push(RangeLook {
                    start: a,
                    end: b,
                    look: IndicatorLook { kind, colour },
                    hover: hover.as_deref().map(Arc::from),
                });
            }
            Decoration::Line {
                background,
                symbol,
                color,
                note,
                ..
            } => {
                let line = doc.line_of(a);
                let c = colour(t, color);
                let look = out.lines.entry(line).or_default();
                if let Some(b) = background {
                    let b = colour(t, b);
                    look.background = Some(if b.is_opaque() {
                        b.gamma_multiply(0.2)
                    } else {
                        b
                    });
                }
                if let Some(s) = symbol {
                    look.symbol = Some(MarginSymbol {
                        shape: match s {
                            Symbol::Circle => 0,
                            Symbol::Square => 1,
                            Symbol::Arrow => 2,
                            Symbol::Bar => 27,
                        },
                        fore: c,
                        back: c,
                    });
                }
                if let Some(text) = note {
                    let run = AnnotationRun {
                        text: text.lines().next().unwrap_or("").to_string(),
                        fore: c,
                        back: None,
                    };
                    out.eol_annotations.insert(
                        line,
                        AnnotationLook {
                            rows: vec![vec![run]].into(),
                            visible: 1,
                            ..Default::default()
                        },
                    );
                }
            }
        }
    }
}

// ----- panels ---------------------------------------------------------------

/// A plugin's panel in its dock.
pub fn panel_ui(app: &mut App, ui: &mut Ui, panel: Panel) {
    let Some((i, n)) = super::plugin_panel(app, panel) else {
        ui.weak("The plugin of this panel is turned off.");
        return;
    };
    let p = &mut app.nexplugins.list[i];
    let panel = p.manifest.panels[n].id.clone();
    if let Some(why) = p.failed.clone() {
        let mut again = false;
        egui::Frame::new().inner_margin(8).show(ui, |ui| {
            ui.colored_label(
                app.theme.error,
                crate::said!("{} stopped.", p.manifest.name),
            );
            ui.label(why);
            again = ui.button("Start Again").clicked();
        });
        if again {
            tell(app, ui.ctx(), i, Event::PanelOpened { panel }, true);
        }
        return;
    }
    let Some(content) = p.panels[n].content.clone() else {
        ui.weak(crate::said!("Waiting for {}...", p.manifest.name));
        return;
    };
    let mut used = Vec::new();
    let mut draw = Draw {
        theme: app.theme,
        panel: &panel,
        typing: &mut p.typing,
        used: &mut used,
        path: 0,
    };
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            egui::ScrollArea::both()
                .id_salt(("nex_plugin_panel", &panel, i))
                .auto_shrink([false, false])
                .show_viewport(ui, |ui, _| draw.node(ui, &content));
        });
    for (id, value) in used {
        let panel = panel.clone();
        tell(
            app,
            ui.ctx(),
            i,
            Event::PanelAction { panel, id, value },
            true,
        );
    }
}

struct Draw<'a> {
    theme: Theme,
    panel: &'a str,
    typing: &'a mut HashMap<(String, String), String>,
    used: &'a mut Vec<(String, Value)>,
    /// Counts the controls: their egui ids, whatever ids the plugin uses.
    path: usize,
}

impl Draw<'_> {
    fn node(&mut self, ui: &mut Ui, node: &Node) {
        self.path += 1;
        let salt = self.path;
        match node {
            Node::Column { children } => {
                ui.vertical(|ui| {
                    for c in children {
                        self.node(ui, c);
                    }
                });
            }
            Node::Row { children } => {
                ui.horizontal_wrapped(|ui| {
                    for c in children {
                        self.node(ui, c);
                    }
                });
            }
            Node::Heading { text } => {
                ui.label(RichText::new(text).strong());
            }
            Node::Text {
                text,
                color,
                monospace,
            } => {
                let mut t = RichText::new(text);
                if let Some(c) = color {
                    t = t.color(colour(&self.theme, c));
                }
                if *monospace {
                    t = t.monospace();
                }
                ui.label(t);
            }
            Node::Separator => {
                ui.separator();
            }
            Node::Button { id, text, enabled } => {
                let b = ui.add_enabled(*enabled, egui::Button::new(text.as_str()));
                if b.clicked() {
                    self.used.push((id.clone(), Value::Null));
                }
            }
            Node::Checkbox { id, text, checked } => {
                let mut on = *checked;
                if ui.checkbox(&mut on, text.as_str()).changed() {
                    self.used.push((id.clone(), on.into()));
                }
            }
            Node::Input { id, text, hint } => {
                // what is being typed stays while the plugin draws anew
                let key = (self.panel.to_string(), id.clone());
                let mut now = self.typing.get(&key).cloned().unwrap_or(text.clone());
                let r = ui.add(
                    egui::TextEdit::singleline(&mut now)
                        .id_salt(("nex_plugin_input", self.panel, id))
                        .hint_text(hint.as_str())
                        .desired_width(ui.available_width().min(320.0)),
                );
                if r.has_focus() || r.changed() {
                    self.typing.insert(key.clone(), now.clone());
                }
                if r.lost_focus() {
                    self.typing.remove(&key);
                    if now != *text || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        self.used.push((id.clone(), now.into()));
                    }
                }
            }
            Node::Select { id, value, choices } => {
                egui::ComboBox::from_id_salt(("nex_plugin_select", self.panel, salt))
                    .selected_text(value.as_str())
                    .show_ui(ui, |ui| {
                        for c in choices {
                            if ui.selectable_label(c == value, c.as_str()).clicked() {
                                self.used.push((id.clone(), c.clone().into()));
                            }
                        }
                    });
            }
            Node::Progress { value, text } => {
                let v = if value.is_finite() { *value } else { 0.0 };
                ui.add(egui::ProgressBar::new(v.clamp(0.0, 1.0)).text(text.as_str()));
            }
            Node::List { items } => self.list(ui, items),
        }
    }

    /// The rows of a list. Only those in view are laid out.
    fn list(&mut self, ui: &mut Ui, items: &[Item]) {
        let row_h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        let width = ui.available_width();
        let (all, _) = ui.allocate_exact_size(
            egui::vec2(width, row_h * items.len() as f32),
            egui::Sense::hover(),
        );
        let clip = ui.clip_rect();
        let first = ((clip.top() - all.top()) / row_h).floor().max(0.0) as usize;
        let last = ((clip.bottom() - all.top()) / row_h).ceil().max(0.0) as usize;
        let font = egui::TextStyle::Body.resolve(ui.style());
        for (n, item) in items.iter().enumerate().take(last).skip(first) {
            let r = egui::Rect::from_min_size(
                all.min + egui::vec2(0.0, n as f32 * row_h),
                egui::vec2(width, row_h),
            );
            let resp = ui.interact(
                r,
                ui.scope_id().with(("nex_plugin_row", self.path, n)),
                egui::Sense::click(),
            );
            crate::a11y::button(&resp, &item.text);
            if resp.hovered() {
                ui.painter().rect_filled(r, 2.0, self.theme.hot_bg);
            }
            let detail = ui.painter().text(
                r.right_center() - egui::vec2(4.0, 0.0),
                egui::Align2::RIGHT_CENTER,
                &item.detail,
                font.clone(),
                self.theme.dim_text,
            );
            let c = item
                .color
                .as_deref()
                .map_or(self.theme.text, |c| colour(&self.theme, c));
            let left = r.left() + 4.0;
            let mut job =
                egui::text::LayoutJob::simple_singleline(item.text.clone(), font.clone(), c);
            job.wrap =
                egui::text::TextWrapping::truncate_at_width((detail.left() - 6.0 - left).max(0.0));
            let text = ui.painter().layout_job(job);
            let top = r.center().y - text.size().y / 2.0;
            ui.painter().galley(egui::pos2(left, top), text, c);
            if resp.on_hover_text(item.text.as_str()).clicked() {
                self.used.push((item.id.clone(), Value::Null));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        let t = Theme::new(crate::theme::Mode::Light);
        assert_eq!(colour(&t, "#102030"), Color32::from_rgb(16, 32, 48));
        assert!(!colour(&t, "#10203080").is_opaque());
        assert_eq!(colour(&t, "error"), t.error);
        for bad in ["", "#12", "#ééé", "nonsense"] {
            assert_eq!(colour(&t, bad), t.text);
        }
    }

    #[test]
    fn decorations_move_with_the_text() {
        let t = Theme::new(crate::theme::Mode::Light);
        let mut doc = nex_core::Document::from_bytes(b"one\nTODO two\n");
        let mut all = Decorations::default();
        let items = vec![
            Decoration::Range {
                start: 4,
                end: 8,
                style: Style::Fill,
                color: "info".into(),
                hover: None,
            },
            Decoration::Line {
                line: 1,
                background: None,
                symbol: Some(Symbol::Circle),
                color: "info".into(),
                note: Some("a note\nmore".into()),
            },
        ];
        let set = all.set(1, "p", "s", items).unwrap();
        doc.set_ranges(set, &[(4, 8), (4, 4)]);
        doc.replace_range(0, 0, "x\n");
        let mut d = PluginDecor::default();
        build(&t, &doc, &all.sets[&1][0], &mut d);
        assert_eq!((d.ranges[0].start, d.ranges[0].end), (6, 10));
        assert!(d.lines[&2].symbol.is_some());
        assert_eq!(d.eol_annotations[&2].rows[0][0].text, "a note");
        assert_eq!(all.remove_plugin("p"), [(1, set)]);
        assert!(all.sets.is_empty());
    }
}
