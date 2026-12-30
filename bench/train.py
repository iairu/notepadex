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
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FOLDER = ROOT / "target" / "profile"
EXE = "notepadex.exe" if os.name == "nt" else "notepadex"


def output(*command: str) -> str:
    return subprocess.check_output(command, cwd=ROOT, encoding="utf-8")


def host() -> str:
    lines = output("rustc", "-vV").splitlines()
    return next(line.split()[1] for line in lines if line.startswith("host:"))


def cargo(target: str, flag: str, arguments: list[str], folder: Path | None = None) -> None:
    """A release build with one more flag. It is given in a way that adds it to
    those of .cargo/config.toml (RUSTFLAGS would replace them), and for a
    target, so that build scripts and macros are built without it."""
    command = ["cargo", "build", "--release", "--locked", "--target", target]
    command += ["--config", f"target.{target}.rustflags=[{json.dumps(flag)}]"]
    if folder:
        command += ["--target-dir", str(folder)]
    subprocess.run([*command, *arguments], cwd=ROOT, check=True)


def profile(target: str, runs: list[str]) -> None:
    raw = FOLDER / "raw"
    shutil.rmtree(raw, ignore_errors=True)
    raw.mkdir(parents=True)
    built = FOLDER / "counting"
    cargo(target, f"-Cprofile-generate={raw.as_posix()}", ["-p", "notepadex"], built)
    exe = built / target / "release" / EXE
    # beside it, for a computer without a graphics card (speed.yml)
    for library in (ROOT / "target" / "release").glob("*.dll"):
        if library.name in ("opengl32.dll", "libgallium_wgl.dll"):
            shutil.copy(library, exe.parent)
    subprocess.run(
        [sys.executable, "bench/run.py", "--exe", str(exe), "--runs", "1", *runs],
        cwd=ROOT,
        check=True,
    )
    tools = Path(output("rustc", "--print", "sysroot").strip()) / "lib/rustlib" / host() / "bin"
    merge = tools / ("llvm-profdata.exe" if os.name == "nt" else "llvm-profdata")
    if not merge.is_file():
        sys.exit("no llvm-profdata: rustup component add llvm-tools")
    out = FOLDER / f"{target}.profdata"
    subprocess.run([str(merge), "merge", "-o", str(out), str(raw)], check=True)
    print(f"{out}: {out.stat().st_size / 1024 / 1024:.1f} MB")


def build(target: str, arguments: list[str]) -> None:
    made = FOLDER / f"{target}.profdata"
    if not made.is_file():
        sys.exit(f"{made} not found: run python3 bench/train.py profile first")
    cargo(target, f"-Cprofile-use={made.as_posix()}", arguments or ["-p", "notepadex"])


def main() -> None:
    parser = argparse.ArgumentParser(description="Builds NotepadEX with a profile of real use.")
    parser.add_argument("what", choices=["profile", "build"])
    parser.add_argument("--target", default=host())
    args, others = parser.parse_known_args()
    (profile if args.what == "profile" else build)(args.target, others)


if __name__ == "__main__":
    main()
