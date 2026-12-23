# settings.json and per-language overrides

Settings > Preferences holds Notepad++'s settings, exactly as Notepad++ lays them out.
On top of it, NotepadEX reads a `settings.json` in Zed's form, for settings that
Preferences has no page for, and for overrides that apply to one language only.

Open it with **Edit settings.json...** at the bottom of the Preferences window. The first
time, it is made from a commented template. A project can have its own
`.zed/settings.json` in its root folder, which applies on top of the global file.

```jsonc
{
  "tab_size": 4,
  "show_whitespaces": "none",
  "languages": {
    "Python": { "tab_size": 4, "hard_tabs": false, "format_on_save": "on" },
    "Makefile": { "hard_tabs": true },
    "Markdown": { "soft_wrap": "preferred_line_length", "preferred_line_length": 80 }
  }
}
```

Comments and trailing commas are allowed. Keys NotepadEX doesn't know are ignored, so a
file shared with Zed works as is.

## Keys

| Key | What it does |
| --- | --- |
| `tab_size` | Tab width and indent size, in columns (1 to 64) |
| `hard_tabs` | `true` indents with tab characters, `false` with spaces |
| `auto_indent` | `false` turns auto-indent off; `true` turns it on (Advanced) when Preferences has it off |
| `soft_wrap` | `"none"`, `"editor_width"`, `"preferred_line_length"` or `"bounded"` (the last two wrap at `preferred_line_length`, never past the window edge) |
| `preferred_line_length` | The column soft wrap breaks lines at, with a ruler there (default 80) |
| `show_whitespaces` | `"all"` shows spaces and tabs, `"none"` hides them; other values leave View > Show Symbol in charge |
| `remove_trailing_whitespace_on_save` | Trim trailing spaces and tabs when saving |
| `ensure_final_newline_on_save` | End the file with a line break when saving |
| `use_autoclose` | `false` stops inserting closing brackets and quotes |
| `syntax_errors` | `false` stops underlining incorrect syntax, `true` does it even when Preferences > Highlighting has it off |
| `gutter.line_numbers` | `false` hides the line number margin |
| `formatter`, `format_on_save`, `prettier` | Formatting, see Edit > Format |
| `buffer_font_features` | OpenType features of the editor's font, such as `{ "calt": false, "zero": true, "cv05": 2 }` (global file only) |
| `buffer_font_fallbacks` | Fonts tried in order for characters the editor's font lacks, such as `["Noto Sans JP"]` (global file only) |
| `sleep_tabs_after` | Minutes after which a tab that is out of sight and unchanged frees its memory (default 10, `0` never; global file only) |
| `terminal.shell_integration` | `false` starts shells without the script that marks each command and its result (global file only) |
| `terminal.restore` | `false` leaves the terminals of the last session closed (global file only) |

A [profile](PROFILES.md) with its own Preferences has a global `settings.json` of its own.

## Which setting wins

From the weakest to the strongest:

1. Preferences (Indentation is already per language there).
2. The global `settings.json`, top level.
3. The project's `.zed/settings.json`, top level.
4. The global file's block for the document's language.
5. The project file's block for the document's language.
6. The file's `.editorconfig`.

A `"languages"` block is matched to a document by Zed's name of its language
(`"C++"`, `"Shell Script"`), by its name in the Language menu or by its `langs.xml` name
(`"cpp"`), ignoring case.

Changes apply as soon as the file is saved. If the file isn't valid, the status bar says
what's wrong, and that file is ignored until it is saved again without errors.

## Searching settings

The search field at the top of the Preferences sidebar looks through every setting of
every page. Each page that matches lists its matching settings under it. Click one to go
to it: the page scrolls to the setting and flashes it. The page shown marks every setting
that matches. The `settings.json` keys that match are listed after the pages, and clicking
one opens `settings.json`.
