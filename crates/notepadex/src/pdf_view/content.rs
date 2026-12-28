//! What a PDF has besides its pages' pictures and text: its table of
//! contents, links, comments and form fields.

use super::look::{Markup, Rgb, Widget};
use super::write::name_of;
use egui::{pos2, Pos2, Rect};
use hayro::hayro_interpret::TransformExt as _;
use hayro::hayro_syntax::object::{
    Array, Dict, MaybeRef, Name, Number, Object, ObjectIdentifier, String as PdfString,
};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, Point};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// The most entries read of anything that is a list or a tree: a damaged
/// file may go on for ever.
const LIMIT: usize = 100_000;
const DEPTH: usize = 32;

/// PDFDocEncoding from 0x80 to 0xA0.
const DOC_ENCODING: [char; 33] = [
    '•', '†', '‡', '…', '—', '–', 'ƒ', '⁄', '‹', '›', '−', '‰', '„', '“', '”', '‘', '’', '‚', '™',
    'ﬁ', 'ﬂ', 'Ł', 'Œ', 'Š', 'Ÿ', 'Ž', 'ı', 'ł', 'œ', 'š', 'ž', '\u{fffd}', '€',
];

/// A PDF text string: UTF-16 or UTF-8 with a byte order mark, or
/// PDFDocEncoding.
pub fn pdf_string(b: &[u8]) -> String {
    let utf16 = |b: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| unit(*c)).collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = b.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, u16::from_be_bytes);
    }
    if let Some(rest) = b.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    b.iter()
        .map(|&c| match c {
            0x80..=0xA0 => DOC_ENCODING[(c - 0x80) as usize],
            c => c as char,
        })
        .collect()
}

/// `/Key` of `d` as text. (A long text may be a stream.)
pub fn text_of(d: &Dict<'_>, key: &str) -> Option<String> {
    match d.get::<Object<'_>>(key)? {
        Object::String(s) => Some(pdf_string(s.as_bytes())),
        Object::Stream(s) => Some(pdf_string(&s.decoded_data().ok()?)),
        Object::Name(n) => Some(pdf_string(n.as_ref())),
        _ => None,
    }
}

pub fn numbers(d: &Dict<'_>, key: &str) -> Vec<f64> {
    d.get::<Array<'_>>(key)
        .map(|a| a.iter::<Number>().map(|n| n.as_f64()).collect())
        .unwrap_or_default()
}

/// A colour of 1, 3 or 4 parts.
pub fn colour_of(parts: &[f64]) -> Option<Rgb> {
    match *parts {
        [g] => Some([g; 3]),
        [r, g, b] => Some([r, g, b]),
        [c, m, y, k] => Some([c, m, y].map(|v| (1.0 - v) * (1.0 - k))),
        _ => None,
    }
}

// ----- places -------------------------------------------------------------------

/// From a page's own coordinates to points from the top left corner of the
/// page as it is shown.
pub fn geometry(page: &Page<'_>) -> Affine {
    page.initial_transform(true).to_kurbo()
}

fn shown(t: Affine, p: Point) -> Pos2 {
    let p = t * p;
    pos2(p.x as f32, p.y as f32)
}

/// The annotation's `/Rect` as it is shown.
fn rect_of(t: Affine, d: &Dict<'_>) -> Option<Rect> {
    let r = numbers(d, "Rect");
    let [a, b, c, d] = r[..] else {
        return None;
    };
    Some(Rect::from_two_pos(
        shown(t, Point::new(a, b)),
        shown(t, Point::new(c, d)),
    ))
}

/// `/QuadPoints` as they are shown.
fn quads_of(t: Affine, d: &Dict<'_>) -> Vec<Rect> {
    numbers(d, "QuadPoints")
        .as_chunks::<8>()
        .0
        .iter()
        .take(LIMIT)
        .map(|q| {
            let points: Vec<Pos2> = q
                .as_chunks::<2>()
                .0
                .iter()
                .map(|[x, y]| shown(t, Point::new(*x, *y)))
                .collect();
            Rect::from_points(&points)
        })
        .collect()
}

/// A place in the document.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub page: usize,
    /// Points from the top of the page as shown, if it says so.
    pub y: Option<f32>,
}

/// Where a link or an entry of the contents leads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Goal {
    Place(Place),
    Url(String),
    NextPage,
    PreviousPage,
    FirstPage,
    LastPage,
}

/// The pages by their object, and the named places.
pub struct Places {
    pages: HashMap<ObjectIdentifier, usize>,
}

