# NotepadEX plugins

A NotepadEX plugin is one `.wasm` file. The same file runs on Windows, macOS, Linux and in the
web app, in a sandbox: it can only do what NotepadEX offers it, and of that only what the user
allowed. It can add

- **commands**, in the NPP Plug-Ins menu, the command palette, the Shortcut Mapper (Plugin commands),
  and if it wants in one of the other menus and the editor's right-click menu,
- **panels** that dock like NotepadEX's own,
- **decorations** in the editor: marked ranges with a tip, margin symbols, line colours and notes
  after a line,
- **settings**, which NotepadEX shows and keeps for it.

These are not the only extensions NotepadEX takes. Notepad++ plugin DLLs (Windows) and Zed
extensions (desktop) work as they did, see the [ROADMAP](ROADMAP.md).

## Installing a plugin

NPP Plug-Ins > NotepadEX Plugins... > **Install Plugin...** takes a `.wasm` file. NotepadEX then shows
what the plugin asks for; it runs nothing of it before you choose **Allow and Turn On**. You can
refuse single permissions there and change them later. An update that asks for more waits for
your answer again.

**Install the Sample** installs [TODO Lens](../plugins/todo-lens), a small plugin that uses all
of the above.

## Your first plugin

You need [Rust](https://rustup.rs) and its WebAssembly target:

```sh
rustup target add wasm32-unknown-unknown
cargo new --lib shout
```

`Cargo.toml`:

```toml
[package]
name = "shout"
version = "0.1.0"
edition = "2021"

[lib]
crate-type = ["cdylib", "rlib"]

[dependencies]
nex-plugin = { git = "https://github.com/iairu/notepadex" }

[profile.release]
opt-level = "s"
lto = true
panic = "abort"
strip = "debuginfo" # not "symbols": that removes plugin.toml from the file
```

`plugin.toml`, next to it:

```toml
id = "shout"
name = "Shout"
version = "0.1.0"
api = 1
description = "Makes the selection louder."
permissions = ["documents:read", "documents:write"]

[[commands]]
id = "shout"
title = "Shout"
key = "Ctrl+Alt+U"
context_menu = true
```

`src/lib.rs`:

```rust
use nex_plugin::{Document, Plugin, Result};

#[derive(Default)]
struct Shout;

impl Plugin for Shout {
    fn command(&mut self, _id: &str) -> Result<()> {
        let doc = Document::active()?;
        let text = doc.selected_text()?;
        doc.replace_selection(&format!("{}!", text.to_uppercase()))
    }
}

nex_plugin::plugin!(Shout, "../plugin.toml");
```

Build it and install `target/wasm32-unknown-unknown/release/shout.wasm`:

```sh
cargo build --release --target wasm32-unknown-unknown
```

After another build, **Reload** in NPP Plug-Ins > NotepadEX Plugins... reads the file again (on the
desktop; in the web app install it again). An error a function returns with `?` appears in the
status bar and in the plugin's log, which that window shows too. `nex_plugin::log` writes there.

## plugin.toml

`nex_plugin::plugin!` puts this file into the `.wasm`, so there is nothing else to ship. Its path
is relative to the source file, as in `include_str!`. Unknown keys are errors.

| Key | |
| --- | --- |
| `id` | Lower case letters, digits and `-`. Installing a file with the same id is an update |
| `name`, `version` | Shown to the user |
| `api` | `1` |
| `description`, `authors`, `homepage` | Optional; `homepage` starts with `https://` |
| `permissions` | What it may ask of NotepadEX, see below |
| `events` | The document events it gets, see below. Needs `documents:read` |
| `startup` | `true` starts it with NotepadEX. Without it, and without `events`, it starts when it is first used |

`[[commands]]`:

| Key | |
| --- | --- |
| `id`, `title` | |
| `key` | "Ctrl+Alt+U"; taken only if no other command has it. The Shortcut Mapper changes it |
| `menu` | One of File, Edit, Search, View, Encoding, Settings, Tools, Macro, Run: the command is at its end as well |
| `context_menu` | `true`: in the editor's right-click menu as well |

`[[panels]]`: `id`, `title`, and `place`, where it docks first: `left`, `right` or `bottom`.

`[[settings]]`: `key`, `title`, `description`, and `default`, which decides the control: true or
false is a checkbox, a number a field (with `min` and `max`), a text a field, or a list with
`choices = [...]`.

## Permissions

| Permission | Allows |
| --- | --- |
| `documents:read` | The open documents: list, text, selections; also to select, show a position and decorate. Never the text of password-protected documents |
| `documents:write` | To edit open documents and make new ones |
| `workspace:read` | To list, read and open the files in the Explorer's folders |
| `workspace:write` | To create and overwrite files there, except in `.git` folders and NotepadEX's settings |
| `clipboard:write` | To put text on the clipboard. There is no way to read it |
| `network:HOST` | Requests to one host: `network:api.example.com`; `network:*.example.com` is the hosts under it, `network:*` any but this computer and its network, as far as the address shows |

A call without its permission returns an error and nothing happens. Ask for as little as you can:
users see each one, and may refuse some. A plugin should then still do the rest.

Without any permission a plugin can show its panels and commands, write to its log and the status
bar, keep its own data and settings, tell the time and set timers.

## What a plugin can do

The [`nex_plugin`](../crates/nex-plugin/src/lib.rs) crate has a function for each. `cargo doc
--open` in your plugin shows them all.

**The plugin.** Your type implements `Plugin`; all of its functions are optional: `start`,
`command(id)`, `panel_opened(id)`, `panel_action(panel, id, value)`, `setting_changed(key, value)`
and `event(event)` for everything else. NotepadEX calls one at a time, so the type can simply keep
its state in fields.

**Documents.** `Document::active()`, `Document::all()` and `Document::create(text)`, then `info`,
`text`, `slice`, `selections`, `select`, `edit`, `reveal` and `decorate`. Positions are byte
offsets into the UTF-8 text, as in a Rust `&str`, whatever the encoding of the file. The edits of
one `edit` are one undo step, and give positions in the text before the first of them. Pass the
`revision` that came with the text to fail rather than edit a text that has changed since.

**Document events.** Listed under `events`: `document-opened`, `document-activated`,
`document-changed`, `document-saved`, `selection-changed`, `document-closed`. They carry the
document's `DocumentInfo`, not its text. Several changes in a row can come as one. For work that
takes a while, set a timer and do it when the typing pauses, as TODO Lens does.

**Decorations.** `document.decorate("name", list)` replaces the plugin's set of that name.

```rust
Decoration::Range { start, end, style: Style::Squiggle, color: "warning".into(), hover: Some("Why".into()) }
Decoration::Line { line, background: None, symbol: Some(Symbol::Circle), color: "info".into(), note: Some("3 uses".into()) }
```

They move with the text until you set them again. Styles: `Underline`, `Squiggle`, `Dashes`,
`Strike`, `Box`, `Fill`. Symbols: `Circle`, `Square`, `Arrow`, `Bar`. Colours: `accent`, `error`,
`warning`, `info`, `success` and `muted` follow the theme; `#rrggbb` and `#rrggbbaa` do not.

**Panels.** `nex_plugin::set_panel(id, content)` with a tree of `ui::Node`: `Column`, `Row`,
`Heading`, `Text`, `Separator`, `Button`, `Checkbox`, `Input`, `Select`, `Progress` and `List`.
NotepadEX draws them, so they have its theme and work with a screen reader. Using one calls
`panel_action` with its `id`. Lists only draw the rows in view and can be long.

**Commands and settings.** `set_command(id, enabled, checked)`, `setting(key)`,
`set_setting(key, value)`.

**Files.** `workspace::list("")` gives the Explorer's folders; paths go on from their names:
`project/src/main.rs`. Nothing leads out of these folders, symbolic links included. There are none
in the web app.

**The network.** `http_get(url)` or `Call::Http` returns a number at once; the response comes as
`Event::HttpResponse` with that number. Requests carry none of the user's cookies. A redirect is
followed only to a host the plugin may talk to. In the web app, servers have to allow requests
from other sites (CORS), as for any web page, and redirects are not followed.

**The rest.** `store` and `stored` keep JSON values between runs; `timer(id, millis)` sends
`Event::Timer`; `time()`, `copy(text)`, `notify(text)`, `log(text)`. `message(title, text)` shows a
message box, but only while the plugin answers a command or a panel.

## Testing

`cargo test` runs on your computer, without NotepadEX. `nex_plugin::testing::with_host` answers the
plugin's calls in its place:

```rust
#[test]
fn shouts() {
    use nex_plugin::{testing, Call, Event, Reply};
    let host = |call: Call| match call {
        // ...one arm for each call the command makes
        _ => Reply::Error("not in this test".into()),
    };
    testing::with_host(host, || {
        testing::send(&mut Shout, &Event::Command { id: "shout".into() });
    });
}
```

## Limits

| | |
| --- | --- |
| Memory | 256 MB |
| Time | 10 seconds of computing for one event (desktop) |
| Data | Files up to 32 MB, 1 MB in `store` |
| At a time | 8 requests, 100 timers |

A plugin that crashes or passes a limit is stopped, its decorations go away, and NotepadEX says
why; using it again starts it afresh. On the desktop each plugin runs on a thread of its own, and a
slow one does not hold up the editor.

In the **web app** plugins run in the page itself, because browsers offer no way to stop
WebAssembly there from outside. The sandbox and the permissions are the same, but a slow plugin
holds up the page while it computes, one with an endless loop hangs it, and the memory limit is
checked only after each event. Reload the page then and turn the plugin off.

## Other languages

Anything that compiles to a plain WebAssembly module can be a plugin. The module

- imports nothing but `nex.call(ptr: i32, len: i32) -> i64`, so no WASI,
- exports `memory`, `nex_alloc(len: i32) -> i32`, `nex_free(ptr: i32, len: i32)` and
  `nex_event(ptr: i32, len: i32)`,
- has `plugin.toml` in a custom section named `nex:plugin`.

NotepadEX writes an event as JSON into memory it gets from `nex_alloc` and calls `nex_event`; the
plugin frees it. The plugin passes a call as JSON to `nex.call` and gets the answer the same way:
its address in the high 32 bits of the result, its length in the low ones, for the plugin to free.

```json
{"event": "command", "id": "shout"}
{"call": "edit", "document": 3, "edits": [{"start": 0, "end": 2, "text": "Hi"}]}
{"ok": 17}
{"error": "the document is closed"}
```

[`crates/nex-plugin-api`](../crates/nex-plugin-api/src/lib.rs) defines every call and event with
its fields. API 1 will keep working as it is; what is added later is optional.

## License

The SDK (`nex-plugin` and `nex-plugin-api`) is under the [MIT license](../crates/nex-plugin/LICENSE),
so a plugin made with it can have any license. NotepadEX itself, and the sample plugin, are under
the GPL, version 3 or later.
