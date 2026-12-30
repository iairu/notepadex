# Settings profiles

A profile is a named set of settings: preferences, keyboard shortcuts, theme, extensions and
panel layout. Switching profiles changes all of them at once, without a restart. Everything
is in **Settings > Profiles**, in the command palette (`>profiles`), and in the status bar
once there is a second profile.

## Default and the others

Default is the settings NotepadEX has always had. Every other profile chooses, part by part,
whether it has its own or uses Default's:

| Part | What it is |
| --- | --- |
| Preferences | The Preferences dialog, the View menu and the global `settings.json` |
| Shortcuts | The Shortcut Mapper, the keymap, macros and Run commands |
| Theme | Light or dark, the theme, and the Style Configurator |
| Zed extensions | Which installed extensions are on |
| Panel layout | Which panels are open, and where |

A change made while a profile is in use belongs to it, for the parts it has of its own, and
to Default for the parts it shares. The place of Settings on cloud, MCP Server and Integrations
are the same in every profile; the Clickable Link settings belong to the Preferences. Extensions are installed once; a profile only switches them on and off.

A new profile starts as a copy of another, from NotepadEX's defaults, or from a template:
Writing, Presentation or Code Review.

## Folders

A folder can be tied to a profile, under Settings > Profiles or in the Profiles window. A
window that opens the folder, or a folder inside it, uses that profile, and goes back to the
one picked last when it leaves. The nearest tied folder wins. Switching profiles while a tied
folder is open ties the folder to the new profile.

`notepadex -profile="Name"` starts with a profile.

## Export and import

**Export** writes one `.nexprofile` file with the parts you tick. It leaves out tokens and
accounts, the open folders, and settings that name a folder on this computer. **Import**
always makes a new profile. Before it does, it shows what is in the file, warns about Run
commands and formatter programs, and offers to install the extensions that are missing.

### From VS Code

VS Code, VS Code Insiders, VSCodium, Cursor and Windsurf are found by themselves, with their
own profiles; Browse takes a `settings.json` or an exported `.code-profile`. The import takes
the editor settings, per-language settings, the font with its size, weight, ligatures and
fallbacks (Preferences > Fonts), auto save, the zoom of the window, light or dark and the
theme when there is the same one here, and your changed shortcuts over the VS Code keymap. Shortcuts of two
key presses (`Ctrl+K Ctrl+W`), and settings with no counterpart, are listed and not imported.

### From Notepad++

`%APPDATA%\Notepad++` is found by itself (in Wine too), and so is the folder of Settings on
cloud; Browse takes the folder of a portable Notepad++. The import takes the Preferences, the
tab settings of single languages, the languages hidden in the menu, the language of the
program, the shortcuts, macros and Run commands, the Style Configurator, themes and
user-defined languages. Plugins and their settings stay behind.

In the web app, both imports ask for the files themselves.

## Settings Sync

Tick **Profiles** in Settings > Cloud Sync... to have them on every device. Default is synced
by the other boxes. Which profile a device uses and the folders tied to one stay on the
device. A profile deleted on one device is deleted on the others.

## Files

In the settings folder, `profiles/<id>/` has the files of a profile: `profile.json` (its name,
colour and which parts it shares), and `config.xml`, `settings.json`, `shortcuts.xml`,
`stylers.xml`, `stylersDark.xml`, `stylerTheme.txt` and `extensions.json`, in the same formats
as Default's.
