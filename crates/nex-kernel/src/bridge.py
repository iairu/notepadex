# Runs a Jupyter kernel on a server for NotepadEX (crate nex-kernel,
# remote.rs) and carries its four channels over this program's input and
# output, so that one connection to the server is all it takes.
#
# A frame is a byte for the channel, the length of its bytes (4 of them, the
# highest first) and the bytes. 0 to 3 are the kernel's shell, iopub, stdin
# and control sockets, 8 is what it writes to stderr, and 9 is JSON: first
# what to start, then {"op": "interrupt"}, and back {"exit": 1}.
#
# No single quotes in here: the script goes through several shells.
import json, os, queue, shutil, signal, socket, struct, subprocess, sys, tempfile, threading, time

inp = sys.stdin.buffer
out = os.fdopen(os.dup(1), "wb", 0)
os.dup2(2, 1)
lock = threading.Lock()


def put(chan, data):
    data = struct.pack(">BI", chan, len(data)) + data
    with lock:
        while data:
            data = data[out.write(data):]


def get():
    head = inp.read(5)
    if len(head) < 5:
        return None, b""
    chan, n = struct.unpack(">BI", head)
    return chan, inp.read(n)


# the mark that ends what a login shell may have said
with lock:
    out.write(b"\x1eNEX\n")
_, first = get()
if not first:
    sys.exit(1)
want = json.loads(first.decode())

socks = [socket.socket() for _ in range(5)]
for s in socks:
    s.bind(("127.0.0.1", 0))
ports = [s.getsockname()[1] for s in socks]
for s in socks:
    s.close()
conn = dict(zip(("shell_port", "iopub_port", "stdin_port", "control_port", "hb_port"), ports))
conn.update(ip="127.0.0.1", key=want["key"], transport="tcp", signature_scheme="hmac-sha256", kernel_name=want["name"])
fd, path = tempfile.mkstemp(prefix="nex-kernel-", suffix=".json")
with os.fdopen(fd, "w") as f:
    json.dump(conn, f)
# what IPython, Jupyter and Matplotlib keep in the home folder is closed to a
# limited kernel: it gets an empty folder instead
own = tempfile.mkdtemp(prefix="nex-kernel-") if want.get("limited") else None


def leave(code, said=""):
    try:
        os.unlink(path)
    except OSError:
        pass
    if own:
        shutil.rmtree(own, ignore_errors=True)
    try:
        put(9, json.dumps({"exit": code, "said": said}).encode())
    except (OSError, ValueError):
        pass
    os._exit(0)


argv = [a.replace("{connection_file}", path) for a in want["argv"]]
env = dict(os.environ)
if own:
    for name in ("IPYTHONDIR", "JUPYTER_CONFIG_DIR", "JUPYTER_DATA_DIR", "JUPYTER_RUNTIME_DIR", "MPLCONFIGDIR"):
        env[name] = own
env.update(want["env"])
try:
    kernel = subprocess.Popen(
        argv, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, start_new_session=True
    )
except OSError as e:
    leave(127, "Cannot start %s: %s" % (argv[0], e))


def kill(sig):
    try:
        os.killpg(kernel.pid, sig)
    except OSError:
        pass


def errors():
    while True:
        d = os.read(kernel.stderr.fileno(), 4096)
        if not d:
            break
        put(8, d)


def wait():
    code = kernel.wait()
    time.sleep(0.2)
    leave(code)


def channel(n, todo):
    while True:
        try:
            s = socket.create_connection(("127.0.0.1", ports[n]))
            break
        except OSError:
            time.sleep(0.1)
    s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)

    def down():
        while True:
            try:
                d = s.recv(65536)
            except OSError:
                break
            if not d:
                break
            put(n, d)

    threading.Thread(target=down, daemon=True).start()
    while True:
        try:
            s.sendall(todo.get())
        except OSError:
            break


todo = [queue.Queue() for _ in range(4)]
for n in range(4):
    threading.Thread(target=channel, args=(n, todo[n]), daemon=True).start()
threading.Thread(target=errors, daemon=True).start()
threading.Thread(target=wait, daemon=True).start()

while True:
    chan, data = get()
    if chan is None:
        break
    if chan < 4:
        todo[chan].put(data)
    elif json.loads(data.decode()).get("op") == "interrupt":
        kill(signal.SIGINT)
# the connection is gone, or NotepadEX is done: the kernel goes too
kill(signal.SIGTERM)
try:
    kernel.wait(3)
except subprocess.TimeoutExpired:
    kill(signal.SIGKILL)
leave(0)
