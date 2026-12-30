//! Lists and tables for screen readers whose parts are no controls of their
//! own: the cells of a table, the items of a board. egui describes what it
//! draws as one flat level; these hang below the control they belong to, as
//! rows and cells do in a table.

use egui::accesskit::{Action, Node, NodeId, Rect as Bounds, TreeId, TreeUpdate};
use egui::{Context, Id, Rect, ViewportId};
use std::sync::Arc;

/// What hangs below a control: the parts right below it, and all of them.
#[derive(Clone)]
struct Branch {
    viewport: ViewportId,
    parent: NodeId,
    top: Vec<NodeId>,
    nodes: Arc<Vec<(NodeId, Node)>>,
}

fn branches_id() -> Id {
    Id::unique("notepadex-a11y-branches")
}

/// Hangs `nodes` below the control `parent` in the description of this
/// frame: `top` are the ones right below it, and each of the others is a
/// child of one of `nodes`.
pub fn hang(ctx: &Context, parent: Id, top: Vec<NodeId>, nodes: Vec<(NodeId, Node)>) {
    let branch = Branch {
        viewport: ctx.viewport_id(),
        parent: parent.accesskit_id(),
        top,
        nodes: Arc::new(nodes),
    };
    ctx.data_mut(|d| {
        let all = d.get_temp_mut_or_default::<Vec<Branch>>(branches_id());
        // (a frame can be drawn twice before it is shown)
        all.retain(|b| (b.viewport, b.parent) != (branch.viewport, branch.parent));
        all.push(branch);
    });
}

/// Puts what was hung in the window `viewport` into its description.
pub fn deliver(ctx: &Context, viewport: ViewportId, update: Option<&mut TreeUpdate>) {
    let mine: Vec<Branch> = ctx.data_mut(|d| {
        let all = d.get_temp_mut_or_default::<Vec<Branch>>(branches_id());
        let (mine, others) = std::mem::take(all)
            .into_iter()
            .partition(|b| b.viewport == viewport);
        *all = others;
        mine
    });
    let Some(update) = update else { return };
    for b in mine {
        let Some((_, parent)) = update.nodes.iter_mut().find(|(id, _)| *id == b.parent) else {
            continue;
        };
        for id in b.top {
            parent.push_child(id);
        }
        update
            .nodes
            .extend(Arc::try_unwrap(b.nodes).unwrap_or_else(|n| n.to_vec()));
    }
}

/// What a screen reader asks in this frame of the parts it was given.
pub fn asked(ctx: &Context) -> Vec<(NodeId, Action)> {
    ctx.input(|i| {
        let asked = i.events.iter().filter_map(|e| match e {
            egui::Event::AccessKitActionRequest(r) if r.target_tree == TreeId::ROOT => {
                Some((r.target_node, r.action))
            }
            _ => None,
        });
        asked.collect()
    })
}

/// A part's place on screen, as AccessKit has it.
pub fn bounds(r: Rect) -> Bounds {
    Bounds {
        x0: r.min.x.into(),
        y0: r.min.y.into(),
        x1: r.max.x.into(),
        y1: r.max.y.into(),
    }
}
