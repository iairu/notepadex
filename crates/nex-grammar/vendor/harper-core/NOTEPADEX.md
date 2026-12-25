# harper-core 3.2.0, changed

This is [harper-core](https://github.com/Automattic/harper) 3.2.0 from
crates.io, without its tests, benchmarks and examples. The workspace's
`Cargo.toml` uses it in place of the published one. One thing is different,
marked `NotepadEX:`: it uses `zip` 9.0.5 or newer, because older ones have
known vulnerabilities (`Cargo.toml`, `src/weirpack/mod.rs`).

When a newer version uses `zip` 9.0.5 or newer itself, remove this folder, its
line in `.gitattributes` and the line in `[patch.crates-io]`.
