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

## Project status

**NotepadEX is in early development.** The [latest release](https://github.com/iairu/notepadex/releases/latest), v0.6.0, is out for Windows, macOS, Linux and the web. Most of the menus, dialogs and shortcuts are in place, and work continues.

**Coming to winget:** `winget install notepadex` (package `iairu.notepadex`) is in review in the Windows Package Manager catalog. Until it is accepted, use the [installer or portable zip](#download).

In numbers, on `develop` today: about 150,000 lines of Rust in 11 crates, 638 tests, 222 merged pull requests and 13 releases since the project started on 8 December 2026, an interface in 96 languages from Notepad++'s translations, and [documentation](https://www.notepadex.com/docs/) in English and 22 translations.

Claude and other AI assistants can work with the open documents through NotepadEX's built-in MCP server, which is off until you turn it on in Preferences > MCP Server. See [docs/MCP.md](docs/MCP.md).

NotepadEX also has Zed's agent panel and inline assistant, running on the models of your own [Ollama](https://ollama.com) server: View > Agent Panel reads, edits and creates files in your project (each change waits for your Allow), and Edit > Inline Assist (Ctrl+Shift+I) rewrites the selection. See [docs/AGENT.md](docs/AGENT.md).

## How it compares

NotepadEX compared with nine other editors and note apps, as the share of 72 features in 8 areas that each one has built in (partial counts half; plugins and extensions count nothing), checked on 20 December 2026 with everything in v0.6.0. The full matrix, with notes on every cell and the list of NotepadEX's open gaps, is on [notepadex.com/compare](https://www.notepadex.com/compare/).

| Product | All | Platform | Editing | Code tools | AI | Notes | Files and sync | Customizing | Help and integrations |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| **NotepadEX** | **87%** | 94% | 97% | 91% | 100% | 58% | 79% | 93% | 100% |
| VS Code | 69% | 72% | 75% | 100% | 100% | 15% | 57% | 86% | 75% |
| Zed | 67% | 67% | 78% | 100% | 100% | 15% | 64% | 64% | 75% |
| Obsidian | 56% | 56% | 56% | 9% | 0% | 92% | 79% | 79% | 50% |
| OneNote | 48% | 67% | 19% | 0% | 40% | 73% | 100% | 43% | 100% |
| Logseq | 45% | 72% | 31% | 9% | 0% | 77% | 64% | 64% | 25% |
| Sublime Text | 44% | 61% | 91% | 32% | 0% | 4% | 43% | 57% | 13% |
| Notepad++ | 42% | 56% | 72% | 23% | 0% | 8% | 29% | 100% | 25% |
| Typora | 32% | 33% | 28% | 9% | 0% | 46% | 43% | 57% | 38% |
| Notepad | 23% | 33% | 16% | 0% | 30% | 27% | 14% | 36% | 63% |

NotepadEX has 62.5 of the 72 features, up from 53 (74%) on 17 December, before v0.5.0. VS Code has 49.5 and Zed 48.5. Zed and VS Code are still ahead on hosted AI models, SSH projects and containers, real-time collaboration and a fuller debugger, and the note apps on a graph view, tags and queries, canvases and images inside the document.

NotepadEX covers nearly everything Notepad++ and Sublime Text do, and adds:

- **Everywhere:** a web app, WSL support, and opening and saving files over SFTP/SSH.
- **Code tools:** a command palette, language servers, a terminal with split panes, search, clickable paths, pictures and command results, git with inline blame, a branch picker, hunk staging and a merge-conflict resolver, a compare view for files and folders, a three-way merge editor that git can use as its merge tool, breadcrumbs, sticky scroll, a minimap with search, git and diagnostic marks, a debugger, Zed's tasks and runnables, a REPL that runs `# %%` cells and selections in Jupyter kernels with the output under the code, Jupyter notebooks (`.ipynb`), Prettier and formatter commands, and a local history of every save.
- **HTTP client:** requests in `.http` files sent from the editor, the response beside them, with variables, environments, history and cURL in and out. See [docs/HTTP_CLIENT.md](docs/HTTP_CLIENT.md).
