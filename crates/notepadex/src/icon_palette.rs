//! The colours of an extension icon theme, read from its own icons.
//!
//! Icon themes have pictures for files and folders only. The other icons of
//! the window (the toolbar, the Function List, state badges...) are drawn
//! in the colours these pictures use, so that all of them look like one set.

use egui::{Color32, ColorImage};
use std::collections::HashMap;

/// The colour families looked for in the icons of a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hue {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
}

const HUES: [Hue; 6] = [
    Hue::Red,
    Hue::Orange,
    Hue::Yellow,
    Hue::Green,
    Hue::Blue,
    Hue::Purple,
];

/// What a toolbar button takes its colour from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Folder,
    Hue(Hue),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// Outlines and everything without a colour of its own.
    pub neutral: Color32,
    pub folder: Color32,
    /// In the order of [`HUES`]; `None` when the theme does not use it.
    hues: [Option<Color32>; 6],
}

/// Fewer icons than this say little about a theme's colours.
const FEWEST: usize = 6;

/// The most a single icon counts for a colour, in pixels.
const PER_ICON: u32 = 120;

/// Contrast an icon needs with the window behind it (WCAG, graphics).
const CONTRAST: f32 = 3.0;

fn hue_of(c: Color32) -> Option<Hue> {
    let [r, g, b, _] = c.to_array().map(|v| v as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    // nearly black, and the bluish grey of text, are no colours
    if max < 0.3 || d / max < 0.32 {
        return None;
    }
    let h = 60.0
        * if max == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
    Some(match h {
        h if h < 14.0 => Hue::Red,
        h if h < 38.0 => Hue::Orange,
        h if h < 68.0 => Hue::Yellow,
        h if h < 168.0 => Hue::Green,
        h if h < 250.0 => Hue::Blue,
        h if h < 335.0 => Hue::Purple,
        _ => Hue::Red,
    })
}

/// How many of the opaque pixels have each colour.
fn colours(img: &ColorImage) -> HashMap<Color32, u32> {
    let mut out = HashMap::new();
    for p in img.pixels().iter().filter(|p| p.a() == 255) {
        *out.entry(*p).or_insert(0) += 1;
    }
    out
}

/// The most used colour; the smaller value of two alike, so that the same
/// theme always gives the same colours.
fn most_used(all: impl Iterator<Item = (Color32, u32)>) -> Option<Color32> {
    all.max_by_key(|(c, n)| (*n, std::cmp::Reverse(c.to_array())))
        .map(|(c, _)| c)
}

fn luminance(c: Color32) -> f32 {
    let [r, g, b, _] = c.to_array().map(|v| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let one = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Color32::from_rgb(one(a.r(), b.r()), one(a.g(), b.g()), one(a.b(), b.b()))
}

/// `c`, moved towards the text colour until it can be seen on `bg`.
fn readable(c: Color32, bg: Color32, text: Color32) -> Color32 {
    (0..=10)
        .map(|i| mix(c, text, i as f32 / 10.0))
        .find(|c| contrast(*c, bg) >= CONTRAST)
        .unwrap_or(text)
}

impl Palette {
    /// The colours of a theme from pictures of its folder and of some of its
    /// file icons, for a window with this background and text colour.
    /// `None` when there are too few of them to tell.
    pub fn read(
        folder: Option<&ColorImage>,
        files: &[ColorImage],
        bg: Color32,
        text: Color32,
    ) -> Option<Palette> {
        if files.len() < FEWEST {
            return None;
        }
        let mut used: HashMap<Color32, u32> = HashMap::new();
        for img in files.iter().chain(folder) {
            for (c, n) in colours(img) {
                *used.entry(c).or_insert(0) += n.min(PER_ICON);
            }
        }
        let total: u32 = used.values().sum();
        if total == 0 {
            return None;
        }
        let of = |h: Option<Hue>| {
            used.iter()
                .map(|(c, n)| (*c, *n))
                .filter(move |(c, _)| hue_of(*c) == h)
        };
        let coloured = total - of(None).map(|(_, n)| n).sum::<u32>();
        // white on coloured plates, or black details, are no outlines
        let neutral = most_used(of(None).filter(|(c, _)| contrast(*c, bg) >= CONTRAST));
        let neutral = neutral.unwrap_or_else(|| mix(text, bg, 0.15));
        let neutral = readable(neutral, bg, text);
        // a theme in one colour has no colours to give
        let mut hues = [None; 6];
        if coloured * 10 >= total {
            hues = HUES.map(|h| {
                let n: u32 = of(Some(h)).map(|(_, n)| n).sum();
                (n * 200 >= total)
                    .then(|| most_used(of(Some(h))))
                    .flatten()
                    .map(|c| readable(c, bg, text))
            });
        }
        let folder = folder
            .and_then(|f| {
                let all = colours(f);
                let vivid = all.iter().filter(|(c, _)| hue_of(**c).is_some());
                most_used(vivid.map(|(c, n)| (*c, *n))).or_else(|| most_used(all.into_iter()))
            })
            .map(|c| readable(c, bg, text));
        let first = |order: [Hue; 3]| order.iter().find_map(|h| hues[*h as usize]);
        let folder = folder
            .or_else(|| first([Hue::Yellow, Hue::Orange, Hue::Blue]))
            .unwrap_or(neutral);
        Some(Palette {
            neutral,
            folder,
            hues,
        })
    }

    pub fn hue(&self, h: Hue) -> Option<Color32> {
        self.hues[h as usize]
    }

    /// The colour of a role; the nearest one the theme has.
    pub fn role(&self, role: Role) -> Color32 {
        let Role::Hue(h) = role else {
            return self.folder;
        };
        let near: [Hue; 3] = match h {
            Hue::Red => [Hue::Red, Hue::Orange, Hue::Purple],
            Hue::Orange => [Hue::Orange, Hue::Yellow, Hue::Red],
            Hue::Yellow => [Hue::Yellow, Hue::Orange, Hue::Green],
            Hue::Green => [Hue::Green, Hue::Blue, Hue::Yellow],
            Hue::Blue => [Hue::Blue, Hue::Purple, Hue::Green],
            Hue::Purple => [Hue::Purple, Hue::Blue, Hue::Red],
        };
        near.iter()
            .find_map(|h| self.hue(*h))
            .unwrap_or(self.neutral)
    }

    /// Gives a Fluent icon of the toolbar the colours of the theme: its
    /// outline the neutral one, its blue part that of the role. An icon
    /// without a blue part is all in the colour of the role.
    pub fn colour_fluent(&self, img: &mut ColorImage, role: Role) {
        let blue = |[r, g, b, a]: [u8; 4]| {
            let (max, min) = (r.max(g).max(b) as f32, r.min(g).min(b) as f32);
            if a == 0 || max == 0.0 {
                0.0
            } else {
                // the blue of the dark icons is the paler one
                ((max - min) / max / 0.6).min(1.0)
            }
        };
        let to = self.role(role);
        let plain: Vec<_> = img
            .pixels()
            .iter()
            .map(|p| p.to_srgba_unmultiplied())
            .collect();
        let two = plain.iter().any(|p| p[3] > 128 && blue(*p) > 0.9);
        for (p, was) in img.pixels_mut().iter_mut().zip(plain) {
            let c = if two {
                mix(self.neutral, to, blue(was))
            } else {
                to
            };
            *p = Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), was[3]);
        }
    }
}

