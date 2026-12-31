# NotepadEX roadmap

NotepadEX recreates Notepad++ in Rust: every feature, dialog and menu entry, with the
original layouts. This file tracks how the port is organised and what is done.

## Architecture

Pure Rust and cross-platform from the start (Windows, Linux, macOS).

| Crate | Role | Notepad++ counterpart |
| --- | --- | --- |
| `nex-rc` | Parser for Windows resource scripts: `#define` headers, `MENU`, `DIALOGEX` | the resource compiler |
| `nex-core` | Document model on the zedex editing core: text buffer, encodings, line endings, undo, search. No UI dependency | Scintilla document, `Buffer`, `Utf8_16` |
| `nex-syntax` | Syntax highlighting with tree-sitter, whose grammars run as WebAssembly: zedex's grammars and queries, built-in grammars and lexers for the Notepad++ languages, grammars of extensions, Style Configurator colours | Lexilla, `ScintillaEditView` styling |
| `nex-session` | Sessions of every window, kept between runs, and the hand-over of files to the running instance | `session.xml`, `-multiInst` |
| `nex-sync` | Dropbox sync of the open documents: OAuth, API client, reconciliation; hosts for desktop and browser | none: beyond Notepad++ |
| `nex-collab` | Real-time collaboration: shared documents (CRDT), the hub, encrypted connections, channels | none: beyond Notepad++ |
| `nex-xlsx` | Excel workbooks: reads the sheets, and writes changed cells while the rest of the file stays | none: beyond Notepad++ |
| `nex-voice` | Voice calls: Opus, echo cancelling, microphone and loudspeakers | none: beyond Notepad++ |
| `nex-screen` | Screen sharing: pictures of the screen, and small messages of what changed on it | none: beyond Notepad++ |
| `nex-relay` | The relay for people who cannot connect directly: a small server of its own, not part of the app | none: beyond Notepad++ |
| `nex-lsp` | Language server client: one server per language and project, on a worker thread. In the web app, servers in web workers (`crates/nex-lsp/web`) | none: beyond Notepad++ |
| `nex-foreign` | Keeps code of other programs out of NotepadEX on Windows: where libraries are loaded from, and the hooks of other programs | none: beyond Notepad++ |
| `nex-letters` | The letters as Windows draws them, with GDI or DirectWrite (Preferences > MISC. > rendering mode) | the rendering modes of Scintilla |
| `nex-profile` | The profiler: records Python, Node.js, Ruby and Java from the inside and compiled programs from the outside, reads the profiles of other tools, and works out the time of functions and lines | none: beyond Notepad++ |
| `nex-db` | Databases: SQLite, PostgreSQL, MySQL and SQL Server connections on a worker thread, a splitter of SQL scripts, designs of tables, export of results. SQLite runs in a `nex-cell` that has only the files of its database (`nex-db/src/apart`) | none: beyond Notepad++ |
| `nex-cell` | A process that shuts itself in, without files, network or other programs. The desktop app reads pictures, PDFs, and Word, EPUB, HTML and Excel files in it (`notepadex/src/apart`), and SQLite databases (`nex-db/src/apart`) | none: beyond Notepad++ |
| `nex-video` | The pictures of videos in Markdown documents, by the decoders the system has: Media Foundation (in a `nex-cell`), AVFoundation or the program `ffmpeg` | none: beyond Notepad++ |
| `nex-ext`, `nex-ext-host` | Zed (zedex) extensions: installing them, and running their WebAssembly code in wasmtime, and in the web app in the browser | none: beyond Notepad++ |
| `nex-plugin-api`, `nex-plugin` | NotepadEX's own plugins: what they and the application say to each other, and the SDK to write them with ([PLUGIN_SDK.md](PLUGIN_SDK.md)) | none: beyond Notepad++ |
| `nex-shell` | "Edit with NotepadEX" in the Windows 11 Explorer context menu | `NppShell` |
| `notepadex` | The application: window, menus, toolbar, tabs, editor widget, dialogs, panels, commands, Notepad++ plugin host. Also built for the browser as the web app | `PowerEditor/src` |

Principles:

- **The original resources are the source of truth for the UI.** `resources/npp` holds the
  Notepad++ `.rc` files and headers unmodified. The menu bar and all dialogs are built from
  them at startup, so captions, command identifiers and control positions cannot drift from
  Notepad++. Dialog units are converted to pixels as Windows does for the dialog font.