impl Places {
    pub fn new(pdf: &Pdf) -> Places {
        Places {
            pages: pdf
                .pages()
                .iter()
                .enumerate()
                .filter_map(|(i, p)| Some((p.raw().obj_id()?, i)))
                .collect(),
        }
    }

    fn explicit(&self, pdf: &Pdf, a: &Array<'_>) -> Option<Place> {
        let mut parts = a.raw_iter();
        let page = match parts.next()? {
            MaybeRef::Ref(r) => *self.pages.get(&r.into())?,
            // a page number: meant for other files, but found in the same
            MaybeRef::NotRef(o) => usize::try_from(o.into_i32()?).ok()?,
        };
        let geometry = geometry(pdf.pages().get(page)?);
        let mut parts = a.iter::<Object<'_>>().skip(1);
        let kind = parts.next().and_then(|o| o.into_name());
        let args: Vec<Option<f64>> = parts.map(|o| o.into_number().map(|n| n.as_f64())).collect();
        let arg = |i: usize| args.get(i).copied().flatten();
        let at = match kind.as_ref().map(|k| k.as_ref()) {
            Some(b"XYZ") => arg(1).map(|top| Point::new(arg(0).unwrap_or(0.0), top)),
            Some(b"FitH" | b"FitBH") => arg(0).map(|top| Point::new(0.0, top)),
            Some(b"FitR") => arg(3).map(|top| Point::new(arg(0).unwrap_or(0.0), top)),
            _ => None,
        };
        Some(Place {
            page,
            y: at.map(|p| shown(geometry, p).y.max(0.0)),
        })
    }

    fn dest(&self, pdf: &Pdf, o: Object<'_>, depth: usize) -> Option<Place> {
        if depth > 4 {
            return None;
        }
        match o {
            Object::Array(a) => self.explicit(pdf, &a),
            Object::Dict(d) => self.dest(pdf, d.get::<Object<'_>>("D")?, depth + 1),
            Object::Name(n) => self.named(pdf, n.as_ref(), depth),
            Object::String(s) => self.named(pdf, s.as_bytes(), depth),
            _ => None,
        }
    }

    fn named(&self, pdf: &Pdf, name: &[u8], depth: usize) -> Option<Place> {
        let root = root(pdf)?;
        if let Some(o) = root
            .get::<Dict<'_>>("Dests")
            .and_then(|d| d.get::<Object<'_>>(name))
        {
            return self.dest(pdf, o, depth + 1);
        }
        let tree = root.get::<Dict<'_>>("Names")?.get::<Dict<'_>>("Dests")?;
        let o = in_name_tree(&tree, name, 0)?;
        self.dest(pdf, o, depth + 1)
    }

    /// What `/Dest` or `/A` of `d` leads to.
    pub fn goal(&self, pdf: &Pdf, d: &Dict<'_>) -> Option<Goal> {
        if let Some(o) = d.get::<Object<'_>>("Dest") {
            return self.dest(pdf, o, 0).map(Goal::Place);
        }
        let action = d.get::<Dict<'_>>("A")?;
        match action.get::<Name<'_>>("S")?.as_ref() {
            b"GoTo" => self
                .dest(pdf, action.get::<Object<'_>>("D")?, 0)
                .map(Goal::Place),
            b"URI" => {
                let uri = action.get::<PdfString<'_>>("URI")?;
                let uri = String::from_utf8_lossy(uri.as_bytes()).trim().to_string();
                let base = root(pdf)
                    .and_then(|r| r.get::<Dict<'_>>("URI"))
                    .and_then(|u| text_of(&u, "Base"))
                    .unwrap_or_default();
                url(&uri, &base).map(Goal::Url)
            }
            b"Named" => match action.get::<Name<'_>>("N")?.as_ref() {
                b"NextPage" => Some(Goal::NextPage),
                b"PrevPage" => Some(Goal::PreviousPage),
                b"FirstPage" => Some(Goal::FirstPage),
                b"LastPage" => Some(Goal::LastPage),
                _ => None,
            },
            // programs, scripts and other files are left alone
            _ => None,
        }
    }
}

/// `uri` as an address the browser or the mail program may open: a file
/// must not start anything else.
pub fn url(uri: &str, base: &str) -> Option<String> {
    let scheme = |u: &str| {
        let head = u.split(['/', '?', '#']).next().unwrap_or("");
        head.split_once(':').map(|(s, _)| s.to_ascii_lowercase())
    };
    let ok = |u: &str| matches!(scheme(u).as_deref(), Some("http" | "https" | "mailto"));
    if uri.is_empty() || uri.chars().any(|c| c.is_control()) {
        return None;
    }
    if scheme(uri).is_some() {
        return ok(uri).then(|| uri.to_string());
    }
    if uri.starts_with("www.") {
        return Some(format!("https://{uri}"));
    }
    let whole = format!("{base}{uri}");
    (!base.is_empty() && ok(&whole)).then_some(whole)
}

pub fn root(pdf: &Pdf) -> Option<Dict<'_>> {
    pdf.xref().get::<Dict<'_>>(pdf.xref().root_id())
}

