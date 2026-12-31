#!/usr/bin/env python3
"""Builds NotepadEX with a profile of real use (profile-guided optimization).

    python3 bench/train.py profile    # makes target/profile/<target>.profdata
    python3 bench/train.py build      # a release build with that profile

`profile` builds a program that counts what it runs, lets it do the cases of
bench/run.py, and merges what it counted. The compiler then knows which code
is used most: it inlines that, and lays it out together. The profile is made on
the system that it is for. It stays useful while the code changes: functions
that are no longer the same are compiled as without one.

It needs the compiler's own tools: rustup component add llvm-tools
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FOLDER = ROOT / "target" / "profile"
EXE = "notepadex.exe" if os.name == "nt" else "notepadex"


def output(*command: str) -> str:
    return subprocess.check_output(command, cwd=ROOT, encoding="utf-8")


def host() -> str:
    lines = output("rustc", "-vV").splitlines()
    return next(line.split()[1] for line in lines if line.startswith("host:"))


def with_flags(target: str, *flags: str) -> list[str]:
    """More flags for the compiler. They are given in a way that adds them to
    those of .cargo/config.toml (RUSTFLAGS would replace them), and for a
    target, so that build scripts and macros are built without it."""
    return ["--config", f"target.{target}.rustflags={json.dumps(flags)}"]


def made(target: str) -> Path:
    return FOLDER / f"{target}.profdata"


def flags(target: str) -> list[str]:
    """What cargo is given to use the profile for `target`: nothing when there
    is none. .github/scripts/cargo-cache.py uses it too."""
    file = made(target)
    if not file.is_file():
        return []
    return with_flags(target, f"-Cprofile-use={file.as_posix()}")


def cargo(target: str, arguments: list[str]) -> None:
    command = ["cargo", "build", "--release", "--locked", "--target", target, *arguments]
    subprocess.run(command, cwd=ROOT, check=True)


def profile(target: str, runs: list[str]) -> None:
    merge = Path(output("rustc", "--print", "sysroot").strip()) / "lib/rustlib" / host() / "bin"
    merge /= "llvm-profdata.exe" if os.name == "nt" else "llvm-profdata"
    if not merge.is_file():
        sys.exit("no llvm-profdata: rustup component add llvm-tools")
    raw, counting = FOLDER / "raw", FOLDER / "counting"
    shutil.rmtree(raw, ignore_errors=True)
    raw.mkdir(parents=True)
    # nex-syntax compiles the C of some grammars again, and counting keeps the
    # copies in their crates too: the same functions twice, either will do
    twice = "/FORCE:MULTIPLE" if "msvc" in target else "-Wl,--allow-multiple-definition"
    counts = with_flags(target, f"-Cprofile-generate={raw.as_posix()}", f"-Clink-arg={twice}")
    cargo(target, [*counts, "-p", "notepadex", "--target-dir", str(counting)])
    exe = counting / target / "release" / EXE
    command = [sys.executable, "bench/run.py", "--exe", str(exe), "--runs", "1", *runs]
    subprocess.run(command, cwd=ROOT, check=True)
    new = FOLDER / "new.profdata"
    subprocess.run([str(merge), "merge", "-o", str(new), str(raw)], check=True)
    new.replace(made(target))
    print(f"{made(target)}: {made(target).stat().st_size / 1024 / 1024:.1f} MB")
    # it is as big as another release build
    shutil.rmtree(counting, ignore_errors=True)
    shutil.rmtree(raw, ignore_errors=True)
    # cargo sees the name of the profile, not that there is another in it
    shutil.rmtree(ROOT / "target" / target / "release", ignore_errors=True)


def build(target: str, arguments: list[str]) -> None:
    if not made(target).is_file():
        # a release does not wait for one
        print("::warning::No profile for this build: it is made without one (bench/train.py).")
    cargo(target, [*flags(target), *(arguments or ["-p", "notepadex"])])


def main() -> None:
    parser = argparse.ArgumentParser(description="Builds NotepadEX with a profile of real use.")
    parser.add_argument("what", choices=["profile", "build"])
    parser.add_argument("--target", default=host())
    parser.add_argument(
        "--older-than",
        type=float,
        metavar="DAYS",
        help="profile: only when there is none, or one that is older",
    )
    # what is left is for bench/run.py, or for cargo
    args, others = parser.parse_known_args()
    if args.what == "build":
        build(args.target, others)
        return
    file = made(args.target)
    if args.older_than is not None and file.is_file():
        days = (time.time() - file.stat().st_mtime) / 86_400
        if days < args.older_than:
            print(f"The profile is {days:.0f} days old: it stays.")
            return
    profile(args.target, others)


if __name__ == "__main__":
    main()
