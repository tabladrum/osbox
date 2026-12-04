"""Exercise an installed intent model through both product entry points."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


engine = Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp).resolve()
    project = home / 'project'
    project.mkdir()
    cli = project / 'o'
    cli.symlink_to(engine)
    env = {k: v for k, v in os.environ.items() if not k.startswith('OSBOX_')}
    env.update(HOME=str(home), OSBOX_NO_WINDOWS='1')
    for surface in ('cli', 'app'):
        for request in ('how to init git', 'how do I init git', 'could you show me how to init git',
                        'do you know how to init git', 'initialize a git repo here'):
            if surface == 'cli':
                proc = subprocess.run([cli, '--json', *request.split()], env=env,
                                      cwd=project, capture_output=True, text=True, timeout=10)
                assert proc.returncode in (0, 3), proc
                reply = json.loads(proc.stdout)
            else:
                with subprocess.Popen([engine, '--stdio'], env=env, cwd=project,
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as app:
                    def ask(text, ticket=''):
                        app.stdin.write(json.dumps(dict(text=text, preview=ticket))+'\n')
                        app.stdin.flush()
                        return json.loads(app.stdout.readline())
                    folder = ask('Working folder: ' + str(project))
                    ask('Apply', folder['pending'])
                    reply = ask(request)
                    app.stdin.close()
            if request.startswith('initialize'):
                assert reply.get('pending') and 'Start tracking' in reply['text'], reply
            else:
                assert '`git init`' in reply['text'] and not reply.get('pending'), reply
            assert not (project / '.git').exists()
    applied = subprocess.run([cli, '--yes', '--json', 'initialize a git repo here'],
                             env=env, cwd=project, text=True, capture_output=True,
                             timeout=10, check=True)
    assert 'now a git project' in json.loads(applied.stdout)['text']
    assert (project / '.git/HEAD').is_file()
print('Passed request mode checks on CLI and app engine')
