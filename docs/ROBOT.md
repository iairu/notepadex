# The test robot

[README](../README.md) · [Build from source](BUILDING.md) · [Crashes, power cuts and full disks](RECOVERY.md)

The robot uses NotepadEX at random: it types, presses keys, opens menus and dialogs, clicks, drags, opens and saves files, and changes files as another program would. In the middle of that it kills NotepadEX, starts it again and looks whether any text was lost. Everything is in [`crates/notepadex/src/uitest/robot`](../crates/notepadex/src/uitest/robot/mod.rs).

It runs the whole program without a window, in a folder of its own: your settings, files and clipboard are not touched. `cargo test` does two short runs, always the same ones.

## Let it run

```sh
NEX_ROBOT_MINUTES=120 cargo test -p notepadex robot::no_text_is_lost -- --nocapture
```

In PowerShell, set the variables first: `$env:NEX_ROBOT_MINUTES = 120`.

| Variable | What it does |
| --- | --- |
| `NEX_ROBOT_MINUTES` | How long it goes on. It does not stop at the first failure, and makes the first one of each kind shorter. |
| `NEX_ROBOT_RUNS` | How many runs, instead of or besides the time |
| `NEX_ROBOT_SEED` | The seed of the first run; the next ones count up. Without it, 1: set another one to try something new. |
| `NEX_ROBOT_AT_ONCE` | Runs at the same time. Without it, one for every two processor cores. |
| `NEX_ROBOT_KEEP` | The folder for the runs that failed. Without it, one in the folder for temporary files. |

The [Test robot workflow](../.github/workflows/robot.yml) does the same on GitHub. It runs only when started by hand, and keeps the runs that failed as an artifact.

## What it checks

A run starts NotepadEX six times. Each time but the last it does up to 80 steps, and then NotepadEX is closed or killed: between two steps, after a random time, or (on Linux) at its nth write, flush, rename or removal of a file, with the write half done.

- **After each start:** every document that the session had is there, with its last stored text or a later one. Every saved file is whole.
- **While it runs:** typed text is where the caret was, undo and redo lead back to the same text, and no unsaved document closes without a question.
- **After a pause:** unsaved text is in the session, and what counts as saved is in its file.
- **All the time:** NotepadEX does not crash, end by itself or hang for 90 seconds.

It can't tell whether what is on the screen looks right, and it doesn't use what leaves the window: the terminal, tasks, the debugger, servers and Notepad++ plugins. A power cut is more than a kill, and is not tested: what NotepadEX wrote just before a kill is still on the disk. Files too large to load and password-protected documents are left out, as the session never has their text.

## Repeat a failure

The message names the folder of the run. It has:

| File | What it is |
| --- | --- |
| `steps.jsonl` | Every step, with the number of the start it was done in |
| `shorter.jsonl` | The same without the steps that the failure does not need (with `NEX_ROBOT_MINUTES` only) |
| `failure.txt`, `output-<start>.txt` | What was wrong, and what the program printed |
| `documents-<start>.jsonl` | What the documents had, moment by moment |
| `home` | The files and settings of the program, as they were left |

```sh
NEX_ROBOT_REPLAY=/tmp/notepadex-robot-1234/run-57/shorter.jsonl cargo test -p notepadex robot::no_text_is_lost -- --nocapture
```

It does the steps up to five times. The steps are the same each time, but threads are not equally fast, so a failure that depends on the moment of a kill may need several tries.

## Teach it something new

A new kind of step belongs in `steps.rs`, in `Step`, `choose` and `perform`. Everything a step needs has to be in the step itself, or it can't be repeated. What must never happen is checked in `life.rs`, and what has to be there after a start in `journal.rs`.
