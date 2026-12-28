//! What reviewing and filling in change in a PDF: each function gives what
//! has to go to the end of the file (see [`super::write`]).

use super::content::{self, Field, FieldKind, Note, NoteKind};
use super::look::{self, Flow, Markup, Quad, Rgb};
use super::write::{nums, reference, text, Update, Val};
use egui::{Pos2, Rect};
use hayro::hayro_syntax::object::{Array, Dict, MaybeRef, ObjectIdentifier};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, Point};
use serde::{Deserialize, Serialize};

/// Who writes, and when ("D:20261224100000Z").
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct By {
    pub author: String,
    pub date: String,
}

/// `secs` since 1970 as a PDF has it.
pub fn pdf_date(secs: u64) -> String {
    let (days, s) = ((secs / 86_400) as i64, secs % 86_400);
    // Howard Hinnant's civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "D:{year:04}{month:02}{day:02}{:02}{:02}{:02}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

pub fn page(pdf: &Pdf, index: usize) -> Result<&Page<'_>, String> {
    pdf.pages()
        .get(index)
        .ok_or_else(|| "the page is gone".to_string())
}

/// Shown points to the page's own.
pub fn back(t: Affine, p: Pos2) -> Point {
    t.inverse() * Point::new(f64::from(p.x), f64::from(p.y))
}

/// Adds the annotation `id` to page `index`.
pub fn attach(u: &mut Update<'_>, index: usize, id: ObjectIdentifier) -> Result<(), String> {
    let raw = page(u.pdf, index)?.raw();
    let page_id = raw.obj_id().ok_or("the page cannot be changed")?;
    let item = reference(id);
    match raw.get_raw::<Array<'_>>("Annots") {
        Some(MaybeRef::Ref(r)) => match u.object(r.into())? {
            Val::Array(a) => a.push(item),
            _ => return Err("the list of comments could not be read".into()),
        },
        _ => {
            let page = u.object(page_id)?;
            match page.get_mut("Annots") {
                Some(Val::Array(a)) => a.push(item),
                _ => page.set("Annots", Val::Array(vec![item])),
            }
        }
    }
    Ok(())
}

pub fn note(kind: &str, rect: hayro::kurbo::Rect, colour: Rgb, words: &str, by: &By) -> Val {
    Val::dict([
        ("Type", Val::raw("/Annot")),
        ("Subtype", Val::name(kind.as_bytes())),
        ("Rect", nums(&[rect.x0, rect.y0, rect.x1, rect.y1])),
        // printed with the page
        ("F", Val::raw("4")),
        ("C", nums(&colour)),
        ("Contents", text(words)),
        ("T", text(&by.author)),
        ("M", text(&by.date)),
        ("CreationDate", text(&by.date)),
    ])
}

fn subtype(kind: Markup) -> &'static str {
    match kind {
        Markup::Highlight => "Highlight",
        Markup::Underline => "Underline",
        Markup::Strikeout => "StrikeOut",
        Markup::Squiggly => "Squiggly",
    }
}

fn markup_look(u: &mut Update<'_>, kind: Markup, quads: &[Quad], colour: Rgb) -> Val {
    let (content, resources) = look::markup(kind, quads, colour);
    let form = look::form(look::around(quads), None, resources);
    let id = u.add_stream(form, content);
    Val::dict([("N", reference(id))])
}

/// Marks the pieces of text `rects` (as shown) of each page in `places`.
/// The comment goes to the first one.
pub fn mark(
    pdf: &Pdf,
    kind: Markup,
    places: &[(usize, Vec<Rect>)],
    colour: Rgb,
    words: &str,
    by: &By,
) -> Result<String, String> {
    let mut u = Update::new(pdf)?;
    for (n, (index, rects)) in places.iter().filter(|p| !p.1.is_empty()).enumerate() {
        let t = content::geometry(page(pdf, *index)?);
        let quads: Vec<Quad> = rects
            .iter()
            .map(|r| {
                [
                    r.left_top(),
                    r.right_top(),
                    r.left_bottom(),
                    r.right_bottom(),
                ]
                .map(|p| back(t, p))
            })
            .collect();
        let words = if n == 0 { words } else { "" };
        let mut val = note(subtype(kind), look::around(&quads), colour, words, by);
        let points: Vec<f64> = quads.iter().flatten().flat_map(|p| [p.x, p.y]).collect();
        val.set("QuadPoints", nums(&points));
        let ap = markup_look(&mut u, kind, &quads, colour);
        val.set("AP", ap);
        let id = u.add(val);
        attach(&mut u, *index, id)?;
    }
    Ok(u.finish())
}

fn sign_look(u: &mut Update<'_>, colour: Rgb) -> Val {
    let bbox = hayro::kurbo::Rect::new(0.0, 0.0, look::SIGN, look::SIGN);
    let form = look::form(bbox, None, Val::Dict(Vec::new()));
    let id = u.add_stream(form, look::sign(colour));
    Val::dict([("N", reference(id))])
}

