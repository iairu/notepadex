//! Zed theme families (`themes/*.json` of an extension, schema
//! `https://zed.dev/schema/themes/v0.2.0.json`).
//!
//! Only the colours are kept: the style keys with a colour value
//! (`"editor.background": "#282a36ff"`), the first player's cursor and
//! selection, and the syntax colours.

use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

/// A colour with straight (not premultiplied) alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
        Rgba { r, g, b, a: 255 }
    }

    /// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`.
    pub fn parse(text: &str) -> Option<Rgba> {
        let hex = text.trim().strip_prefix('#')?;
        if !hex.is_ascii() {
            return None;
        }
        let digit = |i: usize, n: usize| u8::from_str_radix(&hex[i..i + n], 16).ok();
        let short = |i: usize| digit(i, 1).map(|v| v * 17);
        match hex.len() {
            3 => Some(Rgba::rgb(short(0)?, short(1)?, short(2)?)),
            4 => Some(Rgba {
                r: short(0)?,
                g: short(1)?,
                b: short(2)?,
                a: short(3)?,
            }),
            6 => Some(Rgba::rgb(digit(0, 2)?, digit(2, 2)?, digit(4, 2)?)),
            8 => Some(Rgba {
                r: digit(0, 2)?,
                g: digit(2, 2)?,
                b: digit(4, 2)?,
                a: digit(6, 2)?,
            }),
            _ => None,
        }
    }

    /// This colour painted over an opaque `ground`: the opaque colour that
    /// shows.
    pub fn over(self, ground: Rgba) -> Rgba {
        let a = self.a as u32;
        let mix = |f: u8, g: u8| ((f as u32 * a + g as u32 * (255 - a) + 127) / 255) as u8;
        Rgba::rgb(
            mix(self.r, ground.r),
            mix(self.g, ground.g),
            mix(self.b, ground.b),
        )
    }

    /// Relative luminance, 0 (black) to 1 (white).
    pub fn luminance(self) -> f32 {
        (0.2126 * self.r as f32 + 0.7152 * self.g as f32 + 0.0722 * self.b as f32) / 255.0
    }

    /// Halfway (by `t`) towards `other`.
    pub fn mix(self, other: Rgba, t: f32) -> Rgba {
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgba::rgb(m(self.r, other.r), m(self.g, other.g), m(self.b, other.b))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
}

/// One theme of a family.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeDef {
    pub name: String,
    pub appearance: Appearance,
    /// Style key to colour, as written (alpha kept).
    pub style: BTreeMap<String, Rgba>,
    /// Syntax capture name (`keyword`, `string`...) to its colour.
    pub syntax: BTreeMap<String, Rgba>,
    /// The local player's cursor and selection.
    pub cursor: Option<Rgba>,
    pub selection: Option<Rgba>,
}

/// A theme file: a family of themes, usually a dark and a light one.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeFamily {
    pub name: String,
    pub author: String,
    pub themes: Vec<ThemeDef>,
}

#[derive(Deserialize)]
struct RawFamily {
    name: String,
    #[serde(default)]
    author: String,
    themes: Vec<RawTheme>,
}

#[derive(Deserialize)]
struct RawTheme {
    name: String,
    appearance: String,
    #[serde(default)]
    style: serde_json::Map<String, Value>,
}

impl ThemeFamily {
    pub fn parse(text: &str) -> Result<ThemeFamily, String> {
        let raw: RawFamily = serde_json::from_str(text).map_err(|e| e.to_string())?;
        Ok(ThemeFamily {
            name: raw.name,
            author: raw.author,
            themes: raw.themes.into_iter().map(ThemeDef::from_raw).collect(),
        })
    }
}

impl ThemeDef {
    fn from_raw(raw: RawTheme) -> ThemeDef {
        let mut style = BTreeMap::new();
        let mut syntax = BTreeMap::new();
        let mut cursor = None;
        let mut selection = None;
        for (key, value) in &raw.style {
            match (key.as_str(), value) {
                (_, Value::String(s)) => {
                    if let Some(c) = Rgba::parse(s) {
                        style.insert(key.clone(), c);
                    }
                }
                ("players", Value::Array(players)) => {
                    if let Some(p) = players.first() {
                        let get = |k: &str| p.get(k).and_then(Value::as_str).and_then(Rgba::parse);
                        cursor = get("cursor");
                        selection = get("selection");
                    }
                }
                ("syntax", Value::Object(map)) => {
                    for (name, s) in map {
                        if let Some(c) =
                            s.get("color").and_then(Value::as_str).and_then(Rgba::parse)
                        {
                            syntax.insert(name.clone(), c);
                        }
                    }
                }
                _ => {}
            }
        }
        ThemeDef {
            name: raw.name,
            appearance: if raw.appearance.eq_ignore_ascii_case("light") {
                Appearance::Light
            } else {
                Appearance::Dark
            },
            style,
            syntax,
            cursor,
            selection,
        }
    }

    /// The first of `keys` that the theme sets, painted over `ground`.
    pub fn color_over(&self, keys: &[&str], ground: Rgba) -> Option<Rgba> {
        keys.iter()
            .find_map(|k| self.style.get(*k))
            .map(|c| c.over(ground))
    }

    /// The colour of a syntax capture; `keyword.control` falls back to
    /// `keyword`, as in zedex.
    pub fn syntax_color(&self, capture: &str) -> Option<Rgba> {
        let mut name = capture;
        loop {
            if let Some(c) = self.syntax.get(name) {
                return Some(*c);
            }
            name = &name[..name.rfind('.')?];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_colours() {
        assert_eq!(Rgba::parse("#fff"), Some(Rgba::rgb(255, 255, 255)));
        assert_eq!(Rgba::parse("#282a36"), Some(Rgba::rgb(0x28, 0x2a, 0x36)));
        assert_eq!(Rgba::parse("#28 2a36"), None, "a space is not a hex digit");
        assert_eq!(Rgba::parse("#00000080").unwrap().a, 0x80);
        assert_eq!(Rgba::parse("red"), None);
    }

    #[test]
    fn blends_translucent_colours() {
        let half_white = Rgba::parse("#ffffff80").unwrap();
        assert_eq!(
            half_white.over(Rgba::rgb(0, 0, 0)),
            Rgba::rgb(128, 128, 128)
        );
    }

    #[test]
    fn reads_a_family() {
        let f = ThemeFamily::parse(
            r##"{
  "name": "Fam", "author": "Me",
  "themes": [{
    "name": "Fam Dark", "appearance": "dark",
    "style": {
      "editor.background": "#101010ff",
      "border.disabled": null,
      "accents": ["#ff0000ff"],
      "players": [{"cursor": "#ff00ffff", "selection": "#ff00ff3d"}],
      "syntax": {"keyword": {"color": "#00ff00ff", "font_weight": 700}}
    }
  }]
}"##,
        )
        .unwrap();
        let t = &f.themes[0];
        assert_eq!(t.appearance, Appearance::Dark);
        assert_eq!(t.style["editor.background"], Rgba::rgb(16, 16, 16));
        assert!(!t.style.contains_key("border.disabled"));
        assert_eq!(t.cursor, Some(Rgba::rgb(255, 0, 255)));
        assert_eq!(
            t.syntax_color("keyword.control"),
            Some(Rgba::rgb(0, 255, 0))
        );
        assert_eq!(t.syntax_color("string"), None);
    }
}
