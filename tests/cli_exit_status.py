"""Real command status through plain CLI, JSON CLI, and the app protocol."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

engine = Path(sys.argv[1]).resolve()
report = Path(sys.argv[2])
env = {k: v for k, v in os.environ.items() if not k.startswith('OSBOX_')}
env['OSBOX_NO_WINDOWS'] = '1'
checks = []
with tempfile.TemporaryDirectory(prefix='osbox-exit-status-') as tmp:
    cli = Path(tmp) / 'o'
    cli.symlink_to(engine)
    for structured in (False, True):
        for prefix in ('', 'Shell: '):
            for script, expected in [("printf '%s' success", 0), ("printf failure >&2; exit 7", 7), ("/bin/ls osbox-missing-file", 1)]:
                command = [str(cli), '--yes', *(['--json'] if structured else []), prefix + script]
                p = subprocess.run(command, cwd=tmp, env=env, capture_output=True, text=True, timeout=20)
                value = json.loads(p.stdout) if structured else None
                good = p.returncode == expected and (not structured or value.get('exit_status') == expected)
                checks.append(dict(mode='json' if structured else 'plain', request=prefix + script,
                                   expected=expected, actual=p.returncode, response=value, passed=good))
    app = subprocess.Popen([str(engine), '--stdio'], cwd=tmp, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    def ask(text, preview=''):
        app.stdin.write(json.dumps(dict(text=text, preview=preview)) + '\n')
        app.stdin.flush()
        return json.loads(app.stdout.readline())
    preview = ask('Shell: printf failure >&2; exit 7')
    result = ask('Apply', preview['pending'])
    checks.append(dict(mode='app-engine', passed=result.get('exit_status') == 7 and result.get('error') is True, response=result))
    stale = ask('Apply', preview['pending'])
    checks.append(dict(mode='stale-ticket', passed=stale.get('error') is True, response=stale))
    app.stdin.close()
    app.wait(timeout=5)
report.parent.mkdir(parents=True, exist_ok=True)
report.write_text(json.dumps(checks, indent=2) + '\n')
print(f'{sum(c["passed"] for c in checks)}/{len(checks)} exit-status checks passed')
assert all(c['passed'] for c in checks), [c for c in checks if not c['passed']]
