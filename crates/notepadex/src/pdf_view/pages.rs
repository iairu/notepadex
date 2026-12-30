//! Whole pages: turned, cropped, put in another order, taken out, added (blank ones,
//! or those of another file), and written to a file of their own.

use super::write::{nums, reference, text, Update, Val};
use hayro::hayro_interpret::TransformExt as _;
use hayro::hayro_syntax::object::{Array, Dict, MaybeRef, Object, ObjectIdentifier};
use hayro::hayro_syntax::page::{Page, Rotation};
use hayro::hayro_syntax::Pdf;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

/// Where a page comes from.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum From {
    /// It is page so-and-so of the file.
    Here(usize),
    /// An empty one of this size, in points.
    Blank(f32, f32),
    /// The page of the other file.
    Other(usize),
}

/// A new order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub pages: Vec<From>,
    /// The other file, and its password.
    pub other: Option<(Vec<u8>, String)>,
}

/// The most pages a file is given.
const MOST: usize = 100_000;

pub fn degrees(page: &Page<'_>) -> i32 {
    match page.rotation() {
        Rotation::None => 0,
        Rotation::Horizontal => 90,
        Rotation::Flipped => 180,
        Rotation::FlippedHorizontal => 270,
    }
}

/// Turns `pages` by `by` degrees to the right.
pub fn turn(pdf: &Pdf, pages: &[usize], by: i32) -> Result<String, String> {
    let mut u = Update::new(pdf)?;
    for i in pages {
        let page = pdf.pages().get(*i).ok_or("the page is gone")?;
        let id = page.raw().obj_id().ok_or("the page cannot be changed")?;
        let now = (degrees(page) + by).rem_euclid(360);
        u.object(id)?.set("Rotate", Val::raw(now.to_string()));
    }
    Ok(u.finish())
}

/// The least width and height of a page.
const LEAST: f32 = 9.0;

/// Shows less of `pages`: `margins` are cut off at the left, the top, the
/// right and the bottom, as the pages are shown. What was there stays in the
/// file. Pages that are too small for it stay as they are.
pub fn crop(pdf: &Pdf, pages: &[usize], margins: [f32; 4]) -> Result<String, String> {
    let mut u = Update::new(pdf)?;
    let [left, top, right, bottom] = margins.map(|m| m.max(0.0));
    let mut any = false;
    for i in pages {
        let page = pdf.pages().get(*i).ok_or("the page is gone")?;
        let (w, h) = page.render_dimensions();
        let (to_x, to_y) = (w - right, h - bottom);
        if to_x - left < LEAST.min(w) || to_y - top < LEAST.min(h) {
            continue;
        }
        let id = page.raw().obj_id().ok_or("the page cannot be changed")?;
        let t = page.initial_transform(true).to_kurbo();
        let a = super::change::back(t, egui::pos2(left, top));
        let b = super::change::back(t, egui::pos2(to_x, to_y));
        let sides = [a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)];
        u.object(id)?.set("CropBox", nums(&sides));
        any = true;
    }
    match any {
        true => Ok(u.finish()),
        false => Err("too little would be left of the page".into()),
    }
}

/// Shows all of `pages` again.
pub fn uncrop(pdf: &Pdf, pages: &[usize]) -> Result<String, String> {
    let mut u = Update::new(pdf)?;
    let mut any = false;
    for i in pages {
        let page = pdf.pages().get(*i).ok_or("the page is gone")?;
        let (m, c) = (page.media_box(), page.intersected_crop_box());
        let same = [m.x0 - c.x0, m.y0 - c.y0, m.x1 - c.x1, m.y1 - c.y1];
        if same.iter().all(|d| d.abs() < 0.01) {
            continue;
        }
        let id = page.raw().obj_id().ok_or("the page cannot be changed")?;
        // (one of its own: the pages above it in the tree can have another)
        u.object(id)?
            .set("CropBox", nums(&[m.x0, m.y0, m.x1, m.y1]));
        any = true;
    }
    match any {
        true => Ok(u.finish()),
        false => Err("nothing is cropped there".into()),
    }
}

const INHERITED: [&str; 4] = ["Resources", "MediaBox", "CropBox", "Rotate"];

