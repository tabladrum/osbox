#!/usr/bin/env python3
"""Create or verify the common, relocatable runtime's file manifest."""
import argparse
import hashlib
import json
from pathlib import Path
import plistlib


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['create', 'verify'])
    parser.add_argument('runtime', type=Path)
    args = parser.parse_args()
    runtime = args.runtime.resolve()
    manifest = runtime / 'Resources/runtime.json'
    if args.command == 'create':
        version = plistlib.loads(Path('packaging/Info.plist').read_bytes())['CFBundleShortVersionString']
        files = {str(path.relative_to(runtime)): digest(path)
                 for directory in ['MacOS', 'Resources']
                 for path in sorted((runtime/directory).rglob('*')) if path.is_file() and path != manifest}
        required = ['MacOS/osbox', 'MacOS/osbox-train', 'MacOS/osbox-infer',
                    'MacOS/osbox-pim', 'Resources/intent.bin']
        assert all(name in files for name in required), 'Incomplete runtime'
        report = dict(format_version=1, version=version, architecture='arm64', minimum_macos='14.0',
                      stdio_protocol=1, files=files)
        manifest.write_text(json.dumps(report, indent=2, sort_keys=True)+'\n')
    report = json.loads(manifest.read_text())
    assert report['format_version'] == 1
    for name, expected in report['files'].items():
        path = Path(name)
        assert not path.is_absolute() and '..' not in path.parts, name
        assert (runtime/path).is_file() and digest(runtime/path) == expected, name
    print(f"Verified runtime {report['version']}: {len(report['files'])} shared files")


if __name__ == '__main__':
    main()
