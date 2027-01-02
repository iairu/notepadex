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
# Packages of others are optimized, which makes the interface tests several
# times faster. Ours are not: that would take more than 10 GB of memory, and a
# report names every function.
OPTIMIZED = ["--config", "profile.dev.package.\"*\".opt-level=1"]
# These use the helper programs that lock themselves down (nex-cell), in which
# no sanitizer starts.
LOCKED_DOWN_TESTS = [
    "apart::tests::", "uitest::database::", "database::desktop::tests::a_file_is_browsed_and_queried",
    "convert_ui::tests::exports_and_imports_with_pictures_and_diagrams",
    "sqlite_itself", "sqlite_files_and_values",
]
# Its picture differs by 8 of 60000 pixels with both, and it is not known why.
DIFFERS = ["a_preview_stays_when_memory_is_short"]
# Tests that a sanitizer cannot run, with why. They run without one.
SKIPPED = {
    "address": [
        # measure how fast something is, or take ten minutes each
        "caret_timing", "do_not_hold_up_a_deep_tree", "uitest::contrast::",
        # limits the memory of the program, of which the sanitizer reserves
        # terabytes
        "uitest::no_memory::",
        # looks for a key in the whole memory, and the sanitizer keeps what was
        # freed for a while
        "no_key_is_found_in_memory",
        # asks the system to keep memory out of the swap file, which the
        # sanitizer does not let through
        "secret::tests::they_are_locked",
        # take more than the ten minutes that a test has
        "uitest::idle_disk::long_documents", "uitest::long_lines::text",
        *LOCKED_DOWN_TESTS,
        *DIFFERS,
    ],
    "thread": [
        "caret_timing", "do_not_hold_up_a_deep_tree", "uitest::contrast::",
        "uitest::no_memory::", "no_key_is_found_in_memory", *LOCKED_DOWN_TESTS,
        # asks the system to keep memory out of the swap file, which the
        # sanitizer does not let through
        "secret::tests::they_are_locked",
        # starts a program that may write nowhere, also not what the sanitizer
        # has to say
        "within_limits",
        # start a second process as a copy with threads (fork), which the
        # sanitizer does not support
        "interrupt::tests::",
        # limits the memory of a script, which takes too long there
        "scripts::tests::memory_is_limited",
        # reads the stack of another thread, while the sanitizer holds signals back
        "stack::tests::says_where_another_thread_is",
        # stand in for functions of the C library, which the sanitizer does
        # itself (crates/notepadex/src/uitest/robot/disk.rs)
        "uitest::robot::", "uitest::power_cuts::", "uitest::idle_disk::", "uitest::dead_drive::seen",
        "uitest::lost_drive::", "uitest::waits::seen",
        # take more than the ten minutes that a test has
        "uitest::leaks::dialogs", "uitest::long_lines::text",
        "uitest::power_mode::each_effect_alone", "uitest::proportional::text_and_caret_go_together",
        *DIFFERS,
    ],
}
# The test of that package itself is one program without names to skip.
LOCKED_DOWN = "nex-cell"
# Not the targets that have a sanitizer in them (x86_64-unknown-linux-gnuasan):
# some packages know the targets by their names, and refuse those.
TARGET = "x86_64-unknown-linux-gnu"


def symbolizer() -> str:
    """The program of LLVM that says which line of the source an address is.

    Without it the sanitizers take addr2line, which needs minutes and much
    memory for a program as large as ours, for each test again. The
    ThreadSanitizer asks for lines often, also when it reports nothing in the
    end. Some systems have it only in a folder with the version."""
    if there := shutil.which("llvm-symbolizer"):
        return there
    versions = Path("/usr/lib").glob("llvm-*/bin/llvm-symbolizer")
    newest = max(versions, key=lambda p: int(re.sub(r"\D", "", p.parts[3]) or 0), default=None)
    return str(newest) if newest else sys.exit("llvm-symbolizer is missing: install the package llvm.")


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
        # code is larger with a sanitizer, and so is its stack
        "RUST_MIN_STACK": str(32 << 20),
    }
    env.setdefault("CARGO_TARGET_DIR", str(ROOT / "target" / f"{kind}-sanitizer"))
    # The interface tests know the places where the window may wait by the names
    # of functions, which this compiler writes in another way. So they only
    # write them down (uitest/waits.rs).
    (reports / "waits").mkdir(parents=True, exist_ok=True)
    env["NEX_WAITS"] = str(reports / "waits")
    to = f"log_path={reports / 'report'}:external_symbolizer_path={symbolizer()}"
    if kind == "address":
        # Memory that is still held at the end is no error here: GTK, the
        # graphics driver and what lives as long as the program hold some.
        env["ASAN_OPTIONS"] = f"{to}:detect_leaks=0:detect_stack_use_after_return=1"
    else:
        # Without it in the standard library, locks and channels look like
        # races.
        env["CARGO_UNSTABLE_BUILD_STD"] = "std,panic_abort,panic_unwind,test"
        # a test may take longer there (uitest/mod.rs, SLOWER), the last one alone
        env.setdefault("NEX_TEST_SILENCE", str(50 * 60))
        # go on after a report, and let the test decide whether it passed
        known = ROOT / "tools" / "thread-sanitizer.txt"
        env["TSAN_OPTIONS"] = f"{to}:suppressions={known}:halt_on_error=0:exitcode=0:report_thread_leaks=0:report_signal_unsafe=0:second_deadlock_stack=1"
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
    shutil.rmtree(reports, ignore_errors=True)
    env = environment(kind, reports)
    subprocess.run(["rustup", "toolchain", "install", NIGHTLY, "--profile", "minimal", "-c", "rust-src"], check=True)
    # The program and its tests each take several GB to compile: one after the
    # other. (With the examples, cargo takes the same features as with the
    # tests. What does not compile is told below.)
    words = sys.argv[2:]
    packages = words[: words.index("--")] if "--" in words else words
    if not any(w.startswith(("-p", "--package")) for w in packages):
        packages = ["--workspace", "--exclude", LOCKED_DOWN, *packages]
        # (tools/test.py adds the first of them itself)
        words = ["--exclude", LOCKED_DOWN, *words]
    if "--failed" not in packages:
        subprocess.run(["cargo", "build", "--bins", "--examples", "--keep-going", *OPTIMIZED, *packages], cwd=ROOT, env=env)
        words = [*OPTIMIZED, *words, *([] if "--" in words else ["--"]), *[f"--skip={name}" for name in SKIPPED[kind]]]
    tests = subprocess.run([sys.executable, str(ROOT / "tools" / "test.py"), *words], env=env)
    if tests.returncode and "--failed" not in packages and failed(env["CARGO_TARGET_DIR"]):
        # Some only had too little time, beside the others.
        print("\nOnce more, what failed:", flush=True)
        tests = subprocess.run([sys.executable, str(ROOT / "tools" / "test.py"), "--failed"], env=env)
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
