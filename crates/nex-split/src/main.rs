//! Splits the web app into the part that starts it and parts that load
//! after it (website/build-app.sh, docs/WEB_PARTS.md).
//!
//! ```text
//! nex-split instrument <app.wasm> <out.wasm>
//! nex-split split <linked.wasm> <app.wasm> <profile> <out.wasm> <parts dir>
//! ```

mod data;
mod instrument;
mod module;
mod plan;
mod split;

use std::path::Path;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        ["instrument", app, out] => instrument_file(app, out),
        ["split", linked, app, profile, out, parts] => {
            split_files(linked, app, profile, out, Path::new(parts))
        }
        _ => Err("usage: nex-split instrument <app> <out>, or \
                  nex-split split <linked> <app> <profile> <out> <parts dir>"
            .into()),
    };
    if let Err(e) = done {
        eprintln!("nex-split: {e}");
        std::process::exit(1);
    }
}

fn instrument_file(app: &str, out: &str) -> Result<()> {
    let app = std::fs::read(app)?;
    std::fs::write(out, instrument::instrument(&app)?)?;
    Ok(())
}

fn split_files(linked: &str, app: &str, profile: &str, out: &str, parts: &Path) -> Result<()> {
    let linked = std::fs::read(linked)?;
    let app = std::fs::read(app)?;
    let used = std::fs::read(profile)?;
    let done = split::split(&linked, &app, &used, plan::PART_LIMIT)?;
    println!("nex-split: the largest data that the app keeps, and what uses it");
    for line in &done.kept {
        println!("  {line}");
    }
    let dir = parts.join(&done.id);
    std::fs::create_dir_all(&dir)?;
    let mut later = 0;
    for (n, part) in done.parts.iter().enumerate() {
        std::fs::write(dir.join(format!("{n}.wasm")), &part.wasm)?;
        println!("  part {n}: {:>8} bytes  {}", part.wasm.len(), part.about);
        later += part.wasm.len();
    }
    std::fs::write(out, &done.app)?;
    println!(
        "nex-split: {} bytes before, {} to start with, {later} in {} parts",
        app.len(),
        done.app.len(),
        done.parts.len(),
    );
    Ok(())
}
