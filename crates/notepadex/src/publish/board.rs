//! Drawings on the website: Mermaid, Excalidraw, draw.io and UMLet as SVG,
//! and canvas boards as cards that can be read and clicked.

use super::page::{decode, media, Ctx, Media};
use super::site::{href, slug, Builder, Kind};
use crate::canvas::{self, Node};
use crate::wiki::{Resolver, Target};
use egui::Color32;
use nex_convert::{attr_esc, esc};
use std::fmt::Write;
use std::path::Path;

/// Room around the cards of a board.
const ROOM: f32 = 24.0;

fn hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// The file a card of the board at `from` shows.
fn file_of(file: &str, from: &Path, resolver: &Resolver) -> Option<Target> {
    resolver.resolve_path(file, Some(from)).cloned()
}

/// The files the board `text` shows or links to.
pub fn files<'a>(text: &str, from: &Path, resolver: &'a Resolver) -> Vec<&'a Target> {
    let Ok(board) = canvas::parse(text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for n in &board.nodes {
        match &n.kind {
            canvas::Kind::File { file, .. } => out.extend(resolver.resolve_path(file, Some(from))),
            canvas::Kind::Text { text } => {
                for r in crate::wiki::refs(text) {
                    out.extend(resolver.resolve_ref(&r, Some(from)));
                }
            }
            _ => {}
        }
    }
    out
}

/// The words in a drawing, for the search.
fn words(svg: &str) -> String {
    let Ok(xml) = roxmltree::Document::parse(svg) else {
        return String::new();
    };
    let mut out = String::new();
    for n in xml
        .descendants()
        .filter(|n| n.has_tag_name(("http://www.w3.org/2000/svg", "text")))
    {
        for t in n.descendants().filter(|t| t.is_text()) {
            out.push_str(t.text().unwrap_or(""));
        }
        out.push('\n');
    }
    out
}

