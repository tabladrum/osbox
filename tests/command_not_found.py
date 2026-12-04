"""Missing-command diagnostics must not run shell startup files or programs."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


engine = Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory(prefix='osbox-not-found-') as temporary:
    root = Path(temporary)
    cli = root / 'o'
    cli.symlink_to(engine)
    home = root / 'home'
    home.mkdir()
    startup = root / 'startup'
    startup.mkdir()
    marker = root / 'unexpected-execution'
    # Even a quickly exiting startup file would contaminate the old diagnostic.
    # Sleep also makes the old timeout failure reproducible without user config.
    for name in ('.zshenv', '.zprofile', '.zshrc', '.zlogin'):
        (startup / name).write_text(f'/usr/bin/touch "{marker}"\n/bin/sleep 30\n')
    bindir = root / 'bin'
    bindir.mkdir()
    tool = bindir / 'claude'
    tool.write_text(f'#!/bin/sh\n/usr/bin/touch "{marker}"\n')
    tool.chmod(0o755)
    env = {k: v for k, v in os.environ.items() if not k.startswith('OSBOX_')}
    env.update(HOME=str(home), ZDOTDIR=str(startup),
               PATH=f'{bindir}:/usr/bin:/bin', OSBOX_NO_WINDOWS='1')

    def check(request, required, pending=False):
        # Exercise both separate argv words (the reported command) and quoting.
        for words in ([request], request.split()):
            result = subprocess.run([str(cli), '--json', *words], env=env,
                                    cwd=root, capture_output=True, text=True,
                                    timeout=5)
            response = json.loads(result.stdout)
            assert result.returncode == (3 if pending else 0), response
            assert required in response['text'], response
            assert bool(response.get('pending')) == pending, response
        result = subprocess.run([str(engine), '--stdio'], env=env, cwd=root,
                                input=json.dumps({'text': request}) + '\n',
                                capture_output=True, text=True, timeout=5, check=True)
        response = json.loads(result.stdout.splitlines()[0])
        assert required in response['text'], response
        assert bool(response.get('pending')) == pending, response
        assert not marker.exists(), 'Diagnostic ran a startup file or executable'
        assert not (home / '.zprofile').exists(), 'Diagnostic changed shell settings'

    request = 'explain: zsh: command not found: claude'
    check(request, f'available at {tool}')
    check('bash: claude: command not found', f'available at {tool}')
    # A file without executable permission must not count as an available tool.
    tool.chmod(0o644)
    check(request, "I couldn't find claude")
    candidate = home / '.local/bin/claude'
    candidate.parent.mkdir(parents=True)
    tool.rename(candidate)
    candidate.chmod(0o755)
    check(request, f'is installed at {candidate}', pending=True)
    candidate.unlink()
    check(request, "I couldn't find claude")
print('PASS: CLI quoted/unquoted and app transport; inherited PATH, non-executable, common-folder preview, missing tool; no startup files, program execution or settings changes')
