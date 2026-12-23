//! Embeds the vendored Notepad++ resources and generates Rust constants
//! for every numeric identifier of `menuCmdID.h` and `resource.h`.
//!
//! For Windows it also compiles a resource script into the program: the
//! NotepadEX icon (what Explorer, the taskbar, Alt+Tab and shortcuts show
//! for `notepadex.exe`) and the version information of its Properties.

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

    // The web app links the grammars it fetches on demand into its function
    // table (crates/nex-syntax/src/ondemand.js), so the table must be able
    // to grow.
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg=--growable-table");
    }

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
        ("BITMAPS", "bmp", true),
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

    // the Function List's parser rules (functionList/*.xml)
    writeln!(out, "pub const FUNCTION_LISTS: &[(&str, &str)] = &[").unwrap();
    for f in files
        .iter()
        .filter(|f| ext(f, "xml") && rel(f).starts_with("functionList/"))
    {
        writeln!(
            out,
            "    ({:?}, include_str!({:?})),",
            rel(f).trim_start_matches("functionList/"),
            f.display().to_string()
        )
        .unwrap();
    }
    writeln!(out, "];").unwrap();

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

    // The nativeLang translations and the function lists of the
    // auto-completion, deflated: 10 MB of XML becomes about 2.5 MB in the
    // program, and only what is used is inflated.
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    for (constant, dir) in [("NATIVE_LANGS", "nativeLang"), ("API_LISTS", "APIs")] {
        writeln!(out, "pub const {constant}: &[(&str, &[u8])] = &[").unwrap();
        for f in files
            .iter()
            .filter(|f| ext(f, "xml") && rel(f).starts_with(&format!("{dir}/")))
        {
            let name = f.file_name().unwrap().to_string_lossy().to_string();
            let packed = miniz_oxide::deflate::compress_to_vec(&std::fs::read(f).unwrap(), 9);
            let dest = out_dir.join(format!("{dir}-{name}.deflate"));
            std::fs::write(&dest, packed).unwrap();
            // a function list goes by the name of its language
            let key = if dir == "APIs" {
                name.trim_end_matches(".xml")
            } else {
                &name
            };
            writeln!(
                out,
                "    ({key:?}, include_bytes!({:?})),",
                dest.display().to_string()
            )
            .unwrap();
        }
        writeln!(out, "];").unwrap();
    }

    let dest = out_dir.join("embedded.rs");
    std::fs::write(dest, out).unwrap();

    windows_resources(&manifest);
}

/// The icon and version information of `notepadex.exe`. Icon 1 is the
/// first icon of the program, the one Windows shows for it.
fn windows_resources(manifest: &Path) {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let icon = manifest.join("../../docs/brand/logo/notepadex.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    let icon = icon.canonicalize().unwrap_or(icon);
    // A string of the resource script: backslashes are escapes there.
    let icon = icon
        .display()
        .to_string()
        .trim_start_matches(r"\\?\")
        .replace('\\', "\\\\");
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let part = |name: &str| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(0)
    };
    let numeric = format!(
        "{},{},{},0",
        part("CARGO_PKG_VERSION_MAJOR"),
        part("CARGO_PKG_VERSION_MINOR"),
        part("CARGO_PKG_VERSION_PATCH")
    );
    let script = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"

1 VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "NotepadEX"
      VALUE "FileDescription", "NotepadEX"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "notepadex"
      VALUE "LegalCopyright", "GPL-3.0-or-later"
      VALUE "OriginalFilename", "notepadex.exe"
      VALUE "ProductName", "NotepadEX"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let rc = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("notepadex.rc");
    std::fs::write(&rc, script).unwrap();
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
