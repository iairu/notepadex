//! Packs the tables of the grammars (see crates/nex-tables).
//!
//! The crates of the grammars compile their C code themselves, tables and
//! all. The desktop program does not use that code, so the linker leaves it
//! out. In its place this compiles the same C code without the tables,
//! which go into the program deflated (src/packed.rs).
//!
//! The web app uses the crates' own code: it is deflated as a whole when it
//! is downloaded.

use std::collections::HashMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// The directory of a grammar in its crate, where that is not `src`.
const DIRS: &[(&str, &str)] = &[
    ("tree_sitter_fsharp::LANGUAGE_FSHARP", "fsharp/src"),
    (
        "tree_sitter_md::INLINE_LANGUAGE",
        "tree-sitter-markdown-inline/src",
    ),
    ("tree_sitter_md::LANGUAGE", "tree-sitter-markdown/src"),
    ("tree_sitter_ocaml::LANGUAGE_OCAML", "grammars/ocaml/src"),
    ("tree_sitter_php::LANGUAGE_PHP", "php/src"),
    ("tree_sitter_php::LANGUAGE_PHP_ONLY", "php_only/src"),
    ("tree_sitter_typescript::LANGUAGE_TSX", "tsx/src"),
    (
        "tree_sitter_typescript::LANGUAGE_TYPESCRIPT",
        "typescript/src",
    ),
    ("tree_sitter_xml::LANGUAGE_XML", "xml/src"),
];

fn main() {
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/grammars.rs");
    println!("cargo:rerun-if-changed=../../Cargo.lock");
    if var("CARGO_CFG_TARGET_ARCH") == "wasm32" {
        return;
    }
    assert_eq!(
        var("CARGO_CFG_TARGET_ENDIAN"),
        "little",
        "the packed tables"
    );
    // tests/packed.rs has the crates' own code too, and some names in the
    // scanners are global: the linker may take either, they are the same
    match (
        var("CARGO_CFG_TARGET_ENV").as_str(),
        var("CARGO_CFG_TARGET_OS").as_str(),
    ) {
        ("msvc", _) => println!("cargo:rustc-link-arg-tests=/FORCE:MULTIPLE"),
        (_, "linux") => println!("cargo:rustc-link-arg-tests=-Wl,-z,muldefs"),
        _ => {}
    }
    let out = PathBuf::from(var("OUT_DIR"));
    let source = std::fs::read_to_string("src/grammars.rs").unwrap();
    let grammars = grammars(&source, std::env::var_os("CARGO_FEATURE_FULL").is_some());
    let packages = packages(&var("TARGET"));

    // on as many threads as Cargo has jobs
    let next = AtomicUsize::new(0);
    let made = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..var("NUM_JOBS").parse().unwrap_or(1) {
            s.spawn(|| {
                while let Some(name) = grammars.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let grammar = Grammar::make(name, &packages, &out);
                    made.lock().unwrap().push(grammar);
                }
            });
        }
    });
    let mut made = made.into_inner().unwrap();
    made.sort_by(|a, b| a.name.cmp(&b.name));

    let mut code = String::from("extern \"C\" {\n");
    for g in &made {
        writeln!(code, "    fn {}(tables: Tables) -> *const ();", g.function).unwrap();
    }
    let count = made.len();
    writeln!(
        code,
        "}}\n\npub(super) static GRAMMARS: [Packed; {count}] = ["
    )
    .unwrap();
    for g in &made {
        writeln!(
            code,
            "    Packed {{ name: {:?}, function: {}, tables: include_bytes!({:?}), \
             sizes: {:?}, language: OnceLock::new() }},",
            g.name,
            g.function,
            g.tables.display().to_string(),
            g.sizes
        )
        .unwrap();
    }
    code.push_str("];\n");
    std::fs::write(out.join("packed.rs"), code).unwrap();

    cc::Build::new()
        .objects(made.iter().flat_map(|g| &g.objects))
        .compile("nex-grammars");
}

/// The grammars that src/grammars.rs names: every `lang!(crate::LANGUAGE)`.
fn grammars(source: &str, full: bool) -> Vec<String> {
    let core = source.split("full_grammars! {").next().unwrap_or("");
    let source = if full { source } else { core };
    let mut names: Vec<String> = source
        .split("lang!(tree_sitter_")
        .skip(1)
        .map(|s| format!("tree_sitter_{}", s.split(')').next().unwrap()))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The directories of the crates of the grammars, by name. Cargo has
/// downloaded them for this very build.
fn packages(target: &str) -> HashMap<String, PathBuf> {
    let metadata = |more: &[&str]| {
        Command::new(std::env::var_os("CARGO").unwrap())
            .args(["metadata", "--format-version", "1", "--locked"])
            .args(["--filter-platform", target])
            .args(more)
            .output()
            .expect("cargo metadata")
    };
    let mut output = metadata(&["--offline"]);
    if !output.status.success() {
        // a crate that only another part of the workspace needs is missing
        output = metadata(&[]);
    }
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "cargo metadata: {error}");
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let packages = json["packages"].as_array().unwrap().iter();
    packages
        .filter_map(|p| {
            let manifest = Path::new(p["manifest_path"].as_str()?);
            Some((p["name"].as_str()?.to_string(), manifest.parent()?.into()))
        })
        .collect()
}

struct Grammar {
    /// As in src/grammars.rs: `tree_sitter_rust::LANGUAGE`.
    name: String,
    /// The C function that returns the language.
    function: String,
    objects: Vec<PathBuf>,
    /// The file with the packed tables.
    tables: PathBuf,
    sizes: Vec<usize>,
}

impl Grammar {
    fn make(name: &str, packages: &HashMap<String, PathBuf>, out: &Path) -> Grammar {
        let package = name.split("::").next().unwrap().replace('_', "-");
        let package = packages
            .get(&package)
            .unwrap_or_else(|| panic!("{package}: not a package of the workspace"));
        let dir = DIRS.iter().find(|d| d.0 == name).map_or("src", |d| d.1);
        let dir = package.join(dir);
        let file = dir.join("parser.c");
        println!("cargo:rerun-if-changed={}", dir.display());
        let source =
            std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        let parser =
            nex_tables::read::parser(&source).unwrap_or_else(|e| panic!("{}: {e}", file.display()));

        // a name of its own: the crate's code has the functions too
        let function = format!("nex_{}", parser.function);
        let out = out.join(&function);
        std::fs::create_dir_all(&out).unwrap();
        let code = out.join("parser.c");
        std::fs::write(&code, parser.code).unwrap();
        let mut build = cc::Build::new();
        build
            .std("c11")
            .include(&dir)
            .out_dir(&out)
            .warnings(false)
            .cargo_metadata(false)
            // not for other programs to call
            .define("TREE_SITTER_HIDE_SYMBOLS", None)
            .define(&parser.function, function.as_str())
            .file(code);
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            build.flag("-utf-8");
        }
        for part in ["create", "destroy", "scan", "serialize", "deserialize"] {
            let part = format!("{}_external_scanner_{part}", parser.function);
            build.define(&part, format!("nex_{part}").as_str());
        }
        let scanner = dir.join("scanner.c");
        if scanner.exists() {
            build.file(scanner);
        }

        let tables = out.join("tables.deflate");
        std::fs::write(&tables, nex_tables::pack(&parser.tables)).unwrap();
        Grammar {
            name: name.to_string(),
            function,
            objects: build.compile_intermediates(),
            tables,
            sizes: parser.tables.iter().map(Vec::len).collect(),
        }
    }
}
