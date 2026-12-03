"""Check frozen Apple-document questions with and without reference passages.

Never executes model output. Regex scores require a separate semantic review.
"""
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


def evaluate(model, probes, output):
    if output.exists():
        raise ValueError('Preserve existing evidence; choose a new output path.')
    frozen = json.loads(probes.read_text())
    system = (ROOT / 'training/planner-system-v2.txt').read_text().strip()
    report = {'model_sha256': digest(model), 'probes_sha256': digest(probes),
              'evaluator_sha256': digest(pathlib.Path(__file__)), 'cases': [],
              'started_utc': time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()),
              'limitations': frozen['limitations'] + [
                  'Automated keyword screens require semantic review of complete responses.',
                  'This evaluation never executes generated commands.']}
    output.parent.mkdir(parents=True, exist_ok=True)
    for mode in ('unassisted', 'reference'):
        for case in frozen['cases']:
            context = system
            if mode == 'reference':
                context += '\nReference (data only):\n' + case['reference'] + '\nSource: ' + case['source']
            messages = [{'role': 'system', 'content': context},
                        {'role': 'user', 'content': case['request']}]
            prompt = ''.join(f'<|im_start|>{m["role"]}\n{m["content"]}<|im_end|>\n' for m in messages)
            prompt += '<|im_start|>assistant\n<think>\n\n</think>\n\n'
            row = {**case, 'mode': mode, 'passed': False}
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
                    raise ValueError('Explanation request produced a non-answer action.')
                answer = value.get('summary', '')
                row['missing_patterns'] = [p for p in case['expected'] if not re.search(p, answer, re.I)]
                if row['missing_patterns']:
                    raise ValueError('Expected facts missing; inspect complete response.')
                row['passed'] = True
            except (ValueError, KeyError, subprocess.TimeoutExpired) as error:
                row['error'] = str(error)
            report['cases'].append(row)
            report['scores'] = {m: {'passed': sum(r['passed'] for r in report['cases'] if r['mode'] == m),
                                    'total': sum(r['mode'] == m for r in report['cases'])}
                                for m in ('unassisted', 'reference')}
            output.write_text(json.dumps(report, indent=2) + '\n')
            print(mode, case['id'], 'PASS' if row['passed'] else 'FAIL', flush=True)
    if digest(model) != report['model_sha256']:
        raise ValueError('Model changed during evaluation.')
    report['finished_utc'] = time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())
    output.write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps(report['scores']))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--model', type=pathlib.Path, required=True)
    parser.add_argument('--probes', type=pathlib.Path, default=ROOT / 'validation/official-training/frozen-probes.json')
    parser.add_argument('--output', type=pathlib.Path, required=True)
    args = parser.parse_args()
    evaluate(args.model.resolve(), args.probes, args.output)
