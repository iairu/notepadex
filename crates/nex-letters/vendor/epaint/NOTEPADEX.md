# epaint 0.38.1, changed

This is [epaint](https://github.com/emilk/egui/tree/main/crates/epaint) 0.38.1
from crates.io, without its benchmarks. egui draws text with it. The
workspace's `Cargo.toml` uses it in place of the published one. Two things are
added, marked `NotepadEX:`. A program can draw the outlines of a font's glyphs
itself (`src/text/outline_rasterizer.rs`, `src/text/font_face.rs`,
`src/text/mod.rs`). NotepadEX has GDI or DirectWrite draw them on Windows
(Preferences > MISC. > rendering mode, `crates/nex-letters`). And glyphs of a
font with `HintingTarget::Mono` have no shades of grey (`src/text/font_face.rs`).

epaint's own `GlyphRasterizer` cannot do that: it is asked about characters,
not glyphs, so ligatures, kerning and Arabic would be lost.

With another version of egui, copy the new epaint here and make the change
again. When epaint has such a way itself, remove this folder and the line in
`[patch.crates-io]`.
