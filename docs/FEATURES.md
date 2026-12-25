# NotepadEX features

[README](../README.md) · [Documentation](https://www.notepadex.com/docs/) · [Compare](https://www.notepadex.com/compare/) · [Roadmap](ROADMAP.md)

NotepadEX covers nearly everything Notepad++ and Sublime Text do. This page lists what it adds, and how it compares with nine other editors. The interface is available in 96 languages, from Notepad++'s translations.

## What NotepadEX adds

- **Everywhere:** a web app that opens and saves your folders in place, WSL support, and opening and saving files over SFTP/SSH.
- **Trusted folders:** a project's own files (its formatter settings, build files, git filters and hooks) start no program until you trust its folder.
- **Restricted Mode:** tasks, tests, debugging, terminals and notebooks in a folder you do not trust run without access to your other files and to sites you did not allow, on Linux and macOS, and on Windows once you set it up. **Run > Restricted Mode** turns it on for any project. See [Restricted Mode](TESTS.md#restricted-mode).
- **Limited programs:** on Linux and macOS, and on Windows once you set it up, external agents, MCP servers and language servers open the project and their own files, not the rest of your home folder. See [What programs may open](AGENT.md#what-programs-may-open).
- **Limited Notepad++ plugins:** on Windows, once you set it up, a plugin opens the workspace and the plugins' folders only, and connects only to the sites you list.
- **Works without good graphics:** on Windows without a working OpenGL driver (remote desktops, virtual machines, old drivers) the window is drawn with DirectX 12, if need be without a graphics card.
- **Helper programs:** what each language server, agent and MCP server uses, and a limit that stops one before it slows down the computer.
- **Freeze and crash reports:** they say where NotepadEX hung or failed, and stay on your computer until you attach one to an issue. See [docs/RECOVERY.md](RECOVERY.md#when-the-window-hangs).
- **Extension permissions:** a Zed extension asks before it downloads, sends data or starts a program, and is stopped when it uses too much time or memory.
- **Extension updates you can check:** an update of a Zed extension shows what it changes, file by file, before it is installed, and the version before it is kept to go back to.
- **Code tools:** a command palette, language servers, a terminal with split panes, search, clickable paths, pictures and command results, git (which in large repositories looks only at the files that changed) with inline blame, a branch picker, hunk staging, interactive rebase, worktrees, undo of the last git action and a merge-conflict resolver, a compare view for files and folders, a three-way merge editor that git can use as its merge tool, breadcrumbs, sticky scroll, a minimap with search, git and diagnostic marks, a debugger that also works on SSH servers, in dev containers and in WSL, a picker for the Python environment (a project's `venv` folder by default, or any that is linked) and the version of Node.js, Rust, Go or Java of each project, a database panel for SQLite, PostgreSQL, MySQL and SQL Server with completion of table and column names, query plans, connections through SSH, a designer for tables and a diagram of their links, a [test explorer](TESTS.md) for Rust, Python, JavaScript, TypeScript, Go, Java, C#, C++, PHP and Ruby with coverage in the margin, which can run the affected tests on every save, a [profiler](PROFILER.md) that shows the slow lines in the editor and a flame graph, Zed's tasks and runnables, a REPL that runs `# %%` cells and selections in Jupyter kernels with the output under the code, Jupyter notebooks (`.ipynb`) with tables, interactive widgets, input and kernels on servers, in containers and on Jupyter servers, and Prettier and formatter commands.
- **Writing:** Zen Mode fills the screen with the text alone, and Typewriter Mode keeps the line you type in the middle of the window; each works alone or with the other.
- **Settings profiles:** named sets of preferences, shortcuts, theme, extensions and panels, switched at once, tied to folders, exported and synced, and imported from VS Code or an installed Notepad++. See [docs/PROFILES.md](PROFILES.md).
- **Automatic saving:** files save themselves after a pause in the typing and when you switch to another tab or program. Off by default, for all files or folder by folder (**File > Automatic Saving**). If another program changed the file, you are asked before it is overwritten.
- **Fonts:** a list with every font in its own letters, search, filters and a preview, ligatures, OpenType features and fallback fonts.
- **Encrypted unsaved text:** with a key in the system's credential store, or with a [master password](RECOVERY.md#master-password) where there is none.
- **Lock when away:** with a master password, the files are hidden after some minutes without use or with Ctrl+Shift+F12. [Details](RECOVERY.md#lock).
- **Backup and moving:** settings, sessions, unsaved text, plugins and passwords in one password-protected file, for a new computer. See [docs/BACKUP.md](BACKUP.md).
- **HTTP client:** requests in `.http` files sent from the editor, the response beside them, with variables, environments, history and cURL in and out; HTTP/2, WebSocket connections, gRPC calls, and scripts that check the answers. See [docs/HTTP_CLIENT.md](HTTP_CLIENT.md).
- **Web pages:** an HTML page in your browser updates as you type, with its CSS and JavaScript, and opens on your phone when you allow it.
- **Data files:** JSON, YAML, TOML and XML as an editable tree beside the text, with JSONPath and XPath queries, formatting that keeps comments, sorting, conversion between the four, and JSON Schema checks.
- **Tables:** CSV files as a spreadsheet with formulas, a filter for each column, pivot tables and charts, and Excel workbooks that open, change and save with their formatting, charts and macros kept.
- **GitHub and GitLab:** the repository's pull or merge requests and issues in a panel: comments on lines, reviews, checks, checking out, creating, merging, closing and labels.
- **Huge files:** logs of many gigabytes open at once, read from the disk as you go, with go to line, search, replace, editing and saving.
- **Editing:** split views in any shape, Vim and Helix modes, VS Code / Sublime Text / JetBrains / Emacs keymaps with a which-key popup, snippets of your own or from Zed extensions with places to fill in, built-in spell check, offline grammar and style check, rainbow brackets, incorrect syntax underlined as you type, `.editorconfig`, Ctrl+P to any file, and shaped right-to-left and Indic text.
- **AI:** completions as you type, an agent panel and inline assist forked from Zed, all on local Ollama models, completions from GitHub Copilot or from a small model inside NotepadEX too (downloaded only if you want it, then offline), and a built-in MCP server for Claude and other agents.
- **Dictation:** speech to text at the caret and transcripts of audio files, by a Whisper model that runs on your computer.
- **Search by meaning:** a question in plain language finds the code or the notes that answer it, with a small model inside NotepadEX (an optional download) or an embedding model of your own Ollama, and an index that stays on your computer. The agent can use it too.
- **Notes:** Live Markdown Editing with a formatting bar, tables, formulas and diagrams rendered while you type, handwriting with a pen inside a note, recordings kept in the note with a transcript to click, a Markdown preview with pictures, math and Mermaid, `[[wiki links]]` that follow a renamed or moved note, with backlinks and a graph view with groups, local graph and timelapse, note properties edited as fields, live tables, lists and cards of notes from Dataview queries and Obsidian Bases, daily notes and templates, a quick note from any program with a shortcut, Kanban boards and a To-Do panel with a calendar and reminders, both on plain Markdown, CSV files as a spreadsheet with formulas, Markdown table tools, and a notes folder published as a website with links, search, the graph and diagrams, as plain files for any web host.
- **Diagrams:** UMLet's `.uxf` files open, change and save in the editor: 18 palettes of UML and other elements, described in plain text, on a grid where relations stay attached, with export to SVG, PDF, PNG, JPEG, GIF, BMP and EPS, also from the command line. Excalidraw drawings (`.excalidraw`) and draw.io diagrams (`.drawio`) open, change and save in editors of their own, written in Rust. All are shown in the colours of your theme, and the files keep theirs. **Convert** makes any of these, or a canvas, out of any other.
- **Together:** several people edit documents or a whole project folder at once and see each other's carets, connected directly and encrypted, without an account, or through a relay of your own that cannot read along. Others can create, rename and delete files in a shared folder, and use a terminal you share for as long as you let them. The web app can join, and share documents through your relay. Talk in voice calls, and meet again in channels that keep shared notes. See [docs/COLLABORATION.md](COLLABORATION.md).
- **Files:** a log viewer with levels, filters and logs merged by time, a VS Code-style Explorer with Open Editors, Outline and Timeline, sessions that read and write Notepad++'s `session.xml`, password-protected files, a native print dialog and Export to PDF, Markdown exported to and imported from Word, EPUB and HTML without Pandoc, an image viewer, and a PDF viewer with contents, page thumbnails, links, highlights, comments and forms. The desktop app reads pictures, PDFs, and Word, EPUB, HTML and Excel files in a separate process without files or network.
- **Synced folders:** whole folders kept the same on every desktop through your Dropbox, Google Drive or OneDrive, open or not, with changes merged and older versions kept for 30 days. See [docs/SYNC.md](SYNC.md#synced-folders).
- **End-to-end encrypted sync:** documents, sessions, settings and folders in Dropbox, Google Drive or OneDrive can be encrypted with a password only you know, names included. If the service returns old files or leaves some out, NotepadEX changes nothing and warns you. See [docs/SYNC.md](SYNC.md#end-to-end-encryption).
- **Extending:** NotepadEX's own sandboxed WebAssembly plugins on every platform and in the web app ([docs/PLUGIN_SDK.md](PLUGIN_SDK.md)), Lua scripts with a console, events and shortcuts, Zed extensions of all nine kinds (themes, icon themes and languages in the web app too), Notepad++ plugin DLLs on Windows, and an Integrations page (MCP clients, GitHub Gist, chat webhooks, Dropbox).

## How it compares

NotepadEX compared with nine other editors and note apps, as the share of 72 features in 8 areas that each one has built in (partial counts half; plugins and extensions count nothing), checked on 23 December 2026 on `develop`. The full matrix, with notes on every cell and the list of NotepadEX's open gaps, is with the typing speed measurements on [notepadex.com/compare](https://www.notepadex.com/compare/).

| Product | All | Platform | Editing | Code tools | AI | Notes | Files and sync | Customizing | Help and integrations |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| **NotepadEX** | **98%** | 94% | 100% | 100% | 100% | 100% | 93% | 93% | 100% |
| VS Code | 69% | 72% | 75% | 100% | 100% | 15% | 57% | 86% | 75% |
| Zed | 67% | 67% | 78% | 100% | 100% | 15% | 64% | 64% | 75% |
| Obsidian | 56% | 56% | 56% | 9% | 0% | 92% | 79% | 79% | 50% |
| OneNote | 48% | 67% | 19% | 0% | 40% | 73% | 100% | 43% | 100% |
| Logseq | 45% | 72% | 31% | 9% | 0% | 77% | 64% | 64% | 25% |
| Sublime Text | 44% | 61% | 91% | 32% | 0% | 4% | 43% | 57% | 13% |
| Notepad++ | 42% | 56% | 72% | 23% | 0% | 8% | 29% | 100% | 25% |
| Typora | 32% | 33% | 28% | 9% | 0% | 46% | 43% | 57% | 38% |
| Notepad | 23% | 33% | 16% | 0% | 30% | 27% | 14% | 36% | 63% |

NotepadEX has 70.5 of the 72 features, up from 62.5 (87%) on 20 December. VS Code has 49.5 and Zed 48.5. It is still behind on three: a phone and tablet app of its own, syncing more than the open documents between devices (synced folders came after this count, for the desktop), and giving screen readers the whole document (they get it since this count, in the web app too).
