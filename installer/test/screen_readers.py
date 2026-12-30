#!/usr/bin/env python3
"""Uses NotepadEX with a real screen reader, with the keyboard alone, and
compares what the reader says with what it is to say: NVDA on Windows, Orca
on Linux. (VoiceOver is done by hand: docs/SCREEN-READER-TESTS.md.)

    python installer/test/screen_readers.py --new <package> --nvda <nvda_....exe>
    /usr/bin/python3 installer/test/screen_readers.py --new <package>
    /usr/bin/python3 installer/test/screen_readers.py --exe target/debug/notepadex

The packages are those of real_app.py. With --exe a program that was built is
used where it is. On Linux it needs orca, xvfb, openbox, xdotool and
dbus-run-session, and opens a display of its own, so the keys do not go to
your programs. On Windows it presses the keys of the computer it runs on.

What is said goes to --out (dist/screen-readers): said.md is the table of
what was done, said and expected.
"""

from __future__ import annotations

import argparse
import contextlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import real_app
from real_app import APART, WINDOWS, App, Failed, Linux, Portable, Windows, check, wait_for

NOTES = "first line of notes\nsecond line has apples\n\nfourth line, the end\n"
OTHER = "other file text\nand more of it\n"
HEADINGS = "# Top heading\n\nintroduction\n\n## Sub heading\n\nlast words\n"
CODE = "let one = 1;\nlet two = ;\nlet three = 3;\nlet four = 4;\n"
TABLE = "Name,Price\nTea,3.20\nCoffee,4.50\n"
BOARD = """{"nodes": [
{"id": "b", "type": "text", "text": "Build", "x": 300, "y": 0, "width": 200, "height": 80},
{"id": "a", "type": "text", "text": "Plan", "x": 0, "y": 0, "width": 200, "height": 80}],
"edges": [{"id": "e", "fromNode": "a", "toNode": "b", "label": "then"}]}
"""


def pdf(*pages: tuple[str, ...]) -> str:
    """A PDF with lines of text on its pages."""
    kids = " ".join(f"{4 + 2 * i} 0 R" for i in range(len(pages)))
    objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        f"<< /Type /Pages /Kids [{kids}] /Count {len(pages)} >>",
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]
    for i, lines in enumerate(pages):
        objects.append(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
            f"/Contents {5 + 2 * i} 0 R /Resources << /Font << /F1 3 0 R >> >> >>"
        )
        text = " 0 -40 Td ".join(f"({line}) Tj" for line in lines)
        text = f"BT /F1 24 Tf 72 700 Td {text} ET"
        objects.append(f"<< /Length {len(text)} >>\nstream\n{text}\nendstream")
    out, at = "%PDF-1.4\n", []
    for i, o in enumerate(objects):
        at.append(len(out))
        out += f"{i + 1} 0 obj\n{o}\nendobj\n"
    table = "".join(f"{a:010} 00000 n \n" for a in at)
    size = len(objects) + 1
    end = f"trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{len(out)}\n%%EOF\n"
    return f"{out}xref\n0 {size}\n0000000000 65535 f \n{table}{end}"


PDF = pdf(("Quarterly report", "Sales went up"), ("Details",))


# ----- the screen readers ----------------------------------------------------


