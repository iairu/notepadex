<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/logo/lockup-on-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/brand/logo/lockup-on-light.svg">
    <img alt="NotepadEX" src="docs/brand/logo/lockup-on-light.svg" height="72">
  </picture>
</h1>

<p align="center"><strong>Notepad, rebuilt in Rust and made to be extended.</strong></p>

<p align="center">
  A fast, native source code editor with familiar menus, dialogs and shortcuts.<br>
  For Windows, macOS, Linux and the browser.
</p>

<p align="center">
  <a href="https://www.notepadex.com/downloads/latest/"><img alt="Download" src="docs/images/buttons/download.svg" height="44"></a>
  <a href="https://www.notepadex.com/app/"><img alt="Open the web app" src="docs/images/buttons/web-app.svg" height="44"></a>
  <a href="https://www.notepadex.com/docs/"><img alt="Documentation" src="docs/images/buttons/documentation.svg" height="44"></a>
  <a href="https://www.notepadex.com/"><img alt="Website" src="docs/images/buttons/website.svg" height="44"></a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/main-dark.webp">
    <img alt="NotepadEX with the Explorer of a small Rust project on the left, a source file with colors, folding and the Git margin in the middle, and a hand-drawn Excalidraw diagram on the right" src="docs/images/main-light.webp" width="100%">
  </picture>
</p>

<p align="center">
  <a href="#features"><img alt="Features" src="docs/images/buttons/nav-features.svg" height="28"></a>
  <a href="#download"><img alt="Download" src="docs/images/buttons/nav-download.svg" height="28"></a>
  <a href="#documentation"><img alt="Docs contents" src="docs/images/buttons/nav-docs.svg" height="28"></a>
  <a href="#how-it-compares"><img alt="Compare" src="docs/images/buttons/nav-compare.svg" height="28"></a>
  <a href="#help"><img alt="Help" src="docs/images/buttons/nav-help.svg" height="28"></a>
  <a href="#contributing"><img alt="Contribute" src="docs/images/buttons/nav-contribute.svg" height="28"></a>
</p>

<p align="center">
  <a href="https://github.com/iairu/notepadex/actions/workflows/ci.yml"><img alt="Build" src="https://github.com/iairu/notepadex/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <a href="https://github.com/iairu/notepadex/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/iairu/notepadex?include_prereleases&label=release&color=1a1a1a"></a>
  <a href="https://github.com/iairu/notepadex/stargazers"><img alt="GitHub stars" src="https://img.shields.io/github/stars/iairu/notepadex?style=flat&logo=github&color=1a1a1a"></a>
  <a href="LICENSE"><img alt="GPL-3.0 license" src="https://img.shields.io/badge/license-GPL--3.0-1a1a1a"></a>
  <a href="https://m8ven.ai/mcp/iairu-notepadex-vvpwy3?s=readme"><img alt="M8ven Verified" src="https://m8ven.ai/badge/mcp/iairu-notepadex-vvpwy3?variant=verified&amp;v=3a9b347ffaae4b43873b533d6448d9a1"></a>
</p>

