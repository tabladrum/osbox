"""Warm official guide caches without changing the primary discovery inventory."""
import argparse
import concurrent.futures
import importlib.util
import json
import os
import pathlib
import tempfile
import time
import urllib.parse

ROOT = pathlib.Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('collector', ROOT / 'tools/collect-official-apple.py')
collector = importlib.util.module_from_spec(spec)
spec.loader.exec_module(collector)
stage = ROOT / 'target/apple-guide-prefetch'
destination = ROOT / 'target/apple-official-corpus/raw'
for folder in ('raw', 'documents', 'pages'):
    (stage / folder).mkdir(parents=True, exist_ok=True)
families = {'macbook-air', 'macbook-pro', 'terminal'}
pending = {u for u in collector.SEEDS if '/guide/' in u and urllib.parse.urlsplit(u).path.split('/')[2] in families}
seen, records = set(), []
published = 0
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--primary-pid', type=int, required=True)
parser.add_argument('--max-pages', type=int, default=5000)
args = parser.parse_args()
primary_pid = args.primary_pid
print('Prefetch PID', os.getpid(), flush=True)
while pending and len(seen) < args.max_pages:
    try:
        os.kill(primary_pid, 0)
    except ProcessLookupError:
        break
    batch = sorted(pending)[:4]
    for url in batch:
        pending.remove(url)
        seen.add(url)
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        results = list(pool.map(lambda u: collector.fetch((u, 'guide'), stage), batch))
    for record, links in results:
        records.append(record)
        if record.get('error') == 'HTTP 429':
            raise RuntimeError('Rate limited; stopping optional prefetch.')
        if 'error' not in record:
            ident = collector.sha(record['source'].encode())
            raw = (stage / 'raw' / (ident + '.bin')).read_bytes()
            receipt = (stage / 'raw' / (ident + '.json')).read_bytes()
            assert collector.sha(raw) == record['raw_sha256']
            # Fully prepare each file, then publish without replacing any file
            # the main collector or redirect-cache worker already created.
            with tempfile.TemporaryDirectory(prefix='.guide-cache-', dir=destination) as temporary:
                temporary = pathlib.Path(temporary)
                (temporary / 'raw').write_bytes(raw)
                (temporary / 'receipt').write_bytes(receipt)
                try:
                    os.link(temporary / 'raw', destination / (ident + '.bin'))
                except FileExistsError:
                    pass
                else:
                    try:
                        os.link(temporary / 'receipt', destination / (ident + '.json'))
                    except FileExistsError:
                        pass
                    published += 1
        for link in links:
            parts = urllib.parse.urlsplit(link['source']).path.split('/')
            if len(parts) > 2 and parts[1] == 'guide' and parts[2] in families and link['source'] not in seen:
                pending.add(link['source'])
    print(json.dumps({'fetched': len(records), 'published': published, 'pending': len(pending),
                      'failures': sum('error' in r for r in records)}), flush=True)
    time.sleep(.25)
(stage / 'prefetch.json').write_text(json.dumps({'records': records, 'pending': sorted(pending),
    'published': published, 'scope': 'Optional prefetch only. The completed primary/recovery manifest determines training membership.'}, indent=2) + '\n')