/// What a page has from the nodes above it in the tree.
fn inherited(page: &Dict<'_>) -> Vec<(&'static str, Val)> {
    let mut out = Vec::new();
    let mut left: Vec<&'static str> = INHERITED
        .into_iter()
        .filter(|k| !page.contains_key(*k))
        .collect();
    let mut above = page.get::<Dict<'_>>("Parent");
    for _ in 0..32 {
        let Some(d) = above else {
            break;
        };
        left.retain(|k| {
            let found = d.get_raw::<Object<'_>>(*k).map(|v| match v {
                MaybeRef::Ref(r) => reference(r.into()),
                MaybeRef::NotRef(o) => Val::from_object(&o),
            });
            let Some(found) = found else {
                return true;
            };
            out.push((*k, found));
            false
        });
        above = d.get::<Dict<'_>>("Parent");
    }
    out
}

/// All that a page needs, whatever it is among: `val` is its dictionary.
fn alone(page: &Page<'_>) -> Val {
    let raw = page.raw();
    let mut val = Val::from_dict(raw);
    for (key, value) in inherited(raw) {
        val.set(key, value);
    }
    if val.get("Resources").is_none() {
        val.set("Resources", Val::Dict(Vec::new()));
    }
    for key in ["MediaBox", "CropBox"] {
        if val.get(key).is_none() {
            let b = match key {
                "MediaBox" => page.media_box(),
                _ => page.crop_box(),
            };
            val.set(key, nums(&[b.x0, b.y0, b.x1, b.y1]));
        }
    }
    val.set("Rotate", Val::raw(degrees(page).to_string()));
    // where it is in the structure of its file, and in an article
    for key in ["StructParents", "B", "Parent"] {
        val.remove(key);
    }
    val
}

/// Puts the pages in the order `new`.
pub fn order(pdf: &Pdf, new: &Order) -> Result<String, String> {
    if new.pages.is_empty() {
        return Err("a PDF needs a page".into());
    }
    if new.pages.len() > MOST {
        return Err("it would have too many pages".into());
    }
    let mut u = Update::new(pdf)?;
    let root = super::content::root(pdf)
        .and_then(|r| r.get_ref("Pages"))
        .ok_or("its list of pages could not be read")?;
    let tree = ObjectIdentifier::from(root);
    let other = match &new.other {
        Some((bytes, password)) => Some(
            Pdf::new_with_password(bytes.clone(), password)
                .map_err(|_| "the other file could not be read".to_string())?,
        ),
        None => None,
    };
    let mut copy = other.as_ref().map(Copier::new);
    if let (Some(copy), Some(other)) = (&mut copy, &other) {
        let pages = new.pages.iter().filter_map(|p| match p {
            From::Other(i) => Some(*i),
            _ => None,
        });
        copy.only(other, pages, &mut || u.reserve());
    }
    let mut kids = Vec::with_capacity(new.pages.len());
    let mut used = HashSet::new();
    for p in &new.pages {
        let id = match p {
            From::Here(i) => {
                let page = pdf.pages().get(*i).ok_or("the page is gone")?;
                let raw = page.raw();
                let id = raw.obj_id().ok_or("the page cannot be changed")?;
                if used.insert(*i) {
                    let parent = raw.get_ref("Parent").map(ObjectIdentifier::from);
                    if parent != Some(tree) {
                        let more = inherited(raw);
                        let val = u.object(id)?;
                        for (key, value) in more {
                            val.set(key, value);
                        }
                        val.set("Parent", reference(tree));
                    }
                    id
                } else {
                    twin(&mut u, page, tree)
                }
            }
            From::Blank(w, h) => {
                let side = |v: &f32| f64::from(v.clamp(3.0, 14_400.0));
                u.add(Val::dict([
                    ("Type", Val::raw("/Page")),
                    ("Parent", reference(tree)),
                    ("MediaBox", nums(&[0.0, 0.0, side(w), side(h)])),
                    ("CropBox", nums(&[0.0, 0.0, side(w), side(h)])),
                    ("Rotate", Val::raw("0")),
                    ("Resources", Val::Dict(Vec::new())),
                ]))
            }
            From::Other(i) => {
                let (Some(copy), Some(other)) = (&mut copy, &other) else {
                    return Err("the other file is missing".into());
                };
                let page = other.pages().get(*i).ok_or("the page is gone")?;
                let mut val = alone(page);
                copy.translate(&mut val, &mut || u.reserve());
                val.set("Parent", reference(tree));
                match page.raw().obj_id().filter(|_| used.insert(MOST + i)) {
                    Some(id) => {
                        let id = copy.ids[&id].unwrap();
                        u.fill(id, val, None);
                        id
                    }
                    None => u.add(val),
                }
            }
        };
        kids.push(reference(id));
    }
    if let Some(copy) = &mut copy {
        while let Some((id, val, bytes)) = copy.next(&mut || u.reserve())? {
            u.fill(id, val, bytes.as_deref());
        }
    }
    let count = kids.len().to_string();
    let node = u.object(tree)?;
    node.set("Kids", Val::Array(kids));
    node.set("Count", Val::raw(count));
    Ok(u.finish())
}