class Orca:
    """Orca without a voice: it logs what it would say."""

    name = "Orca"
    KEYS = {"enter": "Return", "esc": "Escape", "pagedown": "Next", "backspace": "BackSpace"}
    SAY_ALL = "KP_Add"

    def __init__(self, tmp: Path, out: Path, _nvda):
        self.log = out / "orca.log"
        self.log.unlink(missing_ok=True)
        home = tmp / "home"
        own = home / ".local/share/orca"
        own.mkdir(parents=True)
        # A voice that has no sound card keeps Orca waiting.
        (own / "orca-customizations.py").write_text(
            "from orca import debug, speech\n"
            "speech.shutdown()\nspeech.init = lambda: None\n"
            "debug.debugFile.reconfigure(line_buffering=True)\n"
        )
        self.env = os.environ | {"HOME": str(home), "LANG": "C.UTF-8"}
        for name in ("XDG_DATA_HOME", "XDG_CONFIG_HOME"):
            self.env.pop(name, None)
        self.running = []
        self.output = (out / "orca-output.txt").open("wb")
        self.run("openbox")
        # (with the Python of the system, which has the modules of Orca)
        self.run(sys.executable, shutil.which("orca"), "--replace", "--debug-file", str(self.log))
        wait_for("Orca starts", 30, lambda: any("creen reader on" in s for s in self.said()))

    def run(self, *command: str) -> None:
        started = subprocess.Popen(command, env=self.env, stdout=self.output, stderr=self.output)
        self.running.append(started)

    def said(self) -> list[str]:
        if not self.log.exists():
            return []
        log = self.log.read_text(encoding="utf-8", errors="replace")
        # a text can have quotation marks in it, and lines
        texts = re.findall(r"SPEECH OUTPUT: '(.*?)'(?: \{.*?\}+| None)?$", log, re.MULTILINE | re.DOTALL)
        return [text for t in texts if (text := " ".join(t.split()))]

    def press(self, keys: str) -> None:
        *held, key = keys.split("+")
        key = self.KEYS.get(key, key if len(key) == 1 else key.capitalize())
        self.xdotool("key", "--delay", "50", "+".join([*held, key]))

    def type(self, text: str) -> None:
        self.xdotool("type", "--delay", "90", text)

    def say_all(self) -> None:
        self.xdotool("key", self.SAY_ALL)

    def xdotool(self, *args: str) -> None:
        subprocess.run(["xdotool", *args], check=True, timeout=60)

    def to_front(self, _app: App) -> None:
        pass

    def again(self) -> None:
        pass

    def picture(self, to: Path) -> None:
        with contextlib.suppress(OSError, subprocess.SubprocessError):
            subprocess.run(["import", "-window", "root", str(to)], timeout=20, **APART)

    def end(self) -> None:
        for process in reversed(self.running):
            process.terminate()


# A voice for NVDA that writes down what it is given to say.
VOICE = '''
import os
import queueHandler
import synthDriverHandler
from speech.commands import CharacterModeCommand, IndexCommand
from synthDriverHandler import synthDoneSpeaking, synthIndexReached


class SynthDriver(synthDriverHandler.SynthDriver):
    name = "nexsaid"
    description = "Writes what is said to a file"
    supportedSettings = ()
    supportedCommands = {CharacterModeCommand, IndexCommand}
    supportedNotifications = {synthDoneSpeaking, synthIndexReached}

    @classmethod
    def check(cls):
        return True

    def speak(self, sequence):
        text = " ".join(" ".join(s for s in sequence if isinstance(s, str)).split())
        if text:
            with open(os.path.join(os.path.dirname(__file__), "said.txt"), "a", encoding="utf-8") as f:
                f.write(text + "\\n")
        for item in sequence:
            if isinstance(item, IndexCommand):
                self.tell(synthIndexReached, index=item.index)
        self.tell(synthDoneSpeaking)

    def tell(self, what, **more):
        queueHandler.queueFunction(queueHandler.eventQueue, what.notify, synth=self, **more)

    def cancel(self):
        pass
'''

# English, no welcome, no questions, and the voice above. NVDA waits 0.1 s for
# the caret after a key and then reads where it was before: too short where
# there is no graphics card, as on GitHub.
NVDA_SETTINGS = """[general]
    language = en
    showWelcomeDialogAtStartup = False
    saveConfigurationOnExit = False
    playStartAndExitSounds = False
[update]
    autoCheck = False
    startupNotification = False
    askedAllowUsageStats = True
[development]
    enableScratchpadDir = True
[speech]
    synth = nexsaid
    autoLanguageSwitching = False
[editableText]
    caretMoveTimeoutMs = 1500
"""


