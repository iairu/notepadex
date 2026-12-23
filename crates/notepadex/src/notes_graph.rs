//! Beyond Notepad++: View > Graph View and View > Tags, as in Obsidian.
//!
//! The graph draws every note of the workspace (crate::wiki) as a dot and
//! every `[[link]]` between two notes as a line, laid out by a small force
//! simulation: linked notes pull together, all notes push apart. A click
//! on a dot opens its note; dragging a dot moves it, dragging the
//! background pans and the wheel zooms. Local mode shows only the notes
//! within a few links of the current one. The filter takes the same
//! searches as the Tags panel (`#tag`, `key:value`, see
//! [`crate::note_meta::Query`]), and dots take the colour of their first
//! tag.
//!
//! The Tags panel lists the tags of the notes (front matter `tags:` and
//! `#tags` in the text, nested ones under their parent) and the keys of
//! their front matter, with how many notes have each. A click on one
//! searches for it; the search box takes any query, and the matching
//! notes are listed below it.

use crate::app::App;
use crate::note_meta::{NoteMeta, Query};
use crate::wiki::Vault;
use egui::{pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

pub const GRAPH_TITLE: &str = "Graph View";
pub const TAGS_TITLE: &str = "Tags";

/// The graph stops laying itself out when it has cooled down this much.
const MIN_ALPHA: f32 = 0.004;
/// The length of a link at rest, in graph units.
const LINK_LENGTH: f32 = 60.0;
/// The most notes drawn: the rest are left out, the least linked first.
const MAX_NODES: usize = 3000;
/// The most notes listed under a search in the Tags panel.
const MAX_LISTED: usize = 500;

// ----- the graph's model -------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeKind {
    /// A note of the vault (its index there).
    Note(usize),
    /// A link to a note that does not exist yet: its name, and a note
    /// linking to it.
    Missing { name: String, from: usize },
}

#[derive(Debug, Clone)]
pub struct Node {
    /// Keeps its place when the graph is made again.
    pub key: String,
    pub label: String,
    pub kind: NodeKind,
    pub pos: Vec2,
    pub vel: Vec2,
    pub degree: usize,
    /// Its first tag, which gives its colour.
    pub tag: Option<String>,
    pub attachment: bool,
}

/// The options of the graph that change which notes it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shape {
    generation: u64,
    local: Option<(PathBuf, u8)>,
    filter: String,
    orphans: bool,
    missing: bool,
    attachments: bool,
}

pub struct GraphState {
    /// Local graph: only the notes near the current one.
    pub local: bool,
    /// How many links away from the current note the local graph goes.
    pub depth: u8,
    pub filter: String,
    /// Notes without links are shown.
    pub orphans: bool,
    /// Links to notes that don't exist yet are shown.
    pub missing: bool,
    /// Files that are not notes (pictures) are shown.
    pub attachments: bool,
    /// Dots take the colour of their first tag.
    pub tag_colours: bool,
    /// Labels on every dot, not only the ones hovered or near.
    pub labels: bool,
    pub nodes: Vec<Node>,
    pub edges: Vec<(usize, usize)>,
    shape: Option<Shape>,
    /// The places of notes no longer shown, kept for when they are again.
    places: HashMap<String, Vec2>,
    pan: Vec2,
    zoom: f32,
    /// How much the layout still moves; 0 when it has settled.
    alpha: f32,
    dragging: Option<usize>,
    /// The graph keeps itself fitted to the panel until it is panned,
    /// zoomed or a dot is dragged.
    auto_fit: bool,
    /// How many notes were left out (over [`MAX_NODES`]).
    pub left_out: usize,
}

impl Default for GraphState {
    fn default() -> Self {
        GraphState {
            local: false,
            depth: 1,
            filter: String::new(),
            orphans: true,
            missing: false,
            attachments: true,
            tag_colours: true,
            labels: false,
            nodes: Vec::new(),
            edges: Vec::new(),
            shape: None,
            places: HashMap::new(),
            pan: Vec2::ZERO,
            zoom: 1.0,
            alpha: 0.0,
            dragging: None,
            auto_fit: true,
            left_out: 0,
        }
    }
}

