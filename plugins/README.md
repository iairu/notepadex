# NotepadEX plugins

Plugins for NotepadEX's own plugin system: WebAssembly in a sandbox, on every platform. The guide
is [docs/PLUGIN_SDK.md](../docs/PLUGIN_SDK.md).

- [`todo-lens`](todo-lens): the sample. It highlights TODO, FIXME and other words and lists them in
  a panel. NotepadEX carries it: Plugins > NotepadEX Plugins... > Install the Sample.

`todo-lens/todo-lens.wasm` is the built plugin that NotepadEX includes. After a change:

```sh
cd plugins/todo-lens
cargo test
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/todo_lens.wasm todo-lens.wasm
```
