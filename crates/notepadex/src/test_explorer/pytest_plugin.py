"""Tells NotepadEX's Test Explorer about each test as pytest runs it: one
JSON object a line, in the file NOTEPADEX_TEST_REPORT names."""

import json
import os

_state = {"root": "", "on": False}


def pytest_configure(config):
    # the workers of pytest-xdist report through the main process
    _state["on"] = not hasattr(config, "workerinput")
    _state["root"] = str(getattr(config, "rootpath", None) or config.rootdir)


def _write(node, outcome, **more):
    path = os.environ.get("NOTEPADEX_TEST_REPORT")
    if not path or not _state["on"]:
        return
    file = os.path.join(_state["root"], node.split("::")[0])
    line = dict(more, node=node, outcome=outcome, file=os.path.normpath(file))
    with open(path, "a", encoding="utf-8") as out:
        out.write(json.dumps(line) + "\n")


def _failure(report):
    more = {"output": str(report.longrepr or "")}
    crash = getattr(report.longrepr, "reprcrash", None)
    if crash is not None:
        path = os.path.join(_state["root"], str(crash.path))
        more.update(message=str(crash.message), path=path, line=crash.lineno)
    else:
        lines = [l for l in more["output"].splitlines() if l.startswith("E ")]
        more["message"] = lines[0][1:].strip() if lines else ""
    for title, text in getattr(report, "sections", []):
        more["output"] += "\n\n--- %s ---\n%s" % (title, text)
    return more


def pytest_collectreport(report):
    if report.failed:
        _write(report.nodeid, "error", **_failure(report))


def pytest_runtest_logstart(nodeid, location):
    _write(nodeid, "start")


def pytest_runtest_logreport(report):
    if report.when != "call" and report.outcome == "passed":
        return
    if report.when == "teardown" and report.outcome != "failed":
        return
    more = {}
    if report.outcome == "failed":
        more = _failure(report)
    elif report.outcome == "skipped":
        why = getattr(report, "wasxfail", None)
        if why is not None:
            more["message"] = "expected to fail: %s" % why if why else "expected to fail"
        elif isinstance(report.longrepr, tuple):
            more["message"] = str(report.longrepr[2])
    else:
        more["output"] = "\n".join(
            "--- %s ---\n%s" % (title, text) for title, text in report.sections
        )
    _write(report.nodeid, report.outcome, seconds=report.duration, **more)