/// A number from a string, the same every run: places new dots and picks
/// tag colours.
fn hash(s: &str) -> u64 {
    // FNV-1a
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// A small offset from a key, for a dot placed next to another.
fn jitter(key: &str) -> Vec2 {
    let h = hash(key);
    let a = (h & 0xffff) as f32 / 65535.0 * std::f32::consts::TAU;
    let r = 10.0 + ((h >> 16) & 0xff) as f32 / 255.0 * 20.0;
    vec2(a.cos() * r, a.sin() * r)
}

/// The notes within `depth` links of `center` (it included).
fn near(vault: &Vault, center: usize, depth: u8) -> HashSet<usize> {
    let mut adj: HashMap<usize, Vec<usize>> = HashMap::new();
    for &(a, b) in &vault.links {
        adj.entry(a).or_default().push(b);
        adj.entry(b).or_default().push(a);
    }
    let mut seen = HashSet::from([center]);
    let mut queue = VecDeque::from([(center, 0u8)]);
    while let Some((i, d)) = queue.pop_front() {
        if d >= depth {
            continue;
        }
        for &n in adj.get(&i).into_iter().flatten() {
            if seen.insert(n) {
                queue.push_back((n, d + 1));
            }
        }
    }
    seen
}

/// The nodes and edges of the graph of `vault`, as `shape` asks. A note
/// that has a place in `places` keeps it.
fn build(
    vault: &Vault,
    shape: &Shape,
    places: &HashMap<String, Vec2>,
) -> (Vec<Node>, Vec<(usize, usize)>, usize) {
    let query = Query::parse(&shape.filter);
    let center = shape
        .local
        .as_ref()
        .and_then(|(p, d)| vault.find(p).map(|i| (i, *d)));
    let mut keep: Vec<bool> = match (&shape.local, center) {
        (Some(_), Some((c, d))) => {
            let set = near(vault, c, d);
            (0..vault.notes.len()).map(|i| set.contains(&i)).collect()
        }
        // the current document is no note of the vault: nothing is near it
        (Some(_), None) => vec![false; vault.notes.len()],
        (None, _) => vault
            .notes
            .iter()
            .map(|n| n.attachment || query.matches(&n.rel, &n.meta))
            .collect(),
    };
    if shape.local.is_some() && !query.is_empty() {
        for (i, n) in vault.notes.iter().enumerate() {
            let centre = center.is_some_and(|(c, _)| c == i);
            if keep[i] && !n.attachment && !centre && !query.matches(&n.rel, &n.meta) {
                keep[i] = false;
            }
        }
    }
    if !shape.attachments {
        for (i, n) in vault.notes.iter().enumerate() {
            if n.attachment {
                keep[i] = false;
            }
        }
    }
    // an attachment is shown only when a note shown links to it
    let linked: HashSet<usize> = vault
        .links
        .iter()
        .filter(|&&(a, b)| keep[a] && keep[b])
        .flat_map(|&(a, b)| [a, b])
        .collect();
    for (i, n) in vault.notes.iter().enumerate() {
        if keep[i] && n.attachment && !linked.contains(&i) {
            keep[i] = false;
        }
    }
    let missing: Vec<&(usize, String)> = if shape.missing {
        vault.missing.iter().filter(|(f, _)| keep[*f]).collect()
    } else {
        Vec::new()
    };
    let mut degree = vec![0usize; vault.notes.len()];
    for &(a, b) in &vault.links {
        if keep[a] && keep[b] {
            degree[a] += 1;
            degree[b] += 1;
        }
    }
    for (f, _) in &missing {
        degree[*f] += 1;
    }
    if !shape.orphans {
        for i in 0..keep.len() {
            let centre = center.is_some_and(|(c, _)| c == i);
            if keep[i] && degree[i] == 0 && !centre {
                keep[i] = false;
            }
        }
    }
    // too many: the least linked notes are left out
    let mut chosen: Vec<usize> = (0..keep.len()).filter(|&i| keep[i]).collect();
    let mut left_out = 0;
    if chosen.len() > MAX_NODES {
        chosen.sort_by_key(|&i| std::cmp::Reverse(degree[i]));
        left_out = chosen.len() - MAX_NODES;
        chosen.truncate(MAX_NODES);
        chosen.sort_unstable();
    }
    let mut index_of: HashMap<usize, usize> = HashMap::new();
    let mut nodes: Vec<Node> = Vec::new();
    for &i in &chosen {
        let n = &vault.notes[i];
        let key = n.path.to_string_lossy().into_owned();
        index_of.insert(i, nodes.len());
        nodes.push(Node {
            pos: Vec2::ZERO,
            vel: Vec2::ZERO,
            label: n.name.clone(),
            kind: NodeKind::Note(i),
            degree: 0,
            tag: n
                .meta
                .tags
                .first()
                .map(|t| t.split('/').next().unwrap_or(t).to_string()),
            attachment: n.attachment,
            key,
        });
    }
    let mut edges = Vec::new();
    for &(a, b) in &vault.links {
        if let (Some(&x), Some(&y)) = (index_of.get(&a), index_of.get(&b)) {
            edges.push((x, y));
        }
    }
    // the missing notes: one dot a name, linked from each note naming it
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for (f, name) in missing {
        let Some(&from) = index_of.get(f) else {
            continue;
        };
        let lower = name.to_lowercase();
        let at = *by_name.entry(lower.clone()).or_insert_with(|| {
            nodes.push(Node {
                key: format!("?{lower}"),
                label: name.clone(),
                kind: NodeKind::Missing {
                    name: name.clone(),
                    from: *f,
                },
                pos: Vec2::ZERO,
                vel: Vec2::ZERO,
                degree: 0,
                tag: None,
                attachment: false,
            });
            nodes.len() - 1
        });
        edges.push((from, at));
    }
    for &(a, b) in &edges {
        nodes[a].degree += 1;
        nodes[b].degree += 1;
    }
    // places: kept, else next to a linked dot that has one, else on a
    // spiral
    let mut placed = vec![false; nodes.len()];
    for (i, n) in nodes.iter_mut().enumerate() {
        if let Some(p) = places.get(&n.key) {
            n.pos = *p;
            placed[i] = true;
        }
    }
    for round in 0..3 {
        for &(a, b) in &edges {
            for (x, y) in [(a, b), (b, a)] {
                if placed[x] && !placed[y] {
                    nodes[y].pos = nodes[x].pos + jitter(&nodes[y].key);
                    placed[y] = true;
                }
            }
        }
        if round == 0 {
            // dots with no place and no placed neighbour start a spiral
            let mut k = 0usize;
            for i in 0..nodes.len() {
                if !placed[i] {
                    let a = k as f32 * 2.399_963; // the golden angle
                    let r = LINK_LENGTH * 0.6 * (k as f32 + 1.0).sqrt();
                    nodes[i].pos = vec2(a.cos() * r, a.sin() * r) + jitter(&nodes[i].key) * 0.1;
                    placed[i] = true;
                    k += 1;
                    // its neighbours then go next to it
                    if edges.iter().any(|&(a, b)| a == i || b == i) {
                        break;
                    }
                }
            }
        }
    }
    for (i, n) in nodes.iter_mut().enumerate() {
        if !placed[i] {
            n.pos = jitter(&n.key) * 5.0;
        }
    }
    (nodes, edges, left_out)
}

/// Lays the graph out in one go, for when nothing should move on its own;
/// false when it is too large for one frame and goes on in the next. While a dot is dragged only that dot moves.
fn settle(g: &mut GraphState) -> bool {
    if g.dragging.is_some() {
        return true;
    }
    // it takes about 370 steps
    let steps = (100_000 / g.nodes.len().max(1)).max(10);
    for _ in 0..steps {
        if g.alpha <= MIN_ALPHA {
            break;
        }
        step(&mut g.nodes, &g.edges, g.alpha, None);
        g.alpha *= 0.985;
    }
    g.alpha <= MIN_ALPHA
}

/// One step of the layout: pushes all dots apart, pulls linked ones
/// together and everything towards the middle. `pinned` stays where it
/// is (it is being dragged).
pub fn step(nodes: &mut [Node], edges: &[(usize, usize)], alpha: f32, pinned: Option<usize>) {
    let n = nodes.len();
    if n == 0 {
        return;
    }
    let mut force = vec![Vec2::ZERO; n];
    const REPULSION: f32 = 4000.0;
    // a grid: dots far apart don't push each other (many dots)
    let cutoff = LINK_LENGTH * 6.0;
    if n <= 400 {
        for i in 0..n {
            for j in i + 1..n {
                let d = nodes[i].pos - nodes[j].pos;
                let d2 = d.length_sq().max(1.0);
                let f = d * (REPULSION / (d2 * d2.sqrt()));
                force[i] += f;
                force[j] -= f;
            }
        }
    } else {
        let cell = |p: Vec2| ((p.x / cutoff).floor() as i32, (p.y / cutoff).floor() as i32);
        let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (i, node) in nodes.iter().enumerate() {
            grid.entry(cell(node.pos)).or_default().push(i);
        }
        for i in 0..n {
            let (cx, cy) = cell(nodes[i].pos);
            for gx in cx - 1..=cx + 1 {
                for gy in cy - 1..=cy + 1 {
                    for &j in grid.get(&(gx, gy)).into_iter().flatten() {
                        if j <= i {
                            continue;
                        }
                        let d = nodes[i].pos - nodes[j].pos;
                        let d2 = d.length_sq().max(1.0);
                        if d2 > cutoff * cutoff {
                            continue;
                        }
                        let f = d * (REPULSION / (d2 * d2.sqrt()));
                        force[i] += f;
                        force[j] -= f;
                    }
                }
            }
        }
    }
    for &(a, b) in edges {
        let d = nodes[b].pos - nodes[a].pos;
        let len = d.length().max(0.01);
        // dots with many links pull less each, as in d3-force
        let w = 1.0 / nodes[a].degree.min(nodes[b].degree).max(1) as f32;
        let f = d / len * (len - LINK_LENGTH) * 0.08 * w.sqrt();
        force[a] += f;
        force[b] -= f;
    }
    for (i, node) in nodes.iter_mut().enumerate() {
        if Some(i) == pinned {
            node.vel = Vec2::ZERO;
            continue;
        }
        let gravity = -node.pos * 0.012;
        node.vel = (node.vel + (force[i] + gravity) * alpha) * 0.6;
        let speed = node.vel.length();
        if speed > 40.0 {
            node.vel *= 40.0 / speed;
        }
        node.pos += node.vel;
    }
}

/// The colour of a tag: a hue from its name.
fn tag_colour(tag: &str, dark: bool) -> Color32 {
    let hue = (hash(tag) % 360) as f32 / 360.0;
    let (s, v) = if dark { (0.55, 0.9) } else { (0.65, 0.75) };
    egui::ecolor::Hsva::new(hue, s, v, 1.0).into()
}

// ----- the graph panel ---------------------------------------------------------

/// Makes the graph again when the notes or the options changed.
fn refresh(app: &mut App, vault: &Arc<Vault>) {
    let current = app.tab().doc.path.clone();
    let g = &mut app.wiki.graph;
    let shape = Shape {
        generation: vault.generation,
        local: if g.local {
            Some((current.unwrap_or_default(), g.depth.max(1)))
        } else {
            None
        },
        filter: g.filter.trim().to_string(),
        orphans: g.orphans,
        missing: g.missing,
        attachments: g.attachments,
    };
    if g.shape.as_ref() == Some(&shape) {
        return;
    }
    let first = g.nodes.is_empty();
    for n in &g.nodes {
        g.places.insert(n.key.clone(), n.pos);
    }
    let (nodes, edges, left_out) = build(vault, &shape, &g.places);
    let new = nodes
        .iter()
        .filter(|n| !g.places.contains_key(&n.key))
        .count();
    let changed_view = g
        .shape
        .as_ref()
        .is_none_or(|s| s.local != shape.local || s.filter != shape.filter);
    g.nodes = nodes;
    g.edges = edges;
    g.left_out = left_out;
    g.dragging = None;
    // a few new notes stir the graph a little; a new graph lays itself out
    g.alpha = if first || new * 4 > g.nodes.len() {
        1.0
    } else if new > 0 {
        g.alpha.max(0.3)
    } else {
        g.alpha.max(0.05)
    };
    if first || changed_view {
        g.auto_fit = true;
    }
    g.shape = Some(shape);
}

/// Zoom and pan that show every dot in `rect`.
fn fit(g: &mut GraphState, rect: Rect) {
    if g.nodes.is_empty() {
        g.pan = Vec2::ZERO;
        g.zoom = 1.0;
        return;
    }
    let mut min = vec2(f32::MAX, f32::MAX);
    let mut max = vec2(f32::MIN, f32::MIN);
    for n in &g.nodes {
        min = min.min(n.pos);
        max = max.max(n.pos);
    }
    // room around the dots for their labels
    let room = rect.shrink2(vec2(50.0, 24.0));
    let size = (max - min).max(vec2(LINK_LENGTH, LINK_LENGTH));
    g.zoom = (room.width().max(20.0) / size.x)
        .min(room.height().max(20.0) / size.y)
        .clamp(0.05, 2.0);
    g.pan = -(min + max) / 2.0;
}

/// View > Graph View.
pub fn graph_ui(app: &mut App, ui: &mut Ui) {
    let vault = crate::wiki::vault(app);
    if app.tabs.is_empty() {
        return;
    }
    refresh(app, &vault);
    let t = app.theme;
    let current = app.tab().doc.path.clone();
    let small = FontId::proportional(11.5);
    let mut open_note: Option<usize> = None;
    let mut create: Option<(usize, String)> = None;

    // the bar: filter, local, options
    ui.add_space(3.0);
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        let g = &mut app.wiki.graph;
        let w = (ui.available_width() - 120.0).max(40.0);
        ui.add(
            egui::TextEdit::singleline(&mut g.filter)
                .hint_text("Filter: #tag key:value")
                .desired_width(w),
        )
        .on_hover_text(QUERY_HELP);
        ui.toggle_value(&mut g.local, "Local")
            .on_hover_text("Only the notes near the current one");
        ui.menu_button("⚙", |ui| {
            ui.set_min_width(190.0);
            ui.horizontal(|ui| {
                ui.label("Local depth");
                ui.add(egui::DragValue::new(&mut g.depth).range(1..=5));
            });
            ui.checkbox(&mut g.orphans, "Notes without links");
            ui.checkbox(&mut g.missing, "Notes not created yet");
            ui.checkbox(&mut g.attachments, "Attachments");
            ui.checkbox(&mut g.tag_colours, "Colour by tag");
            ui.checkbox(&mut g.labels, "All labels");
            ui.separator();
            if ui.button("Fit to view").clicked() {
                g.auto_fit = true;
                ui.close();
            }
            if ui.button("Lay out again").clicked() {
                g.places.clear();
                g.shape = None;
                g.nodes.clear();
                ui.close();
            }
        });
    });

    let rect = Rect::from_min_max(
        ui.cursor().min + vec2(0.0, 2.0),
        ui.max_rect().right_bottom() - vec2(0.0, 18.0),
    );
    if rect.width() < 20.0 || rect.height() < 20.0 {
        return;
    }
    // the layout settles itself between frames
    {
        let g = &mut app.wiki.graph;
        if crate::motion::off() {
            if !settle(g) {
                // a large graph: still at it, and nothing to see yet
                ui.ctx().request_repaint();
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "Laying out...",
                    FontId::proportional(12.0),
                    t.text,
                );
                return;
            }
        } else if g.alpha > MIN_ALPHA {
            // a large graph takes several steps a frame to settle as fast
            let steps = if g.nodes.len() < 300 { 2 } else { 1 };
            for _ in 0..steps {
                step(&mut g.nodes, &g.edges, g.alpha, g.dragging);
                g.alpha *= if g.dragging.is_some() { 1.0 } else { 0.985 };
            }
            ui.ctx().request_repaint();
        }
        if g.auto_fit {
            fit(g, rect);
        }
    }
    let resp = ui.allocate_rect(rect, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.ctrl_bg);
    let g = &mut app.wiki.graph;
    let centre = rect.center().to_vec2();
    let to_screen = |p: Vec2, g: &GraphState| -> Pos2 { ((p + g.pan) * g.zoom + centre).to_pos2() };
    let radius = |n: &Node, zoom: f32| -> f32 {
        ((3.5 + (n.degree as f32).sqrt() * 1.6) * zoom.sqrt()).clamp(2.0, 18.0)
    };

    // zoom about the pointer
    if resp.hovered() {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        let factor = pinch * (scroll * 0.0015).exp();
        if (factor - 1.0).abs() > 1e-4 {
            if let Some(p) = resp.hover_pos() {
                let world = (p.to_vec2() - centre) / g.zoom - g.pan;
                g.zoom = (g.zoom * factor).clamp(0.05, 6.0);
                g.pan = (p.to_vec2() - centre) / g.zoom - world;
                g.auto_fit = false;
            }
        }
    }
    let pointer = resp.hover_pos().or(resp.interact_pointer_pos());
    let hovered = pointer.and_then(|p| {
        g.nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (i, to_screen(n.pos, g).distance(p) - radius(n, g.zoom)))
            .filter(|(_, d)| *d < 4.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    });
    if resp.drag_started() {
        g.dragging = hovered;
        g.auto_fit = false;
    }
    if resp.dragged() {
        let d = resp.drag_delta() / g.zoom;
        match g.dragging {
            Some(i) if i < g.nodes.len() => {
                g.nodes[i].pos += d;
                g.alpha = g.alpha.max(0.25);
            }
            _ => g.pan += d,
        }
    }
    if resp.drag_stopped() {
        g.dragging = None;
    }
    if resp.clicked() {
        if let Some(i) = hovered {
            match &g.nodes[i].kind {
                NodeKind::Note(v) => open_note = Some(*v),
                NodeKind::Missing { name, from } => create = Some((*from, name.clone())),
            }
        }
    }
    if hovered.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    } else if resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }

    // what to draw brighter: the dot hovered (or dragged) and its links
    let focus = g.dragging.or(hovered);
    let near: HashSet<usize> = match focus {
        Some(f) => g
            .edges
            .iter()
            .filter_map(|&(a, b)| {
                if a == f {
                    Some(b)
                } else if b == f {
                    Some(a)
                } else {
                    None
                }
            })
            .chain([f])
            .collect(),
        None => HashSet::new(),
    };
    let dark = t.is_dark();
    let edge = t.line;
    for &(a, b) in &g.edges {
        let (pa, pb) = (to_screen(g.nodes[a].pos, g), to_screen(g.nodes[b].pos, g));
        let lit = focus.is_some_and(|f| a == f || b == f);
        let colour = if lit {
            t.accent
        } else if focus.is_some() {
            edge.gamma_multiply(0.4)
        } else {
            edge
        };
        painter.line_segment([pa, pb], Stroke::new(if lit { 1.6 } else { 1.0 }, colour));
    }
    let show_all_labels = g.labels || g.zoom > 1.4 || (g.nodes.len() <= 30 && g.zoom >= 0.7);
    for (i, n) in g.nodes.iter().enumerate() {
        let p = to_screen(n.pos, g);
        let r = radius(n, g.zoom);
        if !rect.expand(r + 80.0).contains(p) {
            continue;
        }
        let is_current =
            matches!(n.kind, NodeKind::Note(v) if current.as_ref() == Some(&vault.notes[v].path));
        let faded = focus.is_some() && !near.contains(&i);
        let mut fill = match (&n.kind, &n.tag) {
            _ if is_current => t.accent,
            (NodeKind::Missing { .. }, _) => Color32::TRANSPARENT,
            _ if n.attachment => t.disabled_text,
            (_, Some(tag)) if g.tag_colours => tag_colour(tag, dark),
            _ => t.dim_text,
        };
        if faded {
            fill = fill.gamma_multiply(0.35);
        }
        painter.circle_filled(p, r, fill);
        if matches!(n.kind, NodeKind::Missing { .. }) {
            let c = if faded {
                t.dim_text.gamma_multiply(0.35)
            } else {
                t.dim_text
            };
            painter.circle_stroke(p, r, Stroke::new(1.0, c));
        }
        if focus == Some(i) || is_current {
            painter.circle_stroke(p, r + 2.0, Stroke::new(1.5, t.text));
        }
        let label = show_all_labels || near.contains(&i) || is_current;
        if label {
            let colour = if faded {
                t.dim_text.gamma_multiply(0.5)
            } else if focus == Some(i) {
                t.text
            } else {
                t.dim_text
            };
            painter.text(
                p + vec2(0.0, r + 2.0),
                egui::Align2::CENTER_TOP,
                &n.label,
                small.clone(),
                colour,
            );
        }
    }
    if g.nodes.is_empty() {
        let text = if g.local && current.is_none() {
            "Save this document to see the notes near it."
        } else if g.local {
            "This document links to no notes, and none link to it."
        } else if !g.filter.trim().is_empty() {
            "No notes match the filter."
        } else if app.panels.folders.is_empty() && crate::platform::has_folders() {
            "Open a folder as workspace to see the links between its notes."
        } else {
            "No notes yet."
        };
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            text,
            small.clone(),
            t.dim_text,
        );
    }
    if let Some(i) = hovered {
        let n = &g.nodes[i];
        let tip = match &n.kind {
            NodeKind::Note(v) => {
                let note = &vault.notes[*v];
                let mut s = note.rel.clone();
                if !note.meta.tags.is_empty() {
                    s.push('\n');
                    s.push_str(&tags_line(&note.meta));
                }
                s
            }
            NodeKind::Missing { name, .. } => {
                format!("{name}\nNo such note yet: click to create it")
            }
        };
        resp.clone().on_hover_text_at_pointer(tip);
    }
    // the status line
    let links = g.edges.len();
    let mut status = format!("{} notes, {} links", g.nodes.len(), links);
    if g.left_out > 0 {
        status.push_str(&format!(" ({} least linked left out)", g.left_out));
    }
    ui.painter().text(
        pos2(rect.left() + 6.0, rect.bottom() + 3.0),
        egui::Align2::LEFT_TOP,
        status,
        small,
        t.dim_text,
    );

    let ctx = ui.ctx().clone();
    if let Some(v) = open_note {
        let path = vault.notes[v].path.clone();
        crate::wiki::open(app, &path);
    }
    if let Some((from, name)) = create {
        let path = vault.notes[from].path.clone();
        crate::wiki::open_then(app, &path, move |app| {
            crate::wiki::follow(app, &ctx, &name, None);
        });
    }
}

