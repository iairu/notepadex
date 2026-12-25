#!/usr/bin/env python3
"""The build caches of the workflows: the packages of others, compiled.

  cargo-cache.py key           the end of the names of the caches
  cargo-cache.py date          gives the packages in this repository that are
                               not NotepadEX's own a fixed file date
  cargo-cache.py build <name>  compiles what the cache <name> of
                               .github/build-caches.json holds, and deletes
                               the rest. Only for build-cache.yml: it empties
                               NotepadEX's own crates first.

NotepadEX's own crates are not cached: nearly every run has changed some, and
cargo looks at the dates of their files, which are new in every checkout. For
the same reason cargo would compile the packages in the vendor folders again
each time, with everything that uses them. So those get a fixed date, and the
names of the caches start with a checksum of their files: a cache made from
other files is never used.
"""
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CARGO_HOME = Path(os.environ.get('CARGO_HOME') or Path.home() / '.cargo')
DATE = 1577836800  # 2020-01-01


def output(*command):
    return subprocess.check_output(command, cwd=ROOT, encoding='utf-8')


def vendored():
    """What [patch.crates-io] in Cargo.toml takes from this repository, and
    the C headers that the grammars are compiled with for the web app."""
    text = (ROOT / 'Cargo.toml').read_text(encoding='utf-8')
    patch = text.split('[patch.crates-io]', 1)[1].split('\n[', 1)[0]
    return re.findall(r'path = "([^"]+)"', patch) + ['crates/nex-syntax/wasm/include']


def key():
    # The files as they are committed: not the version that a build stamps in,
    # nor the line endings of Windows.
    def checksum(files):
        return hashlib.sha256(output('git', 'ls-files', '-s', '--', *files).encode()).hexdigest()[:12]

    rust = output('rustc', '-V').split()[1]
    print(f'{rust}-{checksum(vendored())}-{checksum(["Cargo.lock", "Cargo.toml", "crates/*/Cargo.toml"])}')


def date():
    for folder in vendored():
        for path, _, files in os.walk(ROOT / folder):
            for name in files:
                os.utime(os.path.join(path, name), (DATE, DATE))
            os.utime(path, (DATE, DATE))


def own_packages():
    return json.loads(output('cargo', 'metadata', '--no-deps', '--format-version', '1', '--locked'))['packages']


def build(name):
    if os.environ.get('GITHUB_ACTIONS') != 'true':
        sys.exit("error: this empties the source files of NotepadEX's crates; it is only for GitHub Actions")
    cache = json.loads((ROOT / '.github/build-caches.json').read_text(encoding='utf-8'))[name]
    date()
    own = own_packages()
    for package in own:
        for target in package['targets']:
            library = any('lib' in kind or kind == 'proc-macro' for kind in target['kind'])
            Path(target['src_path']).write_text('' if library else 'fn main() {}\n')

    def cargo(command, *arguments, **options):
        env = {k: v.replace('{root}', ROOT.as_posix()) for k, v in command.get('env', {}).items()}
        return subprocess.run(['cargo', *command['cargo'].split(), *arguments],
                              cwd=ROOT, env={**os.environ, **env}, check=True, **options)

    for command in cache['commands']:
        print('cargo', command['cargo'], flush=True)
        cargo(command)
    # Again, to hear which files each package has: the cache may have been
    # filled up from an older one.
    keep = set()
    for command in cache['commands']:
        messages = cargo(command, '--message-format=json', stdout=subprocess.PIPE).stdout
        keep |= used_folders(messages, {package['id'] for package in own})
    prune_target(keep)
    prune_registry()
    prune_git()


def used_folders(messages, own):
    """target/[<triple>/]<profile>/build/<package>/<hash> of every package"""
    folders = set()
    for line in messages.splitlines():
        if not line.startswith(b'{'):
            continue
        message = json.loads(line)
        if message.get('package_id') in own:
            continue
        for file in message.get('filenames') or [message.get('out_dir')]:
            if file:
                parts = Path(file).relative_to(ROOT).parts
                folders.add(ROOT.joinpath(*parts[:parts.index('build') + 3]))
    return folders


def prune_target(keep):
    if not keep:
        sys.exit('error: cargo named no files of other packages')
    deleted = 0
    for profile in {folder.parents[2] for folder in keep}:
        for entry in profile.iterdir():
            if entry.name == 'build':
                for unit in list(entry.glob('*/*')):
                    if unit not in keep:
                        shutil.rmtree(unit)
                        deleted += 1
            elif entry.is_dir():
                shutil.rmtree(entry)
            elif not entry.name.startswith('.'):
                entry.unlink()
    print(f'{len(keep)} compiled packages, {deleted} deleted')


def prune_registry():
    lock = (ROOT / 'Cargo.lock').read_text(encoding='utf-8')
    wanted = {f'{name}-{version}.crate' for name, version in
              re.findall(r'^name = "(.+)"\nversion = "(.+)"$', lock, re.MULTILINE)}
    for file in (CARGO_HOME / 'registry/cache').glob('*/*.crate'):
        if file.name not in wanted:
            file.unlink()


def prune_git():
    """Only the commits that Cargo.lock names, without the 500 MB of history
    that cargo downloads with them."""
    lock = (ROOT / 'Cargo.lock').read_text(encoding='utf-8')
    wanted = set(re.findall(r'^source = "git\+.*#([0-9a-f]{40})"$', lock, re.MULTILINE))
    for checkout in (CARGO_HOME / 'git/checkouts').glob('*/*'):
        if any(commit.startswith(checkout.name) for commit in wanted):
            forget_history(checkout, wanted)
        else:
            shutil.rmtree(checkout, **{'onexc' if sys.version_info >= (3, 12) else 'onerror': delete_read_only})
    for database in (CARGO_HOME / 'git/db').glob('*'):
        forget_history(database, wanted)


def forget_history(repository, wanted):
    def git(*arguments, check=True):
        return subprocess.run(['git', '-C', str(repository), *arguments], check=check,
                              stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, encoding='utf-8')

    commits = [c for c in sorted(wanted) if git('cat-file', '-e', c + '^{commit}', check=False).returncode == 0]
    if not commits:
        return
    for commit in commits:
        git('update-ref', f'refs/commit/{commit}', commit)
    for ref in git('for-each-ref', '--format=%(refname)').stdout.split():
        if ref.removeprefix('refs/commit/') not in commits:
            git('update-ref', '-d', ref)
    folder = Path(repository, git('rev-parse', '--git-dir').stdout.strip())
    for name in ('FETCH_HEAD', 'ORIG_HEAD'):
        (folder / name).unlink(missing_ok=True)
    (folder / 'shallow').write_text(''.join(c + '\n' for c in commits), newline='\n')
    git('reflog', 'expire', '--expire=now', '--all')
    git('gc', '--quiet', '--prune=now')


def delete_read_only(function, path, _):
    """Git's files are read-only, which Windows does not delete."""
    os.chmod(path, 0o700)
    function(path)


if __name__ == '__main__':
    arguments = sys.argv[1:]
    if arguments == ['key']:
        key()
    elif arguments == ['date']:
        date()
    elif len(arguments) == 2 and arguments[0] == 'build':
        build(arguments[1])
    else:
        sys.exit(__doc__)
