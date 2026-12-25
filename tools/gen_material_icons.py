#!/usr/bin/env python3
"""Packs Material Icon Theme for crates/nex-ext (src/builtin.rs).

The icons and the list of files they are for come from the npm package
material-icon-theme (MIT), which the Zed extension of that name is made
from: version 1.3.2 of the extension has the icons of package 5.39.0.

    npm pack material-icon-theme@5.39.0 && tar xzf material-icon-theme-5.39.0.tgz
    python3 tools/gen_material_icons.py package

Writes assets/material-icon-theme/: LICENSE, index.z and icons.z, both
raw deflate.

* index.z: lines of `letter TAB value TAB names`, the names split by `|`
  (without those of a file in a folder, as names are looked up alone):
  `i` the types of an icon, `x` suffixes and `n` whole names of a type,
  `f` folders of an icon (`folder-<icon>` and `folder-<icon>-open`).
* icons.z: name, NUL, SVG, NUL for every icon used.
"""

import json
import pathlib
import re
import shutil
import sys
import zlib
from collections import defaultdict

SOURCE = pathlib.Path(sys.argv[1])
OUT = pathlib.Path(__file__).parent.parent / "crates/nex-ext/assets/material-icon-theme"

theme = json.loads((SOURCE / "dist/material-icons.json").read_text("utf-8"))
icon_of = {
    kind: re.search(r"([^/]+)\.svg$", d["iconPath"])[1]
    for kind, d in theme["iconDefinitions"].items()
}
# folder-x-open.clone: an open one ends in -open
file_of = {}
for kind, name in icon_of.items():
    bare = name.removesuffix(".clone")
    file_of[bare] = name
    icon_of[kind] = bare
assert len(file_of) == len(set(icon_of.values()))
lines = []
used = {icon_of[theme[k]] for k in ("file", "folder", "folderExpanded")}


def table(letter, pairs):
    by = defaultdict(set)
    for name, value in pairs:
        assert not set("|\t\n") & set(name + value), name
        by[value].add(name)
    for value in sorted(by):
        lines.append(f"{letter}\t{value}\t{'|'.join(sorted(by[value]))}")


kinds = {k: i for k, i in icon_of.items() if not k.startswith("folder") and k != "file"}
# the name Zed has for this type
kinds["vcs"] = icon_of["git"]
used |= set(kinds.values())
table("i", kinds.items())
table("x", ((k.lower(), v) for k, v in theme["fileExtensions"].items()))
table("n", ((k.lower(), v) for k, v in theme["fileNames"].items() if "/" not in k))

# every folder is there as src, .src, _src, -src and __src__
folders = {}
for name, kind in theme["folderNames"].items():
    if "/" in name:
        continue
    opened = icon_of[theme["folderNamesExpanded"][name]]
    name = name.lower()
    bare = name[2:-2] if re.fullmatch(r"__.+__", name) else name
    if bare[0] in "._-" and bare[1:] in theme["folderNames"]:
        bare = bare[1:]
    assert folders.setdefault(bare, kind) == kind, name
    shut = icon_of[kind]
    assert shut.startswith("folder-") and opened == shut + "-open", name
    used |= {shut, opened}
table("f", ((k, icon_of[v].removeprefix("folder-")) for k, v in folders.items()))

icons = b"".join(
    name.encode() + b"\0" + (SOURCE / f"icons/{file_of[name]}.svg").read_bytes().strip() + b"\0"
    for name in sorted(used)
)


def deflate(data):
    z = zlib.compressobj(9, zlib.DEFLATED, -15, 9)
    return z.compress(data) + z.flush()


OUT.mkdir(parents=True, exist_ok=True)
index = "\n".join(lines).encode()
for name, data in (("index.z", index), ("icons.z", icons)):
    packed = deflate(data)
    (OUT / name).write_bytes(packed)
    print(f"{name}: {len(data)} bytes, {len(packed)} packed")
shutil.copy(SOURCE / "LICENSE", OUT / "LICENSE")
print(len(used), "icons")
