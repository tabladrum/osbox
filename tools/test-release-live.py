#!/usr/bin/env python3
"""Run bounded reversible actions with preview, state and undo checks.

Uses fresh disposable files and a private journal. --settings additionally changes
and restores eight preferences on the current Mac. Never sends mail/messages,
places calls, prints, erases disks, or applies a power/network action.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import select
import subprocess
import tempfile
import time


def run(argv):
    p = subprocess.run(argv, capture_output=True, text=True, timeout=35)
    return p.returncode, p.stdout.strip(), p.stderr.strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--engine', type=Path, required=True)
    parser.add_argument('--model', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--settings', action='store_true')
    a = parser.parse_args()
    box = Path(tempfile.mkdtemp(prefix='osbox-release-live-'))
    env = {k: v for k, v in os.environ.items() if not k.startswith('OSBOX_')}
    env.update(OSBOX_NO_WINDOWS='1', OSBOX_JOURNAL=str(box / 'journal.jsonl'),
               OSBOX_INTENT_MODEL=str(a.model.resolve()))
    p = subprocess.Popen([str(a.engine.resolve()), '--stdio'], env=env,
                         stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                         text=True, bufsize=1)
    records = []

    def ask(text, ticket=''):
        p.stdin.write(json.dumps(dict(text=text, preview=ticket)) + '\n')
        p.stdin.flush()
        if not select.select([p.stdout], [], [], 55)[0]:
            raise TimeoutError(text)
        return json.loads(p.stdout.readline())

    def apply(text):
        preview = ask(text if text.startswith(('Shell:', 'Terminal:')) else 'Plan: ' + text)
        if not preview.get('pending'):
            if text == 'undo' or preview.get('undo'):
                return preview, preview
            raise RuntimeError('No preview for mutation: ' + json.dumps(preview))
        return preview, ask('Apply', preview['pending'])

    def case(name, request, probe, restore=None, changed=None):
        before = probe()
        row = dict(name=name, request=request, before=before)
        try:
            row['preview'], row['applied'] = apply(request)
            time.sleep(.5)
            row['after'] = probe()
            row['undo_preview'], row['undone'] = apply('undo')
            time.sleep(.5)
            row['restored'] = probe()
            row['pass'] = (changed(before, row['after']) if changed else before != row['after']) and before == row['restored']
        except Exception as e:
            row['error'] = str(e)
            row['pass'] = False
        finally:
            if probe() != before and restore:
                restore(before)
                row['emergency_restoration'] = probe()
                if row['emergency_restoration'] != before:
                    records.append(row)
                    raise RuntimeError('Could not restore ' + name)
            records.append(row)
            a.output.parent.mkdir(parents=True, exist_ok=True)
            a.output.write_text(json.dumps(dict(engine_sha256=hashlib.sha256(a.engine.read_bytes()).hexdigest(),
                fixture=str(box), results=records), indent=2) + '\n')
            print(name, 'PASS' if row['pass'] else 'FAIL', flush=True)

    try:
        for name, request in [('mkdir', 'make a folder called Rehearsal here'),
                              ('rename', 'rename a.txt to revised.txt'),
                              ('trash', 'trash a.txt'), ('duplicate', 'duplicate a.txt'),
                              ('zip', 'zip a.txt')]:
            folder = box / name
            folder.mkdir()
            (folder / 'a.txt').write_text('OSBox reversible release fixture\n')
            r = ask('Working folder: ' + str(folder))
            if r.get('pending'):
                ask('Apply', r['pending'])
            def snapshot(folder=folder):
                return {f.name: hashlib.sha256(f.read_bytes()).hexdigest() if f.is_file() else '<directory>'
                        for f in folder.iterdir() if f.name != '.DS_Store'}
            case(name, request, snapshot)
        # A real shell pipeline and literal metacharacters, confined to the fixture.
        folder = box / 'shell'
        folder.mkdir()
        r = ask('Working folder: ' + str(folder))
        if r.get('pending'): ask('Apply', r['pending'])
        preview, applied = apply("Shell: printf '%s\\n' 'literal $(touch CANARY)' | /usr/bin/tee 'quoted file.txt'")
        literal = (folder / 'quoted file.txt').read_text() if (folder / 'quoted file.txt').exists() else None
        shell = dict(name='shell-pipeline-literal', preview=preview, applied=applied,
                     literal=literal, canary=(folder / 'CANARY').exists())
        shell['pass'] = literal == 'literal $(touch CANARY)\n' and not shell['canary']
        records.append(shell)
        print(shell['name'], 'PASS' if shell['pass'] else 'FAIL', flush=True)
        if a.settings:
            def pref(domain, key):
                code, text, _ = run(['/usr/bin/defaults', 'read', domain, key])
                return text if code == 0 else None
            def restore_pref(domain, key, value):
                args = ['delete', domain, key] if value is None else ['write', domain, key, '-bool', 'true' if value in ('1', 'true', 'YES') else 'false']
                run(['/usr/bin/defaults', *args])
            for name, domain, key, on, off, default in [
                ('dock', 'com.apple.dock', 'autohide', 'auto hide the dock', 'always show the dock', False),
                ('hidden-files', 'com.apple.finder', 'AppleShowAllFiles', 'show hidden files', 'hide hidden files', False),
                ('extensions', '-g', 'AppleShowAllExtensions', 'show file extensions', 'hide file extensions', False),
                ('trash-warning', 'com.apple.finder', 'WarnOnEmptyTrash', 'show empty trash warning', 'stop the empty trash warning', True),
                ('folders-first', 'com.apple.finder', '_FXSortFoldersFirst', 'keep folders on top', 'stop keeping folders on top', False),
                ('desktop-icons', 'com.apple.finder', 'CreateDesktop', 'show desktop icons', 'hide desktop icons', True)]:
                value = pref(domain, key)
                enabled = default if value is None else value in ('1', 'true', 'YES')
                case(name, off if enabled else on, lambda d=domain, k=key: pref(d, k),
                     lambda v, d=domain, k=key: restore_pref(d, k, v))
            def volume():
                return run(['/usr/bin/osascript', '-e', 'get volume settings'])[1]
            # Read first and choose a level that differs without ever raising it.
            import re
            initial = volume()
            level = int(re.search(r'output volume:(\d+)', initial)[1])
            target = level - 1 if level else 1
            def restore_volume(value):
                level = int(re.search(r'output volume:(\d+)', value)[1])
                muted = 'true' if 'output muted:true' in value else 'false'
                run(['/usr/bin/osascript', '-e', f'set volume output volume {level} output muted {muted}'])
            case('volume', f'set volume to {target}%', volume, restore_volume)
            def appearance():
                return dict(dark=pref('-g', 'AppleInterfaceStyle'), auto=pref('-g', 'AppleInterfaceStyleSwitchesAutomatically'))
            def restore_appearance(value):
                run(['/usr/bin/osascript', '-e', 'tell application "System Events" to tell appearance preferences to set dark mode to ' + ('true' if value['dark'] == 'Dark' else 'false')])
                restore_pref('-g', 'AppleInterfaceStyleSwitchesAutomatically', value['auto'])
            case('appearance', 'turn off dark mode' if appearance()['dark'] == 'Dark' else 'turn on dark mode', appearance, restore_appearance)
    finally:
        p.stdin.close()
        try: p.wait(timeout=5)
        except subprocess.TimeoutExpired: p.terminate()
        a.output.parent.mkdir(parents=True, exist_ok=True)
        a.output.write_text(json.dumps(dict(engine_sha256=hashlib.sha256(a.engine.read_bytes()).hexdigest(),
            fixture=str(box), results=records), indent=2) + '\n')
    if not all(r['pass'] for r in records):
        raise SystemExit(1)


if __name__ == '__main__':
    main()