class Nvda:
    """A portable NVDA in a folder of its own."""

    name = "NVDA"
    KEYS = {
        "enter": 0x0D, "esc": 0x1B, "tab": 0x09, "backspace": 0x08, "space": 0x20,
        "pagedown": 0x22, "end": 0x23, "home": 0x24, "left": 0x25, "up": 0x26,
        "right": 0x27, "down": 0x28, "insert": 0x2D, "shift": 0x10, "ctrl": 0x11, "alt": 0x12,
    }  # fmt: skip
    EXTENDED = {"pagedown", "end", "home", "left", "up", "right", "down", "insert"}

    def __init__(self, tmp: Path, out: Path, nvda: Path):
        import ctypes

        self.user32 = ctypes.windll.user32
        self.folder = tmp / "nvda"
        make = [nvda, "--create-portable-silent", f"--portable-path={self.folder}", "--minimal"]
        subprocess.run([str(m) for m in make], timeout=240, **APART)
        self.exe = self.folder / "nvda.exe"
        wait_for("NVDA is unpacked", 60, self.exe.exists)
        config = self.folder / "userConfig"
        voice = config / "scratchpad" / "synthDrivers"
        voice.mkdir(parents=True, exist_ok=True)
        (voice / "nexsaid.py").write_text(VOICE, encoding="utf-8")
        (config / "nvda.ini").write_text(NVDA_SETTINGS, encoding="utf-8")
        self.file = voice / "said.txt"
        command = [str(self.exe), "--minimal", "--debug-logging", f"--log-file={out / 'nvda.log'}"]
        self.process = subprocess.Popen(command, **APART)
        time.sleep(5)
        # it says nothing by itself when it starts: ask for the time
        self.press("insert+f12")
        wait_for("NVDA speaks", 60, self.said)

    def said(self) -> list[str]:
        if not self.file.exists():
            return []
        return self.file.read_text(encoding="utf-8", errors="replace").splitlines()

    def press(self, keys: str) -> None:
        names = keys.split("+")
        for down in (True, False):
            for name in names if down else reversed(names):
                if name in self.KEYS:
                    code = self.KEYS[name]
                elif re.fullmatch(r"f\d+", name):
                    code = 0x6F + int(name[1:])
                else:
                    code = self.user32.VkKeyScanW(ord(name)) & 0xFF
                flags = (0x1 if name in self.EXTENDED else 0) | (0 if down else 0x2)
                self.user32.keybd_event(code, self.user32.MapVirtualKeyW(code, 0), flags, 0)
                time.sleep(0.03)

    def type(self, text: str) -> None:
        for c in text:
            shift = "shift+" if self.user32.VkKeyScanW(ord(c)) & 0x100 else ""
            self.press("space" if c == " " else shift + c)
            time.sleep(0.06)

    def say_all(self) -> None:
        self.press("insert+down")

    def to_front(self, app: App) -> None:
        mouse = real_app.Mouse(app.pid)
        if "in front: " in mouse.focus() and not mouse.focus().endswith("(the main window)"):
            mouse.click_text()
        print(mouse.focus())

    def again(self) -> None:
        """To another program and back. NVDA waits half a second for a
        program that gets the keyboard, and then says nothing at all until
        the keyboard moves. GitHub's machines have no graphics card, so
        drawing a window for the first time can take longer."""
        print("(NVDA gave up waiting for the window: to another one and back)")
        self.press("alt+tab")
        time.sleep(1.5)
        self.press("alt+tab")

    def picture(self, to: Path) -> None:
        with contextlib.suppress(Exception):
            real_app.photo(to)

    def end(self) -> None:
        subprocess.run([str(self.exe), "--quit"], timeout=30, **APART)


# ----- the test --------------------------------------------------------------