- **Command identifiers are the original `IDM_*` values.** `commands.rs` mirrors
  `NppCommands.cpp`, which keeps porting a command a local change and lets macros,
  shortcuts and (later) plugins use the same numbers.
- **Tables that live in C++ are generated**, not retyped: `tools/gen_tables.py` extracts the
  default shortcuts and the toolbar layout.
- The GUI toolkit is egui/eframe. The editor is a custom widget on top of `nex-core`.
- Since v0.2 every dialog and the Preferences window have a modern look, while keeping the
  controls, captions and page order of Notepad++.

## Milestones

### M1: application shell (done)

- Resource parser; all 26 scripts, 70 dialogs and the 13 top-level menus parse.
- Document model with ANSI / UTF-8 / UTF-8-BOM / UTF-16 BE / UTF-16 LE, mixed line endings,
  grouped undo/redo, plain-text search.
- Main window: full menu bar with default shortcuts, toolbar, tab bar, editor with line
  numbers, status bar.
- Working commands: File (new, open, reload, save, save as, save a copy, save all, close
  variants, exit with save prompts), Edit (undo/redo, clipboard, indent, case, duplicate,
  move and join lines, trim trailing space, EOL conversion, date/time, copy path/name),
  Search (find, replace, replace all, count, find next/previous, go to), View (zoom, next
  and previous tab), Encoding (encode in ...).
- Every other menu command reported "not implemented yet" in the status bar (all are wired
  since M7).
- Every dialog can be rendered from its template; Find/Replace, Go To, Preferences
  (navigation only) and About are wired.

### Beyond Notepad++ (done)

- Custom title bar: logo on the left, window buttons on the right, edges that resize. On macOS
  the system's own buttons are on the left and the logo is beside the command palette
  (`crates/notepadex/src/mac_window.rs`).
- Preferences > General > Menu: Auto-hide shows the menu bar, over the toolbar, while the
  pointer is at the top of the window; Focus on Alt press moves the keyboard to it. Keyboard
  Focus > Return to the editor when nothing is focused is checked by default.
- Preferences > Title Bar > Command Palette > Move to an icon in the title bar: a magnifier
  beside the window buttons in place of the box.
- Command palette in the title bar, working like the one in VS Code: `Ctrl+Shift+P` or a
  click opens it, `>` runs any menu command (fuzzy search, shortcuts shown, recently used
  first), plain text switches between open documents, `:` goes to a line, `?` lists the
  modes. `Ctrl+Shift+P` is therefore no longer "Playback" of the Macro menu.
- One order for all the palette's results (`crates/notepadex/src/palette_rank.rs`): how well
  they match, then what was used before (kept in `file_history.txt`), then how important they
  are; nothing typed: recently used, commonly used, all others.
- The palette lists everything: every main menu command, the entries of the editor and
  tab context menus ("Editor Context Menu: ...", "Tab Context Menu: ..."), the tray icon
  menu, and every Preferences page and control ("Preferences: Page: Group: Setting").
  Picking a setting opens Preferences on its page with the control outlined.
- Searchable Preferences: the search field lists, under each page, the settings on it that
  match (every word, with a few synonyms such as "color"/"colour"), and the
  `settings.json` keys that match. Clicking a setting opens its page, scrolls to it and
  flashes it; the page shown marks every matching setting.
- Tabs unused for 10 minutes sleep: their text is packed in memory and unpacked when it is
  wanted (`sleep_tabs_after` in `settings.json`). They sleep earlier when all tabs together
  take more than 256 MB (`tabs_memory_limit`), the one seen longest ago first. Pictures,
  PDFs, drawings and logs are freed too, and are back when their tab is shown.
- When the computer runs short of memory, tabs sleep sooner and the models of the built-in
  AI, dictation and text recognition are let go of. When it is almost out of it, all tabs
  out of sight sleep at once, also those with long unsaved texts
  (`crates/notepadex/src/low_memory.rs`). Only then is a helper program stopped.
- Language servers unused for 30 minutes stop, and start again when one of their files is
  looked at (`rest_after` in `lsp.json`). The errors they found stay on screen meanwhile.
- Preferences > Performance > Undo memory per document: older undo steps are kept
  compactly, and the oldest are forgotten past the limit (64 MB; 0 for no limit).
