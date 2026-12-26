//! A PDF as it is printed: its pages on the sheets that `print_setup`
//! arranged, several on one, turned, smaller or in grey. The pages stay what
//! they are, text and lines, and come out as sharp as the printer is.

use super::content::numbers;
use super::write::{name_of, nums, reference, Update, Val};
use crate::print_setup::Laid;
use hayro::hayro_syntax::object::{
    Array, Dict, MaybeRef, ObjRef, Object, ObjectIdentifier, Stream,
};
use hayro::hayro_syntax::Pdf;
use hayro_write::pdf_writer::types::BlendMode;
use hayro_write::pdf_writer::{self, Content, Finish, Name, Rect, Ref, TextStr};
use hayro_write::{extract, ChunkSettings, ExtractionQuery};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    pub sheets: Vec<Laid>,
    pub grey: bool,
    /// The comments and form fields too.
    pub notes: bool,
    pub title: String,
    pub author: String,
}

/// The stream that shows the annotation `d`, in the state it has.
fn looks(d: &Dict<'_>) -> Option<(ObjRef, Vec<f64>, Vec<f64>)> {
    let ap = d.get::<Dict<'_>>("AP")?;
    let of = |d: &Dict<'_>, key: &str| {
        let shown = d.get::<Stream<'_>>(key)?;
        let id = d.get_ref(key)?;
        let dict = shown.dict();
        Some((id, numbers(dict, "BBox"), numbers(dict, "Matrix")))
    };
    of(&ap, "N").or_else(|| of(&ap.get::<Dict<'_>>("N")?, &name_of(d, "AS")?))
}

/// The matrix that puts what is in `bbox`, by its own `matrix`, on `rect`
/// (ISO 32000-1, 12.5.5).
fn onto(rect: &[f64], bbox: &[f64], matrix: &[f64]) -> Option<[f64; 6]> {
    let [x0, y0, x1, y1] = *<&[f64; 4]>::try_from(rect).ok()?;
    let [a0, b0, a1, b1] = *<&[f64; 4]>::try_from(bbox).ok()?;
    let m = <[f64; 6]>::try_from(matrix).unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let corners = [(a0, b0), (a1, b0), (a0, b1), (a1, b1)];
    let corners = corners.map(|(x, y)| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]));
    let least = |f: fn(&(f64, f64)) -> f64| corners.iter().map(f).fold(f64::INFINITY, f64::min);
    let most = |f: fn(&(f64, f64)) -> f64| corners.iter().map(f).fold(-f64::INFINITY, f64::max);
    let (left, right) = (least(|c| c.0), most(|c| c.0));
    let (bottom, top) = (least(|c| c.1), most(|c| c.1));
    let scale = |to: f64, from: f64| if from.abs() < 1e-6 { 1.0 } else { to / from };
    let sx = scale((x1 - x0).abs(), right - left);
    let sy = scale((y1 - y0).abs(), top - bottom);
    let (x, y) = (x0.min(x1) - left * sx, y0.min(y1) - bottom * sy);
    Some([sx, 0.0, 0.0, sy, x, y])
}