class Test:
    def __init__(self, reader, app: App, out: Path):
        self.reader, self.app, self.out = reader, app, out
        self.heard = len(reader.said())
        self.rows: list[tuple[str, str, str]] = []

    def step(self, what: str, does, *expected: str, never: tuple[str, ...] = (), rest: float = 0.7, again: bool = False) -> None:
        """Does `does`, and looks whether the reader then says each of
        `expected` and nothing of `never` (patterns; capitals do not matter).
        `again`: the window gets the keyboard, which NVDA can miss."""
        does()
        if again:
            said = lambda: all(self.found(e, self.reader.said()[self.heard :]) for e in expected)
            with contextlib.suppress(Failed):
                wait_for(what, 5, said)
            if not said():
                self.reader.again()
        end = time.monotonic() + 6
        quiet, count = time.monotonic(), self.heard
        while True:
            said = self.reader.said()
            if len(said) != count:
                quiet, count = time.monotonic(), len(said)
            now = said[self.heard :]
            missing = [e for e in expected if not self.found(e, now)]
            # what comes late belongs to this step and not to the next one
            if time.monotonic() - quiet > rest and not missing or time.monotonic() > end:
                break
            time.sleep(0.1)
        self.heard = count
        wrong = [f"does not say “{e}”" for e in missing]
        wrong += [f"says “{n}”" for n in never if self.found(n, now)]
        heard = " / ".join(now).replace("\u200b", "")
        check(not wrong, f"{what}: {', '.join(wrong) or 'well said'} [{heard}]")
        self.rows.append((what, heard, ", ".join(wrong) or "yes"))
        if wrong:
            self.reader.picture(self.out / f"{re.sub('[^a-z0-9]+', '-', what.lower())[:50]}.png")

    @staticmethod
    def found(pattern: str, said: list[str]) -> bool:
        return re.search(pattern, "\n".join(said), re.IGNORECASE | re.MULTILINE) is not None

    def press(self, what: str, keys: str, *expected: str, **more) -> None:
        self.step(f"{what} ({keys})", lambda: self.reader.press(keys), *expected, **more)

    def type(self, what: str, text: str, *expected: str, **more) -> None:
        self.step(f"{what} (type {text!r})", lambda: self.reader.type(text), *expected, **more)

    def write(self) -> None:
        table = [f"### What {self.reader.name} says", "", "| Done | Said | As expected |", "| --- | --- | --- |"]
        table += ["| " + " | ".join(c.replace("|", "\\|") for c in row) + " |" for row in self.rows]
        text = "\n".join(table) + "\n"
        (self.out / "said.md").write_text(text, encoding="utf-8")
        if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
            with open(summary, "a", encoding="utf-8") as f:
                f.write(text)


# The rows of lists that are not check boxes, said as if they were.
CHECKED = r"\b(un)?checked\b"


