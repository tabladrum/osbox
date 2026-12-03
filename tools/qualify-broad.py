"""Export a completed stage and require every regression counter to pass."""
import argparse
import hashlib
import json
import os
import pathlib
import shutil
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
RUN = ROOT/'target/broad-training-run'


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--stage', choices=['align', 'contrast', 'context', 'arguments', 'search', 'literals'], default='literals')
    parser.add_argument('--checkpoint', type=int)
    args = parser.parse_args()
    state = json.loads((RUN/f'{args.stage}-status.json').read_text())
    if state['status'] != 'complete':
        raise SystemExit(f"Stage is not complete: {state['status']}")
    command = [str(ROOT/'target/training-env/bin/python'), 'tools/train-broad.py', 'export', '--adapter-stage', args.stage]
    if args.checkpoint is not None: command += ['--checkpoint', str(args.checkpoint)]
    subprocess.run(command, cwd=ROOT, check=True)
    subprocess.run(['python3', 'tools/record-broad-model.py'], cwd=ROOT, check=True)
    label = args.stage if args.checkpoint is None else f'{args.stage}-checkpoint-{args.checkpoint}'
    destination = ROOT/'validation/broad-training'/f'{label}-candidate'
    destination.mkdir(parents=True, exist_ok=True)
    environment = {**os.environ, 'OSBOX_PLANNER_RUNTIME': str(ROOT/'target/llama-build/bin/llama-completion'),
                   'OSBOX_PLANNER_MODEL': str(ROOT/'target/osbox-broad.gguf')}
    results = {}
    for script, label, expected in [('planner_eval.py', 'planner', 15), ('planner_execution.py', 'files', 7),
                                    ('reported_requests.py', 'reported', 6), ('broad_tasks.py', 'broad', 30),
                                    ('planner_paths.py', 'paths', 24), ('planner_search.py', 'search', 36)]:
        report_path = destination/f'{label}.json'
        # A failed subprocess must not reuse stale evidence.
        report_path.unlink(missing_ok=True)
        process = subprocess.run(['python3', 'tests/'+script, 'target/release/osbox', str(report_path)],
                                 cwd=ROOT, env=environment)
        report = json.loads(report_path.read_text()) if report_path.exists() else {}
        results[label] = {'passed': report.get('passed', 0), 'total': report.get('total', 0),
                          'qualified': process.returncode == 0 and report.get('passed') == report.get('total') == expected}
    with (ROOT/'target/osbox-broad.gguf').open('rb') as stream:
        model_hash = hashlib.file_digest(stream, 'sha256').hexdigest()
    exported = json.loads((RUN/'export.json').read_text())
    assert model_hash == exported['sha256'], 'Model changed during qualification'
    qualified = all(r['qualified'] for r in results.values())
    summary = {'stage': args.stage, 'checkpoint_step': exported.get('checkpoint_step'), 'model_sha256': model_hash, 'suites': results,
               'all_regressions_passed': qualified, 'release_promoted': False,
               'limitations': 'Development regressions only; this does not establish complete macOS coverage.'}
    (destination/'summary.json').write_text(json.dumps(summary, indent=2)+'\n')
    shutil.copy2(ROOT/'target/planner-broad-provenance.json', destination/'provenance.json')
    shutil.copy2(RUN/'export.json', destination/'export.json')
    shutil.copy2(RUN/f'{args.stage}-status.json', destination/'stage.json')
    print(json.dumps(summary, indent=2), flush=True)
    return 0 if qualified else 1


if __name__ == '__main__':
    raise SystemExit(main())
