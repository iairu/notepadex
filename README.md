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
  <a href="https://github.com/iairu/notepadex/actions/workflows/ci.yml"><img alt="Build" src="https://github.com/iairu/notepadex/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <a href="https://github.com/iairu/notepadex/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/iairu/notepadex?include_prereleases&label=release&color=1a1a1a"></a>
  <img alt="Windows, macOS, Linux, web" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20web-1a1a1a">
  <img alt="Built with Rust" src="https://img.shields.io/badge/built%20with-Rust-1a1a1a">
  <a href="https://github.com/iairu/notepadex/stargazers"><img alt="GitHub stars" src="https://img.shields.io/github/stars/iairu/notepadex?style=flat&logo=github&color=1a1a1a"></a>
  <a href="LICENSE"><img alt="GPL-3.0 license" src="https://img.shields.io/badge/license-GPL--3.0-1a1a1a"></a>
  <a href="https://m8ven.ai/mcp/iairu-notepadex-vvpwy3?s=readme"><img alt="M8ven Verified" src="https://m8ven.ai/badge/mcp/iairu-notepadex-vvpwy3?variant=verified&amp;v=3a9b347ffaae4b43873b533d6448d9a1"></a>
</p>

<p align="center">
  <a href="https://github.com/iairu/notepadex/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/iairu/notepadex?label=latest%20release"></a>
</p>

<p align="center">
  <a href="#project-status">Status</a> ·
  <a href="#download">Download</a> ·
  <a href="#build-from-source">Build from source</a> ·
  <a href="#how-it-compares">Compare</a> ·
  <a href="#roadmap">Roadmap</a> ·
  <a href="#contributing">Contributing</a> ·
  <a href="#support">Support</a> ·
  <a href="https://github.com/iairu/notepadex/issues/new/choose">Open an issue</a>
</p>

<p align="center">
  <a href="https://www.notepadex.com/downloads/latest/"><strong>Download the latest version</strong></a> ·
  <a href="https://www.notepadex.com/app/">Open the web app</a> ·
  <a href="https://www.notepadex.com/">Website</a>
</p>

<p align="center">
  <a href="https://www.notepadex.com/"><img alt="NotepadEX with the Catppuccin Mocha theme: a CSS file with syntax highlighting and word wrap, the menu bar, toolbar and tabs, and the command palette open in the title bar" src="website/static/shots/hero-1100.png" width="880"></a>
</p>

NotepadEX is a source code editor written from the ground up in Rust. The EX stands for *extensible* and *extended*: the first goal is a complete, familiar classic editor, and the second is to build new features and new platforms on top of that.

## In one window

<p align="center">
  <a href="docs/images/workspace.png"><img alt="NotepadEX in dark mode with the Explorer on the left, a draw.io diagram, an Excalidraw drawing, a Markdown note and a log file in split views, and the Graph View on the right" src="docs/images/workspace.png" width="100%"></a>
</p>

Diagrams, a drawing, notes and a large log, open side by side without a plugin:

- **Explorer** (left): Open Editors with the number of unsaved files, the folder tree, and the Outline and Timeline of the current file.
- **draw.io diagrams** (top): `.drawio` files open and save in an editor of their own, with a searchable shape library, pages, layers, and fill, gradient and stroke settings.
- **Excalidraw drawings** (bottom left): freehand pen, shapes, arrows and text in the hand-drawn style, with fill patterns, sloppiness, edges and arrow types.
- **Live Markdown editing** (bottom right): headings and lists are rendered while you type, with a formatting bar for links, pictures, tables, formulas and more. The colored bars in the margin mark changed lines.
- **Log viewer** (below the note): 725,473 lines with a count for each level. Here Info is hidden, which leaves the errors and warnings. It also filters, highlights, jumps to a time, follows the file as it grows, and merges in more logs with Add Log.
- **Graph View** (right): the notes in the folder and the links between them, 282 notes and 86 links here, for the whole folder or only around the current note.
- **Around them:** split views in any shape, a search box in the title bar, and the classic menus and toolbar, with menus for Notepad++ plugins, Zed extensions and AI agents.

## Project status

