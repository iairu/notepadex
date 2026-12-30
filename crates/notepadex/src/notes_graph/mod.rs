//! Beyond Notepad++: View > Graph View and View > Tags, as in Obsidian.
//!
//! The graph draws every note of the workspace (crate::wiki) as a dot and
//! every link between two notes as a line, laid out by a small force
//! simulation: linked notes pull together, all notes push apart. A click
//! on a dot opens its note, a right-click has more; dragging a dot moves
//! it, dragging the background pans and the wheel zooms. After a click on
//! the background the arrow keys pan, and + and - zoom. Local mode shows
//! only the notes within a few links of the current one. The filter takes
//! the same searches as the Tags panel (`#tag`, `key:value`, see
//! [`crate::note_meta::Query`]), and so do the groups, which give the
//! notes they find a colour. The other options are in [`options`].
//!
//! The Tags panel lists the tags of the notes (front matter `tags:` and
//! `#tags` in the text, nested ones under their parent) and the keys of
//! their front matter, with how many notes have each. A click on one
//! searches for it; the search box takes any query, and the matching
//! notes are listed below it.

mod options;
mod svg;

pub use options::{
    checked, handles, palette_entries, run, Options, CMD_GRAPH, MENU, MENU_TITLE, PANEL_ENTRIES,
};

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
    /// A tag, linked to the notes that have it.
    Tag(String),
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
    /// The colour of the first group it is in.
    pub group: Option<Color32>,
    /// False until its turn comes in the timelapse.
    pub shown: bool,
}

impl Node {
    fn new(key: String, label: String, kind: NodeKind) -> Node {
        Node {
            key,
            label,
            kind,
            pos: Vec2::ZERO,
            vel: Vec2::ZERO,
            degree: 0,
            tag: None,
            attachment: false,
            group: None,
            shown: true,
        }
    }
}

/// The options of the graph that change which notes it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shape {
    generation: u64,
    local: Option<Near>,
    filter: String,
    orphans: bool,
    missing: bool,
    attachments: bool,
    tags: bool,
}

/// What the local graph shows: how far from `center` it goes and along
/// which links.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Near {
    center: PathBuf,
    depth: u8,
    incoming: bool,
    outgoing: bool,
    neighbours: bool,
}

/// The notes appearing one after another, as they were created.
struct Lapse {
    /// When each dot appears: with the how manieth note.
    born: Vec<usize>,
    /// The notes' times, in order.
    times: Vec<Option<i64>>,
    at: f32,
}

#[derive(Default)]
pub struct GraphState {
    /// What is shown and how, kept in config.xml.
    pub opts: Options,
    /// The box with the options is open.
    pub show_options: bool,
    /// Where it was drawn: the wheel scrolls it there.
    options_rect: Option<Rect>,
    pub nodes: Vec<Node>,
    pub edges: Vec<(usize, usize)>,
    shape: Option<Shape>,
    /// The groups the dots were coloured by.
    coloured: Option<Vec<options::Group>>,
    /// The forces the dots were laid out with.
    forces: Option<[f32; 4]>,
    /// The places of notes no longer shown, kept for when they are again.
    places: HashMap<String, Vec2>,
    pan: Vec2,
    zoom: f32,
    /// How much the layout still moves; 0 when it has settled.
    alpha: f32,
    dragging: Option<usize>,
    /// The key of the dot whose context menu is open.
    menu: Option<String>,
    /// The graph keeps itself fitted to the panel until it is panned,
    /// zoomed or a dot is dragged.
    auto_fit: bool,
    /// How many notes were left out (over [`MAX_NODES`]).
    pub left_out: usize,
    /// Where the panel goes back to when it is no longer large.
    docked: Option<crate::dock::Place>,
    /// The panel floats.
    large: bool,
    act: Option<Do>,
    lapse: Option<Lapse>,
    // asked for by commands, done when the panel is drawn next
    play: bool,
    save: bool,
    find_current: bool,
}

impl GraphState {
    fn lay_out_again(&mut self) {
        self.places.clear();
        self.shape = None;
        self.nodes.clear();
    }

    /// Everything but the filter and whether the graph is a local one.
    fn restore_defaults(&mut self) {
        self.opts = Options {
            local: self.opts.local,
            filter: std::mem::take(&mut self.opts.filter),
            ..Options::default()
        };
        self.auto_fit = true;
    }

    /// Where a dot is drawn in the panel's `rect`.
    pub fn place(&self, n: &Node, rect: Rect) -> Pos2 {
        rect.center() + (n.pos + self.pan) * self.zoom
    }