/// The same page once more. What is on it is shared, but its comments are
/// its own.
fn twin(u: &mut Update<'_>, page: &Page<'_>, tree: ObjectIdentifier) -> ObjectIdentifier {
    let mut val = alone(page);
    let id = u.reserve();
    let mut notes: Vec<(Option<ObjectIdentifier>, Val)> = Vec::new();
    if let Some(annots) = page.raw().get::<Array<'_>>("Annots") {
        for a in annots.raw_iter() {
            let (old, d) = match a {
                MaybeRef::Ref(r) => (Some(r.into()), u.pdf.xref().get::<Dict<'_>>(r.into())),
                MaybeRef::NotRef(o) => (None, o.into_dict()),
            };
            let Some(d) = d else {
                continue;
            };
            let kind = super::write::name_of(&d, "Subtype").unwrap_or_default();
            // (a field is where it is once)
            if kind != "Widget" && kind != "Popup" {
                let mut d = Val::from_dict(&d);
                d.remove("Popup");
                d.set("P", reference(id));
                notes.push((old, d));
            }
        }
    }
    let new: Vec<_> = notes.iter().map(|_| u.reserve()).collect();
    let ids: HashMap<_, _> = notes
        .iter()
        .zip(&new)
        .filter_map(|((old, _), new)| Some(((*old)?, *new)))
        .collect();
    for ((_, mut note), id) in notes.into_iter().zip(&new) {
        if let Some(to) = note.get("IRT").and_then(Val::target) {
            if let Some(to) = ids.get(&to) {
                note.set("IRT", reference(*to));
            }
        }
        u.fill(*id, note, None);
    }
    val.set(
        "Annots",
        Val::Array(new.into_iter().map(reference).collect()),
    );
    val.set("Parent", reference(tree));
    u.fill(id, val, None);
    id
}

// ----- copying from file to file ------------------------------------------------

/// An object on its way: its new number, and the bytes of a stream.
type Copied = (ObjectIdentifier, Val, Option<Vec<u8>>);

/// Takes objects out of a file, with all that they refer to.
struct Copier<'p> {
    from: &'p Pdf,
    /// The new number of each. None: it does not come along.
    ids: HashMap<ObjectIdentifier, Option<ObjectIdentifier>>,
    todo: Vec<(ObjectIdentifier, ObjectIdentifier)>,
}

impl<'p> Copier<'p> {
    fn new(from: &'p Pdf) -> Self {
        Copier {
            from,
            ids: HashMap::new(),
            todo: Vec::new(),
        }
    }

    /// Of the pages, only `pages` come along. They are written by who asks.
    fn only(
        &mut self,
        pdf: &Pdf,
        pages: impl Iterator<Item = usize>,
        reserve: &mut dyn FnMut() -> ObjectIdentifier,
    ) {
        for p in pdf.pages().iter() {
            if let Some(id) = p.raw().obj_id() {
                self.ids.insert(id, None);
            }
        }
        for i in pages {
            let id = pdf.pages().get(i).and_then(|p| p.raw().obj_id());
            if let Some(new) = id.and_then(|id| self.ids.get_mut(&id)) {
                new.get_or_insert_with(&mut *reserve);
            }
        }
    }

