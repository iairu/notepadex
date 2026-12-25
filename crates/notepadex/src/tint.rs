//! Diagrams in the colours of the theme. A file keeps the colours it has:
//! only the screen shows others, so the same diagram looks as ever in
//! draw.io, Excalidraw or UMLet, exported and printed.
//!
//! White becomes the editor's background and black its text, and what is
//! between them lies between those two. A red becomes the theme's red, a
//! blue its blue. What was lighter than something else stays nearer to the
//! background, so text stays readable on what it is written on.

use crate::theme::EditorColors;
use egui::Color32;

/// The hues colours are sorted by, in OKLCH degrees: red, orange, yellow,
/// green, cyan, blue, violet and pink.
const HUES: [f32; 8] = [27.0, 60.0, 100.0, 145.0, 200.0, 262.0, 303.0, 350.0];
/// A theme's colour this far from a hue is still its colour for it.
const NEAR: f32 = 24.0;
/// The chroma of a strong colour: themes with paler ones make diagrams
/// paler.
const STRONG: f32 = 0.19;
/// What has less chroma is a grey.
const GREY: f32 = 0.035;

/// What a theme makes of each of [`HUES`]: how far it turns them, and how
/// strong its colours are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hues([(f32, f32); 8]);

impl Default for Hues {
    fn default() -> Self {
        Hues([(0.0, 1.0); 8])
    }
}

impl Hues {
    /// From the colours of a theme: the first of `lists` that has one for a
    /// hue decides, by the colour used most.
    pub fn of(lists: &[Vec<[u8; 3]>]) -> Hues {
        let lists: Vec<Vec<(Lch, usize)>> = lists.iter().map(|l| counted(l)).collect();
        let found = HUES.map(|h| {
            lists.iter().find_map(|l| {
                l.iter()
                    .filter(|(c, _)| turn(h, c.h).abs() <= NEAR)
                    .min_by(|(a, n), (b, m)| {
                        let far = |c: &Lch| turn(h, c.h).abs();
                        m.cmp(n).then(far(a).total_cmp(&far(b)))
                    })
                    .map(|(c, _)| (turn(h, c.h), (c.c / STRONG).clamp(0.35, 1.0)))
            })
        });
        // a hue the theme lacks is as strong as the ones it has
        let known: Vec<f32> = found.iter().flatten().map(|f| f.1).collect();
        let usual = if known.is_empty() {
            1.0
        } else {
            known.iter().sum::<f32>() / known.len() as f32
        };
        Hues(found.map(|f| f.unwrap_or((0.0, usual))))
    }

    /// The turn and the strength for hue `h`, between those of the two
    /// hues around it.
    fn at(&self, h: f32) -> (f32, f32) {
        let n = HUES.len();
        let k = (0..n).rev().find(|k| HUES[*k] <= h).unwrap_or(n - 1);
        let next = (k + 1) % n;
        let room = (HUES[next] - HUES[k]).rem_euclid(360.0);
        let t = (h - HUES[k]).rem_euclid(360.0) / room;
        let (a, b) = (self.0[k], self.0[next]);
        (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
    }
}

/// The colours that are no greys, and how often each is there.
fn counted(list: &[[u8; 3]]) -> Vec<(Lch, usize)> {
    let mut count = std::collections::BTreeMap::<[u8; 3], usize>::new();
    for c in list {
        *count.entry(*c).or_default() += 1;
    }
    count
        .into_iter()
        .map(|(c, n)| (Lab::of(c).lch(), n))
        .filter(|(c, _)| c.c > GREY)
        .collect()
}

/// From hue `a` to `b`, the short way.
fn turn(a: f32, b: f32) -> f32 {
    (b - a + 180.0).rem_euclid(360.0) - 180.0
}

/// The colours diagrams are shown in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint(Option<Shades>);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shades {
    ink: [u8; 3],
    paper: [u8; 3],
    hues: Hues,
    /// Bends the way from ink to paper, so that the lines in the middle
    /// stay clear of the paper.
    bend: f32,
}

impl Tint {
    /// The diagram's own colours.
    pub const OWN: Tint = Tint(None);