fn in_name_tree<'a>(node: &Dict<'a>, name: &[u8], depth: usize) -> Option<Object<'a>> {
    if depth > DEPTH {
        return None;
    }
    if let Some(names) = node.get::<Array<'_>>("Names") {
        let mut items = names.iter::<Object<'_>>();
        while let (Some(k), Some(v)) = (items.next(), items.next()) {
            if k.into_string().is_some_and(|k| k.as_bytes() == name) {
                return Some(v);
            }
        }
    }
    for kid in node.get::<Array<'_>>("Kids")?.iter::<Dict<'_>>() {
        if let Some(limits) = kid.get::<Array<'_>>("Limits") {
            let l: Vec<PdfString<'_>> = limits.iter::<PdfString<'_>>().collect();
            if let [low, high] = &l[..] {
                if name < low.as_bytes() || name > high.as_bytes() {
                    continue;
                }
            }
        }
        if let Some(found) = in_name_tree(&kid, name, depth + 1) {
            return Some(found);
        }
    }
    None
}

// ----- the table of contents ----------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub title: String,
    pub depth: usize,
    pub goal: Option<Goal>,
    /// It has entries below it, and shows them to begin with.
    pub parent: bool,
    pub open: bool,
    pub bold: bool,
    pub italic: bool,
}

/// The table of contents (the "outline" or "bookmarks"), from the top.
pub fn outline(pdf: &Pdf, places: &Places) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let first = root(pdf)
        .and_then(|r| r.get::<Dict<'_>>("Outlines"))
        .and_then(|o| o.get_ref("First"));
    // the entries still to come, the next one last
    let mut todo: Vec<(ObjectIdentifier, usize)> =
        first.map(|f| (f.into(), 0)).into_iter().collect();
    while let Some((id, depth)) = todo.pop() {
        if !seen.insert(id) || out.len() >= LIMIT {
            continue;
        }
        let Some(d) = pdf.xref().get::<Dict<'_>>(id) else {
            continue;
        };
        if let Some(next) = d.get_ref("Next") {
            todo.push((next.into(), depth));
        }
        let first = d.get_ref("First");
        if let Some(first) = first {
            if depth < DEPTH {
                todo.push((first.into(), depth + 1));
            }
        }
        let flags = d.get::<i32>("F").unwrap_or(0);
        let title = text_of(&d, "Title").unwrap_or_default();
        out.push(Entry {
            title: title.split_whitespace().collect::<Vec<_>>().join(" "),
            depth,
            goal: places.goal(pdf, &d),
            parent: first.is_some() && depth < DEPTH,
            open: d.get::<i32>("Count").unwrap_or(0) > 0,
            bold: flags & 2 != 0,
            italic: flags & 1 != 0,
        });
    }
    out
}

/// Whether the file asks for its table of contents to be shown.
pub fn wants_outline(pdf: &Pdf) -> bool {
    root(pdf).and_then(|r| name_of(&r, "PageMode")).as_deref() == Some("UseOutlines")
}

// ----- annotations --------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub rects: Vec<Rect>,
    pub goal: Goal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoteKind {
    Mark(Markup),
    /// A sign with a comment.
    Text,
    /// Something another program drew: a shape, a stamp, typed text.
    Other,
}

/// A comment, or a mark that can have one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    /// None: it is not an object of its own and cannot be changed.
    #[serde(with = "super::reader::maybe_id")]
    pub id: Option<ObjectIdentifier>,
    pub page: usize,
    pub kind: NoteKind,
    /// What it calls itself: "Highlight", "Stamp"...
    pub name: String,
    pub rect: Rect,
    /// The pieces of text marked.
    pub quads: Vec<Rect>,
    pub colour: Option<Rgb>,
    pub text: String,
    pub author: String,
    /// "2026-12-24 10:00", or nothing.
    pub date: String,
    #[serde(with = "super::reader::maybe_id")]
    pub reply_to: Option<ObjectIdentifier>,
    /// The file has a picture of it.
    pub drawn: bool,
    /// What was drawn, if it can be drawn anew.
    pub drawing: Option<Box<super::draw::Drawing>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FieldKind {
    Text {
        lines: bool,
        password: bool,
        max: Option<usize>,
        comb: bool,
    },
    Check {
        /// The name of its "on".
        on: String,
    },
    Radio {
        on: String,
    },
    Choice {
        /// What is stored, and what is shown.
        options: Vec<(String, String)>,
        combo: bool,
        /// Something else may be typed.
        edit: bool,
        multi: bool,
        top: usize,
    },
}

