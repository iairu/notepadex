//! The pictures of a document: what kind they are and how large.

use crate::Assets;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpeg,
    Gif,
    Webp,
    Bmp,
    Ico,
    Svg,
}

impl Kind {
    pub fn of(bytes: &[u8]) -> Option<Kind> {
        Some(match bytes {
            [0x89, b'P', b'N', b'G', ..] => Kind::Png,
            [0xff, 0xd8, 0xff, ..] => Kind::Jpeg,
            [b'G', b'I', b'F', b'8', ..] => Kind::Gif,
            [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Kind::Webp,
            [b'B', b'M', ..] => Kind::Bmp,
            [0, 0, 1, 0, ..] => Kind::Ico,
            _ => {
                let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]);
                let head = head.trim_start_matches('\u{feff}').trim_start();
                let svg = head.starts_with("<svg")
                    || ((head.starts_with("<?xml")
                        || head.starts_with("<!--")
                        || head.starts_with("<!DOCTYPE svg"))
                        && head.contains("<svg"));
                if !svg {
                    return None;
                }
                Kind::Svg
            }
        })
    }

    pub fn extension(self) -> &'static str {
        match self {
            Kind::Png => "png",
            Kind::Jpeg => "jpg",
            Kind::Gif => "gif",
            Kind::Webp => "webp",
            Kind::Bmp => "bmp",
            Kind::Ico => "ico",
            Kind::Svg => "svg",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Kind::Png => "image/png",
            Kind::Jpeg => "image/jpeg",
            Kind::Gif => "image/gif",
            Kind::Webp => "image/webp",
            Kind::Bmp => "image/bmp",
            Kind::Ico => "image/x-icon",
            Kind::Svg => "image/svg+xml",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Picture {
    pub kind: Kind,
    pub bytes: Vec<u8>,
    /// Its size in CSS pixels.
    pub width: f32,
    pub height: f32,
}

impl Picture {
    pub fn read(bytes: Vec<u8>) -> Result<Picture, String> {
        let kind = Kind::of(&bytes).ok_or("not a picture NotepadEX can read")?;
        let (width, height) = match kind {
            Kind::Svg => svg_size(&bytes).ok_or("the SVG picture can't be read")?,
            _ => {
                let (w, h) = image::ImageReader::new(std::io::Cursor::new(&bytes))
                    .with_guessed_format()
                    .map_err(|e| e.to_string())?
                    .into_dimensions()
                    .map_err(|e| e.to_string())?;
                (w as f32, h as f32)
            }
        };
        Ok(Picture {
            kind,
            bytes,
            width: width.max(1.0),
            height: height.max(1.0),
        })
    }

    /// As one of the kinds in `kinds`: itself, or drawn as PNG.
    pub fn converted(self, kinds: &[Kind], assets: &Assets) -> Result<Picture, String> {
        if kinds.contains(&self.kind) {
            return Ok(self);
        }
        let bytes = if self.kind == Kind::Svg {
            // twice its size, to be sharp on paper
            (assets.svg_to_png)(&self.bytes, 2.0)?
        } else {
            let image = image::load_from_memory(&self.bytes).map_err(|e| e.to_string())?;
            let mut png = std::io::Cursor::new(Vec::new());
            image
                .write_to(&mut png, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            png.into_inner()
        };
        Ok(Picture {
            kind: Kind::Png,
            bytes,
            ..self
        })
    }
}

/// The size an SVG says it has.
fn svg_size(bytes: &[u8]) -> Option<(f32, f32)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, options).ok()?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return None;
    }
    let side = |name: &str| {
        let v = root.attribute(name)?.trim();
        let digits = v.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        let scale = match &v[digits.len()..] {
            "" | "px" => 1.0,
            "pt" => 4.0 / 3.0,
            "in" => 96.0,
            "cm" => 96.0 / 2.54,
            "mm" => 96.0 / 25.4,
            "em" => 16.0,
            _ => return None,
        };
        digits.parse::<f32>().ok().map(|n| n * scale)
    };
    let view: Vec<f32> = root
        .attribute("viewBox")
        .unwrap_or("")
        .split([' ', ',', '\n'])
        .filter_map(|n| n.parse().ok())
        .collect();
    let view = match view.as_slice() {
        [_, _, w, h] if *w > 0.0 && *h > 0.0 => Some((*w, *h)),
        _ => None,
    };
    Some(match (side("width"), side("height"), view) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some((vw, vh))) => (w, w * vh / vw),
        (None, Some(h), Some((vw, vh))) => (h * vw / vh, h),
        (_, _, Some(v)) => v,
        _ => (300.0, 150.0),
    })
}

/// The pictures of an export, read once each, and what went wrong.
pub(crate) struct Pictures<'a> {
    pub assets: &'a Assets<'a>,
    pub warnings: Vec<String>,
}

impl<'a> Pictures<'a> {
    pub fn new(assets: &'a Assets<'a>) -> Self {
        Pictures {
            assets,
            warnings: Vec::new(),
        }
    }

    pub fn warn(&mut self, line: String) {
        if !self.warnings.contains(&line) {
            self.warnings.push(line);
        }
    }

    /// The picture at `src`, as one of `kinds`.
    pub fn get(&mut self, src: &str, kinds: &[Kind]) -> Option<Picture> {
        let bytes = match self.assets.images.get(src) {
            Some(Ok(b)) => Ok(b.clone()),
            Some(Err(e)) => Err(e.clone()),
            None => Err("not found".into()),
        };
        let picture = bytes
            .and_then(Picture::read)
            .and_then(|p| p.converted(kinds, self.assets));
        match picture {
            Ok(p) => Some(p),
            Err(e) => {
                let name = if src.starts_with("data:") {
                    "a picture"
                } else {
                    src
                };
                self.warn(format!("{name}: {e}"));
                None
            }
        }
    }

    /// The diagram of `source`, as one of `kinds`.
    pub fn diagram(&mut self, source: &str, kinds: &[Kind]) -> Option<Picture> {
        let picture = (self.assets.diagram)(source)
            .and_then(|svg| Picture::read(svg.into_bytes()))
            .and_then(|p| p.converted(kinds, self.assets));
        match picture {
            Ok(p) => Some(p),
            Err(e) => {
                self.warn(format!("a Mermaid diagram: {e}"));
                None
            }
        }
    }

    pub fn math(&mut self, tex: &str, display: bool) -> Option<crate::math::M> {
        match crate::math::from_tex(tex, display) {
            Ok(m) => Some(m),
            Err(e) => {
                self.warn(format!("the formula {tex}: {e}"));
                None
            }
        }
    }
}