/// The picture of a button that cannot be used now.
pub fn faded(img: &ColorImage) -> ColorImage {
    let mut img = img.clone();
    for p in img.pixels_mut().iter_mut() {
        *p = p.gamma_multiply(0.35);
    }
    img
}

/// Two icons can be told apart: a tenth of what they cover is not alike.
pub fn differ(a: &ColorImage, b: &ColorImage) -> bool {
    let pairs = || a.pixels().iter().zip(b.pixels());
    let far = |a: u8, b: u8| a.abs_diff(b) > 60;
    let covered = pairs().filter(|(a, b)| a.a() > 60 || b.a() > 60).count();
    let other = pairs()
        .filter(|(a, b)| (0..4).any(|i| far(a.to_array()[i], b.to_array()[i])))
        .count();
    other * 10 >= covered.max(1)
}

/// All visible pixels in one colour.
pub fn tint(img: &mut ColorImage, c: Color32) {
    for p in img.pixels_mut().iter_mut() {
        *p = Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), p.a());
    }
}

/// The colour of a toolbar button of Notepad++, by command name.
pub fn role_of(command: &str) -> Role {
    Role::Hue(match command {
        "IDM_FILE_OPEN" | "IDM_VIEW_FILEBROWSER" => return Role::Folder,
        "IDM_FILE_CLOSE"
        | "IDM_FILE_CLOSEALL"
        | "IDM_EDIT_CUT"
        | "IDM_MACRO_STARTRECORDINGMACRO"
        | "IDM_MACRO_STOPRECORDINGMACRO" => Hue::Red,
        "IDM_EDIT_PASTE" | "IDM_EDIT_UNDO" | "IDM_EDIT_REDO" | "IDM_LANG_USER_DLG" => Hue::Orange,
        "IDM_FILE_NEW"
        | "IDM_SEARCH_REPLACE"
        | "IDM_VIEW_INDENT_GUIDE"
        | "IDM_VIEW_DOC_MAP"
        | "IDM_VIEW_MONITORING"
        | "IDM_MACRO_PLAYBACKRECORDEDMACRO"
        | "IDM_MACRO_RUNMULTIMACRODLG" => Hue::Green,
        "IDM_FILE_PRINT"
        | "IDM_VIEW_SYNSCROLLV"
        | "IDM_VIEW_SYNSCROLLH"
        | "IDM_VIEW_ALL_CHARACTERS"
        | "IDM_VIEW_FUNC_LIST" => Hue::Purple,
        _ => Hue::Blue,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Color32 = Color32::WHITE;
    const BLACK: Color32 = Color32::BLACK;

    fn icon(c: Color32) -> ColorImage {
        ColorImage::filled([8, 8], c)
    }

    #[test]
    fn the_colours_of_a_theme() {
        let red = Color32::from_rgb(0xD2, 0x0F, 0x39);
        let blue = Color32::from_rgb(0x1E, 0x66, 0xF5);
        let grey = Color32::from_gray(0x60);
        let files: Vec<_> = [red, blue, blue, grey, grey, grey].map(icon).into();
        let p = Palette::read(Some(&icon(blue)), &files, WHITE, BLACK).unwrap();
        assert_eq!(p.neutral, grey);
        assert_eq!(p.folder, blue);
        assert_eq!(p.role(Role::Hue(Hue::Red)), red);
        // no green: the nearest colour there is
        assert_eq!(p.hue(Hue::Green), None);
        assert_eq!(p.role(Role::Hue(Hue::Green)), blue);
        // one icon says nothing about a theme
        assert_eq!(Palette::read(None, &files[..1], WHITE, BLACK), None);
    }

    #[test]
    fn a_theme_in_one_colour_and_colours_that_cannot_be_seen() {
        let files = vec![icon(WHITE); 8];
        let p = Palette::read(Some(&icon(WHITE)), &files, WHITE, BLACK).unwrap();
        for c in [p.neutral, p.folder, p.role(Role::Hue(Hue::Red))] {
            assert!(contrast(c, WHITE) >= CONTRAST, "{c:?}");
        }
        assert_eq!(p.role(Role::Hue(Hue::Red)), p.neutral);
    }

    #[test]
    fn fluent_icons_keep_their_two_parts() {
        let red = Color32::from_rgb(0xD2, 0x0F, 0x39);
        let grey = Color32::from_gray(0x60);
        let files: Vec<_> = [red, red, red, grey, grey, grey].map(icon).into();
        let p = Palette::read(None, &files, WHITE, BLACK).unwrap();
        let line = Color32::from_gray(0x21);
        for dark in [false, true] {
            let blue = crate::window_prefs::secondary(dark);
            let mut img = ColorImage::new([3, 1], vec![line, blue, Color32::TRANSPARENT]);
            p.colour_fluent(&mut img, Role::Hue(Hue::Red));
            assert_eq!(img.pixels(), [grey, red, Color32::TRANSPARENT]);
        }
        let mut img = ColorImage::new([1, 1], vec![line]);
        p.colour_fluent(&mut img, Role::Hue(Hue::Red));
        assert_eq!(img.pixels(), [red]);
    }
}
