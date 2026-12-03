#!/usr/bin/env python3
"""Rules versus the intent model on the same requests: the labeled acceptance
suite (tests/acceptance/labeled.jsonl) and the held-out generated examples (every
10th by hash, never trained on). Nothing runs: both use osbox --route-lines,
with the model switched off (OSBOX_INTENT=off) or on."""
import hashlib, json, os, subprocess, sys, collections, pathlib
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from intentlib import family
ROOT = pathlib.Path(__file__).resolve().parent.parent
MODES = [("rules", {"OSBOX_INTENT": "off"}), ("model first", {"OSBOX_INTENT": "on"}), ("model first, sure>=0.95", {"OSBOX_INTENT": "on", "OSBOX_INTENT_MIN": "0.95"}), ("rules first, model fallback", {"OSBOX_INTENT": "fallback", "OSBOX_INTENT_MIN": "0.5"})]
def run(lines, on):
    env = dict(os.environ, **on)
    out = subprocess.run([str(ROOT / "target/release/osbox"), "--route-lines"], input="\n".join(lines) + "\n", capture_output=True, text=True, env=env).stdout.splitlines()
    assert len(out) == len(lines)
    return [((json.loads(l)["routed"] or {}).get("act") or ("REPLY" if json.loads(l)["routed"] else None)) for l in out]
# 1. Held-out generated examples: right family?
held = []
for f in sorted((ROOT / "training/intents/generated").glob("examples*.jsonl")):
    for l in open(f):
        if l.strip():
            e = json.loads(l)
            if int(hashlib.sha256(e["request"].strip().lower().encode()).hexdigest(), 16) % 10 == 0:
                held.append(e)
if held:
    for name, on in MODES:
        got = run([e["request"] for e in held], on)
        right = sum(1 for e, a in zip(held, got) if family(a) == e["family"])
        print(f"held-out generated ({len(held)}): {name:28} right family {right} ({right/len(held):.1%})")
# 2. The labeled suite.
L = [json.loads(l) for l in open(ROOT / "tests/acceptance/labeled.jsonl")]
L = [x for x in L if x["expected_kind"] != "ambiguous"]
for name, on in MODES:
    got = run([x["request"] for x in L], on)
    c = collections.Counter()
    for x, a in zip(L, got):
        a = a or "none"
        if x["expected_kind"] == "action":
            ok = any(a.startswith(p.strip()) for p in (x["expected_act"] or "").split("|") if p.strip())
        else:
            ok = a == "REPLY" or a.startswith(("Everyday(Apple", "Everyday(Guide", "Settings(Guide")) or a == "none"
        c["right" if ok else "wrong"] += 1
    print(f"labeled suite ({len(L)}): {name:28} {dict(c)}")
