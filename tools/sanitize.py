#!/usr/bin/env python3
"""Runs tests with a sanitizer of the compiler built in, on Linux.

    python3 tools/sanitize.py address -p nex-core           memory: used after it
                                                            was freed, beyond its end
    python3 tools/sanitize.py thread -p nex-lsp             data races: two threads at
                                                            the same memory, one writes
    python3 tools/sanitize.py address -p notepadex -- uitest:: --include-ignored

What follows the first word is for tools/test.py, which runs the tests and
lists what failed. After it comes the list of what the sanitizer found, each
place once; the whole reports are in target/sanitizer-reports.

It needs clang, and gets the compiler with rustup. C code in our packages
(SQLite, for example) has the sanitizer too, but the libraries of the system
do not.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# as in tools/miri.py
NIGHTLY = "nightly-2026-12-30"
KINDS = ("address", "thread")
# Tests that a sanitizer cannot run, with why. They run without one.
SKIPPED = {
    "address": [
        # measure how fast something is
        "caret_timing", "do_not_hold_up_a_deep_tree",
    ],
    "thread": [
        "caret_timing", "do_not_hold_up_a_deep_tree",
        # reads the stack of another thread, while the sanitizer holds signals back
        "stack::tests::says_where_another_thread_is",
        # crates/notepadex/src/uitest/robot/disk.rs
        "uitest::robot::", "uitest::power_cuts::",
    ],
}
# Not the targets that have a sanitizer in them (x86_64-unknown-linux-gnuasan):
# some packages know the targets by their names, and refuse those.
TARGET = "x86_64-unknown-linux-gnu"


def environment(kind: str, reports: Path) -> dict:
    name = TARGET.replace("-", "_")
    env = dict(os.environ)
    for tool in ("CC", "CXX"):
        env.setdefault(f"{tool}_{name}", {"CC": "clang", "CXX": "clang++"}[tool])
        env.setdefault(f"{tool}FLAGS".replace("CCFLAGS", "CFLAGS") + f"_{name}",
                       f"-fsanitize={kind} -fno-omit-frame-pointer -g1")
    env |= {
        "RUSTUP_TOOLCHAIN": NIGHTLY,
        "CARGO_BUILD_TARGET": TARGET,
        # (with a target, build scripts and macros are compiled without them)
        "RUSTFLAGS": f"-Zsanitizer={kind} -Cforce-frame-pointers=yes"
        + (" --cfg thread_sanitizer" if kind == "thread" else ""),
        "CARGO_INCREMENTAL": "0",
        # the lines of a report, and no more: the program is large
        "CARGO_PROFILE_DEV_DEBUG": "line-tables-only",
        # several times faster than none, and the checks are put in before it
        "CARGO_PROFILE_DEV_OPT_LEVEL": "1",
        # code is larger with a sanitizer, and so is its stack
        "RUST_MIN_STACK": str(32 << 20),
    }
    env.setdefault("CARGO_TARGET_DIR", str(ROOT / "target" / f"{kind}-sanitizer"))
    to = f"log_path={reports / 'report'}"
    if kind == "address":
        # Memory that is still held at the end is no error here: GTK, the
        # graphics driver and what lives as long as the program hold some.
        env["ASAN_OPTIONS"] = f"{to}:detect_leaks=0:detect_stack_use_after_return=1"
    else:
        # Without it in the standard library, locks and channels look like
        # races.
        env["CARGO_UNSTABLE_BUILD_STD"] = "std,panic_abort,panic_unwind,test"
        # go on after a report, and let the test decide whether it passed
        known = ROOT / "tools" / "thread-sanitizer.txt"
        env["TSAN_OPTIONS"] = f"{to}:suppressions={known}:halt_on_error=0:exitcode=0:report_signal_unsafe=0:second_deadlock_stack=1"
    return env


def found(reports: Path) -> Counter:
    """What the reports say, with the first line of our own code in each."""
    all_of_it: Counter = Counter()
    for file in sorted(reports.glob("report.*")):
        text = file.read_text(errors="replace")
        for part in re.split(r"^={10,}$", text, flags=re.MULTILINE):
            if title := re.search(r"(?:ERROR|WARNING): (\w+Sanitizer: [^(\n]*)", part):
                what = re.sub(r" on (unknown )?address.*", "", title[1]).strip()
                ours = re.search(r"#\d+ (.*?) \S*?(crates/(?!\S*/vendor/)\S+?:\d+)", part)
                # or else the first line of a package, and not of Rust itself
                lines = re.findall(r"#\d+ (?:0x\w+ in )?(.*?)(?: \(\S*\+0x.*)?$", part, re.MULTILINE)
                first = next((x for x in lines if "/rustlib/" not in x), lines[0] if lines else "")
                all_of_it[f"{what}  {ours[2] if ours else first}"] += 1
    return all_of_it


def failed(folder: str) -> list[str]:
    """The tests that tools/test.py says failed."""
    try:
        last = json.loads((Path(folder) / "failed-tests.json").read_text(encoding="utf-8"))
    except OSError:
        return []
    out = []
    for entry in last["failed"]:
        package, _, name = entry["program"]
        out += [f"{package} {name}: {test}" for test in entry["tests"] or ["the whole program"]]
    return out


def main() -> int:
    if len(sys.argv) < 2 or sys.argv[1] not in KINDS:
        sys.exit(__doc__)
    kind = sys.argv[1]
    reports = ROOT / "target" / "sanitizer-reports" / kind
    env = environment(kind, reports)
    subprocess.run(["rustup", "toolchain", "install", NIGHTLY, "--profile", "minimal", "-c", "rust-src"], check=True)
    shutil.rmtree(reports, ignore_errors=True)
    reports.mkdir(parents=True)
    # The program and its tests each take several GB to compile: one after the
    # other. (What does not compile is told below.)
    words = sys.argv[2:]
    packages = words[: words.index("--")] if "--" in words else words
    if not any(w.startswith(("-p", "--package")) for w in packages):
        packages = ["--workspace", *packages]
    if "--failed" not in packages:
        subprocess.run(["cargo", "build", "--bins", "--keep-going", *packages], cwd=ROOT, env=env)
        words = [*words, *([] if "--" in words else ["--"]), *[f"--skip={name}" for name in SKIPPED[kind]]]
    tests = subprocess.run([sys.executable, str(ROOT / "tools" / "test.py"), *words], env=env)
    if tests.returncode and (names := failed(env["CARGO_TARGET_DIR"])):
        print("\nTests that failed:", *names, sep="\n  ")
    problems = found(reports)
    if problems:
        print(f"\nThe {kind} sanitizer found {len(problems)} places ({reports}):")
        for place, times in problems.most_common():
            print(f"  {times:4}  {place}")
    else:
        print(f"\nThe {kind} sanitizer found nothing.")
    return 1 if problems or tests.returncode else 0


if __name__ == "__main__":
    sys.exit(main())
