"""Inventory installed system commands and collect their local manuals for research.

Never runs the inventoried commands. Writes developer-only references and an
explicit missing-documentation report, not an unreviewed training dataset.
"""
import concurrent.futures
import hashlib
import json
import os
import pathlib
import re
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / 'target/native-command-docs'
SYSTEM_DIRS = ['/bin', '/sbin', '/usr/bin', '/usr/sbin']


def collect(item):
    name, paths = item
    record = {'command': name, 'paths': paths, 'manuals': []}
    if not re.fullmatch(r'[A-Za-z0-9_][A-Za-z0-9_.+-]*', name):
        record['error'] = 'Unsupported manual topic spelling'
        return record
    for section in ['1', '6', '8']:
        try:
            result = subprocess.run(['/usr/bin/man', '-M', '/usr/share/man', '-P', '/bin/cat', section, name],
                                    capture_output=True, text=True, errors='replace', timeout=10,
                                    env={**os.environ, 'MANWIDTH': '90', 'TERM': 'dumb'})
            if result.returncode != 0 or not result.stdout.strip():
                continue
            text = re.sub('.\x08', '', result.stdout)
            filename = f'{name}.{section}.txt'
            (OUT / filename).write_text(text)
            record['manuals'].append({'section': section, 'file': filename,
                                      'sha256': hashlib.sha256(text.encode()).hexdigest(),
                                      'bytes': len(text.encode())})
        except (subprocess.TimeoutExpired, OSError) as error:
            record.setdefault('errors', []).append(str(error))
    return record


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    inventory = {}
    for directory in SYSTEM_DIRS:
        for path in pathlib.Path(directory).iterdir():
            if path.is_file() and os.access(path, os.X_OK):
                inventory.setdefault(path.name, []).append(str(path))
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        records = list(pool.map(collect, sorted(inventory.items())))
    report = {'platform': subprocess.check_output(['/usr/bin/sw_vers', '-productVersion'], text=True).strip(),
              'source': 'Manuals already installed under /usr/share/man; commands themselves were not executed',
              'commands': len(records), 'with_manual': sum(bool(r['manuals']) for r in records),
              'without_manual': [r['command'] for r in records if not r['manuals']],
              'limitations': 'Inventory includes possible developer stubs. Shell builtins, app dictionaries and undocumented operations need separate sources. These references have not all been converted to training tasks or execution-tested.',
              'records': records}
    (OUT / 'manifest.json').write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps({k: report[k] for k in ['commands', 'with_manual']}))
    print(f'Full coverage and missing-manual report: {OUT / "manifest.json"}')


if __name__ == '__main__':
    main()
