# NotepadEX's profiler. Python runs this file at its start, as its folder is
# on the PYTHONPATH. A thread looks at what the other threads do, some
# hundred times a second, and writes it down.
import sys


def _notepadex_profile():
    import atexit
    import json
    import os
    import threading
    import time

    folder = os.environ.get("NOTEPADEX_PROFILE_DIR")
    if not folder or not hasattr(sys, "_current_frames"):
        return
    # threads of a pool that wait for work
    waits = {
        ("threading.py", "wait"),
        ("threading.py", "_wait_for_tstate_lock"),
        ("threading.py", "join"),
        ("queue.py", "get"),
        ("selectors.py", "select"),
        ("socketserver.py", "serve_forever"),
        ("connection.py", "poll"),
        ("connection.py", "_recv"),
        ("thread.py", "_worker"),
    }
    main = threading.main_thread().ident
    state = {}

    def reset():
        state["stacks"] = {}
        state["name"] = "python-%d-%d.nexprof" % (os.getpid(), time.time_ns())
        state["samples"] = 0
        state["lock"] = threading.Lock()

    def sample(own, seconds):
        seen = 0
        for thread, frame in sys._current_frames().items():
            if thread == own:
                continue
            code = frame.f_code
            if thread != main:
                name = code.co_filename.replace("\\", "/").rsplit("/", 1)[-1]
                if (name, code.co_name) in waits:
                    continue
            stack = []
            while frame is not None:
                stack.append((frame.f_code, frame.f_lineno or 0))
                frame = frame.f_back
            stack = tuple(stack)
            stacks = state["stacks"]
            stacks[stack] = stacks.get(stack, 0.0) + seconds
            seen = 1
        state["samples"] += seen

    def write():
        with state["lock"]:
            frames, ids, stacks = [], {}, []
            for stack, seconds in list(state["stacks"].items()):
                out = []
                for key in reversed(stack):
                    if key not in ids:
                        code, line = key
                        name = getattr(code, "co_qualname", code.co_name)
                        ids[key] = len(frames)
                        frames.append([name, code.co_filename, line, code.co_firstlineno])
                    out.append(ids[key])
                stacks.append([out, seconds])
            if not stacks:
                return
            name = os.path.join(folder, state["name"])
            text = json.dumps(
                {"clock": "wall", "samples": state["samples"], "frames": frames, "stacks": stacks}
            )
            with open(name + ".new", "w", encoding="utf-8") as f:
                f.write(text)
            os.replace(name + ".new", name)

    def watch():
        own = threading.get_ident()
        last = time.perf_counter()
        # a program that is stopped does not say so
        due, wait = last + 0.5, 1.0
        while True:
            time.sleep(0.002)
            now = time.perf_counter()
            sample(own, now - last)
            last = now
            if now > due:
                try:
                    write()
                except Exception:
                    pass
                # writing takes a twentieth of the time at the most, and
                # is not counted
                last = time.perf_counter()
                wait = max(wait, (last - now) * 20)
                due = last + wait

    def start():
        reset()
        threading.Thread(target=watch, name="notepadex-profiler", daemon=True).start()

    # how long the thread waits for its turn while others compute
    sys.setswitchinterval(min(sys.getswitchinterval(), 0.001))
    start()
    atexit.register(write)
    if hasattr(os, "register_at_fork"):
        os.register_at_fork(after_in_child=start)


def _notepadex_next():
    # the sitecustomize that this one stands before
    import os

    here = os.path.dirname(os.path.abspath(__file__))
    for folder in sys.path:
        try:
            path = os.path.join(folder or os.getcwd(), "sitecustomize.py")
            if os.path.dirname(os.path.abspath(path)) == here or not os.path.isfile(path):
                continue
        except (OSError, ValueError):
            continue
        import importlib.util

        spec = importlib.util.spec_from_file_location("sitecustomize", path)
        module = importlib.util.module_from_spec(spec)
        # Python looks for the module here once this file has run
        sys.modules["sitecustomize"] = module
        spec.loader.exec_module(module)
        return


try:
    _notepadex_profile()
except Exception:
    pass
_notepadex_next()
