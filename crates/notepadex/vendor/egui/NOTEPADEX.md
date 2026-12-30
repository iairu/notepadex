# egui 0.38.1, changed

This is [egui](https://github.com/emilk/egui) 0.38.1 from crates.io, without its
tests. The workspace's `Cargo.toml` uses it in place of the published one. One
thing is added, marked `NotepadEX:`: the texts of widgets can be shown in another
language than they are written in (`src/translate.rs`). NotepadEX translates its
interface with it (`docs/TRANSLATIONS.md`), so its source has nothing but English.

- `src/widget_text.rs`: `RichText` and `WidgetText` ask the translator when they
  are made, while a literal of the program is still that literal. They keep the
  English for `text()`, and `shown()` is what is drawn. `as_is` makes a text that
  is never translated: names of files, what somebody wrote.
- `src/atomics/atoms.rs`, `src/response.rs`, `src/data/output.rs` and the sliders
  and progress bars tell screen readers what is drawn. `src/containers/window.rs`
  keeps the ids of windows made from the English.

With another version, copy the new one here and make the changes again. When egui
has such a way itself, remove this folder and the line in `[patch.crates-io]`.