    fn radius(&self, n: &Node, zoom: f32) -> f32 {
        let r = 3.5 + (n.degree as f32).sqrt() * 1.6;
        (r * zoom.sqrt()).clamp(2.0, 18.0) * self.opts.dot_size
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

/// The notes within reach of `center` (it included) and how many links away
/// they are, and the links followed to them.
fn near(vault: &Vault, center: usize, how: &Near) -> (HashMap<usize, u8>, HashSet<(usize, usize)>) {
    type Link = (usize, usize);
    // the other note, and the link it is reached by
    let mut adj: HashMap<usize, Vec<(usize, Link)>> = HashMap::new();
    for &(a, b) in &vault.links {
        if how.outgoing {
            adj.entry(a).or_default().push((b, (a, b)));
        }
        if how.incoming {
            adj.entry(b).or_default().push((a, (a, b)));
        }
    }
    let mut seen = HashMap::from([(center, 0u8)]);
    let mut followed = HashSet::new();
    let mut queue = VecDeque::from([(center, 0u8)]);
    while let Some((i, d)) = queue.pop_front() {
        if d >= how.depth {
            continue;
        }
        for &(n, link) in adj.get(&i).into_iter().flatten() {
            if let std::collections::hash_map::Entry::Vacant(e) = seen.entry(n) {
                e.insert(d + 1);
                queue.push_back((n, d + 1));
            }
            if seen[&n] == d + 1 {
                followed.insert(link);
            }
        }
    }
    (seen, followed)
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
        .and_then(|how| vault.find(&how.center).map(|i| (i, how)));
    let local = center.map(|(c, how)| (near(vault, c, how), how));
    let mut keep: Vec<bool> = match (&shape.local, &local) {
        (Some(_), Some(((set, _), _))) => (0..vault.notes.len())
            .map(|i| set.contains_key(&i))
            .collect(),
        // the current document is no note of the vault: nothing is near it
        (Some(_), None) => vec![false; vault.notes.len()],
        (None, _) => vault
            .notes
            .iter()
            .map(|n| n.attachment || query.matches(&n.rel, &n.meta))
            .collect(),
    };
    let links: Vec<(usize, usize)> = match &local {
        Some(((_, followed), how)) if !how.neighbours => vault
            .links
            .iter()
            .copied()
            .filter(|l| followed.contains(l))
            .collect(),
        _ => vault.links.clone(),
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
    let linked: HashSet<usize> = links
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
        let reaches = |f: &usize| match &local {
            Some(((set, _), how)) => how.outgoing && set.get(f).is_some_and(|d| *d < how.depth),
            None => true,
        };
        vault
            .missing
            .iter()
            .filter(|(f, _)| keep[*f] && reaches(f))
            .collect()
    } else {
        Vec::new()
    };
    let mut degree = vec![0usize; vault.notes.len()];
    for &(a, b) in &links {
        if keep[a] && keep[b] {
            degree[a] += 1;
            degree[b] += 1;
        }
    }
    for (f, _) in &missing {
        degree[*f] += 1;
    }
    if shape.tags {
        for (i, n) in vault.notes.iter().enumerate() {
            degree[i] += n.meta.tags.len();
        }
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
            tag: n
                .meta
                .tags
                .first()
                .map(|t| t.split('/').next().unwrap_or(t).to_string()),
            attachment: n.attachment,
            ..Node::new(key, n.name.clone(), NodeKind::Note(i))
        });
    }
    let mut edges = Vec::new();
    for &(a, b) in &links {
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
            let kind = NodeKind::Missing {
                name: name.clone(),
                from: *f,
            };
            nodes.push(Node::new(format!("?{lower}"), name.clone(), kind));
            nodes.len() - 1
        });
        edges.push((from, at));
    }
    if shape.tags {
        let mut by_tag: HashMap<&str, usize> = HashMap::new();
        for &i in &chosen {
            for t in &vault.notes[i].meta.tags {
                let at = *by_tag.entry(t).or_insert_with(|| {
                    let name = format!("#{t}");
                    nodes.push(Node {
                        tag: Some(t.split('/').next().unwrap_or(t).to_string()),
                        ..Node::new(name.clone(), name, NodeKind::Tag(t.clone()))
                    });
                    nodes.len() - 1
                });
                edges.push((index_of[&i], at));
            }
        }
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
        step(&mut g.nodes, &g.edges, &g.opts, g.alpha, None);
        g.alpha *= 0.985;
    }
    g.alpha <= MIN_ALPHA
}

/// One step of the layout: pushes all dots apart, pulls linked ones
/// together and everything towards the middle. `pinned` stays where it
/// is (it is being dragged). Dots not shown yet do nothing.
pub fn step(
    nodes: &mut [Node],
    edges: &[(usize, usize)],
    opts: &Options,
    alpha: f32,
    pinned: Option<usize>,
) {
    let n = nodes.len();
    if n == 0 {
        return;
    }
    let mut force = vec![Vec2::ZERO; n];
    let repulsion = opts.repel * 400.0;
    // a grid: dots far apart don't push each other (many dots)
    let cutoff = (opts.distance * 6.0).clamp(LINK_LENGTH * 4.0, LINK_LENGTH * 10.0);
    if n <= 400 {
        for i in (0..n).filter(|&i| nodes[i].shown) {
            for j in (i + 1..n).filter(|&j| nodes[j].shown) {
                let d = nodes[i].pos - nodes[j].pos;
                let d2 = d.length_sq().max(1.0);
                let f = d * (repulsion / (d2 * d2.sqrt()));
                force[i] += f;
                force[j] -= f;
            }
        }
    } else {
        let cell = |p: Vec2| ((p.x / cutoff).floor() as i32, (p.y / cutoff).floor() as i32);
        let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (i, node) in nodes.iter().enumerate().filter(|(_, n)| n.shown) {
            grid.entry(cell(node.pos)).or_default().push(i);
        }
        for i in (0..n).filter(|&i| nodes[i].shown) {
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
                        let f = d * (repulsion / (d2 * d2.sqrt()));
                        force[i] += f;
                        force[j] -= f;
                    }
                }
            }
        }
    }
    for &(a, b) in edges {
        if !nodes[a].shown || !nodes[b].shown {
            continue;
        }
        let d = nodes[b].pos - nodes[a].pos;
        let len = d.length().max(0.01);
        // dots with many links pull less each, as in d3-force
        let w = 1.0 / nodes[a].degree.min(nodes[b].degree).max(1) as f32;
        let f = d / len * (len - opts.distance) * opts.pull * 0.1 * w.sqrt();
        force[a] += f;
        force[b] -= f;
    }
    for (i, node) in nodes.iter_mut().enumerate() {
        if Some(i) == pinned || !node.shown {
            node.vel = Vec2::ZERO;
            continue;
        }
        let gravity = -node.pos * (opts.centre * 0.03);
        node.vel = (node.vel + (force[i] + gravity) * alpha) * 0.6;
        let speed = node.vel.length();
        if speed > 40.0 {
            node.vel *= 40.0 / speed;
        }
        node.pos += node.vel;
    }
}

/// Where the dots of a graph go when it has come to rest: for a drawing of
/// it elsewhere (crate::publish).
pub fn lay_out(keys: &[&str], edges: &[(usize, usize)]) -> Vec<Vec2> {
    let mut nodes: Vec<Node> = keys
        .iter()
        .enumerate()
        .map(|(k, key)| {
            // the golden angle
            let a = k as f32 * 2.399_963;
            let r = LINK_LENGTH * 0.6 * (k as f32 + 1.0).sqrt();
            Node {
                pos: vec2(a.cos() * r, a.sin() * r) + jitter(key) * 0.1,
                ..Node::new(key.to_string(), String::new(), NodeKind::Note(k))
            }
        })
        .collect();
    for &(a, b) in edges {
        nodes[a].degree += 1;
        nodes[b].degree += 1;
    }
    let opts = Options::default();
    let mut alpha = 1.0;
    while alpha > MIN_ALPHA {
        step(&mut nodes, edges, &opts, alpha, None);
        alpha *= 0.985;
    }
    nodes.into_iter().map(|n| n.pos).collect()
}

