#!/usr/bin/env python3
"""Measures NotepadEX: startup, idle, typing, scrolling, memory and size.

    cargo build --release -p notepadex
    python3 bench/run.py --save before.json
    ... change something, build again ...
    python3 bench/run.py --compare before.json

    python3 bench/run.py --check    # fails when editing is slow, or the window hangs
    python3 bench/run.py --against OLD    # fails when it is clearly slower than the program OLD

Every run starts with an empty settings folder and the documents made here,
so two builds are measured on the same work. Compare numbers of one computer
only, and leave it alone meanwhile. On Linux without a display it runs under
Xvfb. What is measured, and how: crates/notepadex/src/bench.rs.
"""

import argparse
import contextlib
import gzip
import json
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXE = "notepadex.exe" if os.name == "nt" else "notepadex"

RUST = """\
/// Item {n}: what a part of the program looks like.
pub fn item_{n}(values: &[u32], name: &str) -> Option<String> {{
    let total: u32 = values.iter().map(|v| v * {n}).sum();
    if total > 1_000 && !name.is_empty() {{
        // the text and the number, as "name: total"
        return Some(format!("{{name}}: {{total}}"));
    }}
    match name.len() {{
        0 => None,
        n => Some("x".repeat(n)),
    }}
}}

"""


HTML = """\
<section id="part-{n}" class="part">
  <style>.part-{n} {{ color: #336699; margin: {n}px; }}</style>
  <h2 onclick="show({n})">Part {n}</h2>
  <script>
    function show{n}(value) {{ if (value > {n}) {{ return [value, "{n}"]; }} return null; }}
  </script>
  <p>The <b>quick</b> brown fox &amp; the lazy dog.</p>
</section>
"""

PERL = """\
# item {n}
sub item_{n} {{
    my ($self, %args) = @_;
    my $total = 0;
    foreach my $v (@{{ $args{{values}} }}) {{ $total += $v * {n}; }}
    return $total =~ /^\\d+$/ ? "total: $total" : undef;
}}

"""


NOTE = """\
## Part {n}

Some *text* with `code`, a [link](https://example.com/{n}) and ==marked== words, in a
paragraph **long** enough to wrap: the quick brown fox jumps over the lazy dog, again and again, by $x^{n}$.

- one
- [ ] two
  - [x] three with a [[Note {n}]]

> [!note] Callout {n}
> What it says.

| Name | Value |
| ---- | ----: |
| a    | **{n}** |
| b    | `code` |

```rust
fn part_{n}() {{}}
```

$$
\\sum_{{i=0}}^{{{n}}} i
$$

"""


# A diagram of UMLet: one class.
UMLET = """\
<?xml version="1.0" encoding="UTF-8" standalone="no"?>
<diagram program="umlet" version="15.1"><zoom_level>10</zoom_level>
<element><id>UMLClass</id><coordinates><x>40</x><y>40</y><w>160</w><h>80</h></coordinates>
<panel_attributes>Part {n}
--
+ go(): int</panel_attributes><additional_attributes/></element></diagram>
"""


def log_lines(first: int, count: int) -> str:
    return "".join(
        f"2026-12-21 {n // 3600 % 24:02}:{n // 60 % 60:02}:{n % 60:02} "
        f"{('INFO', 'WARN', 'ERROR', 'DEBUG')[n % 4]} request {n} took {n % 97} ms\n"
        for n in range(first, first + count)
    )


def png(side: int) -> bytes:
    """A picture of one colour."""

    def part(kind: bytes, data: bytes) -> bytes:
        check = zlib.crc32(kind + data).to_bytes(4, "big")
        return len(data).to_bytes(4, "big") + kind + data + check

    head = side.to_bytes(4, "big") * 2 + bytes([8, 2, 0, 0, 0])
    rows = (b"\0" + b"\x33\x66\x99" * side) * side
    return (
        b"\x89PNG\r\n\x1a\n"
        + part(b"IHDR", head)
        + part(b"IDAT", zlib.compress(rows))
        + part(b"IEND", b"")
    )


