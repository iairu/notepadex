#!/usr/bin/env python3
"""Measures NotepadEX: startup, idle, typing, scrolling, memory and size.

    cargo build --release -p notepadex
    python3 bench/run.py --save before.json
    ... change something, build again ...
    python3 bench/run.py --compare before.json

    python3 bench/run.py --check    # fails when editing is slow

Every run starts with an empty settings folder and the documents made here,
so two builds are measured on the same work. Compare numbers of one computer
only, and leave it alone meanwhile. On Linux without a display it runs under
Xvfb. What is measured, and how: crates/notepadex/src/bench.rs.
"""

import argparse
import gzip
import json
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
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
    return {
        "empty": [],
        "small.rs": [str(small)],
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
    }


# Settings of a case that are not the usual ones.
CONFIG = {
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
# How often a case that is too slow is tried again: the computer may have
# been busy with something else.
RETRIES = 2


def too_slow(values: dict[str, float]) -> list[str]:
    """What took longer than LIMITS, a line each."""
    found = []
    for step, limits in LIMITS.items():
        for name, limit in zip((f"{step}_ms", f"{step}_p95_ms"), limits):
            if name not in values:
                found.append(f"{name} was not measured")
            elif values[name] > limit:
                found.append(f"{name} is {values[name]:.1f}, the limit is {limit}")
    return found


def run_once(exe: Path, case: str, files: list[str], folder: Path) -> dict[str, float]:
    settings = Path(tempfile.mkdtemp(dir=folder))
    if case in CONFIG:
        (settings / "config.xml").write_text(CONFIG[case])
    out = settings / "result.json"
    env = dict(os.environ, NOTEPADEX_CONFIG_DIR=str(settings), NOTEPADEX_BENCH=str(out))
    command = [str(exe), "-multiInst", *files]
    if sys.platform == "linux" and not (env.get("DISPLAY") or env.get("WAYLAND_DISPLAY")):
        if not shutil.which("xvfb-run"):
            sys.exit("no display: install xvfb, or run this in a desktop session")
        command = ["xvfb-run", "-a", "-s", "-screen 0 1280x800x24", *command]
    subprocess.run(command, env=env, timeout=180, stderr=subprocess.DEVNULL, check=True)
    return json.loads(out.read_text())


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
    parser.add_argument(
        "--check", action="store_true", help="one run of each case; fail if editing is too slow"
    )
    args = parser.parse_args()
    exe = args.exe.resolve()
    if not exe.is_file():
        sys.exit(f"{exe} not found: run cargo build --release -p notepadex first")
    result = {"size": size_of(exe)}
    slow = []
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        folder = Path(tmp)
        cases = documents(folder)
        for name in args.case or []:
            if name not in cases:
                sys.exit(f"no case {name}: there are {', '.join(cases)}")
        for case, files in cases.items():
            if args.case and case not in args.case:
                continue
            print(f"{case}...", file=sys.stderr)
            if args.check:
                for _ in range(1 + RETRIES):
                    result[case] = run_once(exe, case, files, folder)
                    found = too_slow(result[case])
                    if not found:
                        break
                    print(*(f"  {line}" for line in found), sep="\n", file=sys.stderr)
                slow += [f"{case}: {line}" for line in found]
                continue
            runs = [run_once(exe, case, files, folder) for _ in range(args.runs)]
            result[case] = {
                name: statistics.median(r[name] for r in runs if name in r) for name in runs[0]
            }
    show(result, json.loads(args.compare.read_text()) if args.compare else None)
    if args.save:
        args.save.write_text(json.dumps(result, indent=2) + "\n")
    if slow:
        sys.exit("\nEditing is too slow:\n  " + "\n  ".join(slow))


if __name__ == "__main__":
    main()
