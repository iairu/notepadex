#!/usr/bin/env python3
"""Opens an issue about a nightly test that failed, or adds to the open one.

    report-failure.py --name "Test robot" --seed 4200000 --logs FOLDER [--repeat TEXT] [--dry-run]

.github/workflows/report-failure.yml runs it. FOLDER has what the jobs that
failed have printed (*.log, also in folders). The issue gets the lines that
say what was wrong, the seed and how to repeat it.

There is one open issue for each test. A failure that is in it already is not
told again, so the same mistake does not send a mail every night. Nothing
closes the issue: another seed that passes does not mean it is repaired.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
from pathlib import Path

COLOURS = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
# The line behind which each test lists what it found, and the end of the list.
LISTS = re.compile(r"failure\(s\) on damaged files, kept in|^\d+ times .+, first in |^Too slow:"
    r"|sanitizer found \d+ places|^Tests that failed|^FAILED:$")
ENDS = re.compile(r"^(note: |stack backtrace|failures:|error: |test result|To repeat one|$)")
MOST = 60  # lines of a log in the issue
WIDEST = 400


def found(log: str) -> list[str]:
    """The lines of `log` that say what was wrong, and [] when it has none."""
    lines = [COLOURS.sub("", line).rstrip()[:WIDEST] for line in log.splitlines()]
    out: list[str] = []
    listing = False
    for line in lines:
        if LISTS.search(line):
            listing = True
            # (the heading itself says nothing new, a line of the robot does)
            if " times " in line:
                out.append(line)
        elif listing and ENDS.match(line):
            listing = False
        elif listing:
            out.append(line)
    return list(dict.fromkeys(out))


def last(log: str) -> list[str]:
    """The end of a log without such lines: it did not compile, for example."""
    lines = [COLOURS.sub("", line).rstrip()[:WIDEST] for line in log.splitlines()]
    errors = [i for i, line in enumerate(lines) if re.match(r"error(\[|:)", line)]
    start = max(errors[0] if errors else 0, len(lines) - MOST)
    return [line for line in lines[start:] if line]


def same(line: str) -> str:
    """`line` without what differs each time: numbers, files and folders."""
    line = re.sub(r"\[[^\]]*\]|/\S+/", "", line)
    return re.sub(r"\d+", "#", line).strip()


def is_new(lines: list[str], told: str) -> bool:
    known = {same(line) for line in told.splitlines()}
    return any(same(line) not in known for line in lines)


def fenced(lines: list[str]) -> str:
    text = "\n".join(lines[:MOST])
    if len(lines) > MOST:
        text += f"\n... and {len(lines) - MOST} more lines"
    longest = max((len(m) for m in re.findall(r"`+", text)), default=0)
    fence = "`" * max(3, longest + 1)
    return f"{fence}text\n{text}\n{fence}"


def gh(path: str, *args: str, body: dict | None = None):
    command = ["gh", "api", path, *args]
    if body is not None:
        command += ["--input", "-"]
    text = json.dumps(body) if body is not None else None
    out = subprocess.run(command, input=text, stdout=subprocess.PIPE, text=True, check=True).stdout
    return json.loads(out) if out.strip() else None


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--name", required=True)
    parser.add_argument("--seed", default="")
    parser.add_argument("--logs", type=Path, required=True)
    parser.add_argument("--repeat", default="")
    parser.add_argument("--dry-run", action="store_true", help="only print the issue")
    args = parser.parse_args()

    lines: list[str] = []
    parts = []
    for file in sorted(args.logs.rglob("*.log")) if args.logs.is_dir() else []:
        log = file.read_text("utf-8", "replace")
        what = found(log)
        # (each part of a job writes a log, also one that passed)
        if not what and not re.search(r"^error(\[|:)", COLOURS.sub("", log), re.MULTILINE):
            continue
        what = what or last(log)
        lines += what
        parts.append(f"**{file.stem}**\n\n{fenced(what)}")
    if not parts:
        lines = ["It ended before the tests did, or without saying what was wrong."]
        parts = [*lines]

    env = os.environ
    repository = env.get("GITHUB_REPOSITORY", "")
    run = f"{env.get('GITHUB_SERVER_URL', '')}/{repository}/actions/runs/{env.get('GITHUB_RUN_ID', '')}"
    facts = [f"- Run: {run}", f"- Commit: {env.get('GITHUB_SHA', '')}"]
    if args.seed:
        facts.append(f"- Seed: `{args.seed}`")
    text = "\n\n".join(["\n".join(facts), *parts, *([args.repeat] if args.repeat else [])])
    title = f"Nightly test failed: {args.name}"
    if args.dry_run:
        print(f"{title}\n\n{text}")
        return

    api = f"repos/{repository}/issues"
    issues = gh(f"{api}?state=open&creator=github-actions%5Bbot%5D&per_page=100")
    issue = next((i for i in issues if i["title"] == title), None)
    if issue is None:
        body = f"{text}\n\nLater failures of other kinds are added below. Close this when they are repaired."
        owner = env["GITHUB_REPOSITORY_OWNER"]
        new = {"title": title, "body": body, "labels": ["bug"], "assignees": [owner]}
        print("opened", gh(api, body=new)["html_url"])
        return
    number = issue["number"]
    comments = gh(f"{api}/{number}/comments?per_page=100")
    told = "\n".join([issue["body"] or "", *(c["body"] or "" for c in comments)])
    if is_new(lines, told):
        gh(f"{api}/{number}/comments", body={"body": text})
        print("added to", issue["html_url"])
    else:
        print("nothing new for", issue["html_url"])


if __name__ == "__main__":
    main()
