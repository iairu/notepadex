# Tree-sitter in the web app

The web app (`website/build-app.sh`) compiles the grammars for
`wasm32-unknown-unknown`, a target without a C library. Tree-sitter 0.27
brings the part of one that parsers use; this directory has the rest:

- `include/`: the C headers of `tree-sitter-language` 0.1.9 with what the
  external scanners of our grammars also use (`isdigit`, `wchar_t`,
  `static_assert`...). `build-app.sh` and CI put it on the include path
  with `CFLAGS_wasm32_unknown_unknown=-I<repo>/crates/nex-syntax/wasm/include`;
- `tree-sitter-language/`: `tree-sitter-language` 0.1.9 (MIT, see its
  `LICENSE`), patched in from the workspace `Cargo.toml` only so that its
  build script points grammars at `include/` and at the empty C files of
  `libc-none/` (where some grammars still look for the C library of
  tree-sitter 0.26). The Rust code is unchanged.

Native builds are not affected.
