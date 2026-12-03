"""Integrity checks for source grouping, held-out probes and answer/action labels."""
import collections
import hashlib
import importlib.util
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
DATA = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT/'target/training-general-v2'
manifest = json.loads((DATA/'manifest.json').read_text())
lineage = [json.loads(line) for line in (DATA/'lineage.jsonl').read_text().splitlines()]
assert hashlib.sha256((DATA/'lineage.jsonl').read_bytes()).hexdigest() == manifest['sha256']['lineage']
sources = json.loads((ROOT/'target/macos-corpus-clean/manifest.json').read_text())['records']
source_hashes = {row['source']:row['text_sha256'] for row in sources}
suite = ROOT/'tests/knowledge_eval.py'
if hashlib.sha256(suite.read_bytes()).hexdigest() != manifest['evaluation_sha256']:
    suite = ROOT/'tests/knowledge_eval_v1.py'
assert hashlib.sha256(suite.read_bytes()).hexdigest() == manifest['evaluation_sha256']
spec = importlib.util.spec_from_file_location('knowledge_eval',suite)
evaluation = importlib.util.module_from_spec(spec)
spec.loader.exec_module(evaluation)
heldout = {' '.join(r['request'].split()).casefold() for r in evaluation.cases()}
groups = collections.defaultdict(set)
counts = collections.Counter()
responses = collections.Counter()
for row in lineage:
    groups[row['group']].add(row['split'])
    counts[row['category']] += 1
    if row['category'] != 'action-rehearsal':
        assert row['group'] not in manifest['heldout_sources'], row
        assert source_hashes[row['source']] not in manifest['heldout_text_sha256'], row
    elif manifest.get('action_source_stages') == ['literals']:
        assert row['source'] == 'target/training-broad-literals/train.jsonl', row
    if row['category'].startswith('api-'):
        assert row['unit'].split(':')[0] not in manifest['heldout_api_commands'], row
assert all(len(splits) == 1 for splits in groups.values()), 'Source or exact action crosses splits'
assert dict(counts) == manifest['counts']
for split in ['train','valid']:
    path = DATA/f'{split}.jsonl'
    assert hashlib.sha256(path.read_bytes()).hexdigest() == manifest['sha256'][split]
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    assert len(rows) == manifest['splits'][split]
    assert len(rows) == sum(r['split'] == split for r in lineage)
    for row in rows:
        messages = row['messages']
        assert ' '.join(messages[1]['content'].split()).casefold() not in heldout
        response = json.loads(messages[-1]['content'])
        responses[response['action']] += 1
        assert response['summary'].strip()
        if response['action'] in ('answer','clarify'):
            assert response['script'] == ''
        elif response['action'] == 'exec':
            assert isinstance(response['argv'],list) and response['argv']
        else:
            assert response['action'] == 'run' and response['script'].strip()
if 'clarification_rehearsal_weight' in manifest:
    assert responses['clarify'] >= 100, 'Clarification examples were accidentally collapsed'
print('PASS data hashes, held-out requests/API units, source/action split isolation and response fields')