/// The file with a page at its end for each of `pages` that has comments or
/// fields, on which nothing else is; and which page that is.
fn with_notes(pdf: &Pdf, pages: &[usize]) -> Option<(Vec<u8>, BTreeMap<usize, usize>)> {
    const HIDDEN: u32 = 2 | 32;
    let mut update = Update::new(pdf).ok()?;
    let root = super::content::root(pdf)?.get_ref("Pages")?;
    let count = pdf.pages().len();
    let mut found = BTreeMap::new();
    let mut kids = Vec::new();
    for &index in pages {
        if found.contains_key(&index) {
            continue;
        }
        let Some(page) = pdf.pages().get(index) else {
            continue;
        };
        let Some(annots) = page.raw().get::<Array<'_>>("Annots") else {
            continue;
        };
        let mut shown = Vec::new();
        let mut content = String::new();
        for a in annots.raw_iter() {
            let d = match a {
                MaybeRef::Ref(r) => pdf.xref().get::<Dict<'_>>(r.into()),
                MaybeRef::NotRef(Object::Dict(d)) => Some(d),
                MaybeRef::NotRef(_) => None,
            };
            let Some(d) = d else {
                continue;
            };
            let kind = name_of(&d, "Subtype").unwrap_or_default();
            let hidden = d.get::<u32>("F").unwrap_or(0) & HIDDEN != 0;
            if hidden || matches!(kind.as_str(), "Popup" | "Link") {
                continue;
            }
            let Some((id, bbox, matrix)) = looks(&d) else {
                continue;
            };
            let Some(m) = onto(&numbers(&d, "Rect"), &bbox, &matrix) else {
                continue;
            };
            let name = format!("N{}", shown.len());
            let m = m.map(super::write::num).join(" ");
            // (a highlight does not cover the words under it)
            let _ = writeln!(content, "q {m} cm /{name} Do Q");
            shown.push((name, reference(ObjectIdentifier::from(id))));
        }
        if shown.is_empty() {
            continue;
        }
        let content = update.add_stream(Val::Dict(Vec::new()), content);
        let b = |r: hayro::hayro_syntax::object::Rect| nums(&[r.x0, r.y0, r.x1, r.y1]);
        use hayro::hayro_syntax::page::Rotation;
        let turned = match page.rotation() {
            Rotation::None => 0,
            Rotation::Horizontal => 90,
            Rotation::Flipped => 180,
            Rotation::FlippedHorizontal => 270,
        };
        let made = Val::dict([
            ("Type", Val::raw("/Page")),
            ("Parent", reference(root.into())),
            ("MediaBox", b(page.media_box())),
            ("CropBox", b(page.crop_box())),
            ("Rotate", Val::raw(turned.to_string())),
            ("Resources", Val::dict([("XObject", Val::Dict(shown))])),
            ("Contents", reference(content)),
        ]);
        kids.push(reference(update.add(made)));
        found.insert(index, count + found.len());
    }
    if kids.is_empty() {
        return None;
    }
    // a tree of pages of its own around the one there is
    let tree = update.object(root.into()).ok()?;
    let old = match tree.get_mut("Kids")? {
        Val::Array(a) => std::mem::take(a),
        _ => return None,
    };
    let all = old.into_iter().chain(kids).collect();
    tree.set("Kids", Val::Array(all));
    let count = count + found.len();
    tree.set("Count", Val::raw(count.to_string()));
    let mut bytes = pdf.data().as_ref().to_vec();
    bytes.extend_from_slice(update.finish().as_bytes());
    Some((bytes, found))
}

