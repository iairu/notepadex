# usvg 0.51.0, changed

This is [usvg](https://github.com/linebender/resvg/tree/main/crates/usvg)
0.51.0 from crates.io, without its program and documentation of it. resvg
reads SVG pictures with it. The workspace's `Cargo.toml` uses it in place of
the published one. One thing is different, marked `NotepadEX:`: where a
character is in its text is looked up (`CodePoints` in `src/text/layout.rs`).
usvg counted from the start of the text for each character, so a text of
80,000 took five seconds, and one twice as long four times that.

With another version of resvg, copy the usvg it needs here and make the change
again. When usvg no longer does that, remove this folder and the line in
`[patch.crates-io]`.
