#!/usr/bin/env python3
"""Tries the packages of a release the way their users will: installs the
version before, writes something in it, lets it update itself to the new one,
uses that, kills it, and looks whether everything is still there.

    python installer/test/real_app.py --old <package> --new <package> [--dmg <the new .dmg>]

Without --old it installs the new version itself, and tries the rest.

The packages are .msi on Windows, .zip on macOS and .tar.gz on Linux (which
needs a display: xvfb-run). It drives the released program as it is, through
its own MCP server (docs/MCP.md). It does not press keys or the mouse; the
interface tests do that. Only the boxes of Windows get keys here, and with
--plugins its window is moved with the mouse: those tests do not see them. What it leaves in --out: pictures of the program and of
those boxes, and after a failure one of the screen, the settings folder and
the logs.

It installs and removes NotepadEX, so it does not start on a computer that has
it. On Windows it needs an elevated shell.
"""

from __future__ import annotations

import argparse
import contextlib
import faulthandler
import hashlib
import http.client
import json
import os
import re
import secrets
import shutil
import signal
import socket
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import traceback
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
WINDOWS = sys.platform == "win32"
MAC = sys.platform == "darwin"
ON_GITHUB = os.environ.get("GITHUB_ACTIONS") == "true"

# Not only ASCII: an update must not change how text is read either.
SAVED = "The first line\nžluťoučký kůň, 日本語, 🦀\n"
UNSAVED = "Not saved in the old version: ěščřž\n"
SECOND = "opened by a second start\n"
KILLED = "Not saved when it was killed: Ω\n"
CRASHED = "Not saved when it crashed: ž\n"
# A crash later than this after a start is not one of the start.
CRASH_AFTER = 24


class Failed(Exception):
    pass


