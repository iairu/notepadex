//! OpenType features of the editor's font: ligatures on or off, stylistic
//! sets, slashed zeros and character variants (Preferences > Fonts, or
//! `buffer_font_features` in `settings.json`).
//!
//! egui shapes text with the features a font turns on by itself (`calt`,
//! `liga`...) and has no way to ask for others. So the choice is written
//! into the font as it is loaded, in memory: in the font's `GSUB` table the
//! features turned off are no longer listed, and what the features turned
//! on do becomes part of `calt`, which every shaper applies. The rules of
//! a table run in the order of its lookup list whichever feature asks for
//! them, so the result is the same as with the features turned on.

use std::collections::BTreeMap;

/// The features that make ligatures by themselves in a programming font.
const LIGATURES: [&[u8; 4]; 3] = [b"calt", b"liga", b"clig"];

/// The features asked for: by tag, 0 for off, 1 for on, more for the
/// alternate of that number (`cv05=2`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Features(BTreeMap<[u8; 4], u16>);

impl Features {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn set(&mut self, tag: &str, value: u16) -> Result<(), String> {
        let bytes: [u8; 4] = tag
            .as_bytes()
            .try_into()
            .ok()
            .filter(|b: &[u8; 4]| b.iter().all(u8::is_ascii_alphanumeric))
            .ok_or_else(|| format!("\"{tag}\" is not a feature (four letters or digits)"))?;
        self.0.insert(bytes, value);
        Ok(())
    }

    /// No ligatures, except those of a feature asked for by name.
    pub fn without_ligatures(&mut self) {
        for tag in LIGATURES {
            self.0.entry(*tag).or_insert(0);
        }
    }

    /// Reads a list as typed: `ss01, zero, cv05=2, -calt`. CSS's form is
    /// read too: `"ss01" on, "calt" 0`.
    pub fn parse(text: &str) -> Result<Features, String> {
        let mut out = Features::default();
        for item in text.split([',', ';']) {
            let item = item.replace(['"', '\''], " ").replace('=', " ");
            let mut words = item.split_whitespace();
            let Some(first) = words.next() else {
                continue;
            };
            let (tag, sign) = match (first.strip_prefix('-'), first.strip_prefix('+')) {
                (Some(t), _) => (t, 0),
                (_, Some(t)) => (t, 1),
                _ => (first, 1),
            };
            let value = match words.next() {
                None => sign,
                Some("on" | "true") => 1,
                Some("off" | "false") => 0,
                Some(n) => n
                    .parse()
                    .map_err(|_| format!("\"{n}\" is not a value for {tag}"))?,
            };
            if words.next().is_some() {
                return Err(format!("a comma is missing after {tag}"));
            }
            out.set(tag, value)?;
        }
        Ok(out)
    }
}

// ----- reading a font ---------------------------------------------------------------

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

fn put16(b: &mut Vec<u8>, v: usize) -> Option<()> {
    b.extend(u16::try_from(v).ok()?.to_be_bytes());
    Some(())
}

/// A table of a font file: its tag and its bytes.
type Table<'a> = ([u8; 4], &'a [u8]);

/// The tables of face `index` of a font file: tag and bytes.
fn tables(font: &[u8], index: u32) -> Option<(usize, Vec<Table<'_>>)> {
    let start = if font.get(..4)? == b"ttcf" {
        if index as usize >= u32_at(font, 8)? {
            return None;
        }
        u32_at(font, 12 + 4 * index as usize)?
    } else {
        0
    };
    let version = u32_at(font, start)?;
    let mut out = Vec::new();
    for i in 0..u16_at(font, start + 4)? {
        let r = start + 12 + 16 * i;
        let tag: [u8; 4] = font.get(r..r + 4)?.try_into().ok()?;
        let (at, len) = (u32_at(font, r + 8)?, u32_at(font, r + 12)?);
        out.push((tag, font.get(at..at.checked_add(len)?)?));
    }
    Some((version, out))
}

