"""Check repaired read-only answers and relative-folder execution on both surfaces."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import select
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--engine', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    engine = args.engine.resolve()
    env = {k: v for k, v in os.environ.items() if not k.startswith('OSBOX_')}
    env['OSBOX_NO_WINDOWS'] = '1'
    cases = [
        ('which key opens the emoji picker', 'REPLY', ['control-command-space']),
        ('who changed this file and when', 'REPLY', ['which file', 'git history']),
        ('go up a folder', 'Shell(Explain("cd .."))', ['cd ..']),
        ('what does the -a in ls -a mean', 'Shell(Explain("ls -a"))', ['ls', '-a']),
        ('API Error: 429 rate limit exceeded', 'Shell(ExplainError(', ['limit']),
        ('hint: Updates were rejected because the remote contains work that you do not have locally.', 'Shell(ExplainError(', ['remote', 'merge', 'do not force-push']),
        ("xcode-select: note: no developer tools were found at '/Applications/Xcode.app'", 'Shell(ExplainError(', ['developer tools', 'xcode-select --install']),
        ('Claude usage limit reached. Your limit will reset at 5pm.', 'Shell(ExplainError(', ['allowance', 'reset']),
        ('Invalid API key · Please run /login', 'Shell(ExplainError(', ['login']),
        ('how do I restart into safe mode to troubleshoot', 'REPLY', ['safe mode']),
        ('how do I connect my airpods to the mac', 'REPLY', ['bluetooth', 'pairing']),
        ('how do i type an accent', 'Settings(TypeChar(None))', ['accent']),
        ('how do i change my default browser', 'Apps(Explain(', ['browser']),
        ("what's 20% tip on 80 dollars", 'Media(Calculate("20% of 80"))', ['16']),
        ('change my time zone', 'Settings(OpenPage(10))', ['date', 'time']),
    ]
    records = []
    with tempfile.TemporaryDirectory(prefix='osbox-mismatch90-') as tmp:
        root = Path(tmp)
        cwd = root / 'project'
        cwd.mkdir()
        (root / 'PARENT_PROBE.md').write_text('disposable parent-folder probe\n')
        cli = root / 'o'
        cli.symlink_to(engine)
        requests = [r[0] for r in cases] + ["what's in the parent folder"]
        probe = subprocess.run([str(engine), '--route-lines'], input='\n'.join(requests)+'\n',
                               text=True, capture_output=True, env=env, check=True, timeout=30)
        routes = [json.loads(line)['routed'] or {} for line in probe.stdout.splitlines()]
        for (_, want, _), route in zip(cases, routes):
            actual = route.get('act') or ('REPLY' if 'reply' in route else 'none')
            assert actual.startswith(want), (want, actual)
        assert routes[-1]['act'] == 'ListFolder(Path(".."))'
        app = subprocess.Popen([str(engine), '--stdio'], cwd=cwd, env=env,
                               stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               stderr=subprocess.DEVNULL, text=True, bufsize=1)
        try:
            for request, _, required in cases:
                command = subprocess.run([str(cli), '--json', request], cwd=cwd, env=env,
                                         text=True, capture_output=True, timeout=30)
                reply = json.loads(command.stdout)
                assert command.returncode == 0, reply
                app.stdin.write(json.dumps(dict(text=request, preview=''))+'\n')
                app.stdin.flush()
                assert select.select([app.stdout], [], [], 30)[0], request
                app_reply = json.loads(app.stdout.readline())
                for surface, result in [('CLI', reply), ('app engine', app_reply)]:
                    good = not result.get('pending') and all(s in result.get('text', '').lower() for s in required)
                    records.append(dict(surface=surface, request=request, passed=good, response=result))
            command = subprocess.run([str(cli), '--json', "what's in the parent folder"], cwd=cwd,
                                     env=env, text=True, capture_output=True, timeout=30)
            reply = json.loads(command.stdout)
            good = command.returncode == 0 and 'PARENT_PROBE.md' in json.dumps(reply)
            records.append(dict(surface='CLI', request='parent of explicit working folder', passed=good, response=reply))
        finally:
            app.stdin.close()
            try:
                app.wait(timeout=5)
            except subprocess.TimeoutExpired:
                app.terminate()
                app.wait(timeout=5)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(dict(engine_sha256=hashlib.sha256(engine.read_bytes()).hexdigest(),
        scope='Read-only answers and disposable parent-folder listing; no changes to system settings or communications.',
        checks=records), indent=2)+'\n')
    assert all(r['passed'] for r in records), [r for r in records if not r['passed']]
    print(f'{len(records)} read-only response/context checks passed')


if __name__ == '__main__':
    main()
