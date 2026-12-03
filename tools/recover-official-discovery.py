"""Retry failed Apple pages and finish newly discovered links before fitting."""
import hashlib
import importlib.util
import json
import pathlib
import re
import time
import urllib.parse
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('official_collector', ROOT / 'tools/collect-official-apple.py')
collector = importlib.util.module_from_spec(spec)
spec.loader.exec_module(collector)
corpus = ROOT / 'target/apple-official-corpus'
path = corpus / 'manifest.json'
original = path.read_bytes()
manifest = json.loads(original)
code_hash = hashlib.sha256(pathlib.Path(__file__).read_bytes()).hexdigest()
if manifest.get('recovery'):
    assert manifest['recovery']['tool_sha256'] == code_hash, 'Preserve prior recovery evidence before changing its implementation.'
    assert not manifest['pending'], 'Recovery still has pending URLs.'
    print('Completed recovery already recorded; preserving the manifest.')
    raise SystemExit(0)
assert not manifest['pending'], 'Finish primary discovery before recovering failed pages.'
backup = corpus / 'discovery-initial-manifest.json'
assert not backup.exists(), 'Preserve the earlier recovery attempt before starting another.'
backup.write_bytes(original)
records = {r['source']: r for r in manifest['records']}
collector.PDF_RECORDS = {u: r for u, r in records.items() if r.get('format') == 'pdf' and 'error' not in r}
pending = {r['source']: r['category'] for r in manifest['failures']}
attempts = []
seen = set(records)
added_roots = set()


def include_macbook_guides(record):
    # Apple's model hubs also link bare guide roots, and newly introduced
    # MacBook families need not be in the collector's initial root list.
    for link in record.get('excluded_apple_links', []):
        parsed = urllib.parse.urlsplit(link['source'])
        match = re.match(r'^/guide/(macbook(?:-[a-z0-9]+)*)(?:/|$)', parsed.path)
        if parsed.hostname != 'support.apple.com' or not match:
            continue
        collector.GUIDES.add(match[1])
        added_roots.add(match[1])
        link['recovered_as'] = 'guide'
        link['reason'] = 'Included by recovery of observed MacBook guide roots'
        manifest['discovery_edges'].append({'source': link['source'], 'category': 'guide',
            'label': link['label'], 'discovered_from': record['source'], 'recovery': True})
        if link['source'] not in seen:
            pending[link['source']] = 'guide'


for record in records.values():
    include_macbook_guides(record)

# Apple's MacBook support landing page links this older Help-hosted handbook.
# Its public navigation file enumerates topics omitted by modern guide crawling.
legacy_prefix = 'https://help.apple.com/macbook/late-2018/en.lproj/'
legacy_navigation = legacy_prefix + 'navigation.json'
legacy_id = collector.sha(legacy_navigation.encode())
legacy_raw = corpus / 'raw' / (legacy_id + '.bin')
legacy_receipt = corpus / 'raw' / (legacy_id + '.json')
if legacy_raw.exists() and legacy_receipt.exists():
    raw = legacy_raw.read_bytes()
    receipt = json.loads(legacy_receipt.read_text())
    assert collector.sha(raw) == receipt['raw_sha256']
else:
    with urllib.request.urlopen(legacy_navigation, timeout=45) as response:
        assert response.geturl().startswith(legacy_prefix)
        raw = response.read(4 * 1024 * 1024 + 1)
        assert len(raw) <= 4 * 1024 * 1024
        receipt = {'acquisition': 'HTTPS', 'final_url': response.geturl(),
                   'raw_sha256': collector.sha(raw), 'fetched_utc': collector.stamp()}
    legacy_raw.write_bytes(raw)
    legacy_receipt.write_text(json.dumps(receipt, indent=2) + '\n')
navigation = json.loads(raw)
assert navigation['locale'] == 'en' and navigation['product'] == 'macbook'
records[legacy_navigation] = {'id': legacy_id[:24], 'source': legacy_navigation,
    'category': 'guide-index', 'format': 'json', **receipt,
    'raw_file': str(legacy_raw.relative_to(corpus)), 'training_eligible': False,
    'exclusion_reason': 'Navigation metadata; every listed English topic is collected separately.'}
