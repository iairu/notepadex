#!/usr/bin/env python3
"""Runs every test, whatever fails on the way, and ends with one list of all
that failed.

    python tools/test.py                        every test of every package
    python tools/test.py -p nex-core            what cargo takes to choose packages
    python tools/test.py -p nex-core -- undo    after --: names, and flags of the tests
    python tools/test.py --failed               only what failed the last time

`cargo test` runs nothing at all when one crate does not compile, and loses
the other tests of a program that crashes. Here only what needs the broken
crate is left out, and a program that crashed or hung is started again with
the tests it had not finished.

So fix everything on the list, then run --failed, and do not start over after
each repair. The list is also in target/failed-tests.json.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CARGO = os.environ.get("CARGO", "cargo")
ON_GITHUB = os.environ.get("GITHUB_ACTIONS") == "true"
# A program of tests that says nothing for so long hangs.
SILENCE = float(os.environ.get("NEX_TEST_SILENCE", 20 * 60))
# After a crash these are tried one by one, to find the test that did it.
# Tests start in the order of the list, so it is among the first ones.
SUSPECTS = 2 * (os.cpu_count() or 4)
# Windows takes 32767 characters in a command.
COMMAND = 20_000

COLOURS = re.compile(r"\x1b\[[0-9;]*m")
FINISHED = re.compile(r"^test (.+?)(?: - should panic)? \.\.\. (?:ok|ignored)", re.MULTILINE)
RESULT = re.compile(r"^test result: .*? (\d+) passed; (\d+) failed", re.MULTILINE)


class Program:
    """A compiled program of tests: a library, a program or a file of tests/."""

    def __init__(self, package: str, kind: str, name: str, folder: str, exe: str | None = None):
        self.package, self.kind, self.name = package, kind, name
        self.folder, self.exe = folder, exe

    @property
    def key(self) -> tuple[str, str, str]:
        return (self.package, self.kind, self.name)

    def __str__(self) -> str:
        return f"{self.package} ({self.kind}{'' if self.kind == 'lib' else ' ' + self.name})"


def kind_of(target: dict) -> str:
    kind = target["kind"][0]
    return kind if kind in ("bin", "test", "example", "bench") else "lib"


# ----- compiling -------------------------------------------------------------


def programs_of(choice: list[str]) -> dict:
    """Every program of tests that the chosen packages have."""
    asked = [CARGO, "metadata", "--no-deps", "--format-version", "1"]
    data = json.loads(subprocess.check_output(asked, cwd=ROOT))
    named = [b for a, b in zip(choice, choice[1:]) if a in ("-p", "--package")]
    named += [a.split("=", 1)[1] for a in choice if a.startswith("--package=")]
    found = {}
    for package in data["packages"]:
        if named and package["name"] not in named:
            continue
        for target in package["targets"]:
            if target["test"]:
                folder = str(Path(package["manifest_path"]).parent)
                p = Program(package["name"], kind_of(target), target["name"], folder)
                found[p.key] = p
    return found


def compile_all(command: list[str], programs: dict) -> tuple[list[str], list[str]]:
    """Fills in `exe` of what compiles. Returns what did not, as cargo says it,
    and the folders of libraries that the programs need."""
    command = [CARGO, *command, "--message-format=json-render-diagnostics"]
    print("$", *command, flush=True)
    cargo = subprocess.Popen(
        command, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.PIPE, encoding="utf-8", errors="replace"
    )
    broken, errors = [], []

    def tell() -> None:
        for line in cargo.stderr:
            sys.stderr.write(line)
            line = COLOURS.sub("", line).strip()
            if found := re.match(r"error: could not compile (.+?)(?: due to .*)?$", line):
                broken.append(found[1].replace("`", ""))
            elif line.startswith("error"):
                errors.append(line)

    teller = threading.Thread(target=tell)
    teller.start()
    folders = []
    by_folder = {(p.folder, p.kind, p.name): p for p in programs.values()}
    for line in cargo.stdout:
        if not line.startswith("{"):
            continue
        message = json.loads(line)
        if message["reason"] == "build-script-executed":
            folders += [f.split("=", 1)[-1] for f in message["linked_paths"]]
        if message["reason"] == "compiler-artifact" and message["profile"]["test"] and message["executable"]:
            target = message["target"]
            where = (str(Path(message["manifest_path"]).parent), kind_of(target), target["name"])
            if where in by_folder:
                by_folder[where].exe = message["executable"]
    code = cargo.wait()
    teller.join()
    if code != 0 and not broken:
        # a build script, a wrong option, no network
        broken.append(errors[0] if errors else f"cargo ended with {code}")
    return broken, folders


# ----- running ---------------------------------------------------------------


class Runner:
    def __init__(self, folders: list[str], flags: list[str]):
        self.flags = flags
        self.passed = 0
        # (program, test or None for all of it, what it said)
        self.failed: list[tuple[Program, str | None, str]] = []
        name = {"win32": "PATH", "darwin": "DYLD_FALLBACK_LIBRARY_PATH"}.get(sys.platform, "LD_LIBRARY_PATH")
        now = [os.environ[name]] if os.environ.get(name) else []
        self.env = os.environ | {name: os.pathsep.join([*dict.fromkeys(folders), *now])}

    def start(self, program: Program, args: list[str]) -> tuple[int, str]:
        """Runs it, shows what it says, and returns that with its exit code."""
        env = self.env | {"CARGO_MANIFEST_DIR": program.folder}
        process = subprocess.Popen(
            [program.exe, *args], cwd=program.folder, env=env,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace",
        )  # fmt: skip
        said = []
        heard = [time.monotonic()]

        def read() -> None:
            for line in process.stdout:
                heard[0] = time.monotonic()
                said.append(line)
                sys.stdout.write(line)
                sys.stdout.flush()

        reader = threading.Thread(target=read, daemon=True)
        reader.start()
        hung = False
        while True:
            try:
                code = process.wait(5)
                break
            except subprocess.TimeoutExpired:
                if time.monotonic() - heard[0] > SILENCE:
                    hung = True
                    process.kill()
        # (what it started can still run, and hold its output)
        reader.join(10)
        text = COLOURS.sub("", "".join(said))
        if hung:
            text += f"\nended after {SILENCE / 60:.0f} minutes without a word\n"
        return code, text

    def names(self, program: Program, filters: list[str]) -> list[str]:
        """Its tests in the order they start."""
        done = subprocess.run(
            [program.exe, *self.flags, *filters, "--list", "--format", "terse"], cwd=program.folder,
            env=self.env, stdin=subprocess.DEVNULL, capture_output=True, encoding="utf-8", errors="replace", timeout=300,
        )  # fmt: skip
        return re.findall(r"^(.+): test$", done.stdout, re.MULTILINE)

    def run(self, program: Program, filters: list[str]) -> None:
        print(f"\n== {program} ==", flush=True)
        code, text = self.start(program, [*self.flags, *filters])
        if self.count(program, code, text):
            return
        # not one that has no list of tests (harness = false)
        if re.search(r"^running \d+ tests?$", text, re.MULTILINE):
            self.go_on(program, self.names(program, filters), code, text)
        else:
            self.failed.append((program, None, f"ended with {code}\n{last_lines(text)}"))

    def run_only(self, program: Program, names: list[str]) -> None:
        """These tests, in as many starts as the length of a command needs."""
        while names:
            size, some = 0, []
            while names and size < COMMAND:
                size += len(names[0]) + 3
                some, names = [*some, names[0]], names[1:]
            code, text = self.start(program, [*self.flags, "--exact", *some])
            if not self.count(program, code, text):
                self.go_on(program, some, code, text)

    def count(self, program: Program, code: int, text: str) -> bool:
        """Notes how the tests went. False when it ended before it was done."""
        result = RESULT.findall(text)
        if not result:
            if code == 0:
                self.passed += 1  # no tests by name (harness = false)
            return code == 0
        self.passed += int(result[-1][0])
        failed = text.rsplit("\nfailures:\n", 1)[1] if int(result[-1][1]) else ""
        names = re.findall(r"^    (\S.*)$", failed.split("\ntest result: ")[0], re.MULTILINE)
        for name in names:
            block = re.search(rf"^---- {re.escape(name)} stdout ----\n(.*?)(?=^---- |^failures:$)", text, re.S | re.M)
            self.failed.append((program, name, block[1].strip() if block else ""))
        if code != 0 and not names:
            self.failed.append((program, None, f"ended with {code}\n{last_lines(text)}"))
        return True

    def go_on(self, program: Program, names: list[str], code: int, text: str) -> None:
        """After a crash: finds the test that did it, and runs the others."""
        finished = set(FINISHED.findall(text))
        self.passed += len(finished & set(names))
        rest = [n for n in names if n not in finished]
        print(f"\n== {program} ended with {code}: {len(rest)} tests are left ==", flush=True)
        before = len(self.failed)
        for name in rest[:SUSPECTS]:
            code, said = self.start(program, [*self.flags, "--exact", name])
            if not self.count(program, code, said):
                self.failed.append((program, name, f"ended its program with {code}\n{last_lines(said)}"))
        if len(self.failed) == before:
            what = f"ended with {code} while many tests ran, but not with one of them alone\n"
            self.failed.append((program, None, what + last_lines(text)))
        self.run_only(program, rest[SUSPECTS:])


def last_lines(text: str) -> str:
    return "\n".join(text.strip().splitlines()[-15:])


# ----- the list --------------------------------------------------------------


def report(runner: Runner, broken: list[str], left_out: list[Program]) -> None:
    failed = runner.failed
    if not failed and not broken:
        print(f"\nAll {runner.passed} tests passed.")
        text = f"All {runner.passed} tests passed."
    else:
        short = [f"{what} does not compile" for what in broken]
        if left_out:
            short.append("not run, because they do not compile or need what does not: " + ", ".join(map(str, left_out)))
        short += [f"{p}: {name or 'the whole program'}" for p, name, _ in failed]
        title = f"{len(failed)} failed, {len(broken)} did not compile, {runner.passed} passed"
        print(f"\n{'=' * 70}\n{title}\n")
        for line in short:
            print(f"  {line}")
        print("\nFix all of them, then run only these: python tools/test.py --failed")
        details = [f"### {p}: {name or 'the whole program'}\n\n~~~~\n{said[:3000]}\n~~~~\n" for p, name, said in failed]
        text = "\n".join([f"## {title}\n", *[f"- {line}" for line in short], "", *details])
        if ON_GITHUB:
            message = "\n".join([title, *short]).replace("%", "%25").replace("\r", "").replace("\n", "%0A")
            print(f"::error title=Tests::{message}")
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as file:
            # GitHub takes 1 MB for a step
            file.write(text[:900_000] + "\n")


def main() -> None:
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")
    args = sys.argv[1:]
    if args and args[0] in ("-h", "--help"):
        sys.exit(__doc__)
    store = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "failed-tests.json"
    again = "--failed" in args
    only = {}
    if again:
        if len(args) > 1:
            sys.exit("--failed takes the packages and flags of the run before; give it alone")
        if not store.exists():
            sys.exit("There is no list of failed tests: run python tools/test.py first.")
        last = json.loads(store.read_text(encoding="utf-8"))
        choice, flags, filters = last["choice"], last["flags"], []
        for entry in last["failed"]:
            only[tuple(entry["program"])] = entry["tests"]
        if not only:
            sys.exit(print("Nothing failed the last time."))
    else:
        cut = args.index("--") if "--" in args else len(args)
        choice, rest = args[:cut], args[cut + 1 :]
        flags = [a for a in rest if a.startswith("-")]
        filters = [a for a in rest if not a.startswith("-")]

    chosen = choice if any(a.startswith(("-p", "--package")) for a in choice) else ["--workspace", *choice]
    programs = programs_of(choice)
    if again:
        programs = {key: p for key, p in programs.items() if key in only}
        if not programs:
            sys.exit("What failed the last time is no longer there: run python tools/test.py.")
        # Only those programs, but with the same packages: with others, cargo
        # would compile the dependencies with other features.
        targets = {("--lib",) if p.kind == "lib" else (f"--{p.kind}", p.name) for p in programs.values()}
        command = ["test", "--no-run", *chosen, *[a for t in sorted(targets) for a in t]]
    else:
        # `cargo test` has no --keep-going. This compiles the same files.
        command = ["build", "--all-targets", "--keep-going", *chosen]
    broken, folders = compile_all(command, programs)

    runner = Runner(folders, flags)
    left_out = []
    for key, program in programs.items():
        if not program.exe:
            if broken:
                left_out.append(program)
        elif only.get(key):
            print(f"\n== {program} ==", flush=True)
            runner.run_only(program, only[key])
        else:
            runner.run(program, filters)

    failed: dict = {}
    for program in left_out:
        failed[program.key] = only.get(program.key)
    for program, name, _ in runner.failed:
        names = failed.setdefault(program.key, [])
        # None: all of it
        failed[program.key] = None if name is None or names is None else [*names, name]
    store.parent.mkdir(parents=True, exist_ok=True)
    entries = [{"program": key, "tests": tests} for key, tests in failed.items()]
    store.write_text(json.dumps({"choice": choice, "flags": flags, "failed": entries}, indent=1), encoding="utf-8")
    report(runner, broken, left_out)
    sys.exit(1 if failed or broken else 0)


if __name__ == "__main__":
    main()