/// The hue of a tag, in degrees.
pub fn tag_hue(tag: &str) -> u64 {
    hash(tag) % 360
}

/// The colour of a tag: a hue from its name.
fn tag_colour(tag: &str, dark: bool) -> Color32 {
    if crate::roles::high() {
        let lanes = &crate::roles::roles_on(dark).lanes;
        return lanes[(hash(tag) % lanes.len() as u64) as usize];
    }
    let hue = tag_hue(tag) as f32 / 360.0;
    let (s, v) = if dark { (0.55, 0.9) } else { (0.65, 0.75) };
    egui::ecolor::Hsva::new(hue, s, v, 1.0).into()
}

/// The colours of the graph.
struct Look {
    back: Color32,
    edge: Color32,
    accent: Color32,
    text: Color32,
    label: Color32,
    attachment: Color32,
    dark: bool,
    /// The key of the current note's dot.
    current: Option<String>,
}

impl Look {
    fn of(t: &crate::theme::Theme, current: Option<&PathBuf>) -> Look {
        Look {
            back: t.ctrl_bg,
            // (lines as the theme draws them can hardly be seen here)
            edge: t.ctrl_bg.lerp_to_gamma(t.dim_text, 0.45),
            accent: t.accent,
            text: t.text,
            label: t.dim_text,
            attachment: t.disabled_text,
            dark: t.is_dark(),
            current: current.map(|p| p.to_string_lossy().into_owned()),
        }
    }

    fn is_current(&self, n: &Node) -> bool {
        self.current.as_ref() == Some(&n.key)
    }

    /// The colour of a dot: a note not created yet has only an outline.
    fn fill(&self, n: &Node, opts: &Options) -> Color32 {
        if self.is_current(n) {
            return self.accent;
        }
        if let Some(c) = n.group {
            return c;
        }
        match (&n.kind, &n.tag) {
            (NodeKind::Missing { .. }, _) => self.label,
            _ if n.attachment => self.attachment,
            (_, Some(tag)) if opts.tag_colours => tag_colour(tag, self.dark),
            _ => self.label,
        }
    }
}

/// The head of an arrow from `a` to a dot at `b` of radius `r`; none when
/// they are too close for one.
fn arrow(a: Pos2, b: Pos2, r: f32, width: f32) -> Option<[Pos2; 3]> {
    let d = b - a;
    let len = d.length();
    let size = 5.0 + width * 1.5;
    if len < r + size + 2.0 {
        return None;
    }
    let u = d / len;
    let tip = b - u * (r + 1.0);
    let side = vec2(-u.y, u.x) * (size * 0.45);
    let base = tip - u * size;
    Some([tip, base + side, base - side])
}

/// Gives each dot the colour of the first group it is in.
fn colour_groups(g: &mut GraphState, vault: &Vault) {
    if g.coloured.as_ref() == Some(&g.opts.groups) {
        return;
    }
    let groups: Vec<(Query, Color32)> = g
        .opts
        .groups
        .iter()
        .map(|x| {
            let [r, green, b] = x.colour;
            (Query::parse(&x.query), Color32::from_rgb(r, green, b))
        })
        .filter(|(q, _)| !q.is_empty())
        .collect();
    let find = |rel: &str, meta: &NoteMeta| {
        let mut all = groups.iter();
        all.find(|(q, _)| q.matches(rel, meta)).map(|(_, c)| *c)
    };
    for n in &mut g.nodes {
        n.group = match &n.kind {
            NodeKind::Note(v) => find(&vault.notes[*v].rel, &vault.notes[*v].meta),
            NodeKind::Missing { name, .. } => find(name, &NoteMeta::default()),
            NodeKind::Tag(t) => {
                let meta = NoteMeta {
                    tags: vec![t.clone()],
                    ..Default::default()
                };
                find(&n.label, &meta)
            }
        };
    }
    g.coloured = Some(g.opts.groups.clone());
}

// ----- the timelapse -----------------------------------------------------------

/// Hides every dot, to show them again in the order the notes were created.
fn start_lapse(g: &mut GraphState, vault: &Vault) {
    let time = |v: usize| vault.notes[v].stat.created.or(vault.notes[v].stat.modified);
    let mut notes: Vec<(usize, Option<i64>)> = Vec::new();
    for (i, n) in g.nodes.iter().enumerate() {
        match n.kind {
            NodeKind::Note(v) if !n.attachment => notes.push((i, time(v))),
            _ => {}
        }
    }
    if notes.is_empty() {
        return;
    }
    // (a note never saved has no time: it is the newest)
    notes.sort_by_key(|(_, t)| t.unwrap_or(i64::MAX));
    let mut born = vec![usize::MAX; g.nodes.len()];
    for (k, (i, _)) in notes.iter().enumerate() {
        born[*i] = k + 1;
    }
    // the others come with the first note linked to them
    let first = born.clone();
    for &(a, b) in &g.edges {
        for (x, y) in [(a, b), (b, a)] {
            if first[y] == usize::MAX {
                born[y] = born[y].min(first[x]);
            }
        }
    }
    let last = notes.len();
    for b in &mut born {
        *b = (*b).min(last);
    }
    for n in &mut g.nodes {
        n.shown = false;
    }
    g.lapse = Some(Lapse {
        born,
        times: notes.into_iter().map(|(_, t)| t).collect(),
        at: 0.0,
    });
    g.auto_fit = true;
}

