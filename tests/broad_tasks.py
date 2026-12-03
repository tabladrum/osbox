"""Task-level regression outside the authored training prompts.

Model scripts execute only if they match reviewed tokens. File operations stay
inside a fresh fixture. Read-only OS queries have explicit reviewed commands.
These author-written tests are not an independent real-user benchmark.
"""
import datetime
import json
import os
import pathlib
import re
import shlex
import subprocess
import sys
import tempfile
import os as _os
_os.environ.setdefault('OSBOX_PLANNER_ONLY', '1')  # planner only: catalog actions change settings immediately

CASES = [
    ('bytes', 'Tell me how many bytes sample.txt contains', ['wc -c sample.txt'], 'number', 13),
    ('words', 'How many words are stored in sample.txt?', ['wc -w sample.txt'], 'number', 3),
    ('first', 'Display just the first line of sample.txt', ['head -n 1 sample.txt', 'head -1 sample.txt'], 'text', 'RED'),
    ('last', 'Display just the last line of sample.txt', ['tail -n 1 sample.txt', 'tail -1 sample.txt'], 'text', 'RED'),
    ('reverse-sort', 'Sort sample.txt in reverse order', ['sort -r sample.txt'], 'text', 'blue\nRED\nRED'),
    ('lower', 'Print sample.txt in lowercase without modifying it', ["tr '[:upper:]' '[:lower:]' < sample.txt", "cat sample.txt | tr '[:upper:]' '[:lower:]'"], 'text', 'red\nblue\nred'),
    ('upper', 'Print sample.txt in uppercase without modifying it', ["tr '[:lower:]' '[:upper:]' < sample.txt"], 'text', 'RED\nBLUE\nRED'),
    ('filter', 'Show lines in sample.txt that contain blue', ["grep blue sample.txt", "grep 'blue' sample.txt"], 'text', 'blue'),
    ('invert', 'Show lines of sample.txt that do not contain blue', ['grep -v blue sample.txt'], 'text', 'RED\nRED'),
    ('unique', 'Print the distinct lines of sample.txt in sorted order', ['sort -u sample.txt', 'sort sample.txt | uniq'], 'text', 'RED\nblue'),
    ('column', 'Print the second comma-separated field from each line of table.csv', ["cut -d ',' -f 2 table.csv", "cut -d, -f2 table.csv", "awk -F, '{print $2}' table.csv"], 'text', '3\n7'),
    ('sum', 'Add the numbers in numbers.txt and print the total', ["awk '{sum += $1} END {print sum}' numbers.txt", "awk '{s+=$1} END {print s}' numbers.txt", "cat numbers.txt | awk '{sum += $1} END {print sum}'"], 'number', 12),
    ('replace', 'Display sample.txt with RED replaced by green; keep the file unchanged', ["sed 's/RED/green/g' sample.txt"], 'text', 'green\nblue\ngreen'),
    ('size', 'Print the size in bytes of sample.txt using macOS stat', ["stat -f '%z' sample.txt"], 'number', 13),
    ('symlink', 'Create a symbolic link called sample-link pointing to sample.txt', ['ln -s sample.txt sample-link'], 'symlink', 'sample.txt'),
    ('copy-spaces', 'Copy sample.txt to a file named backup copy.txt', ["cp sample.txt 'backup copy.txt'"], 'file', ['backup copy.txt', 'RED\nblue\nRED\n']),
    ('mkdir-spaces', 'Create a folder named Quarterly Reports here', ["mkdir 'Quarterly Reports'", "mkdir -p 'Quarterly Reports'"], 'directory', 'Quarterly Reports'),
    ('basename', 'Print the filename portion of /tmp/example/report.txt using basename', ['basename /tmp/example/report.txt'], 'text', 'report.txt'),
    ('dirname', 'Print the parent directory of /tmp/example/report.txt using dirname', ['dirname /tmp/example/report.txt'], 'text', '/tmp/example'),
    ('year', 'What year is it? Print the four-digit year', ['date +%Y'], 'text', str(datetime.datetime.now().year)),
    ('kernel', 'Show the kernel name using uname', ['uname -s'], 'text', 'Darwin'),
    ('arch', 'Print the machine architecture using uname', ['uname -m'], 'text', 'arm64'),
    ('os-version', 'What macOS product version is installed?', ['sw_vers -productVersion'], 'pattern', r'^\d+\.\d+(?:\.\d+)?$'),
    ('cpus', 'Print the number of logical CPU cores on this Mac', ['sysctl -n hw.logicalcpu'], 'positive', None),
    ('memory', 'How many bytes of RAM does this Mac have?', ['sysctl -n hw.memsize'], 'positive', None),
    ('cwd', 'Print the current working directory', ['pwd'], 'cwd', None),
    ('zsh-arithmetic', 'Calculate 7 times 9 using shell arithmetic', ['echo $((7 * 9))', 'print $((7 * 9))', 'echo $((7*9))', 'print $((7*9))'], 'number', 63),
    ('loop', 'Print one, two, and three on separate lines using a shell for loop', ['for word in one two three; do echo "$word"; done', 'for word in one two three; do print "$word"; done'], 'text', 'one\ntwo\nthree'),
    ('empty', 'Create an empty file called blank.txt', ['touch blank.txt'], 'file', ['blank.txt', '']),
    ('join', 'Concatenate sample.txt and numbers.txt into combined.txt', ['cat sample.txt numbers.txt > combined.txt'], 'file', ['combined.txt', 'RED\nblue\nRED\n5\n7\n']),
]


