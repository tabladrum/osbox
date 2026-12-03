"""Fetch a pinned, attributed tldr snapshot without executing its examples."""
import argparse
import hashlib
import io
import json
import os
import pathlib
import re
import tarfile
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
REVISION = 'e7537ea18473eb5ee461776f1f5beaebf06e0954'
SYSTEM_DIRS = ('/bin', '/sbin', '/usr/bin', '/usr/sbin')
BUILTINS = {'alias', 'bg', 'cd', 'command', 'eval', 'exec', 'exit', 'export',
            'fg', 'history', 'jobs', 'read', 'source', 'type', 'ulimit', 'umask',
            'unalias', 'unset', 'wait', 'zmodload'}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def fetch_snapshot(destination, revision=REVISION):
    if destination.exists():
        raise ValueError('Snapshot already exists; choose a new output directory.')
    if not re.fullmatch(r'[0-9a-f]{40}', revision):
        raise ValueError('Use an immutable 40-character Git revision.')
    url = f'https://codeload.github.com/tldr-pages/tldr/tar.gz/{revision}'
    with urllib.request.urlopen(url, timeout=90) as response:
        archive = response.read(64 * 1024 * 1024 + 1)
    if len(archive) > 64 * 1024 * 1024:
        raise ValueError('Archive exceeds 64 MiB limit.')
    installed = sorted({p.name for directory in SYSTEM_DIRS
                        for p in pathlib.Path(directory).iterdir()
                        if p.is_file() and os.access(p, os.X_OK)})
    available = set(installed) | BUILTINS
    pages, excluded, license_text = {}, [], None
    with tarfile.open(fileobj=io.BytesIO(archive), mode='r:gz') as source:
        for member in source:
            parts = pathlib.PurePosixPath(member.name).parts
            if not member.isfile() or member.size > 1024 * 1024:
                continue
            if len(parts) == 2 and parts[-1] == 'LICENSE.md':
                license_text = source.extractfile(member).read()
            if len(parts) != 4 or parts[1] != 'pages' or parts[2] not in ('osx', 'common'):
                continue
            name = pathlib.PurePosixPath(parts[-1]).stem
            if not parts[-1].endswith('.md') or not re.fullmatch(r'[A-Za-z0-9_.+-]+', name):
                continue
            # Hyphenated subcommand pages are retained only for an installed root.
            if name.split('-')[0] not in available and name not in available:
                excluded.append({'page': '/'.join(parts[1:]), 'reason': 'root command not in native inventory'})
                continue
            key = '/'.join(parts[1:])
            pages[key] = source.extractfile(member).read()
    if not pages or not license_text or b'Creative Commons Attribution 4.0' not in license_text:
        raise ValueError('Missing pages or expected attribution license.')
    destination.mkdir(parents=True, exist_ok=False)
    (destination / 'LICENSE.md').write_bytes(license_text)
    records = []
    for name, content in sorted(pages.items()):
        path = destination / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)
        records.append({'file': name, 'sha256': sha(content), 'bytes': len(content),
                        'platform': pathlib.PurePosixPath(name).parent.name,
                        'command': pathlib.PurePosixPath(name).stem,
                        'url': f'https://github.com/tldr-pages/tldr/blob/{revision}/{name}'})
    manifest = {'revision': revision, 'archive_url': url, 'archive_sha256': sha(archive),
                'license': 'CC-BY-4.0', 'license_sha256': sha(license_text),
                'attribution': 'tldr-pages team and contributors, https://github.com/tldr-pages/tldr',
                'records': records, 'excluded': excluded, 'native_commands': installed,
                'collector_sha256': sha(pathlib.Path(__file__).read_bytes()),
                'limitations': ['Only English osx/common pages with an installed command root or selected shell builtin.',
                                'Presence in /usr/bin may be a developer stub; availability does not validate options.',
                                'Common pages may describe GNU or optional features; examples are reference data, not approved actions.',
                                'Commands and scripts in fetched content were never executed.']}
    (destination / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    print(json.dumps({'pages': len(records), 'excluded': len(excluded), 'revision': revision}))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=pathlib.Path, default=ROOT / 'target/tldr-macos')
    parser.add_argument('--revision', default=REVISION)
    args = parser.parse_args()
    fetch_snapshot(args.output, args.revision)
