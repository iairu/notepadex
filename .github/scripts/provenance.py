#!/usr/bin/env python3
"""What the packages of a release were made from (docs/RELEASING.md, "What a
release was built from").

  provenance.py parts <version> <system>
      Run by the job that built the packages of <system>, after the build.
      Writes dist/NotepadEX-<version>-<system>.sbom.json, the list of the
      packages of others in them (CycloneDX), and build-info/<system>.json,
      with what they were compiled with. The profile of bench/train.py that
      they were optimized with goes to dist/NotepadEX-<version>-<system>.profile.xz:
      who builds them again needs it.
  provenance.py statement <folder with those .json files>
      Prints the two together with the commit, for .github/actions/attest.

<system> is linux-x64, windows-x64, macos-universal or web.
"""
import base64
import hashlib
import json
import lzma
import os
import platform
import re
import subprocess
import sys
import uuid
from pathlib import Path
from urllib.parse import quote

ROOT = Path(__file__).resolve().parents[2]

# What of NotepadEX's crates is in the packages, and for which systems.
FENCE = [('nex-fence', 'x86_64-unknown-linux-musl'), ('nex-fence', 'aarch64-unknown-linux-musl')]
SYSTEMS = {
    'linux-x64': [('notepadex', 'x86_64-unknown-linux-gnu'), *FENCE],
    'windows-x64': [(name, 'x86_64-pc-windows-msvc') for name in ('notepadex', 'nex-terminal', 'nex-shell')] + FENCE,
    'macos-universal': [('notepadex', 'aarch64-apple-darwin'), ('notepadex', 'x86_64-apple-darwin'), *FENCE],
    'web': [('notepadex', 'wasm32-unknown-unknown')],
}
# The npm packages, which only the web app has.
NPM = ['crates/nex-lsp/web', 'crates/nex-ext-host/web']

# Settings of the repository that are compiled in. Whoever builds a release
# again needs the same ones. They can be read in the program, so their
# checksums, by which tools/rebuild.py knows them, give nothing away.
VALUES = ['NOTEPADEX_GOOGLE_CLIENT_ID', 'NOTEPADEX_GOOGLE_CLIENT_SECRET', 'NOTEPADEX_ONEDRIVE_CLIENT_ID',
          'NOTEPADEX_RELAY']


def output(*command):
    return subprocess.check_output(command, cwd=ROOT, encoding='utf-8')


def locked():
    """(name, version) of each package in Cargo.lock: its source, checksum and dependencies"""
    packages = {}
    for block in (ROOT / 'Cargo.lock').read_text(encoding='utf-8').split('[[package]]')[1:]:
        def field(name):
            found = re.search(rf'^{name} = "(.*)"$', block, re.MULTILINE)
            return found.group(1) if found else None
        needs = re.search(r'^dependencies = \[(.*?)\]', block, re.MULTILINE | re.DOTALL)
        packages[field('name'), field('version')] = {
            'source': field('source'), 'checksum': field('checksum'),
            'needs': re.findall(r'"([^"]+)"', needs.group(1)) if needs else [],
        }
    return packages


def rust_parts(system):
    lock = locked()
    versions = {}
    for name, version in lock:
        versions.setdefault(name, []).append(version)
    used = {}
    for crate, target in SYSTEMS[system]:
        # build: what runs while compiling can change the program as well
        for line in output('cargo', 'tree', '--locked', '--target', target, '-e', 'normal,build', '-p', crate,
                           '--prefix', 'none', '--format', '{p}|{l}').splitlines():
            found = re.match(r'(\S+) v(\S+)([^|]*)\|(.*?)(?: \(\*\))?$', line)
            if found:
                used[found.group(1), found.group(2)] = (found.group(3), found.group(4))
    missing = [' '.join(p) for p in used if p not in lock]
    if missing or not used:
        sys.exit(f'error: not in Cargo.lock: {", ".join(missing) or "everything"}')

    def ref(package):
        return f'pkg:cargo/{package[0]}@{quote(package[1])}'

    parts, needs = [], []
    for package in sorted(used):
        where, license = used[package]
        source, own = lock[package]['source'], lock[package]['source'] is None
        part = {'type': 'library', 'bom-ref': ref(package), 'name': package[0], 'version': package[1]}
        if license:
            part['licenses'] = [{'expression': license.replace('/', ' OR ')}]
        if lock[package]['checksum']:
            part['hashes'] = [{'alg': 'SHA-256', 'content': lock[package]['checksum']}]
        if own:
            # our own, or a changed copy of another's in a vendor folder
            folder = re.search(r'crates[/\\][^)]*', where)
            part['properties'] = [{'name': 'notepadex:folder', 'value': folder.group(0).replace('\\', '/') if folder else '.'}]
        elif source.startswith('git+'):
            part['purl'] = f'{ref(package)}?vcs_url={quote(source.split("?")[0].split("#")[0] + "@" + source.rsplit("#")[-1], safe="")}'
        else:
            part['purl'] = ref(package)
        parts.append(part)
        on = set()
        for need in lock[package]['needs']:
            name, _, version = need.partition(' ')
            for v in [version.split(' ')[0]] if version else versions[name]:
                if (name, v) in used:
                    on.add(ref((name, v)))
        needs.append({'ref': ref(package), 'dependsOn': sorted(on)})
    return parts, needs


