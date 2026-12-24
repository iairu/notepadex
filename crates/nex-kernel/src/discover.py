# The kernels of a server, for NotepadEX (crate nex-kernel, remote.rs), as
# one line of JSON: those of the project's own Python environment, those
# Jupyter finds, and the interpreters its built-in REPL can use.
#
# No single quotes in here: the script goes through several shells.
import glob, json, os, shutil, subprocess, sys

home = os.path.expanduser("~")
env = os.environ.get
dirs = [d for d in env("JUPYTER_PATH", "").split(":") if d]
pythons = []


def prefix(p):
    exe = os.path.join(p, "bin", "python")
    if os.path.isfile(exe):
        pythons.append(exe)
        dirs.append(os.path.join(p, "share", "jupyter"))


here = os.getcwd()
while True:
    for name in (".venv", "venv", "env"):
        prefix(os.path.join(here, name))
    up = os.path.dirname(here)
    if up == here:
        break
    here = up
for k in ("VIRTUAL_ENV", "CONDA_PREFIX"):
    if env(k):
        prefix(env(k))
if env("JUPYTER_DATA_DIR"):
    dirs.append(env("JUPYTER_DATA_DIR"))
dirs.append(os.path.join(env("XDG_DATA_HOME") or os.path.join(home, ".local", "share"), "jupyter"))
dirs.append(os.path.join(home, "Library", "Jupyter"))
prefix(sys.prefix)
pythons.append(sys.executable)
dirs += ["/usr/local/share/jupyter", "/usr/share/jupyter"]
for d in ("miniconda3", "anaconda3", "miniforge3", "mambaforge"):
    prefix(os.path.join(home, d))
if os.path.isdir("/opt/conda"):
    prefix("/opt/conda")

out = []
names = set()
for d in dirs:
    for f in sorted(glob.glob(os.path.join(d, "kernels", "*", "kernel.json"))):
        folder = os.path.dirname(f)
        name = os.path.basename(folder).lower()
        if name in names:
            continue
        try:
            with open(f, encoding="utf-8") as h:
                spec = json.load(h)
        except (OSError, ValueError):
            continue
        argv = spec.get("argv") or []
        # "python" is the one of the environment the kernel is installed in
        own = os.path.join(os.path.dirname(os.path.dirname(d)), "bin", "python")
        if argv and os.path.basename(argv[0]) == argv[0] and argv[0].startswith("python") and os.path.isfile(own):
            argv[0] = own
        names.add(name)
        out.append({"name": name, "dir": folder, "spec": spec})
if not any((k["spec"].get("language") or "").lower() == "python" for k in out):
    for p in dict.fromkeys(pythons):
        test = subprocess.run([p, "-c", "import ipykernel"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if test.returncode == 0:
            argv = [p, "-m", "ipykernel_launcher", "-f", "{connection_file}"]
            out.append({"name": "python3", "dir": "", "spec": {"argv": argv, "display_name": "Python 3 (ipykernel)", "language": "python"}})
            break
sys.stdout.write("\x1eNEX" + json.dumps({"kernels": out, "python": pythons[0], "node": shutil.which("node")}) + "\n")
