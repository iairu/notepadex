#!/usr/bin/env python3
"""Lets a fuzzer look for files that crash one of NotepadEX's readers.

    python3 tools/fuzz.py                       every reader, a minute each
    python3 tools/fuzz.py --seconds 600 pdf     ten minutes for those with pdf in their name
    python3 tools/fuzz.py --library             only the readers of the library crates, which
                                                compile in a few minutes

These are the readers of the tests with damaged files (crates/nex-damaged).
Those damage good files at random. The fuzzer, LLVM's libFuzzer, also sees
which code a file made the reader run, and goes on from the files that got
somewhere new (crates/nex-damaged/src/fuzz.rs). It keeps them in
target/fuzz/corpus, so that the next run goes on where this one ended.

    python3 tools/fuzz.py png --file target/fuzz/found/png-fuzz-1

gives one file to a reader, to repeat what was found.

It works on Linux and macOS, with the normal Rust and a C++ compiler. Files
that crash a reader are in target/fuzz/found.
"""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# What libFuzzer needs in the code: a counter for each piece of it, and calls
# that tell which values were compared.
FLAGS = [
    "--cfg=nex_fuzz",
    "-Cpasses=sancov-module",
    "-Cllvm-args=-sanitizer-coverage-level=4",
    "-Cllvm-args=-sanitizer-coverage-inline-8bit-counters",
    "-Cllvm-args=-sanitizer-coverage-pc-table",
    "-Cllvm-args=-sanitizer-coverage-trace-compares",
]


# Where the lists of readers are, and what runs them.
READERS = {
    "library": ("crates/nex-damaged/tests/readers.rs", ["-p", "nex-damaged", "--test", "readers"]),
    "program": (
        "crates/notepadex/src/damaged.rs",
        ["-p", "notepadex", "--bin", "notepadex", "damaged::damaged_files_do_not_crash"],
    ),
}


def names(file: str) -> list[str]:
    """The names of the readers in `file`."""
    code = (ROOT / file).read_text("utf-8")
    return re.findall(r'Reader::(?:new|zip)\(\s*"([\w-]+)"', code)


def main() -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("only", nargs="?", help="only the readers with this in their name")
    parser.add_argument("--seconds", type=int, default=60, help="for each reader")
    parser.add_argument("--seed", type=int, default=0, help="a number, for other changes")
    parser.add_argument("--library", action="store_true", help="only crates/nex-damaged/tests")
    parser.add_argument("--program", action="store_true", help="only crates/notepadex")
    parser.add_argument("--file", type=Path, help="give this file to the reader, and change nothing")
    parser.add_argument("--build", action="store_true", help="compile, and run nothing")
    args = parser.parse_args()

    version = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    host = version.split("host: ")[1].split()[0]
    out = ROOT / "target" / "fuzz"
    env = dict(
        os.environ,
        # For a named target, so that build scripts and macros do without.
        CARGO_ENCODED_RUSTFLAGS="\x1f".join(FLAGS),
        CARGO_PROFILE_RELEASE_LTO="off",
        CARGO_PROFILE_RELEASE_DEBUG="0",
        # arithmetic that overflows is a mistake as well, though a release goes on
        CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS="true",
        CARGO_TARGET_DIR=str(out / "build"),
        NEX_DAMAGED_SECONDS=str(args.seconds),
        NEX_DAMAGED_SEED=str(args.seed),
        NEX_DAMAGED_DIR=os.environ.get("NEX_DAMAGED_DIR", str(out / "found")),
        NEX_DAMAGED_CORPUS=os.environ.get("NEX_DAMAGED_CORPUS", str(out / "corpus")),
    )
    parts = [p for p in READERS if not (args.library or args.program) or getattr(args, p)]
    chosen = {p: [n for n in names(READERS[p][0]) if (args.only or "") in n] for p in parts}
    if args.file:
        exact = [p for p in parts if args.only in chosen[p]]
        if not exact:
            parser.error("--file needs the whole name of a reader")
        chosen = {exact[0]: [args.only]}
        env["NEX_DAMAGED_FILE"] = str(args.file.resolve())
    if args.only:
        env["NEX_DAMAGED_ONLY"] = args.only
    if not any(chosen.values()):
        print(f"no reader here has {args.only} in its name")
    cargo = [os.environ.get("CARGO", "cargo"), "test", "--release", "--locked", "--target", host]
    failed = False
    for part, readers in chosen.items():
        if not readers:
            continue
        command = [*cargo, *READERS[part][1]]
        if args.build:
            command.append("--no-run")
        elif part == "program":
            command += ["--", "--exact", "--nocapture"]
        # (the other part goes on when this one found something)
        failed |= subprocess.run(command, cwd=ROOT, env=env).returncode != 0
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