/// The tags of a note as `#a #b`.
fn tags_line(meta: &NoteMeta) -> String {
    meta.tags
        .iter()
        .map(|t| format!("#{t}"))
        .collect::<Vec<_>>()
        .join(" ")
}

const QUERY_HELP: &str = "#tag or tag:name: notes with the tag (or one nested in it)\n\
key:value: a property contains the value\n\
key=value: a property is the value\n\
has:key: notes with the property\n\
path:text: the path contains the text\n\
-term: leaves out what the term finds\n\
a OR b: notes that match either side\n\
\"two words\": one term";

// ----- the Tags panel ----------------------------------------------------------

#[derive(Default)]
pub struct TagsState {
    pub query: String,
    /// The most used tags first, rather than by name.
    pub by_count: bool,
}

/// A tag and how many notes have it, or a tag nested in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagCount {
    pub tag: String,
    /// How deep it is nested: 0 for `a`, 1 for `a/b`.
    pub depth: usize,
    pub count: usize,
}

/// Every tag of `metas` and its parents, with their counts, in tree
/// order: each parent before its children.
pub fn tag_tree<'a>(metas: impl Iterator<Item = &'a NoteMeta>, by_count: bool) -> Vec<TagCount> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for m in metas {
        let mut mine: HashSet<String> = HashSet::new();
        for t in &m.tags {
            let parts: Vec<&str> = t.split('/').filter(|p| !p.is_empty()).collect();
            for k in 1..=parts.len() {
                mine.insert(parts[..k].join("/"));
            }
        }
        for t in mine {
            *counts.entry(t).or_default() += 1;
        }
    }
    // the children of each parent, then walked in order
    let mut children: BTreeMap<String, Vec<(String, usize)>> = BTreeMap::new();
    for (t, c) in &counts {
        let parent = t
            .rsplit_once('/')
            .map(|(p, _)| p.to_string())
            .unwrap_or_default();
        children.entry(parent).or_default().push((t.clone(), *c));
    }
    if by_count {
        for list in children.values_mut() {
            list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        }
    }
    let mut out = Vec::new();
    fn walk(
        parent: &str,
        depth: usize,
        children: &BTreeMap<String, Vec<(String, usize)>>,
        out: &mut Vec<TagCount>,
    ) {
        for (t, c) in children.get(parent).into_iter().flatten() {
            out.push(TagCount {
                tag: t.clone(),
                depth,
                count: *c,
            });
            walk(t, depth + 1, children, out);
        }
    }
    walk("", 0, &children, &mut out);
    out
}

