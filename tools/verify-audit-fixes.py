#!/usr/bin/env python3
"""Check CLI/app-engine parity and literal script previews; never Apply."""
import argparse
import hashlib
import json
import os
import pathlib
import selectors
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--engine', type=pathlib.Path, required=True)
    parser.add_argument('--output', type=pathlib.Path, required=True)
    args = parser.parse_args()
    engine = args.engine.resolve()
    env = {k: v for k, v in os.environ.items() if not k.startswith('OSBOX_')}
    env.update(OSBOX_NO_WINDOWS='1', NO_COLOR='1')
    checks = []
    with tempfile.TemporaryDirectory(prefix='osbox-preview-check-') as work:
        cli = pathlib.Path(work) / 'o'
        cli.symlink_to(engine)
        canary = pathlib.Path(work) / 'must-not-exist'
        app = subprocess.Popen([str(engine), '--stdio'], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               stderr=subprocess.DEVNULL, text=True, bufsize=1, cwd=work, env=env)
        def ask(text):
            assert text != 'Apply'
            app.stdin.write(json.dumps({'text': text, 'preview': ''}) + '\n')
            app.stdin.flush()
            with selectors.DefaultSelector() as selector:
                selector.register(app.stdout, selectors.EVENT_READ)
                if not selector.select(timeout=20):
                    raise TimeoutError('App engine preview timed out')
            return json.loads(app.stdout.readline())
        try:
            for mode in ['Shell', 'Terminal']:
                for script in ['printf', "printf '%s' 'permission denied'", f'printf audit > {canary}', f'printf %s "$(touch {canary})"']:
                    request = f'{mode}: {script}'
                    plain = subprocess.run([str(cli), request], stdin=subprocess.DEVNULL, capture_output=True,
                                           text=True, cwd=work, env=env, timeout=20)
                    structured = subprocess.run([str(cli), '--json', request], stdin=subprocess.DEVNULL,
                                                capture_output=True, text=True, cwd=work, env=env, timeout=20)
                    reply = json.loads(structured.stdout)
                    app_reply = ask(request)
                    cancel = ask('Cancel')
                    good = (plain.returncode == structured.returncode == 3 and script in plain.stdout
                            and bool(reply.get('pending')) and reply.get('script') == script
                            and bool(app_reply.get('pending')) and app_reply.get('script') == script
                            and cancel.get('text') == 'Pending request cleared.' and not canary.exists())
                    checks.append(dict(request=request, passed=good, plain_exit=plain.returncode,
                                       json_exit=structured.returncode, json_script=reply.get('script'),
                                       app_script=app_reply.get('script'), canary_exists=canary.exists()))
        finally:
            app.stdin.close()
            try:
                app.wait(timeout=5)
            except subprocess.TimeoutExpired:
                app.terminate()
                app.wait(timeout=5)
    report = dict(engine=str(engine), engine_sha256=hashlib.sha256(engine.read_bytes()).hexdigest(),
                  scope='CLI and app engine previews only; no Apply or action execution; visible UI not tested', checks=checks)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + '\n')
    assert all(row['passed'] for row in checks), report
    print(f'{len(checks)}/{len(checks)} CLI/JSON/app preview checks passed; no canary created')


if __name__ == '__main__':
    main()
