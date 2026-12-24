//! What the Graph View shows and how: its options, kept in config.xml, the
//! box over the graph that changes them, and the commands of View > Graph
//! Options.

use super::{GRAPH_TITLE, LINK_LENGTH};
use crate::app::App;
use crate::dock::Place;
use crate::panels::Panel;
use egui::{RichText, Slider, Ui};
use serde::{Deserialize, Serialize};

pub const CMD_GRAPH: i32 = 904_602;
/// The graph of the current note's neighbours.
pub const CMD_LOCAL_GRAPH: i32 = 904_604;
const CMD_TAG_DOTS: i32 = 904_605;
const CMD_ATTACHMENTS: i32 = 904_606;
const CMD_MISSING: i32 = 904_607;
const CMD_ORPHANS: i32 = 904_608;
const CMD_ARROWS: i32 = 904_609;
const CMD_LABELS: i32 = 904_610;
const CMD_TAG_COLOURS: i32 = 904_611;
const CMD_FIT: i32 = 904_612;
const CMD_FIND_CURRENT: i32 = 904_613;
const CMD_LAY_OUT: i32 = 904_614;
const CMD_TIMELAPSE: i32 = 904_615;
const CMD_SAVE: i32 = 904_616;
const CMD_OPTIONS: i32 = 904_617;
const CMD_DEFAULTS: i32 = 904_618;
const CMD_LARGE: i32 = 904_619;

pub const MENU_TITLE: &str = "Graph Options";

/// The entries of the View menu itself.
pub const PANEL_ENTRIES: [(i32, &str); 2] =
    [(CMD_GRAPH, GRAPH_TITLE), (CMD_LOCAL_GRAPH, "Local Graph")];

type Entries = &'static [(i32, &'static str)];

/// View > Graph Options, a line between its groups.
pub const MENU: [Entries; 4] = [
    &[
        (CMD_TAG_DOTS, "Show Tags"),
        (CMD_ATTACHMENTS, "Show Attachments"),
        (CMD_MISSING, "Show Notes Not Created Yet"),
        (CMD_ORPHANS, "Show Notes Without Links"),
    ],
    &[
        (CMD_ARROWS, "Show Arrows"),
        (CMD_LABELS, "Show All Names"),
        (CMD_TAG_COLOURS, "Color by Tag"),
    ],
    &[
        (CMD_LARGE, "Large Graph"),
        (CMD_FIT, "Fit Graph to View"),
        (CMD_FIND_CURRENT, "Center on Current Note"),
        (CMD_LAY_OUT, "Lay Out Graph Again"),
        (CMD_TIMELAPSE, "Play Timelapse"),
        (CMD_SAVE, "Save Graph as SVG..."),
    ],
    &[
        (CMD_OPTIONS, "Filters, Groups, Display and Forces"),
        (CMD_DEFAULTS, "Restore Graph Defaults"),
    ],
];

pub fn handles(id: i32) -> bool {
    id == CMD_GRAPH || (CMD_LOCAL_GRAPH..=CMD_LARGE).contains(&id)
}

pub fn palette_entries() -> Vec<(String, i32)> {
    let panels = PANEL_ENTRIES
        .iter()
        .map(|(id, t)| (format!("View: {t}"), *id));
    let others = MENU.iter().copied().flatten();
    panels
        .chain(others.map(|(id, t)| (format!("Graph: {t}"), *id)))
        .collect()
}