/// A font file of one face made of `tables` (in the order of their tags).
fn assemble(version: usize, tables: &[([u8; 4], &[u8])]) -> Option<Vec<u8>> {
    let n = tables.len();
    let log = n.checked_ilog2()?;
    let range = 16usize << log;
    let mut out = Vec::new();
    out.extend((version as u32).to_be_bytes());
    for v in [n, range, log as usize, 16 * n - range] {
        put16(&mut out, v)?;
    }
    let mut at = 12 + 16 * n;
    for (tag, data) in tables {
        let sum = data.chunks(4).fold(0u32, |sum, c| {
            let mut word = [0; 4];
            word[..c.len()].copy_from_slice(c);
            sum.wrapping_add(u32::from_be_bytes(word))
        });
        out.extend(tag);
        out.extend(sum.to_be_bytes());
        out.extend(u32::try_from(at).ok()?.to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in tables {
        out.extend(*data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Some(out)
}

// ----- the GSUB table -----------------------------------------------------------------

/// The features a language of a script uses.
struct LangSys {
    required: usize,
    features: Vec<usize>,
}

fn lang_sys(g: &[u8], at: usize) -> Option<LangSys> {
    let n = u16_at(g, at + 4)?;
    Some(LangSys {
        required: u16_at(g, at + 2)?,
        features: (0..n)
            .map(|i| u16_at(g, at + 6 + 2 * i))
            .collect::<Option<_>>()?,
    })
}

struct Script {
    tag: [u8; 4],
    default: Option<LangSys>,
    langs: Vec<([u8; 4], LangSys)>,
}

fn scripts(g: &[u8]) -> Option<Vec<Script>> {
    let list = u16_at(g, 4)?;
    let tag_at = |at: usize| -> Option<[u8; 4]> { g.get(at..at + 4)?.try_into().ok() };
    (0..u16_at(g, list)?)
        .map(|i| {
            let r = list + 2 + 6 * i;
            let s = list + u16_at(g, r + 4)?;
            let default = match u16_at(g, s)? {
                0 => None,
                d => Some(lang_sys(g, s + d)?),
            };
            let langs = (0..u16_at(g, s + 2)?)
                .map(|j| {
                    let r = s + 4 + 6 * j;
                    Some((tag_at(r)?, lang_sys(g, s + u16_at(g, r + 4)?)?))
                })
                .collect::<Option<_>>()?;
            Some(Script {
                tag: tag_at(r)?,
                default,
                langs,
            })
        })
        .collect()
}

/// A feature: its tag, the offset of its parameters in the old table (0
/// for none; the parameters are only names for menus) and its lookups.
struct Feature {
    tag: [u8; 4],
    lookups: Vec<usize>,
}

fn features(g: &[u8]) -> Option<Vec<Feature>> {
    let list = u16_at(g, 6)?;
    (0..u16_at(g, list)?)
        .map(|i| {
            let r = list + 2 + 6 * i;
            let f = list + u16_at(g, r + 4)?;
            Some(Feature {
                tag: g.get(r..r + 4)?.try_into().ok()?,
                lookups: (0..u16_at(g, f + 2)?)
                    .map(|j| u16_at(g, f + 4 + 2 * j))
                    .collect::<Option<_>>()?,
            })
        })
        .collect()
}

/// Makes alternate `n` the first one in the "one of several" lookups
/// (type 3) among `lookups`, since a feature that is on takes the first.
fn choose_alternate(g: &mut [u8], lookups: &[usize], n: usize) -> Option<()> {
    let list = u16_at(g, 8)?;
    let mut done = std::collections::BTreeSet::new();
    for &l in lookups {
        let lookup = list + u16_at(g, list + 2 + 2 * l)?;
        for i in 0..u16_at(g, lookup + 4)? {
            let mut sub = lookup + u16_at(g, lookup + 6 + 2 * i)?;
            let mut kind = u16_at(g, lookup)?;
            if kind == 7 {
                // an extension: the lookup is further away
                kind = u16_at(g, sub + 2)?;
                sub += u32_at(g, sub + 4)?;
            }
            if kind != 3 {
                continue;
            }
            for j in 0..u16_at(g, sub + 4)? {
                let set = sub + u16_at(g, sub + 6 + 2 * j)?;
                if !done.insert(set) {
                    continue;
                }
                if n <= u16_at(g, set)? {
                    let from = set + 2 * n;
                    g.copy_within(from..from + 2, set + 2);
                } else {
                    // no such alternate: the character stays as it is
                    g.get_mut(set..set + 2)?.fill(0);
                }
            }
        }
    }
    Some(())
}

/// `gsub` with `want` built in: `None` when there is nothing to change or
/// the table is not one this reads.
fn rewrite_gsub(gsub: &[u8], want: &Features) -> Option<Vec<u8>> {
    let mut g = gsub.to_vec();
    let header = match u32_at(&g, 0)? {
        0x0001_0000 => 10,
        0x0001_0001 => 14,
        _ => return None,
    };
    let mut feats = features(&g)?;
    let mut scripts = scripts(&g)?;
    let value = |tag: &[u8; 4]| want.0.get(tag).copied();
    if !feats.iter().any(|f| value(&f.tag).is_some()) {
        return None;
    }
    for f in &feats {
        if let Some(n @ 2..) = value(&f.tag) {
            choose_alternate(&mut g, &f.lookups, n as usize)?;
        }
    }

    // each language: what is off leaves its list, and what is on joins its
    // `calt`, a feature of its own where another language needs another
    let old = feats.len();
    let systems = scripts.iter_mut().flat_map(|s| {
        s.default
            .iter_mut()
            .chain(s.langs.iter_mut().map(|l| &mut l.1))
    });
    for sys in systems {
        sys.features
            .retain(|&f| feats.get(f).is_some_and(|f| value(&f.tag) != Some(0)));
        let on: Vec<usize> = sys
            .features
            .iter()
            .copied()
            .filter(|&f| value(&feats[f].tag).is_some())
            .collect();
        if on.is_empty() {
            continue;
        }
        let calt = |f: &usize| feats[*f].tag == *b"calt";
        let mut lookups: Vec<usize> = on
            .iter()
            .chain(sys.features.iter().filter(|f| calt(f)))
            .flat_map(|&f| feats[f].lookups.iter().copied())
            .collect();
        lookups.sort_unstable();
        lookups.dedup();
        sys.features.retain(|f| !calt(f));
        let at = match (old..feats.len()).find(|&f| feats[f].lookups == lookups) {
            Some(f) => f,
            None => {
                feats.push(Feature {
                    tag: *b"calt",
                    lookups,
                });
                feats.len() - 1
            }
        };
        sys.features.push(at);
    }

    let mut script_list = Vec::new();
    put16(&mut script_list, scripts.len())?;
    let mut bodies = Vec::new();
    let first = 2 + 6 * scripts.len();
    for s in &scripts {
        script_list.extend(s.tag);
        put16(&mut script_list, first + bodies.len())?;
        let mut head = Vec::new();
        let mut body = Vec::new();
        let head_len = 4 + 6 * s.langs.len();
        let mut add = |sys: &LangSys| -> Option<usize> {
            let at = head_len + body.len();
            put16(&mut body, 0)?;
            put16(&mut body, sys.required)?;
            put16(&mut body, sys.features.len())?;
            for &f in &sys.features {
                put16(&mut body, f)?;
            }
            Some(at)
        };
        let default = match &s.default {
            Some(sys) => add(sys)?,
            None => 0,
        };
        put16(&mut head, default)?;
        put16(&mut head, s.langs.len())?;
        for (tag, sys) in &s.langs {
            let at = add(sys)?;
            head.extend(tag);
            put16(&mut head, at)?;
        }
        bodies.extend(head);
        bodies.extend(body);
    }
    script_list.extend(bodies);

    // the features keep their numbers: the variations of a variable font
    // go by them
    let mut feature_list = Vec::new();
    put16(&mut feature_list, feats.len())?;
    let mut bodies = Vec::new();
    let first = 2 + 6 * feats.len();
    for f in &feats {
        feature_list.extend(f.tag);
        put16(&mut feature_list, first + bodies.len())?;
        put16(&mut bodies, 0)?;
        put16(&mut bodies, f.lookups.len())?;
        for &l in &f.lookups {
            put16(&mut bodies, l)?;
        }
    }
    feature_list.extend(bodies);

    // the new lists go right after the header, the rest moves along: the
    // offsets in it count from the tables they are in
    let moved = script_list.len() + feature_list.len();
    let mut out = g[..4].to_vec();
    put16(&mut out, header)?;
    put16(&mut out, header + script_list.len())?;
    put16(&mut out, u16_at(&g, 8)? + moved)?;
    if header == 14 {
        let at = match u32_at(&g, 10)? {
            0 => 0,
            v => v + moved,
        };
        out.extend(u32::try_from(at).ok()?.to_be_bytes());
    }
    out.extend(script_list);
    out.extend(feature_list);
    out.extend(g.get(header..)?);
    Some(out)
}

/// Face `index` of `font` with `want` built in, as a font file of its own.
/// `None` when the font has none of the features, or cannot be changed.
pub fn apply(font: &[u8], index: u32, want: &Features) -> Option<Vec<u8>> {
    if want.is_empty() {
        return None;
    }
    let (version, mut tables) = tables(font, index)?;
    let slot = tables.iter().position(|(tag, _)| tag == b"GSUB")?;
    let gsub = rewrite_gsub(tables[slot].1, want)?;
    // the signature is of the file as it was
    tables[slot].1 = &gsub;
    tables.retain(|(tag, _)| tag != b"DSIG");
    assemble(version, &tables)
}

/// Does face `index` of `font` draw glyphs in colour?
pub fn has_colour(font: &[u8], index: u32) -> bool {
    tables(font, index).is_some_and(|(_, t)| {
        t.iter()
            .any(|(tag, _)| matches!(tag, b"COLR" | b"CBDT" | b"sbix"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_are_read_as_typed() {
        let f = Features::parse("ss01, zero; cv05=2, -calt").unwrap();
        assert_eq!(
            f,
            Features::parse("\"ss01\" on, 'zero' 1, cv05 2, calt off").unwrap()
        );
        assert_eq!(f.0[b"cv05"], 2);
        assert_eq!(f.0[b"calt"], 0);
        assert!(Features::parse(" , ").unwrap().is_empty());
        for wrong in ["ligatures", "ss01 zero", "ss1", "cv05=x", "ss01 1 2"] {
            assert!(Features::parse(wrong).is_err(), "{wrong}");
        }
        // off, but not the ligatures asked for by name
        let mut f = Features::parse("calt").unwrap();
        f.without_ligatures();
        assert_eq!((f.0[b"calt"], f.0[b"liga"]), (1, 0));
    }

    fn builtin(name: &str) -> Vec<u8> {
        egui::FontDefinitions::default().font_data[name]
            .bytes()
            .to_vec()
    }

    /// The glyphs and advances of `text`.
    fn shape(font: &[u8], text: &str, features: &[rustybuzz::Feature]) -> Vec<(u32, i32)> {
        let face = rustybuzz::Face::from_slice(font, 0).expect("a font");
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(text);
        let out = rustybuzz::shape(&face, features, buffer);
        out.glyph_infos()
            .iter()
            .zip(out.glyph_positions())
            .map(|(i, p)| (i.glyph_id, p.x_advance))
            .collect()
    }

    /// A font with features built in shapes as the font does when the
    /// shaper is asked for them.
    #[test]
    fn built_in_features_do_what_asking_for_them_does() {
        let text = "fi fl 1/2 0123 a1 Office \"quoted\" (abc) 4th";
        let mut changed = 0;
        for name in ["Ubuntu-Light", "Hack"] {
            let font = builtin(name);
            let plain = shape(&font, text, &[]);
            for list in [
                "-liga",
                "tnum",
                "sups",
                "sinf",
                "salt",
                "ss01",
                "tnum, -liga, sups",
            ] {
                let want = Features::parse(list).unwrap();
                let asked: Vec<rustybuzz::Feature> = want
                    .0
                    .iter()
                    .map(|(tag, v)| {
                        rustybuzz::Feature::new(ttf_parser::Tag::from_bytes(tag), *v as u32, ..)
                    })
                    .collect();
                let asked = shape(&font, text, &asked);
                match apply(&font, 0, &want) {
                    Some(new) => assert_eq!(shape(&new, text, &[]), asked, "{name}: {list}"),
                    None => assert_eq!(plain, asked, "{name}: {list}"),
                }
                changed += usize::from(asked != plain);
            }
        }
        assert!(changed >= 6, "only {changed} lists changed anything");
    }

    #[test]
    fn a_numbered_alternate_becomes_the_first() {
        // one lookup of type 3: glyph 5 can be 7, 8 or 9 (feature cv01)
        let b = |v: &[u16]| -> Vec<u8> { v.iter().flat_map(|n| n.to_be_bytes()).collect() };
        // (put together by hand: script list at 10, feature list at 30,
        // lookup list at 44)
        let mut g = [
            &b(&[1, 0, 10, 30, 44])[..],
            &b(&[1])[..],
            b"latn",
            &b(&[8, 4, 0, 0, 0xFFFF, 1, 0])[..],
        ]
        .concat();
        assert_eq!(g.len(), 30);
        g.extend(b(&[1]));
        g.extend(b"cv01");
        g.extend(b(&[8, 0, 1, 0]));
        assert_eq!(g.len(), 44);
        // lookup list, lookup, subtable, coverage, alternate set
        g.extend(b(&[1, 4, 3, 0, 1, 8, 1, 16, 1, 8, 1, 1, 5]));
        let set = 44 + 4 + 8 + 8;
        g.truncate(set);
        g.extend(b(&[3, 7, 8, 9, 1, 1, 5]));

        let out = rewrite_gsub(&g, &Features::parse("cv01=3").unwrap()).unwrap();
        let old = features(&out).unwrap();
        assert_eq!(old.len(), 2);
        assert_eq!((&old[1].tag, &old[1].lookups[..]), (b"calt", &[0][..]));
        let s = scripts(&out).unwrap();
        assert_eq!(s[0].default.as_ref().unwrap().features, [0, 1]);
        let moved = out.len() - g.len();
        assert_eq!(u16_at(&out, 8), Some(44 + moved));
        assert_eq!(u16_at(&out, set + moved + 2), Some(9));
        // no fourth alternate: none at all
        let out = rewrite_gsub(&g, &Features::parse("cv01=4").unwrap()).unwrap();
        assert_eq!(u16_at(&out, set + out.len() - g.len()), Some(0));
    }

    #[test]
    fn broken_and_unrelated_fonts_are_left_alone() {
        let want = Features::parse("tnum").unwrap();
        assert!(apply(b"", 0, &want).is_none());
        assert!(apply(b"not a font at all", 0, &want).is_none());
        let font = builtin("Ubuntu-Light");
        assert!(apply(&font, 0, &Features::default()).is_none());
        assert!(apply(&font, 0, &Features::parse("cv99").unwrap()).is_none());
        for cut in [20, 200, font.len() / 2] {
            let _ = apply(&font[..cut], 0, &want);
        }
        assert!(!has_colour(&font, 0));
    }
}
