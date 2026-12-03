"""Verify that every audited source passage is actually present in fitting data."""
import collections
import hashlib
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
data = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / 'target/training-official-v1'
manifest = json.loads((data / 'manifest.json').read_text())


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


for name, expected in manifest['sha256'].items():
    assert digest(data / f'{name}.jsonl') == expected
assert digest(data / 'coverage.json') == manifest['official_coverage_sha256']
source_manifest = pathlib.Path(manifest['official_corpus']) / 'manifest.json'
assert digest(source_manifest) == manifest['official_manifest_sha256']
inventory = json.loads(source_manifest.read_text())
assert not inventory['pending'], 'Inventory still has pending work'
coverage = json.loads((data / 'coverage.json').read_text())
by_url = {r['source']: r for r in inventory['records']}
assert len(by_url) == len(inventory['records']), 'Duplicate source identities in inventory'
covered_urls = [r['source'] for r in coverage['covered']]
excluded_urls = [r['source'] for r in coverage['excluded']]
assert len(set(covered_urls + excluded_urls)) == len(covered_urls + excluded_urls)
assert set(covered_urls + excluded_urls) == set(by_url), 'Inventory source disappeared from coverage accounting'
assert set(covered_urls) == {u for u, r in by_url.items() if r.get('training_eligible')}, 'Eligible source missing from training coverage'
assert coverage['discovery_failures'] == inventory['failures']
documents = {}
for record in coverage['covered']:
    if 'alias_of' in record:
        continue
    path = data / 'source-text' / (record['id'] + '.txt')
    assert digest(path) == record['content_sha256']
    documents[record['source']] = (record, path.read_text())
for record in coverage['covered']:
    if 'alias_of' in record:
        primary, _ = documents[record['alias_of']]
        assert record['content_sha256'] == primary['content_sha256'], 'Alias does not match its training text'
lineage = [json.loads(line) for line in (data / 'lineage.jsonl').read_text().splitlines()]
intervals = collections.defaultdict(list)
counts = collections.Counter()
frozen = json.loads((ROOT / 'validation/official-training/frozen-probes.json').read_text())
assert digest(ROOT / 'validation/official-training/frozen-probes.json') == manifest['official_probes_sha256']
assert digest(ROOT / 'tools/evaluate-official.py') == manifest['official_evaluator_sha256']
assert digest(pathlib.Path(__file__)) == manifest['official_data_validator_sha256']
evaluation_requests = {r['request'].strip().casefold() for r in frozen['cases']}
for split in ('train', 'valid'):
    metadata = [row for row in lineage if row['split'] == split]
    rows = [json.loads(line) for line in (data / f'{split}.jsonl').read_text().splitlines()]
    assert len(rows) == len(metadata) == manifest['splits'][split]
    for row, meta in zip(rows, metadata):
        if split == 'train':
            assert row['messages'][1]['content'].strip().casefold() not in evaluation_requests, 'Frozen evaluation request leaked into training'
        counts[meta['category']] += 1
        if meta['category'].startswith('official-document-'):
            assert split == 'train'
            source, text = documents[meta['source']]
            target = json.loads(row['messages'][-1]['content'])
            assert target['action'] == 'answer' and target['script'] == ''
            assert target['summary'] == text[meta['char_start']:meta['char_end']], 'Training target differs from source passage'
            assert meta['source'] in row['messages'][0]['content'], 'Source/version context was lost'
            if not meta.get('batch_padding'):
                intervals[meta['source']].append([meta['char_start'], meta['char_end']])
assert dict(counts) == manifest['counts']
for url, (record, text) in documents.items():
    actual = sorted(intervals[url])
    assert actual == record['intervals']
    assert actual[0][0] == 0 and actual[-1][1] == len(text)
    assert all(left[1] == right[0] for left, right in zip(actual, actual[1:])), 'Source text has a coverage gap'
assert manifest['splits']['train'] % 4 == 0
assert len(documents) == manifest['official_unique_texts']
print(f'PASS {len(documents)} unique official texts: complete passage coverage, source/version attribution, hashes and answer-only targets')