    /// The new number of `id`, which comes along from now on.
    fn id(
        &mut self,
        id: ObjectIdentifier,
        reserve: &mut dyn FnMut() -> ObjectIdentifier,
    ) -> Option<ObjectIdentifier> {
        *self.ids.entry(id).or_insert_with(|| {
            let new = reserve();
            self.todo.push((id, new));
            Some(new)
        })
    }

    /// Makes the references in `val` those of the new file.
    fn translate(&mut self, val: &mut Val, reserve: &mut dyn FnMut() -> ObjectIdentifier) {
        val.each_reference(&mut |id| match self.id(id, reserve) {
            Some(new) => reference(new),
            None => Val::raw("null"),
        });
    }

    /// The next object that has to come along.
    fn next(
        &mut self,
        reserve: &mut dyn FnMut() -> ObjectIdentifier,
    ) -> Result<Option<Copied>, String> {
        let Some((old, new)) = self.todo.pop() else {
            return Ok(None);
        };
        let object = self.from.xref().get::<Object<'_>>(old);
        let (mut val, bytes) = match &object {
            Some(Object::Stream(s)) => {
                let d = s.dict();
                let mut val = Val::from_dict(d);
                // (as an object of their own they would be in the way)
                for key in ["Filter", "DecodeParms"] {
                    if let Some(o) = d.get::<Object<'_>>(key) {
                        val.set(key, Val::from_object(&o));
                    }
                }
                let mut bytes = s.raw_data().into_owned();
                if val.get("Filter").is_none() {
                    bytes = miniz_oxide::deflate::compress_to_vec_zlib(&bytes, 6);
                    val.set("Filter", Val::raw("/FlateDecode"));
                    val.remove("DecodeParms");
                }
                val.remove("Length");
                (val, Some(bytes))
            }
            Some(o) => (Val::from_object(o), None),
            None => (Val::raw("null"), None),
        };
        self.translate(&mut val, reserve);
        Ok(Some((new, val, bytes)))
    }
}

/// A file from nothing.
struct Fresh {
    out: Vec<u8>,
    places: Vec<usize>,
}

impl Fresh {
    fn new() -> Fresh {
        Fresh {
            out: b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec(),
            places: Vec::new(),
        }
    }

    fn put(&mut self, id: ObjectIdentifier, mut val: Val, bytes: Option<&[u8]>) {
        let n = id.obj_number as usize;
        if self.places.len() < n {
            self.places.resize(n, 0);
        }
        self.places[n - 1] = self.out.len();
        if let Some(b) = bytes {
            val.set("Length", Val::raw(b.len().to_string()));
        }
        let mut s = format!("{n} 0 obj\n");
        val.write(&mut s);
        self.out.extend_from_slice(s.as_bytes());
        if let Some(b) = bytes {
            self.out.extend_from_slice(b"\nstream\n");
            self.out.extend_from_slice(b);
            self.out.extend_from_slice(b"\nendstream");
        }
        self.out.extend_from_slice(b"\nendobj\n");
    }

    fn finish(mut self, root: ObjectIdentifier, info: Option<ObjectIdentifier>) -> Vec<u8> {
        let at = self.out.len();
        let size = self.places.len() + 1;
        let mut s = format!("xref\n0 {size}\n0000000000 65535 f \n");
        for p in &self.places {
            let _ = match p {
                0 => writeln!(s, "0000000000 00000 f "),
                p => writeln!(s, "{p:010} 00000 n "),
            };
        }
        let mut trailer = Val::dict([
            ("Size", Val::raw(size.to_string())),
            ("Root", reference(root)),
        ]);
        if let Some(info) = info {
            trailer.set("Info", reference(info));
        }
        s.push_str("trailer\n");
        trailer.write(&mut s);
        let _ = write!(s, "\nstartxref\n{at}\n%%EOF\n");
        self.out.extend_from_slice(s.as_bytes());
        self.out
    }
}

/// Numbers from 1 on.
fn counter() -> impl FnMut() -> ObjectIdentifier {
    let mut last = 0;
    move || {
        last += 1;
        ObjectIdentifier::new(last, 0)
    }
}

