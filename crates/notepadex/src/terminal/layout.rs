//! The split panes of a terminal tab: a tree whose leaves are terminals.

use egui::{pos2, vec2, Rect};

/// The bar between two panes.
pub const BAR: f32 = 5.0;
/// The smallest share a pane keeps of its split.
const MIN: f32 = 0.08;

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    /// A terminal, by its id.
    Pane(u64),
    Split {
        /// Side by side, else one above the other.
        beside: bool,
        /// The first one's share.
        ratio: f32,
        kids: Box<(Node, Node)>,
    },
}

/// A bar between panes: where it is, the area it splits, its direction,
/// and the way to its split (false: the first half).
#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    pub rect: Rect,
    pub area: Rect,
    pub beside: bool,
    pub path: Vec<bool>,
}

fn halves(area: Rect, beside: bool, ratio: f32) -> (Rect, Rect, Rect) {
    if beside {
        let x = (area.left() + (area.width() - BAR) * ratio).round();
        (
            Rect::from_min_max(area.min, pos2(x, area.bottom())),
            Rect::from_min_size(pos2(x, area.top()), vec2(BAR, area.height())),
            Rect::from_min_max(pos2(x + BAR, area.top()), area.max),
        )
    } else {
        let y = (area.top() + (area.height() - BAR) * ratio).round();
        (
            Rect::from_min_max(area.min, pos2(area.right(), y)),
            Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), BAR)),
            Rect::from_min_max(pos2(area.left(), y + BAR), area.max),
        )
    }
}

impl Node {
    /// The terminals, in reading order.
    pub fn panes(&self) -> Vec<u64> {
        match self {
            Node::Pane(id) => vec![*id],
            Node::Split { kids, .. } => {
                let mut v = kids.0.panes();
                v.extend(kids.1.panes());
                v
            }
        }
    }

    /// Where each terminal and each bar goes in `area`.
    pub fn place(&self, area: Rect) -> (Vec<(u64, Rect)>, Vec<Bar>) {
        fn go(n: &Node, area: Rect, path: &mut Vec<bool>, out: &mut (Vec<(u64, Rect)>, Vec<Bar>)) {
            match n {
                Node::Pane(id) => out.0.push((*id, area)),
                Node::Split {
                    beside,
                    ratio,
                    kids,
                } => {
                    let (a, bar, b) = halves(area, *beside, *ratio);
                    out.1.push(Bar {
                        rect: bar,
                        area,
                        beside: *beside,
                        path: path.clone(),
                    });
                    path.push(false);
                    go(&kids.0, a, path, out);
                    path.pop();
                    path.push(true);
                    go(&kids.1, b, path, out);
                    path.pop();
                }
            }
        }
        let mut out = Default::default();
        go(self, area, &mut Vec::new(), &mut out);
        out
    }

    /// Puts terminal `new` beside (or under) terminal `at`.
    pub fn split(&mut self, at: u64, new: u64, beside: bool) -> bool {
        match self {
            Node::Pane(id) if *id == at => {
                *self = Node::Split {
                    beside,
                    ratio: 0.5,
                    kids: Box::new((Node::Pane(at), Node::Pane(new))),
                };
                true
            }
            Node::Pane(_) => false,
            Node::Split { kids, .. } => {
                kids.0.split(at, new, beside) || kids.1.split(at, new, beside)
            }
        }
    }

    /// Without terminal `id`: its neighbour takes its place. None when
    /// nothing is left.
    pub fn without(self, id: u64) -> Option<Node> {
        match self {
            Node::Pane(p) => (p != id).then_some(Node::Pane(p)),
            Node::Split {
                beside,
                ratio,
                kids,
            } => {
                let (a, b) = *kids;
                match (a.without(id), b.without(id)) {
                    (Some(a), Some(b)) => Some(Node::Split {
                        beside,
                        ratio,
                        kids: Box::new((a, b)),
                    }),
                    (a, b) => a.or(b),
                }
            }
        }
    }

    /// Moves the bar of the split at `path`.
    pub fn set_ratio(&mut self, path: &[bool], value: f32) {
        if let Node::Split { ratio, kids, .. } = self {
            match path.split_first() {
                None => *ratio = value.clamp(MIN, 1.0 - MIN),
                Some((false, rest)) => kids.0.set_ratio(rest, value),
                Some((true, rest)) => kids.1.set_ratio(rest, value),
            }
        }
    }

    pub fn to_value(&self) -> serde_json::Value {
        match self {
            Node::Pane(id) => serde_json::json!(id),
            Node::Split {
                beside,
                ratio,
                kids,
            } => serde_json::json!({
                "beside": beside,
                "ratio": ratio,
                "a": kids.0.to_value(),
                "b": kids.1.to_value(),
            }),
        }
    }

    pub fn from_value(v: &serde_json::Value) -> Option<Node> {
        if let Some(id) = v.as_u64() {
            return Some(Node::Pane(id));
        }
        Some(Node::Split {
            beside: v["beside"].as_bool()?,
            ratio: (v["ratio"].as_f64()? as f32).clamp(MIN, 1.0 - MIN),
            kids: Box::new((Node::from_value(&v["a"])?, Node::from_value(&v["b"])?)),
        })
    }
}

/// The terminal next to `from` in the direction of an arrow key.
pub fn neighbour(places: &[(u64, Rect)], from: u64, key: egui::Key) -> Option<u64> {
    let r = places.iter().find(|p| p.0 == from)?.1;
    let c = r.center();
    places
        .iter()
        .filter(|(id, _)| *id != from)
        .filter_map(|(id, o)| {
            let overlap_y = o.top() < r.bottom() && o.bottom() > r.top();
            let overlap_x = o.left() < r.right() && o.right() > r.left();
            let far = match key {
                egui::Key::ArrowLeft if overlap_y && o.right() <= r.left() => r.left() - o.right(),
                egui::Key::ArrowRight if overlap_y && o.left() >= r.right() => o.left() - r.right(),
                egui::Key::ArrowUp if overlap_x && o.bottom() <= r.top() => r.top() - o.bottom(),
                egui::Key::ArrowDown if overlap_x && o.top() >= r.bottom() => o.top() - r.bottom(),
                _ => return None,
            };
            let aside = match key {
                egui::Key::ArrowLeft | egui::Key::ArrowRight => (o.center().y - c.y).abs(),
                _ => (o.center().x - c.x).abs(),
            };
            Some((far * 100.0 + aside, *id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_closes() {
        let mut n = Node::Pane(1);
        assert!(n.split(1, 2, true));
        assert!(n.split(2, 3, false));
        assert!(!n.split(9, 4, true));
        assert_eq!(n.panes(), [1, 2, 3]);
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(205.0, 105.0));
        let (places, bars) = n.place(area);
        assert_eq!(places[0].1.width(), 100.0);
        assert_eq!(places[1].1.height(), 50.0);
        assert_eq!(bars.len(), 2);
        assert_eq!(neighbour(&places, 1, egui::Key::ArrowRight), Some(2));
        assert_eq!(neighbour(&places, 2, egui::Key::ArrowDown), Some(3));
        assert_eq!(neighbour(&places, 3, egui::Key::ArrowLeft), Some(1));
        assert_eq!(neighbour(&places, 1, egui::Key::ArrowUp), None);
        n.set_ratio(&bars[1].path, 0.0);
        assert_eq!(Node::from_value(&n.to_value()), Some(n.clone()));
        let n = n.without(1).unwrap();
        assert_eq!(n.panes(), [2, 3]);
        assert_eq!(n.without(2).unwrap().without(3), None);
    }
}