def use(t: Test, files: dict[str, Path]) -> None:
    app = t.app
    line = r"^{}\W*$".format

    def name(file: str) -> str:
        """NVDA says the point of a file name."""
        return re.escape(file).replace(r"\.", r"( dot |\.)")

    # opening
    t.step("Start with a file", lambda: started(t, files["notes"]), name("notes.txt"), "first line of notes", again=True)
    # (Orca says nothing when the caret is there already)
    nvda = t.reader.name == "NVDA"
    t.press("To the start", "ctrl+home", *["first line of notes"] * nvda)

    # reading
    t.press("Next line", "down", line("second line has apples"))
    t.press("An empty line", "down", line("blank"))
    t.press("Next line", "down", "fourth line")
    t.press("Line before", "up", line("blank"))
    t.press("Line before", "up", line("second line has apples"))
    t.press("Next character", "right", line("e"))
    t.press("Next word", "ctrl+right", line("line" if nvda else "second"))
    t.press("Start of the line", "home", line("s"))
    t.press("Select a character", "shift+right", r"\bs\b.*selected|^selected")
    t.press("Unselect", "left", "unselected")

    # editing
    t.type("Type a word", "pears ", never=(CHECKED,))
    t.press("Delete a character", "backspace", "space", never=("window|frame",))
    t.type("Type a space", " ")
    t.press("Read the changed line", "up", "first line")
    t.press("Read the changed line", "down", "pears second line has apples", "changed line")

    # finding
    t.press("Open Find", "ctrl+f", r"\bFind\b.*dialog", r"Find what")
    t.type("Type what to find", "fourth")
    t.press("Find it", "enter", "line 4: fourth line", never=("can't find", "dialog"))
    t.press("Leave Find", "esc", name("notes.txt"), "fourth")
    t.press("Open Find", "ctrl+f", "Find what")
    t.type("Type what is not there", "zebra")
    t.press("Do not find it", "enter", "can.t find the text .?zebra")
    t.press("Next field of Find", "tab", "Backward direction.*check ?box|check ?box.*Backward direction")
    t.press("Leave Find", "esc", name("notes.txt"))

    # saving
    t.press("Save", "ctrl+s", r"\bsaved\b")
    text = files["notes"].read_text(encoding="utf-8")
    check("pears second line has apples" in text and "zebra" not in text, f"the file is saved ({text!r})")

    # another file, and the question before an unsaved one closes
    if WINDOWS:
        t.press("Open a file", "ctrl+o", "Open", "File name")
        t.type("Its path", str(files["other"]))
        t.press("Open it", "enter", name("other.txt"), "other file text", again=True)
    else:
        t.step("Open a file", lambda: app.launch(files["other"]), name("other.txt"), "other file text")
    t.press("Next line", "down", "and more of it")
    t.type("Change it", "x")
    t.press("Close it", "ctrl+w", r"Save.*dialog|dialog.*Save", "Save file .*" + name("other.txt"), r"\bYes\b")
    t.press("Next button", "tab", r"\bNo\b.*button")
    t.press("Cancel", "esc", name("other.txt"))

    # headings, and reading on
    t.step("Open a Markdown file", lambda: app.launch(files["headings"]), name("headings.md"), "Top heading")
    t.press("Next heading", "alt+pagedown", "Sub heading")
    t.press("To the start", "ctrl+home", "Top heading")
    t.step("Read on to the end", t.reader.say_all, "introduction", "Sub heading", "last words", rest=1.5)

    # a table: each cell with the header of its column
    t.step("Open a CSV file", lambda: app.launch(files["table"]), name("prices.csv"))
    t.press("Open the command palette", "ctrl+shift+p")
    t.type("Look for the table view", "CSV Table View", "CSV Table View")
    t.press("Show it as a table", "enter", "Name", "header, A1", rest=1.5)
    t.press("Next row", "down", "Tea", "Name, A2")
    t.press("Next column", "right", r"3\.20", "Price, B2")
    t.press("Next row", "down", r"4\.50", "Price, B3")

    # a PDF, line by line with the text cursor
    t.step("Open a PDF", lambda: app.launch(files["report"]), name("report.pdf"), rest=1.5)
    t.press("Turn on the text cursor", "ctrl+f7", "text cursor on")
    t.press("Next line", "down", line("quarterly report"))
    t.press("Next line", "down", line("sales went up"))
    t.press("Next page", "down", line("page 2"))
    t.press("Next line", "down", line("details"))

    # a board, item by item
    t.step("Open a board", lambda: app.launch(files["board"]))
    t.press("First item", "alt+pagedown", "Plan, card", r"leads to Build \(?then")
    t.press("Next item", "alt+pagedown", "Build, card", r"comes from Plan \(?then")
    t.press("Its connection", "alt+pagedown", "Arrow from Plan to Build")
    t.press("The end", "alt+pagedown", "No item after this one")

    # what is only drawn on a line: a wavy line, a mark in the margin
    t.step("Open a program", lambda: app.launch(files["code"]), name("code.js"), "let one")
    t.press("A line with an error", "down", "let two", "syntax error")
    t.press("A line without one", "down", "let three", never=("error",))
    t.press("Set a bookmark", "ctrl+f2")
    t.press("Next line", "down", "let four", never=("bookmark",))
    t.press("The line with the bookmark", "up", "let three", "bookmark")
    check(app.answers(), "NotepadEX still answers")


