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

Native builds are not affected by any of this.

## Grammars of extensions

Zed extensions bring their grammars as WebAssembly side modules. In the web
app each runs in a memory of its own (`src/sandbox.js`), as it comes from a
stranger and the app's memory holds the user's documents and keys: the
tables of the grammar are copied into the app's memory for tree-sitter, and
its lexer and scanner are called through small functions that copy what they
need in and out. The C library they import is `grammars/stdlib.wasm`, which
`build-grammars.mjs` takes out of tree-sitter's own sources.

## Grammars fetched on demand

The desktop program links in every built-in grammar (feature `full`). The
web app links in only the common ones (`CORE` of `src/grammars.rs`) and
fetches each of the others (C#, Swift, SQL, Ada...) from `/app/grammars/`
when a document first needs it, since together they would make the app
several times bigger to download:

- `build-grammars.mjs` compiles each into a WebAssembly side module: the
  grammar's `parser.c` and `scanner.c` (from its crate in Cargo's registry)
  and tree-sitter's `src/wasm-stdlib`, as position-independent code
  (`clang -fPIC`, `wasm-ld --experimental-pic -shared`). It imports only the
  app's memory and function table and `malloc`, `calloc`, `realloc`, `free`
  and `abort`. Its highlights query rides along in the custom section
  `nex.highlights`;
- `src/ondemand.js` links such a module into the running app: its data
  goes into memory that the app sets aside, its functions at the end of the
  app's function table (which `crates/notepadex/build.rs` makes growable),
  and the `TSLanguage` it returns is used by the app's own tree-sitter as if
  it had been linked in. `src/ondemand.rs` exports the allocator for it and
  tells the registry when a grammar is there (`Loading::Pending` until then,
  and the document is redrawn once it is);
- the service worker keeps a grammar once it has been fetched, so it works
  offline from then on.

`build-app.sh` builds them into `dist/app/grammars/` (about a minute).
