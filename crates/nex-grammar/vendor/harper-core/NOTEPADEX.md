# harper-core 3.2.0, changed

This is [harper-core](https://github.com/Automattic/harper) 3.2.0 from
crates.io, without its tests, benchmarks and examples. The workspace's
`Cargo.toml` uses it in place of the published one. Two things are different,
marked `NotepadEX:`:

- It uses `zip` 9.0.5 or newer, because older ones have known vulnerabilities
  (`Cargo.toml`, `src/weirpack/mod.rs`).
- Each `#[blanket(derive(...))]` names one type. With several, the `blanket`
  macro writes them in an order that changes with every build, so the same code
  did not make the same program (`src/parsers/mod.rs`,
  `src/spell/dictionary.rs`; `docs/RELEASING.md`, "Build a release again").

When a newer version does both itself, remove this folder, its line in
`.gitattributes` and the line in `[patch.crates-io]`.