- Preferences > MISC. > Disable all animations: scrolling, menus, dialogs, the caret, the
  signs of waiting and, on Windows, the system's window effects. Disable smooth-scrolling
  next to it does only the scrolling. Both are checked by default. Where the system asks for
  less motion they are off too, unless Follow the system's reduced motion setting is unchecked.
- Preferences > Dark Mode > High Contrast: follows the system, or is on or off
  (`crates/notepadex/src/contrast.rs`). Two themes with a contrast of at least 7:1 take the
  place of the chosen one, and what no theme names has its colour from
  `crates/notepadex/src/roles.rs`. The tests in `crates/notepadex/src/uitest/contrast.rs`
  list every text below that, and below 4.5:1 otherwise.
- Preferences > MISC. > Follow the system's text size: the interface and the text of the
  documents, on Windows, GNOME (Wayland) and in the web app
  (`crates/notepadex/src/system_prefs.rs`).
- The editor scrolls by whole rows, whichever way it is scrolled. Preferences > MISC. >
  Scrolling sets how many rows and columns a notch of the mouse wheel moves; 0, the default,
  takes the setting of Windows (3 on other systems). With the Windows key (Super) held, or
  Control on macOS, everything scrolls five times as far, with Shift sideways. Ctrl and the
  wheel zoom, Cmd on macOS.
- Middle-click scrolling, as in web browsers, in the text, lists and panels; Preferences >
  MISC. > Middle-click scrolling turns it off.
- On Windows the `notepadex` and `nex` commands are optional: a tick on the installer's
  last page (`NEX_CLI=1` for msiexec), or Preferences > MISC. > Install the notepadex and
  nex commands. Both change the user's `PATH`; an update keeps what is set.
  On macOS the same setting puts them into `/usr/local/bin`; macOS asks for an
  administrator when that folder needs one.
  On Linux it is for the AppImage and the .tar.gz: the commands go into `~/.local/bin`
  when the `PATH` has it, or else into `/usr/local/bin`, with an administrator's password.
- Preferences > Highlighting > Underline incorrect syntax while typing: what the
  tree-sitter grammar cannot make sense of, in most highlighted languages and those of
  extensions, with the reason as a tooltip and a mark on the scroll bar. Typing never
  waits for it, and a language server's own error on the same line is shown instead.
- Preferences > Highlighting > Mark hidden and look-alike characters: controls that show
  code in another order than it is read in ("Trojan Source"), invisible characters and the
  text written with them, and letters of other scripts that look like Latin ones, each with
  what it is as a tooltip and a way to put it right. A bar says when a document has some.
  What is ordinary in a language or an emoji is not marked, and files that are no text
  (pictures, PDFs, programs) are not looked through (`nex_core::deceptive`).
- `settings.json` with per-language overrides, as in Zed: `tab_size`, `hard_tabs`,
  `auto_indent`, `soft_wrap`, `preferred_line_length`, `show_whitespaces`,
  `remove_trailing_whitespace_on_save`, `ensure_final_newline_on_save`, `use_autoclose`,
  `syntax_errors`, `deceptive_characters` and `gutter.line_numbers`, at the top level and in `"languages": { "Python": {...} }`,
  on top of Preferences, in NotepadEX's settings folder and in a project's
  `.zed/settings.json`. See [SETTINGS.md](SETTINGS.md).
- Everything in Preferences, the View menu and the windows with settings of their own is in
  `settings.json` too, and a change made in the program is written there. Preferences > All
  settings lists it all.
- Shortcuts that work in one place only (editor, terminal, Explorer, Search results, Agent
  Panel): Settings > Shortcut Mapper > Modify > Works in.
