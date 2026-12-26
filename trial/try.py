import ctypes, glob, os, subprocess, sys, time, winreg
from ctypes import wintypes as w
from pathlib import Path
from PIL import ImageGrab
how = sys.argv[1]
OUT = Path("dist/window").resolve(); OUT.mkdir(parents=True)
k = winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System")
for n in ("EnableLUA", "ConsentPromptBehaviorAdmin", "PromptOnSecureDesktop"):
    try: print(n, winreg.QueryValueEx(k, n)[0])
    except OSError: print(n, "-")
old, new = (os.path.abspath(glob.glob(f"target/{d}/*.msi")[0]) for d in ("old", "new"))
print("old", subprocess.run(["msiexec", "/i", old, "/qn", "/norestart"], timeout=200).returncode)
time.sleep(15)
subprocess.Popen([sys.executable, "-c", "import ctypes,time; ctypes.WinDLL(r'C:\\Program Files\\NotepadEX\\notepadex_shell.dll'); time.sleep(600)"], creationflags=subprocess.CREATE_NO_WINDOW)
time.sleep(2)
exe = os.path.abspath("trial/target/release/trial.exe")
result = OUT / "result.txt"
line = f'"{exe}" "{new}" "{OUT}\\update.log" "{result}"'
began = time.monotonic()
if how == "limited":
    cmd = OUT / "run.cmd"
    cmd.write_text(f'whoami /groups > "{OUT}\\groups.txt"\r\n{line}\r\n')
    print(subprocess.run(["schtasks", "/create", "/tn", "trial", "/tr", str(cmd), "/sc", "once", "/st", "23:59", "/rl", "LIMITED", "/it", "/f"], capture_output=True, text=True))
    print(subprocess.run(["schtasks", "/run", "/tn", "trial"], capture_output=True, text=True))
else:
    subprocess.Popen(line)
u = ctypes.windll.user32
n = 0
while not result.exists() and time.monotonic() - began < 120:
    t = time.monotonic() - began
    try: ImageGrab.grab().save(OUT / f"{t:05.1f}.png")
    except OSError as e: print(e)
    if how == "cancel" and t > 1.5 and n == 0:
        h = u.FindWindowW(None, "Update NotepadEX"); n = 1
        print("cancel", h, u.PostMessageW(h, 0x400 + 102, 2, 0))
    time.sleep(0.25)
time.sleep(0.5)
print(how, "result", result.read_text() if result.exists() else None, "after", round(time.monotonic() - began, 1))
print("window left", u.FindWindowW(None, "Update NotepadEX"))
for r in (r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",):
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r) as k:
        i = 0
        while True:
            try: s = winreg.EnumKey(k, i)
            except OSError: break
            i += 1
            try:
                with winreg.OpenKey(k, s) as e:
                    if winreg.QueryValueEx(e, "DisplayName")[0] == "NotepadEX": print("installed", winreg.QueryValueEx(e, "DisplayVersion")[0])
            except OSError: pass
