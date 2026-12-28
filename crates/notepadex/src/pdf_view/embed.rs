//! Letters for the text of a page that its own fonts lack: a font that has
//! them goes into the file, with only the letters used. What is written with
//! it is text like any other: it can be found, copied and changed again.

use super::write::{num, nums, reference, Update, Val};
use crate::print_pdf::{face, FontFile};
use hayro::hayro_syntax::object::ObjectIdentifier;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

/// A font in the file, and how its letters are written.
pub struct Embedded {
    pub font: ObjectIdentifier,
    /// The code of each letter, and its width in ems.
    pub letters: HashMap<char, (u16, f64)>,
}

/// Puts the letters `chars` of `file` into the PDF. None: the font cannot be
/// embedded.
pub fn embed(u: &mut Update<'_>, file: &FontFile, chars: &[char]) -> Option<Embedded> {
    use rustybuzz::ttf_parser::{RawFace, Tag};
    let f = face(file)?;
    let em = f64::from(f.units_per_em());
    let mut remapper = subsetter::GlyphRemapper::new();
    let mut letters = HashMap::new();
    // by code, so that the file has them in order
    let mut codes: BTreeMap<u16, (char, f64)> = BTreeMap::new();
    for c in chars {
        let glyph = f.glyph_index(*c)?;
        let width = f64::from(f.glyph_hor_advance(glyph).unwrap_or(0)) / em;
        let code = remapper.remap(glyph.0);
        letters.insert(*c, (code, width));
        codes.entry(code).or_insert((*c, width));
    }
    let data: &[u8] = (*file.data).as_ref();
    let part = if file.coords.is_empty() {
        subsetter::subset(data, file.index, &remapper)
    } else {
        let coords: Vec<_> = file
            .coords
            .iter()
            .map(|(tag, v)| (subsetter::Tag::new(tag), *v))
            .collect();
        subsetter::subset_with_variations(data, file.index, &coords, &remapper)
    }
    .ok()?;
    let compact = part.starts_with(b"OTTO");
    let (key, program) = if compact {
        let table = RawFace::parse(&part, 0)
            .ok()?
            .table(Tag::from_bytes(b"CFF "))?;
        let dict = Val::dict([("Subtype", Val::raw("/CIDFontType0C"))]);
        ("FontFile3", u.add_bytes(dict, table))
    } else {
        let dict = Val::dict([("Length1", Val::raw(part.len().to_string()))]);
        ("FontFile2", u.add_bytes(dict, &part))
    };

    let name = f
        .names()
        .into_iter()
        .filter(|n| n.name_id == rustybuzz::ttf_parser::name_id::POST_SCRIPT_NAME)
        .find_map(|n| n.to_string())
        .unwrap_or_else(|| "Font".into());
    // each part of a font has a name of its own: six letters
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (
        &name,
        codes.len(),
        codes.values().map(|c| c.0).collect::<String>(),
    )
        .hash(&mut h);
    let mut n = h.finish();
    let mut tag = String::new();
    for _ in 0..6 {
        tag.push((b'A' + (n % 26) as u8) as char);
        n /= 26;
    }
    let name = Val::name(format!("{tag}+{name}").as_bytes());

    let k = 1000.0 / em;
    let b = f.global_bounding_box();
    let of = |v: i16| f64::from(v) * k;
    let mut flags = 4;
    if f.is_monospaced() {
        flags |= 1;
    }
    if f.is_italic() {
        flags |= 64;
    }
    let descriptor = Val::dict([
        ("Type", Val::raw("/FontDescriptor")),
        ("FontName", name.clone()),
        ("Flags", Val::raw(flags.to_string())),
        (
            "FontBBox",
            nums(&[of(b.x_min), of(b.y_min), of(b.x_max), of(b.y_max)]),
        ),
        ("ItalicAngle", Val::raw(num(f64::from(f.italic_angle())))),
        ("Ascent", Val::raw(num(of(f.ascender())))),
        ("Descent", Val::raw(num(of(f.descender())))),
        (
            "CapHeight",
            Val::raw(num(of(f.capital_height().unwrap_or(f.ascender())))),
        ),
        ("StemV", Val::raw(if f.is_bold() { "140" } else { "80" })),
        (key, reference(program)),
    ]);
    let descriptor = u.add(descriptor);
    let widths = codes
        .iter()
        .flat_map(|(code, (_, w))| [Val::raw(code.to_string()), nums(&[w * 1000.0])])
        .collect();
    let mut below = Val::dict([
        ("Type", Val::raw("/Font")),
        (
            "Subtype",
            Val::raw(if compact {
                "/CIDFontType0"
            } else {
                "/CIDFontType2"
            }),
        ),
        ("BaseFont", name.clone()),
        (
            "CIDSystemInfo",
            Val::dict([
                ("Registry", Val::raw("(Adobe)")),
                ("Ordering", Val::raw("(Identity)")),
                ("Supplement", Val::raw("0")),
            ]),
        ),
        ("FontDescriptor", reference(descriptor)),
        ("W", Val::Array(widths)),
    ]);
    if !compact {
        below.set("CIDToGIDMap", Val::raw("/Identity"));
    }
    let below = u.add(below);
    let map = u.add_bytes(Val::Dict(Vec::new()), to_unicode(&codes).as_bytes());
    let font = u.add(Val::dict([
        ("Type", Val::raw("/Font")),
        ("Subtype", Val::raw("/Type0")),
        ("BaseFont", name),
        ("Encoding", Val::raw("/Identity-H")),
        ("DescendantFonts", Val::Array(vec![reference(below)])),
        ("ToUnicode", reference(map)),
    ]));
    Some(Embedded { font, letters })
}

/// What the codes mean, for searching and copying.
fn to_unicode(codes: &BTreeMap<u16, (char, f64)>) -> String {
    let mut s = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let all: Vec<_> = codes.iter().collect();
    for part in all.chunks(100) {
        let _ = writeln!(s, "{} beginbfchar", part.len());
        for (code, (c, _)) in part {
            let _ = write!(s, "<{code:04X}> <");
            for unit in c.encode_utf16(&mut [0; 2]) {
                let _ = write!(s, "{unit:04X}");
            }
            s.push_str(">\n");
        }
        s.push_str("endbfchar\n");
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s
}
