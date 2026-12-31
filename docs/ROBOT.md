# The test robot

[README](../README.md) · [Build from source](BUILDING.md) · [Crashes, power cuts and full disks](RECOVERY.md)

The robot uses NotepadEX at random: it types, presses keys, opens menus and dialogs, clicks, drags, opens and saves files, and changes files as another program would. In the middle of that it kills NotepadEX or cuts the power, starts it again and looks whether any text was lost. Everything is in [`crates/notepadex/src/uitest/robot`](../crates/notepadex/src/uitest/robot/mod.rs).

It runs the whole program without a window, in a folder of its own: your settings, files and clipboard are not touched. `cargo test` does two short runs, always the same ones.

It also uses what NotepadEX does with other programs. In one start of three that is a third of the steps:

- **Tasks:** it runs the tasks of a small project, which print errors, fail, write a lot, go on for minutes, depend on each other or change an open file.
- **The debugger:** it debugs the document in front, with the entries of **Run > Debug**. The debug adapter is the robot's ([`adapter.rs`](../crates/notepadex/src/uitest/robot/adapter.rs)): it stops at lines that are not there, answers late or not as asked, and crashes.
- **Servers (Linux only):** it opens and saves files over SFTP, opens a folder of the server, writes into files as another user would, slows the server down and cuts the connection. The server is the robot's too ([`server.rs`](../crates/notepadex/src/uitest/robot/server.rs)), behind a stand-in for `ssh`, and goes on when NotepadEX is killed.
- **The terminal (Linux only):** it opens shells, types commands into them, splits and closes terminals, and leaves shells with `exit`. The shells go on when NotepadEX is killed ([`shells.rs`](../crates/notepadex/src/uitest/robot/shells.rs)); a power cut ends them.
- **Notepad++ plugins:** it sends the editor the messages that plugins send, also with positions that are not in the text ([`plugin.rs`](../crates/notepadex/src/uitest/robot/plugin.rs)). It does not load a plugin's DLL.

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
| `NEX_ROBOT_POWER` | `1`: every kill is a [power cut](#power-cuts). `0`: none is. Without it, half of them are. |
| `NEX_ROBOT_KEEP` | The folder for the runs that failed. Without it, one in the folder for temporary files. Not one inside a repository: the runs would share its `.zed` folder. |

The [Test robot workflow](../.github/workflows/robot.yml) does the same on GitHub for an hour every night, or for longer when started by hand. It keeps the runs that failed as an artifact, and a night that fails [opens an issue](BUILDING.md#every-night).

## What it checks

A run starts NotepadEX six times. Each time but the last it does up to 80 steps, and then NotepadEX is closed or killed: between two steps, after a random time, or (on Linux) at its nth write, flush, rename or removal of a file, with the write half done.

- **After each start:** every document that the session had is there, with its last stored text or a later one. Every saved file is whole.
- **While it runs:** typed text is where the caret was, undo and redo lead back to the same text, and no unsaved document closes without a question.
- **After a pause:** unsaved text is in the session, and what counts as saved is in its file.
- **On the server:** what counts as saved gets there, though NotepadEX was killed or closed in the middle of sending it. What another user wrote is not replaced without a question.
- **In the terminal:** every shell that still runs is in a terminal again after the next start, and does what is typed into it. After a pause, the next start would find every shell.
- **All the time:** NotepadEX does not crash, end by itself or hang for 90 seconds.

It can't tell whether what is on the screen looks right. Power cuts are simulated on Linux only. Files too large to load are left out, as the session never has their text, and so are password-protected documents, which ask for their password after a restart.

## Power cuts

What a program writes is in memory first, and the system puts it on the disk later, unless the program waits for that. After a kill all of it still gets there. After a power cut the newest part is missing: a file has its old content, a part of the new one or zeros, a renamed file has its old name, a deleted file is back.

On Linux the robot writes down every step NotepadEX does on the disk, and which of them it waited for. After a kill it takes away what the disk may not have had yet, at random, and starts NotepadEX with what is left. Half of these disks keep new names in their order, as ext4, XFS and NTFS do. The others bring the name of a flushed file along before older ones, as Btrfs and F2FS do. [`power.rs`](../crates/notepadex/src/uitest/robot/power.rs) has the details.

[`power_cuts.rs`](../crates/notepadex/src/uitest/power_cuts.rs) does the same without the robot, for saving, sessions, settings, Replace in Files and huge files: it cuts the power after each single step, in 12 ways each. For huge files each cut needs a start of NotepadEX, so `cargo test` does 16. `NEX_POWER_CUTS=300 cargo test -p notepadex power_cuts::huge` does more.

This is a model. It does not test a real disk, nor one that says it has written what it has not. Files that other programs write, such as git, are left as they are.

## Repeat a failure

The message names the folder of the run. It has:

| File | What it is |
| --- | --- |
| `steps.jsonl` | Every step, with the number of the start it was done in |
| `shorter.jsonl` | The same without the steps that the failure does not need (with `NEX_ROBOT_MINUTES` only) |
| `failure.txt`, `output-<start>.txt` | What was wrong, and what the program printed |
| `documents-<start>.jsonl` | What the documents had, moment by moment |
| `disk-<start>` | What NotepadEX did on the disk (Linux) |
| `server` | The files of the server (Linux) |
| `home` | The files and settings of the program, as they were left |

```sh
NEX_ROBOT_REPLAY=/tmp/notepadex-robot-1234/run-57/shorter.jsonl cargo test -p notepadex robot::no_text_is_lost -- --nocapture
```

It does the steps up to five times. The steps are the same each time, but threads are not equally fast, so a failure that depends on the moment of a kill may need several tries.

## Teach it something new

A new kind of step belongs in `steps.rs`, in `Step`, `choose` and `perform`. Everything a step needs has to be in the step itself, or it can't be repeated. What must never happen is checked in `life.rs`, and what has to be there after a start in `journal.rs`.
