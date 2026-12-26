//! NotepadEX extensions: the extensions of zedex (and of Zed, whose format
//! zedex keeps), installed into NotepadEX.
//!
//! Extensions are not Notepad++ plugins. Plugins (the `Plugins` menu and
//! Plugins Admin) are DLLs written against the Notepad++ plugin API and come
//! later; extensions are directories with an `extension.toml` manifest that
//! bring themes, languages, snippets, grammars and language servers. The two
//! live in separate folders, menus and dialogs.
//!
//! What NotepadEX uses from an extension today:
//!
//! * **themes**: every theme of a Zed theme family can be picked from the
//!   Extensions menu and colours the whole window;
//! * **icon themes**: file and folder icons in the tab bar, Document List
//!   and Folder as Workspace;
//! * **languages**: file name suffixes, comment tokens and tab settings, so a
//!   file is recognised as the extension's language;
//! * **snippets**: a short word and Tab, the completion list and the command
//!   palette insert them, in documents of their language;
//! * **grammars**: the compiled tree-sitter grammars (`grammars/*.wasm`)
//!   highlight the extension's languages (nex-syntax);
//! * **language servers**: started through the extension's Wasm code
//!   (`extension.wasm`, run by nex-ext-host), which finds or downloads the
//!   server, as in zedex;
//! * **slash commands**: run from the command palette (`/`), with argument
//!   completions, through the Wasm code;
//! * **context servers**: MCP servers started from Zed Extensions > Context
//!   Servers;
//! * **debug adapters**: started through the Wasm code by the debugger
//!   (Zed Extensions > Debug).
//!
//! Layout on disk (see [`Store`]):
//!
//! ```text
//! <config dir>/extensions/
//!     installed/<id>/extension.toml ...   one directory per extension
//!     previous/<id>/                      the version before the last update
//!     pending/<id>/                       an update the user has not answered
//!     receipts.json                       checksums of what was installed
//!     state.json                          disabled extensions, chosen themes
//! ```

#[cfg(any(feature = "net", target_arch = "wasm32"))]
pub mod archive;
pub mod builtin;
pub mod icon_theme;
mod icon_types;
pub mod language;
pub mod manifest;
pub mod material;
pub mod mcp;
pub mod permissions;
pub mod receipts;
#[cfg(any(feature = "net", target_arch = "wasm32"))]
pub mod registry;
pub mod snippets;
pub mod store;
pub mod theme;

pub use builtin::{DEFAULT_DARK_THEME, DEFAULT_LIGHT_THEME};
pub use icon_theme::{IconTheme, IconThemeFamily};
pub use language::{BracketPair, LanguageConfig};
pub use manifest::{Manifest, Provides, SlashCommandInfo};
pub use receipts::{Changes, Checked, FileChange, FileKind, Pending, Receipt, Source};
pub use snippets::Snippet;
pub use store::{is_valid_id, Extension, ProfileChoices, State, Store};
pub use theme::{Appearance, Rgba, ThemeDef, ThemeFamily};

/// Highest `schema_version` of `extension.toml` that is understood.
pub const SCHEMA_VERSION: i32 = 1;