/// Goes on with the timelapse by `dt` seconds.
fn advance_lapse(g: &mut GraphState, dt: f32) {
    let Some(mut lapse) = g.lapse.take() else {
        return;
    };
    let total = lapse.times.len() as f32;
    let seconds = (total * 0.15).clamp(3.0, 20.0);
    lapse.at = (lapse.at + dt * total / seconds).min(total);
    let mut fresh: Vec<usize> = Vec::new();
    for (i, n) in g.nodes.iter_mut().enumerate() {
        if !n.shown && lapse.born[i] as f32 <= lapse.at {
            n.shown = true;
            n.vel = Vec2::ZERO;
            fresh.push(i);
        }
    }
    if !fresh.is_empty() {
        // next to a dot it is linked to
        let new: HashSet<usize> = fresh.iter().copied().collect();
        let mut beside: HashMap<usize, Vec2> = HashMap::new();
        for &(a, b) in &g.edges {
            for (x, y) in [(a, b), (b, a)] {
                if new.contains(&y) && g.nodes[x].shown && !new.contains(&x) {
                    beside.insert(y, g.nodes[x].pos);
                }
            }
        }
        for i in fresh {
            if let Some(at) = beside.get(&i) {
                g.nodes[i].pos = *at + jitter(&g.nodes[i].key);
            }
        }
        g.alpha = g.alpha.max(0.4);
    }
    if lapse.at < total {
        g.lapse = Some(lapse);
    } else {
        g.alpha = g.alpha.max(0.5);
    }
}

// ----- the graph panel ---------------------------------------------------------

/// Makes the graph again when the notes or the options changed.
fn refresh(app: &mut App, vault: &Arc<Vault>) {
    let current = app.tab().doc.path.clone();
    let g = &mut app.wiki.graph;
    let o = &g.opts;
    let shape = Shape {
        generation: vault.generation,
        local: o.local.then(|| Near {
            center: current.unwrap_or_default(),
            depth: o.depth.max(1),
            incoming: o.incoming,
            outgoing: o.outgoing,
            neighbours: o.neighbours,
        }),
        filter: o.filter.trim().to_string(),
        orphans: o.orphans,
        missing: o.missing,
        attachments: o.attachments,
        tags: o.tags,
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
    g.lapse = None;
    g.coloured = None;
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

/// Zoom and pan that show every dot in `rect`; `part` of the way there.
fn fit(g: &mut GraphState, rect: Rect, part: f32) {
    let mut min = vec2(f32::MAX, f32::MAX);
    let mut max = vec2(f32::MIN, f32::MIN);
    for n in g.nodes.iter().filter(|n| n.shown) {
        min = min.min(n.pos);
        max = max.max(n.pos);
    }
    if min.x > max.x {
        g.pan = Vec2::ZERO;
        g.zoom = 1.0;
        return;
    }
    // room around the dots for their labels
    let room = rect.shrink2(vec2((rect.width() * 0.12).min(50.0), 24.0));
    let size = (max - min).max(vec2(LINK_LENGTH, LINK_LENGTH));
    let zoom = (room.width().max(20.0) / size.x)
        .min(room.height().max(20.0) / size.y)
        .clamp(0.05, 2.0);
    let pan = -(min + max) / 2.0;
    g.zoom = egui::lerp(g.zoom..=zoom, part);
    g.pan += (pan - g.pan) * part;
}

/// Zooms by `factor` about the place `at` (from the panel's middle).
fn zoom_about(g: &mut GraphState, factor: f32, at: Vec2) {
    let world = at / g.zoom - g.pan;
    g.zoom = (g.zoom * factor).clamp(0.05, 6.0);
    g.pan = at / g.zoom - world;
    g.auto_fit = false;
}

/// How well names can be read at a zoom, 0 to 1: they fade in while
/// zooming in, sooner when there are few.
fn label_alpha(o: &Options, zoom: f32, count: usize) -> f32 {
    if o.labels {
        return 1.0;
    }
    let (from, to) = if count <= 30 { (0.4, 0.7) } else { (0.9, 1.4) };
    ((zoom * o.fade.exp2() - from) / (to - from)).clamp(0.0, 1.0)
}

/// A name as it is drawn: not longer than a line of the panel.
fn short(name: &str) -> std::borrow::Cow<'_, str> {
    const MOST: usize = 36;
    match name.char_indices().nth(MOST) {
        Some((at, _)) => format!("{}…", &name[..at]).into(),
        None => name.into(),
    }
}

/// What a click or an entry of a context menu does, once the panels are
/// drawn ([`frame`]).
enum Do {
    Open(PathBuf),
    Local(PathBuf),
    /// The note `name`, for the note at `from` that links to it.
    Create {
        from: PathBuf,
        name: String,
    },
    Tag(String),
    Reveal(PathBuf),
    Play,
    Enlarge,
}

/// The context menu of a dot, or of the background.
fn context_menu(g: &mut GraphState, vault: &Vault, ui: &mut Ui) -> Option<Do> {
    ui.set_min_width(180.0);
    let mut out = None;
    let node = g
        .menu
        .as_ref()
        .and_then(|k| g.nodes.iter().find(|n| n.key == *k))
        .map(|n| (n.kind.clone(), n.attachment));
    let mut close = true;
    match node {
        Some((NodeKind::Note(v), attachment)) => {
            let note = &vault.notes[v];
            let path = note.path.clone();
            if ui.button("Open").clicked() {
                out = Some(Do::Open(path));
            } else if !attachment && ui.button("Local Graph of This Note").clicked() {
                out = Some(Do::Local(path));
            } else if ui.button("Copy Link").clicked() {
                ui.copy_text(format!("[[{}]]", note.name));
            } else if ui.button("Copy Full Path").clicked() {
                ui.copy_text(path.display().to_string());
            } else if !crate::platform::IS_WEB && ui.button("Open Containing Folder").clicked() {
                out = Some(Do::Reveal(path));
            } else {
                close = false;
            }
        }
        Some((NodeKind::Missing { name, from }, _)) => {
            if ui.button("Create Note").clicked() {
                let from = vault.notes[from].path.clone();
                out = Some(Do::Create { from, name });
            } else if ui.button("Copy Link").clicked() {
                ui.copy_text(format!("[[{name}]]"));
            } else {
                close = false;
            }
        }
        Some((NodeKind::Tag(tag), _)) => {
            if ui.button("Search in Tags Panel").clicked() {
                out = Some(Do::Tag(tag));
            } else if ui.button("Show Only Its Notes").clicked() {
                g.opts.filter = format!("#{tag}");
            } else if ui.button("New Group for This Tag").clicked() {
                g.opts.add_group(format!("#{tag}"));
                g.show_options = true;
            } else {
                close = false;
            }
        }
        None => {
            if ui.button("Fit Graph to View").clicked() {
                g.auto_fit = true;
            } else if ui.button("Center on Current Note").clicked() {
                g.find_current = true;
            } else if ui.button("Lay Out Graph Again").clicked() {
                g.lay_out_again();
            } else if ui.button("Play Timelapse").clicked() {
                out = Some(Do::Play);
            } else if ui.button("Save Graph as SVG...").clicked() {
                g.save = true;
            } else {
                close = false;
            }
        }
    }
    if close {
        ui.close();
    }
    out
}

/// The bar over the graph: the filter, local, the options and the size.
fn bar(g: &mut GraphState, ui: &mut Ui) -> Option<Do> {
    let filter = |g: &mut GraphState, ui: &mut Ui, w: f32| {
        ui.add(
            egui::TextEdit::singleline(&mut g.opts.filter)
                .hint_text("Filter: #tag key:value")
                .desired_width(w.max(40.0)),
        )
        .on_hover_text(QUERY_HELP);
    };
    let narrow = ui.available_width() < 320.0;
    let large = g.large;
    let mut out = None;
    ui.add_space(3.0);
    if narrow {
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            let w = ui.available_width() - 12.0;
            filter(g, ui, w);
        });
    }
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        if !narrow {
            let w = ui.available_width() - 170.0;
            filter(g, ui, w);
        }
        ui.toggle_value(&mut g.opts.local, "Local")
            .on_hover_text("Only the notes near the current one");
        ui.toggle_value(&mut g.show_options, "Options")
            .on_hover_text("Filters, groups, display and forces");
        let tip = if large {
            "Put the graph back in its dock"
        } else {
            "Large graph"
        };
        let (r, resp) = ui.allocate_exact_size(vec2(22.0, 20.0), Sense::click());
        crate::a11y::button(&resp, tip);
        let v = ui.style().interact(&resp);
        if resp.hovered() {
            ui.painter().rect_filled(r, 3.0, v.bg_fill);
        }
        // two corners, pointing apart or together
        let line = Stroke::new(1.3, v.fg_stroke.color);
        for d in [vec2(1.0, -1.0), vec2(-1.0, 1.0)] {
            let (tip, end) = if large { (1.5, 5.5) } else { (5.5, 1.5) };
            let (tip, end) = (r.center() + d * tip, r.center() + d * end);
            let arm = (end - tip) * 0.9;
            ui.painter().line_segment([tip, end], line);
            ui.painter()
                .line_segment([tip, tip + vec2(arm.x, 0.0)], line);
            ui.painter()
                .line_segment([tip, tip + vec2(0.0, arm.y)], line);
        }
        if resp.on_hover_text(tip).clicked() {
            out = Some(Do::Enlarge);
        }
    });
    out
}

