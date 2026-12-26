# egui_commonmark 0.27.0, changed

This is [egui_commonmark](https://github.com/lampsitter/egui_commonmark) 0.27.0
from crates.io, without the dependencies of its tests. The Markdown Preview, the
agent's answers and others draw Markdown with it. The workspace's `Cargo.toml`
uses it in place of the published one. One thing is changed, marked
`NotepadEX:` in `src/lib.rs`: a task (`- [ ] a`) has its check box alone, without
a bullet before it.

With another version, copy the new one here and make the change again. When it
draws tasks this way itself, remove this folder and the line in
`[patch.crates-io]`.
