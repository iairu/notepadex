//! Packs the tables of the grammars (see crates/nex-tables).
//!
//! The crates of the grammars compile their C code themselves, tables and
//! all. The desktop program does not use that code, so the linker leaves it
//! out. In its place this compiles the same C code without the tables,
//! which go into the program deflated (src/packed.rs).
//!
//! With the feature `wasm-grammars`, which NotepadEX has on the desktop, the
//! C code becomes WebAssembly instead, tables and all, so that it runs in a
//! memory of its own (src/parser.rs). That needs clang (docs/BUILDING.md).
//! Where there is none the grammars are built as above, with a warning;
//! `NOTEPADEX_GRAMMARS=wasm` makes that an error, for the releases, and
//! `NOTEPADEX_GRAMMARS=native` builds them so on purpose.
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
    println!("cargo:rerun-if-changed=wasm/include");
    println!("cargo:rerun-if-env-changed=NOTEPADEX_GRAMMARS");
    println!("cargo:rerun-if-env-changed=CC_wasm32_unknown_unknown");
    println!("cargo:rustc-check-cfg=cfg(sandboxed_grammars)");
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

    let wanted = std::env::var_os("CARGO_FEATURE_WASM_GRAMMARS").is_some();
    let wasm = if wanted && var("NOTEPADEX_GRAMMARS") != "native" {
        match Wasm::find(&packages, &out) {
            Ok(wasm) => Some(wasm),
            Err(e) if var("NOTEPADEX_GRAMMARS") == "wasm" => panic!("{e}"),
            Err(e) => {
                println!(
                    "cargo:warning=the grammars run in the program's own memory, not as \
                     WebAssembly: {e} (docs/BUILDING.md)"
                );
                None
            }
        }
    } else {
        None
    };

    // on as many threads as Cargo has jobs
    let next = AtomicUsize::new(0);
    let made = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..var("NUM_JOBS").parse().unwrap_or(1) {
            s.spawn(|| {
                while let Some(name) = grammars.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let source = Source::find(name, &packages);
                    let grammar = match &wasm {
                        Some(wasm) => wasm.make(source, &out),
                        None => Grammar::make(source, &out),
                    };
                    made.lock().unwrap().push(grammar);
                }
            });
        }
    });
    let mut made = made.into_inner().unwrap();
    made.sort_by(|a, b| a.name.cmp(&b.name));

    if wasm.is_some() {
        println!("cargo:rustc-cfg=sandboxed_grammars");
        let mut code = format!("static GRAMMARS: [Packed; {}] = [", made.len());
        for g in &made {
            writeln!(
                code,
                "    Packed {{ name: {:?}, function: {:?}, module: include_bytes!({:?}), \
                 size: {}, language: OnceLock::new() }},",
                g.name,
                g.function,
                g.packed.display().to_string(),
                g.sizes[0]
            )
            .unwrap();
        }
        code.push_str("];\n");
        std::fs::write(out.join("packed.rs"), code).unwrap();
        return;
    }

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
            g.packed.display().to_string(),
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
    /// The file with the packed tables, or the packed WebAssembly module.
    packed: PathBuf,
    /// What is in it takes unpacked: each table, or the module.
    sizes: Vec<usize>,
}

/// The C code of a grammar, in its crate.
struct Source {
    name: String,
    dir: PathBuf,
}

impl Source {
    fn find(name: &str, packages: &HashMap<String, PathBuf>) -> Source {
        let package = name.split("::").next().unwrap().replace('_', "-");
        let package = packages
            .get(&package)
            .unwrap_or_else(|| panic!("{package}: not a package of the workspace"));
        let dir = DIRS.iter().find(|d| d.0 == name).map_or("src", |d| d.1);
        let dir = package.join(dir);
        println!("cargo:rerun-if-changed={}", dir.display());
        Source {
            name: name.to_string(),
            dir,
        }
    }

    fn parser(&self) -> nex_tables::read::Parser {
        let file = self.dir.join("parser.c");
        let source =
            std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        nex_tables::read::parser(&source).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
    }
}

impl Grammar {
    fn make(source: Source, out: &Path) -> Grammar {
        let parser = source.parser();
        let Source { name, dir } = source;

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
            name,
            function,
            objects: build.compile_intermediates(),
            packed: tables,
            sizes: parser.tables.iter().map(Vec::len).collect(),
        }
    }
}

/// What makes WebAssembly of a grammar's C code.
struct Wasm {
    clang: Clang,
    linker: Vec<PathBuf>,
    /// The part of a C library that scanners use, compiled.
    library: Vec<PathBuf>,
}

struct Clang {
    program: PathBuf,
    flags: Vec<String>,
}

/// Skips a pass of LLVM that takes memory quadratic in the size of a lexer
/// to find that it has nothing to do there (wasm/build-grammars.mjs).
/// Clang 16 and older do not know it.
const SKIP: [&str; 2] = ["-mllvm", "-wasm-disable-fix-irreducible-control-flow-pass"];

/// Runs a program of the build. The error is what it said.
fn run(command: &mut Command) -> Result<(), String> {
    let name = Path::new(command.get_program()).display().to_string();
    let output = command.output().map_err(|e| format!("{name}: {e}"))?;
    match output.status.success() {
        true => Ok(()),
        false => Err(format!(
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        )),
    }
}

impl Clang {
    fn compile(
        &self,
        more: &[&str],
        include: &[&Path],
        file: &Path,
        to: &Path,
    ) -> Result<(), String> {
        let mut c = Command::new(&self.program);
        c.args(&self.flags).args(more);
        for dir in include {
            c.arg("-I").arg(dir);
        }
        run(c.arg("-c").arg(file).arg("-o").arg(to))
    }

