# nex-plugin

The SDK for [NotepadEX](https://www.notepadex.com) plugins. A plugin is one
sandboxed WebAssembly file that runs on Windows, macOS, Linux and in the web
app, and can add commands, menu entries, panels, decorations and settings.

```rust
use nex_plugin::{Document, Plugin, Result};

#[derive(Default)]
struct Shout;

impl Plugin for Shout {
    fn command(&mut self, _id: &str) -> Result<()> {
        let doc = Document::active()?;
        doc.replace_selection(&doc.selected_text()?.to_uppercase())
    }
}

nex_plugin::plugin!(Shout, "../plugin.toml");
```

[docs/PLUGIN_SDK.md](../../docs/PLUGIN_SDK.md) is the guide, and
[plugins/todo-lens](../../plugins/todo-lens) a plugin that uses all of it.

The SDK is under the [MIT license](LICENSE), so your plugin can have any license you like.
