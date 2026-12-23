# Benchmark

Measures startup, idle CPU, memory, the size of the program and how long
NotepadEX takes for a frame while a document is edited: typing, resting after
it, moving the caret, scrolling, erasing, pasting and undoing, typing with 100
carets, and typing after 4,000 scattered changes. It makes the documents
itself: code (also in a git repository), text, Markdown (also edited live), HTML, Perl, JSON, a
long JSON on one line and prose with Word wrap.

Three cases have many files open: `200 files` and `1000 files` in a git
repository, and `mixed`, 150 live logs, canvases, boards, diagrams, pictures,
tables, notebooks, short and long code files side by side, with the logs being
written to meanwhile. These also go through the tabs, one a frame
(`switching`).

```
cargo build --release -p notepadex
python3 bench/run.py --exe target/release/notepadex --runs 3 --save before.json
# change something, build again
python3 bench/run.py --exe target/release/notepadex --runs 3 --compare before.json
```

`--case NAME` runs one document only. Settings and plugins of your own are not
used or changed. On Linux without a display it needs `xvfb-run` and
`libxkbcommon-x11-0`. Compare numbers from the same computer only, with
nothing else running.

`python3 bench/run.py --check` fails when a step of editing takes longer than
`LIMITS` in `run.py`. CI runs it on pull requests from `develop` into `main`
(the job "Editing speed"). When it fails, make the slow part faster, or move
it off the frame. Do not raise a limit to get it to pass.