seen.add(legacy_navigation)
legacy_topics = {}
for topic in navigation['topics'].values():
    url = collector.normalized_url(urllib.parse.urljoin(legacy_prefix, topic['href']))
    assert url and url.startswith(legacy_prefix) and url.endswith('.html')
    legacy_topics[url] = topic['name']
    if url not in seen:
        pending[url] = 'guide'
    manifest['discovery_edges'].append({'source': url, 'category': 'guide',
        'label': topic['name'], 'discovered_from': legacy_navigation, 'recovery': True})
while pending:
    if len(records) >= manifest['limits']['max_pages'] and any(u not in records for u in pending):
        break
    url = min(pending, key=lambda u: (collector.PRIORITY[pending[u]], u))
    kind = pending.pop(url)
    previous = records.get(url, {})
    record, links = collector.fetch((url, kind), corpus)
    if url in legacy_topics:
        record['guide_context'] = navigation['title'] + ' (' + navigation['version'] + ' edition)'
    attempts.append({'source': url, 'previous_error': previous.get('error'),
                     'error': record.get('error'), 'attempted_utc': collector.stamp()})
    records[url] = record
    seen.add(url)
    include_macbook_guides(record)
    manifest['discovery_edges'].extend(links)
    for link in links:
        target = link['source']
        if target not in seen:
            prior = pending.get(target)
            if prior is None or collector.PRIORITY[link['category']] < collector.PRIORITY[prior]:
                pending[target] = link['category']
    if record.get('error') == 'HTTP 429':
        pending[url] = kind
        manifest['http_rate_limit_encountered'] = True
        break
    print(json.dumps(attempts[-1]), flush=True)
    time.sleep(.25)
unique = {}
restored_short_content = []
for record in records.values():
    if (not record.get('training_eligible') and 'error' not in record
            and record.get('format') == 'html'
            and record['category'] not in {'model-index', 'model-hub'}
            and record.get('extraction_scope') != 'fallback'):
        text = (corpus / record['file']).read_text()
        if len([line for line in text.splitlines() if line.strip()]) >= 2:
            record['initial_training_eligible'] = False
            record['training_eligible'] = True
            record['eligibility_recovered_reason'] = 'Complete short article or glossary with recognized content boundaries'
            record.pop('exclusion_reason', None)
            restored_short_content.append(record['source'])
    record.pop('duplicate_of', None)
    if 'text_sha256' in record:
        if record['text_sha256'] in unique:
            record['duplicate_of'] = unique[record['text_sha256']]
        else:
            unique[record['text_sha256']] = record['id']
manifest.update(records=list(records.values()), pending=pending,
                failures=[r for r in records.values() if 'error' in r], unique_contents=len(unique))
manifest['crawl_complete_within_scope'] = not pending and not manifest['failures']
manifest['recovery'] = {'tool_sha256': code_hash, 'initial_manifest_sha256': hashlib.sha256(original).hexdigest(),
                        'finished_utc': collector.stamp(), 'attempts': attempts,
                        'additional_observed_macbook_guide_roots': sorted(added_roots),
                        'legacy_guide_navigation': legacy_navigation, 'legacy_guide_topics': len(legacy_topics),
                        'short_content_restored': restored_short_content}
temporary = corpus / 'recovered-manifest.tmp'
temporary.write_text(json.dumps(manifest, indent=2) + '\n')
temporary.replace(path)
(corpus / 'records.jsonl').write_text(''.join(json.dumps(r) + '\n' for r in records.values()))
(corpus / 'progress.json').write_text(json.dumps({'visited': len(records), 'queued': len(pending),
    'failures': len(manifest['failures']), 'updated_utc': collector.stamp(), 'recovery_complete': not pending}, indent=2) + '\n')
print(json.dumps({'recovery_attempts': len(attempts), 'pending': len(pending), 'failures': len(manifest['failures'])}))
assert not pending, 'Discovery remains incomplete; training has not started.'