/// The whole file anew: without what earlier changes left in it, and without
/// a password.
pub fn clean(pdf: &Pdf) -> Result<Vec<u8>, String> {
    let mut reserve = counter();
    let mut copy = Copier::new(pdf);
    let mut file = Fresh::new();
    let root = copy.id(pdf.xref().root_id(), &mut reserve).unwrap();
    while let Some((id, val, bytes)) = copy.next(&mut reserve)? {
        file.put(id, val, bytes.as_deref());
    }
    let info = information(pdf).map(|val| {
        let id = reserve();
        file.put(id, val, None);
        id
    });
    Ok(file.finish(root, info))
}

/// What the file says of itself.
fn information(pdf: &Pdf) -> Option<Val> {
    let m = pdf.metadata();
    let mut val = Val::Dict(Vec::new());
    for (key, value) in [
        ("Title", &m.title),
        ("Author", &m.author),
        ("Subject", &m.subject),
        ("Keywords", &m.keywords),
        ("Creator", &m.creator),
        ("Producer", &m.producer),
    ] {
        if let Some(v) = value {
            val.set(key, text(&super::content::pdf_string(v)));
        }
    }
    (val != Val::Dict(Vec::new())).then_some(val)
}

/// A file of only `pages`.
pub fn extract(pdf: &Pdf, pages: &[usize]) -> Result<Vec<u8>, String> {
    if pages.is_empty() {
        return Err("a PDF needs a page".into());
    }
    let mut reserve = counter();
    let mut copy = Copier::new(pdf);
    let mut file = Fresh::new();
    let (root, tree) = (reserve(), reserve());
    copy.only(pdf, pages.iter().copied(), &mut reserve);
    let mut kids = Vec::new();
    let mut fields = Vec::new();
    for i in pages {
        let page = pdf.pages().get(*i).ok_or("the page is gone")?;
        let raw = page.raw();
        let mut val = alone(page);
        copy.translate(&mut val, &mut reserve);
        val.set("Parent", reference(tree));
        let known = raw.obj_id().and_then(|id| copy.ids[&id]);
        let id = known.unwrap_or_else(&mut reserve);
        file.put(id, val, None);
        kids.push(reference(id));
        let annots = raw.get::<Array<'_>>("Annots");
        for r in annots.iter().flat_map(|a| a.raw_iter()) {
            let Some(r) = r.as_obj_ref() else {
                continue;
            };
            // the field it is of, at the top
            let mut at = ObjectIdentifier::from(r);
            let Some(mut d) = pdf.xref().get::<Dict<'_>>(at) else {
                continue;
            };
            if super::write::name_of(&d, "Subtype").as_deref() != Some("Widget") {
                continue;
            }
            for _ in 0..32 {
                let Some(up) = d.get_ref("Parent").map(ObjectIdentifier::from) else {
                    break;
                };
                let Some(above) = pdf.xref().get::<Dict<'_>>(up) else {
                    break;
                };
                (at, d) = (up, above);
            }
            if !fields.contains(&at) {
                fields.push(at);
            }
        }
    }
    let mut catalog = Val::dict([("Type", Val::raw("/Catalog")), ("Pages", reference(tree))]);
    let form = super::content::root(pdf).and_then(|r| r.get::<Dict<'_>>("AcroForm"));
    if let Some(form) = form.filter(|_| !fields.is_empty()) {
        let mut val = Val::from_dict(&form);
        val.remove("XFA");
        val.set(
            "Fields",
            Val::Array(fields.into_iter().map(reference).collect()),
        );
        copy.translate(&mut val, &mut reserve);
        catalog.set("AcroForm", val);
    }
    while let Some((id, val, bytes)) = copy.next(&mut reserve)? {
        file.put(id, val, bytes.as_deref());
    }
    let count = Val::raw(kids.len().to_string());
    file.put(
        tree,
        Val::dict([
            ("Type", Val::raw("/Pages")),
            ("Count", count),
            ("Kids", Val::Array(kids)),
        ]),
        None,
    );
    file.put(root, catalog, None);
    let info = information(pdf).map(|val| {
        let id = reserve();
        file.put(id, val, None);
        id
    });
    Ok(file.finish(root, info))
}
