#!/usr/bin/env python3
"""Re-checks the labeled acceptance suite (JSON lines: request, expected_kind
action|guide|reply|ambiguous, expected_act, got, verdict) against the current
build with `osbox --route-lines` (runs nothing). Reports what is right now, what
got fixed and what regressed. Usage: python3 tools/check-suite.py SUITE.jsonl"""
import collections, json, subprocess, sys
L = [json.loads(l) for l in open(sys.argv[1])]
out = subprocess.run(["target/release/osbox", "--route-lines"], input="\n".join(x["request"] for x in L) + "\n", capture_output=True, text=True, env={**__import__("os").environ, "OSBOX_INTENT": "off"}).stdout.splitlines()
assert len(out) == len(L), "routing stopped early (a crash?)"
def now_of(line):
    r = json.loads(line)["routed"] or {}
    return r.get("act") or ("reply" if "reply" in r else "none")
# Follow-ups ("yes", "why", "what now") are answered by the engine from the last
# reply, before routing; --route-lines shows "none" for them.
FOLLOW_UPS = {"yes", "no", "nope", "yeah do it", "why", "what now", "?", "fix it", "do it", "ok do it"}

def ok(x, now):
    k = x["expected_kind"]
    if k == "ambiguous":
        return None
    before = x.get("got") or "none"
    before = "reply" if before.startswith("REPLY") else before
    if x["verdict"] in ("right", "guide-ok") and now == before:
        return True
    if k == "action":
        alts = [a.strip() for a in (x["expected_act"] or "").split("|") if a.strip()]
        return any(now.startswith(a) or now.startswith(a.rstrip('"')) for a in alts)
    if x["request"].strip().lower() in FOLLOW_UPS and now == "none":
        return True
    # guide or reply expected: any how-to answer, and the old one if it was judged right
    howto = now.startswith(("Everyday(Apple", "Everyday(Guide", "Settings(Guide")) or now == "reply"
    return howto if x["verdict"] != "guide-ok" else (now == x["got"] or howto)
c = collections.Counter(); changes = []
for x, line in zip(L, out):
    now = now_of(line)
    good = ok(x, now)
    was = x["verdict"] in ("right", "guide-ok")
    if good is None:
        c["ambiguous"] += 1; continue
    c["right" if good else "wrong"] += 1
    if good and not was: c["fixed"] += 1
    if was and not good:
        c["REGRESSED"] += 1; changes.append(("REGRESSED", x["request"], (x["got"] or "none")[:50], now[:50]))
    if not good and not was:
        changes.append(("still", x["request"], (x["expected_act"] or x["expected_kind"])[:45], now[:50]))
print(dict(c))
for ch in changes: print("  ", ch)
