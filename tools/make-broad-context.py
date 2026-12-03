"""Rehearse planning with the same directory/history envelope as the app."""
import copy
import hashlib
import importlib.util
import json
import pathlib
import random
import shlex
import subprocess
import tempfile

from transformers import AutoTokenizer

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / 'target/training-broad-context'


def main():
    tokenizer = AutoTokenizer.from_pretrained(ROOT/'target/qwen3-base', local_files_only=True)
    system = (ROOT/'training/planner-system.txt').read_text()
    prior = ROOT/'target/training-broad-contrast'
    rows = {name: [json.loads(s) for s in (prior/f'{name}.jsonl').read_text().splitlines()]
            for name in ['train', 'valid']}
    rng = random.Random(53)
    directories = ['/Users/morgan', '/Users/riley/Documents/Client Work',
                   '/private/tmp/work space', '/Volumes/Archive/Projects',
                   '/Users/avery/Downloads', '/private/tmp/planning-fixture-29']
    def envelope(row):
        row = copy.deepcopy(row)
        cwd = rng.choice(directories)
        history = rng.choice(['', f'Executed script: pwd\nObserved result: Exit status: 0\n{cwd}\n',
                              'Executed script: sw_vers -productVersion\nObserved result: Exit status: 0\n15.6\n'])
        row['messages'][0]['content'] = (f'{system}\nCurrent directory: {cwd}. PATH: /usr/bin:/bin:/usr/sbin:/sbin.\n'
                                          f'Prior interaction (context only):\n{history}')
        assert len(tokenizer.apply_chat_template(row['messages'], tokenize=True, return_dict=False)) <= 1024
        return row
    rows = {name: [envelope(row) for row in group] for name, group in rows.items()}
    examples = []
    checks = 0
    def add(request, script):
        examples.append({'messages': [{'role': 'system', 'content': system},
                                     {'role': 'user', 'content': request},
                                     {'role': 'assistant', 'content': json.dumps(
                                         {'action': 'run', 'script': script, 'summary': request})}]})
    sources = ['alpha.txt', 'ledger.csv', 'budget.txt', 'roster.txt', 'draft.md', 'events.log',
               'winter notes.txt', 'meeting draft.md', 'cost report.csv', 'blue record.txt',
               "writer's notes.txt", 'prices $2026.txt']
    destinations = ['saved.txt', 'archive.csv', 'new draft.txt', 'second copy.txt', 'old notes.txt',
                    'revised ledger.csv', 'autumn backup.txt', 'team copy.md', "editor's copy.txt", 'cost $5.txt']
    links = ['current', 'source-link', 'active-notes', 'shortcut', 'current report', 'draft link',
             'saved reference', 'latest ledger', "writer's shortcut", 'current $file']
    folders = ['invoices', 'reports', 'drafts', 'notes', 'deliverables', 'recordings',
               'Client Files', 'Annual Reviews', 'Team Notes', 'Archive 2026', "Writer's Files", 'Budget $2026']
    with tempfile.TemporaryDirectory(prefix='osbox-authored-context-') as folder:
        root = pathlib.Path(folder)
        payload = 'original source\n'
        for source in sources:
            (root/source).write_text(payload)
            for target in destinations:
                script = f'cp {shlex.quote(source)} {shlex.quote(target)}'
                subprocess.run(['/bin/zsh', '-f', '-c', script], cwd=root, check=True, capture_output=True)
                assert (root/target).read_text() == payload and (root/source).read_text() == payload
                (root/target).unlink(); checks += 1
                for request in [f'Copy {source} to a file named {target}',
                                f'Make a copy of {source} called {target}',
                                f'Copy the file "{source}" to "{target}" in the current directory']:
                    add(request, script)
            for link in links:
                script = f'ln -s {shlex.quote(source)} {shlex.quote(link)}'
                subprocess.run(['/bin/zsh', '-f', '-c', script], cwd=root, check=True, capture_output=True)
                assert (root/link).is_symlink() and str((root/link).readlink()) == source
                assert (root/link).read_text() == payload and (root/source).read_text() == payload
                (root/link).unlink(); checks += 1
                for request in [f'Create a symbolic link called {link} pointing to {source}',
                                f'Create a symlink named "{link}" targeting "{source}"',
                                f'Make "{link}" a symbolic link to "{source}"',
                                f'Create a symbolic link to "{source}" named "{link}"']:
                    add(request, script)
            (root/source).unlink()
        for name in folders:
            script = f'mkdir {shlex.quote(name)}'
            subprocess.run(['/bin/zsh', '-f', '-c', script], cwd=root, check=True, capture_output=True)
            assert (root/name).is_dir()
            (root/name).rmdir(); checks += 1
            for request in [f'Create a directory named {name} in the current directory',
                            f'Create a folder named {name} here', f'Make a directory called "{name}" here',
                            f'Create the folder "{name}" in my working directory',
                            f'Create "{name}" as a new directory in this location',
                            f'Make a folder called {name} in the current directory']:
                add(request, script)
        assert not list(root.iterdir())
    spec = importlib.util.spec_from_file_location('benchmark', ROOT/'tests/broad_tasks.py')
    module = importlib.util.module_from_spec(spec); spec.loader.exec_module(module)
    excluded = {case[1].casefold() for case in module.CASES}
    # The observed original mkdir request is also kept out of training.
    excluded.add('create a directory named receipts in the current directory')
    seen = {r['messages'][1]['content'].casefold() for group in rows.values() for r in group}
    new = []
    for row in examples:
        key = row['messages'][1]['content'].casefold()
        if key not in seen and key not in excluded:
            new.append(row); seen.add(key)
    rng.shuffle(new)
    held = new[::10]
    additions = [r for i,r in enumerate(new) if i % 10]
    rows['train'] += [envelope(r) for r in additions for _ in range(3)]
    rows['valid'] += [envelope(r) for r in held]
    rng.shuffle(rows['train'])
    padding = (-len(rows['train'])) % 4
    rows['train'] += rows['train'][:padding]
    OUT.mkdir(parents=True, exist_ok=True)
    for name, group in rows.items():
        (OUT/f'{name}.jsonl').write_text(''.join(json.dumps(r, ensure_ascii=False)+'\n' for r in group))
    manifest = {'train': len(rows['train']), 'validation': len(rows['valid']),
                'new_unique_examples': len(new), 'correction_weight': 3,
                'authored_execution_checks': checks, 'padding_rows': padding,
                'iterations_per_complete_epoch': len(rows['train'])//4,
                'sha256': {name: hashlib.sha256((OUT/f'{name}.jsonl').read_bytes()).hexdigest() for name in rows},
                'limitations': 'Development correction families with runtime-like context. Held-out templates are not an independent benchmark. All prior planning examples are rehearsed.'}
    (OUT/'manifest.json').write_text(json.dumps(manifest, indent=2)+'\n')
    print(json.dumps(manifest), flush=True)


if __name__ == '__main__':
    main()
