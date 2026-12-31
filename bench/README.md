# Benchmark

Measures startup, idle CPU, memory, the size of the program and how long
NotepadEX takes for a frame while a document is edited: typing, resting after
it, moving the caret, scrolling, erasing, pasting and undoing, typing with 100
carets, and typing after 4,000 scattered changes. It makes the documents
itself: code (also in a git repository), text, Markdown (also edited live), HTML, Perl, JSON, a
long JSON on one line and prose with Word wrap.

`effects` is `small.rs` with everything of Power Mode Effects and the Pixel
Cats switched on: its keys may take little longer than those of `small.rs`.

Four cases have many files open: `200 files` and `1000 files` in a git
repository, `long files`, three copies of seven of the long documents, and
`mixed`, 156 live logs, canvases, boards, drawings, pictures,
tables, notebooks, short and long code files side by side, with the logs being
written to meanwhile. These also go through the tabs, one a frame
(`switching`).

`memory_after_mb` is the memory right after all steps, and `memory_left_mb`
what is left of it 6 seconds later.

Two cases do what can make the window hang: `work` (1 MB of code with 13,000
matches) and `large` (50 MB of text). They open the file, press Find Next 20
times, Replace All, undo that and save; `work` also types into a comparison.
`..._max_ms` is the longest frame, which is how long the window hangs, and
`..._done_ms` how long the work took.

```
cargo build --release -p notepadex
python3 bench/run.py --exe target/release/notepadex --runs 3 --save before.json
# change something, build again
python3 bench/run.py --exe target/release/notepadex --runs 3 --compare before.json
```

`latency.py` measures what `run.py` leaves out: it presses real keys in a real
window (Windows, and X11 on Linux) and tells how long each letter took to be on the screen,
how even that is, and how many frames there are in a second. It does so without
and with Power Mode Effects and Pixel Cats, and takes `--save` and `--compare`
as well.

```
python3 bench/latency.py --exe target/release/notepadex --save before.json
```

`--graphics directx` chooses what draws the window on Windows, and with
`NOTEPADEX_REPAINT=all` in the environment all of it is drawn for every frame,
to see what redrawing only the changed parts saves.

To see what a setting costs, run it once without and once with
`--settings FILE`, a `settings.json` that every case is started with.

To see what a long frame did, set `NOTEPADEX_BENCH_FRAMES=file`: each frame
of 15 ms or more is written there with its step, its number, when it ended
(on Linux on the clock of `perf record -k CLOCK_MONOTONIC`, in seconds) and
its milliseconds. The samples of a profile between its start and its end
are what it was spent on.

`--case NAME` runs one document only. Settings and plugins of your own are not
used or changed. On Linux without a display it needs `xvfb-run` and
`libxkbcommon-x11-0`. Compare numbers from the same computer only, with
nothing else running.

`python3 bench/run.py --check` fails when a step of editing takes longer than
`LIMITS` in `run.py`, or when the window hangs longer than `WORK_LIMITS`. On
GitHub it runs every night, and when started by hand (Actions > Editing speed >
Run workflow). When it fails, make the slow part faster, or move it off the frame.
Do not raise a limit to get it to pass.

`python3 bench/run.py --against OLD` runs the program `OLD` and `--exe` by
turns, and fails when `--exe` is clearly slower (`SLOWER`, `SLOWER_MS`, `FRAME_MS` and
`SLOWER_ALL`) in one of the cases `AGAINST`. What looks slower is measured again before it
counts. It takes about 20 minutes, and 50 on GitHub's Windows, where a release
splits it over two computers with `--part`. Every release is compared with the
one before it like this, and is not published when it is slower
([RELEASING.md](../docs/RELEASING.md)).

## Builds with a profile

`train.py` builds NotepadEX for how it is used: a first build counts what it
runs in all the cases of `run.py`, and the compiler optimizes a second one for
that.

```
rustup component add llvm-tools
python3 bench/train.py profile    # target/profile/<target>.profdata
python3 bench/train.py build      # target/<target>/release/notepadex
```

The Windows and Linux releases are built like this, with a profile from the
build cache that is up to 30 days old. Code that changed since is compiled as
without one. The macOS packages and the web app are built without a profile.
