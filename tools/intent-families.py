#!/usr/bin/env python3
"""Groups intents into action FAMILIES: the action with everything that holds a
detail collapsed ("Apps(AddReminder { text: <s>, when: … })" -> "Apps(AddReminder)").
Fixed choices stay part of the family ("Settings(DarkMode(On))").
Writes training/intents/families.json: family -> {examples: [[request, act], …]}."""
import json, pathlib, re, collections
ROOT = pathlib.Path(__file__).resolve().parent.parent
import sys
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from intentlib import family, shape


seed = [json.loads(l) for l in open(ROOT / "training/intents/seed.jsonl")]
intents = json.loads((ROOT / "training/intents/intents.json").read_text())
fam = collections.defaultdict(lambda: {"intents": set(), "examples": []})
for r in seed:
    f = family(r["intent"])
    r["family"] = f
    if f not in ("GUIDE", "NONE"):
        fam[f]["intents"].add(r["intent"])
        if len(fam[f]["examples"]) < 12:
            fam[f]["examples"].append([r["request"], intents.get(r["intent"], {}).get("act", "")])
out = {k: {"intents": sorted(v["intents"]), "examples": v["examples"], "has_details": any("<s>" in i or "<n>" in i for i in v["intents"])} for k, v in sorted(fam.items())}
(ROOT / "training/intents/families.json").write_text(json.dumps(out, indent=1, ensure_ascii=False))
(ROOT / "training/intents/seed.jsonl").write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in seed))
c = collections.Counter(r["family"] for r in seed)
print(len(out), "families,", sum(1 for v in out.values() if v["has_details"]), "with details;", "examples per family: median", sorted(c[k] for k in out)[len(out)//2], "min", min(c[k] for k in out))
