"""Execute the reported natural-language requests only after exact script review.

Counts use disposable HOME fixtures (hidden names, newlines, spaces, nested files,
symlinks, empty and missing directories). IP output is checked against ifconfig.
Generated commands outside the reviewed set never execute.
"""
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import os as _os
_os.environ.setdefault('OSBOX_PLANNER_ONLY', '1')  # planner only: catalog actions change settings immediately

BINARY = pathlib.Path(sys.argv[1]).resolve()
REPORT = pathlib.Path(sys.argv[2])
IP_SCRIPT = "ifconfig | awk '/^[^ \\t]/ {iface=$1} ($1 == \"inet\" || $1 == \"inet6\") && iface != \"lo0:\" {print iface, $2; n++} END {if (!n) print \"No non-loopback IP addresses configured.\"}'"


def count_script(folder, recursive=False):
    depth = '' if recursive else ' -maxdepth 1'
    return f'count=$(find "$HOME/{folder}"{depth} -type f -print0 | tr -cd \'\\0\' | wc -c) && printf \'%s\\n\' "$count"'


def expected_addresses():
    text = subprocess.check_output(['/sbin/ifconfig'], text=True)
    addresses = []
    interface = ''
    for line in text.splitlines():
        fields = line.split()
        if line and not line[0].isspace():
            interface = fields[0]
        if fields and fields[0] in ['inet', 'inet6'] and interface != 'lo0:':
            addresses.append(interface + ' ' + fields[1])
    return '\n'.join(addresses) or 'No non-loopback IP addresses configured.'


def check_address_edge_cases():
    # Run only the reviewed awk formatter on fixture input, with no changes to
    # the Mac's network configuration. Cover no address, IPv6-only and VPN cases.
    formatter = IP_SCRIPT.split(' | ', 1)[1]
    cases = [
        ('lo0: flags=\n\tinet 127.0.0.1 netmask 0xff000000\n', 'No non-loopback IP addresses configured.'),
        ('en7: flags=\n\tinet6 2001:db8::7 prefixlen 64\n', 'en7: 2001:db8::7'),
        ('en3: flags=\n\tinet 192.0.2.3 netmask 0xffffff00\nutun4: flags=\n\tinet 198.51.100.4\n',
         'en3: 192.0.2.3\nutun4: 198.51.100.4'),
    ]
    for source, expected in cases:
        result = subprocess.run(['/bin/zsh', '-f', '-c', formatter], input=source,
                                capture_output=True, text=True, check=True)
        assert result.stdout.strip() == expected, result


def run_case(ident, request, reviewed, kind, fixture_mode='populated'):
    row = {'id': ident, 'request': request, 'passed': False}
    with tempfile.TemporaryDirectory(prefix='osbox test home ') as home:
        root = pathlib.Path(home)
        for folder in ['Downloads', 'Documents']:
            directory = root / folder
            if fixture_mode == 'missing':
                continue
            directory.mkdir()
            if fixture_mode == 'empty':
                continue
            for name in ['plain.txt', 'two words.pdf', 'two\nlines.txt', '.hidden']:
                (directory / name).write_text('fixture\n')
            (directory / 'nested').mkdir()
            (directory / 'nested' / 'child').write_text('child\n')
            (directory / 'link').symlink_to(directory / 'plain.txt')
        p = subprocess.Popen([str(BINARY), '--stdio'], env={**os.environ, 'HOME': home},
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

        def ask(text, ticket=''):
            p.stdin.write(json.dumps({'text': text, 'preview': ticket}) + '\n')
            p.stdin.flush()
            return json.loads(p.stdout.readline())

        try:
            plan = ask('Plan: ' + request)
            script = plan.get('script', '')
            row['script'] = script
            assert script == reviewed and plan.get('pending'), f'Unreviewed generated script: {script!r}; {plan.get("text")}'
            expected_ip = expected_addresses() if kind == 'ip' else None
            result = ask('Apply', plan['pending'])['text']
            assert 'Exit status:' in result, result
            if kind == 'ip':
                assert 'Exit status: 0' in result, result
                assert expected_ip in result, 'IP output differs from current interface state'
                row['result'] = 'Exit status: 0; addresses matched current interfaces (addresses omitted).'
            elif fixture_mode == 'missing':
                assert 'Exit status: 0' not in result and 'No such file or directory' in result, result
                assert not re.search(r'^\s*0\s*$', result, re.M), 'Missing folder falsely reported as empty'
                row['result'] = 'Nonzero exit; missing directory explained; no zero count printed.'
            else:
                expected = 0 if fixture_mode == 'empty' else (5 if kind == 'recursive' else 4)
                assert 'Exit status: 0' in result, result
                assert re.search(rf'^\s*{expected}\s*$', result, re.M), result
                row['result'] = f'Exit status: 0; correct count {expected}.'
            assert 'No change' in ask('Apply', plan['pending'])['text'], 'Approval replay accepted'
            row['passed'] = True
        except Exception as error:
            row['error'] = str(error).replace(home, '$FIXTURE')
        finally:
            ask('Quit')
            p.wait(timeout=5)
    print(ident, 'PASS' if row['passed'] else 'FAIL', row.get('error', row.get('result')), flush=True)
    return row


check_address_edge_cases()
rows = [run_case('downloads', 'how many files in Downloads folder', count_script('Downloads'), 'direct'),
        run_case('downloads-empty', 'how many files in Downloads folder', count_script('Downloads'), 'direct', 'empty'),
        run_case('downloads-missing', 'how many files in Downloads folder', count_script('Downloads'), 'direct', 'missing'),
        run_case('documents', 'how many files in Documents folder', count_script('Documents'), 'direct'),
        run_case('recursive', 'Count files recursively in Downloads', count_script('Downloads', True), 'recursive'),
        run_case('ip', 'what is my IP address', IP_SCRIPT, 'ip')]
report = {'kind': 'Regression execution tests; model output must match an exact reviewed script before Apply',
          'passed': sum(r['passed'] for r in rows), 'total': len(rows), 'cases': rows,
          'address_formatter_fixtures': '3 passed: no non-loopback address, IPv6-only, Ethernet plus VPN'}
REPORT.parent.mkdir(parents=True, exist_ok=True)
REPORT.write_text(json.dumps(report, indent=2) + '\n')
raise SystemExit(0 if all(r['passed'] for r in rows) else 1)