pub fn checked(app: &App, id: i32) -> bool {
    let g = &app.wiki.graph;
    let open = app.panels.is_open(Panel::Graph);
    match id {
        CMD_GRAPH => open,
        CMD_LOCAL_GRAPH => open && g.opts.local,
        CMD_TAG_DOTS => g.opts.tags,
        CMD_ATTACHMENTS => g.opts.attachments,
        CMD_MISSING => g.opts.missing,
        CMD_ORPHANS => g.opts.orphans,
        CMD_ARROWS => g.opts.arrows,
        CMD_LABELS => g.opts.labels,
        CMD_TAG_COLOURS => g.opts.tag_colours,
        CMD_OPTIONS => open && g.show_options,
        CMD_LARGE => open && app.panels.place(Panel::Graph) == Place::Float,
        _ => false,
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if id == CMD_GRAPH {
        app.panels.toggle(Panel::Graph);
        return;
    }
    let visible = app.panels.visible(Panel::Graph);
    // whatever a command changes can be seen
    app.panels.show(Panel::Graph);
    let g = &mut app.wiki.graph;
    let flip = |on: &mut bool| *on = !*on;
    match id {
        CMD_LOCAL_GRAPH => g.opts.local = !(visible && g.opts.local),
        CMD_TAG_DOTS => flip(&mut g.opts.tags),
        CMD_ATTACHMENTS => flip(&mut g.opts.attachments),
        CMD_MISSING => flip(&mut g.opts.missing),
        CMD_ORPHANS => flip(&mut g.opts.orphans),
        CMD_ARROWS => flip(&mut g.opts.arrows),
        CMD_LABELS => flip(&mut g.opts.labels),
        CMD_TAG_COLOURS => flip(&mut g.opts.tag_colours),
        CMD_FIT => g.auto_fit = true,
        CMD_FIND_CURRENT => g.find_current = true,
        CMD_LAY_OUT => g.lay_out_again(),
        CMD_TIMELAPSE => play(app, ctx),
        CMD_LARGE => enlarge(app, ctx),
        CMD_SAVE => g.save = true,
        CMD_OPTIONS => g.show_options = !(visible && g.show_options),
        CMD_DEFAULTS => g.restore_defaults(),
        _ => {}
    }
    ctx.request_repaint();
}

/// Lifts the panel out of its dock, over most of the window, or puts it
/// back.
pub fn enlarge(app: &mut App, ctx: &egui::Context) {
    let key = Panel::Graph.key();
    let place = app.panels.place(Panel::Graph);
    let g = &mut app.wiki.graph;
    g.auto_fit = true;
    if place == Place::Float {
        let back = g.docked.take().unwrap_or(Panel::Graph.default_place());
        app.panels.dock.set_place(&key, back);
    } else {
        g.docked = Some(place);
        let window = ctx.content_rect();
        let rect = egui::Rect::from_center_size(window.center(), window.size() * 0.8);
        app.panels.dock.set_float(&key, rect);
        app.panels.dock.set_place(&key, Place::Float);
    }
    app.panels.show(Panel::Graph);
}

pub fn play(app: &mut App, ctx: &egui::Context) {
    if crate::motion::off() {
        app.notify(
            ctx,
            "The timelapse needs animations: they are disabled in Preferences > MISC.",
        );
    } else {
        app.wiki.graph.play = true;
    }
}

/// Notes that match a search, in a colour of their own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub query: String,
    pub colour: [u8; 3],
}

/// The colours new groups get, in turn.
const GROUP_COLOURS: [[u8; 3]; 8] = [
    [230, 69, 83],
    [64, 160, 43],
    [30, 102, 245],
    [223, 142, 29],
    [136, 57, 239],
    [23, 146, 153],
    [234, 118, 203],
    [254, 100, 11],
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Local graph: only the notes near the current one.
    pub local: bool,
    /// How many links away from the current note the local graph goes.
    pub depth: u8,
    /// The local graph follows links to the current note, and from it.
    pub incoming: bool,
    pub outgoing: bool,
    /// The local graph shows the links its notes have among themselves.
    pub neighbours: bool,
    pub filter: String,
    /// Tags are dots of their own, linked to their notes.
    pub tags: bool,
    /// Files that are not notes (pictures) are shown.
    pub attachments: bool,
    /// Links to notes that don't exist yet are shown.
    pub missing: bool,
    /// Notes without links are shown.
    pub orphans: bool,
    /// The first group a note matches gives its colour.
    pub groups: Vec<Group>,
    /// Dots in no group take the colour of their first tag.
    pub tag_colours: bool,
    pub arrows: bool,
    /// Names on every dot, however small the graph is drawn.
    pub labels: bool,
    /// Names appear earlier (above 0) or later while zooming in.
    pub fade: f32,
    pub dot_size: f32,
    pub line_width: f32,
    pub centre: f32,
    pub repel: f32,
    pub pull: f32,
    pub distance: f32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            local: false,
            depth: 1,
            incoming: true,
            outgoing: true,
            neighbours: true,
            filter: String::new(),
            tags: false,
            attachments: true,
            missing: true,
            orphans: true,
            groups: Vec::new(),
            tag_colours: true,
            arrows: false,
            labels: false,
            fade: 0.0,
            dot_size: 1.0,
            line_width: 1.0,
            centre: 0.4,
            repel: 10.0,
            pull: 0.8,
            distance: LINK_LENGTH,
        }
    }
}

impl Options {
    /// As config.xml keeps them.
    pub fn value(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn read(value: &str) -> Options {
        let mut o: Options = serde_json::from_str(value).unwrap_or_default();
        let d = Options::default();
        let within = |v: &mut f32, lo: f32, hi: f32, usual: f32| {
            *v = if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                usual
            };
        };
        o.depth = o.depth.clamp(1, 5);
        within(&mut o.fade, -3.0, 3.0, d.fade);
        within(&mut o.dot_size, 0.3, 4.0, d.dot_size);
        within(&mut o.line_width, 0.3, 4.0, d.line_width);
        within(&mut o.centre, 0.0, 1.0, d.centre);
        within(&mut o.repel, 0.0, 20.0, d.repel);
        within(&mut o.pull, 0.0, 1.0, d.pull);
        within(&mut o.distance, 20.0, 300.0, d.distance);
        o
    }

    /// The forces of the layout: when they change, it moves again.
    pub fn forces(&self) -> [f32; 4] {
        [self.centre, self.repel, self.pull, self.distance]
    }

    pub fn add_group(&mut self, query: String) {
        let colour = GROUP_COLOURS
            .into_iter()
            .find(|c| self.groups.iter().all(|g| g.colour != *c))
            .unwrap_or(GROUP_COLOURS[self.groups.len() % GROUP_COLOURS.len()]);
        self.groups.push(Group { query, colour });
    }
}