> [!NOTE]
> NotepadEX is in beta, and new versions come out often: see [what's new](https://www.notepadex.com/docs/help/whats-new/), the [roadmap](docs/ROADMAP.md) and [what it still lacks](https://www.notepadex.com/compare/#register) beside Notepad++ and Zed.

## Features

The picture above shows the [Explorer](https://www.notepadex.com/docs/files/workspace-and-projects/), code with [syntax highlighting](https://www.notepadex.com/docs/code/syntax-highlighting/), folding and the [Git margin](https://www.notepadex.com/docs/code/git/), and an [Excalidraw drawing](https://www.notepadex.com/docs/files/excalidraw-and-drawio/) beside it. None of it needs a plugin, and neither do these:

### Diagrams

Open and edit [`.drawio` and `.excalidraw` files](https://www.notepadex.com/docs/files/excalidraw-and-drawio/), with a shape library, pages and layers.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/diagram-dark.webp">
  <img alt="A draw.io flowchart of an order in NotepadEX, with the shape library on the left and colors and layers on the right" src="docs/images/diagram-light.webp" width="100%">
</picture>

### Notes

[Markdown is rendered while you type](https://www.notepadex.com/docs/notes/live-markdown/), and the [Graph View](https://www.notepadex.com/docs/notes/linked-notes-and-graph/) shows the links between your notes.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/notes-dark.webp">
  <img alt="A travel note in NotepadEX with a checklist, a tip and a table rendered in place, and the graph of the linked notes on the right" src="docs/images/notes-light.webp" width="100%">
</picture>

### Logs

The [log viewer](https://www.notepadex.com/docs/files/log-viewer/) colors and counts the levels of large logs, filters them, jumps to a time or the next error, and follows and merges files.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/log-dark.webp">
  <img alt="A log in the log viewer of NotepadEX, with buttons for each level, a timeline, and an error with its traceback in red" src="docs/images/log-light.webp" width="100%">
</picture>

### And more

- **Familiar:** the classic menus, dialogs and shortcuts, [macros](https://www.notepadex.com/docs/editing/macros/), [column editing](https://www.notepadex.com/docs/editing/multiple-cursors/) and [Notepad++ plugins](https://www.notepadex.com/docs/extensions/notepad-plus-plus-plugins/) on Windows.
- **Code tools:** [language servers](https://www.notepadex.com/docs/code/language-servers/), [git](https://www.notepadex.com/docs/code/git/), a [terminal](https://www.notepadex.com/docs/code/terminal/), a [debugger](https://www.notepadex.com/docs/code/debugger/), [compare and merge](https://www.notepadex.com/docs/code/compare/), [databases](https://www.notepadex.com/docs/code/databases/) and a [command palette](https://www.notepadex.com/docs/customize/title-bar-and-palette/).
- **AI on your terms:** an [agent panel](https://www.notepadex.com/docs/ai/agent-panel/) and [completions](https://www.notepadex.com/docs/ai/inline-assist-and-completions/) on your own Ollama models, completions from a small model that [runs offline inside NotepadEX](https://www.notepadex.com/docs/ai/inline-assist-and-completions/#built-in), and an [MCP server](https://www.notepadex.com/docs/integrations/claude-mcp/) for Claude and other assistants, off until you turn it on.
- **Writing:** [snippets](https://www.notepadex.com/docs/editing/snippets/) of your own, [Zen Mode and Typewriter Mode](https://www.notepadex.com/docs/editing/wrap-folding-and-symbols/#window-modes), [tasks that remind you](https://www.notepadex.com/docs/files/tasks-and-kanban/#reminders), a [quick note](https://www.notepadex.com/docs/notes/daily-notes-and-templates/#quick-note) from any program and [automatic saving](https://www.notepadex.com/docs/files/sessions-and-backup/#automatic-saving).
- **Web pages:** a [live preview](https://www.notepadex.com/docs/files/live-preview/) in your browser that updates as you type.
- **Together:** [edit a document with others](https://www.notepadex.com/docs/sync/collaboration/), encrypted and without an account.
- **Extensible:** [Zed extensions](https://www.notepadex.com/docs/extensions/zed-extensions/), [sandboxed plugins](https://www.notepadex.com/docs/extensions/notepadex-plugins/) and [Lua scripts](https://www.notepadex.com/docs/extensions/lua-scripts/).

The complete list is in [docs/FEATURES.md](docs/FEATURES.md).

<p align="right">
  <a href="https://github.com/iairu/notepadex#----------------"><img alt="Back to top" src="docs/images/buttons/nav-top.svg" height="28"></a>
</p>

## Download

| Windows | macOS | Linux | Browser |
| :-- | :-- | :-- | :-- |
| [Installer (`.msi`)](https://www.notepadex.com/downloads/latest/windows-msi/)<br>[Portable (`.zip`)](https://www.notepadex.com/downloads/latest/windows-zip/) | [Disk image (`.dmg`)](https://www.notepadex.com/downloads/latest/macos-dmg/)<br>[App (`.zip`)](https://www.notepadex.com/downloads/latest/macos-zip/) | [Debian, Ubuntu (`.deb`)](https://www.notepadex.com/downloads/latest/linux-deb/)<br>[AppImage](https://www.notepadex.com/downloads/latest/linux-appimage/)<br>[Portable (`.tar.gz`)](https://www.notepadex.com/downloads/latest/linux-tar/) | [Open the web app](https://www.notepadex.com/app/)<br>[Host it yourself (`.zip`)](https://www.notepadex.com/downloads/latest/web-zip/) |

These links always lead to the newest release. The builds are not signed yet, so Windows and macOS ask before the first start: [Install NotepadEX](https://www.notepadex.com/docs/getting-started/install/) shows what to click, and has the steps for Linux. Older versions are on the [releases page](https://github.com/iairu/notepadex/releases).

<p align="right">
  <a href="https://github.com/iairu/notepadex#----------------"><img alt="Back to top" src="docs/images/buttons/nav-top.svg" height="28"></a>
</p>

## Documentation

Every page of [notepadex.com/docs](https://www.notepadex.com/docs/), which is in English and 22 other languages:

| Section | Pages |
| :-- | :-- |
| **[Getting started](https://www.notepadex.com/docs/getting-started/)** | [Install](https://www.notepadex.com/docs/getting-started/install/) · [First steps](https://www.notepadex.com/docs/getting-started/first-steps/) · [Everything in one window](https://www.notepadex.com/docs/getting-started/one-window/) · [The web app](https://www.notepadex.com/docs/getting-started/web-app/) · [Coming from Notepad++](https://www.notepadex.com/docs/getting-started/coming-from-notepad-plus-plus/) · [Command line](https://www.notepadex.com/docs/getting-started/command-line/) · [Updating](https://www.notepadex.com/docs/getting-started/updating/) |
| **[Editing](https://www.notepadex.com/docs/editing/)** | [Tabs and views](https://www.notepadex.com/docs/editing/tabs-and-views/) · [Multiple cursors](https://www.notepadex.com/docs/editing/multiple-cursors/) · [Line operations](https://www.notepadex.com/docs/editing/line-operations/) · [Vim and Helix modes](https://www.notepadex.com/docs/editing/vim-and-helix/) · [Auto-completion](https://www.notepadex.com/docs/editing/auto-completion/) · [Snippets](https://www.notepadex.com/docs/editing/snippets/) · [Spell checking](https://www.notepadex.com/docs/editing/spell-check/) · [Dictation and audio transcription](https://www.notepadex.com/docs/editing/dictation/) · [Macros](https://www.notepadex.com/docs/editing/macros/) · [Bookmarks and highlighting](https://www.notepadex.com/docs/editing/bookmarks-and-highlighting/) · [Encodings and line endings](https://www.notepadex.com/docs/editing/encodings-and-line-endings/) · [Wrap, folding and symbols](https://www.notepadex.com/docs/editing/wrap-folding-and-symbols/) |
| **[Search](https://www.notepadex.com/docs/search/)** | [Find and replace](https://www.notepadex.com/docs/search/find-and-replace/) · [Regular expressions](https://www.notepadex.com/docs/search/regular-expressions/) · [Find in Files](https://www.notepadex.com/docs/search/find-in-files/) · [Go to File](https://www.notepadex.com/docs/search/go-to-file/) · [Structural search and replace](https://www.notepadex.com/docs/search/structural-search/) · [Search by meaning](https://www.notepadex.com/docs/search/search-by-meaning/) · [Search results](https://www.notepadex.com/docs/search/search-results/) |
| **[Code](https://www.notepadex.com/docs/code/)** | [Syntax highlighting](https://www.notepadex.com/docs/code/syntax-highlighting/) · [User Defined Languages](https://www.notepadex.com/docs/code/user-defined-languages/) · [Language servers](https://www.notepadex.com/docs/code/language-servers/) · [Outline and breadcrumbs](https://www.notepadex.com/docs/code/outline-and-breadcrumbs/) · [Formatting](https://www.notepadex.com/docs/code/formatting/) · [Tasks](https://www.notepadex.com/docs/code/tasks/) · [Terminal](https://www.notepadex.com/docs/code/terminal/) · [HTTP client](https://www.notepadex.com/docs/code/http-client/) · [Git](https://www.notepadex.com/docs/code/git/) · [GitHub pull requests](https://www.notepadex.com/docs/code/github/) · [Debugger](https://www.notepadex.com/docs/code/debugger/) · [Test Explorer](https://www.notepadex.com/docs/code/test-explorer/) · [Profiler](https://www.notepadex.com/docs/code/profiler/) · [Notebooks and the REPL](https://www.notepadex.com/docs/code/notebooks-and-repl/) · [Databases](https://www.notepadex.com/docs/code/databases/) · [Compare](https://www.notepadex.com/docs/code/compare/) · [WSL](https://www.notepadex.com/docs/code/wsl/) · [Dev containers](https://www.notepadex.com/docs/code/dev-containers/) |
| **[Files](https://www.notepadex.com/docs/files/)** | [Workspace and projects](https://www.notepadex.com/docs/files/workspace-and-projects/) · [Sessions and backup](https://www.notepadex.com/docs/files/sessions-and-backup/) · [File history with git](https://www.notepadex.com/docs/files/local-history/) · [Changed files and monitoring](https://www.notepadex.com/docs/files/monitoring/) · [Log viewer](https://www.notepadex.com/docs/files/log-viewer/) · [Data Tree](https://www.notepadex.com/docs/files/data-tree/) · [CSV and Markdown tables](https://www.notepadex.com/docs/files/csv-tables/) · [Hex editor](https://www.notepadex.com/docs/files/hex-editor/) · [Huge files](https://www.notepadex.com/docs/files/huge-files/) · [Password-protected files](https://www.notepadex.com/docs/files/password-protected-files/) · [SFTP / SSH](https://www.notepadex.com/docs/files/sftp/) · [Image and PDF viewers](https://www.notepadex.com/docs/files/image-and-pdf-viewers/) · [Markdown preview](https://www.notepadex.com/docs/files/markdown-preview/) · [Live preview for web pages](https://www.notepadex.com/docs/files/live-preview/) · [Note properties and queries](https://www.notepadex.com/docs/files/note-properties-and-queries/) · [Tasks and Kanban boards](https://www.notepadex.com/docs/files/tasks-and-kanban/) · [Excalidraw and draw.io](https://www.notepadex.com/docs/files/excalidraw-and-drawio/) · [UMLet diagrams](https://www.notepadex.com/docs/files/umlet-diagrams/) · [Printing](https://www.notepadex.com/docs/files/printing/) · [Word, EPUB and HTML](https://www.notepadex.com/docs/files/word-epub-and-html/) · [Windows and panels](https://www.notepadex.com/docs/files/windows-and-tabs/) |
| **[Notes](https://www.notepadex.com/docs/notes/)** | [Links, tags and the graph](https://www.notepadex.com/docs/notes/linked-notes-and-graph/) · [Daily notes and templates](https://www.notepadex.com/docs/notes/daily-notes-and-templates/) · [Live Markdown editing](https://www.notepadex.com/docs/notes/live-markdown/) · [Handwriting and recordings](https://www.notepadex.com/docs/notes/handwriting-and-recordings/) · [Canvas](https://www.notepadex.com/docs/notes/canvas/) · [Publish as a website](https://www.notepadex.com/docs/notes/publish-as-website/) |
| **[AI](https://www.notepadex.com/docs/ai/)** | [Agent Panel](https://www.notepadex.com/docs/ai/agent-panel/) · [Inline Assist and completions](https://www.notepadex.com/docs/ai/inline-assist-and-completions/) |
| **[Sync](https://www.notepadex.com/docs/sync/)** | [Edit together](https://www.notepadex.com/docs/sync/collaboration/) · [Dropbox sync](https://www.notepadex.com/docs/sync/dropbox-sync/) · [Google Drive and OneDrive](https://www.notepadex.com/docs/sync/google-drive-onedrive/) · [Synced sessions](https://www.notepadex.com/docs/sync/synced-sessions/) · [Synced folders](https://www.notepadex.com/docs/sync/synced-folders/) · [Encryption](https://www.notepadex.com/docs/sync/encryption/) · [Settings Sync](https://www.notepadex.com/docs/sync/settings-sync/) · [Your own Dropbox app](https://www.notepadex.com/docs/sync/own-dropbox-app/) |
| **[Integrations](https://www.notepadex.com/docs/integrations/)** | [Claude (MCP server)](https://www.notepadex.com/docs/integrations/claude-mcp/) · [Other AI assistants](https://www.notepadex.com/docs/integrations/mcp-clients/) · [GitHub Gist and webhooks](https://www.notepadex.com/docs/integrations/gist-and-webhooks/) · [Web Clipper](https://www.notepadex.com/docs/integrations/web-clipper/) · [Context servers](https://www.notepadex.com/docs/integrations/context-servers/) |
| **[Extensions](https://www.notepadex.com/docs/extensions/)** | [Notepad++ plugins](https://www.notepadex.com/docs/extensions/notepad-plus-plus-plugins/) · [NotepadEX plugins](https://www.notepadex.com/docs/extensions/notepadex-plugins/) · [Zed extensions](https://www.notepadex.com/docs/extensions/zed-extensions/) · [Themes and icon themes](https://www.notepadex.com/docs/extensions/themes-and-icon-themes/) · [Slash commands](https://www.notepadex.com/docs/extensions/slash-commands/) · [Lua scripts](https://www.notepadex.com/docs/extensions/lua-scripts/) |
| **[Customize](https://www.notepadex.com/docs/customize/)** | [Preferences](https://www.notepadex.com/docs/customize/preferences/) · [Dark mode and styles](https://www.notepadex.com/docs/customize/dark-mode-and-styles/) · [Title bar and command palette](https://www.notepadex.com/docs/customize/title-bar-and-palette/) · [Toolbar and tab bar](https://www.notepadex.com/docs/customize/toolbar-and-tab-bar/) · [Keyboard shortcuts](https://www.notepadex.com/docs/customize/keyboard-shortcuts/) · [settings.json](https://www.notepadex.com/docs/customize/settings-json/) · [Settings profiles](https://www.notepadex.com/docs/customize/settings-profiles/) · [Fonts](https://www.notepadex.com/docs/customize/fonts/) · [Interface language](https://www.notepadex.com/docs/customize/interface-language/) · [Accessibility](https://www.notepadex.com/docs/customize/accessibility/) |
| **[Help](https://www.notepadex.com/docs/help/)** | [The Help Book](https://www.notepadex.com/docs/help/help-book/) · [Get help](https://www.notepadex.com/docs/help/get-help/) · [Troubleshooting](https://www.notepadex.com/docs/help/troubleshooting/) · [FAQ](https://www.notepadex.com/docs/help/faq/) · [What's new](https://www.notepadex.com/docs/help/whats-new/) |
| **[Reference](https://www.notepadex.com/docs/reference/)** | [Keyboard shortcuts](https://www.notepadex.com/docs/reference/shortcuts/) · [Menus and commands](https://www.notepadex.com/docs/reference/commands/) · [Settings](https://www.notepadex.com/docs/reference/settings/) |

For developers, in this repository: [plugin SDK](docs/PLUGIN_SDK.md) · [MCP server](docs/MCP.md) · [architecture and roadmap](docs/ROADMAP.md) · [build from source](docs/BUILDING.md) · [brand book](docs/brand/README.md)

<p align="right">
  <a href="https://github.com/iairu/notepadex#----------------"><img alt="Back to top" src="docs/images/buttons/nav-top.svg" height="28"></a>
</p>

## How it compares

The share of 72 features that each editor has built in, checked on 30 December 2026 for v0.6.19:

| NotepadEX | VS Code | Zed | Obsidian | Sublime Text | Notepad++ |
| :-: | :-: | :-: | :-: | :-: | :-: |
| **90%** | 69% | 66% | 56% | 44% | 42% |

See [all ten products by area](docs/FEATURES.md#how-it-compares), or [every feature and its notes](https://www.notepadex.com/compare/) on the website.

<p align="right">
  <a href="https://github.com/iairu/notepadex#----------------"><img alt="Back to top" src="docs/images/buttons/nav-top.svg" height="28"></a>
</p>

## Help

- **Something is wrong, missing or unclear:** [open an issue](https://github.com/iairu/notepadex/issues/new/choose), or use **? > Submit Feedback...** in the app.
- **Looking for an answer:** [FAQ](https://www.notepadex.com/docs/help/faq/) · [Troubleshooting](https://www.notepadex.com/docs/help/troubleshooting/) · [existing issues](https://github.com/iairu/notepadex/issues?q=is%3Aissue) · [SUPPORT.md](.github/SUPPORT.md)

## Contributing

Pull requests go to the `develop` branch. [CONTRIBUTING.md](CONTRIBUTING.md) explains the branches and the checks, [docs/BUILDING.md](docs/BUILDING.md) how to build:

```sh
git clone https://github.com/iairu/notepadex
cd notepadex
cargo build --release
```

If NotepadEX is useful to you, a ⭐ helps other people find it.

<a href="https://star-history.com/#iairu/notepadex&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=iairu/notepadex&type=Date&theme=dark">
    <img alt="Star history chart for iairu/notepadex" src="https://api.star-history.com/svg?repos=iairu/notepadex&type=Date" width="640">
  </picture>
</a>

<p align="right">
  <a href="https://github.com/iairu/notepadex#----------------"><img alt="Back to top" src="docs/images/buttons/nav-top.svg" height="28"></a>
</p>

## License

NotepadEX is free software under the [GNU General Public License, version 3 or later](LICENSE). It derives from Notepad++ and Zed. Their notices, and those of the other projects it uses, are in [docs/CREDITS.md](docs/CREDITS.md).

Its default look is the work of two other projects, both under the MIT license: the light and dark colours are [Catppuccin](https://github.com/catppuccin/zed), by the Catppuccin organization and its contributors, and the file and folder icons are [Material Icon Theme](https://github.com/material-extensions/vscode-material-icon-theme), by Philipp Kief, Material Extensions and its contributors. Thank you!

The plugin SDK is under the [MIT license](crates/nex-plugin/LICENSE), so plugins can have any license. The [terms of service](https://www.notepadex.com/terms/) explain what this means for users and contributors, and the [security policy](SECURITY.md) how the project is protected and where to report a vulnerability.