def mixed(folder: Path) -> list[str]:
    """156 files of all kinds, one after the other: live logs (in the log
    viewer, and followed with View > Monitoring), canvases, boards, drawings,
    pictures, tables, notebooks, short code and long code."""
    folder.mkdir()
    log = log_lines(0, 80_000)
    long = "".join(RUST.format(n=n) for n in range(4_000))
    canvas = json.dumps(
        {
            "nodes": [
                {"id": f"{n}", "type": "text", "text": f"**Card** {n}", "x": n % 20 * 300,
                 "y": n // 20 * 200, "width": 250, "height": 120}
                for n in range(200)
            ],
            "edges": [
                {"id": f"e{n}", "fromNode": f"{n}", "toNode": f"{n + 1}"} for n in range(199)
            ],
        }
    )
    board = "---\n\nkanban-plugin: board\n\n---\n\n" + "".join(
        f"## Lane {lane}\n\n" + "".join(f"- [ ] Card {n}\n" for n in range(40)) + "\n"
        for lane in range(5)
    )
    cell = {"cell_type": "code", "execution_count": None, "metadata": {}, "outputs": []}
    notebook = json.dumps(
        {
            "cells": [{**cell, "source": [f"x = {n}\n", "print(x)"]} for n in range(100)],
            "metadata": {"language_info": {"name": "python"}},
            "nbformat": 4,
            "nbformat_minor": 5,
        }
    )
    shapes = [
        {"id": f"s{n}", "type": "rectangle", "x": n % 40 * 150, "y": n // 40 * 100,
         "width": 120, "height": 60, "seed": n + 1}
        for n in range(1_000)
    ]
    sketch = json.dumps(
        {"type": "excalidraw", "version": 2, "elements": shapes, "appState": {}, "files": {}}
    )
    cells = "".join(
        f'<mxCell id="c{n}" value="Box {n}" style="rounded=1;" vertex="1" parent="1">'
        f'<mxGeometry x="{n % 40 * 150}" y="{n // 40 * 100}" width="120" height="60" '
        'as="geometry"/></mxCell>'
        for n in range(1_000)
    )
    drawio = (
        '<mxfile><diagram id="p" name="Page-1"><mxGraphModel><root><mxCell id="0"/>'
        f'<mxCell id="1" parent="0"/>{cells}</root></mxGraphModel></diagram></mxfile>'
    )
    kinds = {
        "server.log": log,
        "followed.tail": log,
        "plan.canvas": canvas,
        "board.md": board,
        "diagram.uxf": UMLET.format(n=1),
        "sketch.excalidraw": sketch,
        "chart.drawio": drawio,
        "picture.png": png(400),
        "table.csv": "".join(f"{n},item {n},{n * 7 % 100}\n" for n in range(20_000)),
        "notebook.ipynb": notebook,
        "short.pl": "".join(PERL.format(n=n) for n in range(50)),
        "long.rs": long,
    }
    for n in range(156):
        name, content = list(kinds.items())[n % len(kinds)]
        file = folder / f"{n:03}-{name}"
        if isinstance(content, bytes):
            file.write_bytes(content)
        else:
            file.write_text(content)
    return [str(folder / "*.*")]


def long_files(folder: Path, files: list[Path]) -> list[str]:
    """Three copies of each of `files`, to switch among."""
    folder.mkdir()
    for n in range(3):
        for file in files:
            shutil.copyfile(file, folder / f"{n}-{file.name}")
    return [str(folder / "*.*")]


class Writer:
    """Goes on writing the logs in the folder of `files`, as programs that
    run do: 20 lines in each, 5 times a second."""

    def __init__(self, files: list[str]):
        folder = Path(files[0]).parent
        self.logs = sorted([*folder.glob("*.log"), *folder.glob("*.tail")])
        self.over = threading.Event()
        self.thread = threading.Thread(target=self.write)

    def write(self) -> None:
        n = 80_000
        while not self.over.wait(0.2):
            lines = log_lines(n, 20)
            n += 20
            for log in self.logs:
                with log.open("a") as f:
                    f.write(lines)

    def __enter__(self) -> None:
        self.thread.start()

    def __exit__(self, *_) -> None:
        self.over.set()
        self.thread.join()


def documents(folder: Path) -> dict[str, list[str]]:
    """The documents, by the name of their case."""
    small = folder / "small.rs"
    small.write_text("".join(RUST.format(n=n) for n in range(20)))
    big = folder / "big.rs"
    big.write_text("".join(RUST.format(n=n) for n in range(4_000)))
    # the same in a git repository, with lines that are not committed
    repo = folder / "repo"
    repo.mkdir()
    in_repo = repo / "repo.rs"
    in_repo.write_text(big.read_text())
    git = ["git", "-C", str(repo), "-c", "user.name=bench", "-c", "user.email=bench@localhost"]
    for command in (["init", "-q"], ["add", "."], ["commit", "-q", "-m", "all"]):
        subprocess.run([*git, *command], check=True)
    in_repo.write_text(big.read_text().replace("fn item_7", "fn changed_7"))
    text = folder / "text.txt"
    line = "{n:07} the quick brown fox jumps over the lazy dog, again and again\n"
    text.write_text("".join(line.format(n=n) for n in range(150_000)))
    notes = folder / "notes.md"
    part = "## Part {n}\n\nSome *text* with `code`, a [link](https://example.com) and:\n\n- one\n- [ ] two\n\n"
    notes.write_text("".join(part.format(n=n) for n in range(2_000)))
    # the same with everything rendered while it is edited
    live = folder / "live.md"
    live.write_text("".join(NOTE.format(n=n) for n in range(2_000)))
    items = [{"id": n, "name": f"item {n}", "tags": ["a", "b"], "on": n % 2 == 0} for n in range(15_000)]
    data = folder / "data.json"
    data.write_text(json.dumps(items, indent=2))
    # all on one line
    line_json = folder / "line.json"
    line_json.write_text(json.dumps(items))
    page = folder / "page.html"
    page.write_text("".join(HTML.format(n=n) for n in range(2_000)))
    script = folder / "script.pl"
    script.write_text("".join(PERL.format(n=n) for n in range(4_000)))
    # a paragraph a line, with Word wrap on
    prose = folder / "prose.txt"
    prose.write_text("".join(line.format(n=n).strip() * 12 + "\n\n" for n in range(1_500)))
    # many files open at once, of several languages and sizes, all in a git
    # repository: 200, and 1,000
    many = {}
    for count in (200, 1_000):
        files = folder / f"many{count}"
        files.mkdir()
        for n in range(count):
            size = 5 + n * 7 % 60
            name, part = [
                (f"code{n:04}.rs", RUST),
                (f"page{n:04}.html", HTML),
                (f"script{n:04}.pl", PERL),
                (f"notes{n:04}.md", NOTE),
                (f"text{n:04}.txt", line),
            ][n % 5]
            (files / name).write_text("".join(part.format(n=i) for i in range(size)))
        git = ["git", "-C", str(files), "-c", "user.name=bench", "-c", "user.email=bench@localhost"]
        for command in (["init", "-q"], ["add", "."], ["commit", "-q", "-m", "all"]):
            subprocess.run([*git, *command], check=True)
        # a wildcard: so many names do not fit on a Windows command line
        many[f"{count} files"] = [str(files / "*.*")]
    return {
        "empty": [],
        "small.rs": [str(small)],
        # the same with all of Power Mode Effects and the Pixel Cats
        "effects": [str(small)],
        "big.rs": [str(big)],
        "repo.rs": [str(in_repo)],
        "text.txt": [str(text)],
        "notes.md": [str(notes)],
        "live.md": [str(live)],
        "data.json": [str(data)],
        "line.json": [str(line_json)],
        "page.html": [str(page)],
        "script.pl": [str(script)],
        "prose.txt": [str(prose)],
        **many,
        "mixed": mixed(folder / "mixed"),
        "long files": long_files(
            folder / "long", [big, page, script, notes, live, data, text]
        ),
    }


def work_files(folder: Path) -> dict[str, tuple[Path, Path | None]]:
    """The files of the cases that do what can make the window hang, and
    what they are compared with. `needle` is what is searched for."""
    # 1 MB of code with 13,000 matches
    code = folder / "work.rs"
    text = "".join(RUST.format(n=n) for n in range(2_600))
    code.write_text(text.replace("total", "needle", 13_000))
    # with a change every few functions
    other = folder / "other.rs"
    other.write_text(code.read_text().replace("7 what a part", "7 how a part"))
    # 50 MB of text with a match every 5,000 lines
    large = folder / "large.txt"
    line = "{n:07} the quick brown fox jumps over the lazy dog, again and again\n"
    found = "{n:07} the quick brown fox looks for a needle in some very large file\n"
    with large.open("w") as f:
        for n in range(750_000):
            f.write((line if n % 5_000 else found).format(n=n))
    return {"work": (code, other), "large": (large, None)}


# Settings of a case that are not the usual ones.
CONFIG = {
    "effects": """<NotepadPlus><GUIConfigs>
<GUIConfig name="NotepadEXView" powerMode="yes" pixelCats="2" />
</GUIConfigs></NotepadPlus>
""",
    "live.md": """<NotepadPlus><GUIConfigs>
<GUIConfig name="NotepadEXView" liveMarkdown="yes" />
</GUIConfigs></NotepadPlus>
""",
    "prose.txt": """<NotepadPlus><GUIConfigs>
<GUIConfig name="ScintillaPrimaryView" Wrap="yes" />
</GUIConfigs></NotepadPlus>
""",
}

# --check: the milliseconds a frame may take, by step: the middle one, and the
# one that 1 in 20 is slower than. Several times what a computer of 2026
# takes, so that a slow build server passes, and a step that got slower with
# the size of the document does not.
LIMITS = {
    "typing": (40, 100),
    "rest": (20, 100),
    "caret": (20, 50),
    "scrolling": (30, 60),
    "erasing": (40, 100),
    "pasting": (50, 150),
    "carets": (130, 300),
    "edited": (40, 150),
}
# The same for the cases `work` and `large`: the longest frame, which is how
# long the window hangs.
WORK_LIMITS = {
    "work": {
        "opening": 150,
        "finding": 150,
        "replacing": 250,
        "undoing": 200,
        "saving": 200,
        "comparing": 200,
    },
    "large": {
        "opening": 300,
        "finding": 100,
        "replacing": 350,
        "undoing": 100,
        "saving": 100,
    },
}
# How often a case that is too slow is tried again: the computer may have
# been busy with something else.
RETRIES = 2

# --against: what a release is compared in with the one before. Long enough
# documents that most of a time is work, not the clock, and few enough that a
# release does not wait an hour.
AGAINST = ["small.rs", "big.rs", "text.txt", "live.md", "page.html", "prose.txt", "200 files",
           "work", "large"]
# Clearly slower is both: by this share, and by these milliseconds. Two runs of
# one build on GitHub's computers differ by less.
SLOWER = 1.3
# Or all the steps of a case together, by this share: a step of 2 ms can get
# much slower and stay below those milliseconds. Equal programs differ by up to
# an eighth.
SLOWER_ALL = 1.25
# The slow frames of a step count from this on: a screen shows one each 16.7 ms.
# With 20 frames that number is the second slowest, which is 4 ms in one run
# and 18 in the next.
FRAME_MS = 16.7
SLOWER_MS = {"startup_ms": 150.0, "_done_ms": 100.0, "_p95_ms": 4.0, "_ms": 1.5}


def clearly_slower(old: list[dict[str, float]], new: list[dict[str, float]]) -> list[str]:
    """What takes clearly longer in the runs `new` than in `old`, a line each.
    Both the middle run and the best one have to say so: something else that
    the computer did makes single runs slower, never faster."""
    found = []
    # how many times longer each step takes, by the middle and the best run
    longer = {statistics.median: [], min: []}
    for name in new[0]:
        if name.endswith("_max_ms"):
            # one frame of many: chance
            continue
        least = next((ms for end, ms in SLOWER_MS.items() if name.endswith(end)), None)
        a = [run[name] for run in old if name in run]
        b = [run[name] for run in new if name in run]
        if least is None or not a or not b:
            continue
        if least == SLOWER_MS["_ms"] and min(a) > 0 and min(b) > 0:
            for of, shares in longer.items():
                shares.append(of(b) / of(a))
        if all(
            of(b) > of(a) * SLOWER and of(b) > of(a) + least for of in (min, statistics.median)
        ) and not (name.endswith("_p95_ms") and statistics.median(b) < FRAME_MS):
            found.append(f"{name}: {statistics.median(a):.1f} -> {statistics.median(b):.1f}")
    if longer[min]:
        whole = [statistics.geometric_mean(shares) for shares in longer.values()]
        if min(whole) > SLOWER_ALL:
            found.append(f"all steps together: {(whole[0] - 1) * 100:.0f}% longer")
    return found


def too_slow(case: str, values: dict[str, float]) -> list[str]:
    """What took longer than LIMITS or WORK_LIMITS, a line each."""
    found = []
    if case in WORK_LIMITS:
        for work, limit in WORK_LIMITS[case].items():
            name = f"{work}_max_ms"
            if name not in values:
                found.append(f"{work} did not get done")
            elif values[name] > limit:
                found.append(f"{name} is {values[name]:.1f}, the limit is {limit}")
        return found
    for step, limits in LIMITS.items():
        for name, limit in zip((f"{step}_ms", f"{step}_p95_ms"), limits):
            if name not in values:
                found.append(f"{name} was not measured")
            elif values[name] > limit:
                found.append(f"{name} is {values[name]:.1f}, the limit is {limit}")
    return found


def run_once(
    exe: Path,
    case: str,
    files: list[str] | tuple[Path, Path | None],
    folder: Path,
    json_settings: Path | None = None,
) -> dict[str, float]:
    settings = Path(tempfile.mkdtemp(dir=folder))
    if json_settings:
        shutil.copyfile(json_settings, settings / "settings.json")
    if case in CONFIG:
        (settings / "config.xml").write_text(CONFIG[case])
    out = settings / "result.json"
    said = settings / "said.txt"
    env = dict(os.environ, NOTEPADEX_CONFIG_DIR=str(settings), NOTEPADEX_BENCH=str(out))
    if case in WORK_LIMITS:
        # it is changed: a copy for each run
        for name, file in zip(("WORK", "OTHER"), files):
            if file:
                copy = settings / file.name
                shutil.copyfile(file, copy)
                env[f"NOTEPADEX_BENCH_{name}"] = str(copy)
        files = []
    command = [str(exe), "-multiInst", *files]
    if sys.platform == "linux" and not (env.get("DISPLAY") or env.get("WAYLAND_DISPLAY")):
        if not shutil.which("xvfb-run"):
            sys.exit("no display: install xvfb, or run this in a desktop session")
        command = ["xvfb-run", "-a", "-s", "-screen 0 1280x800x24", *command]
    if case == "mixed":
        # .log files open in the log viewer, which follows them
        (settings / "logviewer.json").write_text('{"openLogFiles": true}')
    with Writer(files) if case == "mixed" else contextlib.nullcontext():
        # (in a file: a program it starts could hold a pipe open)
        with said.open("wb") as file:
            ended = subprocess.run(command, env=env, timeout=600, stderr=file)
    if ended.returncode:
        why_it_ended(case, ended.returncode, said, settings)
        ended.check_returncode()
    return json.loads(out.read_text())


def why_it_ended(case: str, code: int, said: Path, settings: Path) -> None:
    """Shows what the program said and its crash reports, as the folder they
    are in is removed."""
    print(f"{case}: NotepadEX ended with {code}", file=sys.stderr)
    for file in [said, *sorted((settings / "crashes").glob("crash-*.txt"))]:
        print(f"\n{file.name}:\n{file.read_text(errors='replace')[-20_000:]}", file=sys.stderr)


def middle(runs: list[dict[str, float]]) -> dict[str, float]:
    """The middle of each number."""
    names = dict.fromkeys(name for run in runs for name in run)
    return {name: statistics.median(r[name] for r in runs if name in r) for name in names}


def against(old: Path, new: Path, cases: dict, count: int, folder: Path, args) -> tuple:
    """Runs both programs by turns, so that a computer that gets slower or
    faster meanwhile does so for both. A case that looks slower is run as
    often again before that counts. Returns the numbers of both and the lines
    of what is clearly slower."""
    numbers, slow = ({}, {}), []
    for case, files in cases.items():
        print(f"{case}...", file=sys.stderr)
        runs = ([], [])
        for again in range(2):
            for n in range(count):
                # not always the same one first
                for which in (0, 1) if n % 2 == 0 else (1, 0):
                    exe = (old, new)[which]
                    try:
                        runs[which].append(run_once(exe, case, files, folder, args.settings))
                    except (OSError, ValueError, subprocess.SubprocessError) as error:
                        if which:
                            raise
                        # it need not know how to do what is newer than it
                        print(f"  the old one: {error}", file=sys.stderr)
            found = clearly_slower(*runs)
            if not found:
                break
            if not again:
                print("  looks slower, measuring again", file=sys.stderr)
        slow += [f"{case}: {line}" for line in found]
        for which in (0, 1):
            if runs[which]:
                numbers[which][case] = middle(runs[which])
    return *numbers, slow


def accepted(release: str | None) -> str | None:
    """Why this release may be slower: its line in slower-releases.txt."""
    for line in (ROOT / "bench" / "slower-releases.txt").read_text(encoding="utf-8").splitlines():
        version, _, reason = line.partition(":")
        if release and version.strip() == release:
            return reason.strip() or "no reason given"
    return None


def size_of(exe: Path) -> dict[str, float]:
    data = exe.read_bytes()
    mb = 1024 * 1024
    return {
        "program_mb": round(len(data) / mb, 2),
        "download_mb": round(len(gzip.compress(data, 6)) / mb, 2),
    }


def show(result: dict, before: dict | None) -> None:
    for case, values in result.items():
        old = (before or {}).get(case, {})
        print(f"\n{case}")
        for name, value in values.items():
            row = f"  {name:<20} {value:>10.2f}"
            if name in old:
                change = f"{(value / old[name] - 1) * 100:+.0f}%" if old[name] else ""
                row = f"  {name:<20} {old[name]:>10.2f} -> {value:>10.2f}  {change}"
            print(row)


def main() -> None:
    parser = argparse.ArgumentParser(description="Measures NotepadEX (see the top of this file).")
    parser.add_argument("--exe", type=Path, default=ROOT / "target" / "release" / EXE)
    parser.add_argument("--runs", type=int, default=3, help="runs of each case; the median counts")
    parser.add_argument("--case", action="append", help="only this case (may be repeated)")
    parser.add_argument("--save", type=Path, help="write the numbers to this file")
    parser.add_argument("--compare", type=Path, help="show the numbers of this file beside them")
    parser.add_argument("--settings", type=Path, help="a settings.json to run every case with")
    parser.add_argument(
        "--check", action="store_true", help="one run of each case; fail if one is too slow"
    )
    parser.add_argument(
        "--against",
        type=Path,
        metavar="OLD",
        help="run this program and --exe by turns; fail if --exe is clearly slower",
    )
    parser.add_argument(
        "--release", help="with --against: the version of --exe, for bench/slower-releases.txt"
    )
    parser.add_argument(
        "--part", default="1/1", help="with --against: 1/2 is every second case, 2/2 the others"
    )
    args = parser.parse_args()
    exe = args.exe.resolve()
    if not exe.is_file():
        sys.exit(f"{exe} not found: run cargo build --release -p notepadex first")
    if args.against and not args.against.is_file():
        sys.exit(f"{args.against} not found")
    result = {"size": size_of(exe)}
    slow = []
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        folder = Path(tmp)
        cases = documents(folder) | work_files(folder)
        for name in args.case or []:
            if name not in cases:
                sys.exit(f"no case {name}: there are {', '.join(cases)}")
        if args.against:
            old = args.against.resolve()
            part, parts = map(int, args.part.split("/"))
            chosen = {case: cases[case] for case in args.case or AGAINST[part - 1 :: parts]}
            before, after, slow = against(old, exe, chosen, args.runs, folder, args)
            result |= after
            show(result, {"size": size_of(old)} | before)
            cases = {}
        for case, files in cases.items():
            if args.case and case not in args.case:
                continue
            print(f"{case}...", file=sys.stderr)
            if args.check:
                for _ in range(1 + RETRIES):
                    result[case] = run_once(exe, case, files, folder, args.settings)
                    found = too_slow(case, result[case])
                    if not found:
                        break
                    print(*(f"  {line}" for line in found), sep="\n", file=sys.stderr)
                slow += [f"{case}: {line}" for line in found]
                continue
            runs = [run_once(exe, case, files, folder, args.settings) for _ in range(args.runs)]
            result[case] = middle(runs)
    if not args.against:
        show(result, json.loads(args.compare.read_text()) if args.compare else None)
    if args.save:
        args.save.write_text(json.dumps(result, indent=2) + "\n")
    if slow:
        if args.against:
            found = "\nClearly slower than before:\n  " + "\n  ".join(slow)
            if reason := accepted(args.release):
                print(f"{found}\n\nAccepted for {args.release}: {reason}")
                return
            sys.exit(found)
        sys.exit("\nToo slow:\n  " + "\n  ".join(slow))


if __name__ == "__main__":
    main()
