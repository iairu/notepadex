#!/usr/bin/env python3
"""Sorts by time where the window's thread waited in the interface tests.

    NEX_WAITS=<folder> cargo test -p notepadex uitest::
    python tools/waits.py <folder>...            the places, the longest first
    python tools/waits.py --write <folder>...    makes the list of known places

See crates/notepadex/src/uitest/waits.rs. The list is written with every place
in the folders, so do that only after all tests ran, and look at what it adds:
a new place belongs on another thread.
"""

import json
import sys
from pathlib import Path

LIST = Path(__file__).resolve().parent.parent / "crates/notepadex/src/uitest/waits.txt"


def main() -> None:
    folders = sys.argv[1:]
    write = "--write" in folders
    folders = [f for f in folders if f != "--write"]
    if not folders:
        sys.exit(__doc__)
    places: dict[str, list] = {}
    for file in (f for d in folders for f in sorted(Path(d).glob("*.jsonl"))):
        for line in file.read_text(encoding="utf-8").splitlines():
            place, times, took, what, by = json.loads(line)
            p = places.setdefault(place, [0, 0, 0, 0, "", ""])
            p[0] += took
            p[1] += times
            p[2] += 1
            if took >= p[3]:
                p[3:] = [took, what, by]
    if write:
        LIST.write_text("".join(p + "\n" for p in sorted(places)), encoding="utf-8")
        print(f"{len(places)} places in {LIST}")
        return
    print("   all ms  longest ms    calls  tests  place")
    for place, (took, times, tests, most, what, by) in sorted(
        places.items(), key=lambda p: -p[1][0]
    ):
        print(f"{took / 1000:9.1f}  {most / 1000:10.1f}  {times:7}  {tests:5}  {place}")
        print(f"{'':43}{what}\n{'':43}{by}")


if __name__ == "__main__":
    main()
