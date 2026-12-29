# egui_commonmark 0.27.0, changed

This is [egui_commonmark](https://github.com/lampsitter/egui_commonmark) 0.27.0
from crates.io, without the dependencies of its tests. The Markdown Preview, the
agent's answers and others draw Markdown with it. The workspace's `Cargo.toml`
uses it in place of the published one. What is changed is marked `NotepadEX:` in
`src/lib.rs` and `src/parsers/pulldown.rs`:

- A task (`- [ ] a`) has its check box alone, without a bullet before it.
- A quote ends at its own end, not at that of a quote in it, and shows the
  lists, tables and quotes in it.
- A table has lines around its cells, its columns aligned as the document says,
  and no empty row at its end (`cells`).
- `CommonMarkViewer::extras`: `[[links]]`, callouts with titles, `<mark>`, `<u>`,
  `<sup>` and the like, lines under headings, and a change of the events before
  they are shown. The Markdown Preview uses it (`src/md_rich.rs` of NotepadEX).

With another version, copy the new one here and make the changes again. When it
does all this itself, remove this folder and the line in `[patch.crates-io]`.
