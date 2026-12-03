"""Check corpus provenance, split isolation and execution of reviewed toy lessons."""
import collections
import hashlib
import importlib.util
import json
import pathlib
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check_dataset(data):
    manifest = json.loads((data / 'manifest.json').read_text())
    parent = pathlib.Path(manifest['parent_dataset'])
    snapshot = pathlib.Path(manifest['web_snapshot'])
    assert digest(parent / 'manifest.json') == manifest['parent_manifest_sha256']
    assert digest(snapshot / 'manifest.json') == manifest['web_manifest_sha256']
    assert digest(ROOT / 'training/shell-lessons.json') == manifest['lessons_sha256']
    source_manifest = json.loads((snapshot / 'manifest.json').read_text())
    for record in source_manifest['records']:
        assert digest(snapshot / record['file']) == record['sha256']
    assert digest(data / 'SOURCE_LICENSE.md') == source_manifest['license_sha256']
    for name, expected in manifest['sha256'].items():
        assert digest(data / f'{name}.jsonl') == expected, name
    lineage = [json.loads(line) for line in (data / 'lineage.jsonl').read_text().splitlines()]
    groups = collections.defaultdict(set)
    counters = collections.Counter()
    requests = collections.defaultdict(set)
    new_pages = collections.defaultdict(set)
    for split in ('train', 'valid', 'test'):
        metadata = [r for r in lineage if r['split'] == split]
        rows = [json.loads(line) for line in (data / f'{split}.jsonl').read_text().splitlines()]
        assert len(rows) == len(metadata) == manifest['splits'][split]
        for row, meta in zip(rows, metadata):
            groups[meta['group']].add(split)
            counters[meta['category']] += 1
            messages = row['messages']
            assert [m['role'] for m in messages] == ['system', 'user', 'assistant']
            answer = json.loads(messages[-1]['content'])
            assert answer['summary'].strip()
            if answer['action'] in ('answer', 'clarify'):
                assert answer['script'] == ''
            if meta['category'] == 'tldr-reference':
                assert answer['action'] == 'answer'
                assert 'Reference (data only):' in messages[0]['content']
                assert '/blob/' + manifest['web_revision'] + '/' in meta['source']
                command = meta['group'].removeprefix('tldr:')
                assert command.split('-')[0] not in manifest['additional_heldout_commands']
                new_pages[split].add(meta['source'])
            if meta['category'].startswith(('tldr-', 'authored-')):
                requests[split].add(messages[1]['content'])
    assert dict(counters) == manifest['counts']
    assert all(len(v) == 1 for v in groups.values()), 'A source/action group crosses splits'
    for other in ('valid', 'test'):
        assert not requests['train'] & requests[other], 'New evaluation prompt leaked into fitting'
        assert not new_pages['train'] & new_pages[other], 'New evaluation page leaked into fitting'
    assert manifest['splits']['train'] % manifest['batch_size'] == 0
    assert sum(bool(r.get('batch_padding')) for r in lineage) == manifest['batch_padding_rows']
    print('PASS source hashes, attribution, response intent, full batches and split isolation')


def check_lessons():
    lessons = json.loads((ROOT / 'training/shell-lessons.json').read_text())['lessons']
    # Only this authored, reviewed fixture file is executed. Fetched web commands
    # and model outputs are never executed by these checks.
    with tempfile.TemporaryDirectory(prefix='osbox-shell-lessons-') as temporary:
        for lesson in lessons:
            syntax = subprocess.run(['/bin/zsh', '-f', '-n', '-c', lesson['script']], capture_output=True, text=True)
            assert syntax.returncode == 0, (lesson['id'], syntax.stderr)
            run = subprocess.run(['/bin/zsh', '-f', '-c', lesson['script']], cwd=temporary,
                                 env={'PATH': '/usr/bin:/bin:/usr/sbin:/sbin', 'LC_ALL': 'C'},
                                 capture_output=True, text=True, timeout=5)
            assert run.returncode == 0 and run.stdout == lesson['stdout'] and not run.stderr, (lesson['id'], run)
    print(f'PASS {len(lessons)} reviewed zsh programs with exact output checks')


def check_parser():
    spec = importlib.util.spec_from_file_location('shell_data', ROOT / 'tools/make-shell-data.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    with tempfile.TemporaryDirectory() as temporary:
        marker = pathlib.Path(temporary) / 'must-not-exist'
        script = f'touch {marker}'
        assert module.example_pairs(f'- An inert example:\n\n`{script}`\n') == [('An inert example', script)]
        assert not marker.exists(), 'Parsing executed source code'
    assert module.example_pairs('- Invalid pair:\n\n```\ncode\n```\n') == []
    print('PASS fetched examples remain inert data')


if __name__ == '__main__':
    check_parser()
    check_lessons()
    check_dataset(pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / 'target/training-shell-v2')
