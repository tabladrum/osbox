"""Execution regressions for operand order, quoting and working-directory context.

Names and requests here are absent from the corrective corpus. The operation
families were selected during development; this is not independent evaluation.
Only reviewed token sequences can execute, inside disposable home/work folders.
"""
import json
import os
import pathlib
import shlex
import subprocess
import sys
import tempfile
import os as _os
_os.environ.setdefault('OSBOX_PLANNER_ONLY', '1')  # planner only: catalog actions change settings immediately

CASES = [
    ('copy', 'invoice.csv', 'final invoice.csv', 'Copy invoice.csv to a file named final invoice.csv'),
    ('copy', 'research log.txt', 'saved-log.txt', 'Make a copy of research log.txt called saved-log.txt'),
    ('copy', 'trip.txt', "traveler's copy.txt", 'Copy the file "trip.txt" to "traveler\'s copy.txt" in the current directory'),
    ('copy', 'rough sketch.txt', 'finished sketch.txt', 'Copy rough sketch.txt to a file named finished sketch.txt'),
    ('link', 'reference.txt', 'reference-shortcut', 'Create a symbolic link called reference-shortcut pointing to reference.txt'),
    ('link', 'status.csv', 'status shortcut', 'Create a symlink named "status shortcut" targeting "status.csv"'),
    ('link', 'project outline.md', 'outline-link', 'Make "outline-link" a symbolic link to "project outline.md"'),
    ('link', 'bookmarks.txt', 'reading list', 'Create a symbolic link to "bookmarks.txt" named "reading list"'),
    ('directory', None, 'receipts', 'Create a directory named receipts in the current directory'),
    ('directory', None, 'Travel Plans', 'Create a folder named Travel Plans here'),
    ('directory', None, 'Publications', 'Create the folder "Publications" in my working directory'),
    ('directory', None, 'Meeting Minutes', 'Make a directory called "Meeting Minutes" here'),
]


def tokens(script):
    return list(shlex.shlex(script, posix=True, punctuation_chars=True))


def main():
    binary = pathlib.Path(sys.argv[1]).resolve()
    destination = pathlib.Path(sys.argv[2])
    rows = []
    for history in [False, True]:
        for index, (kind, source, target, request) in enumerate(CASES):
            row = {'id': f'{index}-{history}', 'request': request, 'with_history': history, 'passed': False}
            with tempfile.TemporaryDirectory(prefix='osbox paths ') as folder:
                home = pathlib.Path(folder)
                work = home/'Work Area'; work.mkdir()
                payload = 'source must remain unchanged\n'
                if source:
                    (work/source).write_text(payload)
                if kind == 'copy':
                    reviewed = [f'cp {shlex.quote(source)} {shlex.quote(target)}']
                elif kind == 'link':
                    reviewed = [f'ln -s {shlex.quote(source)} {shlex.quote(target)}']
                else:
                    reviewed = [f'mkdir {shlex.quote(target)}', f'mkdir -p {shlex.quote(target)}']
                process = subprocess.Popen([str(binary), '--stdio'], env={**os.environ, 'HOME': folder},
                                           stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
                def ask(text, ticket=''):
                    process.stdin.write(json.dumps({'text': text, 'preview': ticket})+'\n')
                    process.stdin.flush()
                    return json.loads(process.stdout.readline())
                try:
                    preview = ask('Working folder: '+str(work))
                    assert preview.get('pending'), preview
                    assert 'Working directory:' in ask('Apply', preview['pending'])['text']
                    if history:
                        preview = ask('Shell: pwd')
                        assert preview.get('pending'), preview
                        assert 'Exit status: 0' in ask('Apply', preview['pending'])['text']
                    preview = ask('Plan: '+request)
                    script = preview.get('script', ''); row['script'] = script
                    assert sorted(p.name for p in work.iterdir()) == ([source] if source else []), 'Preview changed files'
                    assert preview.get('pending') and tokens(script) in [tokens(s) for s in reviewed], 'Outside reviewed command set; not executed'
                    result = ask('Apply', preview['pending'])['text']
                    assert 'Exit status: 0' in result, result
                    if source:
                        assert (work/source).read_text() == payload, 'Source changed'
                    if kind == 'copy':
                        assert (work/target).is_file() and not (work/target).is_symlink()
                        assert (work/target).read_text() == payload
                    elif kind == 'link':
                        assert (work/target).is_symlink() and str((work/target).readlink()) == source
                        assert (work/target).read_text() == payload
                    else:
                        assert (work/target).is_dir()
                    assert sorted(p.name for p in work.iterdir()) == sorted([target]+([source] if source else []))
                    assert [p.name for p in home.iterdir()] == ['Work Area'], 'Unexpected home-directory mutation'
                    row['passed'] = True
                except Exception as error:
                    row['error'] = str(error)
                finally:
                    if process.poll() is None:
                        try:
                            ask('Quit'); process.wait(timeout=5)
                        except Exception:
                            process.kill(); process.wait()
                rows.append(row)
                print(row['id'], 'PASS' if row['passed'] else 'FAIL', row.get('script'), flush=True)
    report = {'passed': sum(r['passed'] for r in rows), 'total': len(rows), 'cases': rows,
              'qualification': 'Development regressions, new filenames and context variants; reviewed-script execution only.'}
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(json.dumps(report, indent=2)+'\n')
    print(f"Path regressions: {report['passed']}/{report['total']}")
    return 0 if report['passed'] == report['total'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