/// A form field where a page shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Field {
    #[serde(with = "super::reader::id")]
    pub widget: ObjectIdentifier,
    /// The object that has the value: the widget itself, or one above it.
    #[serde(with = "super::reader::id")]
    pub field: ObjectIdentifier,
    pub kind: FieldKind,
    /// Its label, else its name.
    pub label: String,
    pub rect: Rect,
    pub values: Vec<String>,
    pub read_only: bool,
    pub look: Widget,
}

impl Field {
    pub fn value(&self) -> &str {
        self.values.first().map(String::as_str).unwrap_or("")
    }

    /// Whether a check box or radio button is on.
    pub fn is_on(&self) -> bool {
        matches!(&self.kind, FieldKind::Check { on } | FieldKind::Radio { on } if self.value() == on)
    }
}

/// What a page has on it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Extras {
    pub links: Vec<Link>,
    pub notes: Vec<Note>,
    pub fields: Vec<Field>,
}

const HIDDEN: i32 = 1 << 1;
const NO_VIEW: i32 = 1 << 5;

/// The links, comments and fields of page `index`.
pub fn extras(pdf: &Pdf, places: &Places, index: usize) -> Extras {
    let mut out = Extras::default();
    let Some(page) = pdf.pages().get(index) else {
        return out;
    };
    let Some(annots) = page.raw().get::<Array<'_>>("Annots") else {
        return out;
    };
    let t = geometry(page);
    for a in annots.raw_iter().take(LIMIT) {
        let id = a.as_obj_ref().map(ObjectIdentifier::from);
        let d = match a {
            MaybeRef::Ref(r) => pdf.xref().get::<Dict<'_>>(r.into()),
            MaybeRef::NotRef(o) => o.into_dict(),
        };
        let Some(d) = d else {
            continue;
        };
        let flags = d.get::<i32>("F").unwrap_or(0);
        let hidden = flags & (HIDDEN | NO_VIEW) != 0;
        let Some(rect) = rect_of(t, &d) else {
            continue;
        };
        let kind = name_of(&d, "Subtype").unwrap_or_default();
        match kind.as_str() {
            "Link" if !hidden => {
                if let Some(goal) = places.goal(pdf, &d) {
                    let quads = quads_of(t, &d);
                    // (quads outside the link's own place are to be ignored)
                    let inside = |q: &Rect| rect.expand(1.0).contains_rect(*q);
                    let rects = match !quads.is_empty() && quads.iter().all(inside) {
                        true => quads,
                        false => vec![rect],
                    };
                    out.links.push(Link { rects, goal });
                }
            }
            "Widget" if !hidden => {
                if let Some(f) = id.and_then(|id| field(pdf, id, &d, rect)) {
                    out.fields.push(f);
                }
            }
            "Link" | "Widget" | "Popup" | "" => {}
            _ => {
                let reply_to = d.get_ref("IRT").map(ObjectIdentifier::from);
                if hidden && reply_to.is_none() {
                    continue;
                }
                // "accepted", "marked": the state of a review, not a reply
                if d.contains_key("StateModel") {
                    continue;
                }
                let note = match kind.as_str() {
                    "Highlight" => NoteKind::Mark(Markup::Highlight),
                    "Underline" => NoteKind::Mark(Markup::Underline),
                    "StrikeOut" => NoteKind::Mark(Markup::Strikeout),
                    "Squiggly" => NoteKind::Mark(Markup::Squiggly),
                    "Text" => NoteKind::Text,
                    _ => NoteKind::Other,
                };
                out.notes.push(Note {
                    id,
                    page: index,
                    kind: note,
                    drawing: super::draw::read(&d, &kind, t, rect).map(Box::new),
                    name: kind,
                    rect,
                    quads: match note {
                        NoteKind::Mark(_) => quads_of(t, &d),
                        _ => Vec::new(),
                    },
                    colour: colour_of(&numbers(&d, "C")),
                    text: text_of(&d, "Contents")
                        .unwrap_or_default()
                        .replace("\r\n", "\n")
                        .replace('\r', "\n"),
                    author: text_of(&d, "T").unwrap_or_default(),
                    date: text_of(&d, "M")
                        .or_else(|| text_of(&d, "CreationDate"))
                        .and_then(|s| date(&s))
                        .unwrap_or_default(),
                    reply_to,
                    drawn: d
                        .get::<Dict<'_>>("AP")
                        .is_some_and(|ap| ap.contains_key("N")),
                });
            }
        }
    }
    out
}

