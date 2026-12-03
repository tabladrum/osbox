"""Compare isolated general candidates using knowledge and existing task suites."""
import argparse
import hashlib
import json
import os
import pathlib
import subprocess
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
SUITES = [('planner_eval.py','planner',15), ('planner_execution.py','files',7),
          ('reported_requests.py','reported',6), ('broad_tasks.py','broad',30),
          ('planner_paths.py','paths',24), ('planner_search.py','search',36)]


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--model', type=pathlib.Path, required=True)
    parser.add_argument('--output', type=pathlib.Path, required=True)
    parser.add_argument('--engine', type=pathlib.Path, default=ROOT/'target/debug/osbox')
    parser.add_argument('--suite', choices=['all','knowledge','actions'], default='all')
    args = parser.parse_args()
    args.model = args.model.resolve()
    args.output.mkdir(parents=True, exist_ok=False)
    environment = dict(os.environ, OSBOX_PLANNER_PROTOCOL='2', OSBOX_PLANNER_MODEL=str(args.model),
                       OSBOX_PLANNER_RUNTIME=str(ROOT/'target/llama-build/bin/llama-completion'))
    report = {'started_utc':time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()),
              'model_sha256':digest(args.model), 'model_bytes':args.model.stat().st_size,
              'engine_sha256':digest(args.engine), 'protocol':2, 'results':{},
              'release_promoted':False,
              'limitations':['Authored development tests, not independent proof of full macOS support.',
                             'Knowledge text checks require separate semantic review.',
                             'Action fixtures overlap the development distribution; held-out knowledge is separate.']}
    checks = []
    if args.suite in ('all','knowledge'):
        for label, flags, total in [('knowledge-reference',[],25),('knowledge-unassisted',['--without-reference'],15)]:
            checks.append((label, ['python3','tests/knowledge_eval.py','--model',str(args.model),
                                  '--output',str(args.output/f'{label}.json'), *flags],total))
    if args.suite in ('all','actions'):
        for script, label, total in SUITES:
            checks.append((label,['python3','tests/'+script,str(args.engine),str(args.output/f'{label}.json')],total))
    for label, command, expected in checks:
        print('Evaluating', label, flush=True)
        with (args.output/f'{label}.log').open('w') as log:
            run = subprocess.run(command,cwd=ROOT,env=environment,stdout=log,stderr=subprocess.STDOUT)
        path = args.output/f'{label}.json'
        evidence = json.loads(path.read_text()) if path.exists() else {}
        result = {'passed':evidence.get('passed',0),'total':evidence.get('total',0),
                  'expected_total':expected,'exit_code':run.returncode,
                  'all_checks_passed':run.returncode == 0 and evidence.get('passed') == evidence.get('total') == expected}
        report['results'][label] = result
        print(label, json.dumps(result),flush=True)
        (args.output/'summary.json').write_text(json.dumps(report,indent=2)+'\n')
    assert digest(args.model) == report['model_sha256'], 'Model changed during evaluation'
    report['all_automated_checks_passed'] = all(r['all_checks_passed'] for r in report['results'].values())
    report['finished_utc'] = time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime())
    (args.output/'summary.json').write_text(json.dumps(report,indent=2)+'\n')
    return 0 if report['all_automated_checks_passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
