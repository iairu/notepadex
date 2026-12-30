#!/usr/bin/env python3
"""Measures how soon a letter that is typed is on the screen, and how evenly
the frames follow each other, with real key presses in a real window.

    cargo build --release -p notepadex
    python3 bench/latency.py --exe target/release/notepadex --save before.json
    ... change something, build again ...
    python3 bench/latency.py --exe target/release/notepadex --compare before.json

`run.py` times NotepadEX's own code, frame after frame. This is the rest too:
the waits between a key and its frame, drawing, and showing. It types at the
pace of a fast typist, at moments that have nothing to do with the frames,
into code of 700 lines, without and with Power Mode Effects and Pixel Cats.

For Windows, and X11 on Linux; without a display it starts Xvfb there. Compare
numbers of one computer only, and leave it alone meanwhile. `--graphics` chooses
what draws (`-graphics=` in src/graphics.rs), and `NOTEPADEX_REPAINT=all` draws
the whole window for every frame.
"""

import argparse
import ctypes
import json
import os
import random
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

VIEWS = {
    "plain": "",
    "effects": 'powerMode="yes"',
    "cats": 'pixelCats="1"',
    "everything": 'powerMode="yes" pixelCats="2"',
}
CODE = """\
/// Item {n}: what a part of the program looks like.
pub fn item_{n}(values: &[u32], name: &str) -> Option<String> {{
    let total: u32 = values.iter().map(|v| v * {n}).sum();
    // the text and the number, as "name: total"
    (total > 1_000).then(|| format!("{{name}}: {{total}}"))
}}

"""
RETURN, DOWN, LETTER = 0xFF0D, 0xFF54, ord(";")
WINDOWS = sys.platform == "win32"


class Keyboard:
    """Presses keys as a keyboard does, with the X server's XTEST."""

    def __init__(self):
        self.x = ctypes.CDLL("libX11.so.6")
        self.test = ctypes.CDLL("libXtst.so.6")
        self.x.XOpenDisplay.restype = ctypes.c_void_p
        self.display = ctypes.c_void_p(self.x.XOpenDisplay(None))
        if not self.display:
            sys.exit("no X display")

    def press(self, symbol: int) -> float:
        code = self.x.XKeysymToKeycode(self.display, ctypes.c_ulong(symbol))
        at = time.time()
        for down in (1, 0):
            self.test.XTestFakeKeyEvent(self.display, code, down, ctypes.c_ulong(0))
        self.x.XFlush(self.display)
        return at

    def focus(self, x: int, y: int) -> None:
        """Clicks there, and gives the window the keyboard, as a window manager
        does: there may be none."""
        self.point(x, y, click=True)
        root = self.x.XDefaultRootWindow
        root.restype = ctypes.c_ulong
        root = root(self.display)
        window, child = ctypes.c_ulong(), ctypes.c_ulong()
        other = [ctypes.byref(ctypes.c_int()) for _ in range(5)]
        self.x.XQueryPointer(
            self.display, ctypes.c_ulong(root), ctypes.byref(window), ctypes.byref(child), *other
        )
        if child.value:
            self.x.XSetInputFocus(self.display, child, 2, ctypes.c_ulong(0))
        self.x.XSync(self.display, 0)

    def point(self, x: int, y: int, click: bool = False) -> None:
        self.test.XTestFakeMotionEvent(self.display, -1, x, y, ctypes.c_ulong(0))
        for down in (1, 0) if click else ():
            self.test.XTestFakeButtonEvent(self.display, 1, down, ctypes.c_ulong(0))
        self.x.XFlush(self.display)


class WindowsKeyboard:
    """The same with Windows' own functions, for an American keyboard."""

    KEYS = {RETURN: 0x0D, DOWN: 0x28, LETTER: 0xBA}

    def __init__(self):
        self.user32 = ctypes.windll.user32

    def press(self, symbol: int) -> float:
        at = time.time()
        for up in (0, 2):
            self.user32.keybd_event(self.KEYS[symbol], 0, up, 0)
        return at

    def focus(self, x: int, y: int) -> None:
        self.user32.SetCursorPos(x, y)
        for button in (2, 4):
            self.user32.mouse_event(button, 0, 0, 0, 0)


def share(values: list[float], part: float) -> float:
    values = sorted(values)
    return values[min(len(values) - 1, int(len(values) * part))]


def cpu(program: subprocess.Popen) -> float:
    if WINDOWS:
        times = [ctypes.c_uint64() for _ in range(4)]
        handle = ctypes.c_void_p(int(program._handle))
        ctypes.windll.kernel32.GetProcessTimes(handle, *map(ctypes.byref, times))
        return (times[2].value + times[3].value) / 10_000_000
    fields = Path(f"/proc/{program.pid}/stat").read_text().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


