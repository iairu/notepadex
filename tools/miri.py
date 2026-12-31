#!/usr/bin/env python3
"""Runs tests in Miri, which stops at undefined behavior: memory used after
it was freed or beyond its end, references that must not exist side by side,
values that a type does not have, data races.

    python3 tools/miri.py                       the crates in CRATES below
    python3 tools/miri.py -p nex-core -- undo   one crate, tests by their names
    python3 tools/miri.py --seconds 300         more time for each test

It gets the compiler that it needs with rustup.

Miri interprets the program, a few hundred times slower than it runs, and it
knows only part of the system (no other programs, for example). So each test
has a process and a time of its own, and ends as one of:

    passed       ran to its end
    cut short    nothing wrong until its time was over
    beyond Miri  nothing wrong until it asked for what Miri does not have
    FAILED       undefined behavior, or the test itself failed

Only the last one is an error. Miri's reports are in target/miri-reports.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import signal
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPORTS = ROOT / "target" / "miri-reports"
# Of one day, so that a newer Miri does not find something else overnight.
# tools/sanitize.py has the same.
NIGHTLY = "nightly-2026-12-30"
CARGO = ["cargo", f"+{NIGHTLY}", "miri"]

# What runs without a window, a network and C libraries.
CRATES = [
    "nex-core", "nex-collab", "nex-helpers", "nex-index", "nex-kernel", "nex-letters", "nex-log", "nex-lsp",
    "nex-patch", "nex-plugin", "nex-rc", "nex-redraw", "nex-session", "nex-spell", "nex-split", "nex-umlet",
]

# Tree Borrows: the older rules (Stacked Borrows) refuse crossbeam-epoch,
# which rayon and so the text buffer use, for a pattern that is allowed now.
# Leaks: the threads of rayon live as long as the program.
FLAGS = "-Zmiri-disable-isolation -Zmiri-env-forward=RUST_BACKTRACE -Zmiri-tree-borrows -Zmiri-ignore-leaks"

BEYOND = re.compile(r"^(?:test .* )?error: unsupported operation: (.*)", re.MULTILINE)
WRONG = re.compile(r"^(?:test .* )?error: (?!aborting|test failed)(.*)|^(thread .* panicked at .*)", re.MULTILINE)


def environment() -> dict:
    env = dict(os.environ)
    env["MIRIFLAGS"] = f"{FLAGS} {env.get('MIRIFLAGS', '')}".strip()
    env.setdefault("CARGO_TARGET_DIR", str(ROOT / "target" / "miri-build"))
    return env


def compile_tests(package: str, env: dict) -> list[tuple[str, str]]:
    """The programs of tests of a package: a name and the file for each."""
    run = subprocess.run(
        [*CARGO, "test", "--locked", "-p", package, "--tests", "--no-run",
         "--message-format", "json-render-diagnostics"],
        cwd=ROOT, env=env, stdout=subprocess.PIPE, text=True)
    if run.returncode:
        raise RuntimeError(f"{package} does not compile for Miri")
    found = []
    for line in run.stdout.splitlines():
        if not line.startswith("{"):
            continue
        part = json.loads(line)
        if part.get("executable") and part.get("profile", {}).get("test"):
            found.append((f"{package}/{part['target']['name']}", part["executable"]))
    return found


def runner(exe: str) -> list[str]:
    """Without cargo, whose lock would let only one test run at a time."""
    where = subprocess.check_output(["rustup", "which", "--toolchain", NIGHTLY, "cargo-miri"], text=True)
    return [where.strip(), "runner", exe]


def names_of(exe: list[str], folder: str, env: dict) -> list[str] | None:
    """The tests of a program, without those that are ignored."""
    lists = []
    for flags in ([], ["--ignored"]):
        run = subprocess.run([*exe, *flags, "--list"], cwd=folder, env=env, stdout=subprocess.PIPE, text=True)
        if run.returncode:
            return None
        lists.append([x[: -len(": test")] for x in run.stdout.splitlines() if x.endswith(": test")])
    return [name for name in lists[0] if name not in lists[1]]


RUNNING: set[int] = set()


def end(process: int) -> None:
    """Ends a test with the processes it started."""
    try:
        os.killpg(process, signal.SIGKILL)
    except ProcessLookupError:
        pass


def run_test(program: str, exe: list[str], name: str, folder: str, env: dict, seconds: float):
    report = REPORTS / program.replace("/", ".") / (name.replace("::", ".") + ".txt")
    report.parent.mkdir(parents=True, exist_ok=True)
    with report.open("w") as out:
        test = subprocess.Popen([*exe, "--exact", name, "--nocapture"], cwd=folder, env=env,
                                stdout=out, stderr=out, start_new_session=True)
        RUNNING.add(test.pid)
        try:
            code = test.wait(seconds)
        except subprocess.TimeoutExpired:
            end(test.pid)
            test.wait()
            return program, name, "cut short", ""
        finally:
            RUNNING.discard(test.pid)
    if code == 0:
        return program, name, "passed", ""
    text = report.read_text(errors="replace")
    if beyond := BEYOND.search(text):
        return program, name, "beyond Miri", beyond[1]
    wrong = WRONG.search(text)
    return program, name, "FAILED", (wrong[1] or wrong[2]) if wrong else f"ended with {code}"


def main() -> int:
    ask = argparse.ArgumentParser(description="Runs tests in Miri.")
    ask.add_argument("-p", "--package", action="append")
    ask.add_argument("--seconds", type=float, default=60, help="for each test (60)")
    ask.add_argument("--jobs", type=int, default=os.cpu_count() or 2)
    ask.add_argument("names", nargs="*", help="only tests with one of these in the name")
    asked = ask.parse_args()

    def stop(*_) -> None:
        for process in list(RUNNING):
            end(process)
        os._exit(130)

    signal.signal(signal.SIGINT, stop)
    signal.signal(signal.SIGTERM, stop)

    env = environment()
    subprocess.run(["rustup", "toolchain", "install", NIGHTLY, "--profile", "minimal", "-c", "miri,rust-src"], check=True)
    subprocess.run([*CARGO, "setup"], cwd=ROOT, env=env, check=True)
    env["MIRI_SYSROOT"] = subprocess.check_output(
        [*CARGO, "setup", "--print-sysroot"], cwd=ROOT, env=env, text=True).strip()
    shutil.rmtree(REPORTS, ignore_errors=True)

    broken, tests = [], []
    for package in asked.package or CRATES:
        try:
            programs = compile_tests(package, env)
        except RuntimeError as e:
            broken.append(str(e))
            continue
        folder = str(ROOT / "crates" / package)
        for program, exe in programs:
            start = runner(exe)
            names = names_of(start, folder, env)
            if names is None:
                broken.append(f"{program} does not start in Miri")
                continue
            if asked.names:
                names = [n for n in names if any(a in n for a in asked.names)]
            tests += [(program, start, name, folder, env, asked.seconds) for name in names]

    print(f"{len(tests)} tests, {asked.jobs} at a time, up to {asked.seconds:g} s each", flush=True)
    with ThreadPoolExecutor(asked.jobs) as pool:
        ended = []
        for one in pool.map(lambda t: run_test(*t), tests):
            ended.append(one)
            if len(ended) % 50 == 0:
                print(f"  {len(ended)} of {len(tests)}", flush=True)

    for how in ("cut short", "beyond Miri", "FAILED"):
        those = [e for e in ended if e[2] == how]
        if those:
            print(f"\n{how}:")
        for program, name, _, why in those:
            print(f"  {program}: {name}{'  ' + why if why else ''}")
    counts = {how: sum(e[2] == how for e in ended) for how in ("passed", "cut short", "beyond Miri", "FAILED")}
    print("\n" + ", ".join(f"{n} {how}" for how, n in counts.items()))
    for problem in broken:
        print(problem)
    if counts["FAILED"]:
        print(f"Miri's reports: {REPORTS}")
    return 1 if counts["FAILED"] or broken or not tests else 0


if __name__ == "__main__":
    sys.exit(main())
