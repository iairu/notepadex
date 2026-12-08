# NotepadEX roadmap

NotepadEX recreates Notepad++ in Rust: every feature, dialog and menu entry, with the
original layouts. This file tracks how the port is organised and what is done.

## Architecture

Pure Rust and cross-platform from the start (Windows, Linux, macOS).

| Crate | Role | Notepad++ counterpart |
| --- | --- | --- |
| `nex-rc` | Parser for Windows resource scripts: `#define` headers, `MENU`, `DIALOGEX` | the resource compiler |
| `nex-core` | Document model: rope buffer, encodings, line endings, undo, search. No UI dependency | Scintilla document, `Buffer`, `Utf8_16` |
| `nex-sync` | Dropbox sync of the open documents: OAuth, API client, reconciliation; hosts for desktop and browser | none: beyond Notepad++ |
| `notepadex` | The application: window, menus, toolbar, tabs, editor widget, dialogs, commands. Also built for the browser as the web app | `PowerEditor/src` |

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
- Every other menu command reports "not implemented yet" in the status bar.
- Every dialog can be rendered from its template; Find/Replace, Go To, Preferences
  (navigation only) and About are wired.

### Beyond Notepad++ (done)

- Custom title bar: logo on the left, window buttons on the right, edges that resize.
- Command palette in the title bar, working like the one in VS Code: `Ctrl+Shift+P` or a
  click opens it, `>` runs any menu command (fuzzy search, shortcuts shown, recently used
  first), plain text switches between open documents, `:` goes to a line, `?` lists the
  modes. `Ctrl+Shift+P` is therefore no longer "Playback" of the Macro menu.
- The palette lists everything: every main menu command, the entries of the editor and
  tab context menus ("Editor Context Menu: ...", "Tab Context Menu: ..."), the tray icon
  menu, and every Preferences page and control ("Preferences: Page: Group: Setting").
  Picking a setting opens Preferences on its page with the control outlined.
- Right-click menus of the editor (default `contextMenu.xml`) and of the tabs.
- Themes: the light mode and the dark mode tones of Notepad++ (Preferences > Dark Mode)
  colour the whole window, the custom title bar included. NotepadEX starts in dark mode
  with the black tone. The title bar's logo is yellow on the black tone, white on the
  other dark tones and black in light mode. To do: the "Customized" tone's colour pickers.
- Dropbox sync of the open documents (`Settings > Dropbox Sync...`): what is open is in
  the user's Dropbox app folder and open on all their devices, desktop and web; closing a
  document removes it from the cloud. See [SYNC.md](SYNC.md).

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

### M2: editor engine parity, part 1 (in progress)

Done: bookmarks with the bookmark margin (toggle, next, previous, clear, inverse, cut /
copy / delete bookmarked lines, delete the others), overtype mode with the INS/OVR status
field, Show Space and Tab / End of Line / All Characters, brace matching highlight, Go to
Matching Brace and Select All In-between, indent guides (View > Show Symbol > Show Indent
Guide), word wrap (View > Word wrap, breaking after spaces; Up and Down move by rows) with
View > Show Symbol > Show Wrap Symbol, check marks on menu entries.

To do: multiple carets and column selection, the Scintilla key
table (`scintKeyDefs`), Unicode column widths, proper local time, large-file handling.

### M3: syntax highlighting

`langs.model.xml` and `stylers.model.xml` loading, the lexer framework, ports of the
Lexilla lexers (most used languages first, then the rest of the Language menu), folding,
Style Configurator, themes.

### M4: search

Extended and regular-expression modes, Find in Files / Projects, Mark, the search results
panel, incremental search, Find Characters in Range, Smart Highlighting, search history.

### M5: settings and persistence

`config.xml`, `shortcuts.xml`, `session.xml` read and write compatible with Notepad++;
every Preferences page wired control by control (including the controls Notepad++ shows,
hides and moves at run time); Shortcut Mapper; recent files; session restore and backup
snapshots.

Done: sessions (`nex-session`). Every window has a session that comes back at the next launch,
unsaved text included, so quitting the last window does not ask about unsaved documents. A
second launch hands its files to the running NotepadEX, which adds them to its session; when
NotepadEX is not running they join the previous session. Windows that were open at the last
quit come back as windows of their own. Command line: `-multiInst`, `-nosession`,
`--session <id>`, `--new-window`. To do: File > Load Session / Save Session with Notepad++'s
`session.xml`, the Backup page of Preferences.

### M6: panels and views

Docking manager, second view (move/clone to other view), Document Map, Document List,
Function List, Folder as Workspace, Project Panels, Clipboard History, Character Panel.

### M7: remaining features

Macros, Run menu, User Defined Languages, auto-completion and call tips, printing,
Column Editor, hash tools, encoding conversion and the character-set menu, file change
monitoring, localization (`nativeLang.xml`), dark mode, tray icon, command line arguments.

### M8: plugins and platform integration

Plugin API and Plugins Admin, native menus and file dialogs per platform, separate OS
windows for dialogs, installers.

## Known gaps in M1

- Dialogs float inside the main window instead of being separate OS windows.
- Dialogs that Notepad++ rearranges at run time (for example Style Configurator) show all
  template controls until their logic is ported.
- Characters wider than one cell (CJK) are not aligned yet.
- "Insert Date Time" uses UTC.