def measure(
    exe: Path, view: str, seconds: float, settings: str | None, graphics: str | None
) -> dict[str, float]:
    folder = Path(tempfile.mkdtemp())
    log = folder / "frames"
    code = folder / "code.rs"
    code.write_text("".join(CODE.format(n=n) for n in range(100)))
    (folder / "config.xml").write_text(
        f'<NotepadPlus><GUIConfigs><GUIConfig name="NotepadEXView" setupDone="yes" {view} />'
        "</GUIConfigs></NotepadPlus>"
    )
    if settings:
        (folder / "settings.json").write_text(settings)
    env = dict(os.environ, NOTEPADEX_CONFIG_DIR=str(folder), NOTEPADEX_FRAME_LOG=str(log))
    env.pop("WAYLAND_DISPLAY", None)
    how = [f"-graphics={graphics}"] if graphics else []
    program = subprocess.Popen(
        [str(exe), "-multiInst", "-x0", "-y0", *how, str(code)], env=env, stderr=subprocess.DEVNULL
    )
    try:
        keys = WindowsKeyboard() if WINDOWS else Keyboard()
        for _ in range(120):  # the first start from a cold disk takes a while
            if program.poll() is not None:
                sys.exit("NotepadEX has ended: start it by hand to see why")
            if log.exists() and log.stat().st_size:
                break
            time.sleep(0.5)
        time.sleep(5)
        keys.focus(500, 400)
        time.sleep(1)
        for _ in range(3):
            keys.press(DOWN)
            time.sleep(0.05)
        time.sleep(4)
        chance = random.Random(1)
        pressed = []
        first, began = time.time(), cpu(program)
        end = first + seconds
        while time.time() < end:
            # (no words: a completion would take the keys after them)
            if len(pressed) % 40 == 39:
                keys.press(RETURN)
            pressed.append(keys.press(LETTER))
            time.sleep(chance.uniform(0.05, 0.12))
        time.sleep(0.3)
        used = (cpu(program) - began) / (time.time() - first)
        rest = time.time()
        time.sleep(3)
    finally:
        program.kill()
        program.wait()
    frames = [line.split() for line in log.read_text().splitlines()]
    frames = [(float(a), float(b), int(n)) for a, b, n in frames if n.isdigit()]
    shutil.rmtree(folder, ignore_errors=True)

    # every letter is in the frames in the order it was typed
    shown = [b for a, b, n in frames if a > first for _ in range(n)]
    if len(shown) != len(pressed):
        sys.exit(f"{len(pressed)} letters typed, {len(shown)} arrived: is another window in front?")
    took = [(b - a) * 1000 for a, b in zip(pressed, shown)]
    ends = [b for _, b, _ in frames if first < b < end]
    gaps = [(b - a) * 1000 for a, b in zip(ends, ends[1:])]
    drawn = [(b - a) * 1000 for a, b, _ in frames if first < b < end]
    return {
        "key_ms": statistics.median(took),
        "key_p95_ms": share(took, 0.95),
        "key_max_ms": max(took),
        "key_spread_ms": statistics.pstdev(took),
        "fps": len(ends) / seconds,
        "gap_p95_ms": share(gaps, 0.95),
        "frame_ms": statistics.median(drawn),
        "frame_p95_ms": share(drawn, 0.95),
        "cpu_percent": used * 100,
        "rest_fps": sum(b > rest for _, b, _ in frames) / 3,
    }


def main() -> None:
    args = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    args.add_argument("--exe", type=Path, required=True)
    args.add_argument("--seconds", type=float, default=15)
    args.add_argument("--case", choices=VIEWS, action="append")
    args.add_argument("--settings", type=Path, help="a settings.json to start with")
    args.add_argument("--graphics", help="opengl, or on Windows also directx or software")
    args.add_argument("--save", type=Path)
    args.add_argument("--compare", type=Path)
    args = args.parse_args()
    if not WINDOWS and not os.environ.get("DISPLAY"):
        if not shutil.which("xvfb-run"):
            sys.exit("no display: install xvfb")
        screen = "-screen 0 1280x800x24"
        sys.exit(subprocess.run(["xvfb-run", "-a", "-s", screen, sys.executable, *sys.argv]).returncode)
    settings = args.settings.read_text() if args.settings else None
    before = json.loads(args.compare.read_text()) if args.compare else {}
    result = {}
    for case in args.case or VIEWS:
        result[case] = measure(args.exe.resolve(), VIEWS[case], args.seconds, settings, args.graphics)
        print(f"\n{case}")
        for name, value in result[case].items():
            old = before.get(case, {}).get(name)
            was = "" if old is None else f"{old:>9.2f} ->"
            print(f"  {name:<14} {was} {value:>9.2f}", flush=True)
    if args.save:
        args.save.write_text(json.dumps(result, indent=1))


if __name__ == "__main__":
    main()