def npm_parts():
    parts = {}
    for folder in NPM:
        lock = json.loads((ROOT / folder / 'package-lock.json').read_text(encoding='utf-8'))
        for path, package in lock['packages'].items():
            if not path or package.get('link'):
                continue
            # an override can put another package in the place of this one
            name = package.get('name') or path.rsplit('node_modules/', 1)[1]
            purl = f'pkg:npm/{quote(name, safe="/")}@{quote(package["version"])}'
            part = {'type': 'library', 'bom-ref': purl, 'name': name, 'version': package['version'], 'purl': purl}
            if package.get('integrity', '').startswith('sha512-'):
                part['hashes'] = [{'alg': 'SHA-512', 'content': base64.b64decode(package['integrity'][7:]).hex()}]
            # esbuild and what it brings only make the files
            if package.get('dev'):
                part['scope'] = 'excluded'
            if purl not in parts or 'scope' not in part:
                parts[purl] = part
    return [parts[purl] for purl in sorted(parts)]


def sbom(version, system):
    parts, needs = rust_parts(system)
    if system == 'web':
        parts += npm_parts()
    text = json.dumps(parts, sort_keys=True)
    return {
        'bomFormat': 'CycloneDX', 'specVersion': '1.6', 'version': 1,
        # the same parts give the same file
        'serialNumber': f'urn:uuid:{uuid.uuid5(uuid.NAMESPACE_URL, f"{version} {system} {text}")}',
        'metadata': {
            'timestamp': output('git', 'log', '-1', '--format=%cd', '--date=format-local:%Y-%m-%dT%H:%M:%SZ').strip(),
            'component': {'type': 'application', 'bom-ref': 'notepadex-package', 'name': f'NotepadEX for {system}',
                          'version': version, 'licenses': [{'license': {'id': 'GPL-3.0-or-later'}}]},
        },
        'components': parts, 'dependencies': needs,
    }


def compiler():
    """The C compiler that the cc crate finds, as far as it says who it is"""
    if platform.system() == 'Windows':
        where = os.environ.get('ProgramFiles(x86)', r'C:\Program Files (x86)') + r'\Microsoft Visual Studio\Installer\vswhere.exe'
        try:
            root = output(where, '-latest', '-products', '*', '-property', 'installationPath').strip()
            return 'MSVC ' + Path(root, 'VC/Auxiliary/Build/Microsoft.VCToolsVersion.default.txt').read_text().strip()
        except (OSError, subprocess.CalledProcessError):
            return ''
    try:
        return output('cc', '--version').splitlines()[0]
    except (OSError, subprocess.CalledProcessError):
        return ''


def profile(system):
    """What the program was optimized with, if it was (bench/train.py)"""
    return ROOT / f'target/profile/{SYSTEMS[system][0][1]}.profdata'


def info(system):
    rust = dict(line.split(': ', 1) for line in output('rustc', '-Vv').splitlines() if ': ' in line)
    values = {}
    for name in VALUES:
        value = os.environ.get(name, '').encode()
        if value:
            values[name] = {'length': len(value), 'sha256': hashlib.sha256(value).hexdigest()}
    return {
        'tree': output('git', 'rev-parse', 'HEAD^{tree}').strip(),
        'commit': output('git', 'rev-parse', 'HEAD').strip(),
        'rust': rust['release'], 'rustCommit': rust['commit-hash'], 'compiler': compiler(),
        'machine': f'{os.environ.get("ImageOS", platform.system())} {os.environ.get("ImageVersion", "")}'.strip(),
        'folder': str(ROOT), 'values': values,
        'profile': hashlib.sha256(profile(system).read_bytes()).hexdigest() if profile(system).is_file() else '',
    }


def write(path, content):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(content, indent=1) + '\n', encoding='utf-8', newline='\n')
    print(path.relative_to(ROOT))


def main(arguments):
    os.environ['TZ'] = 'UTC'
    if len(arguments) == 3 and arguments[0] == 'parts' and arguments[2] in SYSTEMS:
        _, version, system = arguments
        content = sbom(version, system)
        write(ROOT / f'dist/NotepadEX-{version}-{system}.sbom.json', content)
        write(ROOT / f'build-info/{system}.json', info(system))
        if profile(system).is_file():
            packed = lzma.compress(profile(system).read_bytes(), preset=6)
            Path(ROOT, f'dist/NotepadEX-{version}-{system}.profile.xz').write_bytes(packed)
        print(f'{len(content["components"])} packages')
    elif len(arguments) == 2 and arguments[0] == 'statement':
        systems = {f.stem: json.loads(f.read_text(encoding='utf-8')) for f in sorted(Path(arguments[1]).rglob('*.json'))}
        made = {(s.pop('commit'), s.pop('tree')) for s in systems.values()}
        if len(made) != 1:
            sys.exit(f'error: the packages were built from {len(made)} different commits')
        commit, tree = made.pop()
        print(json.dumps({'commit': commit, 'tree': tree, 'systems': systems}))
    else:
        sys.exit(__doc__)


if __name__ == '__main__':
    main(sys.argv[1:])