/// The pages of `pdf` as `plan` has them, with the pages of `over` (a PDF, or
/// nothing) over them.
pub fn arrange(pdf: &Pdf, plan: &Plan, over: Vec<u8>) -> Result<Vec<u8>, String> {
    let mut wanted: Vec<usize> = Vec::new();
    for cell in plan.sheets.iter().flat_map(|s| &s.cells) {
        if cell.page >= pdf.pages().len() {
            return Err("the file has no such page".into());
        }
        if !wanted.contains(&cell.page) {
            wanted.push(cell.page);
        }
    }
    let noted = plan.notes.then(|| with_notes(pdf, &wanted)).flatten();
    let noted = noted.and_then(|(bytes, places)| {
        let new = Pdf::new(bytes).ok()?;
        // (a file with a strange tree of pages)
        let all = pdf.pages().len() + places.len();
        (new.pages().len() == all).then_some((new, places))
    });
    let (pdf, notes) = match &noted {
        Some((pdf, places)) => (pdf, places.clone()),
        None => (pdf, BTreeMap::new()),
    };
    let over = match over.is_empty() {
        true => None,
        false => Some(Pdf::new(over).map_err(|_| "the watermark could not be added")?),
    };

    let mut next = Ref::new(1);
    let (catalog, tree, info, blend) = (next.bump(), next.bump(), next.bump(), next.bump());
    let mut names: BTreeMap<usize, Ref> = BTreeMap::new();
    let mut out = pdf_writer::Pdf::new();
    let mut take = |pdf: &Pdf, pages: &[usize], next: &mut Ref| -> Result<Vec<Ref>, String> {
        let queries: Vec<_> = pages
            .iter()
            .map(|p| ExtractionQuery::new_xobject(*p))
            .collect();
        let made = extract(
            pdf,
            Box::new(|| next.bump()),
            ChunkSettings::default(),
            &queries,
        );
        let made = made.map_err(|e| format!("{e:?}"))?;
        out.extend(&made.chunk);
        let refs = made.root_refs.into_iter();
        refs.map(|r| r.map_err(|e| format!("{e:?}"))).collect()
    };
    let pages: Vec<usize> = wanted
        .iter()
        .copied()
        .chain(notes.values().copied())
        .collect();
    for (page, at) in pages.iter().zip(take(pdf, &pages, &mut next)?) {
        names.insert(*page, at);
    }
    let stamps = match &over {
        Some(over) => {
            let all: Vec<usize> = (0..over.pages().len().min(plan.sheets.len())).collect();
            take(over, &all, &mut next)?
        }
        None => Vec::new(),
    };

    let mut kids = Vec::new();
    for (i, sheet) in plan.sheets.iter().enumerate() {
        let (w, h) = sheet.size;
        let mut used: Vec<(String, Ref)> = Vec::new();
        let mut c = Content::new();
        if plan.grey {
            c.set_fill_gray(1.0);
            c.rect(0.0, 0.0, w, h);
            c.fill_nonzero();
        }
        for cell in &sheet.cells {
            let (_, high) = pdf.pages()[cell.page].render_dimensions();
            let s = cell.scale;
            let m = if cell.turned {
                [0.0, -s, s, 0.0, cell.x, h - cell.y]
            } else {
                [s, 0.0, 0.0, s, cell.x, h - cell.y - high * s]
            };
            let both = [Some(cell.page), notes.get(&cell.page).copied()];
            for page in both.into_iter().flatten() {
                let name = format!("P{page}");
                c.save_state();
                c.transform(m);
                c.x_object(Name(name.as_bytes()));
                c.restore_state();
                if !used.iter().any(|(n, _)| *n == name) {
                    used.push((name, names[&page]));
                }
            }
        }
        if plan.grey {
            c.save_state();
            c.set_parameters(Name(b"Grey"));
            c.set_fill_gray(1.0);
            c.rect(0.0, 0.0, w, h);
            c.fill_nonzero();
            c.restore_state();
        }
        if let Some(stamp) = stamps.get(i) {
            c.x_object(Name(b"Over"));
            used.push(("Over".into(), *stamp));
        }
        let (page_ref, content_ref) = (next.bump(), next.bump());
        kids.push(page_ref);
        out.stream(content_ref, &c.finish());
        let mut page = out.page(page_ref);
        page.parent(tree);
        page.media_box(Rect::new(0.0, 0.0, w, h));
        page.contents(content_ref);
        let mut resources = page.resources();
        let mut objects = resources.x_objects();
        for (name, at) in &used {
            objects.pair(Name(name.as_bytes()), at);
        }
        objects.finish();
        if plan.grey {
            resources.ext_g_states().pair(Name(b"Grey"), blend);
        }
        resources.finish();
        page.finish();
    }
    out.ext_graphics(blend).blend_mode(BlendMode::Saturation);
    out.pages(tree)
        .count(kids.len() as i32)
        .kids(kids.iter().copied());
    out.catalog(catalog).pages(tree);
    let mut about = out.document_info(info);
    about.creator(TextStr("NotepadEX"));
    if !plan.title.trim().is_empty() {
        about.title(TextStr(plan.title.trim()));
    }
    if !plan.author.trim().is_empty() {
        about.author(TextStr(plan.author.trim()));
    }
    about.finish();
    Ok(out.finish())
}
