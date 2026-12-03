"""Wait for the active documentation pass, then align, export and qualify.

Runs no model-generated command outside the test harnesses' reviewed sets.
Does not overwrite the user's current app or release model.
"""
import json
import os
import pathlib
import subprocess
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
RUN = ROOT / 'target/broad-training-run'
PYTHON = str(ROOT / 'target/training-env/bin/python')


def run(args, env=None):
    subprocess.run(args, cwd=ROOT, env=env, check=True)


def main():
    deadline = time.monotonic() + 12*3600
    print('Waiting for the full documentation epoch to finish.', flush=True)
    while True:
        try:
            state = json.loads((RUN / 'docs-status.json').read_text())
        except (OSError, ValueError):
            state = {}
        if state.get('status') == 'complete':
            break
        if state.get('status') == 'failed' or time.monotonic() > deadline:
            raise SystemExit('Documentation training failed or exceeded the follow-up wait limit.')
        time.sleep(5)
    for stage in ['align', 'export']:
        print(f'Starting {stage}.', flush=True)
        run([PYTHON, 'tools/train-broad.py', stage])
    run(['python3', 'tools/record-broad-model.py'])
    env = {**os.environ, 'OSBOX_PLANNER_RUNTIME': str(ROOT / 'target/llama-build/bin/llama-completion'),
           'OSBOX_PLANNER_MODEL': str(ROOT / 'target/osbox-broad.gguf')}
    for script, report in [('tests/planner_eval.py','planner.json'),
                           ('tests/planner_execution.py','files.json'),
                           ('tests/reported_requests.py','reported.json'),
                           ('tests/broad_tasks.py','broad.json')]:
        print(f'Qualification: {script}',flush=True)
        # Preserve every report even if a previous regression suite failed.
        result = subprocess.run(['python3',script,'target/release/osbox',str(RUN/report)],cwd=ROOT,env=env)
        print(f'{script}: exit {result.returncode}',flush=True)
    (RUN/'followup-complete.json').write_text(json.dumps({'status':'complete','candidate':'target/osbox-broad.gguf',
                                                         'release_promoted':False},indent=2)+'\n')
    print('Candidate exported and qualification reports saved. Release has not been replaced.',flush=True)


if __name__ == '__main__':
    main()
