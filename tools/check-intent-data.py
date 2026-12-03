#!/usr/bin/env python3
"""Checks generated intent data before it is used for training.
Usage: python3 tools/check-intent-data.py TEMPLATES.jsonl EXAMPLES.jsonl
TEMPLATES lines: {"family": F, "template": "open {app}", "slots": ["app"]}
EXAMPLES lines:  {"family": F, "request": "...", "slots": {"app": "Safari"}}
Checks: every family has one template; each slot value appears word for word in its
request; each template filled with that example's slot values routes (osbox
--route-lines, nothing runs) to the same family. Prints problems; exit 1 if any."""
import collections, json, sys
sys.path.insert(0, str(__import__("pathlib").Path(__file__).resolve().parent))
from intentlib import route, family
tpls = {}
for l in open(sys.argv[1]):
    if l.strip():
        t = json.loads(l); tpls[t["family"]] = t
ex = [json.loads(l) for l in open(sys.argv[2]) if l.strip()]
problems = []
fills = []
for k, e in enumerate(ex):
    t = tpls.get(e["family"])
    if not t:
        problems.append(f"no template for family {e['family']}"); continue
    for name, val in e.get("slots", {}).items():
        if name not in t["slots"]:
            problems.append(f"line {k+1}: slot {name} not in template {t['template']}")
        if val.lower() not in e["request"].lower():
            problems.append(f"line {k+1}: slot value {val!r} is not in the request {e['request']!r}")
    missing = [s for s in t["slots"] if s not in e.get("slots", {})]
    if missing:
        problems.append(f"line {k+1}: missing slots {missing} for {e['request']!r}")
        continue
    fills.append((k, e["family"], t["template"].format(**e.get("slots", {}))))
got = route([f for _, _, f in fills])
wrong = collections.Counter()
for (k, fam, filled), act in zip(fills, got):
    if family(act) != fam:
        wrong[fam] += 1
        if wrong[fam] <= 2:
            problems.append(f"line {k+1}: template filled as {filled!r} routes to {act}, not {fam}")
per = collections.Counter(e["family"] for e in ex)
print(f"{len(ex)} examples, {len(per)} families, {len(tpls)} templates; {len(problems)} problems; families with <20 examples: {sum(1 for f in tpls if per[f] < 20)}")
for p in problems[:60]:
    print("  ", p)
sys.exit(1 if problems else 0)
