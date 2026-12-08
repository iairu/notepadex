//! Embeds the vendored Notepad++ resources and generates Rust constants
//! for every numeric identifier of `menuCmdID.h` and `resource.h`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.join("../../resources/npp");
    println!("cargo:rerun-if-changed={}", root.display());

    let mut files = Vec::new();
    collect(&root, &mut files);
    let rel = |p: &Path| {
        p.strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/")
    };
    let ext = |p: &Path, e: &str| p.extension().is_some_and(|x| x == e);

    let mut out = String::new();
    for (name, e, binary) in [
        ("HEADERS", "h", false),
        ("SCRIPTS", "rc", false),
        ("ICONS", "ico", true),
    ] {
        let ty = if binary { "&[u8]" } else { "&str" };
        let mac = if binary {
            "include_bytes"
        } else {
            "include_str"
        };
        writeln!(out, "pub const {name}: &[(&str, {ty})] = &[").unwrap();
        for f in files.iter().filter(|f| ext(f, e)) {
            writeln!(
                out,
                "    ({:?}, {mac}!({:?})),",
                rel(f),
                f.display().to_string()
            )
            .unwrap();
        }
        writeln!(out, "];").unwrap();
    }

    let mut defs = nex_rc::Defines::new();
    for name in ["resource.h", "menuCmdID.h"] {
        defs.load(&std::fs::read_to_string(root.join(name)).unwrap());
    }
    writeln!(out, "#[allow(dead_code)]\npub mod cmd {{").unwrap();
    for name in defs.names() {
        if !(name.starts_with("IDM_") || name.starts_with("IDC_") || name.starts_with("IDD_")) {
            continue;
        }
        if let Some(v) = defs.int(name) {
            writeln!(out, "    pub const {name}: i32 = {v};").unwrap();
        }
    }
    writeln!(out, "}}").unwrap();

    let dest = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("embedded.rs");
    std::fs::write(dest, out).unwrap();
}