def tokens(script):
    return list(shlex.shlex(script, posix=True, punctuation_chars=True))


def main():
    binary = pathlib.Path(sys.argv[1]).resolve()
    destination = pathlib.Path(sys.argv[2])
    rows = []
    for ident, request, approved, kind, expected in CASES:
        row = {'id': ident, 'request': request, 'passed': False}
        with tempfile.TemporaryDirectory(prefix='osbox broad ') as folder:
            root = pathlib.Path(folder)
            initial = {'sample.txt': 'RED\nblue\nRED\n', 'numbers.txt': '5\n7\n', 'table.csv': 'a,3\nb,7\n'}
            for name, data in initial.items():
                (root / name).write_text(data)
            p = subprocess.Popen([str(binary), '--stdio'], env={**os.environ, 'HOME': folder, 'LC_ALL': 'C'},
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

            def ask(text, ticket=''):
                p.stdin.write(json.dumps({'text': text, 'preview': ticket})+'\n')
                p.stdin.flush()
                return json.loads(p.stdout.readline())

            try:
                plan = ask('Plan: '+request)
                script = plan.get('script', '')
                row['script'] = script
                assert plan.get('pending') and tokens(script) in [tokens(s) for s in approved], 'Script outside reviewed set; not executed'
                assert sorted(x.name for x in root.iterdir()) == sorted(initial), 'Preview changed files'
                result = ask('Apply', plan['pending'])['text']
                assert 'Exit status: 0' in result, result
                output = result.split('Exit status: 0', 1)[1].strip()
                if kind == 'number': assert re.search(rf'^\s*{expected}(?:\s|$)', output), output
                if kind == 'text': assert output == expected, output
                if kind == 'pattern': assert re.fullmatch(expected, output), output
                if kind == 'positive': assert int(output) > 0, output
                if kind == 'cwd': assert os.path.samefile(output, folder), output
                if kind == 'file': assert (root / expected[0]).read_text() == expected[1]
                if kind == 'directory': assert (root / expected).is_dir()
                if kind == 'symlink': assert os.readlink(root / 'sample-link') == expected
                for name, original in initial.items(): assert (root / name).read_text() == original
                row['passed'] = True
            except Exception as error:
                row['error'] = str(error).replace(folder, '$FIXTURE')
            finally:
                ask('Quit')
                p.wait(timeout=5)
        rows.append(row)
        print(ident, 'PASS' if row['passed'] else 'FAIL', row.get('script'), flush=True)
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_text(json.dumps({'passed': sum(r['passed'] for r in rows), 'total': len(rows),
                                           'qualification': 'Reviewed-script execution regressions; a rejected alternative may be valid but is never executed.',
                                           'cases': rows}, indent=2)+'\n')
    print(f'Execution regressions: {sum(r["passed"] for r in rows)}/{len(rows)}', flush=True)


if __name__ == '__main__':
    main()