/// "D:20261224100000+01'00'" as "2026-12-24 10:00".
fn date(s: &str) -> Option<String> {
    let digits: String = s
        .trim_start_matches("D:")
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let part = |a: usize, b: usize| digits.get(a..b);
    let day = format!("{}-{}-{}", part(0, 4)?, part(4, 6)?, part(6, 8)?);
    Some(match (part(8, 10), part(10, 12)) {
        (Some(h), Some(m)) => format!("{day} {h}:{m}"),
        _ => day,
    })
}

// ----- form fields --------------------------------------------------------------

/// The value of `key` of the field `d`, which may stand further up.
fn inherited<'a>(d: &Dict<'a>, key: &str) -> Option<Object<'a>> {
    let mut d = d.clone();
    for _ in 0..DEPTH {
        if let Some(o) = d.get::<Object<'_>>(key) {
            return Some(o);
        }
        d = d.get::<Dict<'_>>("Parent")?;
    }
    None
}

/// The form of the document.
pub fn acro_form(pdf: &Pdf) -> Option<Dict<'_>> {
    root(pdf)?.get::<Dict<'_>>("AcroForm")
}

fn strings(o: Option<Object<'_>>) -> Vec<String> {
    match o {
        Some(Object::String(s)) => vec![pdf_string(s.as_bytes())],
        Some(Object::Name(n)) => vec![pdf_string(n.as_ref())],
        Some(Object::Stream(s)) => s
            .decoded_data()
            .map(|b| vec![pdf_string(&b)])
            .unwrap_or_default(),
        Some(Object::Array(a)) => a
            .iter::<Object<'_>>()
            .filter_map(|o| o.into_string())
            .map(|s| pdf_string(s.as_bytes()))
            .collect(),
        _ => Vec::new(),
    }
}

/// The name a check box or radio button has for "on".
fn on_state(d: &Dict<'_>) -> Option<String> {
    let normal = d.get::<Dict<'_>>("AP")?.get::<Dict<'_>>("N")?;
    let mut keys: Vec<String> = normal.keys().map(|k| pdf_string(k.as_ref())).collect();
    keys.sort();
    keys.into_iter().find(|k| k != "Off")
}