/// Puts a comment's sign at `at` (as shown) of page `index`.
pub fn comment(
    pdf: &Pdf,
    index: usize,
    at: Pos2,
    colour: Rgb,
    words: &str,
    by: &By,
) -> Result<String, String> {
    let mut u = Update::new(pdf)?;
    let p = page(pdf, index)?;
    let t = content::geometry(p);
    // all of it on the page
    let (w, h) = p.render_dimensions();
    let half = look::SIGN as f32 / 2.0;
    let at = Pos2::new(
        at.x.clamp(half, (w - half).max(half)),
        at.y.clamp(half, (h - half).max(half)),
    );
    let half = egui::Vec2::splat(half);
    let rect = hayro::kurbo::Rect::from_points(back(t, at - half), back(t, at + half));
    let mut val = note("Text", rect, colour, words, by);
    val.set("Name", Val::raw("/Comment"));
    // printed; readers keep the sign upright and its size, as for all signs
    val.set("F", Val::raw("28"));
    let ap = sign_look(&mut u, colour);
    val.set("AP", ap);
    let id = u.add(val);
    attach(&mut u, index, id)?;
    Ok(u.finish())
}

/// Answers a comment.
pub fn reply(pdf: &Pdf, to: &Note, words: &str, by: &By) -> Result<String, String> {
    let to_id = to.id.ok_or("this comment cannot be answered")?;
    let mut u = Update::new(pdf)?;
    let t = content::geometry(page(pdf, to.page)?);
    let rect = hayro::kurbo::Rect::from_points(
        back(t, to.rect.left_top()),
        back(t, to.rect.right_bottom()),
    );
    let mut val = note("Text", rect, [1.0, 1.0, 1.0], words, by);
    // hidden: readers list it under the comment it answers
    val.set("F", Val::raw("30"));
    val.set("IRT", reference(to_id));
    val.set("RT", Val::raw("/R"));
    let id = u.add(val);
    attach(&mut u, to.page, id)?;
    Ok(u.finish())
}

/// Changes the words or the colour of a comment.
pub fn change(
    pdf: &Pdf,
    n: &Note,
    words: Option<&str>,
    colour: Option<Rgb>,
    by: &By,
) -> Result<String, String> {
    let id = n.id.ok_or("this comment cannot be changed")?;
    let mut u = Update::new(pdf)?;
    let mut ap = None;
    if let Some(c) = colour {
        let t = content::geometry(page(pdf, n.page)?);
        ap = match n.kind {
            NoteKind::Mark(kind) => {
                let quads: Vec<Quad> = n
                    .quads
                    .iter()
                    .map(|r| {
                        [
                            r.left_top(),
                            r.right_top(),
                            r.left_bottom(),
                            r.right_bottom(),
                        ]
                        .map(|p| back(t, p))
                    })
                    .collect();
                Some(markup_look(&mut u, kind, &quads, c))
            }
            NoteKind::Text => Some(sign_look(&mut u, c)),
            NoteKind::Other => None,
        };
    }
    let val = u.object(id)?;
    if let Some(w) = words {
        val.set("Contents", text(w));
        // the same with formatting: it would win
        val.remove("RC");
    }
    if let (Some(c), Some(ap)) = (colour, ap) {
        val.set("C", nums(&c));
        val.set("AP", ap);
    }
    val.set("M", text(&by.date));
    Ok(u.finish())
}

/// Takes comments off page `index`, with their pop-up windows.
pub fn remove(pdf: &Pdf, index: usize, ids: &[ObjectIdentifier]) -> Result<String, String> {
    let mut u = Update::new(pdf)?;
    let raw = page(pdf, index)?.raw();
    let page_id = raw.obj_id().ok_or("the page cannot be changed")?;
    let mut gone: Vec<Val> = ids.iter().map(|id| reference(*id)).collect();
    if let Some(annots) = raw.get::<Array<'_>>("Annots") {
        for r in annots.raw_iter().filter_map(|a| a.as_obj_ref()) {
            let popup_of = pdf
                .xref()
                .get::<Dict<'_>>(r.into())
                .filter(|d| super::write::name_of(d, "Subtype").as_deref() == Some("Popup"))
                .and_then(|d| d.get_ref("Parent"));
            if popup_of.is_some_and(|p| ids.contains(&p.into())) {
                gone.push(reference(r.into()));
            }
        }
    }
    let keep = |a: &mut Vec<Val>| a.retain(|v| !gone.contains(v));
    match raw.get_raw::<Array<'_>>("Annots") {
        Some(MaybeRef::Ref(r)) => {
            if let Val::Array(a) = u.object(r.into())? {
                keep(a);
            }
        }
        _ => {
            if let Some(Val::Array(a)) = u.object(page_id)?.get_mut("Annots") {
                keep(a);
            }
        }
    }
    Ok(u.finish())
}

// ----- forms --------------------------------------------------------------------