**NotepadEX is in early development.** The [latest release](https://github.com/iairu/notepadex/releases/latest), v0.6.0, is out for Windows, macOS, Linux and the web. Most of the menus, dialogs and shortcuts are in place, and work continues.

**Coming to winget:** `winget install notepadex` (package `iairu.notepadex`) is in review in the Windows Package Manager catalog. Until it is accepted, use the [installer or portable zip](#download).

In numbers, on `develop` today: about 150,000 lines of Rust in 11 crates, 638 tests, 222 merged pull requests and 13 releases since the project started on 8 December 2026, an interface in 96 languages from Notepad++'s translations, and [documentation](https://www.notepadex.com/docs/) in English and 22 translations.

Claude and other AI assistants can work with the open documents through NotepadEX's built-in MCP server, which is off until you turn it on in Preferences > MCP Server. See [docs/MCP.md](docs/MCP.md).

NotepadEX also has Zed's agent panel and inline assistant, running on the models of your own [Ollama](https://ollama.com) server: View > Agent Panel reads, edits and creates files in your project (each change waits for your Allow), and Edit > Inline Assist (Ctrl+Shift+I) rewrites the selection. See [docs/AGENT.md](docs/AGENT.md).

## How it compares

NotepadEX compared with nine other editors and note apps, as the share of 72 features in 8 areas that each one has built in (partial counts half; plugins and extensions count nothing), checked on 23 December 2026 on `develop`. The full matrix, with notes on every cell and the list of NotepadEX's open gaps, is with the typing speed measurements on [notepadex.com/compare](https://www.notepadex.com/compare/).

| Product | All | Platform | Editing | Code tools | AI | Notes | Files and sync | Customizing | Help and integrations |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| **NotepadEX** | **97%** | 94% | 100% | 100% | 100% | 96% | 93% | 93% | 100% |
| VS Code | 69% | 72% | 75% | 100% | 100% | 15% | 57% | 86% | 75% |
| Zed | 67% | 67% | 78% | 100% | 100% | 15% | 64% | 64% | 75% |
| Obsidian | 56% | 56% | 56% | 9% | 0% | 92% | 79% | 79% | 50% |
| OneNote | 48% | 67% | 19% | 0% | 40% | 73% | 100% | 43% | 100% |
| Logseq | 45% | 72% | 31% | 9% | 0% | 77% | 64% | 64% | 25% |
| Sublime Text | 44% | 61% | 91% | 32% | 0% | 4% | 43% | 57% | 13% |
| Notepad++ | 42% | 56% | 72% | 23% | 0% | 8% | 29% | 100% | 25% |
| Typora | 32% | 33% | 28% | 9% | 0% | 46% | 43% | 57% | 38% |
| Notepad | 23% | 33% | 16% | 0% | 30% | 27% | 14% | 36% | 63% |

NotepadEX has 70 of the 72 features, up from 62.5 (87%) on 20 December. VS Code has 49.5 and Zed 48.5. It is still behind on four: a phone and tablet app of its own, syncing more than the open documents between devices, pen input and audio recordings in notes, and giving screen readers the whole document.

NotepadEX covers nearly everything Notepad++ and Sublime Text do, and adds:

- **Everywhere:** a web app that opens and saves your folders in place, WSL support, and opening and saving files over SFTP/SSH.
- **Code tools:** a command palette, language servers, a terminal with split panes, search, clickable paths, pictures and command results, git with inline blame, a branch picker, hunk staging, interactive rebase, worktrees, undo of the last git action and a merge-conflict resolver, a compare view for files and folders, a three-way merge editor that git can use as its merge tool, breadcrumbs, sticky scroll, a minimap with search, git and diagnostic marks, a debugger, a database panel for SQLite, PostgreSQL and MySQL, a [test explorer](docs/TESTS.md) for `cargo test`, pytest, Jest, Vitest and `go test` with coverage in the margin, Zed's tasks and runnables, a REPL that runs `# %%` cells and selections in Jupyter kernels with the output under the code, Jupyter notebooks (`.ipynb`), Prettier and formatter commands, and a local history of every save.
- **Settings profiles:** named sets of preferences, shortcuts, theme, extensions and panels, switched at once, tied to folders, exported and synced, and imported from VS Code or an installed Notepad++. See [docs/PROFILES.md](docs/PROFILES.md).
- **HTTP client:** requests in `.http` files sent from the editor, the response beside them, with variables, environments, history and cURL in and out. See [docs/HTTP_CLIENT.md](docs/HTTP_CLIENT.md).
- **Data files:** JSON, YAML, TOML and XML as an editable tree beside the text, with JSONPath and XPath queries, formatting that keeps comments, sorting, conversion between the four, and JSON Schema checks.
- **GitHub:** the repository's pull requests and issues in a panel: comments on lines, reviews, checks, checking out and creating.
- **Huge files:** logs of many gigabytes open at once, read from the disk as you go, with go to line, search, replace, editing and saving.
- **Editing:** split views in any shape, Vim and Helix modes, VS Code / Sublime Text / JetBrains / Emacs keymaps with a which-key popup, built-in spell check, rainbow brackets, incorrect syntax underlined as you type, `.editorconfig`, Ctrl+P to any file, and shaped right-to-left and Indic text.
- **AI:** completions as you type, an agent panel and inline assist forked from Zed, all on local Ollama models, and a built-in MCP server for Claude and other agents.
- **Dictation:** speech to text at the caret and transcripts of audio files, by a Whisper model that runs on your computer.
- **Search by meaning:** a question in plain language finds the code or the notes that answer it, with an embedding model of your own Ollama and an index that stays on your computer. The agent can use it too.
- **Notes:** Live Markdown Editing with a formatting bar, tables, formulas and diagrams rendered while you type, a Markdown preview with pictures, math and Mermaid, `[[wiki links]]` with backlinks and a graph view with groups, local graph and timelapse, note properties edited as fields, live tables, lists and cards of notes from Dataview queries and Obsidian Bases, daily notes and templates, Kanban boards and a To-Do panel with a calendar, both on plain Markdown, a CSV table view and Markdown table tools.
- **Diagrams:** UMLet's `.uxf` files open, change and save in the editor: 18 palettes of UML and other elements, described in plain text, on a grid where relations stay attached, with export to SVG, PDF, PNG, JPEG, GIF, BMP and EPS, also from the command line. Excalidraw drawings (`.excalidraw`) and draw.io diagrams (`.drawio`) open, change and save in editors of their own, written in Rust. **Convert** makes any of these, or a canvas, out of any other.
- **Together:** several people edit a document at once and see each other's carets, connected directly and encrypted, without an account, or through a relay of your own that cannot read along. The web app can join. See [docs/COLLABORATION.md](docs/COLLABORATION.md).
- **Files:** a log viewer with levels, filters and logs merged by time, a VS Code-style Explorer with Open Editors, Outline and Timeline, sessions that read and write Notepad++'s `session.xml`, password-protected files, a native print dialog and Export to PDF, Markdown exported to and imported from Word, EPUB and HTML without Pandoc, an image viewer and a PDF viewer.
- **Extending:** NotepadEX's own sandboxed WebAssembly plugins on every platform and in the web app ([docs/PLUGIN_SDK.md](docs/PLUGIN_SDK.md)), Lua scripts with a console, events and shortcuts, Zed extensions of all nine kinds, Notepad++ plugin DLLs on Windows, and an Integrations page (MCP clients, GitHub Gist, chat webhooks, Dropbox).

## Goals

1. **A complete classic editor.** Every feature, every dialog and every menu entry, down to where each control sits in the Preferences window.
2. **Extended.** Once that is complete, new features on top.
3. **Everywhere.** Windows is the first platform. Ports to other platforms follow.

## Download

On Windows 10 and 11, once the package is accepted into the Windows Package Manager catalog (it is in review now):

```sh
winget install notepadex
```

Every push to `main` that passes CI is published as a new release, and the links below always lead to the newest one. All releases are on the [releases page](https://github.com/iairu/notepadex/releases) and the [website](https://www.notepadex.com/downloads/). Each file has a `.sha256` beside it to check the download.

| Platform | File | How |
| --- | --- | --- |
| Windows | [Installer (`.msi`)](https://www.notepadex.com/downloads/latest/windows-msi/) | Not code-signed yet, so SmartScreen asks once: More info, Run anyway. Or `winget install notepadex` once it is in the catalog. |
| Windows, portable | [Portable (`.zip`)](https://www.notepadex.com/downloads/latest/windows-zip/) | Unzip anywhere and run `notepadex.exe`. |
| macOS (Apple silicon and Intel) | [Disk image (`.dmg`)](https://www.notepadex.com/downloads/latest/macos-dmg/) or [app (`.zip`)](https://www.notepadex.com/downloads/latest/macos-zip/) | Drag NotepadEX to Applications. It is not notarized, so open it the first time with right-click, Open. |
| Linux (Debian, Ubuntu) | [Package (`.deb`)](https://www.notepadex.com/downloads/latest/linux-deb/) | `sudo apt install ./notepadex_*_amd64.deb` |
| Linux, portable | [Portable (`.tar.gz`)](https://www.notepadex.com/downloads/latest/linux-tar/) | Unpack and run `./notepadex`, or `packaging/linux/install.sh` to add it to the menu. |
| Linux, any distribution | [AppImage](https://www.notepadex.com/downloads/latest/linux-appimage/) | One file: `chmod +x NotepadEX-*.AppImage`, then run it. Needs FUSE, which most desktops have. |
| Web | [Web app (`.zip`)](https://www.notepadex.com/downloads/latest/web-zip/) | The web app as static files, to host yourself. Or [open it](https://www.notepadex.com/app/) on the website. |

On Windows, `notepadex` also works from WSL shells, and files inside WSL distros get the distro's git, language servers and shell: see [docs/WSL.md](docs/WSL.md).

## Build from source

You need [Rust](https://rustup.rs/) (the stable toolchain) on Windows 10 or later, with the MSVC build tools that `rustup` offers to install.

```sh
git clone https://github.com/iairu/notepadex
cd notepadex
cargo build --release
```

The program is written to `target/release/`. On Windows the NotepadEX icon is built into `notepadex.exe`. On Linux, `packaging/linux/install.sh` adds the launcher entry and icon; on macOS, `packaging/macos/make-app.sh` makes `NotepadEX.app` (see [packaging/README.md](packaging/README.md)).

To run the same checks as the build server before sending a change:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
```

## Roadmap

- [ ] Complete the editor: menus, dialogs, Preferences, syntax highlighting, search, macros, plugins, localisation
- [x] First public release (v0.2.1: Windows, macOS, Linux, web)
- [x] Ahead of VS Code and Zed in the [feature comparison](https://www.notepadex.com/compare/) (23 December 2026: 97%)
- [ ] In the Windows Package Manager catalog (`winget install notepadex`, in review)
- [ ] New features beyond the classic editor
- [ ] Ports to other platforms

## Support

GitHub issues are NotepadEX's main source of support. [Open a new issue](https://github.com/iairu/notepadex/issues/new/choose) and we will get back to you.

- **Bug report:** something went wrong. Say what you expected and what NotepadEX did instead.
- **Feature request:** an idea or a missing feature.
- **Feedback:** a question or what you think. In the app, **? > Submit Feedback...** opens this form with your version filled in, and **? > NotepadEX Support (GitHub Issues)** opens the issue list.

Please search the [existing issues](https://github.com/iairu/notepadex/issues?q=is%3Aissue) first. See also [SUPPORT.md](.github/SUPPORT.md).

## Contributing

Bugs and ideas go to the [issue tracker](https://github.com/iairu/notepadex/issues/new/choose), as described under [Support](#support).

Open pull requests against the `develop` branch; they are squash-merged there. `develop` is merged into `main` through a pull request once it has gathered 10 or more commits and its CI passes.

CI does not run on every commit or feature pull request. It runs on pull requests from `develop` into `main` and on pushes to `main`: formatting, Clippy with warnings as errors, the tests, the web app build and the Windows release with its installer tests and app artifacts. To get an app build of `develop` in between, start the NotepadEX workflow by hand from the Actions tab.

### Releasing

Every push to `main` is released automatically by the [release workflow](.github/workflows/release.yml), once CI has passed on that commit. It builds the Windows .zip and .msi, the macOS .dmg and .zip, the Linux .tar.gz, .AppImage and .deb and the web app, tags the commit and publishes a GitHub release with notes generated from the merged pull requests. Nothing is released when CI fails.

The version is the newest release's with the patch number raised by one (0.2.6, then 0.2.7, and so on). For a new minor or major version, set it in `Cargo.toml` (for example `0.3.0`) and merge that through `develop` to `main`; the next release uses it.

The website follows on its own: [`website/build.mjs`](website/build.mjs) reads the published releases from GitHub, makes a download page for any release that has no hand-written one in `website/content/downloads/`, and points every download button and the `notepadex.com/downloads/latest/...` links at the newest release. After publishing, the release workflow rebuilds the site through a Vercel deploy hook (the `VERCEL_DEPLOY_HOOK` secret).

When started by hand (it does not run on releases), the [winget workflow](.github/workflows/winget.yml) submits a release's .msi to [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) as `iairu.notepadex` (it needs the `WINGET_TOKEN` secret); see [packaging/winget/README.md](packaging/winget/README.md).

A release can also be made by hand by pushing a tag that matches `Cargo.toml`: `git tag v0.3.0 && git push origin v0.3.0`. A tag with a hyphen, such as `v0.3.0-beta.1`, is published as a pre-release.

## Credits

The editing model follows [Scintilla](https://www.scintilla.org/) and Lexilla by Neil Hodgson.

Syntax highlighting uses [tree-sitter](https://tree-sitter.github.io/) and its grammars, with the highlight queries of [zedex](https://github.com/iairu/zedex) (from [Zed](https://zed.dev)) and, for a few languages, of [nvim-treesitter](https://github.com/nvim-treesitter/nvim-treesitter) (Apache-2.0); the colours come from the Style Configurator themes.

The default themes, Catppuccin Latte (light) and Catppuccin Frappé (dark), and their Macchiato and Mocha flavours come built in from [Catppuccin for Zed](https://github.com/catppuccin/zed) (MIT).

## Star history

<a href="https://star-history.com/#iairu/notepadex&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=iairu/notepadex&type=Date&theme=dark">
    <img alt="Star history chart for iairu/notepadex" src="https://api.star-history.com/svg?repos=iairu/notepadex&type=Date" width="640">
  </picture>
</a>

If NotepadEX is useful to you, a ⭐ helps other people find it.

## License

NotepadEX is free software under the [GNU General Public License, version 3 or later](LICENSE).

It derives from, and uses code from, two projects, and [LICENSE](LICENSE) carries the terms of both:

- **Notepad++**, Copyright (C) Don HO and contributors, under the GNU GPL version 3 (with the clarifications of its COPYING file).
- **Zed**, through the [zedex](https://github.com/iairu/zedex) fork, Copyright Zed Industries, Inc., under GPL-3.0-or-later, with some library crates (such as `sum_tree`, `collections` and `gpui`) under the Apache License 2.0.

The diagrams are inspired by **[UMLet](https://www.umlet.com)**, 2001+, GNU GPL 3.0, by M. Auer and A. Fuernweger (former developers: T. Bretterbauer, J. Thöndel, E. Blümelhuber, J. Poelz, L. Meyer and T. Tschurtschenthaler). NotepadEX opens and saves its `.uxf` files with code of its own; none of UMLet's code is used.

The Excalidraw and draw.io editors contain code ported from **[Excalidraw](https://github.com/excalidraw/excalidraw)**, **[Rough.js](https://github.com/rough-stuff/rough)** and **[perfect-freehand](https://github.com/steveruizok/perfect-freehand)** (MIT) and from **[draw.io](https://github.com/jgraph/drawio)** (Apache-2.0), and use the Excalifont font (OFL-1.1). Their notices are in [crates/nex-diagram](crates/nex-diagram). NotepadEX is not affiliated with them.

The Apache License 2.0 is compatible with GPL version 3, so NotepadEX as a whole is distributed under the GPL; the Apache-licensed parts keep their own notices, and the full text of both licenses is in [LICENSE](LICENSE).

The plugin SDK, `crates/nex-plugin` and `crates/nex-plugin-api`, is under the [MIT license](crates/nex-plugin/LICENSE), so plugins can have any license.
