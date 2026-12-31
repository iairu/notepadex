# simplecss 0.2.2, changed

This is [simplecss](https://github.com/linebender/simplecss) 0.2.2 from
crates.io, without its tests and examples. usvg reads the style sheets of SVG
pictures with it. The workspace's `Cargo.toml` uses it in place of the
published one. One thing is different, marked `NotepadEX:`: while it reads a
style sheet, its errors do not say in which line they are (`src/stream.rs`,
`src/lib.rs`). Nobody sees them there, and to count the lines from the start
for each number without a unit made a picture with a style sheet of 500 KB
take seconds, and one of some MB longer than a picture may take.

When a newer version no longer does that, remove this folder and the line in
`[patch.crates-io]`.
