# tiberius 0.13.0, changed

This is [tiberius](https://github.com/prisma/tiberius) 0.13.0 from crates.io,
without its tests and examples. The workspace's `Cargo.toml` uses it in place
of the published one. Two things are different, both marked `NotepadEX:`:

- `cancel_query` also understands a server that acknowledges in a message of
  its own, after the rest of the cancelled one. SQL Server 2025 does so, and
  the published version then loses the connection
  (`src/client/connection.rs`, `src/tds/stream/token.rs`).
- What the server prints is logged with the target `tiberius::info`, so that it
  can be told from the rest of the log and shown (`src/tds/stream/token.rs`).

When a newer version does both, remove this folder and the line in
`[patch.crates-io]`.