# For what may leave a program running: that must not hold the output of this
# script, for which GitHub waits.
APART = {"stdin": subprocess.DEVNULL, "stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}


# What a request to a program that starts or ends can come to.
NO_ANSWER = (OSError, http.client.HTTPException)


# What failed so far.
FAILURES: list[str] = []


def failed(what: str) -> None:
    FAILURES.append(what)
    # at once: this script can still run into its time limit
    print(f"::error::The real app: {what}" if ON_GITHUB else f"FAILED: {what}")


def check(good: bool, what: str) -> None:
    """Notes what is wrong and goes on, so that one run shows all of it. What
    the next steps cannot do without raises Failed, which ends the part."""
    if good:
        print(f"ok: {what}")
    else:
        failed(what)


def wait_for(what: str, seconds: float, look):
    """What `look` returns once it is something."""
    end = time.monotonic() + seconds
    while True:
        found = look()
        if found:
            return found
        if time.monotonic() > end:
            raise Failed(f"{what}: not after {seconds:.0f} seconds")
        time.sleep(0.25)


# ----- installing ------------------------------------------------------------


class Windows:
    kind = "Msi"

    def __init__(self, out: Path, tmp: Path):
        self.out = out
        self.folder = Path(os.environ["ProgramFiles"]) / "NotepadEX"
        self.exe = self.folder / "notepadex.exe"
        # The user's own: text is encrypted there, with a key in the Windows
        # Credential Manager, and that has to outlive an update too.
        self.settings = Path(os.environ["APPDATA"]) / "NotepadEX"
        self.env = {}
        if ON_GITHUB:
            self.close_no_programs()

    def close_no_programs(self) -> None:
        """While an update removes the old version, Windows Installer closes
        the programs that have its files open. On GitHub's machines that can
        be GitHub's own provjobd.exe, which looks into programs that start.
        Without it the machine is lost: nothing on it answers any more, and the
        job hangs until it is cancelled."""
        import winreg

        policies = r"Software\Policies\Microsoft\Windows\Installer"
        with winreg.CreateKey(winreg.HKEY_LOCAL_MACHINE, policies) as key:
            name = "DisableAutomaticApplicationShutdown"
            winreg.SetValueEx(key, name, 0, winreg.REG_DWORD, 1)

    def msiexec(self, option: str, package: Path, log: str) -> None:
        command = ["msiexec.exe", option, str(package), "/qn", "/norestart"]
        began = time.monotonic()
        done = subprocess.run([*command, "/l*v", str(self.out / log)], timeout=300, **APART)
        print(f"msiexec {option} {package.name} took {time.monotonic() - began:.0f} s")
        if done.returncode != 0:
            raise Failed(f"msiexec {option} {package.name}: {done.returncode}, see {log}")

    def menu(self, clear: bool = False) -> str | None:
        """What the installer's work in the background said: it sets up the
        context menu after the installation, with the installed files."""
        import winreg

        access = winreg.KEY_READ | winreg.KEY_WRITE
        try:
            with winreg.OpenKey(
                winreg.HKEY_CURRENT_USER, r"Software\NotepadEX", 0, access
            ) as key:
                if clear:
                    winreg.DeleteValue(key, "ContextMenu")
                    return None
                return winreg.QueryValueEx(key, "ContextMenu")[0]
        except FileNotFoundError:
            return None

    def install(self, package: Path) -> None:
        self.menu(clear=True)
        self.msiexec("/i", package, "real-app-install.log")
        self.settle()

    def before_update(self) -> None:
        self.menu(clear=True)

    def settle(self) -> None:
        end = time.monotonic() + 90
        while not self.menu() and time.monotonic() < end:
            time.sleep(0.5)

    def plant(self) -> None:
        """Files with the names of libraries that NotepadEX needs from its
        start. It would not start if Windows took them from its folder."""
        self.planted = [self.folder / n for n in ("VCRUNTIME140.dll", "dwmapi.dll", "dxgi.dll")]
        for file in self.planted:
            file.write_bytes(b"not a library")

    def unplant(self) -> None:
        for file in self.planted:
            file.unlink()

    def remove(self, package: Path) -> None:
        self.msiexec("/x", package, "real-app-remove.log")
        check(not self.exe.exists(), "NotepadEX was removed")

    def leftovers(self) -> list[Path]:
        return []


class Portable:
    """macOS and Linux: the program is copied to its place."""

    def __init__(self, out: Path, tmp: Path):
        self.tmp = tmp
        # A folder of its own. In the user's, macOS asks for a password
        # before a program with another signature gets the key of the text.
        self.settings = tmp / "settings"
        self.env = {"NOTEPADEX_CONFIG_DIR": str(self.settings)}

    def before_update(self) -> None:
        pass

    def settle(self) -> None:
        pass

    def leftovers(self) -> list[Path]:
        return [p for p in self.folder.parent.iterdir() if ".nex-" in p.name]


class Mac(Portable):
    kind = "MacApp"

    def __init__(self, out: Path, tmp: Path):
        super().__init__(out, tmp)
        self.folder = Path("/Applications/NotepadEX.app")
        self.exe = self.folder / "Contents/MacOS/notepadex"

    def install(self, package: Path) -> None:
        if package.suffix == ".zip":
            subprocess.run(["ditto", "-x", "-k", package, self.folder.parent], check=True)
            return
        disk = self.tmp / "disk"
        disk.mkdir()
        attach = ["hdiutil", "attach", package, "-nobrowse", "-readonly", "-mountpoint", disk]
        subprocess.run(attach, check=True, stdout=subprocess.DEVNULL)
        try:
            subprocess.run(["ditto", disk / "NotepadEX.app", self.folder], check=True)
        finally:
            subprocess.run(["hdiutil", "detach", "-force", disk], stdout=subprocess.DEVNULL)

    def remove(self, _: Path) -> None:
        shutil.rmtree(self.folder)


class Linux(Portable):
    kind = "LinuxTar"

    def __init__(self, out: Path, tmp: Path):
        super().__init__(out, tmp)
        self.folder = tmp / "program" / "notepadex"
        self.exe = self.folder

    def install(self, package: Path) -> None:
        self.folder.parent.mkdir()
        with tarfile.open(package) as tar:
            for entry in tar:
                if entry.name.endswith("target/release/notepadex"):
                    with tar.extractfile(entry) as src, self.exe.open("wb") as to:
                        shutil.copyfileobj(src, to)
        self.exe.chmod(0o755)

    def remove(self, _: Path) -> None:
        self.exe.unlink()


# ----- the running program ---------------------------------------------------


class App:
    def __init__(self, system, out: Path):
        self.system = system
        self.out = out
        self.key = secrets.token_hex(32)
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            self.port = s.getsockname()[1]
        self.process = None
        self.pid = None
        self.package = None

    def write_settings(self) -> None:
        """The MCP server on, with a key that is known here, and no looking
        for updates: GitHub's newest release is not the one to install."""
        settings = self.system.settings
        (settings / "keys").mkdir(parents=True)
        (settings / "keys" / "mcp-key").write_text(f"key {self.key}")
        (settings / "config.xml").write_text(
            f"""<NotepadPlus>
  <Preferences>
    <Page name="MCP Server">
      <Check id="IDC_CHECK_MCP_ENABLE" value="yes" />
      <Text id="IDC_MCP_PORT_EDIT" value="{self.port}" />
    </Page>
    <Page name="MISC.">
      <Select id="IDC_COMBO_AUTOUPDATE" value="0" />
    </Page>
  </Preferences>
</NotepadPlus>
"""
        )

    def launch(self, *files: Path, **more: str) -> subprocess.Popen:
        """Starts the program, on macOS as Finder does. `more`: variables."""
        args = [str(f) for f in files]
        variables = self.system.env | more
        with (self.out / "output.txt").open("ab") as output:
            if MAC:
                command = ["open", "-n", "-a", str(self.system.folder)]
                command += ["--stderr", str(self.out / "output.txt")]
                for name, value in variables.items():
                    command += ["--env", f"{name}={value}"]
                command += ["--args", *args]
            else:
                command = [str(self.system.exe), *args]
            env = os.environ | variables
            return subprocess.Popen(command, env=env, stdout=output, stderr=output)

    def start(self, *files: Path, **more: str) -> str:
        """Its version, once its window answers."""
        began = time.monotonic()
        self.process = self.launch(*files, **more)

        def answers():
            try:
                version = self.ask("initialize", {})["serverInfo"]["version"]
                self.documents()
                return version
            except (*NO_ANSWER, Failed) as e:
                self.last = e
            code = self.process.poll()
            # on macOS `open` ends at once
            return "ended" if code is not None and (code != 0 or not MAC) else None

        self.last = None
        try:
            version = wait_for("the window of NotepadEX answers", 120, answers)
        except Failed as e:
            raise Failed(f"{e} (the last answer: {self.last})") from None
        if version == "ended":
            raise Failed(f"NotepadEX ended while it started, with {self.process.poll()}")
        self.pid = self.process.pid
        if MAC:
            asked = ["lsof", "-nP", "-t", f"-iTCP:{self.port}", "-sTCP:LISTEN"]
            self.pid = int(subprocess.check_output(asked, text=True).split()[0])
        print(f"NotepadEX {version} started in {time.monotonic() - began:.1f} s")
        return version

    def ask(self, method: str, params: dict) -> dict:
        body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
        request = urllib.request.Request(
            f"http://127.0.0.1:{self.port}/mcp",
            body.encode(),
            {
                "Authorization": f"Bearer {self.key}",
                "Content-Type": "application/json",
                "Connection": "close",
            },
        )
        # not through a proxy of the computer
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with opener.open(request, timeout=30) as answer:
            answer = json.load(answer)
        if "error" in answer:
            raise Failed(f"{method} {params}: {answer['error']}")
        return answer["result"]

    def tool(self, name: str, **args) -> str:
        result = self.ask("tools/call", {"name": name, "arguments": args})
        text = result["content"][0]["text"]
        if result["isError"]:
            raise Failed(f"{name}: {text}")
        return text

    def documents(self) -> list[dict]:
        return json.loads(self.tool("list_documents"))["documents"]

    def texts(self) -> dict[str, tuple[str, bool]]:
        """The text of each document by its name, and whether it is unsaved."""
        found = {}
        for d in self.documents():
            try:
                text = self.tool("read_document", document=d["id"])
            except Failed:
                # it can close after the list was made
                if any(now["id"] == d["id"] for now in self.documents()):
                    raise
                continue
            found[d["name"]] = (text.replace("\r\n", "\n"), d["modified"])
        return found

    def running(self) -> bool:
        if not MAC:
            return self.process.poll() is None
        try:
            os.kill(self.pid, 0)
            return True
        except ProcessLookupError:
            return False

    def answers(self) -> bool:
        try:
            self.documents()
            return True
        except (*NO_ANSWER, Failed):
            return False

    def quit(self) -> None:
        """File > Exit."""
        try:
            self.tool("run_command", command="IDM_FILE_EXIT")
        except NO_ANSWER:
            pass  # it was faster than its answer
        wait_for("NotepadEX quits", 60, lambda: not self.running())

    def kill(self) -> None:
        if MAC:
            os.kill(self.pid, 9)
        else:
            self.process.kill()
        wait_for("NotepadEX is gone", 30, lambda: not self.running())


# ----- the test --------------------------------------------------------------


def update(app: App, package: Path, version: str) -> None:
    """Quits NotepadEX with the package downloaded, as the updater leaves it
    (crates/notepadex/src/update/desktop.rs): it then installs it by itself.
    That it was signed is checked before that, when it is downloaded."""
    updates = app.system.settings / "updates"
    updates.mkdir(exist_ok=True)
    # Windows Installer wants the name it has on the releases page
    file = updates / package.name
    shutil.copyfile(package, file)
    ready = {
        "version": version,
        "kind": app.system.kind,
        "file": str(file),
        "sha256": hashlib.sha256(package.read_bytes()).hexdigest(),
        "signed": True,
        "exe": str(app.system.exe),
        "automatic": False,
    }
    state = updates / "state.json"
    state.write_text(json.dumps({"ready": ready}))
    app.system.before_update()
    began = time.monotonic()
    app.quit()

    def done():
        try:
            now = json.loads(state.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None  # being written
        return now if now.get("ready") is None else None

    after = wait_for("the update is installed", 300, done)
    if (updates / "install.log").exists():
        shutil.copyfile(updates / "install.log", app.out / "real-app-update.log")
    check(after.get("error") is None, f"the updater reports no error ({after.get('error')})")
    print(f"updated in {time.monotonic() - began:.1f} s")
    app.system.settle()
    time.sleep(1)  # the helper ends


def started_well(app: App) -> None:
    """20 seconds after a start NotepadEX takes it for a good one. Killed
    before that, it would ask at the next start whether to start safely."""
    starting = app.system.settings / "starting"
    wait_for("the start counts as a good one", 60, lambda: not [*starting.glob("*.start")])


def try_it(app: App, args: argparse.Namespace, tmp: Path) -> None:
    system = app.system
    letter = tmp / "letter.txt"
    letter.write_bytes(SAVED.encode())

    first = args.old or args.new
    print(f"== {first.name} ==")
    system.install(first)
    app.write_settings()
    old = app.start(letter)
    check(app.texts().get("letter.txt") == (SAVED, False), "it opens a file")
    app.tool("insert_text", document=str(letter), text="A new line\n", line=2)
    app.tool("new_document", text=UNSAVED)
    unsaved = next(name for name, (text, _) in app.texts().items() if text == UNSAVED)

    if args.old:
        print("== it updates itself ==")
        update(app, args.new, args.version)
    else:
        print("== starting it again ==")
        app.quit()
        old = None
    new = app.start()
    check(new == args.version != old, f"NotepadEX {old} became {new}" if old else f"it is NotepadEX {new}")
    changed = SAVED.replace("line\n", "line\nA new line\n", 1)
    now = app.texts()
    check(now.get("letter.txt") == (changed, True), "the unsaved change is still there")
    check(now.get(unsaved) == (UNSAVED, True), "so is the document without a file")
    check(letter.read_bytes().decode() == SAVED, "and the file is as it was saved")

    print("== using it ==")
    second = tmp / "second file.txt"
    second.write_bytes(SECOND.encode())
    # a file opened in Explorer or Finder while NotepadEX runs
    other = app.launch(second)
    wait_for("another start hands its file over", 60, lambda: second.name in app.texts())
    wait_for("that other start ends", 30, lambda: other.poll() is not None)
    check("second file.txt" in app.tool("search", query="SECOND start"), "Find finds text in it")
    app.tool("activate_document", document=str(second))
    app.tool("select_range", document=str(second), start_line=1, end_line=1)
    app.tool("run_command", command="IDM_EDIT_UPPERCASE")
    check(app.texts()[second.name] == (SECOND.upper(), True), "a menu command changes the text")
    app.tool("run_command", command="IDM_EDIT_UNDO")
    check(app.texts()[second.name][0] == SECOND, "Undo takes it back")
    app.tool("save_document", document=str(letter))
    check(letter.read_bytes().decode() == changed, "Save writes the file")
    check(not app.texts()["letter.txt"][1], "it counts as saved")

    if WINDOWS:
        print("== closing without saving ==")
        ask_to_save(app, second)

    print("== killing it ==")
    started_well(app)
    wait_for("the files of the old version are gone", 90, lambda: not system.leftovers())
    app.tool("new_document", text=KILLED)
    app.tool("insert_text", document=str(letter), text="The last line\n", line=1)
    before = app.texts()
    time.sleep(3)  # unsaved text is stored a second after the last change
    app.kill()
    check(letter.read_bytes().decode() == changed, "the saved file is whole")
    if WINDOWS:
        system.plant()
    app.start()
    now = app.texts()
    check(now == before, f"every document is back ({', '.join(before)})")
    app.quit()
    if WINDOWS:
        system.unplant()
        print("ok: libraries planted beside it were not loaded")
    reports = [p.name for p in (system.settings / "crashes").glob("*")]
    check(not reports, f"there are no crash reports {reports}")
    crash(app, before)


def processes(app: App) -> set[int]:
    """The processes of the installed program."""
    if WINDOWS:
        script = f"(Get-Process notepadex -ErrorAction SilentlyContinue | ? Path -eq '{app.system.exe}').Id"
        command = ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", script]
    else:
        command = ["pgrep", "-f", f"^{re.escape(str(app.system.exe))}"]
    done = subprocess.run(command, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60)
    return {int(n) for n in done.stdout.split()}


def crash(app: App, before: dict) -> None:
    """A fault that ends the process: it is started again, once."""
    print("== crashing it ==")
    folder = app.system.settings / "crashes"
    wait_for("no NotepadEX is left", 30, lambda: not processes(app))
    app.start(NOTEPADEX_FAULT=f"access*@{CRASH_AFTER}")
    app.tool("new_document", text=CRASHED)
    before = app.texts()
    first = processes(app)
    check(len(first) >= 2, "another process waits for a crash")
    wait_for("it crashes", 60, lambda: not app.running())
    wait_for("it is started again by itself", 60, app.answers)
    now = app.texts()
    check(now == before, "with every document")
    reports = lambda: sorted(folder.glob("*.txt"))
    check(len(reports()) == 1, "there is a report")
    text = reports()[0].read_text(encoding="utf-8")
    print(text)
    check("Likely cause: an error in NotepadEX itself." in text, "it names the cause")
    wait_for("it crashes again", 60, lambda: len(reports()) == 2)
    time.sleep(10)
    check(not app.answers(), "it is not started a second time")
    left = processes(app)
    check(not left & first, "the processes of the first one are gone")
    # the message that asks
    for pid in left:
        with contextlib.suppress(OSError):
            os.kill(pid, 9 if not WINDOWS else signal.SIGTERM)
    wait_for("the message is gone", 30, lambda: not processes(app))

    print("== giving up as the C library does ==")
    app.start(NOTEPADEX_FAULT=f"abort@{CRASH_AFTER}")
    wait_for("it ends", 60, lambda: not app.running())
    wait_for("it is started again by itself", 60, app.answers)
    check(app.texts() == before, "with every document")
    newest = reports()[-1].read_text(encoding="utf-8")
    print(newest)
    check(len(reports()) == 3 and "Likely cause: " in newest, "there is a report")
    try:
        app.tool("run_command", command="IDM_FILE_EXIT")
    except NO_ANSWER:
        pass
    wait_for("it quits, and nothing starts it again", 60, lambda: not processes(app))
    check(len(reports()) == 3, "quitting is no crash")


class Box:
    """A box of Windows that the program shows. Keys are sent to the control
    with the focus: the box may not be in front of the other programs."""

    ENTER, ESCAPE, TAB, RIGHT = 0x0D, 0x1B, 0x09, 0x27

    def __init__(self, app: App, title: str):
        import ctypes
        from ctypes import wintypes

        self.user32 = ctypes.WinDLL("user32")
        self.wintypes = wintypes
        self.each = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
        self.user32.GetWindow.restype = wintypes.HWND
        self.user32.GetWindow.argtypes = [wintypes.HWND, wintypes.UINT]
        self.pid = app.process.pid
        self.window = wait_for(f'the box "{title}"', 30, lambda: self.find(title))
        self.owner = self.user32.GetWindow(self.window, 4)  # GW_OWNER
        # the buttons come a moment after the window
        wait_for("a button has the focus", 10, self.focus)

    def text(self, window) -> str:
        import ctypes

        text = ctypes.create_unicode_buffer(500)
        self.user32.GetWindowTextW(self.wintypes.HWND(window), text, 500)
        return text.value

    def kind(self, window) -> str:
        import ctypes

        name = ctypes.create_unicode_buffer(100)
        self.user32.GetClassNameW(self.wintypes.HWND(window), name, 100)
        return name.value

    def find(self, title: str):
        import ctypes

        found = []

        def look(window, _):
            pid = self.wintypes.DWORD()
            self.user32.GetWindowThreadProcessId(self.wintypes.HWND(window), ctypes.byref(pid))
            visible = self.user32.IsWindowVisible(self.wintypes.HWND(window))
            if pid.value == self.pid and visible and self.kind(window) == "#32770":
                if self.text(window) == title:
                    found.append(window)
            return True

        self.user32.EnumWindows(self.each(look), 0)
        return found[0] if found else None

    def buttons(self) -> list[str]:
        found = []

        def look(window, _):
            if self.kind(window) == "Button" and self.text(window):
                if self.user32.IsWindowVisible(self.wintypes.HWND(window)):
                    found.append(self.text(window))
            return True

        self.user32.EnumChildWindows(self.wintypes.HWND(self.window), self.each(look), 0)
        return found

    def focused(self):
        import ctypes

        w = self.wintypes

        class Info(ctypes.Structure):
            _fields_ = [("size", w.DWORD), ("flags", w.DWORD)]
            _fields_ += [(n, w.HWND) for n in ("active", "focus", "capture", "menu", "move", "caret")]
            _fields_ += [("rect", w.RECT)]

        info = Info(size=ctypes.sizeof(Info))
        thread = self.user32.GetWindowThreadProcessId(w.HWND(self.window), None)
        self.user32.GetGUIThreadInfo(thread, ctypes.byref(info))
        return info.focus

    def focus(self) -> str:
        """The text of the button with the focus."""
        window = self.focused()
        return self.text(window) if window and self.kind(window) == "Button" else ""

    def key(self, key: int) -> None:
        window = self.wintypes.HWND(self.focused() or self.window)
        self.user32.PostMessageW(window, 0x0100, key, 1)  # WM_KEYDOWN
        self.user32.PostMessageW(window, 0x0101, key, 0xC0000001 - (1 << 32))  # WM_KEYUP

    def moves_to(self, key: int, button: str) -> None:
        self.key(key)
        wait_for(f"the focus is on {button} (it is on {self.focus()})", 10, lambda: self.focus() == button)

    def gone(self) -> bool:
        return not self.user32.IsWindow(self.wintypes.HWND(self.window))

    def owner_takes_input(self) -> bool:
        return bool(self.user32.IsWindowEnabled(self.wintypes.HWND(self.owner)))


def ask_to_save(app: App, last: Path) -> None:
    """The question whether to save is a box of Windows. `last` is the last tab."""
    app.tool("new_document", text="one\n")
    first = next(d for d in app.documents() if d["active"])

    app.tool("close_document", document=first["id"])
    box = Box(app, "Save")
    check(box.buttons() == ["&Yes", "&No", "&Cancel"], f"a box asks whether to save: {box.buttons()}")
    check(box.focus() == "&Yes", f"Yes has the focus ({box.focus()})")
    check(box.owner and not box.owner_takes_input(), "the window waits for the box")
    photo(app.out / "save-box.png")
    box.moves_to(Box.TAB, "&No")
    box.moves_to(Box.RIGHT, "&Cancel")
    box.key(Box.ESCAPE)
    wait_for("Escape closes the box", 10, box.gone)
    wait_for("the window takes input again", 10, box.owner_takes_input)
    time.sleep(1)
    check(first["name"] in app.texts(), "and the document stays open")

    app.tool("close_document", document=first["id"])
    box = Box(app, "Save")
    box.moves_to(Box.TAB, "&No")
    box.key(Box.ENTER)
    wait_for("Tab and Enter close it without saving", 10, lambda: first["name"] not in app.texts())

    before = app.texts()
    app.tool("new_document", text="one\n")
    app.tool("new_document", text="two\n")
    app.tool("activate_document", document=str(last))
    app.tool("run_command", command="IDM_FILE_CLOSEALL_TORIGHT")
    box = Box(app, "Save")
    all_five = ["&Yes", "&No", "&Cancel", "Yes to &all", "N&o to all"]
    check(box.buttons() == all_five, f"several documents: {box.buttons()}")
    photo(app.out / "save-box-several.png")
    for button in all_five[1:]:
        box.moves_to(Box.TAB, button)
    box.key(Box.ENTER)
    wait_for("No to all closes them all", 10, lambda: app.texts() == before)
    check(box.gone(), "it asks once")


def graphics(app: App, tmp: Path) -> None:
    """Preferences > Graphics: what can be chosen is tested in a process of
    its own, and a start with a choice that nobody keeps goes back."""
    print("== choosing how it draws ==")
    ways = ["opengl", "directx", "software"] if WINDOWS else ["software"]
    works = {}
    for way in ways:
        command = [str(app.system.exe), "--test-graphics", way]
        env = os.environ | app.system.env
        if not WINDOWS:
            env["LIBGL_ALWAYS_SOFTWARE"] = "1"
        done = subprocess.run(
            command, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60
        )
        found = re.search(r"^notepadex-graphics (.*)$", done.stdout, re.MULTILINE)
        print(f"{way}: {found[1] if found else done}")
        answer = json.loads(found[1]) if found else {"why": "no answer", "renderer": ""}
        # without a card Windows calculates DirectX too: that is "software",
        # and NotepadEX takes it for nothing else
        calculated = "basic render" in answer["renderer"].lower()
        works[way] = not answer["why"] and calculated == (way == "software" and WINDOWS)
    # Windows and Mesa calculate it on the processor: that works everywhere
    check(works["software"], "it draws correctly without a graphics card")
    if WINDOWS:
        for way in [None, *(way for way in ways if works[way])]:
            part(app, f"no flash, {way or 'automatic'}", no_flash, app, tmp, way)

    stored = app.system.settings / "graphics.json"
    stored.write_text('{"choice": "software"}')
    app.start()
    now = json.loads(stored.read_text())
    check(now["choice"] == "software" and now["tests"]["software"]["ok"], "it starts with a choice that works")
    wait_for("nobody keeps it, and it ends", 90, lambda: not app.running())
    wait_for("it starts again by itself", 60, app.answers)
    now = json.loads(stored.read_text())
    check(now["choice"] is None, "it draws as before again")
    try:
        app.tool("run_command", command="IDM_FILE_EXIT")
    except NO_ANSWER:
        pass
    wait_for("it quits", 60, lambda: not processes(app))


DARK = """<NotepadPlus>
  <Preferences>
    <Page name="Dark Mode">
      <Text id="radio:IDC_RADIO_DARKMODE_LIGHTMODE" value="IDC_RADIO_DARKMODE_DARKMODE" />
    </Page>
  </Preferences>
</NotepadPlus>
"""


def no_flash(app: App, tmp: Path, way: str | None) -> None:
    """Windows, in dark mode: from the first moment the window can be seen,
    nothing in it is bright, whatever draws it (None: Automatic)."""
    import ctypes
    from ctypes import wintypes

    user32, gdi32 = ctypes.WinDLL("user32"), ctypes.WinDLL("gdi32")
    for f in (user32.GetDC, gdi32.CreateCompatibleDC, gdi32.CreateCompatibleBitmap, gdi32.SelectObject):
        f.restype = ctypes.c_void_p
    user32.GetDC.argtypes = [wintypes.HWND]
    gdi32.CreateCompatibleDC.argtypes = [ctypes.c_void_p]
    gdi32.CreateCompatibleBitmap.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int]
    gdi32.SelectObject.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
    gdi32.BitBlt.argtypes = [ctypes.c_void_p, *[ctypes.c_int] * 4, ctypes.c_void_p, *[ctypes.c_int] * 2, wintypes.DWORD]
    gdi32.GetPixel.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int]
    gdi32.GetPixel.restype = wintypes.DWORD
    each = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

    def window(pid: int):
        found = []

        def look(hwnd, _):
            owner = wintypes.DWORD()
            user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
            r = wintypes.RECT()
            user32.GetWindowRect(hwnd, ctypes.byref(r))
            if owner.value == pid and user32.IsWindowVisible(hwnd) and r.right - r.left > 400:
                found.append((hwnd, r))
            return True

        user32.EnumWindows(each(look), 0)
        return found[0] if found else None

    name = way or "automatic"
    settings = tmp / f"flash-{name}"
    settings.mkdir()
    (settings / "config.xml").write_text(DARK)
    if way:
        (settings / "graphics.json").write_text(json.dumps({"choice": way, "kept": [way]}))
    # something dark behind it: Windows may fade the window in
    behind = "import tkinter as t; r = t.Tk(); r.attributes('-fullscreen', 1); r.configure(bg='#101010'); r.mainloop()"
    dark = subprocess.Popen([sys.executable, "-c", behind], **APART)
    time.sleep(3)
    env = os.environ | {"NOTEPADEX_CONFIG_DIR": str(settings)}
    process = subprocess.Popen([str(app.system.exe), "-multiInst"], env=env, **APART)
    try:
        shown = wait_for("the window shows", 90, lambda: window(process.pid))
        screen = user32.GetDC(None)
        memory = gdi32.CreateCompatibleDC(screen)
        _, r = shown
        w, h = r.right - r.left, r.bottom - r.top
        gdi32.SelectObject(memory, gdi32.CreateCompatibleBitmap(screen, w, h))
        began, seen, looks = time.monotonic(), [], 0
        while (at := time.monotonic() - began) < 4:
            # SRCCOPY; between the title bar, the toolbar and the text's edges
            gdi32.BitBlt(memory, 0, 0, w, h, screen, r.left, r.top, 0x00CC0020)
            points = [(w * x // 10, h * y // 10) for x in (3, 5, 7) for y in (4, 6, 8)]
            colours = [gdi32.GetPixel(memory, x, y).to_bytes(4, "little")[:3] for x, y in points]
            brightest = max(colours, key=sum)
            looks += 1
            if not seen or seen[-1][1] != brightest:
                seen.append((round(at * 1000), brightest))
        print(f"{name}: {looks} looks, " + ", ".join(f"{ms} ms #{c.hex()}" for ms, c in seen))
        stored = settings / "graphics.json"
        if way:
            choice = json.loads(stored.read_text())["choice"]
            check(choice == way, f"it draws with {way}")
        check(all(sum(c) < 3 * 110 for _, c in seen), f"nothing bright flashes at the start ({name})")
    finally:
        process.kill()
        dark.kill()
    wait_for("no NotepadEX is left", 30, lambda: not processes(app))


PLUGIN_LIST = "https://raw.githubusercontent.com/notepad-plus-plus/nppPluginList/master/src/pl.x64.json"
# One in a process of its own, which follows the editor, and one inside.
PLUGINS = ("ComparePlus", "HexEditor")


def install_plugins(folder: Path) -> None:
    """What Plugins Admin does (crates/notepadex/src/npp/list.rs)."""

    def get(url: str) -> bytes:
        with urllib.request.urlopen(url, timeout=60) as answer:
            return answer.read()

    known = {p["folder-name"]: p for p in json.loads(get(PLUGIN_LIST))["npp-plugins"]}
    for name in PLUGINS:
        packed = get(known[name]["repository"])
        if hashlib.sha256(packed).hexdigest() != known[name]["id"].lower():
            raise Failed(f"the download of {name} is not the one of the list")
        file = folder / f"{name}.zip"
        folder.mkdir(parents=True, exist_ok=True)
        file.write_bytes(packed)
        with zipfile.ZipFile(file) as z:
            z.extractall(folder / name)
        file.unlink()
        print(f"{name} {known[name]['version']}")


def largest_screen() -> None:
    """GitHub's machines begin with 1024 x 768. Plugins take longer to paint
    a large window, and are then still at it when it moves on."""
    import ctypes
    from ctypes import wintypes as w

    class Mode(ctypes.Structure):
        _fields_ = [("device", w.WCHAR * 32), ("version", w.WORD), ("driver", w.WORD), ("size", w.WORD)]
        _fields_ += [("extra", w.WORD), ("fields", w.DWORD), ("position", ctypes.c_byte * 16)]
        _fields_ += [(n, ctypes.c_short) for n in ("color", "duplex", "y", "tt", "collate")]
        _fields_ += [("form", w.WCHAR * 32), ("log", w.WORD)]
        _fields_ += [(n, w.DWORD) for n in ("bits", "width", "height", "flags", "frequency")]
        _fields_ += [("rest", w.DWORD * 8)]

    user32 = ctypes.WinDLL("user32")
    modes, n = [], 0
    while True:
        mode = Mode(size=ctypes.sizeof(Mode))
        if not user32.EnumDisplaySettingsW(None, n, ctypes.byref(mode)):
            break
        modes.append(mode)
        n += 1
    best = max(modes, key=lambda m: (m.width * m.height, m.bits), default=None)
    if best:
        done = user32.ChangeDisplaySettingsW(ctypes.byref(best), 0)
        print(f"the screen: {best.width} x {best.height} ({done})")


@contextlib.contextmanager
def slow_plugins():
    """The processes of plugins rest most of the time. GitHub's machines draw
    a frame slowly, and plugins are done painting before the next one: on a
    computer with a graphics card and a large screen they are often still at
    it when their windows are moved."""
    import ctypes
    from ctypes import wintypes

    script = (
        "Get-CimInstance Win32_Process -Filter \"Name='notepadex.exe'\" | "
        "? CommandLine -like '*--notepad++-plugin*' | % ProcessId"
    )
    command = ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", script]
    done = subprocess.run(command, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60)
    pids = [int(n) for n in done.stdout.split()]
    check(bool(pids), f"plugins have processes of their own: {pids} {done.stderr}")
    kernel32, ntdll = ctypes.WinDLL("kernel32"), ctypes.WinDLL("ntdll")
    kernel32.OpenProcess.restype = wintypes.HANDLE
    # PROCESS_SUSPEND_RESUME
    processes = [wintypes.HANDLE(kernel32.OpenProcess(0x0800, False, pid)) for pid in pids]
    stop = threading.Event()

    def rest() -> None:
        while not stop.is_set():
            for p in processes:
                ntdll.NtSuspendProcess(p)
            time.sleep(0.12)
            for p in processes:
                ntdll.NtResumeProcess(p)
            time.sleep(0.004)

    thread = threading.Thread(target=rest, daemon=True)
    thread.start()
    try:
        yield
    finally:
        stop.set()
        thread.join()
        for p in processes:
            kernel32.CloseHandle(p)


class Mouse:
    """The mouse on the window of the program, as a hand moves it."""

    # crates/notepadex/src/chrome.rs
    BAR, BUTTON = 36, 46

    def __init__(self, pid: int):
        import ctypes
        from ctypes import wintypes

        self.user32 = ctypes.WinDLL("user32")
        self.user32.SetProcessDPIAware()
        self.byref, self.wintypes = ctypes.byref, wintypes
        self.each = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
        self.window = wintypes.HWND(wait_for("the window shows", 30, lambda: self.find(pid)))
        self.user32.SetForegroundWindow(self.window)
        self.scale = self.user32.GetDpiForWindow(self.window) / 96

    def find(self, pid: int):
        """The largest window of the process."""
        found = []

        def look(window, _):
            owner, r = self.wintypes.DWORD(), self.wintypes.RECT()
            window_ = self.wintypes.HWND(window)
            self.user32.GetWindowThreadProcessId(window_, self.byref(owner))
            self.user32.GetWindowRect(window_, self.byref(r))
            if owner.value == pid and self.user32.IsWindowVisible(window_):
                found.append(((r.right - r.left) * (r.bottom - r.top), window))
            return True

        self.user32.EnumWindows(self.each(look), 0)
        return max(found)[1] if found and max(found)[0] > 400 * 300 else None

    def place(self) -> tuple[int, int, int, int]:
        r = self.wintypes.RECT()
        self.user32.GetWindowRect(self.window, self.byref(r))
        return r.left, r.top, r.right, r.bottom

    def maximized(self) -> bool:
        return bool(self.user32.IsZoomed(self.window))

    def bar(self, x: float) -> tuple[int, int]:
        """A point of the title bar, `x` from its left or right (negative)."""
        client, corner = self.wintypes.RECT(), self.wintypes.POINT()
        self.user32.GetClientRect(self.window, self.byref(client))
        self.user32.ClientToScreen(self.window, self.byref(corner))
        x = round(x * self.scale)
        return corner.x + x + (client.right if x < 0 else 0), corner.y + round(self.BAR / 2 * self.scale)

    def to(self, x: float, y: float) -> None:
        self.user32.SetCursorPos(round(x), round(y))
        # programs hear of it as of a real one
        self.user32.mouse_event(0x0001, 0, 0, 0, 0)
        time.sleep(0.008)

    def press(self, down: bool) -> None:
        self.user32.mouse_event(0x0002 if down else 0x0004, 0, 0, 0, 0)
        time.sleep(0.15)

    def toggle(self) -> None:
        """The button in the title bar that maximizes and restores."""
        before = self.maximized()
        self.to(*self.bar(-1.5 * self.BUTTON))
        time.sleep(0.3)
        self.press(True)
        self.press(False)
        wait_for("the button maximizes or restores the window", 10, lambda: self.maximized() != before)
        time.sleep(0.7)

    MOVE, SIZE = 0xF012, 0xF008  # SC_MOVE by the title bar, SC_SIZE by the lower right corner

    def drag(self, start: tuple[int, int], how: int, by: list[tuple[int, int]]) -> None:
        """Presses at `start`, drags by each of these steps, and lets go.
        Windows is told to begin (`how`), as NotepadEX does when it sees a
        drag: it does not see each one that a program makes up."""
        x, y = start
        places = [self.place()]
        self.to(x, y)
        time.sleep(0.5)
        self.press(True)
        try:
            self.user32.PostMessageW(self.window, 0x0112, how, 0)  # WM_SYSCOMMAND
            time.sleep(0.5)
            for dx, dy in by:
                for _ in range(20):
                    x, y = x + dx / 20, y + dy / 20
                    self.to(x, y)
                    places.append(self.place())
        finally:
            self.press(False)
        time.sleep(0.7)
        if len(set(places)) < 5:
            raise Failed(f"the window does not follow the mouse: {set(places)} ({self.focus()})")

    def focus(self) -> str:
        """The text of the button with the focus."""
        window = self.focused()
        return self.text(window) if window and self.kind(window) == "Button" else ""

    def key(self, key: int) -> None:
        window = self.wintypes.HWND(self.focused() or self.window)
        self.user32.PostMessageW(window, 0x0100, key, 1)  # WM_KEYDOWN
        self.user32.PostMessageW(window, 0x0101, key, 0xC0000001 - (1 << 32))  # WM_KEYUP

    def moves_to(self, key: int, button: str) -> None:
        self.key(key)
        wait_for(f"the focus is on {button} (it is on {self.focus()})", 10, lambda: self.focus() == button)

    def gone(self) -> bool:
        return not self.user32.IsWindow(self.wintypes.HWND(self.window))

    def owner_takes_input(self) -> bool:
        return bool(self.user32.IsWindowEnabled(self.wintypes.HWND(self.owner)))


def ask_to_save(app: App, last: Path) -> None:
    """The question whether to save is a box of Windows. `last` is the last tab."""
    app.tool("new_document", text="one\n")
    first = next(d for d in app.documents() if d["active"])

    app.tool("close_document", document=first["id"])
    box = Box(app, "Save")
    check(box.buttons() == ["&Yes", "&No", "&Cancel"], f"a box asks whether to save: {box.buttons()}")
    check(box.focus() == "&Yes", f"Yes has the focus ({box.focus()})")
    check(box.owner and not box.owner_takes_input(), "the window waits for the box")
    photo(app.out / "save-box.png")
    box.moves_to(Box.TAB, "&No")
    box.moves_to(Box.RIGHT, "&Cancel")
    box.key(Box.ESCAPE)
    wait_for("Escape closes the box", 10, box.gone)
    wait_for("the window takes input again", 10, box.owner_takes_input)
    time.sleep(1)
    check(first["name"] in app.texts(), "and the document stays open")

    app.tool("close_document", document=first["id"])
    box = Box(app, "Save")
    box.moves_to(Box.TAB, "&No")
    box.key(Box.ENTER)
    wait_for("Tab and Enter close it without saving", 10, lambda: first["name"] not in app.texts())

    before = app.texts()
    app.tool("new_document", text="one\n")
    app.tool("new_document", text="two\n")
    app.tool("activate_document", document=str(last))
    app.tool("run_command", command="IDM_FILE_CLOSEALL_TORIGHT")
    box = Box(app, "Save")
    all_five = ["&Yes", "&No", "&Cancel", "Yes to &all", "N&o to all"]
    check(box.buttons() == all_five, f"several documents: {box.buttons()}")
    photo(app.out / "save-box-several.png")
    for button in all_five[1:]:
        box.moves_to(Box.TAB, button)
    box.key(Box.ENTER)
    wait_for("No to all closes them all", 10, lambda: app.texts() == before)
    check(box.gone(), "it asks once")


def graphics(app: App, tmp: Path) -> None:
    """Preferences > Graphics: what can be chosen is tested in a process of
    its own, and a start with a choice that nobody keeps goes back."""
    print("== choosing how it draws ==")
    ways = ["opengl", "directx", "software"] if WINDOWS else ["software"]
    works = {}
    for way in ways:
        command = [str(app.system.exe), "--test-graphics", way]
        env = os.environ | app.system.env
        if not WINDOWS:
            env["LIBGL_ALWAYS_SOFTWARE"] = "1"
        done = subprocess.run(
            command, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60
        )
        found = re.search(r"^notepadex-graphics (.*)$", done.stdout, re.MULTILINE)
        print(f"{way}: {found[1] if found else done}")
        answer = json.loads(found[1]) if found else {"why": "no answer", "renderer": ""}
        # without a card Windows calculates DirectX too: that is "software",
        # and NotepadEX takes it for nothing else
        calculated = "basic render" in answer["renderer"].lower()
        works[way] = not answer["why"] and calculated == (way == "software" and WINDOWS)
    # Windows and Mesa calculate it on the processor: that works everywhere
    check(works["software"], "it draws correctly without a graphics card")
    if WINDOWS:
        for way in [None, *(way for way in ways if works[way])]:
            part(app, f"no flash, {way or 'automatic'}", no_flash, app, tmp, way)

    stored = app.system.settings / "graphics.json"
    stored.write_text('{"choice": "software"}')
    app.start()
    now = json.loads(stored.read_text())
    check(now["choice"] == "software" and now["tests"]["software"]["ok"], "it starts with a choice that works")
    wait_for("nobody keeps it, and it ends", 90, lambda: not app.running())
    wait_for("it starts again by itself", 60, app.answers)
    now = json.loads(stored.read_text())
    check(now["choice"] is None, "it draws as before again")
    try:
        app.tool("run_command", command="IDM_FILE_EXIT")
    except NO_ANSWER:
        pass
    wait_for("it quits", 60, lambda: not processes(app))


DARK = """<NotepadPlus>
  <Preferences>
    <Page name="Dark Mode">
      <Text id="radio:IDC_RADIO_DARKMODE_LIGHTMODE" value="IDC_RADIO_DARKMODE_DARKMODE" />
    </Page>
  </Preferences>
</NotepadPlus>
"""


def no_flash(app: App, tmp: Path, way: str | None) -> None:
    """Windows, in dark mode: from the first moment the window can be seen,
    nothing in it is bright, whatever draws it (None: Automatic)."""
    import ctypes
    from ctypes import wintypes

    user32, gdi32 = ctypes.WinDLL("user32"), ctypes.WinDLL("gdi32")
    for f in (user32.GetDC, gdi32.CreateCompatibleDC, gdi32.CreateCompatibleBitmap, gdi32.SelectObject):
        f.restype = ctypes.c_void_p
    user32.GetDC.argtypes = [wintypes.HWND]
    gdi32.CreateCompatibleDC.argtypes = [ctypes.c_void_p]
    gdi32.CreateCompatibleBitmap.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int]
    gdi32.SelectObject.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
    gdi32.BitBlt.argtypes = [ctypes.c_void_p, *[ctypes.c_int] * 4, ctypes.c_void_p, *[ctypes.c_int] * 2, wintypes.DWORD]
    gdi32.GetPixel.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int]
    gdi32.GetPixel.restype = wintypes.DWORD
    each = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

    def window(pid: int):
        found = []

        def look(hwnd, _):
            owner = wintypes.DWORD()
            user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
            r = wintypes.RECT()
            user32.GetWindowRect(hwnd, ctypes.byref(r))
            if owner.value == pid and user32.IsWindowVisible(hwnd) and r.right - r.left > 400:
                found.append((hwnd, r))
            return True

        user32.EnumWindows(each(look), 0)
        return found[0] if found else None

    name = way or "automatic"
    settings = tmp / f"flash-{name}"
    settings.mkdir()
    (settings / "config.xml").write_text(DARK)
    if way:
        (settings / "graphics.json").write_text(json.dumps({"choice": way, "kept": [way]}))
    # something dark behind it: Windows may fade the window in
    behind = "import tkinter as t; r = t.Tk(); r.attributes('-fullscreen', 1); r.configure(bg='#101010'); r.mainloop()"
    dark = subprocess.Popen([sys.executable, "-c", behind], **APART)
    time.sleep(3)
    env = os.environ | {"NOTEPADEX_CONFIG_DIR": str(settings)}
    process = subprocess.Popen([str(app.system.exe), "-multiInst"], env=env, **APART)
    try:
        shown = wait_for("the window shows", 90, lambda: window(process.pid))
        screen = user32.GetDC(None)
        memory = gdi32.CreateCompatibleDC(screen)
        _, r = shown
        w, h = r.right - r.left, r.bottom - r.top
        gdi32.SelectObject(memory, gdi32.CreateCompatibleBitmap(screen, w, h))
        began, seen, looks = time.monotonic(), [], 0
        while (at := time.monotonic() - began) < 4:
            # SRCCOPY; between the title bar, the toolbar and the text's edges
            gdi32.BitBlt(memory, 0, 0, w, h, screen, r.left, r.top, 0x00CC0020)
            points = [(w * x // 10, h * y // 10) for x in (3, 5, 7) for y in (4, 6, 8)]
            colours = [gdi32.GetPixel(memory, x, y).to_bytes(4, "little")[:3] for x, y in points]
            brightest = max(colours, key=sum)
            looks += 1
            if not seen or seen[-1][1] != brightest:
                seen.append((round(at * 1000), brightest))
        print(f"{name}: {looks} looks, " + ", ".join(f"{ms} ms #{c.hex()}" for ms, c in seen))
        stored = settings / "graphics.json"
        if way:
            choice = json.loads(stored.read_text())["choice"]
            check(choice == way, f"it draws with {way}")
        check(all(sum(c) < 3 * 110 for _, c in seen), f"nothing bright flashes at the start ({name})")
    finally:
        process.kill()
        dark.kill()
    wait_for("no NotepadEX is left", 30, lambda: not processes(app))


PLUGIN_LIST = "https://raw.githubusercontent.com/notepad-plus-plus/nppPluginList/master/src/pl.x64.json"
# One in a process of its own, which follows the editor, and one inside.
PLUGINS = ("ComparePlus", "HexEditor")


def install_plugins(folder: Path) -> None:
    """What Plugins Admin does (crates/notepadex/src/npp/list.rs)."""

    def get(url: str) -> bytes:
        with urllib.request.urlopen(url, timeout=60) as answer:
            return answer.read()

    known = {p["folder-name"]: p for p in json.loads(get(PLUGIN_LIST))["npp-plugins"]}
    for name in PLUGINS:
        packed = get(known[name]["repository"])
        if hashlib.sha256(packed).hexdigest() != known[name]["id"].lower():
            raise Failed(f"the download of {name} is not the one of the list")
        file = folder / f"{name}.zip"
        folder.mkdir(parents=True, exist_ok=True)
        file.write_bytes(packed)
        with zipfile.ZipFile(file) as z:
            z.extractall(folder / name)
        file.unlink()
        print(f"{name} {known[name]['version']}")


def largest_screen() -> None:
    """GitHub's machines begin with 1024 x 768. Plugins take longer to paint
    a large window, and are then still at it when it moves on."""
    import ctypes
    from ctypes import wintypes as w

    class Mode(ctypes.Structure):
        _fields_ = [("device", w.WCHAR * 32), ("version", w.WORD), ("driver", w.WORD), ("size", w.WORD)]
        _fields_ += [("extra", w.WORD), ("fields", w.DWORD), ("position", ctypes.c_byte * 16)]
        _fields_ += [(n, ctypes.c_short) for n in ("color", "duplex", "y", "tt", "collate")]
        _fields_ += [("form", w.WCHAR * 32), ("log", w.WORD)]
        _fields_ += [(n, w.DWORD) for n in ("bits", "width", "height", "flags", "frequency")]
        _fields_ += [("rest", w.DWORD * 8)]

    user32 = ctypes.WinDLL("user32")
    modes, n = [], 0
    while True:
        mode = Mode(size=ctypes.sizeof(Mode))
        if not user32.EnumDisplaySettingsW(None, n, ctypes.byref(mode)):
            break
        modes.append(mode)
        n += 1
    best = max(modes, key=lambda m: (m.width * m.height, m.bits), default=None)
    if best:
        done = user32.ChangeDisplaySettingsW(ctypes.byref(best), 0)
        print(f"the screen: {best.width} x {best.height} ({done})")


@contextlib.contextmanager
def slow_plugins():
    """The processes of plugins rest most of the time. GitHub's machines draw
    a frame slowly, and plugins are done painting before the next one: on a
    computer with a graphics card and a large screen they are often still at
    it when their windows are moved."""
    import ctypes
    from ctypes import wintypes

    script = (
        "Get-CimInstance Win32_Process -Filter \"Name='notepadex.exe'\" | "
        "? CommandLine -like '*--notepad++-plugin*' | % ProcessId"
    )
    command = ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", script]
    done = subprocess.run(command, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60)
    pids = [int(n) for n in done.stdout.split()]
    check(bool(pids), f"plugins have processes of their own: {pids} {done.stderr}")
    kernel32, ntdll = ctypes.WinDLL("kernel32"), ctypes.WinDLL("ntdll")
    kernel32.OpenProcess.restype = wintypes.HANDLE
    # PROCESS_SUSPEND_RESUME
    processes = [wintypes.HANDLE(kernel32.OpenProcess(0x0800, False, pid)) for pid in pids]
    stop = threading.Event()

    def rest() -> None:
        while not stop.is_set():
            for p in processes:
                ntdll.NtSuspendProcess(p)
            time.sleep(0.12)
            for p in processes:
                ntdll.NtResumeProcess(p)
            time.sleep(0.004)

    thread = threading.Thread(target=rest, daemon=True)
    thread.start()
    try:
        yield
    finally:
        stop.set()
        thread.join()
        for p in processes:
            kernel32.CloseHandle(p)


class Mouse:
    """The mouse on the window of the program, as a hand moves it."""

    # crates/notepadex/src/chrome.rs
    BAR, BUTTON = 36, 46

    def __init__(self, pid: int):
        import ctypes
        from ctypes import wintypes

        self.user32 = ctypes.WinDLL("user32")
        self.user32.SetProcessDPIAware()
        self.byref, self.wintypes = ctypes.byref, wintypes
        self.each = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
        self.window = wintypes.HWND(wait_for("the window shows", 30, lambda: self.find(pid)))
        self.user32.SetForegroundWindow(self.window)
        self.scale = self.user32.GetDpiForWindow(self.window) / 96

    def find(self, pid: int):
        """The largest window of the process."""
        found = []

        def look(window, _):
            owner, r = self.wintypes.DWORD(), self.wintypes.RECT()
            window_ = self.wintypes.HWND(window)
            self.user32.GetWindowThreadProcessId(window_, self.byref(owner))
            self.user32.GetWindowRect(window_, self.byref(r))
            if owner.value == pid and self.user32.IsWindowVisible(window_):
                found.append(((r.right - r.left) * (r.bottom - r.top), window))
            return True

        self.user32.EnumWindows(self.each(look), 0)
        return max(found)[1] if found and max(found)[0] > 400 * 300 else None

    def place(self) -> tuple[int, int, int, int]:
        r = self.wintypes.RECT()
        self.user32.GetWindowRect(self.window, self.byref(r))
        return r.left, r.top, r.right, r.bottom

    def maximized(self) -> bool:
        return bool(self.user32.IsZoomed(self.window))

    def bar(self, x: float) -> tuple[int, int]:
        """A point of the title bar, `x` from its left or right (negative)."""
        client, corner = self.wintypes.RECT(), self.wintypes.POINT()
        self.user32.GetClientRect(self.window, self.byref(client))
        self.user32.ClientToScreen(self.window, self.byref(corner))
        x = round(x * self.scale)
        return corner.x + x + (client.right if x < 0 else 0), corner.y + round(self.BAR / 2 * self.scale)

    def to(self, x: float, y: float) -> None:
        self.user32.SetCursorPos(round(x), round(y))
        # programs hear of it as of a real one
        self.user32.mouse_event(0x0001, 0, 0, 0, 0)
        time.sleep(0.008)

    def press(self, down: bool) -> None:
        self.user32.mouse_event(0x0002 if down else 0x0004, 0, 0, 0, 0)
        time.sleep(0.15)

    def toggle(self) -> None:
        """The button in the title bar that maximizes and restores."""
        before = self.maximized()
        self.to(*self.bar(-1.5 * self.BUTTON))
        time.sleep(0.3)
        self.press(True)
        self.press(False)
        wait_for("the button maximizes or restores the window", 10, lambda: self.maximized() != before)
        time.sleep(0.7)

    def drag(self, start: tuple[int, int], by: list[tuple[int, int]]) -> None:
        """Drags from `start` by each of these steps, and lets go."""
        for _ in range(4):
            # NotepadEX leaves a drag alone while another window has the focus
            x, y = self.take(start)
            if x is not None:
                break
            print(f"the window does not follow the mouse, once more ({self.focus()})")
            self.click_text()
        else:
            raise Failed("the window does not follow the mouse")
        try:
            for dx, dy in by:
                for _ in range(20):
                    x, y = x + dx / 20, y + dy / 20
                    self.to(x, y)
        finally:
            self.press(False)
        time.sleep(0.7)

    def take(self, start: tuple[int, int]):
        """Presses the button and pulls until the window follows; where the
        mouse is then. Otherwise lets go."""
        x, y = start
        before = self.place()
        self.to(x, y)
        time.sleep(0.5)
        self.press(True)
        end = time.monotonic() + 2
        # a maximized window comes loose only after a while
        while time.monotonic() < end:
            if x < start[0] + 90:
                x, y = x + 3, y + 3
            self.to(x, y)
            if self.place() != before:
                return x, y
        self.press(False)
        time.sleep(1)
        return None, None

    def focus(self) -> str:
        """Which windows have the keyboard and are in front."""
        import ctypes

        w = self.wintypes

        class Info(ctypes.Structure):
            _fields_ = [("size", w.DWORD), ("flags", w.DWORD)]
            _fields_ += [(n, w.HWND) for n in ("active", "focus", "capture", "menu", "move", "caret")]
            _fields_ += [("rect", w.RECT)]

        def kind(window) -> str:
            name = ctypes.create_unicode_buffer(100)
            self.user32.GetClassNameW(w.HWND(window), name, 100)
            own = " (the main window)" if window == self.window.value else ""
            return f"{name.value or 'none'}{own}"

        info = Info(size=ctypes.sizeof(Info))
        thread = self.user32.GetWindowThreadProcessId(self.window, None)
        self.user32.GetGUIThreadInfo(thread, ctypes.byref(info))
        self.user32.GetForegroundWindow.restype = w.HWND
        front = self.user32.GetForegroundWindow()
        return f"focus: {kind(info.focus)}, active: {kind(info.active)}, in front: {kind(front)}"

    def click_text(self) -> None:
        """Into the text: that gives the window the focus."""
        left, top, right, bottom = self.place()
        self.to((left + right) / 2, (top + bottom) / 2)
        time.sleep(0.3)
        self.press(True)
        self.press(False)
        time.sleep(0.7)

    def move(self, by: list[tuple[int, int]]) -> None:
        """Drags the title bar."""
        self.drag(self.bar(70), self.MOVE, by)

    def resize(self, by: list[tuple[int, int]]) -> None:
        """Drags the lower right corner."""
        _, _, right, bottom = self.place()
        self.drag((right - 5, bottom - 5), self.SIZE, by)


def move_with_plugins(app: App, tmp: Path) -> None:
    """Plugins follow the editor when the window gets another size or place."""
    print("== moving the window with plugins ==")
    plugins = app.system.settings / "plugins"
    log = tmp / "plugins.txt"
    folder = app.system.settings / "crashes"
    # Not those of a window that did not respond for a second: these machines
    # are slow. One that hangs for good does not answer.
    reports = lambda: {p.name for p in folder.glob("*.txt") if "-freeze" not in p.name}
    before = reports()
    largest_screen()
    # all of the window fits on the screen, from its next start on
    app.system.install(app.package)
    app.write_settings()
    app.start()
    mouse = Mouse(app.process.pid)
    mouse.user32.SetWindowPos(mouse.window, None, 40, 40, 800, 560, 0x0014)
    time.sleep(1)
    app.quit()
    install_plugins(plugins)
    file = tmp / "moved.txt"
    file.write_text("a line\n" * 200)
    # (a step that is no entry of a plugin: only its log is wanted)
    app.start(file, NOTEPADEX_PLUGIN_RUN="none>none", NOTEPADEX_PLUGIN_LOG=str(log))
    wait_for("the plugins are listed", 60, lambda: log.exists() and log.read_text(encoding="utf-8"))
    listed = log.read_text(encoding="utf-8")
    print("\n".join(line for line in listed.splitlines() if line.startswith(("plugin ", "failed "))))
    for name in PLUGINS:
        check(f"({name}.dll)" in listed, f"{name} runs")
    started_well(app)

    def well(what: str) -> None:
        time.sleep(1)
        new = reports() - before
        if new or not app.running() or not app.answers():
            for name in sorted(new):
                print((folder / name).read_text(encoding="utf-8", errors="replace"))
            raise Failed(f"{what}: NotepadEX crashed or hangs {sorted(new)}")
        print(f"ok: {what}")

    mouse = Mouse(app.process.pid)
    print(f"the window is at {mouse.place()}, {mouse.focus()}")
    mouse.click_text()
    well("it runs before the window is touched")
    mouse.toggle()
    well("maximized with its button")
    mouse.toggle()
    well("restored with its button")
    mouse.toggle()
    mouse.move([(60, 120), (150, 60), (-120, -40), (80, 60)])
    check(not mouse.maximized(), "dragging the title bar restores the window")
    well("maximized, then dragged around")
    at = mouse.place()
    mouse.move([(80, 50), (-140, -60), (100, 40)])
    check(mouse.place() != at, f"the window moved from {at} to {mouse.place()}")
    well("moved around")
    photo(app.out / "plugins, moved.png")
    with slow_plugins():
        for n in range(3):
            mouse.toggle()
            around = [(300, 160), (-260, 100), (200, -180), (-180, -60)]
            mouse.move([(100, 100), *around * 4])
            well(f"maximized and dragged with slow plugins, {n + 1}")
            mouse.toggle()
            mouse.toggle()
            well(f"maximized and restored with slow plugins, {n + 1}")
        mouse.resize([(100, 60), (-160, -120), (120, 90), (-100, -60)])
        well("resized at its corner with slow plugins")
    app.quit()
    check(reports() == before, "there are no new crash reports")
    for stall in sorted(folder.glob("*-freeze*.txt")):
        print(f"{stall.name}:\n{stall.read_text(encoding='utf-8', errors='replace')}")
    shutil.rmtree(plugins, ignore_errors=True)


def picture(app: App, tmp: Path) -> None:
    """What the program draws, as it says itself (Windows and macOS keep other
    programs from looking). A window of one colour makes a tiny picture."""
    file = app.out / "notepadex.png"
    shown = tmp / "shown.rs"
    shown.write_text('fn main() {\n    println!("Hello");\n}\n' * 10)
    env = {"NOTEPADEX_CONFIG_DIR": str(tmp / "picture"), "NOTEPADEX_SCREENSHOT": str(file)}
    command = [str(app.system.exe), "-multiInst", str(shown)]
    subprocess.run(command, env=os.environ | env, timeout=120, check=True, **APART)
    size = file.stat().st_size if file.exists() else 0
    check(size > 20_000, f"it draws its window ({size // 1000} KB)")


def photo(screen: Path) -> None:
    """A picture of the screen."""
    if WINDOWS:
        script = (
            "Add-Type -AssemblyName System.Drawing, System.Windows.Forms;"
            "$s = [System.Windows.Forms.SystemInformation]::VirtualScreen;"
            "$b = New-Object System.Drawing.Bitmap $s.Width, $s.Height;"
            "[System.Drawing.Graphics]::FromImage($b).CopyFromScreen($s.Location, [System.Drawing.Point]::Empty, $s.Size);"
            f"$b.Save('{screen}')"
        )
        command = ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", script]
    elif MAC:
        command = ["screencapture", "-x", str(screen)]
    else:
        command = ["true"]
    subprocess.run(command, timeout=60, **APART)


def keep_traces(app: App, part: str = "end") -> None:
    """What helps to find out why it failed."""
    try:
        photo(app.out / f"screen, {part}.png")
        if app.process and (MAC or app.running()):
            print("processes were left running; ending them")
            app.kill()
    except (OSError, Failed, subprocess.SubprocessError, TypeError) as e:
        print(e)
    # without the package, which is large
    skip = shutil.ignore_patterns("*.msi", "*.zip", "*.gz", "*.exe", "lock", "*.lock", "mcp-key")
    try:
        shutil.copytree(app.system.settings, app.out / "settings", ignore=skip, dirs_exist_ok=True)
    except (OSError, shutil.Error) as e:
        print(f"not all settings could be kept: {e}")


def part(app: App, name: str, does, *args) -> bool:
    """One part of the test. When it cannot go on, that is noted, and nothing
    it started stays for the next part."""
    try:
        does(*args)
        return True
    except Exception as e:
        if not isinstance(e, Failed):
            traceback.print_exc(file=sys.stdout)
        failed(f"{name}: {e or type(e).__name__}")
        keep_traces(app, name)
        with contextlib.suppress(OSError, subprocess.SubprocessError):
            for pid in processes(app):
                with contextlib.suppress(OSError):
                    os.kill(pid, 9 if not WINDOWS else signal.SIGTERM)
        return False


def give_up_after(seconds: float, app: App) -> None:
    """Ends this script when it takes that long, with what it was doing:
    GitHub ends a step without its traces, and has kept no log of one that
    hung on Windows."""

    def end() -> None:
        faulthandler.dump_traceback(file=sys.stdout, all_threads=True)
        what = f"The real app: not done after {seconds:.0f} seconds"
        print(f"::error::{what}" if ON_GITHUB else f"FAILED: {what}")
        # (that can hang too)
        traces = threading.Thread(target=keep_traces, args=(app,), daemon=True)
        traces.start()
        traces.join(60)
        sys.stdout.flush()
        os._exit(1)

    timer = threading.Timer(seconds, end)
    timer.daemon = True
    timer.start()


def main() -> None:
    parser = argparse.ArgumentParser(description="Tries the packages of a release.")
    parser.add_argument("--old", type=Path, help="the package of the release before")
    parser.add_argument("--new", type=Path, required=True, help="the package to try")
    parser.add_argument("--dmg", type=Path, help="macOS: the .dmg to try")
    parser.add_argument("--version", help="of the new package (otherwise Cargo.toml's)")
    parser.add_argument("--plugins", action="store_true", help="Windows: only maximize and move the window with Notepad++ plugins, which it downloads")
    parser.add_argument("--limit", type=float, default=900, help="seconds it may take")
    parser.add_argument("--out", type=Path, default=ROOT / "dist" / "real-app")
    args = parser.parse_args()
    sys.stdout.reconfigure(encoding="utf-8", line_buffering=True)
    for name in ("old", "new", "dmg", "out"):
        if getattr(args, name):
            setattr(args, name, getattr(args, name).resolve())
    if args.plugins and not WINDOWS:
        parser.error("--plugins is for Windows")
    if not args.version:
        cargo = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
        args.version = re.search(r'^version = "(.+?)"', cargo, re.MULTILINE)[1]
    args.out.mkdir(parents=True, exist_ok=True)

    began = time.monotonic()
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        tmp = Path(folder).resolve()
        system = (Windows if WINDOWS else Mac if MAC else Linux)(args.out, tmp)
        for path in (system.folder, system.settings):
            if path.exists():
                # the installer tests before this one leave settings
                if ON_GITHUB and path == system.settings:
                    shutil.rmtree(path)
                else:
                    sys.exit(f"{path} is there already: this would replace your NotepadEX")
        app = App(system, args.out)
        app.package = args.new
        give_up_after(args.limit, app)

        def fresh_settings() -> None:
            shutil.rmtree(system.settings, ignore_errors=True)
            app.write_settings()

        def dmg() -> None:
            system.remove(args.new)
            system.install(args.dmg)

        def signature() -> None:
            verify = ["codesign", "--verify", "--deep", "--strict", str(system.folder)]
            check(subprocess.run(verify).returncode == 0, "its signature is whole")

        first = move_with_plugins if args.plugins else try_it
        parts = [("install, update, use, kill", try_it, app, args, tmp)]
        if args.dmg:
            parts.append(("the .dmg", dmg))
        if MAC:
            parts.append(("signature", signature))
        parts.append(("picture", picture, app, tmp))
        if not MAC:
            parts.append(("graphics", graphics, app, tmp))
        if args.plugins:
            parts = [("moving with plugins", move_with_plugins, app, tmp)]
        parts.append(("remove", system.remove, args.new))
        for name, *does in parts:
            if not system.exe.exists() and does[0] is not first:
                failed(f"{name}: not tried, NotepadEX is not installed")
            elif not part(app, name, *does) and system.exe.exists():
                part(app, "new settings", fresh_settings)
        if WINDOWS:
            shutil.rmtree(system.settings, ignore_errors=True)
    if FAILURES:
        print(f"\nThe real app: {len(FAILURES)} failed")
        for what in FAILURES:
            print(f"  {what}")
        sys.exit(1)
    print(f"The real app passed in {time.monotonic() - began:.0f} s.")


if __name__ == "__main__":
    main()
