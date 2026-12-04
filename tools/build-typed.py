#!/usr/bin/env python3
"""Builds src/actions/typed.json: for each operation the intent model can name, a
typed template that turns the request's details straight into the action, with no
English sentence generated or parsed at run time.

`osbox --derive-typed` (runs nothing) derives each template from the operation's
examples and keeps it only if building from the details reproduces the action on at
least 90% of them. Operations that fail are reported and keep the older path.
Writes the registry and validation/typed/derivation.json.
Usage: python3 tools/build-typed.py [--report-only]"""
import collections, json, os, pathlib, subprocess, sys
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from intentdata import load_data, ROOT

templates, rows, _ = load_data()
by_family = collections.defaultdict(list)
for r in rows:
    if r.get("spans") and r["family"] in templates:
        by_family[r["family"]].append({"request": r["request"], "slots": r.get("slots", {})})
from intentlib import family as family_of
variants = collections.defaultdict(list)
for shape, info in json.loads((ROOT / "training/intents/intents.json").read_text()).items():
    variants[family_of(shape)].append(info["phrase"])
jobs = []
for fam, t in sorted(templates.items()):
    ex = by_family.get(fam, [])
    if not t["slots"]:
        # Any wording of this operation will do: the first ones the parser still
        # reads as this operation give its (constant) action.
        ex = [{"request": t["template"], "slots": {}}] + [{"request": r["request"], "slots": {}} for r in rows if r["family"] == fam][:40]
    jobs.append({"family": fam, "template": t["template"], "slots": t["slots"], "examples": ex,
                 # Wordings without marked details (for defaults), and the canonical
                 # wording of every action shape under this name (to catch lumping).
                 "plain": [r["request"] for r in rows if r["family"] == fam and not r.get("spans")][:60],
                 "variants": variants.get(fam, [])})
# Operations that only have examples (no canonical wording): typed when every
# wording gives the same action, i.e. they take no details.
for fam in sorted({r["family"] for r in rows} - set(templates) - {"GUIDE", "NONE"}):
    ex = [{"request": r["request"], "slots": {}} for r in rows if r["family"] == fam][:40]
    jobs.append({"family": fam, "template": ex[0]["request"], "slots": [], "examples": ex, "plain": [], "variants": variants.get(fam, [])})
env = {**os.environ, "OSBOX_INTENT": "off", "OSBOX_NO_WINDOWS": "1"}
out = subprocess.run([str(ROOT / "target/release/osbox"), "--derive-typed"], input="\n".join(json.dumps(j) for j in jobs) + "\n",
                     capture_output=True, text=True, env=env, check=True).stdout.splitlines()
results = [json.loads(l) for l in out]
assert len(results) == len(jobs)
typed = {r["family"]: r["typed"] for r in results if r["typed"]}
report = pathlib.Path(ROOT / "validation/typed"); report.mkdir(parents=True, exist_ok=True)
(report / "derivation.json").write_text(json.dumps(results, indent=1, ensure_ascii=False) + "\n")
if "--report-only" not in sys.argv:
    (ROOT / "src/actions/typed.json").write_text(json.dumps(typed, indent=1, ensure_ascii=False, sort_keys=True) + "\n")
with_slots = [r for r in results if any(j["family"] == r["family"] and j["slots"] for j in jobs)]
slot_fams = {j["family"] for j in jobs if j["slots"]}
ok_plain = sum(1 for r in results if r["typed"] and r["family"] not in slot_fams)
ok_slots = sum(1 for r in results if r["typed"] and r["family"] in slot_fams)
confirm = sum(1 for t in typed.values() if t.get("confirm"))
defaults = sum(1 for t in typed.values() for h in t["holes"] if "default" in h)
print(f"  of the typed: {confirm} need the rules to confirm (one name, several actions); {defaults} details have defaults")
print(f"{len(results)} operations: typed {len(typed)} ({ok_plain} of {len(results)-len(slot_fams)} without details, {ok_slots} of {len(slot_fams)} with details)")
why = collections.Counter(r["why"] for r in results if not r["typed"])
for w, n in why.most_common():
    print(f"  not typed ({n}): {w}")
