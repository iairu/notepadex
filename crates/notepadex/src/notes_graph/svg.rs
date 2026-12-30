//! Graph: Save Graph as SVG: the graph as it is laid out, as a drawing.

use super::{arrow, GraphState, Look, NodeKind};
use crate::app::App;
use egui::{Color32, Pos2};
use std::fmt::Write;

fn escape(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

fn hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// The drawing. Every dot has its name: a drawing can be zoomed.
pub fn draw(g: &GraphState, look: &Look) -> String {
    let shown = || g.nodes.iter().filter(|n| n.shown);
    let mut min = egui::vec2(f32::MAX, f32::MAX);
    let mut max = egui::vec2(f32::MIN, f32::MIN);
    for n in shown() {
        min = min.min(n.pos);
        max = max.max(n.pos);
    }
    if shown().next().is_none() {
        (min, max) = Default::default();
    }
    // room for the names at the edges
    min -= egui::vec2(90.0, 40.0);
    max += egui::vec2(90.0, 50.0);
    let size = max - min;
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{:.1} {:.1} {:.1} {:.1}\" width=\"{:.0}\" height=\"{:.0}\" font-family=\"system-ui, sans-serif\" font-size=\"11\">\n",
        min.x, min.y, size.x, size.y, size.x, size.y,
    );
    let _ = writeln!(
        s,
        "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"{}\"/>",
        min.x,
        min.y,
        size.x,
        size.y,
        hex(look.back)
    );
    let line = hex(look.edge);
    let width = g.opts.line_width;
    let _ = writeln!(s, "<g stroke=\"{line}\" stroke-width=\"{width}\">");
    for &(a, b) in &g.edges {
        let (a, b) = (&g.nodes[a], &g.nodes[b]);
        if a.shown && b.shown {
            let _ = writeln!(
                s,
                "<line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\"/>",
                a.pos.x, a.pos.y, b.pos.x, b.pos.y
            );
        }
    }
    s.push_str("</g>\n");
    if g.opts.arrows {
        let _ = writeln!(s, "<g fill=\"{line}\">");
        for &(a, b) in &g.edges {
            let (a, b) = (&g.nodes[a], &g.nodes[b]);
            if !a.shown || !b.shown {
                continue;
            }
            if let Some(p) = arrow(a.pos.to_pos2(), b.pos.to_pos2(), g.radius(b, 1.0), width) {
                let at = |p: Pos2| format!("{:.1},{:.1}", p.x, p.y);
                let (x, y, z) = (at(p[0]), at(p[1]), at(p[2]));
                let _ = writeln!(s, "<polygon points=\"{x} {y} {z}\"/>");
            }
        }
        s.push_str("</g>\n");
    }
    let text = hex(look.label);
    for n in shown() {
        let r = g.radius(n, 1.0);
        let (x, y) = (n.pos.x, n.pos.y);
        let c = hex(look.fill(n, &g.opts));
        let paint = match n.kind {
            NodeKind::Missing { .. } => format!("fill=\"none\" stroke=\"{c}\""),
            _ => format!("fill=\"{c}\""),
        };
        let _ = writeln!(
            s,
            "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"{r:.1}\" {paint}/>\
             <text x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"{text}\">{}</text>",
            y + r + 11.0,
            escape(&n.label)
        );
    }
    s.push_str("</svg>\n");
    s
}

pub fn save(app: &mut App, ctx: &egui::Context, look: &Look) {
    let bytes = draw(&app.wiki.graph, look).into_bytes();
    let name = "graph.svg";
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Save Graph as SVG")
            .set_file_name(name)
            .add_filter("SVG", &["svg"])
            .save_file()
        else {
            return;
        };
        match nex_core::safe_write::write(&path, &bytes) {
            Ok(()) => app.notify(ctx, crate::said!("Saved to {}", path.display())),
            Err(e) => app
                .dialogs
                .message(super::GRAPH_TITLE, format!("{}: {e}", path.display())),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        crate::platform::download(name, &bytes);
        app.notify(ctx, crate::said!("Downloaded {name}"));
    }
}
