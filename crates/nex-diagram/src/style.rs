//! The style of a draw.io cell: `name;key=value;…`, in its order.

use crate::geom::Color;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style(Vec<(String, Option<String>)>);

/// What the names in a style stand for (draw.io's styles/default.xml).
fn named(name: &str) -> &'static [(&'static str, &'static str)] {
    match name {
        "text" => &[
            ("fillColor", "none"),
            ("strokeColor", "none"),
            ("align", "left"),
            ("verticalAlign", "top"),
        ],
        "edgeLabel" => &[
            ("fillColor", "none"),
            ("strokeColor", "none"),
            ("labelBackgroundColor", "#ffffff"),
            ("fontSize", "11"),
        ],
        "label" => &[
            ("shape", "label"),
            ("fontStyle", "1"),
            ("align", "left"),
            ("verticalAlign", "middle"),
            ("spacing", "2"),
            ("spacingLeft", "52"),
            ("imageWidth", "42"),
            ("imageHeight", "42"),
            ("rounded", "1"),
        ],
        "icon" => &[
            ("shape", "label"),
            ("fontStyle", "1"),
            ("align", "center"),
            ("imageAlign", "center"),
            ("verticalLabelPosition", "bottom"),
            ("verticalAlign", "top"),
            ("spacingTop", "4"),
            ("labelBackgroundColor", "#ffffff"),
            ("imageWidth", "48"),
            ("imageHeight", "48"),
        ],
        "swimlane" => &[
            ("shape", "swimlane"),
            ("fontSize", "12"),
            ("fontStyle", "1"),
            ("startSize", "23"),
        ],
        "group" => &[
            ("verticalAlign", "top"),
            ("fillColor", "none"),
            ("strokeColor", "none"),
            ("gradientColor", "none"),
        ],
        "ellipse" => &[("shape", "ellipse"), ("perimeter", "ellipsePerimeter")],
        "rhombus" => &[("shape", "rhombus"), ("perimeter", "rhombusPerimeter")],
        "triangle" => &[("shape", "triangle"), ("perimeter", "trianglePerimeter")],
        "line" => &[
            ("shape", "line"),
            ("strokeWidth", "4"),
            ("labelBackgroundColor", "#ffffff"),
            ("verticalAlign", "top"),
            ("spacingTop", "8"),
        ],
        "image" => &[
            ("shape", "image"),
            ("labelBackgroundColor", "#ffffff"),
            ("verticalAlign", "top"),
            ("verticalLabelPosition", "bottom"),
        ],
        "arrow" => &[
            ("shape", "arrow"),
            ("edgeStyle", "none"),
            ("fillColor", "#ffffff"),
        ],
        "cloud" => &[("shape", "cloud"), ("perimeter", "ellipsePerimeter")],
        "cylinder" => &[("shape", "cylinder")],
        "hexagon" => &[("shape", "hexagon")],
        "actor" => &[("shape", "actor")],
        _ => &[],
    }
}

impl Style {
    pub fn parse(s: &str) -> Style {
        Style(
            s.split(';')
                .filter(|p| !p.trim().is_empty())
                .map(|p| match p.split_once('=') {
                    Some((k, v)) => (k.trim().to_string(), Some(v.to_string())),
                    None => (p.trim().to_string(), None),
                })
                .collect(),
        )
    }

    /// What the style says, or the names in it.
    pub fn get(&self, key: &str) -> Option<&str> {
        if let Some((_, v)) = self.0.iter().rev().find(|(k, v)| k == key && v.is_some()) {
            return v.as_deref();
        }
        self.0
            .iter()
            .rev()
            .filter(|(_, v)| v.is_none())
            .find_map(|(n, _)| named(n).iter().find(|(k, _)| *k == key).map(|(_, v)| *v))
    }

    /// Whether the style itself has the key.
    pub fn has(&self, key: &str) -> bool {
        self.0.iter().any(|(k, _)| k == key)
    }

    pub fn is(&self, name: &str) -> bool {
        self.0.iter().any(|(k, v)| k == name && v.is_none())
    }

    pub fn num(&self, key: &str) -> Option<f64> {
        let s = self.get(key)?.trim();
        // as parseFloat: what follows the number does not matter
        let end = s
            .find(|c: char| !matches!(c, '0'..='9' | '.' | '-' | '+' | 'e' | 'E'))
            .unwrap_or(s.len());
        s[..end].parse::<f64>().ok().filter(|v| v.is_finite())
    }

    pub fn or(&self, key: &str, default: f64) -> f64 {
        self.num(key).unwrap_or(default)
    }

    pub fn flag(&self, key: &str, default: bool) -> bool {
        match self.get(key) {
            Some(v) => !matches!(v, "0" | "" | "false"),
            None => default,
        }
    }

    /// A colour; `None` in the inside for "none", and outside when the style
    /// does not say.
    pub fn color(&self, key: &str) -> Option<Option<Color>> {
        let v = self.get(key)?;
        if v == "default" || v == "inherit" {
            return None;
        }
        // light-dark(#fff, #000): the light one
        let v = v
            .strip_prefix("light-dark(")
            .and_then(|v| v.split(',').next())
            .unwrap_or(v);
        Some(Color::parse(v))
    }

    pub fn set(&mut self, key: &str, value: Option<&str>) {
        // the last one wins, so only that one stays
        let at = self.0.iter().position(|(k, v)| k == key && v.is_some());
        self.0
            .retain({
                let mut n = 0;
                move |(k, v)| {
                    let same = k == key && v.is_some();
                    n += same as usize;
                    !same || n == 1
                }
            });
        match (at, value) {
            (Some(i), Some(v)) => self.0[i].1 = Some(v.into()),
            (Some(i), None) => {
                self.0.remove(i);
            }
            (None, Some(v)) => self.0.push((key.into(), Some(v.into()))),
            (None, None) => {}
        }
    }
}

impl std::fmt::Display for Style {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        for (k, v) in &self.0 {
            match v {
                Some(v) => write!(f, "{k}={v};")?,
                None => write!(f, "{k};")?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_values() {
        let mut s = Style::parse("ellipse;whiteSpace=wrap;fillColor=none;size=0.5px;image=data:image/png,a=b;");
        assert_eq!(s.get("shape"), Some("ellipse"));
        assert_eq!(s.num("size"), Some(0.5));
        assert_eq!(s.color("fillColor"), Some(None));
        assert_eq!(s.color("strokeColor"), None);
        assert_eq!(s.get("image"), Some("data:image/png,a=b"));
        s.set("fillColor", Some("#ff0000"));
        s.set("dashed", Some("1"));
        s.set("size", None);
        assert_eq!(
            s.to_string(),
            "ellipse;whiteSpace=wrap;fillColor=#ff0000;image=data:image/png,a=b;dashed=1;"
        );
    }
}