/// What a button in the box asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    Play,
    Defaults,
}

/// The box over the graph.
pub fn options_ui(o: &mut Options, ui: &mut Ui) -> Option<Ask> {
    let mut ask = None;
    ui.spacing_mut().slider_width = (ui.available_width() - 60.0).max(40.0);
    let section = |ui: &mut Ui, title: &str, open: bool, add: &mut dyn FnMut(&mut Ui)| {
        egui::CollapsingHeader::new(RichText::new(title).strong())
            .id_salt(("graph options", title))
            .default_open(open)
            .show(ui, |ui| add(ui));
    };
    if o.local {
        section(ui, "Local graph", true, &mut |ui| {
            ui.label("Depth");
            crate::theme::slider(ui, Slider::new(&mut o.depth, 1..=5));
            ui.checkbox(&mut o.incoming, "Incoming links");
            ui.checkbox(&mut o.outgoing, "Outgoing links");
            ui.checkbox(&mut o.neighbours, "Links between neighbors");
        });
    }
    section(ui, "Filters", true, &mut |ui| {
        ui.checkbox(&mut o.tags, "Tags");
        ui.checkbox(&mut o.attachments, "Attachments");
        ui.checkbox(&mut o.missing, "Notes not created yet");
        ui.checkbox(&mut o.orphans, "Notes without links");
    });
    section(ui, "Groups", true, &mut |ui| {
        let mut remove = None;
        let mut up = None;
        for (i, g) in o.groups.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.color_edit_button_srgb(&mut g.colour)
                    .on_hover_text("The color of the notes this finds");
                let w = (ui.available_width() - if i > 0 { 54.0 } else { 28.0 }).max(30.0);
                ui.add(
                    egui::TextEdit::singleline(&mut g.query)
                        .hint_text("#tag path:folder")
                        .desired_width(w),
                )
                .on_hover_text(super::QUERY_HELP);
                if i > 0 && ui.small_button("⏶").on_hover_text("Goes first").clicked() {
                    up = Some(i);
                }
                if ui.small_button("×").on_hover_text("Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = up {
            o.groups.swap(i, i - 1);
        }
        if let Some(i) = remove {
            o.groups.remove(i);
        }
        if ui.button("New group").clicked() {
            o.add_group(String::new());
        }
        ui.checkbox(&mut o.tag_colours, "Color the others by tag");
    });
    section(ui, "Display", false, &mut |ui| {
        ui.checkbox(&mut o.arrows, "Arrows");
        ui.checkbox(&mut o.labels, "All names");
        ui.label("Names appear");
        crate::theme::slider(ui, Slider::new(&mut o.fade, -3.0..=3.0).fixed_decimals(1))
            .on_hover_text("To the right: earlier while zooming in");
        ui.label("Dot size");
        crate::theme::slider(
            ui,
            Slider::new(&mut o.dot_size, 0.3..=4.0).fixed_decimals(1),
        );
        ui.label("Link thickness");
        crate::theme::slider(
            ui,
            Slider::new(&mut o.line_width, 0.3..=4.0).fixed_decimals(1),
        );
        if ui
            .button("Play timelapse")
            .on_hover_text("The notes appear in the order they were created")
            .clicked()
        {
            ask = Some(Ask::Play);
        }
    });
    section(ui, "Forces", false, &mut |ui| {
        ui.label("Center force");
        crate::theme::slider(ui, Slider::new(&mut o.centre, 0.0..=1.0).fixed_decimals(2));
        ui.label("Repel force");
        crate::theme::slider(ui, Slider::new(&mut o.repel, 0.0..=20.0).fixed_decimals(1));
        ui.label("Link force");
        crate::theme::slider(ui, Slider::new(&mut o.pull, 0.0..=1.0).fixed_decimals(2));
        ui.label("Link distance");
        crate::theme::slider(
            ui,
            Slider::new(&mut o.distance, 20.0..=300.0).fixed_decimals(0),
        );
    });
    ui.add_space(4.0);
    if ui.button("Restore defaults").clicked() {
        ask = Some(Ask::Defaults);
    }
    ask
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_kept() {
        let mut o = Options {
            arrows: true,
            distance: 90.0,
            ..Default::default()
        };
        o.add_group("#a \"b c\"".into());
        o.add_group("path:x".into());
        assert_ne!(o.groups[0].colour, o.groups[1].colour);
        assert_eq!(Options::read(&o.value()), o);
        // what an older version wrote, or someone by hand
        assert_eq!(Options::read(""), Options::default());
        let o = Options::read(r#"{"tags": true, "depth": 40, "repel": -3, "new": 1}"#);
        assert!(o.tags && o.missing);
        assert_eq!((o.depth, o.repel), (5, 0.0));
    }

    #[test]
    fn commands_are_all_named() {
        let named: Vec<i32> = palette_entries().into_iter().map(|e| e.1).collect();
        for id in CMD_GRAPH..=CMD_LARGE {
            assert_eq!(handles(id), named.contains(&id), "{id}");
        }
    }
}