    /// The first clang that compiles for WebAssembly and knows [`SKIP`]:
    /// Apple's does not, nor does the `clang` of an older Linux, which may
    /// have a newer one beside it.
    fn find(probe: &Path) -> Result<Clang, String> {
        let mut programs: Vec<PathBuf> = Vec::new();
        programs.extend(std::env::var_os("CC_wasm32_unknown_unknown").map(PathBuf::from));
        programs.push("clang".into());
        programs.extend((17..=24).rev().map(|v| format!("clang-{v}").into()));
        programs.push("C:/Program Files/LLVM/bin/clang.exe".into());
        for homebrew in ["/opt/homebrew/opt", "/usr/local/opt"] {
            let versions = (17..=24).rev().map(|v| format!("llvm@{v}"));
            let versions = std::iter::once("llvm".into()).chain(versions);
            programs.extend(versions.map(|v| format!("{homebrew}/{v}/bin/clang").into()));
        }
        std::fs::write(probe, "int f(void) { return 0; }\n").map_err(|e| e.to_string())?;
        for program in programs {
            let flags: Vec<String> = [
                "--target=wasm32-unknown-unknown",
                "-fPIC",
                "-Os",
                "-std=c11",
                "-fvisibility=hidden",
                "-ffunction-sections",
                "-fdata-sections",
                "-nostdlib",
                "-w",
            ]
            .map(String::from)
            .into();
            let clang = Clang { program, flags };
            if clang
                .compile(&SKIP, &[], probe, &probe.with_extension("o"))
                .is_ok()
            {
                return Ok(clang);
            }
        }
        Err("no clang 17 or later that compiles for wasm32 was found".into())
    }
}

impl Wasm {
    fn find(packages: &HashMap<String, PathBuf>, out: &Path) -> Result<Wasm, String> {
        let clang = Clang::find(&out.join("probe.c"))?;
        let own = packages.get("tree-sitter").ok_or("no tree-sitter")?;
        let own = own.join("src/wasm-stdlib");
        let mut library = Vec::new();
        for name in ["libc", "stdio"] {
            let object = out.join(format!("wasm-{name}.o"));
            let file = own.join(name).with_extension("c");
            clang.compile(&[], &[Path::new("wasm/include"), &own], &file, &object)?;
            library.push(object);
        }
        // Rust brings the linker with it
        let mut linkers: Vec<PathBuf> = Vec::new();
        let rustc = std::env::var_os("RUSTC").unwrap_or("rustc".into());
        if let Ok(o) = Command::new(rustc).args(["--print", "sysroot"]).output() {
            let root = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
            let host = std::env::var("HOST").unwrap_or_default();
            let exe = if cfg!(windows) { ".exe" } else { "" };
            linkers.push(root.join(format!("lib/rustlib/{host}/bin/rust-lld{exe}")));
        }
        linkers.extend(clang.program.parent().map(|dir| dir.join("wasm-ld")));
        linkers.push("wasm-ld".into());
        let mut wasm = Wasm {
            clang,
            linker: Vec::new(),
            library,
        };
        let probe = out.join("probe.o");
        for linker in linkers {
            let flavor = linker.file_stem().is_some_and(|n| n == "rust-lld");
            wasm.linker = vec![linker];
            wasm.linker.extend(
                flavor
                    .then(|| ["-flavor", "wasm"].map(PathBuf::from))
                    .into_iter()
                    .flatten(),
            );
            if wasm
                .link("f", std::slice::from_ref(&probe), &out.join("probe.wasm"))
                .is_ok()
            {
                return Ok(wasm);
            }
        }
        Err("no linker for wasm32 was found (rust-lld or wasm-ld)".into())
    }

    fn link(&self, function: &str, objects: &[PathBuf], to: &Path) -> Result<(), String> {
        run(Command::new(&self.linker[0])
            .args(&self.linker[1..])
            .args(["--experimental-pic", "-shared", "--no-entry"])
            .args(["--gc-sections", "--strip-all"])
            .arg(format!("--export-if-defined={function}"))
            .arg("--unresolved-symbols=import-dynamic")
            .arg("-o")
            .arg(to)
            .args(objects)
            .args(&self.library))
    }

    fn make(&self, source: Source, out: &Path) -> Grammar {
        let function = source.parser().function;
        let out = out.join(format!("wasm_{function}"));
        std::fs::create_dir_all(&out).unwrap();
        let mut objects = Vec::new();
        for name in ["parser", "scanner"] {
            let file = source.dir.join(name).with_extension("c");
            if !file.exists() {
                continue;
            }
            let object = out.join(name).with_extension("o");
            let include = [Path::new("wasm/include"), &source.dir];
            // (only in generated code is it known that there is nothing)
            let more: &[&str] = if name == "parser" { &SKIP } else { &[] };
            self.clang
                .compile(more, &include, &file, &object)
                .unwrap_or_else(|e| panic!("{}: {e}", source.name));
            objects.push(object);
        }
        let module = out.join("grammar.wasm");
        self.link(&function, &objects, &module)
            .unwrap_or_else(|e| panic!("{}: {e}", source.name));
        let bytes = std::fs::read(&module).unwrap();
        let packed = out.join("grammar.deflate");
        std::fs::write(&packed, nex_tables::pack(std::slice::from_ref(&bytes))).unwrap();
        Grammar {
            name: source.name,
            function,
            objects: Vec::new(),
            packed,
            sizes: vec![bytes.len()],
        }
    }
}