    pub fn new(colors: &EditorColors, hues: Hues) -> Tint {
        let three = |c: Color32| [c.r(), c.g(), c.b()];
        let (ink, paper) = (three(colors.fg), three(colors.bg));
        if ink == [0; 3] && paper == [255; 3] {
            // black on white, as diagrams are
            return Tint::OWN;
        }
        let (from, to) = (Lab::of(ink).l, Lab::of(paper).l);
        let bend = if to < from {
            1.8
        } else {
            // a middle tone keeps its lightness
            let t = ((0.6 - from) / (to - from).max(0.01)).clamp(0.01, 1.0);
            (t.ln() / 0.6f32.ln()).clamp(1.0, 2.2)
        };
        Tint(Some(Shades {
            ink,
            paper,
            hues,
            bend,
        }))
    }

    /// Whether diagrams look as they do elsewhere.
    pub fn is_own(&self) -> bool {
        self.0.is_none()
    }

    /// How a colour of the file is shown: red, green, blue, opacity.
    pub fn rgba(&self, c: [u8; 4]) -> [u8; 4] {
        let Some(s) = &self.0 else {
            return c;
        };
        let [r, g, b, a] = c;
        let [r, g, b] = s.shade([r, g, b]);
        [r, g, b, a]
    }

    pub fn color(&self, c: [u8; 4]) -> Color32 {
        let [r, g, b, a] = self.rgba(c);
        Color32::from_rgba_unmultiplied(r, g, b, a)
    }

    pub fn ink(&self) -> Color32 {
        self.color([0, 0, 0, 255])
    }

    pub fn paper(&self) -> Color32 {
        self.color([255; 4])
    }
}

impl Shades {
    fn shade(&self, c: [u8; 3]) -> [u8; 3] {
        match c {
            // (Excalidraw's black)
            [0, 0, 0] | [0x1e, 0x1e, 0x1e] => return self.ink,
            [255, 255, 255] => return self.paper,
            _ => {}
        }
        let from = Lab::of(c);
        let Lch { c: chroma, h } = from.lch();
        let t = from.l.clamp(0.0, 1.0).powf(self.bend);
        let (ink, paper) = (Lab::of(self.ink), Lab::of(self.paper));
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let (by, strength) = self.hues.at(h);
        // greys have the cast of the theme's text and ground, a red has not
        let grey = (1.0 - chroma / 0.1).max(0.0);
        // pale fills would be lost on a dark ground
        let more = if paper.l < ink.l {
            1.0 + 0.8 * grey
        } else {
            1.0
        };
        let (sin, cos) = (h + by).to_radians().sin_cos();
        let chroma = chroma * strength * more;
        let at = |k: f32| Lab {
            l: mix(ink.l, paper.l),
            a: mix(ink.a, paper.a) * grey + chroma * k * cos,
            b: mix(ink.b, paper.b) * grey + chroma * k * sin,
        };
        // as strong as a screen can show it at this lightness
        let (mut low, mut high) = (0.0, 1.0);
        if at(1.0).fits() {
            low = 1.0;
        } else {
            for _ in 0..8 {
                let k = (low + high) / 2.0;
                if at(k).fits() {
                    low = k;
                } else {
                    high = k;
                }
            }
        }
        at(low).rgb()
    }
}

/// A colour in OKLab, where equal steps look equal.
#[derive(Clone, Copy, Debug)]
struct Lab {
    l: f32,
    a: f32,
    b: f32,
}

#[derive(Clone, Copy, Debug)]
struct Lch {
    c: f32,
    /// In degrees, from 0 to 360.
    h: f32,
}

