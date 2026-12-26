//! `convert INPUT OUTPUT`: converts between Markdown, Word, EPUB and HTML.
//! Pictures are read from beside the input and written beside the output.
//! There are no Mermaid diagrams here, the program draws them.

use nex_convert::{export, import, markdown, Assets, Format};
use std::collections::HashMap;
use std::error::Error;
use std::path::Path;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output] = args.as_slice() else {
        return Err("usage: convert INPUT OUTPUT".into());
    };
    let (from, to) = (Path::new(input), Path::new(output));
    let dir = |p: &Path| p.parent().unwrap_or(Path::new("")).to_path_buf();
    let bytes = std::fs::read(from)?;
    let Some(format) = Format::of_name(input) else {
        let doc = markdown::read(&String::from_utf8_lossy(&bytes));
        let images: HashMap<_, _> = doc
            .image_sources()
            .into_iter()
            .map(|s| {
                let read = std::fs::read(dir(from).join(&s)).map_err(|e| e.to_string());
                (s, read)
            })
            .collect();
        let assets = Assets {
            images: &images,
            diagram: &|_| Err("diagrams are not drawn here".into()),
            svg_to_png: &|_, _| Err("SVG is not drawn here".into()),
            to_png: &|_| Err("pictures are not converted here".into()),
            fallback_title: "Untitled",
            now: "2026-01-01T00:00:00Z",
        };
        let format = Format::of_name(output).ok_or("write .docx, .epub or .html")?;
        let out = export(&doc, format, &assets)?;
        for w in out.warnings {
            eprintln!("{w}");
        }
        std::fs::write(to, out.bytes)?;
        return Ok(());
    };
    let import = import(&bytes, format)?;
    std::fs::write(to, import.to_markdown(&|name| name.to_string()))?;
    for (name, bytes) in &import.media {
        std::fs::write(dir(to).join(name), bytes)?;
    }
    Ok(())
}