impl Builder<'_> {
    /// A Mermaid diagram, for light and for dark pages.
    pub fn mermaid(&mut self, source: &str, ctx: &mut Ctx) -> Result<String, String> {
        let key = format!("mermaid:{source}");
        let made = match self.drawings.get(&key) {
            Some(made) => made.clone(),
            None => {
                let light = crate::md_mermaid::to_svg(source, false);
                let made = light.and_then(|light| {
                    let dark = crate::md_mermaid::to_svg(source, true)?;
                    let n = self.drawings.len() + 1;
                    let words = words(&light);
                    let light = self.add(&format!("assets/diagram-{n}.svg"), light.into_bytes());
                    let dark = self.add(&format!("assets/diagram-{n}-dark.svg"), dark.into_bytes());
                    Ok(vec![(light, words), (dark, String::new())])
                });
                self.drawings.insert(key, made.clone());
                made
            }
        }?;
        let [(light, words), (dark, _)] = made.as_slice() else {
            return Err("the diagram is empty".into());
        };
        ctx.extra.push_str(words);
        let root = &ctx.root;
        Ok(format!(
            "<figure class=\"diagram nx-both\"><a href=\"{root}{light}\"><picture><source srcset=\"{root}{dark}\" media=\"(prefers-color-scheme: dark)\"><img src=\"{root}{light}\" alt=\"Diagram: {}\" loading=\"lazy\"></picture></a></figure>\n",
            attr_esc(words.split_whitespace().collect::<Vec<_>>().join(" ").trim())
        ))
    }

    /// The drawing of page `i`, on its own page or in another.
    pub fn drawing(&mut self, i: usize, ctx: &mut Ctx, own: bool) -> String {
        if self.pages[i].kind == Kind::Canvas {
            return self.canvas(i, ctx);
        }
        let made = self.pictures(i);
        let (title, url) = (self.pages[i].title.clone(), self.pages[i].url.clone());
        let pictures = match made {
            Ok(p) => p,
            Err(e) => {
                let rel = self.pages[i].rel.clone();
                self.warn(format!("{rel}: {e}"));
                return format!("<p><em>[{}]</em></p>\n", esc(&title));
            }
        };
        let mut out = String::new();
        let many = pictures.len() > 1;
        for (k, (file, words)) in pictures.iter().enumerate() {
            if own {
                ctx.extra.push_str(words);
            }
            let to = if own { file } else { &url };
            let name = if many {
                format!("{title} {}", k + 1)
            } else {
                title.clone()
            };
            let _ = writeln!(
                out,
                "<figure class=\"diagram\"><a href=\"{root}{}\"><img src=\"{root}{}\" alt=\"{}\" loading=\"lazy\"></a></figure>",
                attr_esc(&href(to)),
                attr_esc(&href(file)),
                attr_esc(&name),
                root = ctx.root,
            );
        }
        out
    }

    /// The pages of a drawing as SVG: their address and the words in them.
    fn pictures(&mut self, i: usize) -> Result<Vec<(String, String)>, String> {
        let p = &self.pages[i];
        if let Some(made) = self.drawings.get(&p.rel) {
            return made.clone();
        }
        let (rel, kind) = (p.rel.clone(), p.kind);
        let name = slug(super::site::stem(&rel));
        let svgs = match kind {
            Kind::Umlet => {
                nex_umlet::file::parse(&p.text).map(|d| vec![nex_umlet::export::svg(&d, false)])
            }
            _ => crate::diagram::svgs(&p.text, kind == Kind::Drawio),
        };
        let made = svgs.map(|svgs| {
            svgs.into_iter()
                .map(|svg| {
                    let words = words(&svg);
                    let url = self.add(&format!("assets/{name}.svg"), svg.into_bytes());
                    (url, words)
                })
                .collect()
        });
        self.drawings.insert(rel, made.clone());
        made
    }

    /// A canvas: its cards where they are, the lines between them behind.
    fn canvas(&mut self, i: usize, ctx: &mut Ctx) -> String {
        let board = match canvas::parse(&self.pages[i].text) {
            Ok(b) => b,
            Err(e) => {
                let rel = self.pages[i].rel.clone();
                self.warn(format!("{rel}: {e}"));
                return String::new();
            }
        };
        let Some(bounds) = board.bounds() else {
            return "<p>The board is empty.</p>\n".into();
        };
        let from = std::mem::replace(&mut ctx.from, self.pages[i].path.clone());
        let bounds = bounds.expand(ROOM);
        let (w, h) = (bounds.width().ceil(), bounds.height().ceil());
        let mut out = format!(
            "<div class=\"nx-board\" tabindex=\"0\" role=\"group\" aria-label=\"{}\"><div class=\"nx-cards\" style=\"width:{w}px;height:{h}px\">\n",
            attr_esc(&self.pages[i].title)
        );
        // the groups are behind what is in them
        let (groups, cards): (Vec<&Node>, Vec<&Node>) =
            board.nodes.iter().partition(|n| n.is_group());
        for n in groups {
            let label = match &n.kind {
                canvas::Kind::Group { label, .. } => label.clone().unwrap_or_default(),
                _ => String::new(),
            };
            ctx.extra.push_str(&format!("{label}\n"));
            let _ = writeln!(
                out,
                "<div class=\"nx-group\" style=\"{}\"><span>{}</span></div>",
                place(n, bounds),
                esc(&label)
            );
        }
        let _ = writeln!(
            out,
            "<svg class=\"nx-lines\" viewBox=\"{} {} {w} {h}\" width=\"{w}\" height=\"{h}\" aria-hidden=\"true\">",
            bounds.min.x, bounds.min.y
        );
        let mut labels = String::new();
        for e in &board.edges {
            let (Some(a), Some(b)) = (board.node(&e.from), board.node(&e.to)) else {
                continue;
            };
            let auto = canvas::facing(a.rect(), b.rect());
            let (sa, sb) = (e.from_side.unwrap_or(auto.0), e.to_side.unwrap_or(auto.1));
            let c = canvas::curve(
                canvas::anchor(a.rect(), sa),
                sa,
                canvas::anchor(b.rect(), sb),
                sb,
            );
            let color = e.color.as_deref().and_then(canvas::color_of).map(hex);
            let style = color.map_or(String::new(), |c| format!(" style=\"color:{c}\""));
            let _ = write!(
                out,
                "<g{style}><path d=\"M{:.1} {:.1}C{:.1} {:.1} {:.1} {:.1} {:.1} {:.1}\"/>",
                c[0].x, c[0].y, c[1].x, c[1].y, c[2].x, c[2].y, c[3].x, c[3].y
            );
            let mut head = |tip: egui::Pos2, back: egui::Pos2| {
                let d = (tip - back).normalized();
                let side = egui::vec2(-d.y, d.x) * 5.0;
                let base = tip - d * 11.0;
                let (p, q) = (base + side, base - side);
                let _ = write!(
                    out,
                    "<polygon points=\"{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}\"/>",
                    tip.x, tip.y, p.x, p.y, q.x, q.y
                );
            };
            // (an arrow where it goes to, unless the board says otherwise)
            if e.to_end.as_deref() != Some("none") {
                head(c[3], c[2]);
            }
            if e.from_end.as_deref() == Some("arrow") {
                head(c[0], c[1]);
            }
            out.push_str("</g>\n");
            if let Some(l) = e.label.as_deref().filter(|l| !l.trim().is_empty()) {
                let m = canvas::bezier_at(&c, 0.5) - bounds.min;
                ctx.extra.push_str(&format!("{l}\n"));
                let _ = writeln!(
                    labels,
                    "<span class=\"nx-label\" style=\"left:{:.0}px;top:{:.0}px\">{}</span>",
                    m.x,
                    m.y,
                    esc(l)
                );
            }
        }
        out.push_str("</svg>\n");
        for n in cards {
            let inside = self.card(n, ctx);
            let _ = writeln!(
                out,
                "<div class=\"nx-card\" style=\"{}\">{inside}</div>",
                place(n, bounds)
            );
        }
        out.push_str(&labels);
        out.push_str("</div></div>\n");
        ctx.from = from;
        out
    }

    /// What is on a card.
    fn card(&mut self, n: &Node, ctx: &mut Ctx) -> String {
        match &n.kind {
            canvas::Kind::Text { text } => {
                let text = super::site::without_comments(text);
                self.markdown(&text, ctx)
            }
            canvas::Kind::Link { url } => {
                ctx.extra.push_str(&format!("{url}\n"));
                match self.link(url, ctx) {
                    Some(to) => format!("<p><a href=\"{}\">{}</a></p>", attr_esc(&to), esc(url)),
                    None => format!("<p>{}</p>", esc(url)),
                }
            }
            canvas::Kind::File { file, subpath } => {
                let name = file.rsplit('/').next().unwrap_or(file).to_string();
                let Some(target) = file_of(file, &ctx.from.clone(), &self.resolver) else {
                    let rel = self.pages[ctx.page].rel.clone();
                    self.warn(format!("{rel}: {} was not found", decode(file)));
                    return format!("<p>{}</p>", esc(&name));
                };
                let heading = subpath.as_deref().map(|s| s.trim_start_matches('#'));
                let Some(url) = self.address_of(&target, heading, ctx) else {
                    // a note that is not published
                    return String::new();
                };
                let url = attr_esc(&url);
                let Some(&to) = self.page_of.get(&target.path) else {
                    return match media(&url) {
                        Media::Picture => {
                            format!(
                                "<img src=\"{url}\" alt=\"{}\" loading=\"lazy\">",
                                attr_esc(&name)
                            )
                        }
                        Media::Audio => {
                            format!("<audio controls preload=\"none\" src=\"{url}\"></audio>")
                        }
                        Media::Video => {
                            format!("<video controls preload=\"metadata\" src=\"{url}\"></video>")
                        }
                        Media::Other => format!("<p><a href=\"{url}\">{}</a></p>", esc(&name)),
                    };
                };
                let title = format!(
                    "<p class=\"nx-from\"><a href=\"{url}\">{}</a></p>",
                    esc(&self.pages[to].title)
                );
                if self.pages[to].kind == Kind::Canvas {
                    return title;
                }
                format!("{title}{}", self.shown(to, heading, ctx))
            }
            canvas::Kind::Other(_) | canvas::Kind::Group { .. } => String::new(),
        }
    }
}

/// Where a card is on the board, and its colour.
fn place(n: &Node, bounds: egui::Rect) -> String {
    let color = n.color.as_deref().and_then(canvas::color_of).map(hex);
    let color = color.map_or(String::new(), |c| format!(";--card:{c}"));
    format!(
        "left:{:.0}px;top:{:.0}px;width:{:.0}px;height:{:.0}px{color}",
        n.x - bounds.min.x,
        n.y - bounds.min.y,
        n.width,
        n.height
    )
}
