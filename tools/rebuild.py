#!/usr/bin/env python3
"""Compares the packages of a release with ones built again from its code
(docs/RELEASING.md, "Build a release again").

  rebuild.py values <build.json> <system> <released packages>
      Prints what the release was compiled with besides its code, as lines for
      a shell: the settings of the repository are read in the program and
      known by their checksums in build.json.
  rebuild.py profile <build.json> <system> <folder with the .profile.xz> <to>
      Unpacks the profile that the release was optimized with (bench/train.py)
      and checks that it is the one in build.json. Does nothing without one.
  rebuild.py compare <released packages> <built packages>
      Compares every file in every package that is in both folders, and says
      which differ. It ends with 0 when all are the same and 1 when not.

It is run by tools/rebuild-linux.sh and .github/workflows/rebuild.yml. The
packages are compared by the files in them: an archive also has the time at
which it was made.
"""
import hashlib
import json
import lzma
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

# How each setting begins, to find it in 250 MB.
LOOKS = {
    'NOTEPADEX_GOOGLE_CLIENT_ID': rb'[0-9]{6,}-',
    'NOTEPADEX_GOOGLE_CLIENT_SECRET': rb'GOCSPX-',
    'NOTEPADEX_ONEDRIVE_CLIENT_ID': rb'[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-',
    'NOTEPADEX_RELAY': rb'wss?://',
}


def unpack(package, to):
    """The files of a package. Nothing of it is run."""
    to.mkdir(parents=True)
    name = package.name
    if name.endswith('.tar.gz'):
        with tarfile.open(package) as tar:
            tar.extractall(to, filter='data')
    elif name.endswith('.zip'):
        with zipfile.ZipFile(package) as z:
            z.extractall(to)
    elif name.endswith('.deb'):
        subprocess.run(['dpkg-deb', '-R', str(package), str(to)], check=True)
    elif name.endswith('.AppImage'):
        # the program that mounts it, then the files
        content = package.read_bytes()
        for found in re.finditer(b'hsqs', content):
            try:
                subprocess.run(['unsquashfs', '-q', '-n', '-d', str(to / 'files'), '-o', str(found.start()), str(package)],
                               check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            except subprocess.CalledProcessError:
                shutil.rmtree(to / 'files', ignore_errors=True)
                continue
            (to / 'runtime').write_bytes(content[:found.start()])
            break
        else:
            sys.exit(f'error: {name} has no files in it')
    else:
        return False
    return True


def files(folder):
    """What is in it: where a link points, or the checksum of a file and whether it can be run"""
    found = {}
    for path in sorted(folder.rglob('*')):
        name = path.relative_to(folder).as_posix()
        if path.is_symlink():
            found[name] = f'link to {path.readlink()}'
        elif path.is_file():
            with open(path, 'rb') as f:
                checksum = hashlib.file_digest(f, 'sha256').hexdigest() if hasattr(hashlib, 'file_digest') else hashlib.sha256(f.read()).hexdigest()
            found[name] = checksum + (' executable' if path.stat().st_mode & 0o100 else '')
    return found


def differences(one, other):
    """How many bytes differ and where the first is, for a file that is not the same"""
    a, b = one.read_bytes(), other.read_bytes()
    if len(a) != len(b):
        return f'{len(a)} and {len(b)} bytes long'
    step = 1 << 16
    count, first = 0, None
    for at in range(0, len(a), step):
        if a[at:at + step] != b[at:at + step]:
            for i, (x, y) in enumerate(zip(a[at:at + step], b[at:at + step])):
                if x != y:
                    count += 1
                    first = at + i if first is None else first
    return f'{count} of {len(a)} bytes differ, the first at {first:#x}'


def compare(released, built):
    same, wrong = [], 0
    with tempfile.TemporaryDirectory() as temp:
        for package in sorted(Path(released).iterdir()):
            other = Path(built, package.name)
            if not other.is_file():
                continue
            here, there = Path(temp, 'released', package.name), Path(temp, 'built', package.name)
            if not unpack(package, here):
                continue
            unpack(other, there)
            a, b = files(here), files(there)
            bad = [name for name in sorted(a.keys() | b.keys()) if a.get(name) != b.get(name)]
            for name in bad:
                if name not in b:
                    why = 'only in the release'
                elif name not in a:
                    why = 'missing in the release'
                elif 'link' in a[name][:4] + b[name][:4] or a[name].split()[0] == b[name].split()[0]:
                    why = f'{a[name].split(" ", 1)[-1]}, and {b[name].split(" ", 1)[-1]}'
                else:
                    why = differences(here / name, there / name)
                print(f'DIFFERENT {package.name}: {name}: {why}')
            if bad:
                wrong += 1
            else:
                same.append(package.name)
                print(f'the same  {package.name}: all {len(a)} files')
    if not same and not wrong:
        sys.exit('error: no package is in both folders')
    return 1 if wrong else 0


def values(statement, system, packages):
    of = json.loads(Path(statement).read_text(encoding='utf-8'))['systems'][system]
    wanted = of['values']
    found = dict.fromkeys(LOOKS, '')
    if wanted:
        with tempfile.TemporaryDirectory() as temp:
            for package in Path(packages).iterdir():
                if package.name.endswith(('.tar.gz', '.zip')):
                    unpack(package, Path(temp, 'files'))
                    break
            program = next(p for p in Path(temp).rglob('notepadex*') if p.is_file() and p.stat().st_size > 1 << 24).read_bytes()
        for name, known in wanted.items():
            for at in re.finditer(LOOKS[name], program):
                value = program[at.start():at.start() + known['length']]
                if hashlib.sha256(value).hexdigest() == known['sha256']:
                    found[name] = value.decode()
                    break
            else:
                sys.exit(f'error: {name} is not in the program as the release says')
    print(f'rust={shlex.quote(of["rust"])}')
    print(f'rust_commit={shlex.quote(of["rustCommit"])}')
    print(f'compiler={shlex.quote(of["compiler"])}')
    print(f'folder={shlex.quote(of["folder"])}')
    # one that is not set is empty for the workflows, and not missing
    for name, value in found.items():
        print(f'export {name}={shlex.quote(value)}')


def profile(statement, system, folder, to):
    wanted = json.loads(Path(statement).read_text(encoding='utf-8'))['systems'][system].get('profile')
    if not wanted:
        return
    for file in Path(folder).glob(f'*-{system}.profile.xz'):
        content = lzma.decompress(file.read_bytes())
        if hashlib.sha256(content).hexdigest() == wanted:
            Path(to).parent.mkdir(parents=True, exist_ok=True)
            Path(to).write_bytes(content)
            return
    sys.exit('error: the release does not have the profile that it says it was optimized with')


if __name__ == '__main__':
    arguments = sys.argv[1:]
    if len(arguments) == 4 and arguments[0] == 'values':
        values(*arguments[1:])
    elif len(arguments) == 5 and arguments[0] == 'profile':
        profile(*arguments[1:])
    elif len(arguments) == 3 and arguments[0] == 'compare':
        sys.exit(compare(*arguments[1:]))
    else:
        sys.exit(__doc__)
