"""Collect exact license notices for the added compression dependencies."""
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parent.parent
metadata = json.loads(subprocess.check_output(['cargo', 'metadata', '--format-version', '1', '--locked'], cwd=ROOT, text=True))
names = {'flate2', 'crc32fast', 'miniz_oxide', 'adler2', 'simd-adler32', 'zlib-rs'}
sections = ['Additional dependency notices for offline reference decompression.']
for package in metadata['packages']:
    if package['name'] not in names:
        continue
    root = Path(package['manifest_path']).parent
    sections.append(f"\n{package['name']} {package['version']} — {package['license']}")
    for path in sorted(root.iterdir()):
        if path.is_file() and path.name.startswith(('LICENSE', 'COPYING')):
            sections.append(path.name+'\n'+path.read_text())
(ROOT/'target/reference-dependencies.txt').write_text('\n\n'.join(sections)+'\n')
