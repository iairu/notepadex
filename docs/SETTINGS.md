# settings.json and per-language overrides

Settings > Preferences holds Notepad++'s settings, exactly as Notepad++ lays them out.
On top of it, NotepadEX reads a `settings.json` in Zed's form. It can set everything
Preferences, the View menu and the windows with settings of their own can, settings that
none of them has, and overrides that apply to one language only.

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

Preferences can also look and be sorted like the settings of Zed or VS Code, setting by
setting: choose it in **Settings > Setup...**, which NotepadEX shows on its first start, or
with `"general": { "preferences_style": "zed" }` (`"vscode"`, `"notepad++"`). The settings
and where they are kept stay the same.

Comments and trailing commas are allowed. Keys NotepadEX doesn't know are ignored, so a
file shared with Zed works as is.

## Keys

| Key | What it does |
| --- | --- |
| `tab_size` | Tab width and indent size, in columns (1 to 64) |
| `hard_tabs` | `true` indents with tab characters, `false` with spaces |
| `backspace_unindents` | `true` makes Backspace in the indent remove a whole level |
| `auto_indent` | `false` turns auto-indent off; `true` turns it on (Advanced) when Preferences has it off |
| `soft_wrap` | `"none"`, `"editor_width"`, `"preferred_line_length"` or `"bounded"` (the last two wrap at `preferred_line_length`, never past the window edge) |
| `preferred_line_length` | The column soft wrap breaks lines at, with a ruler there (default 80) |
| `show_whitespaces` | `"all"` shows spaces and tabs, `"none"` hides them; other values leave View > Show Symbol in charge |
| `remove_trailing_whitespace_on_save` | Trim trailing spaces and tabs when saving |
| `ensure_final_newline_on_save` | End the file with a line break when saving |
| `use_autoclose` | `false` stops inserting closing brackets and quotes |
| `syntax_errors` | `false` stops underlining incorrect syntax, `true` does it even when Preferences > Highlighting has it off |
| `deceptive_characters` | `false` stops marking invisible, reversed and look-alike characters, `true` does it even when Preferences > Highlighting has it off |
| `gutter.line_numbers` | `false` hides the line number margin |
| `formatter`, `format_on_save`, `prettier` | Formatting, see Edit > Format |
| `buffer_font_features` | OpenType features of the editor's font, such as `{ "calt": false, "zero": true, "cv05": 2 }` (global file only) |
| `buffer_font_fallbacks` | Fonts tried in order for characters the editor's font lacks, such as `["Noto Sans JP"]` (global file only) |
| `sleep_tabs_after` | Minutes after which a tab that is out of sight and unchanged frees its memory (default 10, `0` never; global file only). Sooner when [the computer runs short of memory](RECOVERY.md#when-memory-runs-out) |
| `tabs_memory_limit` | Megabytes all open tabs may take together, about (default 256, `0` for no limit; global file only). Past it, the tabs seen longest ago free their memory first, without waiting for `sleep_tabs_after` |
| `terminal.shell` | The shell of new terminals, by its name in View > Terminal > Choose Default Shell..., such as `"bash"`, or `"ask"` to choose every time. Without it NotepadEX asks at the first terminal (global file only) |
| `terminal.shell_integration` | `false` starts shells without the script that marks each command and its result (global file only) |
| `terminal.restore` | `false` leaves the terminals of the last session closed (global file only) |
| `share_between_windows` | `false`: each window runs its own language servers, keeps its own search index and watches its folders itself. Otherwise the windows share one background process for that, which needs less memory when several have the same project open (global file only; counts when NotepadEX is started again) |
| `terminal.keep_running` | `false` ends the shells with NotepadEX. Otherwise they go on while it is updated, started again or has crashed (global file only) |
| `terminal.warn_before_paste` | `false` pastes into the terminal without asking, even text that runs at once or has hidden characters (global file only) |

A [profile](PROFILES.md) with its own Preferences has a global `settings.json` of its own.

## Every other setting

The global file has a section for each page of Preferences, for the View menu and for each
window with settings of its own:

```jsonc
{
  "tab_bar": { "vertical": true, "multi_line": false },
  "dark_mode": { "mode": "system", "tone": "blue" },
  "editing": { "caret_width": "block", "caret_blink_rate": 600 },
  "view": { "minimap": true, "word_wrap": false, "zoom": 2 },
  "spell_check": { "languages": ["en_US", "sk_SK"] }
}
```

**All settings** at the bottom of the Preferences window (also in the command palette)
lists them all in a new tab: what each one does, what it can be set to and its value now.
The list is a valid `settings.json`, so parts of it can be copied over.

| Section | Where else it is set |
| --- | --- |
| `general`, `toolbar`, `tab_bar`, `title_bar`, `editing`, `dark_mode`, `margins`, `new_document`, `default_directory`, `recent_files`, `language_menu`, `indentation`, `highlighting`, `print`, `searching`, `backup`, `auto_completion`, `instances`, `date_time`, `delimiter`, `performance`, `links`, `search_engine`, `mcp_server`, `integrations`, `keymap`, `fonts`, `background_image`, `terminal_background_image`, `frame_rate`, `misc` | The pages of Preferences |
| `view`, `search_results` | The View menu and the Search results window's menu |
| `spell_check`, `grammar_check`, `agent`, `ai_completion`, `dictation`, `daily_notes`, `to_do`, `quick_note`, `web_clipper`, `collaboration`, `hex_editor`, `log_viewer`, `automatic_saving`, `lock` | Their windows |

- What is in `settings.json` wins. When you change such a setting in Preferences, in a menu
  or in its window, the new value is written into `settings.json`, and comments and layout
  stay as they are. A setting that is not in `settings.json` is kept where it always was.
- When you take a setting out of the file, the value from before applies again.
- A project's `.zed/settings.json` can't set any of these, so that a folder you open
  can't change the program.
- Passwords, tokens and keys are not in the file: the GitHub token and the webhook URL of
  Preferences > Integrations, the web clipper's pairing key and the API keys are stored
  apart from the settings (see [Passwords and keys](#passwords-and-keys)). Neither is the settings folder of Preferences > Cloud & Link, where `settings.json`
  itself is found.
- An exported profile leaves out `agent`, `ai_completion`, `web_clipper`, `collaboration`,
  `automatic_saving`, `mcp_server`, `integrations` and folders of this computer, and so does an import.
- The web app does not read `settings.json`.

### A portable NotepadEX

With a folder named `notepadex-data` beside the program, the settings, the session and the
extensions are kept in it, and not in the user's settings folder. Notepad++'s empty
`doLocalConf.xml` beside the program makes that folder. This works on Windows and Linux: beside
`notepadex.exe`, the AppImage, or the `notepadex` of the `.tar.gz`. `-settingsDir` and
`NOTEPADEX_CONFIG_DIR` come first. A folder that can't be written is not used.

Settings you already have are not moved. Copy them from `%APPDATA%\NotepadEX` or
`~/.config/notepadex` while NotepadEX is closed. The folder may go to another computer, so what is
in it is not encrypted, unless you set a master password.

### Passwords and keys

The GitHub token and the webhook URL of Preferences > Integrations, the web clipper's pairing
key, and the environment variables and keys of the agent's MCP servers and external agents are
each in a file of their own in `keys` in the settings folder of this computer. The files are
encrypted with a key in the Windows Credential Manager, the macOS Keychain or the Secret Service
on Linux. What an earlier version left in `config.xml`, `clipper.ini` or `agent.json` is moved
at the next start, or when the agent or the clipper is first used.

- They stay on this computer. Settings Sync doesn't send them, and with the settings in a cloud
  folder each computer is given its own.
- `agent.json` has `{ "saved": "<name>" }` where a key was. A key you type into `agent.json`
  is moved the next time it is read; one you write into `settings.json` stays there.
- Without a credential store, or with a folder chosen with `-settingsDir` or
  [beside the program](#a-portable-notepadex), the files are not encrypted, but only your user
  account can read them.
- A program that runs as you can still ask the credential store, as NotepadEX does.

### Adding a setting to the program

A new control of a Preferences page, and a new row of `VIEW` in `config.rs`, is in
`settings.json` without more work, under a name made of its id. Give it a better one in
`settings_json/prefs.rs`. A window with a file of its own goes in `settings_json/stores.rs`.

## Which setting wins

From the weakest to the strongest:

1. Preferences (Indentation is already per language there), with the sections of the global
   `settings.json` in place of what they set.
2. The global `settings.json`, top level.
3. The project's `.zed/settings.json`, top level.
4. The global file's block for the document's language.
5. The project file's block for the document's language.
6. The file's `.editorconfig`.

A `"languages"` block is matched to a document by Zed's name of its language
(`"C++"`, `"Shell Script"`), by its name in the Language menu or by its `langs.xml` name
(`"cpp"`), ignoring case.

Changes apply as soon as the file is saved. If the file isn't valid, the status bar says
what's wrong, and what the file said before stays until it is saved without errors.

## Searching settings

The search field at the top of the Preferences sidebar looks through every setting of
every page. Each page that matches lists its matching settings under it. Click one to go
to it: the page scrolls to the setting and flashes it. The page shown marks every setting
that matches. The `settings.json` keys that match are listed after the pages, and clicking
one opens `settings.json`.