/// The options, in a box over the graph's upper right corner.
fn options_box(app: &mut App, ui: &mut Ui, rect: Rect) -> Option<Do> {
    let g = &mut app.wiki.graph;
    g.options_rect = None;
    if !g.show_options {
        return None;
    }
    let w = 220.0f32.min(rect.width() - 12.0);
    let place = Rect::from_min_max(
        pos2(rect.right() - w - 6.0, rect.top() + 6.0),
        rect.right_bottom() - vec2(6.0, 6.0),
    );
    let mut ask = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
        let frame = egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_width(w - 14.0);
            egui::ScrollArea::vertical()
                .id_salt("graph options")
                .auto_shrink([false, true])
                .max_height((place.height() - 16.0).max(20.0))
                .show(ui, |ui| {
                    // (the scroll bar floats over the right edge)
                    ui.set_width(w - 26.0);
                    ask = options::options_ui(&mut g.opts, ui);
                });
        });
        g.options_rect = Some(frame.response.rect);
    });
    match ask? {
        options::Ask::Play => Some(Do::Play),
        options::Ask::Defaults => {
            g.restore_defaults();
            None
        }
    }
}

/// View > Graph View.
pub fn graph_ui(app: &mut App, ui: &mut Ui) {
    let vault = crate::wiki::vault(app);
    if app.tabs.is_empty() {
        return;
    }
    refresh(app, &vault);
    let t = app.theme;
    let look = Look::of(&t, app.tab().doc.path.as_ref());
    let small = FontId::proportional(11.5);

    let mut act = bar(&mut app.wiki.graph, ui);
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
        if g.zoom <= 0.0 {
            g.zoom = 1.0;
        }
        colour_groups(g, &vault);
        let forces = g.opts.forces();
        if g.forces.replace(forces).is_some_and(|f| f != forces) {
            g.alpha = g.alpha.max(0.5);
        }
        if std::mem::take(&mut g.play) {
            start_lapse(g, &vault);
        }
        if g.lapse.is_some() {
            advance_lapse(g, ui.input(|i| i.stable_dt).min(0.1));
            ui.ctx().request_repaint();
        }
        if crate::motion::off() {
            if !settle(g) {
                // a large graph: still at it, and nothing to see yet
                ui.ctx().request_repaint();
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    crate::native_lang::ui("Laying out..."),
                    FontId::proportional(12.0),
                    t.text,
                );
                return;
            }
        } else if g.alpha > MIN_ALPHA {
            // a large graph takes several steps a frame to settle as fast
            let steps = if g.nodes.len() < 300 { 2 } else { 1 };
            for _ in 0..steps {
                step(&mut g.nodes, &g.edges, &g.opts, g.alpha, g.dragging);
                g.alpha *= if g.dragging.is_some() { 1.0 } else { 0.985 };
            }
            ui.ctx().request_repaint();
        }
        if std::mem::take(&mut g.find_current) {
            if let Some(n) = g.nodes.iter().find(|n| look.is_current(n)) {
                g.pan = -n.pos;
                g.zoom = g.zoom.max(1.2);
                g.auto_fit = false;
            }
        }
        if g.auto_fit {
            // the view follows a growing graph rather than jumping
            let part = if g.lapse.is_some() { 0.12 } else { 1.0 };
            // beside the options when there is room
            let mut room = rect;
            if let Some(o) = g.options_rect.filter(|_| rect.width() > 700.0) {
                room.max.x = room.max.x.min(o.left());
            }
            fit(g, room, part);
            g.pan += (room.center() - rect.center()) * (part / g.zoom);
        }
    }
    let resp = ui.allocate_rect(rect, Sense::click_and_drag());
    crate::a11y::rename(&resp, GRAPH_TITLE);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, look.back);
    let g = &mut app.wiki.graph;
    let centre = rect.center().to_vec2();

    // zoom about the pointer
    if let Some(p) = resp.hover_pos() {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
        let factor = pinch * (scroll * 0.0015).exp();
        let over_options = g.options_rect.is_some_and(|r| r.contains(p));
        if (factor - 1.0).abs() > 1e-4 && !over_options {
            zoom_about(g, factor, p.to_vec2() - centre);
        }
    }
    // the keyboard, once the background was clicked
    if resp.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                resp.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            )
        });
        let (go, zoom) = ui.input(|i| {
            let n = |k: egui::Key| i.num_presses(k) as f32;
            use egui::Key::*;
            let far = if i.modifiers.shift { 160.0 } else { 40.0 };
            let go = vec2(n(ArrowLeft) - n(ArrowRight), n(ArrowUp) - n(ArrowDown));
            (go * far, n(Plus) + n(Equals) - n(Minus))
        });
        if go != Vec2::ZERO {
            g.pan += go / g.zoom;
            g.auto_fit = false;
        }
        if zoom != 0.0 {
            zoom_about(g, 1.2f32.powf(zoom), Vec2::ZERO);
        }
    }
    let pointer = resp.hover_pos().or(resp.interact_pointer_pos());
    let hovered = pointer.and_then(|p| {
        g.nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.shown)
            .map(|(i, n)| (i, g.place(n, rect).distance(p) - g.radius(n, g.zoom)))
            .filter(|(_, d)| *d < 4.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    });
    let primary = egui::PointerButton::Primary;
    if resp.drag_started_by(primary) {
        // the dot under the pointer when the button went down
        g.dragging = hovered;
        g.auto_fit = false;
    }
    if resp.dragged_by(primary) {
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
        match hovered.map(|i| &g.nodes[i].kind) {
            Some(NodeKind::Note(v)) => act = Some(Do::Open(vault.notes[*v].path.clone())),
            Some(NodeKind::Missing { name, from }) => {
                act = Some(Do::Create {
                    from: vault.notes[*from].path.clone(),
                    name: name.clone(),
                })
            }
            Some(NodeKind::Tag(tag)) => act = Some(Do::Tag(tag.clone())),
            None => resp.request_focus(),
        }
    }
    if resp.secondary_clicked() {
        g.menu = hovered.map(|i| g.nodes[i].key.clone());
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
    let width = g.opts.line_width;
    let mut links = 0;
    for &(a, b) in &g.edges {
        let (from, to) = (&g.nodes[a], &g.nodes[b]);
        if !from.shown || !to.shown {
            continue;
        }
        links += 1;
        let (pa, pb) = (g.place(from, rect), g.place(to, rect));
        if !rect.intersects(Rect::from_two_pos(pa, pb).expand(1.0)) {
            continue;
        }
        let lit = focus.is_some_and(|f| a == f || b == f);
        let colour = if lit {
            look.accent
        } else if focus.is_some() {
            look.edge.gamma_multiply(0.4)
        } else {
            look.edge
        };
        let stroke = Stroke::new(if lit { width * 1.6 } else { width }, colour);
        painter.line_segment([pa, pb], stroke);
        // (in a graph drawn small, arrows would hide the links)
        if g.opts.arrows && (g.zoom > 0.35 || lit) {
            if let Some(head) = arrow(pa, pb, g.radius(to, g.zoom), width) {
                painter.add(egui::Shape::convex_polygon(
                    head.to_vec(),
                    colour,
                    Stroke::NONE,
                ));
            }
        }
    }
    let shown = g.nodes.iter().filter(|n| n.shown).count();
    let names = label_alpha(&g.opts, g.zoom, shown);
    let mut labels = Vec::new();
    for (i, n) in g.nodes.iter().enumerate().filter(|(_, n)| n.shown) {
        let p = g.place(n, rect);
        let r = g.radius(n, g.zoom);
        if !rect.expand(r + 110.0).contains(p) {
            continue;
        }
        let is_current = look.is_current(n);
        let faded = focus.is_some() && !near.contains(&i);
        let mut fill = look.fill(n, &g.opts);
        if faded {
            fill = fill.gamma_multiply(0.35);
        }
        match n.kind {
            NodeKind::Missing { .. } => {
                // (the links end at its rim)
                painter.circle(p, r, look.back, Stroke::new(1.0, fill));
            }
            _ => {
                painter.circle_filled(p, r, fill);
            }
        }
        if focus == Some(i) || is_current {
            painter.circle_stroke(p, r + 2.0, Stroke::new(1.5, look.text));
        }
        let certain = near.contains(&i) || is_current;
        let alpha = if certain { 1.0 } else { names };
        if alpha > 0.02 {
            let colour = if faded {
                look.label.gamma_multiply(0.5)
            } else if focus == Some(i) || is_current {
                look.text
            } else {
                look.label
            };
            let below = p + vec2(0.0, r + 2.0);
            // those that matter most take their place first
            let rank = (
                focus != Some(i),
                !is_current,
                !certain,
                usize::MAX - n.degree,
            );
            labels.push((rank, i, below, colour.gamma_multiply(alpha)));
        }
    }
    labels.sort_by_key(|l| (l.0, l.1));
    let mut taken: Vec<Rect> = Vec::new();
    for (_, i, below, colour) in labels {
        let name = short(&g.nodes[i].label).into_owned();
        let galley = painter.layout_no_wrap(name, small.clone(), colour);
        let place = Align2::CENTER_TOP.anchor_size(below, galley.size());
        // names over names cannot be read; zooming in makes room for them
        if !g.opts.labels {
            let core = place.shrink2(vec2(1.0, 2.0));
            if taken.iter().any(|t| t.intersects(core)) {
                continue;
            }
            taken.push(core);
        }
        painter.galley(place.min, galley, colour);
    }
    if g.nodes.is_empty() {
        let text = if g.opts.local && look.current.is_none() {
            "Save this document to see the notes near it."
        } else if g.opts.local {
            "This document links to no notes, and none link to it."
        } else if !g.opts.filter.trim().is_empty() {
            "No notes match the filter."
        } else if app.panels.folders.is_empty() && crate::platform::has_folders() {
            "Open a folder as workspace to see the links between its notes."
        } else {
            "No notes yet."
        };
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            crate::native_lang::ui(text),
            small.clone(),
            t.dim_text,
        );
    }
    if let Some(i) = hovered.filter(|_| !resp.context_menu_opened()) {
        let tip = tip(g, &vault, i);
        resp.clone().on_hover_text_at_pointer(tip);
    }
    // the status line
    let mut status = match &g.lapse {
        Some(l) => {
            let k = (l.at as usize).clamp(1, l.times.len()) - 1;
            match l.times[k] {
                Some(t) => crate::edit_ops::format_date_time("yyyy-MM-dd", t) + ": ",
                None => String::new(),
            }
        }
        None => String::new(),
    };
    let count = |f: &dyn Fn(&Node) -> bool| g.nodes.iter().filter(|n| n.shown && f(n)).count();
    let tags = count(&|n| matches!(n.kind, NodeKind::Tag(_)));
    status.push_str(&crate::said!("{} notes, ", shown - tags));
    if tags > 0 {
        status.push_str(&crate::said!("{tags} tags, "));
    }
    status.push_str(&crate::said!("{links} links"));
    if g.left_out > 0 {
        status.push_str(&crate::said!(" ({} least linked left out)", g.left_out));
    }
    ui.painter().text(
        pos2(rect.left() + 6.0, rect.bottom() + 3.0),
        Align2::LEFT_TOP,
        status,
        small,
        t.dim_text,
    );
    resp.context_menu(|ui| {
        if let Some(d) = context_menu(g, &vault, ui) {
            act = Some(d);
        }
    });
    if let Some(d) = options_box(app, ui, rect) {
        act = Some(d);
    }

    let ctx = ui.ctx().clone();
    // once the notes are read and have found their places
    let g = &mut app.wiki.graph;
    if g.save && g.alpha < 0.1 && g.lapse.is_none() {
        if !g.nodes.is_empty() {
            g.save = false;
            svg::save(app, &ctx, &look);
        } else if !crate::wiki::reading(app) {
            app.wiki.graph.save = false;
            app.notify(&ctx, "There are no notes in the graph to save");
        }
    }
    if act.is_some() {
        app.wiki.graph.act = act;
        ctx.request_repaint();
    }
}

