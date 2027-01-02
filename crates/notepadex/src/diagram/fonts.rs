//! The fonts of diagrams: loaded when the first one opens, never before.

use crate::umlet::paint::Faces;
use egui::{FontDefinitions, FontFamily};
use nex_diagram::geom::Face;
use nex_diagram::text::{Measure, Rough};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Excalidraw's handwriting.
const HAND: &str = "nex-hand";
/// Arial or what stands for it, as UMLet diagrams have it.
const SANS: &str = "nex-diagram";
const BOLD: &str = "nex-diagram-bold";

/// Adds the handwriting to egui's fonts.
pub fn add_to(defs: &mut FontDefinitions) {
    let rest = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let data = egui::FontData::from_static(nex_diagram::HAND);
    defs.font_data.insert(HAND.into(), Arc::new(data));
    let list = std::iter::once(HAND.to_string()).chain(rest).collect();
    defs.families.insert(FontFamily::Name(HAND.into()), list);
}

/// Which of the diagrams' fonts egui has by now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ready {
    hand: bool,
    sans: bool,
    /// What stands for a font that is not there.
    other: FontFamily,
}

impl Ready {
    pub fn now(ctx: &egui::Context) -> Ready {
        let other = crate::dialog::content_font(ctx, 12.0).family;
        ctx.fonts(|f| {
            let has = |n: &str| {
                let families = &f.definitions().families;
                families.contains_key(&FontFamily::Name(n.into()))
            };
            Ready {
                hand: has(HAND),
                sans: has(SANS),
                other,
            }
        })
    }

    /// The font to draw with, and whether it is bold itself.
    pub fn family(&self, face: Face, bold: bool) -> (FontFamily, bool) {
        match face {
            Face::Hand if self.hand => (FontFamily::Name(HAND.into()), false),
            Face::Sans | Face::Serif if self.sans => {
                let name = if bold { BOLD } else { SANS };
                (FontFamily::Name(name.into()), bold)
            }
            Face::Mono => (FontFamily::Monospace, false),
            _ => (self.other.clone(), false),
        }
    }
}

struct Table {
    font: Arc<egui::FontData>,
    /// The widths of the first characters, at size 1.
    first: Vec<f64>,
    more: Mutex<HashMap<char, f64>>,
    reach: (f64, f64),
}

impl Table {
    fn new(font: Arc<egui::FontData>) -> Option<Table> {
        let mut table = {
            let face = ttf_parser::Face::parse((*font.font).as_ref(), font.index).ok()?;
            let em = f64::from(face.units_per_em());
            Table {
                first: (0..0x250u32)
                    .map(|c| char::from_u32(c).map_or(0.0, |c| width(&face, c)))
                    .collect(),
                more: Mutex::default(),
                reach: (
                    f64::from(face.ascender()) / em,
                    -f64::from(face.descender()) / em,
                ),
                font: font.clone(),
            }
        };
        table.first[..32].fill(0.0);
        Some(table)
    }

    fn advance(&self, c: char) -> f64 {
        if let Some(w) = self.first.get(c as usize) {
            return *w;
        }
        let Ok(mut more) = self.more.lock() else {
            return 0.6;
        };
        *more.entry(c).or_insert_with(|| {
            ttf_parser::Face::parse((*self.font.font).as_ref(), self.font.index)
                .map_or(0.6, |f| width(&f, c))
        })
    }
}

fn width(face: &ttf_parser::Face, c: char) -> f64 {
    let em = f64::from(face.units_per_em());
    match face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g)) {
        Some(w) => f64::from(w) / em,
        // from another font
        None => Rough.advance(c, Face::Sans, false, false),
    }
}

/// How wide text is in the fonts it is drawn with.
pub struct Widths {
    hand: Option<Table>,
    sans: Option<Table>,
    bold: Option<Table>,
    mono: Option<Table>,
}

impl Widths {
    pub fn new(faces: Option<&Faces>) -> Widths {
        let own = FontDefinitions::default();
        let of = |family: FontFamily| {
            let name = own.families.get(&family)?.first()?;
            Table::new(own.font_data.get(name)?.clone())
        };
        let (sans, bold) = match faces {
            Some([a, b]) => (Table::new(a.clone()), Table::new(b.clone())),
            None => (of(FontFamily::Proportional), None),
        };
        Widths {
            hand: Table::new(Arc::new(egui::FontData::from_static(nex_diagram::HAND))),
            sans,
            bold,
            mono: of(FontFamily::Monospace),
        }
    }

    fn table(&self, face: Face, bold: bool) -> Option<&Table> {
        match face {
            Face::Hand => self.hand.as_ref(),
            Face::Mono => self.mono.as_ref(),
            _ if bold && self.bold.is_some() => self.bold.as_ref(),
            _ => self.sans.as_ref(),
        }
    }
}

impl Measure for Widths {
    fn advance(&self, c: char, face: Face, bold: bool, italic: bool) -> f64 {
        match self.table(face, bold) {
            Some(t) => t.advance(c),
            None => Rough.advance(c, face, bold, italic),
        }
    }

    fn reach(&self, face: Face) -> (f64, f64) {
        self.table(face, false)
            .map_or_else(|| Rough.reach(face), |t| t.reach)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_with_the_fonts() {
        let w = Widths::new(None);
        let at = |c, f| w.advance(c, f, false, false);
        for f in [Face::Hand, Face::Sans, Face::Mono] {
            assert!(at('W', f) >= at('i', f), "{f:?}");
            assert!((0.5..1.4).contains(&w.reach(f).0), "{f:?}");
        }
        assert_eq!(at('W', Face::Mono), at('i', Face::Mono));
        // twice: the second time it is remembered
        assert_eq!(at('\u{416}', Face::Hand), at('\u{416}', Face::Hand));
        assert_eq!(at('\n', Face::Sans), 0.0);
    }
}
