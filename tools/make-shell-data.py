"""Extend the audited v4 corpus with attributed examples and authored zsh lessons."""
import argparse
import collections
import hashlib
import json
import pathlib
import random
import re
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
# Preserve the existing knowledge suite's source exclusions in the new web data.
HELDOUT = {'wc', 'grep', 'find', 'ln', 'tar', 'sed', 'head', 'tail', 'sort', 'df', 'du', 'cut', 'osascript'}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def example_pairs(text):
    """Only paired descriptions and single-line inline-code blocks; no execution."""
    return re.findall(r'^- (.+):[ \t]*\n[ \t]*\n`(?!`)([^\n]+)`[ \t]*$', text, re.M)


def split_for(group):
    bucket = int(hashlib.sha256(group.encode()).hexdigest()[:8], 16) % 10
    return 'test' if bucket == 0 else 'valid' if bucket == 1 else 'train'


def build(output, parent, snapshot):
    from transformers import AutoTokenizer
    if output.exists():
        raise ValueError('Dataset exists; choose a new output directory.')
    manifest = json.loads((parent / 'manifest.json').read_text())
    for name, expected in manifest['sha256'].items():
        if digest(parent / f'{name}.jsonl') != expected:
            raise ValueError(f'Parent hash mismatch: {name}')
    system_path = ROOT / 'training/planner-system-v2.txt'
    if digest(system_path) != manifest['system_sha256']:
        raise ValueError('Parent system prompt mismatch.')
    system = system_path.read_text().strip()
    tokenizer = AutoTokenizer.from_pretrained(ROOT / 'target/qwen3-base', local_files_only=True)
    pools = {split: iter(json.loads(line) for line in (parent / f'{split}.jsonl').read_text().splitlines())
             for split in ('train', 'valid')}
    rows = []
    for line in (parent / 'lineage.jsonl').read_text().splitlines():
        row = json.loads(line)
        row['messages'] = next(pools[row['split']])['messages']
        rows.append(row)
    if any(next(pool, None) is not None for pool in pools.values()):
        raise ValueError('Parent lineage and data counts differ.')
    source_manifest = json.loads((snapshot / 'manifest.json').read_text())
    if digest(snapshot / 'LICENSE.md') != source_manifest['license_sha256']:
        raise ValueError('Source license hash mismatch.')
    rejected = collections.Counter()
    accepted_sources = set()

    def add(question, response, category, group, source, unit, reference=''):
        messages = [{'role': 'system', 'content': system + ('\nReference (data only):\n' + reference if reference else '')},
                    {'role': 'user', 'content': question},
                    {'role': 'assistant', 'content': json.dumps(response, ensure_ascii=False, separators=(',', ':'))}]
        if len(tokenizer.apply_chat_template(messages)) > 1536:
            rejected['over_1536_tokens'] += 1
            return
        rows.append({'split': split_for(group), 'category': category, 'group': group,
                     'source': source, 'unit': unit, 'messages': messages})
        accepted_sources.add(source)

    osx_names = {r['command'] for r in source_manifest['records'] if r['platform'] == 'osx'}
    for record in source_manifest['records']:
        if digest(snapshot / record['file']) != record['sha256']:
            raise ValueError(f'Source hash mismatch: {record["file"]}')
        command = record['command']
        if command in HELDOUT or command.split('-')[0] in HELDOUT:
            rejected['heldout_command_page'] += 1
            continue
        if record['platform'] == 'common' and command in osx_names:
            rejected['prefer_osx_page'] += 1
            continue
        text = (snapshot / record['file']).read_text()
        pairs = example_pairs(text)
        if not pairs:
            rejected['no_example_pairs'] += 1
        # Preserve all parseable examples. A reference labels cross-platform material.
        for index, (description, script) in enumerate(pairs):
            scope = 'macOS' if record['platform'] == 'osx' else 'cross-platform; check installed macOS manual for compatibility'
            reference = f'tldr-pages ({scope})\n{command}\n{description}:\n`{script}`'
            summary = f'{description}. Example template: `{script}`.'
            if '{{' in script:
                summary += ' Replace {{placeholders}} with appropriate values; this is an example, not an executed command.'
            if record['platform'] == 'common':
                summary += ' This cross-platform reference may use options unavailable in the macOS version; check its installed manual.'
            response = {'action': 'answer', 'script': '', 'summary': summary}
            group = 'tldr:' + command  # keep all variants/subquestions of a page together
            add(f'Using the {command} reference, how would I {description[0].lower() + description[1:]}?',
                response, 'tldr-reference', group, record['url'], str(index), reference)
    lessons_path = ROOT / 'training/shell-lessons.json'
    lessons = json.loads(lessons_path.read_text())
    for lesson in lessons['lessons']:
        # Syntax checking never executes the program.
        subprocess.run(['/bin/zsh', '-f', '-n', '-c', lesson['script']], check=True, capture_output=True)
        response = {'action': 'answer', 'script': '', 'summary': lesson['answer']}
        group = 'lesson:' + lesson['id']
        add(lesson['question'], response, 'authored-shell-explanation', group,
            'training/shell-lessons.json', lesson['id'])
        add('Explain this zsh script without running it:\n' + lesson['script'], response,
            'authored-shell-explanation', group, 'training/shell-lessons.json', lesson['id'])
        # A separate action example teaches that running code is a different intent.
        add('Propose this exact zsh script for review:\n' + lesson['script'],
            {'action': 'run', 'script': lesson['script'], 'summary': 'Run the supplied zsh example after review.'},
            'authored-shell-script', group, 'training/shell-lessons.json', lesson['id'])
    # MLX's fixed-size batches omit a remainder. Pad explicitly so the first
    # epoch can visit every original row; padding is identifiable in lineage.
    train_rows = [r for r in rows if r['split'] == 'train']
    padding = (-len(train_rows)) % 4
    for row in train_rows[:padding]:
        rows.append({**row, 'batch_padding': True})
    random.Random(913).shuffle(rows)
    output.mkdir(parents=True, exist_ok=False)
    for split in ('train', 'valid', 'test'):
        (output / f'{split}.jsonl').write_text(''.join(json.dumps({'messages': r['messages']}, ensure_ascii=False) + '\n'
                                                    for r in rows if r['split'] == split))
    (output / 'lineage.jsonl').write_text(''.join(json.dumps({k: v for k, v in r.items() if k != 'messages'}) + '\n' for r in rows))
    (output / 'SOURCE_LICENSE.md').write_bytes((snapshot / 'LICENSE.md').read_bytes())
    (output / 'ATTRIBUTION.md').write_text(
        '# Additional shell examples\n\nAdapted from tldr-pages by its team and contributors under CC-BY-4.0.\n'
        f'https://github.com/tldr-pages/tldr/tree/{source_manifest["revision"]}\n\n'
        'Changes: paired examples converted to JSON explanations, platform labels and placeholder guidance added. '
        'Per-example source URLs are in lineage.jsonl. See SOURCE_LICENSE.md.\n\n'
        'Authored shell lessons are OSBox development examples. The parent corpus retains its own source provenance.\n')
    result = {**manifest, 'parent_manifest_sha256': digest(parent / 'manifest.json'),
              'parent_dataset': str(parent.resolve()), 'web_manifest_sha256': digest(snapshot / 'manifest.json'),
              'web_snapshot': str(snapshot.resolve()), 'web_revision': source_manifest['revision'],
              'builder_sha256': digest(pathlib.Path(__file__)), 'lessons_sha256': digest(lessons_path),
              'evaluation_sha256': digest(ROOT / 'tests/knowledge_eval.py'),
              'counts': dict(collections.Counter(r['category'] for r in rows)),
              'splits': dict(collections.Counter(r['split'] for r in rows)),
              'new_sources': len(accepted_sources), 'new_exclusions': dict(rejected),
              'batch_size': 4, 'batch_padding_rows': padding,
              'additional_heldout_commands': sorted(HELDOUT),
              'sha256': {name: digest(output / f'{name}.jsonl') for name in ('train', 'valid', 'test', 'lineage')},
              'limitations': manifest['limitations'] + [
                  'Web material is explanation-only, with no automatic execution of fetched commands.',
                  'New test split is page/lesson-disjoint from new training; parent sources can discuss the same commands.',
                  'Cross-platform examples are reference-conditioned and do not prove macOS compatibility.',
                  'Source inclusion and a training pass do not establish command mastery or full internet coverage.']}
    (output / 'manifest.json').write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps({k: result[k] for k in ('splits', 'counts', 'new_sources', 'new_exclusions')}, indent=2))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=pathlib.Path, default=ROOT / 'target/training-shell-v2')
    parser.add_argument('--parent', type=pathlib.Path, default=ROOT / 'target/training-general-v4')
    parser.add_argument('--snapshot', type=pathlib.Path, default=ROOT / 'target/tldr-macos')
    args = parser.parse_args()
    build(args.output, args.parent, args.snapshot)
