# winauth 0.0.5, changed

This is [winauth](https://github.com/steffengy/winauth-rs) 0.0.5 from
crates.io, without its examples. tiberius signs in to SQL Server with it on
Windows. The workspace's `Cargo.toml` uses it in place of the published one.
One thing is different, marked `NotepadEX:`: its random numbers come from
`rand` 0.10 instead of 0.7, which has a known vulnerability (`Cargo.toml`,
`src/lib.rs`).

When a newer version does so too, or tiberius no longer needs winauth, remove
this folder and the line in `[patch.crates-io]`.
