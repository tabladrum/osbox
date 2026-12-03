"""Train literal filename boundaries and ordinal field selection."""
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
OUT = ROOT/'target/training-broad-arguments'


def quote(value):
    return "'"+value.replace("'", "'\"'\"'")+"'"


def main():
    rng = random.Random(54)
    tokenizer = AutoTokenizer.from_pretrained(ROOT/'target/qwen3-base', local_files_only=True)
    prior = ROOT/'target/training-broad-context'
    prior_train = [json.loads(s) for s in (prior/'train.jsonl').read_text().splitlines()]
    valid = [json.loads(s) for s in (prior/'valid.jsonl').read_text().splitlines()]
    unique = list({r['messages'][1]['content']: r for r in prior_train}.values())
    rng.shuffle(unique)
    train = unique[:1600]
    # Use a consistent quoting style without changing shell expansion semantics.
    normalized = 0
    for row in train+valid:
        answer = json.loads(row['messages'][-1]['content'])
        script = answer.get('script', '')
        if script and not any(c in script for c in '$*?[;|\n><'):
            parts = shlex.split(script)
            if ((len(parts) == 3 and parts[0] in {'cp', 'mv'}) or
                (len(parts) == 4 and parts[:2] == ['ln', '-s']) or
                (len(parts) == 2 and parts[0] == 'mkdir')):
                answer['script'] = parts[0]+' '+ ' '.join(p if p.startswith('-') else quote(p) for p in parts[1:])
                row['messages'][-1]['content'] = json.dumps(answer)
                normalized += 1
    systems = [r['messages'][0]['content'] for r in prior_train]
    examples = []
    def add(request, script):
        examples.append({'messages': [{'role': 'system', 'content': rng.choice(systems)},
                                     {'role': 'user', 'content': request},
                                     {'role': 'assistant', 'content': json.dumps(
                                         {'action': 'run', 'script': script, 'summary': request})}]})
    sources = ['report.txt', 'agenda.md', 'data.csv', 'alpha.txt', 'final draft.txt', 'rough notes.txt',
               'project ledger.csv', 'pencil sketch.txt', 'project outline.csv', 'short sample.txt',
               'plain-list.txt', 'sample.log']
    targets = ['backup copy.csv', 'backup copy.md', 'saved file.txt', 'new backup.txt',
               'finished notes.txt', 'final sketch.txt', 'copied ledger.csv', 'latest.txt']
    links = ['current-link', 'quick-link', 'current outline', 'source shortcut',
             'saved-link', 'draft-shortcut', 'link-file', 'latest copy']
    checks = 0
    with tempfile.TemporaryDirectory(prefix='osbox-argument-recipes-') as folder:
        root = pathlib.Path(folder)
        for source in sources:
            (root/source).write_text('original\n')
            for target in targets:
                script = f'cp {quote(source)} {quote(target)}'
                subprocess.run(['/bin/zsh', '-f', '-c', script], cwd=root, check=True, capture_output=True)
                assert (root/source).read_text() == (root/target).read_text() == 'original\n'
                (root/target).unlink(); checks += 1
                for request in [f'Copy {source} to a file named {target}',
                                f'Make a copy of {source} called {target}',
                                f'Copy the file "{source}" to "{target}" in the current directory']:
                    add(request, script)
            for link in links:
                script = f'ln -s {quote(source)} {quote(link)}'
                subprocess.run(['/bin/zsh', '-f', '-c', script], cwd=root, check=True, capture_output=True)
                assert (root/link).is_symlink() and str((root/link).readlink()) == source
                assert (root/source).read_text() == (root/link).read_text() == 'original\n'
                (root/link).unlink(); checks += 1
                for request in [f'Make "{link}" a symbolic link to "{source}"',
                                f'Create a symbolic link called {link} pointing to {source}']:
                    add(request, script)
            (root/source).write_text('alpha,beta,gamma,delta,epsilon\nA,B,C,D,E\n')
            for field, ordinal in enumerate(['first', 'second', 'third', 'fourth'], 1):
                script = f"cut -d ',' -f {field} {quote(source)}"
                result = subprocess.run(['/bin/zsh', '-f', '-c', script], cwd=root, check=True, capture_output=True, text=True)
                assert result.stdout == ['alpha\nA\n', 'beta\nB\n', 'gamma\nC\n', 'delta\nD\n'][field-1]
                checks += 1
                for request in [f'Print the {ordinal} comma-separated field from each line of {source}',
                                f'Show column {field} of the comma-delimited file {source}',
                                f'Print the {ordinal} field of "{source}", using comma as the delimiter']:
                    add(request, script)
            (root/source).unlink()
        assert not list(root.iterdir())
    excluded = set()
    for name in ['broad_tasks', 'planner_paths']:
        spec = importlib.util.spec_from_file_location(name, ROOT/f'tests/{name}.py')
        module = importlib.util.module_from_spec(spec); spec.loader.exec_module(module)
        excluded.update(c[1 if name == 'broad_tasks' else 3].casefold() for c in module.CASES)
    existing = {r['messages'][1]['content'].casefold() for r in prior_train+valid}
    new = []
    for row in examples:
        request = row['messages'][1]['content'].casefold()
        if request not in excluded and request not in existing:
            new.append(row); existing.add(request)
    rng.shuffle(new)
    valid += new[::10]
    additions = [r for i,r in enumerate(new) if i % 10]
    train += [copy.deepcopy(r) for r in additions for _ in range(3)]
    rng.shuffle(train)
    padding = (-len(train)) % 4
    train += train[:padding]
    for row in train+valid:
        assert len(tokenizer.apply_chat_template(row['messages'], tokenize=True, return_dict=False)) <= 1024
    OUT.mkdir(parents=True, exist_ok=True)
    for name, rows in [('train',train), ('valid',valid)]:
        (OUT/f'{name}.jsonl').write_text(''.join(json.dumps(r, ensure_ascii=False)+'\n' for r in rows))
    manifest = {'train': len(train), 'validation': len(valid), 'rehearsal_unique_requests': 1600,
                'new_unique_examples': len(new), 'correction_weight': 3, 'normalized_path_examples': normalized,
                'authored_execution_checks': checks, 'padding_rows': padding,
                'iterations_per_complete_epoch': len(train)//4,
                'sha256': {name: hashlib.sha256((OUT/f'{name}.jsonl').read_bytes()).hexdigest() for name in ['train','valid']},
                'limitations': 'Development corrections to observed argument families; exact regression prompts excluded. Rehearses a seeded subset of prior requests, not the full prior corpus.'}
    (OUT/'manifest.json').write_text(json.dumps(manifest, indent=2)+'\n')
    print(json.dumps(manifest), flush=True)


if __name__ == '__main__':
    main()
