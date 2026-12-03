#!/usr/bin/env python3
"""For each intent, a command template with numbered blanks: its canonical phrase
with each detail replaced by {0}, {1}… ("open {0}" for OpenApp(<s>)). A template is
kept only if filling it with the example's details routes back to the very same
action. Writes training/intents/templates.json."""
import json, pathlib, re, subprocess
ROOT = pathlib.Path(__file__).resolve().parent.parent
intents = json.loads((ROOT / "training/intents/intents.json").read_text())
STR = re.compile(r'"((?:[^"\\]|\\.)*)"'); NUM = re.compile(r'(?<![A-Za-z_])-?\d+(?:\.\d+)?(?![A-Za-z_])')
def slots_of(act):
    out = []
    STR.sub(lambda m: out.append(m.group(1)) or "", act)
    NUM.sub(lambda m: out.append(m.group(0)) or "", STR.sub("", act))
    return out
tpl = {}
for intent, info in intents.items():
    phrase, act = info["phrase"], info["act"]
    slots = slots_of(act)
    t = phrase
    ok = True
    for k, v in enumerate(slots):
        if not v:
            continue
        i = t.lower().find(v.lower())
        if i < 0:
            # A number shown differently (30 vs "30%") or a path expanded from a name.
            ok = False; break
        t = t[:i] + "{%d}" % k + t[i + len(v):]
    tpl[intent] = {"template": t if ok else None, "example": phrase, "slots": slots}
# Verify: fill each template with its own example details and route.
check = [(k, v["template"].format(*v["slots"])) for k, v in tpl.items() if v["template"] is not None]
out = subprocess.run([str(ROOT / "target/release/osbox"), "--route-lines"], input="\n".join(p for _, p in check) + "\n", capture_output=True, text=True, env={**__import__("os").environ, "OSBOX_INTENT": "off"}).stdout.splitlines()
bad = 0
for (k, p), l in zip(check, out):
    act = (json.loads(l)["routed"] or {}).get("act")
    if act != intents[k]["act"]:
        tpl[k]["template"] = None; bad += 1
good = sum(1 for v in tpl.values() if v["template"])
no_slots = sum(1 for v in tpl.values() if v["template"] and not v["slots"])
(ROOT / "training/intents/templates.json").write_text(json.dumps(tpl, indent=1, ensure_ascii=False))
print(f"{len(tpl)} intents: {good} usable templates ({no_slots} with no details, {good-no_slots} with details); {len(tpl)-good} need a hand look ({bad} failed the round trip)")