- Search by Meaning (Search > Search by Meaning): questions in plain language over the
  workspace folders and the notes folder. An embedding model (one inside NotepadEX, downloaded when asked for; the
  user's Ollama; OpenAI or OpenRouter when chosen) makes a vector of each passage, and results are ranked by meaning
  and by words. The index is in `semantic/` in this computer's settings folder, never in a
  shared one, and holds no text of the files. Each folder is indexed only after the user's click, which names
  the place its text goes to when that is not this computer. The agent has the same search
  as `semantic_search`. Desktop only (`crates/notepadex/src/semantic`).
- Database panel (View > Database): SQLite files, PostgreSQL, MySQL or MariaDB, and SQL Server.
  Browse tables, page through their rows, run the SQL of a document (`Ctrl+Shift+Enter` in a
  SQL document) and export results as CSV, TSV, JSON, Markdown or INSERT statements.
  Rows are changed, added and deleted in the grid; the SQL is shown before it runs, in one
  transaction in which each statement must be about exactly one row (`nex-db`'s `edit` and
  `Connection::apply`). Changing and deleting need a primary key.
  Before a document's `DROP`, `TRUNCATE`, or `DELETE` and `UPDATE` without `WHERE` runs, a
  window asks (`nex-db`'s `dangers`); on a connection marked as production, before every change.
  Auto-completion in a SQL document offers the tables and columns of the connected database
  (`nex-db`'s `complete`: it reads the words of an unfinished statement, not its grammar).
  Tables are made, changed and dropped in a window: the difference between the table and
  its design becomes SQL for each database (`design`), shown before it runs. SQLite tables
  are made anew where it cannot change them in place. A diagram shows the tables of a schema
  and their foreign keys (`database/diagram.rs`); its places are in `database-diagrams.json`.
  Explain shows a statement's plan as a tree, measured when asked (`plan`). A server is
  reached through another one with the system's `ssh -W` (`tunnel`).
  Connections are in `databases.json` without passwords; a password is saved only in the
  system's credential store. Desktop only.
- Help Book (`Shift+F1`, ? > Help Book): the documentation of notepadex.com/docs inside the
  program, in the language of the interface and offline, laid out like Preferences: chapters and a search over
  all pages on the left, the page on the right. It opens in a window, docks and floats as a
  panel (View > Help Book) or stays in a tab, and moves between them at the page being read.
  Its Reference chapter is made from the running program: every shortcut as it is set now,
  every command, and every setting as a link that opens Preferences there. The pages are
  `website/content/docs/<language>`, embedded by `build.rs` (`crates/notepadex/src/help`); what
  a translation lacks is in English, as on the website. The web app fetches its language's pages
  from `help/`, beside it.
- Go to File, as in VS Code and Zed: `Ctrl+P` (or File > Go to File...) opens the palette
  on documents and the files of the Folder as Workspace folders, matched by name or path
  (`.git`, `node_modules`, `target` and hidden folders are left out). `Ctrl+P` therefore
  no longer prints while the palette is on; Print keeps it when Title Bar > Command
  Palette > Disable is checked or another command is given the key.
- Find in Files with an index (`nex-index`, `crates/notepadex/src/search_index.rs`): of each text
  file of the workspace folders it knows which sequences of three characters are in it, and a
  search does not open files that lack one its matches need. The index only rules files out: each
  search asks the disk for the size and times of every file and reads those that changed, so its
  results never depend on a file watcher. The indexes are in `search-index/` in this computer's
  settings folder. Desktop only.
- Millions of results (`crates/notepadex/src/hits.rs`): a word most files have is found by reading
  them, so a file is read in one go, its lines are worked out from the bytes, and the hits of a
  file share one copy of their lines. The Search results window works out the lines in view and
  lists none of the others, wrapped or not. It shows 2,048 characters of a line, as Notepad++.
- Recent folders: every folder opened as workspace is remembered (15 at most). File >
  Recent Folders and the palette's `~` mode open one again in place of the workspace.
- Saved workspaces (`crates/notepadex/src/saved_workspaces.rs`): File > Workspaces gives the
  open files, split views, panels and folders a name and brings them back; no folder is needed.
  The open one is kept up to date. In `workspaces.json` of this computer's settings folder.
- Daily notes, as in Obsidian and Logseq: File > Daily Notes > Today's Daily Note
  (`Ctrl+Alt+D`) opens the note named after today's date (`yyyy-MM-dd.md` in
  `Documents/NotepadEX/Daily notes`), made from the daily note template the first time;
  yesterday's and tomorrow's notes too. Daily Notes Settings chooses the folder, the name
  (a date picture, where `/` makes folders) and the template.
- File > Scratchpad: one document that saves itself a moment after every change.
- File > Quick Note: a shortcut that works in every program (Ctrl+Alt+Shift+M, can be changed or turned off) opens a small window; the note goes to the daily note, the Scratchpad or the tasks.
- View > Hide Passwords and Keys: dots in the text and bars in the panels, terminals and the hex editor in their place.
  Copied ones stay out of the clipboard history (Preferences > MISC.).
- File > Lock NotepadEX (Ctrl+Shift+F12) and a lock after some minutes without use: the files are hidden until the master password is entered.
- File > New from Template: a new document from a file of the templates folder (three
  examples to start with); Save as Template keeps the current document as one. Templates
  fill in `{{date}}`, `{{time}}`, `{{datetime}}`, `{{date:dddd d MMMM yyyy}}`,
  `{{yesterday}}`, `{{tomorrow}}`, `{{title}}`, `{{filename}}` and put the caret at
  `{{cursor}}`. The web app keeps notes, templates and the scratchpad in the browser.
- Right-click menus of the editor (`contextMenu.xml`, Settings > Edit Popup ContextMenu) and of the tabs (`tabContextMenu.xml`), applied when saved.
- Themes: the light mode and the dark mode tones of Notepad++ (Preferences > Dark Mode)
  colour the whole window, the custom title bar included. NotepadEX starts in dark mode
  with the black tone. The title bar's logo is yellow on the black tone, white on the
  other dark tones and black in light mode. The "Customized" tone has its colour pickers.
- File > Collaborate: several people edit the same documents at once, with everybody's
  carets and selections, connected directly with an invitation, or through a relay
  (`nex-relay`), which the web app joins with and shares documents and folders through, too. A whole project
  folder can be shared: the others browse, open, search and save its files in the Shared Project
  panel, and create, rename and delete them. The one who shares can show a terminal and let the
  others type in it. Everybody can show a screen. Voice calls, in the web app too,
  and channels where the same people meet again and keep notes, need no server either. See
  [COLLABORATION.md](COLLABORATION.md).
- Dropbox sync of the open documents (`Settings > Dropbox Sync...`): what is open is in
  the user's Dropbox app folder and open on all their devices, desktop and web; closing a
  document removes it from the cloud. Synced folders keep whole folders the same on every
  desktop, with merging and older versions. See [SYNC.md](SYNC.md).

### Web app (done)

- The same `notepadex` crate compiles to WebAssembly and runs at <https://www.notepadex.com/app/>.
  Nothing is rewritten for the web, so a feature that lands in the desktop program is in the
  web app with the next deployment.
- `platform/` holds what differs: `native.rs` (file dialogs, the file system) and `web.rs`
  (the browser's file picker, downloads, local storage). New code that touches files or the
  clock goes through it, so both builds keep working. CI builds the web app on every change.
- A browser has no file system to save into: Open reads the chosen files, Save hands the
  file back as a download (the share sheet in an app on an iPhone home screen), and the open
  documents, saved or not, are kept in the browser between visits (`session.rs`).
- Installable (PWA): a manifest, a service worker that keeps the app on the device for use
  without a connection, and "Add to Home Screen" on iPhone and iPad with the glass icon.
- On phones and tablets a finger scrolls the text, a tap places the caret, a long press
  selects a word, and the menu bar, toolbar and status bar scroll sideways.

### M2: editor engine parity (done)

Bookmarks and the bookmark margin, overtype mode, Show Symbol (spaces, tabs, end of line,
indent guides, wrap symbol), brace matching, word wrap, check marks on menu entries.
Multiple carets and Multi-Editing (Ctrl+click, Alt+Shift+arrows, multi-select all/next),
column (rectangular) selection and the Column Editor, the Scintilla key table in the
Shortcut Mapper, wide (CJK) characters on the grid with inline input method composition,
local time for Insert Date Time, zoom with Ctrl+Plus/Minus and Ctrl+mouse wheel, Add Cursor
Above/Below (Ctrl+Alt+Up/Down), Go Back/Forward (Alt+Left/Right), the editor drawn in the
Style Configurator's font (name, size, bold, italic), `.editorconfig` settings applied to
the files they cover, and the large-file limits of Preferences > Performance.
Preferences > Fonts sets an editor font for every theme (size, weight, line height, letter
spacing), previewed in light and dark, from a list that shows each font in its own letters
and is searched by typing and filtered by kind. It also sets programming ligatures, OpenType features, a list of fallback fonts,
colour emoji and text fitted to the pixels of the screen at any display scale.
Preferences > Background Image puts a picture behind the text, in a corner or the middle,
with its opacity and size, and another one behind the terminal panel.

### M3: syntax highlighting (done)

Every entry of the Language menu, highlighted with tree-sitter grammars or ported lexers,
`langs.model.xml` and `stylers.model.xml`, folding (fold margin and Fold/Unfold Level n),
the Style Configurator with the Notepad++ themes and the themes of Zed extensions.

### M4: search (done)

Normal, Extended and regular-expression modes (Boost pattern syntax and replace formats), Find in
Files / Projects, Mark with the five mark styles, the search results panel, incremental
search, Find Characters in Range, Smart Highlighting, search history.

### M5: settings and persistence (done)

`config.xml`, `shortcuts.xml` and `session.xml` compatible with Notepad++, every Preferences
page wired, the Shortcut Mapper, recent files, the Backup page and File > Load Session /
Save Session, which read and write all of Notepad++'s `session.xml` (bookmarks, folds,
language, selection, scroll position, views and clones, read-only, tab colours, unsaved
backups). The save prompt has Yes to all and No to all when several documents are unsaved;
on Windows it is a dialog of the system.

Sessions (`nex-session`): every window has a session that comes back at the next launch,
unsaved text included, so quitting the last window does not ask about unsaved documents. A
second launch hands its files to the running NotepadEX, which adds them to its session; when
NotepadEX is not running they join the previous session. Windows that were open at the last
quit come back as windows of their own. The split views come back in their places and sizes, and
each document as it was shown (log viewer, Live Markdown, hex, a drawing as its text). Command line: the Notepad++ switches plus
`--session <id>` and `--new-window`.

### M6: panels and views (done)

Docking manager (dock on any side, float, drag by the caption), split views (move/clone to
the other view, or drag a tab to an edge of any view to split it there, side by side or
stacked, as many times as wanted; in the middle of the view or out of the window it opens in
a new window, and over another NotepadEX window it moves there), Document Map, Document List, Function List, Folder as
Workspace (a live tree that follows changes made by other programs, with drag and drop to
move or copy files), Project Panels, Clipboard History, Character Panel. Every dialog opens
in a window of its own, modal or modeless as in Notepad++.

### M7: remaining features (done)

Macros (record, playback, save, run multiple times), Run menu, User Defined Languages,
auto-completion and call tips, printing, hash tools, encodings and the character-set menu (ISO 8859-10 included),
file change monitoring, localization (`nativeLang.xml`, 23 languages for the docs and
website), dark mode with the Customized tone, tray icon, command line arguments.

### M8: plugins and platform integration (done)

The Notepad++ plugin API (plugins load and dock their panels) and Plugins Admin, native file
dialogs, Windows installer and the Explorer context menu entry.

### Beyond Notepad++ (done since M1)

Language servers (completion, hover, diagnostics, symbols, inlay hints), Zed extensions
(grammars, themes, icon themes, language servers, slash commands, debug adapters), a
debugger, NotepadEX's own WebAssembly plugins with a plugin SDK, git with gutter marks, inline blame, a branch picker, staging single hunks,
interactive rebase, reset, tags, worktrees, undo of the last git action and a
merge-conflict resolver, a terminal, Markdown preview, compare view, image and PDF
viewers, breadcrumbs and outline, sticky scroll, a minimap with search, git and diagnostic marks, tasks and runnables, formatters and format on save,
WSL support, settings profiles, an MCP server (Preferences > MCP Server), the Integrations page, the
Agent Panel and Inline Assist on Ollama (with external ACP agents like Claude Code, MCP server tools, rules files, checkpoints and several jobs at once, each in a git worktree of its own), Dropbox sync with synced sessions, UMLet diagrams
(crate `nex-umlet`: `.uxf` files read, drawn, edited and exported by our own code), and
Excalidraw and draw.io editors (crate `nex-diagram` for both formats, `crates/notepadex/src/diagram` for the canvas), and conversion between those
formats, UMLet and canvases (crate `nex-redraw`).

## Next

1. Close the remaining parity gaps below.
2. New features (the "EX" in NotepadEX).
3. Ports to more platforms: macOS packaging, Linux packages, and the web app.
4. The Windows Package Manager catalog: `winget install notepadex` (package `iairu.notepadex`) is in review.

## Known gaps

The open gaps against Notepad++ and Zed, each with its status and a rough effort, are listed
on [notepadex.com/compare](https://www.notepadex.com/compare/#register).
