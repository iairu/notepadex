//! The elements of older UMLet versions (`com.umlet.element.Class`): most
//! are today's elements by another name.

use crate::draw::*;
use crate::elements::{element, Drawn};
use crate::text::Props;

pub fn draw(kind: &str, text: &str, w: f64, h: f64, look: &Look) -> Result<Drawn, String> {
    let with = |id: &str, more: &str| element(id, &format!("{more}{text}"), w, h, look);
    // (these had no separators)
    let plain = |id: &str, more: &str| {
        let text: Vec<String> = text
            .split('\n')
            .map(|l| if l == "--" { "-- ".into() } else { l.into() })
            .collect();
        element(id, &format!("{more}{}", text.join("\n")), w, h, look)
    };
    match kind {
        "Class" | "TemplateClass" => with("UMLClass", ""),
        "ActiveClass" => plain("UMLClass", "type=actclass\nvalign=center\n"),
        "Object" | "Signal" => plain("UMLObject", ""),
        "Note" => plain("UMLNote", ""),
        "Text" => plain("Text", ""),
        "Actor" => with("UMLActor", ""),
        "UseCase" => with("UMLUseCase", "valign=top\n"),
        "AlternativeUseCase" => with("UMLGeneric", "symbol=usecase\n"),
        "Package" => with("UMLPackage", ""),
        "State" => with("UMLState", "valign=top\n"),
        "StateSubDiagram" => with("UMLState", "symbol=substate\nvalign=top\n"),
        "SendSignal" => plain("UMLState", "type=sender\n"),
        "ReceiveSignal" => plain("UMLState", "type=receiver\n"),
        "InitialState" => with("UMLSpecialState", "type=initial\n"),
        "FinalState" | "InitialFinalState" => with("UMLSpecialState", "type=final\n"),
        "RegionEndState" => with("UMLSpecialState", "type=flow_final\n"),
        "HistoryState" => with("UMLSpecialState", "type=history_shallow\n"),
        "SeqDestroyMark" => with("UMLSpecialState", "type=termination\n"),
        "Decision" | "EER_Rel_Diamond" | "ThreeWayRelation" => {
            with("UMLSpecialState", "type=decision\n")
        }
        "SynchBar" | "SynchBarHorizontal" => with("UMLSyncBarHorizontal", ""),
        "SynchBarVertical" => plain("UMLSyncBarVertical", ""),
        "TimeSignal" => with("UMLTimer", ""),
        "Component" => plain("UMLGeneric", "symbol=component\n"),
        "Artefact" | "Artifact" => plain("UMLGeneric", "symbol=artifact\nhalign=left\n"),
        "Node" | "SeqSelfMessage" => plain("UMLDeployment", "halign=left\n"),
        "Systemborder" => plain("UMLGeneric", "halign=left\n"),
        "SeqObjectActive" => with("UMLGeneric", ""),
        "InteractionFrame" => with("UMLFrame", ""),
        "PackageAggregationHierarchy" => with("UMLHierarchy", "type=Package\n"),
        "Taxonomy_of_Actors" => with("UMLHierarchy", "type=Actor\n"),
        "Taxonomy_of_Workprocesses" => with("UMLHierarchy", "type=WorkProcess\n"),
        "Interface" | "Database" | "SimpleComponent" | "Socket" | "EER_Entity" => {
            own(kind, text, w, h, look)
        }
        _ => Err(format!(
            "{kind}\nThis kind of element is not known. It is kept in the file."
        )),
    }
}

/// The ones today's UMLet has no element for.
fn own(kind: &str, text: &str, w: f64, h: f64, look: &Look) -> Result<Drawn, String> {
    let p = Props::parse(text, &[])?;
    let mut pen = p.pen(look);
    let mut top = 0.0;
    let mut left = 0.0;
    match kind {
        "Interface" => {
            top = 20.0;
            pen.circle(pt(w / 2.0, 10.0), 10.0);
        }
        "Database" => {
            let lid = 14f64.min(h / 2.0);
            top = lid;
            let mut side = arc(Rect::new(0.0, h - lid, w, lid), 180.0, 180.0);
            side.push(Seg::Line(pt(w, lid / 2.0)));
            side.push(Seg::Line(pt(0.0, lid / 2.0)));
            side.push(Seg::Close);
            pen.area(side);
            pen.ellipse(Rect::new(0.0, 0.0, w, lid));
        }
        "SimpleComponent" => {
            left = 28.0;
            pen.rect(Rect::new(14.0, 0.0, w - 14.0, h));
            let paper = pen.paper;
            for y in [14.0, 42.0] {
                pen.filled(paper, |pen| pen.rect(Rect::new(0.0, y, 28.0, 14.0)));
            }
        }
        "Socket" => {
            let stroke = pen.stroke();
            pen.path(
                arc(Rect::new(0.0, 0.0, 24.0, 24.0), 90.0, 180.0),
                None,
                stroke,
            );
            pen.circle(pt(12.0, 12.0), 7.0);
        }
        _ => {
            let (title, rest) = p.split_title();
            let lh = pen.line_height();
            let head = 2.0 * 7.0 + lh * title.len().max(1) as f64;
            pen.rect(Rect::new(0.0, 0.0, w, head));
            for (i, l) in title.iter().enumerate() {
                let y = 4.0 + lh * (i as f64 + 1.0);
                pen.text(l, pt(w / 2.0, y), Align::Center);
            }
            if !rest.is_empty() {
                pen.line(
                    pt(10.0, head),
                    pt(10.0, head + lh * rest.len() as f64 + 4.0),
                );
            }
            for (i, l) in rest.iter().enumerate() {
                let y = head + lh * (i as f64 + 1.0);
                pen.text(l, pt(15.0, y), Align::Left);
            }
            return Ok(Drawn {
                shapes: pen.shapes,
                clip: true,
                ..Drawn::default()
            });
        }
    }
    let mut shapes = pen.shapes;
    if kind != "Socket" {
        // the text, without the border of its class
        let align = if kind == "Interface" {
            "halign=center\n"
        } else {
            ""
        };
        let inner = element(
            "UMLClass",
            &format!("bg=none\n{align}{}", without_colors(text)),
            w - left,
            h - top,
            &Look {
                ink: p.fg.unwrap_or(look.ink),
                ..*look
            },
        )?;
        shapes.extend(
            inner
                .shapes
                .into_iter()
                .skip(1)
                .map(|s| moved(s, pt(left, top))),
        );
    }
    Ok(Drawn {
        shapes,
        clip: true,
        ..Drawn::default()
    })
}

fn without_colors(text: &str) -> String {
    text.lines()
        .filter(|l| {
            !["bg=", "fg=", "lw=", "transparency="]
                .iter()
                .any(|k| l.starts_with(k))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn moved(s: Shape, by: Pt) -> Shape {
    match s {
        Shape::Path { segs, fill, stroke } => Shape::Path {
            segs: segs
                .into_iter()
                .map(|s| match s {
                    Seg::Move(p) => Seg::Move(p + by),
                    Seg::Line(p) => Seg::Line(p + by),
                    Seg::Cubic(a, b, c) => Seg::Cubic(a + by, b + by, c + by),
                    Seg::Close => Seg::Close,
                })
                .collect(),
            fill,
            stroke,
        },
        Shape::Text(t) => Shape::Text(Text { at: t.at + by, ..t }),
    }
}
