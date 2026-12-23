//! `redraw in.drawio out.excalidraw`: converts a diagram. `out.svg` draws
//! the file instead.

use nex_diagram::model::{Fonts, Model};
use nex_redraw::{convert, Format, Setting};
use std::sync::Arc;

fn format(path: &str) -> Option<Format> {
    let ext = path.rsplit('.').next()?;
    Format::ALL.into_iter().find(|f| f.extension() == ext)
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, to] = &args[..] else {
        return Err("redraw <in> <out>".into());
    };
    let source = std::fs::read_to_string(from).map_err(|e| e.to_string())?;
    let kind = format(from).ok_or("an unknown kind of file")?;
    let fonts: Fonts = Arc::new(nex_diagram::text::Rough);
    let text = match format(to) {
        Some(f) => {
            let set = Setting {
                page: 0,
                fonts: &fonts,
                now: 0.0,
            };
            let done = convert(&source, kind, f, &set)?;
            println!("lost: {:?}", done.lost);
            done.text
        }
        None => match kind {
            Format::Umlet => nex_umlet::export::svg(&nex_umlet::file::parse(&source)?, false),
            Format::Drawio => svg(
                &nex_diagram::drawio::File::parse(&source, fonts.clone())?,
                &fonts,
            ),
            _ => svg(
                &nex_diagram::excalidraw::Scene::parse(&source, fonts.clone())?,
                &fonts,
            ),
        },
    };
    std::fs::write(to, text).map_err(|e| e.to_string())
}

fn svg(m: &dyn Model, fonts: &Fonts) -> String {
    let look = nex_diagram::svg::Look::default();
    nex_diagram::svg::write(m.shapes().iter(), &**fonts, &look).map_or(String::new(), |s| s.0)
}