/// The property keys of `metas` and how many notes have each, by name.
pub fn property_keys<'a>(metas: impl Iterator<Item = &'a NoteMeta>) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<String, (String, usize)> = BTreeMap::new();
    for m in metas {
        let mut mine = HashSet::new();
        for p in &m.props {
            let k = p.key.to_lowercase();
            if mine.insert(k.clone()) {
                counts.entry(k).or_insert_with(|| (p.key.clone(), 0)).1 += 1;
            }
        }
    }
    counts.into_values().collect()
}

/// Puts `term` in the query: alone, or added to it (Ctrl or Shift held).
fn add_term(query: &mut String, term: &str, add: bool) {
    if add && !query.trim().is_empty() {
        if !query.split_whitespace().any(|w| w == term) {
            query.push(' ');
            query.push_str(term);
        }
    } else {
        *query = term.to_string();
    }
}

/// View > Tags.
pub fn tags_ui(app: &mut App, ui: &mut Ui) {
    let vault = crate::wiki::vault(app);
    let t = app.theme;
    let small = FontId::proportional(11.5);
    let mut open_note: Option<PathBuf> = None;
    let mut to_graph = false;
    let notes: Vec<&crate::wiki::VaultNote> =
        vault.notes.iter().filter(|n| !n.attachment).collect();
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            let s = &mut app.wiki.tags;
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut s.query)
                        .hint_text("Search: #tag key:value")
                        .desired_width((ui.available_width() - 84.0).max(30.0)),
                )
                .on_hover_text(QUERY_HELP);
                let sort = if s.by_count { "#↓" } else { "A↓" };
                if ui
                    .button(sort)
                    .on_hover_text(if s.by_count {
                        "Sorted by how many notes: click to sort by name"
                    } else {
                        "Sorted by name: click to sort by how many notes"
                    })
                    .clicked()
                {
                    s.by_count = !s.by_count;
                }
                if ui
                    .button("◎")
                    .on_hover_text("Show these notes in the Graph View")
                    .clicked()
                {
                    to_graph = true;
                }
            });
            let query = Query::parse(&s.query);
            let add = ui.input(|i| i.modifiers.command || i.modifiers.shift);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 2.0);
                    if !query.is_empty() {
                        let hits: Vec<&&crate::wiki::VaultNote> = notes
                            .iter()
                            .filter(|n| query.matches(&n.rel, &n.meta))
                            .collect();
                        ui.label(egui::RichText::new(format!("Notes ({})", hits.len())).strong());
                        if hits.is_empty() {
                            ui.label(
                                egui::RichText::new("No notes match.")
                                    .color(t.dim_text)
                                    .font(small.clone()),
                            );
                        }
                        for n in hits.iter().take(MAX_LISTED) {
                            let resp = ui
                                .add(
                                    egui::Label::new(egui::RichText::new(&n.rel).color(t.text))
                                        .sense(Sense::click())
                                        .truncate(),
                                )
                                .on_hover_text(n.path.display().to_string());
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if resp.clicked() {
                                open_note = Some(n.path.clone());
                            }
                            if !n.meta.tags.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!("  {}", tags_line(&n.meta)))
                                            .color(t.dim_text)
                                            .font(small.clone()),
                                    )
                                    .truncate(),
                                );
                            }
                        }
                        if hits.len() > MAX_LISTED {
                            ui.label(
                                egui::RichText::new(format!("… and {} more", hits.len() - MAX_LISTED))
                                    .color(t.dim_text)
                                    .font(small.clone()),
                            );
                        }
                        ui.add_space(8.0);
                        ui.separator();
                    }
                    let tags = tag_tree(notes.iter().map(|n| &*n.meta), s.by_count);
                    ui.label(egui::RichText::new(format!("Tags ({})", tags.len())).strong());
                    if tags.is_empty() {
                        ui.label(
                            egui::RichText::new(
                                "No tags yet. Add tags: [a, b] to a note's front matter, or #tags to its text.",
                            )
                            .color(t.dim_text)
                            .font(small.clone()),
                        );
                    }
                    for tc in &tags {
                        let term = format!("#{}", tc.tag);
                        let on = query.groups.iter().flatten().any(|(neg, x)| {
                            !neg && *x == crate::note_meta::Term::Tag(tc.tag.clone())
                        });
                        let name = tc.tag.rsplit('/').next().unwrap_or(&tc.tag);
                        let text = egui::RichText::new(format!(
                            "{}#{}  {}",
                            "    ".repeat(tc.depth),
                            name,
                            tc.count
                        ))
                        .color(if on { t.accent } else { t.text });
                        let resp = ui
                            .add(egui::Label::new(text).sense(Sense::click()).truncate())
                            .on_hover_text(format!(
                                "{term}: {} notes. Click to search, Ctrl+click to add to the search.",
                                tc.count
                            ));
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            add_term(&mut s.query, &term, add);
                        }
                    }
                    let keys = property_keys(notes.iter().map(|n| &*n.meta));
                    if !keys.is_empty() {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.label(
                            egui::RichText::new(format!("Properties ({})", keys.len())).strong(),
                        );
                        for (k, c) in &keys {
                            let term = format!("has:{}", k.to_lowercase());
                            let resp = ui
                                .add(
                                    egui::Label::new(
                                        egui::RichText::new(format!("{k}  {c}")).color(t.text),
                                    )
                                    .sense(Sense::click())
                                    .truncate(),
                                )
                                .on_hover_text(format!(
                                    "{term}: {c} notes. Click to search, Ctrl+click to add to the search."
                                ));
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if resp.clicked() {
                                add_term(&mut s.query, &term, add);
                            }
                        }
                    }
                    if crate::platform::has_folders() && app.panels.folders.is_empty() {
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(
                                "Only the open documents are read. Open a folder as workspace to see the tags of all its notes.",
                            )
                            .color(t.dim_text)
                            .font(small.clone()),
                        );
                    }
                });
        });
    if to_graph {
        app.wiki.graph.filter = app.wiki.tags.query.clone();
        app.wiki.graph.local = false;
        if !app.panels.is_open(crate::panels::Panel::Graph) {
            app.panels.toggle(crate::panels::Panel::Graph);
        }
    }
    if let Some(p) = open_note {
        crate::wiki::open(app, &p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note_meta::parse;
    use crate::wiki::{build_vault, refs, Resolver, Target};

    fn vault(notes: &[(&str, &str)]) -> Vault {
        let targets: Vec<Target> = notes
            .iter()
            .map(|(rel, _)| Target {
                path: PathBuf::from(format!("/w/{rel}")),
                rel: rel.to_string(),
            })
            .chain([Target {
                path: PathBuf::from("/w/img.png"),
                rel: "img.png".into(),
            }])
            .collect();
        let resolver = Resolver::new(targets);
        let sources = notes
            .iter()
            .map(|(rel, text)| {
                (
                    PathBuf::from(format!("/w/{rel}")),
                    rel.to_string(),
                    Arc::new(refs(text)),
                    Arc::new(parse(text)),
                )
            })
            .collect();
        build_vault(sources, &resolver, 1)
    }

    fn sample() -> Vault {
        vault(&[
            (
                "A.md",
                "---\ntags: [x]\n---\n[[B]] [[C]] [[B]] [[Nope]] ![[img.png]]",
            ),
            ("B.md", "#y back to [[A]]"),
            ("C.md", "[[D]] #x/sub"),
            ("D.md", "end"),
            ("Lonely.md", "#y"),
        ])
    }

    fn shape(local: Option<(&str, u8)>, filter: &str) -> Shape {
        Shape {
            generation: 1,
            local: local.map(|(p, d)| (PathBuf::from(format!("/w/{p}")), d)),
            filter: filter.into(),
            orphans: true,
            missing: false,
            attachments: true,
        }
    }

    fn labels(nodes: &[Node]) -> Vec<String> {
        let mut v: Vec<String> = nodes.iter().map(|n| n.label.clone()).collect();
        v.sort();
        v
    }

    #[test]
    fn vault_links() {
        let v = sample();
        // A->B, A->C, A->img, B->A, C->D; the doubled [[B]] once
        assert_eq!(v.links.len(), 5);
        assert_eq!(v.missing, vec![(0, "Nope".to_string())]);
        let img = v.notes.iter().position(|n| n.attachment).unwrap();
        assert_eq!(v.notes[img].rel, "img.png");
        let mut n: Vec<usize> = v
            .links
            .iter()
            .filter_map(|&(a, b)| (a == 0).then_some(b).or((b == 0).then_some(a)))
            .collect();
        n.sort();
        assert_eq!(n, vec![1, 1, 2, img]);
    }

    #[test]
    fn builds_graphs() {
        let v = sample();
        let none = HashMap::new();
        let (nodes, edges, _) = build(&v, &shape(None, ""), &none);
        assert_eq!(labels(&nodes), ["A", "B", "C", "D", "Lonely", "img.png"]);
        assert_eq!(edges.len(), 5);
        let mut s = shape(None, "");
        s.orphans = false;
        s.missing = true;
        s.attachments = false;
        let (nodes, edges, _) = build(&v, &s, &none);
        assert_eq!(labels(&nodes), ["A", "B", "C", "D", "Nope"]);
        assert_eq!(edges.len(), 5);
        // local: within one link of C
        let (nodes, _, _) = build(&v, &shape(Some(("C.md", 1)), ""), &none);
        assert_eq!(labels(&nodes), ["A", "C", "D"]);
        let (nodes, _, _) = build(&v, &shape(Some(("C.md", 2)), ""), &none);
        assert_eq!(labels(&nodes), ["A", "B", "C", "D", "img.png"]);
        // a filter, and the attachment goes when its note does
        let (nodes, edges, _) = build(&v, &shape(None, "#y"), &none);
        assert_eq!(labels(&nodes), ["B", "Lonely"]);
        assert!(edges.is_empty());
        let (nodes, _, _) = build(&v, &shape(None, "#x"), &none);
        assert_eq!(labels(&nodes), ["A", "C", "img.png"]);
    }

    #[test]
    fn settles_in_one_go_but_not_under_the_pointer() {
        let note = |i: usize| Node {
            key: i.to_string(),
            label: i.to_string(),
            kind: NodeKind::Note(i),
            pos: vec2(i as f32, 0.0),
            vel: Vec2::ZERO,
            degree: 0,
            tag: None,
            attachment: false,
        };
        let mut g = GraphState {
            nodes: (0..20).map(note).collect(),
            alpha: 1.0,
            dragging: Some(0),
            ..GraphState::default()
        };
        assert!(settle(&mut g));
        assert_eq!(g.nodes[5].pos, vec2(5.0, 0.0));
        g.dragging = None;
        assert!(settle(&mut g));
        assert!(g.alpha <= MIN_ALPHA);
        assert_ne!(g.nodes[5].pos, vec2(5.0, 0.0));
        // a large one takes a few frames
        g.nodes = (0..5000).map(note).collect();
        g.alpha = 1.0;
        assert!(!settle(&mut g));
    }

    #[test]
    fn layout_settles_and_keeps_places() {
        let v = sample();
        let mut places = HashMap::new();
        let (mut nodes, edges, _) = build(&v, &shape(None, ""), &places);
        let mut alpha = 1.0;
        for _ in 0..600 {
            step(&mut nodes, &edges, alpha, None);
            alpha *= 0.985;
        }
        for n in &nodes {
            assert!(n.pos.x.is_finite() && n.pos.y.is_finite());
            assert!(n.pos.length() < 1000.0);
        }
        // linked notes end up nearer than the one with no links
        let at = |l: &str| nodes.iter().find(|n| n.label == l).unwrap().pos;
        assert!((at("A") - at("B")).length() < (at("A") - at("Lonely")).length());
        for n in &nodes {
            places.insert(n.key.clone(), n.pos);
        }
        let (again, _, _) = build(&v, &shape(None, ""), &places);
        assert_eq!(again[0].pos, nodes[0].pos);
    }

    #[test]
    fn tag_trees() {
        let metas = [
            parse("#a/b #c"),
            parse("#a"),
            parse("#a/b/c #c"),
            parse("#c"),
        ];
        let tree = tag_tree(metas.iter(), false);
        let flat: Vec<(&str, usize, usize)> = tree
            .iter()
            .map(|t| (t.tag.as_str(), t.depth, t.count))
            .collect();
        assert_eq!(
            flat,
            vec![("a", 0, 3), ("a/b", 1, 2), ("a/b/c", 2, 1), ("c", 0, 3)]
        );
        let tree = tag_tree([parse("#z"), parse("#z"), parse("#b")].iter(), true);
        assert_eq!(tree[0].tag, "z");
        let keys = property_keys(
            [
                parse("---\nStatus: a\n---\n"),
                parse("---\nstatus: b\ndue: c\n---\n"),
            ]
            .iter(),
        );
        assert_eq!(keys, vec![("due".into(), 1), ("Status".into(), 2)]);
        let mut q = String::from("#a");
        add_term(&mut q, "#b", true);
        assert_eq!(q, "#a #b");
        add_term(&mut q, "#b", true);
        assert_eq!(q, "#a #b");
        add_term(&mut q, "#c", false);
        assert_eq!(q, "#c");
    }
}
