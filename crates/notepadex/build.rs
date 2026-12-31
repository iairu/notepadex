//! Embeds the vendored Notepad++ resources and generates Rust constants
//! for every numeric identifier of `menuCmdID.h` and `resource.h`.
//!
//! For Windows it also compiles a resource script into the program: the
//! NotepadEX icon (what Explorer, the taskbar, Alt+Tab and shortcuts show
//! for `notepadex.exe`), its manifest and the version information of its Properties.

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
    // program, and only what is used is inflated. Each has a function that
    // gives it: the web app loads later what no function of its start gives
    // (docs/WEB_PARTS.md).
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    for (constant, dir) in [("NATIVE_LANGS", "nativeLang"), ("API_LISTS", "APIs")] {
        writeln!(
            out,
            "pub static {constant}: &[(&str, fn() -> &'static [u8])] = &["
        )
        .unwrap();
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
                "    ({key:?}, || include_bytes!({:?})),",
                dest.display().to_string()
            )
            .unwrap();
        }
        writeln!(out, "];").unwrap();
    }

    own_texts(&manifest, &out_dir, &mut out);
    help_book(&manifest, &out_dir, &mut out);

    let dest = out_dir.join("embedded.rs");
    std::fs::write(dest, out).unwrap();

    windows_resources(&manifest);
}

/// NotepadEX's own translations (`resources/notepadex/lang/<code>.json`, the
/// English text and its translation): the English texts of all of them, once,
/// under "en", and for each language the translations in the same order, empty
/// where it has none. `\0` is between two of them.
fn own_texts(manifest: &Path, out_dir: &Path, out: &mut String) {
    let dir = manifest.join("../../resources/notepadex/lang");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files = Vec::new();
    collect(&dir, &mut files);
    files.retain(|f| f.extension().is_some_and(|e| e == "json"));
    let mut languages = std::collections::BTreeMap::new();
    for f in files {
        let code = f.file_stem().unwrap().to_string_lossy().to_string();
        let text = std::fs::read_to_string(&f).unwrap();
        let texts: std::collections::BTreeMap<String, String> =
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        languages.insert(code, texts);
    }
    let english: std::collections::BTreeSet<&String> =
        languages.values().flat_map(|t| t.keys()).collect();
    let mut packed = vec![(
        "en".to_string(),
        english.iter().map(|e| e.as_str()).collect::<Vec<_>>(),
    )];
    for (code, texts) in &languages {
        let translated = english
            .iter()
            .map(|e| texts.get(*e).map_or("", String::as_str));
        packed.push((code.clone(), translated.collect()));
    }
    writeln!(
        out,
        "pub static OWN_TEXTS: &[(&str, fn() -> &'static [u8])] = &["
    )
    .unwrap();
    for (code, texts) in packed {
        let bytes = miniz_oxide::deflate::compress_to_vec(texts.join("\0").as_bytes(), 9);
        let dest = out_dir.join(format!("lang-{code}.deflate"));
        std::fs::write(&dest, bytes).unwrap();
        writeln!(
            out,
            "    ({code:?}, || include_bytes!({:?})),",
            dest.display().to_string()
        )
        .unwrap();
    }
    writeln!(out, "];").unwrap();
}

/// The Help Book (src/help): the pages of the documentation in each language,
/// in the order of `nav.mjs`, deflated together, and their pictures. Each page
/// is `\u{1}key\n` and its HTML. The web app gets the English pages and the
/// names and sizes of the pictures only, and loads the rest from the website
/// (website/tools/help-pages.mjs writes the same pages for it).
fn help_book(manifest: &Path, out_dir: &Path, out: &mut String) {
    let docs = manifest.join("../../website/content/docs");
    let pictures = manifest.join("../../website/static/docs-img");
    let nav = docs.join("nav.mjs");
    for p in [&docs, &pictures] {
        println!("cargo:rerun-if-changed={}", p.display());
    }
    let mut keys = vec!["index".to_string()];
    let nav = std::fs::read_to_string(&nav).unwrap();
    for line in nav.lines().filter(|l| l.contains("slug:")) {
        // { slug: "search", pages: ["find-and-replace", "find-in-files"] },
        let mut names = line.split('"').skip(1).step_by(2);
        let section = names.next().expect("a section's slug");
        // the program makes its own (src/help/reference.rs)
        if section == "reference" {
            continue;
        }
        keys.push(section.to_string());
        keys.extend(names.map(|p| format!("{section}/{p}")));
    }
    let web = std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32");
    let mut folders: Vec<PathBuf> = std::fs::read_dir(&docs)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("index.html").is_file())
        .collect();
    folders.sort();
    let mut languages: Vec<(String, String)> = Vec::new();
    for folder in folders {
        let code = folder.file_name().unwrap().to_string_lossy().to_string();
        if web && code != "en" {
            continue;
        }
        let mut text = String::new();
        for key in &keys {
            let file = folder.join(format!("{key}.html"));
            // a page without a translation is shown in English
            if code != "en" && !file.is_file() {
                continue;
            }
            let page = std::fs::read_to_string(&file)
                .unwrap_or_else(|e| panic!("{}: {e}", file.display()))
                .replace("\r\n", "\n");
            text.push_str(&format!("\u{1}{key}\n{page}"));
        }
        languages.push((code, text));
    }
    let used = |name: &str| {
        let picture = format!("/docs-img/{name}\"");
        languages.iter().any(|(_, text)| text.contains(&picture))
    };
    writeln!(
        out,
        "/// Name, width, height and bytes (none in the web app).\n\
         pub const HELP_PICTURES: &[(&str, u32, u32, &[u8])] = &["
    )
    .unwrap();
    let mut files = Vec::new();
    collect(&pictures, &mut files);
    for f in files {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        if !used(&name) {
            continue;
        }
        let bytes = std::fs::read(&f).unwrap();
        let (w, h) = webp_size(&bytes).unwrap_or_else(|| panic!("{name}: not a WebP picture"));
        let data = if web {
            "&[]".to_string()
        } else {
            format!("include_bytes!({:?})", f.display().to_string())
        };
        writeln!(out, "    ({name:?}, {w}, {h}, {data}),").unwrap();
    }
    writeln!(out, "];").unwrap();
    writeln!(
        out,
        "/// The pages by language (English only in the web app).\n\
         pub static HELP_PAGES: &[(&str, fn() -> &'static [u8])] = &["
    )
    .unwrap();
    for (code, text) in &languages {
        let dest = out_dir.join(format!("help-{code}.deflate"));
        let bytes = miniz_oxide::deflate::compress_to_vec(text.as_bytes(), 9);
        std::fs::write(&dest, bytes).unwrap();
        writeln!(
            out,
            "    ({code:?}, || include_bytes!({:?})),",
            dest.display().to_string()
        )
        .unwrap();
    }
    writeln!(out, "];").unwrap();
}

