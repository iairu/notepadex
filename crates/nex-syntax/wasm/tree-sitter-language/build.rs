// NotepadEX's copy of tree-sitter-language 0.1.9 (see ../README.md): on
// wasm32-unknown-unknown it hands the grammars the C headers of
// ../include, which have what their scanners use, and empty C files where
// some grammars expect the C library of tree-sitter 0.26 (tree-sitter 0.27
// brings it itself).
fn main() {
    if std::env::var("TARGET")
        .unwrap_or_default()
        .starts_with("wasm32-unknown")
    {
        let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let wasm = std::path::Path::new(&manifest_dir).parent().unwrap();
        println!("cargo::metadata=wasm-headers={}", wasm.join("include").display());
        println!("cargo::metadata=wasm-src={}", wasm.join("libc-none").display());
    }
}
