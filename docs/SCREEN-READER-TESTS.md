# Testing with real screen readers

`cargo test` looks at the description that NotepadEX gives to screen readers ([ACCESSIBILITY.md](ACCESSIBILITY.md)). It can't tell what a screen reader makes of it. So before a release, NotepadEX is used with the keyboard alone while a real one runs, and what it says is compared with what it is to say:

| Reader | System | How |
| --- | --- | --- |
| NVDA | Windows | by [`installer/test/screen_readers.py`](../installer/test/screen_readers.py) |
| Orca | Linux | by the same script |
| VoiceOver | macOS | by hand, [below](#voiceover-by-hand) |

## NVDA and Orca

On GitHub: **Actions > Screen readers > Run workflow** ([screen-readers.yml](../.github/workflows/screen-readers.yml)). With a version it tries that release, installed as a user has it; without one it builds the branch. The page of the run has a table of what was done, what was said and what was expected. Pictures of the steps that failed and the logs of the readers are in its artifacts.

On Linux, where it opens a display of its own and leaves yours alone:

```sh
sudo apt-get install orca at-spi2-core dbus-x11 xvfb openbox xdotool imagemagick libxkbcommon-x11-0
cargo build -p notepadex
/usr/bin/python3 installer/test/screen_readers.py --exe target/debug/notepadex
```

On Windows it presses the keys of the computer it runs on, so leave the keyboard alone until it is done. NVDA doesn't have to be installed: the script unpacks a copy from [its installer](https://www.nvaccess.org/download/) and removes it afterwards.

```sh
python installer/test/screen_readers.py --exe target/debug/notepadex.exe --nvda nvda_2026.3.3.exe
```

Neither reader makes a sound. NVDA gets a voice that writes down what it is given, and Orca's log has what it says.

A step is one line in `use()` of the script: a key, and patterns for what is to be said after it. The two readers use other words for the same thing ("edit" and "entry"), so a pattern has only what both say. A new feature that shows something without moving the caret or the focus belongs there.

## VoiceOver, by hand

macOS lets no script read what VoiceOver says without rights that have to be given by hand on each computer. It takes about five minutes with the `.dmg` of the release.

Before: put these four files in a folder.

- `notes.txt`: `first line of notes`, `second line has apples`, an empty line, `fourth line, the end`
- `other.txt`: `other file text`, `and more of it`
- `headings.md`: `# Top heading`, an empty line, `introduction`, an empty line, `## Sub heading`, an empty line, `last words`
- `code.js`: `let one = 1;`, `let two = ;`, `let three = 3;`

Turn on VoiceOver with <kbd>⌘ F5</kbd>. Its caption panel (VoiceOver Utility > Visuals) shows what it says. Don't use the mouse. VO is <kbd>Control Option</kbd>.

| Do | It says |
| --- | --- |
| Open `notes.txt` with <kbd>⌘ O</kbd> | the name `notes.txt`, that it is a text field, and the text or its first line |
| <kbd>↓</kbd> | `second line has apples` |
| <kbd>↓</kbd> again | that the line is empty (or `new line`), not the line before |
| <kbd>↑</kbd>, then <kbd>→</kbd> | the line, then one letter |
| <kbd>⌥ →</kbd> | a word |
| <kbd>⇧ →</kbd>, then <kbd>←</kbd> | the letter and `selected`, then `unselected` |
| <kbd>⌘ ←</kbd>, type `pears` and a space | the letters or the word, and `pears..., suggestion 1 of ...` if a list opens. When it closes, not the window and the line again |
| <kbd>⌘ F</kbd> | `Find`, dialog, and `Find what` with the last search |
| Type `fourth`, <kbd>Return</kbd> | `Line 4: fourth line, the end`, and not all of the dialog again |
| <kbd>Tab</kbd> | the next check box, and whether it is checked |
| <kbd>⌘ F</kbd>, type `zebra`, <kbd>Return</kbd> | `Can't find the text "zebra"` |
| <kbd>Esc</kbd> | `notes.txt` and the line of the caret |
| <kbd>⌘ S</kbd> | `Saved` |
| Open `other.txt`, type `x`, <kbd>⌘ W</kbd> | `Save`, dialog, `Save file ".../other.txt" ?` and `Yes`, button |
| <kbd>Tab</kbd>, then <kbd>Esc</kbd> | `No`, button, then `other.txt` |
| Open `headings.md`, <kbd>⌥ Page Down</kbd> (<kbd>fn ⌥ ↓</kbd>) | `Sub heading, line 5` |
| <kbd>⌘ ↑</kbd>, <kbd>VO A</kbd> | reads to `last words` without a stop |
| Open `code.js`, <kbd>↓</kbd> | the line, then `Syntax error` and what is wrong |
| <kbd>↓</kbd> again | the line and no error |
| <kbd>VO M</kbd>, <kbd>→</kbd>, <kbd>↓</kbd> | the menus and their entries |

What is wrong goes into an issue with the words it said. If NVDA or Orca could have the same fault, add the step to the script.
