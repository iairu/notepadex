#!/usr/bin/env python3
"""Takes the pictures of the documentation: see README.md beside this file.

    python3 website/shots/take.py              every scene
    python3 website/shots/take.py compare git  these scenes
"""
import argparse
import concurrent.futures
import io
import json
import os
import pathlib
import shutil
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parent.parent
PICTURES = HERE.parent / "static" / "docs-img"
README_PICTURES = REPO / "docs" / "images"
HOME_PICTURES = HERE.parent / "static" / "shots"


def build():
    """The test program of the crate notepadex."""
    out = subprocess.run(
        ["cargo", "test", "-p", "notepadex", "--no-run", "--message-format=json-render-diagnostics"],
        cwd=REPO, check=True, stdout=subprocess.PIPE, text=True,
    ).stdout
    for line in out.splitlines():
        m = json.loads(line)
        if m.get("executable") and m["target"]["name"] == "notepadex":
            return m["executable"]
    sys.exit("cargo built no test program")


def webp(picture, quality):
    """The picture as WebP. Text on plain colours is mostly smaller without
    loss, photos and gradients are not."""
    made = []
    for how in ({"lossless": True}, {"quality": quality}):
        file = io.BytesIO()
        picture.save(file, "webp", method=6, **how)
        made.append(file.getvalue())
    return min(made, key=len)


def home_page(picture, name, quality):
    """A picture of the home page, for screens of one and of two pixels a point."""
    from PIL import Image

    for width in (1100, 2200):
        sized = picture.resize((width, picture.height * width // picture.width), Image.LANCZOS)
        if width == 1100:
            sized.save(HOME_PICTURES / f"{name}-1100.png", optimize=True)
        (HOME_PICTURES / f"{name}-{width}.webp").write_bytes(webp(sized, quality))


def play(program, scene, args):
    """Plays a scene in a home folder of its own; returns what went wrong."""
    home = args.home / scene.stem
    shutil.rmtree(home, ignore_errors=True)
    shots = home / ".shots"
    shots.mkdir(parents=True)
    config = home / ".config" / "notepadex"
    env = {k: v for k, v in os.environ.items() if not k.startswith("NOTEPADEX_")}
    env.update(
        # tools that rustup installed find their versions through these
        RUSTUP_HOME=os.environ.get("RUSTUP_HOME", str(pathlib.Path.home() / ".rustup")),
        CARGO_HOME=os.environ.get("CARGO_HOME", str(pathlib.Path.home() / ".cargo")),
        HOME=str(home), USERPROFILE=str(home),
        APPDATA=str(home / "AppData"), LOCALAPPDATA=str(home / "LocalAppData"),
        XDG_CONFIG_HOME=str(home / ".config"), XDG_DATA_HOME=str(home / ".data"),
        XDG_CACHE_HOME=str(home / ".cache"), XDG_RUNTIME_DIR=str(home),
        NOTEPADEX_CONFIG_DIR=str(config), NOTEPADEX_NO_PLUGINS="1",
        # the program keeps its hands off the rest of the computer
        NOTEPADEX_UITEST="docs::pictures",
        NOTEPADEX_SCENE=str(scene), NOTEPADEX_SHOTS=str(shots), SHOTS_DIR=str(HERE),
        GIT_CONFIG_NOSYSTEM="1", GIT_AUTHOR_NAME="Ada", GIT_AUTHOR_EMAIL="ada@example.com",
        GIT_COMMITTER_NAME="Ada", GIT_COMMITTER_EMAIL="ada@example.com",
    )
    log = home / ".log.txt"
    with open(log, "w") as out:
        try:
            code = subprocess.run(
                [program, "uitest::docs::pictures", "--exact", "--include-ignored", "--nocapture"],
                cwd=home, env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=out, timeout=300,
            ).returncode
        except subprocess.TimeoutExpired:
            code = "longer than 300 s"
    names = []
    for png in sorted(shots.glob("*.png")):
        names.append(png.stem)
        if png.stem != "missing":
            from PIL import Image

            if png.stem.startswith("home-") and args.out == PICTURES:
                name = png.stem.removeprefix("home-")
                home_page(Image.open(png).convert("RGB"), name, args.quality)
                continue
            # readme-main-dark is main-dark.webp of the README of the repository
            of_readme = png.stem.startswith("readme-") and args.out == PICTURES
            folder = README_PICTURES if of_readme else args.out
            name = png.stem.removeprefix("readme-") if of_readme else png.stem
            target = folder / f"{name}.webp"
            target.write_bytes(webp(Image.open(png).convert("RGB"), args.quality))
    text = log.read_text(errors="replace")
    if args.show:
        print(text)
    return names, None if code == 0 else f"{code}\n{text[-2500:]}"


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("scenes", nargs="*", help="names of scenes; all without them")
    p.add_argument("--out", type=pathlib.Path, default=PICTURES, help="the folder of the pictures")
    p.add_argument("--home", type=pathlib.Path, default=pathlib.Path("/tmp/demo"),
                   help="where the scenes keep their files; its name shows in title bars")
    p.add_argument("--program", help="the test program, if it is built already")
    p.add_argument("--jobs", type=int, default=os.cpu_count())
    p.add_argument("--quality", type=int, default=84, help="of the pictures that are smaller with loss")
    p.add_argument("--show", action="store_true", help="print what the scenes wrote")
    args = p.parse_args()
    scenes = [HERE / f"{n}.scene" for n in args.scenes] or sorted(HERE.glob("*.scene"))
    args.out.mkdir(parents=True, exist_ok=True)
    program = args.program or build()
    failed = []
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        work = {pool.submit(play, program, s, args): s.stem for s in scenes}
        for done in concurrent.futures.as_completed(work):
            names, problem = done.result()
            print(f"{'FAILED' if problem else 'ok'} {work[done]}: {' '.join(names)}", flush=True)
            if problem:
                print(problem)
                failed.append(work[done])
    if failed:
        sys.exit(f"{len(failed)} scenes failed: {' '.join(failed)}")


if __name__ == "__main__":
    main()