impl Lab {
    fn of(c: [u8; 3]) -> Lab {
        let [r, g, b] = c.map(|v| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        Lab {
            l: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            a: 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            b: 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        }
    }

    fn lch(self) -> Lch {
        Lch {
            c: self.a.hypot(self.b),
            h: self.b.atan2(self.a).to_degrees().rem_euclid(360.0),
        }
    }

    fn linear(self) -> [f32; 3] {
        let Lab { l, a, b } = self;
        let x = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let y = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let z = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        [
            4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z,
            -1.268_438 * x + 2.609_757_4 * y - 0.341_319_4 * z,
            -0.004_196_086_3 * x - 0.703_418_6 * y + 1.707_614_7 * z,
        ]
    }

    fn fits(self) -> bool {
        self.linear().iter().all(|v| (-0.002..=1.002).contains(v))
    }

    fn rgb(self) -> [u8; 3] {
        self.linear().map(|v| {
            let v = v.clamp(0.0, 1.0);
            let v = if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            (v * 255.0).round() as u8
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Mode, Theme, Tone};

    fn colors(fg: u32, bg: u32) -> EditorColors {
        let rgb = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
        EditorColors {
            fg: rgb(fg),
            bg: rgb(bg),
            ..Theme::new(Mode::Light).editor
        }
    }

    /// Catppuccin Frappé and Latte.
    fn frappe() -> Tint {
        let hues = Hues::of(&[vec![
            [0xe7, 0x82, 0x84],
            [0xa6, 0xd1, 0x89],
            [0xe5, 0xc8, 0x90],
            [0x8c, 0xaa, 0xee],
        ]]);
        Tint::new(&colors(0xc6d0f5, 0x303446), hues)
    }

    fn latte() -> Tint {
        let hues = Hues::of(&[vec![
            [0xd2, 0x0f, 0x39],
            [0x40, 0xa0, 0x2b],
            [0xdf, 0x8e, 0x1d],
            [0x1e, 0x66, 0xf5],
        ]]);
        Tint::new(&colors(0x4c4f69, 0xeff1f5), hues)
    }

    fn hex(v: u32) -> [u8; 4] {
        [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]
    }

    fn lab(t: &Tint, v: u32) -> Lab {
        let [r, g, b, _] = t.rgba(hex(v));
        Lab::of([r, g, b])
    }

    #[test]
    fn black_and_white_are_the_themes() {
        for (t, ink, paper) in [
            (frappe(), 0xc6d0f5, 0x303446),
            (latte(), 0x4c4f69, 0xeff1f5),
        ] {
            assert_eq!(t.rgba(hex(0)), hex(ink));
            assert_eq!(t.rgba(hex(0x1e1e1e)), hex(ink));
            assert_eq!(t.rgba(hex(0xffffff)), hex(paper));
            // how much shows through stays
            assert_eq!(t.rgba([0xff, 0, 0, 77])[3], 77);
        }
        let plain = Tint::new(&Theme::new(Mode::Light).editor, Hues::default());
        assert!(plain.is_own());
        assert_eq!(plain.rgba(hex(0xe03131)), hex(0xe03131));
        let black = Theme::new(Mode::Dark(Tone::Black)).editor;
        assert!(!Tint::new(&black, Hues::default()).is_own());
    }

    #[test]
    fn hues_become_the_themes() {
        for t in [frappe(), latte()] {
            for (from, hue) in [
                (0xe03131, 27.0),
                (0xb85450, 27.0),
                (0x2f9e44, 145.0),
                (0x1971c2, 262.0),
            ] {
                let c = lab(&t, from).lch();
                assert!(turn(hue, c.h).abs() < 25.0, "{from:06x}: {c:?}");
                assert!(c.c > 0.04, "{from:06x}: {c:?}");
            }
        }
        // the theme's own red
        let red = lab(&frappe(), 0xe03131).lch().h;
        let theirs = Lab::of([0xe7, 0x82, 0x84]).lch().h;
        assert!(turn(red, theirs).abs() < 6.0, "{red} {theirs}");
    }

    #[test]
    fn lines_and_text_stay_readable() {
        for t in [frappe(), latte()] {
            let (ink, paper) = (lab(&t, 0).l, lab(&t, 0xffffff).l);
            // draw.io's fills with their lines, and Excalidraw's
            for (fill, line) in [
                (0xdae8fc, 0x6c8ebf),
                (0xd5e8d4, 0x82b366),
                (0xffe6cc, 0xd79b00),
                (0xf8cecc, 0xb85450),
                (0xe1d5e7, 0x9673a6),
                (0xa5d8ff, 0x1971c2),
                (0xffff00, 0x000000),
            ] {
                let (fill, line) = (lab(&t, fill).l, lab(&t, line).l);
                assert!((fill - ink).abs() > 0.3, "text on {fill}");
                assert!((line - paper).abs() > 0.12, "{line} on {paper}");
                assert!((line - fill).abs() > 0.08, "{line} on {fill}");
            }
        }
    }
}