/// What the tooltip of dot `i` says.
fn tip(g: &GraphState, vault: &Vault, i: usize) -> String {
    let count = |f: &dyn Fn(&(usize, usize)) -> bool| g.edges.iter().filter(|e| f(e)).count();
    match &g.nodes[i].kind {
        NodeKind::Note(v) => {
            let note = &vault.notes[*v];
            let to = count(&|e| e.1 == i);
            let from = count(&|e| e.0 == i && !matches!(g.nodes[e.1].kind, NodeKind::Tag(_)));
            let mut s = format!("{}\nLinks to it: {to}, from it: {from}", note.rel);
            if !note.meta.tags.is_empty() {
                s.push('\n');
                s.push_str(&tags_line(&note.meta));
            }
            s
        }
        NodeKind::Missing { name, .. } => {
            format!("{name}\nNo such note yet: click to create it")
        }
        NodeKind::Tag(t) => format!("#{t}\nNotes shown with it: {}", count(&|e| e.1 == i)),
    }
}

/// Once a frame, outside of the panels: does what was clicked in the graph
/// (a panel being drawn cannot move or show others).
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let place = app.panels.place(crate::panels::Panel::Graph);
    app.wiki.graph.large = place == crate::dock::Place::Float;
    let Some(what) = app.wiki.graph.act.take() else {
        return;
    };
    match what {
        Do::Open(path) => {
            crate::wiki::open(app, &path);
        }
        Do::Local(path) => {
            crate::wiki::open(app, &path);
            app.wiki.graph.opts.local = true;
        }
        Do::Create { from, name } => {
            let ctx = ctx.clone();
            crate::wiki::open_then(app, &from, move |app| {
                crate::wiki::follow(app, &ctx, &name, None);
            });
        }
        Do::Tag(tag) => {
            app.wiki.tags.query = format!("#{tag}");
            app.panels.show(crate::panels::Panel::Tags);
        }
        Do::Reveal(path) => {
            if let Err(e) = crate::platform::reveal_in_file_manager(&path) {
                app.notify(ctx, format!("Cannot open the folder: {e}"));
            }
        }
        Do::Play => options::play(app, ctx),
        Do::Enlarge => options::enlarge(app, ctx),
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
                        ui.label(egui::RichText::new(crate::said!("Notes ({})", hits.len())).strong());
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
                                egui::RichText::new(crate::said!("… and {} more", hits.len() - MAX_LISTED))
                                    .color(t.dim_text)
                                    .font(small.clone()),
                            );
                        }
                        ui.add_space(8.0);
                        ui.separator();
                    }
                    let tags = tag_tree(notes.iter().map(|n| &*n.meta), s.by_count);
                    ui.label(egui::RichText::new(crate::said!("Tags ({})", tags.len())).strong());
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
                                "{term}: {} notes. Click to search, {} to add to the search.",
                                tc.count,
                                crate::shortcuts::shown("Ctrl+click")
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
                            egui::RichText::new(crate::said!("Properties ({})", keys.len())).strong(),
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
                                    "{term}: {c} notes. Click to search, {} to add to the search.",
                                    crate::shortcuts::shown("Ctrl+click")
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
        app.wiki.graph.opts.filter = app.wiki.tags.query.clone();
        app.wiki.graph.opts.local = false;
        app.panels.show(crate::panels::Panel::Graph);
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
            local: local.map(|(p, depth)| Near {
                center: PathBuf::from(format!("/w/{p}")),
                depth,
                incoming: true,
                outgoing: true,
                neighbours: true,
            }),
            filter: filter.into(),
            orphans: true,
            missing: false,
            attachments: true,
            tags: false,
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
    fn local_graphs_go_one_way() {
        let v = sample();
        let none = HashMap::new();
        let show = |f: &dyn Fn(&mut Near)| {
            let mut s = shape(Some(("A.md", 1)), "");
            s.attachments = false;
            s.missing = true;
            f(s.local.as_mut().unwrap());
            let (nodes, edges, _) = build(&v, &s, &none);
            (labels(&nodes).join(" "), edges.len())
        };
        // A and B link to each other
        assert_eq!(show(&|_| ()), ("A B C Nope".into(), 4));
        assert_eq!(show(&|n| n.outgoing = false), ("A B".into(), 2));
        assert_eq!(show(&|n| n.incoming = false), ("A B C Nope".into(), 4));
        // D's only link leads to it
        let mut s = shape(Some(("D.md", 5)), "");
        s.local.as_mut().unwrap().incoming = false;
        assert_eq!(build(&v, &s, &none).0.len(), 1);
        // the links among the neighbours
        let v = vault(&[
            ("Hub.md", "[[X]] [[Y]]"),
            ("X.md", "[y](Y.md)"),
            ("Y.md", ""),
        ]);
        let mut s = shape(Some(("Hub.md", 1)), "");
        assert_eq!(build(&v, &s, &none).1.len(), 3);
        s.local.as_mut().unwrap().neighbours = false;
        let (nodes, edges, _) = build(&v, &s, &none);
        assert_eq!((nodes.len(), edges.len()), (3, 2));
    }

    #[test]
    fn tags_are_dots() {
        let v = sample();
        let mut s = shape(None, "");
        s.tags = true;
        s.orphans = false;
        s.attachments = false;
        let (nodes, edges, _) = build(&v, &s, &HashMap::new());
        // (a tag links a note that has no other links)
        assert_eq!(
            labels(&nodes),
            ["#x", "#x/sub", "#y", "A", "B", "C", "D", "Lonely"]
        );
        assert_eq!(edges.len(), 4 + 4);
        let y = nodes.iter().find(|n| n.label == "#y").unwrap();
        assert_eq!((y.degree, &y.kind), (2, &NodeKind::Tag("y".into())));
    }

    #[test]
    fn groups_colour_what_they_find() {
        let v = sample();
        let mut s = shape(None, "");
        s.tags = true;
        s.missing = true;
        let (nodes, edges, _) = build(&v, &s, &HashMap::new());
        let mut g = GraphState {
            nodes,
            edges,
            ..Default::default()
        };
        for q in ["#x", "path:b.md", "", "nope"] {
            g.opts.add_group(q.into());
        }
        colour_groups(&mut g, &v);
        let of = |label: &str| {
            let c = g.nodes.iter().find(|n| n.label == label).unwrap().group;
            c.map(|c| {
                let at = |x: &options::Group| x.colour == [c.r(), c.g(), c.b()];
                g.opts.groups.iter().position(at).unwrap()
            })
        };
        assert_eq!(of("A"), Some(0));
        assert_eq!(of("C"), Some(0));
        assert_eq!(of("#x/sub"), Some(0));
        assert_eq!(of("B"), Some(1));
        assert_eq!(of("Nope"), Some(3));
        // an empty group finds nothing
        assert_eq!(of("D"), None);
    }

    #[test]
    fn notes_appear_as_they_were_created() {
        let mut v = sample();
        for (n, t) in v.notes.iter_mut().zip([30, 10, 20, 40]) {
            n.stat.created = Some(t);
        }
        let mut s = shape(None, "");
        s.missing = true;
        let (nodes, edges, _) = build(&v, &s, &HashMap::new());
        let mut g = GraphState {
            nodes,
            edges,
            ..Default::default()
        };
        start_lapse(&mut g, &v);
        let shown = |g: &GraphState| {
            let on: Vec<Node> = g.nodes.iter().filter(|n| n.shown).cloned().collect();
            labels(&on).join(" ")
        };
        assert_eq!(shown(&g), "");
        let mut seen = Vec::new();
        for _ in 0..1000 {
            if g.lapse.is_none() {
                break;
            }
            advance_lapse(&mut g, 0.05);
            if seen.last() != Some(&shown(&g)) {
                seen.push(shown(&g));
            }
        }
        // the picture and the note to come arrive with A, which links to
        // them; a note without a time comes last
        assert_eq!(
            seen,
            [
                "",
                "B",
                "B C",
                "A B C Nope img.png",
                "A B C D Nope img.png",
                "A B C D Lonely Nope img.png"
            ]
        );
        assert!(g.lapse.is_none());
    }

    #[test]
    fn saves_a_drawing() {
        let v = vault(&[("A.md", "[[B & <C>]]"), ("Z.md", "[[A]]")]);
        let mut s = shape(None, "");
        s.missing = true;
        let (nodes, edges, _) = build(&v, &s, &HashMap::new());
        let mut g = GraphState {
            nodes,
            edges,
            ..Default::default()
        };
        let look = Look::of(&crate::theme::Theme::new(crate::theme::Mode::Light), None);
        g.opts.arrows = true;
        while !settle(&mut g) {}
        g.alpha = 1.0;
        settle(&mut g);
        let s = svg::draw(&g, &look);
        assert_eq!(s.matches("<circle").count(), 3);
        assert_eq!(s.matches("<line").count(), 2);
        assert_eq!(s.matches("<polygon").count(), 2);
        assert!(s.contains(">B &amp; &lt;C&gt;</text>"));
        assert!(!s.contains("NaN") && !s.contains("inf"));
    }

    #[test]
    fn settles_in_one_go_but_not_under_the_pointer() {
        let note = |i: usize| Node {
            pos: vec2(i as f32, 0.0),
            ..Node::new(i.to_string(), i.to_string(), NodeKind::Note(i))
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
            step(&mut nodes, &edges, &Options::default(), alpha, None);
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
