#!/usr/bin/env python3
"""Turns everything OSBox already knows into labeled training data for the intent
model: every request is routed (osbox --route-lines, nothing runs) and its action is
reduced to an INTENT (the action with its details taken out: names, numbers, paths)
plus the details as SLOTS. Sources: router-model pairs, the permanent phrase test,
the labeled acceptance suite, Apple-guide phrasings and their task->command map.
Output: training/intents/seed.jsonl ({request, intent, slots, source}) and
training/intents/intents.json ({intent: {"phrase": canonical request, "slots": [...]}})."""
import json, pathlib, re, subprocess, collections, sys
ROOT = pathlib.Path(__file__).resolve().parent.parent
OSBOX = str(ROOT / "target/release/osbox")

def route(lines):
    out = subprocess.run([OSBOX, "--route-lines"], input="\n".join(lines) + "\n", capture_output=True, text=True, env={**__import__("os").environ, "OSBOX_INTENT": "off"}).stdout.splitlines()
    assert len(out) == len(lines), "routing stopped early"
    res = []
    for l in out:
        r = json.loads(l)["routed"] or {}
        res.append(r.get("act") or ("REPLY" if "reply" in r else None))
    return res

STR = re.compile(r'"((?:[^"\\]|\\.)*)"')
NUM = re.compile(r'(?<![A-Za-z_])-?\d+(?:\.\d+)?(?![A-Za-z_])')

def intent_of(act):
    """Settings(DarkMode(On)) stays as is; OpenApp("safari") -> OpenApp(<s>), slots ["safari"]."""
    if act is None:
        return None, []
    if act.startswith(("Everyday(Apple(", "Everyday(AppleChoices(", "Everyday(Guide(")):
        return "GUIDE", []
    slots = []
    def s(m):
        slots.append(m.group(1)); return "<s>"
    def n(m):
        slots.append(m.group(0)); return "<n>"
    shape = STR.sub(s, act)
    shape = NUM.sub(n, shape)
    return shape, slots

def main():
    pairs = []  # (request, phrase_to_route_or_None, source)
    for f in sorted((ROOT / "training/router").glob("*.jsonl")):
        if f.name == "macguide.jsonl":
            continue
        for l in open(f):
            if l.strip():
                e = json.loads(l)
                pairs.append((e["request"], e["phrase"] if e["phrase"] != "none" else None, "router:" + f.stem))
    for l in open(ROOT / "src/actions/user_phrases.tsv"):
        if "\t" in l and not l.startswith("#"):
            req, want = l.rstrip("\n").split("\t", 1)
            if not want.startswith("!"):
                pairs.append((req, req, "phrases"))
    # The labeled acceptance suite is a test: it is never trained on.
    suite = ROOT / "tests/acceptance/labeled.jsonl"
    for l in (open(suite) if False else []):
        x = json.loads(l)
        if x["expected_kind"] == "action" and x.get("expected_phrase"):
            pairs.append((x["request"], x["expected_phrase"], "suite"))
        elif x["expected_kind"] in ("guide", "reply"):
            pairs.append((x["request"], None if x["expected_kind"] == "reply" else "GUIDE", "suite"))
    mapped = {}
    for l in open(ROOT / "training/task-actions.tsv"):
        if l.strip() and not l.startswith("#"):
            t, p = l.rstrip("\n").split("\t"); mapped[t] = p
    for l in open(ROOT / "training/mac-tasks-annotated.jsonl"):
        a = json.loads(l)
        if a.get("is_task"):
            for p in a.get("phrasings", []):
                pairs.append((p, mapped.get(a["task"], "GUIDE"), "guide-task"))
    to_route = sorted({p for _, p, _ in pairs if p and p != "GUIDE"})
    acts = dict(zip(to_route, route(to_route)))
    rows, intents = [], {}
    for req, phrase, src in pairs:
        if phrase is None:
            intent, slots = "NONE", []
        elif phrase == "GUIDE":
            intent, slots = "GUIDE", []
        else:
            act = acts.get(phrase)
            if act in (None, "REPLY"):
                continue
            intent, slots = intent_of(act)
            if intent != "GUIDE":
                intents.setdefault(intent, {"phrase": phrase, "act": act, "count": 0})
                intents[intent]["count"] += 1
        rows.append({"request": req, "intent": intent, "slots": slots, "source": src})
    seen, uniq = set(), []
    # When the same request is labeled twice, the most deliberate source wins: the
    # permanent phrase test, then the guide-task mapping, then older router pairs.
    rank = {"phrases": 0, "guide-task": 1}
    rows.sort(key=lambda r: rank.get(r["source"].split(":")[0], 2))
    for r in rows:
        k = r["request"].strip().lower()
        if k not in seen:
            seen.add(k); uniq.append(r)
    (ROOT / "training/intents/seed.jsonl").write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in uniq))
    (ROOT / "training/intents/intents.json").write_text(json.dumps(intents, indent=1, ensure_ascii=False))
    c = collections.Counter(r["intent"] for r in uniq)
    per = collections.Counter(min(v, 20) for k, v in c.items() if k not in ("GUIDE", "NONE"))
    print(f"{len(uniq)} labeled requests, {len(intents)} intents (+GUIDE {c['GUIDE']}, NONE {c['NONE']})")
    print("examples per intent (capped at 20):", sorted(per.items()))

main()