/// Width and height from the header of a WebP picture.
fn webp_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.get(..4)? != b"RIFF" || b.get(8..12)? != b"WEBP" {
        return None;
    }
    let le = |at: usize, n: usize| -> Option<u32> {
        let bytes = b.get(at..at + n)?;
        Some(bytes.iter().rev().fold(0, |v, x| v << 8 | *x as u32))
    };
    match b.get(12..16)? {
        b"VP8X" => Some((1 + le(24, 3)?, 1 + le(27, 3)?)),
        b"VP8L" => {
            let v = le(21, 4)?;
            Some((1 + (v & 0x3fff), 1 + (v >> 14 & 0x3fff)))
        }
        b"VP8 " => Some((le(26, 2)? & 0x3fff, le(28, 2)? & 0x3fff)),
        _ => None,
    }
}

/// The icon, manifest and version information of `notepadex.exe`. Icon 1 is
/// the first icon of the program, the one Windows shows for it. The manifest
/// asks for version 6 of the common controls, as Notepad++'s does: boxes of
/// the system look as in other programs, and there are task dialogs. It also
/// says that the program knows Windows 10 and 11, as Notepad++'s does: only
/// then a window inside another one can be a layered one, which
/// src/npp/ink_window.rs needs. And it says that the program draws for the
/// DPI of each screen itself (src/sharpness.rs): from the start of the process
/// on, before anything that is loaded into it could decide otherwise, and
/// Windows never stretches its windows.
fn windows_resources(manifest: &Path) {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let brand = manifest.join("../../docs/brand");
    let icon = |id: &str, file: &str| {
        let icon = brand.join(file);
        println!("cargo:rerun-if-changed={}", icon.display());
        let icon = icon
            .canonicalize()
            .unwrap_or_else(|e| panic!("{}: {e}", icon.display()));
        // A string of the resource script: backslashes are escapes there.
        let icon = icon
            .display()
            .to_string()
            .trim_start_matches(r"\\?\")
            .replace('\\', "\\\\");
        format!("{id} ICON \"{icon}\"\n")
    };
    let mut icons = icon("1", "logo/notepadex.ico");
    // The icons of files (src/file_type_icons.rs): the general one, and those
    // of the types that have their own.
    icons += &icon("100", "logo/notepadex-file.ico");
    let types = brand.join("file-icons/types.tsv");
    println!("cargo:rerun-if-changed={}", types.display());
    for line in std::fs::read_to_string(&types).unwrap().lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split('\t');
        let (id, key) = (fields.next().unwrap(), fields.next().unwrap());
        icons += &icon(id, &format!("file-icons/{key}.ico"));
    }
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let part = |name: &str| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(0)
    };
    // Windows Installer does not put a file in place of one with the same
    // number: 0.6.16-dev is 0.6.15.1, after 0.6.15 and before 0.6.16.
    let (patch, last) = match part("CARGO_PKG_VERSION_PATCH") {
        patch @ 1..
            if !std::env::var("CARGO_PKG_VERSION_PRE")
                .unwrap_or_default()
                .is_empty() =>
        {
            (patch - 1, 1)
        }
        patch => (patch, 0),
    };
    let numeric = format!(
        "{},{},{patch},{last}",
        part("CARGO_PKG_VERSION_MAJOR"),
        part("CARGO_PKG_VERSION_MINOR")
    );
    let script = format!(
        r#"#pragma code_page(65001)
{icons}
1 24
BEGIN
  "<?xml version=""1.0"" encoding=""UTF-8"" standalone=""yes""?>"
  "<assembly xmlns=""urn:schemas-microsoft-com:asm.v1"" manifestVersion=""1.0"">"
  "<dependency><dependentAssembly><assemblyIdentity type=""win32"" "
  "name=""Microsoft.Windows.Common-Controls"" version=""6.0.0.0"" "
  "processorArchitecture=""*"" publicKeyToken=""6595b64144ccf1df"" language=""*""/>"
  "</dependentAssembly></dependency>"
  "<compatibility xmlns=""urn:schemas-microsoft-com:compatibility.v1""><application>"
  "<supportedOS Id=""{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}""/>"
  "</application></compatibility>"
  "<application xmlns=""urn:schemas-microsoft-com:asm.v3""><windowsSettings>"
  "<dpiAware xmlns=""http://schemas.microsoft.com/SMI/2005/WindowsSettings"">true/pm</dpiAware>"
  "<dpiAwareness xmlns=""http://schemas.microsoft.com/SMI/2016/WindowsSettings"">PerMonitorV2, PerMonitor</dpiAwareness>"
  "</windowsSettings></application></assembly>"
END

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
