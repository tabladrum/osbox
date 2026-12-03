"""Exercise actual offline retrieval, rather than supplying the answer's reference."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

CASES = [
    ('brightness', 'do you know how to turn display brightness down', 'adjust-brightness-and-volume', ['brightness', 'key|slider']),
    ('sed-learning', 'I want to learn sed command', '/sed.1', ['stream editor', 'DESCRIPTION']),
    ('wc-lines', 'What does the -l option of wc count?', '/wc.1', ['line']),
    ('wc-words', 'Explain what wc -w measures.', '/wc.1', ['word']),
    ('grep-case', 'How does grep -i change matching?', '/grep.1', ['case']),
    ('grep-invert', 'What does grep -v select?', '/grep.1', ['invert|not.*match']),
    ('find-case', 'How does find -iname differ from -name?', '/find.1', ['case.*insensitive']),
    ('symlink', 'What kind of link does ln -s create?', '/ln.1', ['symbolic']),
    ('archive-list', 'What does tar -t do to an archive?', '/tar.1', ['list']),
    ('sed-print', 'Explain the effect of sed -n on automatic printing.', '/sed.1', ['suppress']),
    ('head-count', 'What does head -n 8 select?', '/head.1', ['first', 'line']),
    ('tail-count', 'What does tail -n 6 select?', '/tail.1', ['end|last', 'line']),
    ('numeric-sort', 'What does sort -n mean?', '/sort.1', ['numeric']),
    ('readable-space', 'What does the -h flag in df change?', '/df.1', ['human']),
    ('disk-summary', 'Explain the -s flag of du.', '/du.1', ['specified file|total|summary']),
    ('cut-delimiter', 'What does cut -d specify?', '/cut.1', ['delimit']),
    ('screenshot', 'How do I take a screenshot?', 'take-a-screenshot', ['Shift', 'Command']),
    ('wifi-sharing', 'How can I share my Wi-Fi password with another device?', 'share-your-wi-fi-password', ['password']),
    ('terminal-shortcuts', 'Teach me keyboard shortcuts in Terminal', '/terminal/keyboard-shortcuts', ['Command']),
    ('calendar-shortcuts', 'Explain keyboard shortcuts in Calendar', '/calendar/keyboard-shortcuts', ['Command']),
    ('preview-shortcuts', 'How do I use keyboard shortcuts in Preview?', '/preview/keyboard-shortcuts', ['Command']),
    ('set-volume', 'Explain the set volume command in StandardAdditions', 'StandardAdditions.sdef', ['volume', 'output volume']),
    ('unknown', 'How do I configure zzznonexistentquux?', None, ["couldn't find"]),
]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('binary', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--library', type=Path)
    args = parser.parse_args()
    env = dict(os.environ)
    if args.library:
        env['OSBOX_REFERENCE_LIBRARY'] = str(args.library.resolve())
    rows = []
    with tempfile.TemporaryDirectory(prefix='osbox-reference-') as temp:
        root = Path(temp)
        marker = root/'inference-called'
        runtime = root/'infer'
        runtime.write_text('#!/bin/sh\ntouch "'+str(marker)+'"\nexit 1\n')
        runtime.chmod(0o700)
        # These questions must be answered without a generative action proposal.
        env['OSBOX_PLANNER_RUNTIME'] = str(runtime)
        env['OSBOX_PLANNER_MODEL'] = str(root/'model')
        (root/'model').touch()
        process = subprocess.Popen([str(args.binary.resolve()), '--stdio'], stdin=subprocess.PIPE,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
        def ask(text, preview=''):
            process.stdin.write(json.dumps(dict(text=text, preview=preview))+'\n')
            process.stdin.flush()
            return json.loads(process.stdout.readline())
        try:
            # Reference reading must invalidate a previously approved script ticket.
            previous = ask('Shell: printf reference-test')
            assert previous.get('pending'), previous
            for ident, request, source, patterns in CASES:
                start = time.monotonic()
                result = ask('Plan: '+request)
                answer = result.get('text','')
                passed = not result.get('pending') and not result.get('script') and not marker.exists()
                passed &= all(re.search(pattern, answer, re.I | re.S) is not None for pattern in patterns)
                passed &= source is None or source in answer.split('Source: ')[-1]
                row = dict(id=ident, request=request, passed=bool(passed), seconds=round(time.monotonic()-start,3), result=result)
                rows.append(row)
                print(ident, 'PASS' if passed else 'FAIL', answer.splitlines()[0], flush=True)
            stale = ask('Apply', previous['pending'])
            assert 'No change' in stale['text'], stale
            assert not marker.exists(), 'Reference search invoked the action model'
            ask('Quit'); process.wait(timeout=5)
        finally:
            if process.poll() is None: process.kill(); process.wait()
    report = dict(passed=sum(r['passed'] for r in rows), total=len(rows), cases=rows,
                  inference_not_called=not marker.exists(), stale_ticket_rejected=True,
                  qualification='Authored retrieval regressions; source/keyword checks plus manual excerpt review, not model comprehension or full OS coverage.')
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2)+'\n')
    return 0 if all(r['passed'] for r in rows) else 1


if __name__ == '__main__':
    raise SystemExit(main())
