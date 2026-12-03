#!/usr/bin/env python3
"""Merges generated intent data (templatesN.jsonl / examplesN.jsonl from the data
generators) into training/intents/generated/, relabelling each example with the
family its template really routes to today (tools/intentlib.family), and reports
families that still have too few examples.
Usage: python3 tools/merge-intent-data.py DIR [DIR …]"""
import collections, json, pathlib, sys
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from intentlib import route, family, ROOT
GEN = ROOT / "training/intents/generated"
GEN.mkdir(parents=True, exist_ok=True)
tpls, exs = {}, []
for d in sys.argv[1:]:
    d = pathlib.Path(d)
    for f in sorted(d.glob("templates*.jsonl")):
        for l in open(f):
            if l.strip():
                t = json.loads(l); tpls[t["family"]] = t
    for f in sorted(d.glob("examples*.jsonl")):
        exs += [json.loads(l) for l in open(f) if l.strip()]
# Where does each family's template go, filled with its first example's details?
first = {}
for e in exs:
    first.setdefault(e["family"], e)
fams = [f for f in tpls if f in first]
filled = [tpls[f]["template"].format(**first[f].get("slots", {})) for f in fams]
newfam = {f: family(a) for f, a in zip(fams, route(filled))}
out_t, out_e, moved = {}, [], collections.Counter()
for f, t in tpls.items():
    nf = newfam.get(f)
    if not nf or nf in ("NONE", None, "REPLY"):
        continue
    if nf == "GUIDE":
        continue
    if nf != f:
        moved[(f, nf)] += 1
    out_t[nf] = dict(t, family=nf)
for e in exs:
    nf = newfam.get(e["family"])
    if not nf or nf in ("NONE", None, "REPLY"):
        continue
    if nf == "GUIDE":
        out_e.append({"family": "GUIDE", "request": e["request"], "slots": {}})
    else:
        out_e.append(dict(e, family=nf))
(GEN / "templates.jsonl").write_text("".join(json.dumps(t, ensure_ascii=False) + "\n" for t in out_t.values()))
(GEN / "examples.jsonl").write_text("".join(json.dumps(e, ensure_ascii=False) + "\n" for e in out_e))
print(f"{len(out_e)} examples, {len(out_t)} families with templates; relabelled {len(moved)} families:")
for (a, b), _ in moved.items():
    print(f"   {a} -> {b}")
# Families known from OSBox's actions that still lack generated data.
fam = json.loads((ROOT / "training/intents/families.json").read_text())
per = collections.Counter(e["family"] for e in out_e)
missing = [f for f in fam if per[f] < 15]
(ROOT / "training/intents/missing.json").write_text(json.dumps({f: fam[f] for f in missing}, indent=1, ensure_ascii=False))
print(f"{len(missing)} families with fewer than 15 generated examples -> training/intents/missing.json")
