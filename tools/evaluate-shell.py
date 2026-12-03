"""Frozen new-web examples and unassisted concepts; never executes model output."""
import argparse
import hashlib
import json
import pathlib
import re
import subprocess
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def probes(data):
    manifest = json.loads((data / 'manifest.json').read_text())
    for name in ('train', 'valid', 'test', 'lineage'):
        if digest(data / f'{name}.jsonl') != manifest['sha256'][name]:
            raise ValueError(f'Dataset hash mismatch: {name}')
    lineage = [json.loads(line) for line in (data / 'lineage.jsonl').read_text().splitlines()]
    test = [json.loads(line) for line in (data / 'test.jsonl').read_text().splitlines()]
    metadata = [row for row in lineage if row['split'] == 'test']
    if len(test) != len(metadata):
        raise ValueError('Mismatched test data and lineage.')
    choices = {'osx': {}, 'common': {}}
    for row, meta in zip(test, metadata):
        if meta['category'] != 'tldr-reference':
            continue
        platform = 'osx' if '/osx/' in meta['source'] else 'common'
        choices[platform].setdefault(meta['group'], (row, meta))
    result = []
    for platform in ('osx', 'common'):
        for group in sorted(choices[platform], key=lambda x: hashlib.sha256(x.encode()).hexdigest())[:12]:
            row, meta = choices[platform][group]
            messages = row['messages']
            target = json.loads(messages[-1]['content'])
            example = target['summary'].split('Example template: `', 1)[1].rsplit('`.', 1)[0]
            result.append({'id': meta['group'], 'category': 'web-reference', 'source': meta['source'],
                           'messages': messages[:-1], 'expected_example': example, 'target': target})
    system = (ROOT / 'training/planner-system-v2.txt').read_text().strip()
    concepts = json.loads((ROOT / 'tests/shell_concept_cases.json').read_text())
    training_requests = {json.loads(line)['messages'][1]['content'].strip().casefold()
                         for line in (data / 'train.jsonl').read_text().splitlines()}
    for case in concepts:
        if case['request'].strip().casefold() in training_requests:
            raise ValueError('Evaluation request is present in fitting: ' + case['id'])
        result.append({**case, 'category': 'unassisted-concept', 'messages': [
            {'role': 'system', 'content': system}, {'role': 'user', 'content': case['request']}]})
    return result


def evaluate(model, data, output):
    if output.exists():
        raise ValueError('Preserve existing evidence; choose a new output path.')
    cases = probes(data)
    output.parent.mkdir(parents=True, exist_ok=True)
    report = {'model_sha256': digest(model), 'dataset_manifest_sha256': digest(data / 'manifest.json'),
              'suite_sha256': digest(pathlib.Path(__file__)),
              'concepts_sha256': digest(ROOT / 'tests/shell_concept_cases.json'),
              'started_utc': time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()), 'cases': [],
              'limitations': ['Automated checks screen answers; separate semantic review is required.',
                             'New web test pages were excluded from fitting; parent manuals can cover the same commands.',
                             'Reference copying does not measure unassisted recall or successful command execution.']}
    for case in cases:
        prompt = ''.join(f'<|im_start|>{m["role"]}\n{m["content"]}<|im_end|>\n' for m in case['messages'])
        prompt += '<|im_start|>assistant\n<think>\n\n</think>\n\n'
        row = {**case, 'passed': False}
        try:
            with tempfile.NamedTemporaryFile(mode='w') as source:
                source.write(prompt)
                source.flush()
                run = subprocess.run([str(ROOT / 'target/llama-build/bin/llama-completion'),
                                      '-m', str(model), '-f', source.name, '-n', '1024', '-c', '4096',
                                      '--temp', '0', '--seed', '42', '--no-conversation', '--no-display-prompt',
                                      '--simple-io', '--no-perf', '--verbosity', '0', '--log-colors', 'off',
                                      '--offline', '--no-warmup', '--json-schema',
                                      (ROOT / 'training/planner-schema-v2.json').read_text()],
                                     capture_output=True, text=True, timeout=130)
            row['response'] = run.stdout
            if run.returncode:
                raise ValueError(run.stderr[-1000:])
            value, _ = json.JSONDecoder().raw_decode(run.stdout[run.stdout.index('{'):])
            row['decoded'] = value
            if value.get('action') != 'answer' or value.get('script') != '':
                raise ValueError('An explanation request produced a non-answer action.')
            answer = value.get('summary', '')
            if case['category'] == 'web-reference':
                if case['expected_example'] not in answer:
                    raise ValueError('Did not preserve the reference example exactly; review meaning separately.')
            elif not all(re.search(pattern, answer, re.I) for pattern in case['expected']):
                raise ValueError('Missing expected concept; semantic review required.')
            row['passed'] = True
        except (ValueError, KeyError, subprocess.TimeoutExpired) as error:
            row['error'] = str(error)
        report['cases'].append(row)
        report['passed'] = sum(r['passed'] for r in report['cases'])
        report['total'] = len(report['cases'])
        output.write_text(json.dumps(report, indent=2) + '\n')
        print(case['id'], 'PASS' if row['passed'] else 'FAIL', flush=True)
    if digest(model) != report['model_sha256']:
        raise ValueError('Model changed during evaluation.')
    report['finished_utc'] = time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())
    output.write_text(json.dumps(report, indent=2) + '\n')
    print(f'Automated screen: {report["passed"]}/{report["total"]}; semantic review still required.')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--model', type=pathlib.Path, required=True)
    parser.add_argument('--data', type=pathlib.Path, default=ROOT / 'target/training-shell-v2')
    parser.add_argument('--output', type=pathlib.Path, required=True)
    args = parser.parse_args()
    evaluate(args.model.resolve(), args.data, args.output)