/// The field that the widget `d` shows. None for signatures and buttons.
fn field(pdf: &Pdf, id: ObjectIdentifier, d: &Dict<'_>, rect: Rect) -> Option<Field> {
    // the object with the name has the value
    let (mut owner, mut owner_id) = (d.clone(), id);
    let mut names = Vec::new();
    let mut at = Some((d.clone(), id));
    for _ in 0..DEPTH {
        let Some((o, o_id)) = at else {
            break;
        };
        if let Some(n) = text_of(&o, "T") {
            if names.is_empty() {
                (owner, owner_id) = (o.clone(), o_id);
            }
            names.push(n);
        }
        at = o
            .get_ref("Parent")
            .map(ObjectIdentifier::from)
            .and_then(|p| Some((pdf.xref().get::<Dict<'_>>(p)?, p)));
    }
    names.reverse();
    let flags = inherited(d, "Ff").and_then(|o| o.into_i32()).unwrap_or(0);
    let flag = |bit: u32| flags & (1 << (bit - 1)) != 0;
    let value = || strings(inherited(&owner, "V"));
    let kind = inherited(d, "FT").and_then(|o| o.into_name())?;
    let (kind, values) = match kind.as_ref() {
        b"Tx" => {
            let max = inherited(d, "MaxLen")
                .and_then(|o| o.into_i32())
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n > 0);
            let (lines, password) = (flag(13), flag(14));
            let kind = FieldKind::Text {
                lines,
                password,
                max,
                comb: flag(25) && max.is_some() && !lines && !password,
            };
            (kind, value())
        }
        // a push button
        b"Btn" if flag(17) => return None,
        b"Btn" => {
            let on = on_state(d).unwrap_or_else(|| "Yes".into());
            // each button says by itself whether it is on
            let state = text_of(d, "AS").or_else(|| value().into_iter().next());
            let kind = match flag(16) {
                true => FieldKind::Radio { on },
                false => FieldKind::Check { on },
            };
            (kind, state.into_iter().collect())
        }
        b"Ch" => {
            let options = match inherited(d, "Opt") {
                Some(Object::Array(a)) => a
                    .iter::<Object<'_>>()
                    .take(LIMIT)
                    .filter_map(|o| match o {
                        Object::Array(pair) => {
                            let s = strings(Some(Object::Array(pair)));
                            let shown = s.get(1).or(s.first())?.clone();
                            Some((s.first()?.clone(), shown))
                        }
                        o => strings(Some(o)).pop().map(|s| (s.clone(), s)),
                    })
                    .collect(),
                _ => Vec::new(),
            };
            let kind = FieldKind::Choice {
                options,
                combo: flag(18),
                edit: flag(18) && flag(19),
                multi: flag(22) && !flag(18),
                top: inherited(d, "TI")
                    .and_then(|o| o.into_i32())
                    .and_then(|n| usize::try_from(n).ok())
                    .unwrap_or(0),
            };
            (kind, value())
        }
        _ => return None,
    };
    let label = inherited(d, "TU")
        .and_then(|o| strings(Some(o)).pop())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| names.join("."));
    Some(Field {
        widget: id,
        field: owner_id,
        kind,
        label,
        rect,
        values,
        read_only: flag(1),
        look: look(pdf, d),
    })
}

/// What a widget looks like, for its new appearance.
pub fn look(pdf: &Pdf, d: &Dict<'_>) -> Widget {
    let r = numbers(d, "Rect");
    let side = |a: usize, b: usize| match (r.get(a), r.get(b)) {
        (Some(a), Some(b)) => (b - a).abs(),
        _ => 0.0,
    };
    let form = acro_form(pdf);
    let mk = d.get::<Dict<'_>>("MK").unwrap_or_default();
    let style = d.get::<Dict<'_>>("BS");
    let border = colour_of(&numbers(&mk, "BC"));
    let mut w = Widget {
        width: side(0, 2),
        height: side(1, 3),
        fill: colour_of(&numbers(&mk, "BG")),
        border,
        border_width: match &style {
            Some(s) => s.get::<f32>("W").map(f64::from).unwrap_or(1.0),
            None => numbers(d, "Border").get(2).copied().unwrap_or(1.0),
        },
        underlined: style.and_then(|s| name_of(&s, "S")).as_deref() == Some("U"),
        colour: "0 g\n".into(),
        align: inherited(d, "Q")
            .or_else(|| form.as_ref()?.get::<Object<'_>>("Q"))
            .and_then(|o| o.into_u8())
            .unwrap_or(0),
        rotation: mk.get::<i32>("R").unwrap_or(0),
        ..Default::default()
    };
    if w.border.is_none() {
        w.border_width = 0.0;
    }
    let da = inherited(d, "DA")
        .and_then(|o| strings(Some(o)).pop())
        .or_else(|| text_of(form.as_ref()?, "DA"))
        .unwrap_or_default();
    let mut operands: Vec<&str> = Vec::new();
    for token in da.split_ascii_whitespace() {
        match token {
            "Tf" => {
                if let [.., font, size] = operands[..] {
                    w.size = size.parse().unwrap_or(0.0);
                    let font = font.trim_start_matches('/');
                    let base = form
                        .as_ref()
                        .and_then(|f| f.get::<Dict<'_>>("DR"))
                        .and_then(|r| r.get::<Dict<'_>>("Font"))
                        .and_then(|f| f.get::<Dict<'_>>(font))
                        .and_then(|f| name_of(&f, "BaseFont"));
                    w.courier = [Some(font.to_string()), base]
                        .iter()
                        .flatten()
                        .any(|n| n.contains("Cour") || n.contains("Mono"));
                }
                operands.clear();
            }
            "g" | "rg" | "k" => {
                let n = match token {
                    "g" => 1,
                    "rg" => 3,
                    _ => 4,
                };
                let numeric = |s: &&str| s.parse::<f64>().is_ok();
                if operands.len() >= n && operands.iter().rev().take(n).all(numeric) {
                    let last = &operands[operands.len() - n..];
                    w.colour = format!("{} {token}\n", last.join(" "));
                }
                operands.clear();
            }
            t => operands.push(t),
        }
    }
    w
}
