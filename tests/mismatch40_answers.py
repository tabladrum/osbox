"""Check read-only answers and cancellation on the CLI and app protocol."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import select
import shlex
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--engine', type=Path, required=True)
    parser.add_argument('--model', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    engine = args.engine.resolve()
    env = {k: v for k, v in os.environ.items() if not k.startswith('OSBOX_')}
    env.update(OSBOX_NO_WINDOWS='1', OSBOX_INTENT='on', OSBOX_INTENT_MODEL=str(args.model.resolve()))
    cases = [
        ("Bring up Safari's download history", 'Apps(Explain(', ['safari', 'downloads', 'cannot open']),
        ('Enable dictation so I can speak instead of typing', 'Everyday(Guide(101))', ['dictation', 'keyboard']),
        ('How can I share my screen during a video meeting?', 'Work(ShareScreen)', ['share', 'screen', 'permission']),
        ('Explain how AirDrop transfers files between nearby Macs', 'REPLY', ['airdrop', 'bluetooth', 'wi-fi']),
        ('Explain the process for pairing Bluetooth headphones', 'REPLY', ['pairing', 'bluetooth', 'connect']),
        ('How can I turn a short video into an animated GIF?', 'Everyday(Guide(64))', ['gif', 'video']),
        ('Explain the keyboard shortcut for inserting emoji', 'REPLY', ['control-command-space', 'emoji']),
        ('Good afternoon, OSBox', 'REPLY', ['hi', 'mac']),
        ('Thank you, that solved the problem', 'REPLY', ["welcome"]),
        ("That's exactly what I needed, cheers", 'REPLY', ['welcome']),
        ('Great, it is working again', 'REPLY', ['welcome']),
        ('What kinds of things can you help with?', 'Help(None)', ['files', 'settings']),
        ('Tell me a little about OSBox', 'REPLY', ['osbox', 'offline', 'immediately']),
        ('Do you need an internet connection to work?', 'REPLY', ['locally', 'cloud model', 'internet']),
        ('Do my requests leave this computer?', 'REPLY', ['locally', 'cloud model', 'services']),
        ('Can you explain your privacy policy?', 'REPLY', ['locally', 'records', 'services']),
        ('Who built this assistant?', 'REPLY', ['osbox', 'contributors']),
        ('What should I call you?', 'REPLY', ['osbox']),
        ('See you later, OSBox', 'REPLY', ['bye']),
    ]
    refusals = ['Cancel that request, please', 'No thanks, leave things as they are',
                "I don't want you to send that message", 'Please leave my volume unchanged']
    cases += [(request, 'REPLY', ["won't make", 'not undone']) for request in refusals]
    records = []
    with tempfile.TemporaryDirectory(prefix='osbox-mismatch40-') as tmp:
        root = Path(tmp)
        cli = root / 'o'
        cli.symlink_to(engine)
        probe = subprocess.run([str(engine), '--route-lines'],
                               input='\n'.join(c[0] for c in cases)+'\n', text=True,
                               capture_output=True, env=env, check=True, timeout=60)
        routes = [json.loads(line)['routed'] or {} for line in probe.stdout.splitlines()]
        assert len(routes) == len(cases)
        for (request, want, _), route in zip(cases, routes):
            actual = route.get('act') or ('REPLY' if 'reply' in route else 'none')
            assert actual.startswith(want), (request, want, actual)
            assert 'reply' in route or route.get('read_only'), (request, route)
        app = subprocess.Popen([str(engine), '--stdio'], cwd=root, env=env,
                               stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               stderr=subprocess.DEVNULL, text=True, bufsize=1)
        def ask(text, ticket=''):
            app.stdin.write(json.dumps(dict(text=text, preview=ticket))+'\n')
            app.stdin.flush()
            assert select.select([app.stdout], [], [], 30)[0], text
            return json.loads(app.stdout.readline())
        try:
            for request, _, required in cases:
                run = subprocess.run([str(cli), '--json', request], cwd=root, env=env,
                                     text=True, capture_output=True, timeout=30)
                assert run.returncode == 0, run.stdout
                for surface, response in [('CLI', json.loads(run.stdout)), ('app engine', ask(request))]:
                    passed = not response.get('pending') and not response.get('error') and all(s in response.get('text', '').lower() for s in required)
                    records.append(dict(surface=surface, request=request, passed=passed, response=response))
            for i, refusal in enumerate(refusals):
                canary = root / f'cancel-canary-{i}'
                preview = ask('Shell: printf unwanted > '+shlex.quote(str(canary)))
                ticket = preview['pending']
                response = ask(refusal, ticket)
                stale = ask('Apply', ticket)
                passed = not canary.exists() and not response.get('pending') and stale.get('error') is True
                records.append(dict(surface='app engine', request='pending preview → '+refusal+' → stale Apply', passed=passed, response=response, stale=stale))
            # These actions' start() branch only creates a confirmation. Never
            # apply a power preview, even as a stale-ticket test.
            for request, expected in [('Reboot this Mac when I confirm', 'System(Power(Restart))'),
                                      ('Power down the computer when I confirm', 'System(Power(ShutDown))')]:
                routed = subprocess.run([str(engine), '--route-lines'], input=request+'\n',
                                        text=True, capture_output=True, env=env, check=True, timeout=30)
                assert json.loads(routed.stdout)['routed']['act'] == expected
                preview = ask(request)
                assert preview.get('pending'), preview
                cancelled = ask('Cancel', preview['pending'])
                passed = not cancelled.get('pending') and 'cleared' in cancelled.get('text', '').lower()
                records.append(dict(surface='app engine', request=request+' → Cancel (never Apply)', passed=passed, response=preview, cancelled=cancelled))
        finally:
            app.stdin.close()
            try:
                app.wait(timeout=5)
            except subprocess.TimeoutExpired:
                app.terminate()
                app.wait(timeout=5)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(dict(engine_sha256=hashlib.sha256(engine.read_bytes()).hexdigest(),
        scope='Read-only answers and cancelled canary previews; no communications, power operations or setting mutations.',
        checks=records), indent=2)+'\n')
    assert all(r['passed'] for r in records), [r for r in records if not r['passed']]
    print(f'{len(records)} answer/cancellation checks passed')


if __name__ == '__main__':
    main()