def started(t: Test, file: Path) -> None:
    t.app.start(file)
    t.reader.to_front(t.app)


class Built(Portable):
    """A program that was built, where it is."""

    kind = "Built"

    def __init__(self, out: Path, tmp: Path, exe: Path):
        super().__init__(out, tmp)
        self.exe = exe
        self.folder = exe


def main() -> None:
    parser = argparse.ArgumentParser(description="Uses NotepadEX with a real screen reader.")
    which = parser.add_mutually_exclusive_group(required=True)
    which.add_argument("--new", type=Path, help="the package to install and try")
    which.add_argument("--exe", type=Path, help="the program to try, without installing")
    parser.add_argument("--nvda", type=Path, help="Windows: NVDA's installer, nvda_<version>.exe")
    parser.add_argument("--limit", type=float, default=600, help="seconds it may take")
    parser.add_argument("--out", type=Path, default=real_app.ROOT / "dist" / "screen-readers")
    args = parser.parse_args()
    if WINDOWS and not args.nvda:
        parser.error("--nvda is needed on Windows")
    if real_app.MAC:
        parser.error("VoiceOver is done by hand: docs/SCREEN-READER-TESTS.md")
    if not WINDOWS and "NOTEPADEX_TEST_DISPLAY" not in os.environ:
        # a display and a session of its own
        os.environ["NOTEPADEX_TEST_DISPLAY"] = "own"
        command = ["dbus-run-session", "--", "xvfb-run", "-a", "-s", "-screen 0 1280x900x24"]
        os.execvp(command[0], [*command, sys.executable, *sys.argv])
    sys.stdout.reconfigure(encoding="utf-8", line_buffering=True)
    for name in ("new", "exe", "nvda", "out"):
        if getattr(args, name):
            setattr(args, name, getattr(args, name).resolve())
    args.out.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        tmp = Path(folder).resolve()
        if args.exe:
            system = Built(args.out, tmp, args.exe)
        else:
            system = (Windows if WINDOWS else Linux)(args.out, tmp)
            for path in (system.folder, system.settings):
                if path.exists():
                    sys.exit(f"{path} is there already: this would replace your NotepadEX")
            system.install(args.new)
        app = App(system, args.out)
        app.write_settings()
        real_app.give_up_after(args.limit, app)
        files = {
            "notes": ("notes.txt", NOTES),
            "other": ("other.txt", OTHER),
            "headings": ("headings.md", HEADINGS),
            "table": ("prices.csv", TABLE),
            "report": ("report.pdf", PDF),
            "board": ("plan.canvas", BOARD),
            "code": ("code.js", CODE),
        }
        texts = [text for _, text in files.values()]
        files = {k: tmp / name for k, (name, _) in files.items()}
        for file, text in zip(files.values(), texts):
            file.write_text(text, encoding="utf-8", newline="\n")

        reader = test = None
        try:
            reader = (Nvda if WINDOWS else Orca)(tmp, args.out, args.nvda)
            test = Test(reader, app, args.out)
            use(test, files)
        except Exception as e:  # what was said until then is worth reading
            real_app.failed(f"{type(e).__name__}: {e}")
            if reader:
                reader.picture(args.out / "end.png")
        finally:
            if test:
                test.write()
            if app.process and app.running():
                app.kill()
            if reader:
                reader.end()
    if real_app.FAILURES:
        print(f"\nScreen readers: {len(real_app.FAILURES)} failed")
        for what in real_app.FAILURES:
            print(f"  {what}")
        sys.exit(1)
    print("Everything was said as expected.")


if __name__ == "__main__":
    main()