/// The widgets that show the field `id`: itself, or those below it.
fn widgets(pdf: &Pdf, id: ObjectIdentifier) -> Vec<ObjectIdentifier> {
    let Some(kids) = pdf
        .xref()
        .get::<Dict<'_>>(id)
        .and_then(|d| d.get::<Array<'_>>("Kids"))
    else {
        return vec![id];
    };
    kids.raw_iter()
        .filter_map(|k| k.as_obj_ref())
        .map(ObjectIdentifier::from)
        // those with a name are fields of their own
        .filter(|k| {
            pdf.xref()
                .get::<Dict<'_>>(*k)
                .is_some_and(|d| !d.contains_key("T"))
        })
        .collect()
}

/// Gives a field its value: the text, the chosen entries (as stored), or
/// the name of the state a check box or radio button gets.
pub fn fill(pdf: &Pdf, f: &Field, values: &[String]) -> Result<String, String> {
    let mut u = Update::new(pdf)?;
    let first = values.first().map(String::as_str).unwrap_or("");
    let value = match &f.kind {
        FieldKind::Check { .. } | FieldKind::Radio { .. } => Val::name(first.as_bytes()),
        FieldKind::Text { .. } => text(first),
        FieldKind::Choice { .. } if values.len() > 1 => {
            Val::Array(values.iter().map(|v| text(v)).collect())
        }
        FieldKind::Choice { .. } if values.is_empty() => Val::raw("null"),
        FieldKind::Choice { .. } => text(first),
    };
    let owner = u.object(f.field)?;
    owner.set("V", value);
    owner.remove("RV");
    // the places of the chosen entries, in order
    if let FieldKind::Choice { options, .. } = &f.kind {
        let chosen: Vec<Val> = options
            .iter()
            .enumerate()
            .filter(|(_, o)| values.contains(&o.0))
            .map(|(i, _)| Val::raw(i.to_string()))
            .collect();
        owner.set("I", Val::Array(chosen));
    }
    for w in widgets(pdf, f.field) {
        let Some(d) = pdf.xref().get::<Dict<'_>>(w) else {
            continue;
        };
        let look = content::look(pdf, &d);
        match &f.kind {
            FieldKind::Check { .. } | FieldKind::Radio { .. } => {
                let radio = matches!(f.kind, FieldKind::Radio { .. });
                let normal = d
                    .get::<Dict<'_>>("AP")
                    .and_then(|ap| ap.get::<Dict<'_>>("N"));
                let has = |state: &str| {
                    normal
                        .as_ref()
                        .is_some_and(|n| n.contains_key(state.as_bytes()))
                };
                let state = match first != "Off" && (has(first) || normal.is_none()) {
                    true => first,
                    false => "Off",
                };
                // a box without a picture of its own gets one
                let ap = normal.is_none().then(|| {
                    let mut states = Val::Dict(Vec::new());
                    for (name, on) in [("Off", false), (first, true)] {
                        if on && name == "Off" {
                            continue;
                        }
                        let form = look.dict(Val::Dict(Vec::new()));
                        let id = u.add_stream(form, look.check(radio, on));
                        let name = super::write::name(name.as_bytes());
                        states.set(&name, reference(id));
                    }
                    Val::dict([("N", states)])
                });
                let state = Val::name(state.as_bytes());
                let val = u.object(w)?;
                val.set("AS", state);
                if let Some(ap) = ap {
                    val.set("AP", ap);
                }
            }
            kind => {
                let (content, resources) = match kind {
                    FieldKind::Choice {
                        options,
                        combo: false,
                        top,
                        ..
                    } => {
                        let rows: Vec<(String, bool)> = options
                            .iter()
                            .map(|(v, shown)| (shown.clone(), values.contains(v)))
                            .collect();
                        look.list(&rows, *top)
                    }
                    FieldKind::Choice { options, .. } => {
                        let shown = options.iter().find(|o| o.0 == first);
                        look.text(shown.map_or(first, |o| &o.1), Flow::Line)
                    }
                    FieldKind::Text { password: true, .. } => {
                        look.text(&"*".repeat(first.chars().count()), Flow::Line)
                    }
                    FieldKind::Text {
                        comb: true,
                        max: Some(n),
                        ..
                    } => look.text(first, Flow::Comb(*n)),
                    FieldKind::Text { lines: true, .. } => look.text(first, Flow::Lines),
                    _ => look.text(first, Flow::Line),
                };
                let id = u.add_stream(look.dict(resources), content);
                u.object(w)?.set("AP", Val::dict([("N", reference(id))]));
            }
        }
    }
    // a second description of the form, which other readers would prefer
    // and which does not know the new value
    if content::acro_form(pdf).is_some_and(|f| f.contains_key("XFA")) {
        let root = pdf.xref().root_id();
        let form = content::root(pdf).and_then(|r| r.get_ref("AcroForm"));
        let val = match form {
            Some(id) => Some(u.object(id.into())?),
            None => u.object(root)?.get_mut("AcroForm"),
        };
        if let Some(v) = val {
            v.remove("XFA");
        }
    }
    Ok(u.finish())
}
