#!/usr/bin/env python3
"""Measure the frozen release routing set; never start or apply actions.

Guide expectations check a returned topic (or reply text), not merely any guide.
Action prefixes check the operation and the operands explicitly in the label.
This is a synthetic routing benchmark, not a population accuracy estimate.
"""
import argparse
import collections
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parent.parent


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--engine', type=Path, required=True)
    p.add_argument('--model', type=Path, required=True)
    p.add_argument('--guide', type=Path, required=True)
    p.add_argument('--output', type=Path, required=True)
    a = p.parse_args()
    suite = ROOT / 'tests/acceptance/release-holdout.jsonl'
    manifest = json.loads((ROOT / 'validation/release-readiness/holdout-manifest.json').read_text())
    assert digest(suite) == manifest['suite_sha256'], 'Frozen suite changed'
    rows = [json.loads(l) for l in suite.read_text().splitlines()]
    excluded = set(manifest['exact_overlaps']) | {r['request'] for r in manifest['near_overlaps']}
    guides = json.loads(gzip.decompress(a.guide.read_bytes()))
    source = (ROOT / 'src/actions/everyday.rs').read_text()
    block = source.split('pub const GUIDES:', 1)[1].split('\n];', 1)[0]
    builtins = re.findall(r'^\s*\(&\[.*?\], "((?:[^"\\]|\\.)*)",', block, re.M)
    assert len(builtins) > 80
    env = {k: v for k, v in os.environ.items() if not k.startswith('OSBOX_')}
    env.update(OSBOX_INTENT='on', OSBOX_INTENT_MODEL=str(a.model.resolve()), OSBOX_NO_WINDOWS='1')
    probe = subprocess.run([str(a.engine.resolve()), '--intent-lines'], input='open safari\n',
                           text=True, capture_output=True, env=env, check=True, timeout=60)
    assert json.loads(probe.stdout).get('family'), 'Model failed to load'
    run = subprocess.run([str(a.engine.resolve()), '--route-lines'],
                         input='\n'.join(r['request'] for r in rows) + '\n',
                         text=True, capture_output=True, env=env, check=True, timeout=600)
    routed = [json.loads(l) for l in run.stdout.splitlines()]
    assert len(rows) == len(routed)
    results = []
    for row, result in zip(rows, routed):
        assert row['request'] == result['input']
        route = result['routed'] or {}
        actual = route.get('act') or ('REPLY' if 'reply' in route else 'none')
        expected = row['expected_act']
        topics = []
        if actual.startswith('Everyday(Apple'):
            # Include all offered choices; record the titles for manual review.
            ids = list(map(int, re.findall(r'\d+', actual)))
            topics = [guides[i]['topic'] + ': ' + guides[i]['task'] for i in ids]
        elif actual.startswith('Everyday(Guide('):
            topics = [builtins[int(re.search(r'Guide\((\d+)', actual)[1])]]
        elif actual.startswith('Settings(Guide('):
            topics = [actual]
        if expected.startswith('guide:'):
            good = any(re.search(expected[6:], t, re.I) for t in topics + [route.get('reply', '')])
        else:
            good = any(actual.startswith(e) for e in expected.split('|'))
        results.append(dict(row, actual=actual, topics=topics, reply=route.get('reply'),
                            correct=good, primary=row['request'] not in excluded))
    def counts(items):
        c = collections.Counter('pass' if r['correct'] else 'fail' for r in items)
        return dict(c, total=sum(c.values()))
    report = dict(engine_sha256=digest(a.engine), model_sha256=digest(a.model),
                  guide_sha256=digest(a.guide), suite_sha256=digest(suite),
                  primary=counts(r for r in results if r['primary']), all=counts(results),
                  areas={area: counts(r for r in results if r['area'] == area and r['primary'])
                         for area in sorted({r['area'] for r in results})}, results=results,
                  limitations='Action prefix/selected operand checks; guide topic checks allow offered choices. Reply labels check response presence, not factual quality. No actions or UI tested. Synthetic sample, not global accuracy.')
    a.output.parent.mkdir(parents=True, exist_ok=True)
    a.output.write_text(json.dumps(report, indent=2, ensure_ascii=False) + '\n')
    print(json.dumps({k: v for k, v in report.items() if k != 'results'}, indent=2))


if __name__ == '__main__':
    main()
