#!/usr/bin/env python3
"""Writes training/intents/generated/examples-behavior-auto.jsonl: for each
operation, existing imperative requests turned into "how do I …" (behaviour
explain) and "don't …" (behaviour prohibit) forms, so the model learns what the
person wants done with an operation separately from which operation it is.
Deterministic. Hand-written natural examples live in examples-behavior.jsonl."""
import collections, json, pathlib, random, sys
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from intentdata import load_data, ROOT

VERBS = set("""turn open show set make find play start stop close quit delete remove move copy rename create add check list put mute unmute
empty eject lock restart shut connect disconnect join forget block unblock enable disable switch change increase decrease raise lower send
email text call schedule cancel remind record take convert compress zip unzip merge split rotate resize print scan install uninstall update
run build test commit push pull save undo clean clear hide unhide pause resume skip search look launch reset restore back backup keep share
sync sort tidy organize organise trash duplicate tag reveal export import download upload translate read speak paste pin dim brighten activate
deactivate toggle flip kill force sleep wake log sign encrypt erase format name label stash checkout fetch clone init revert discard stage
unstage rebase squash amend shuffle like extract crop trim free wipe archive attach reply forward compose message facetime dial allow deny""".split())
EXPLAIN = ["how do i {r}", "how can i {r}", "how to {r}", "how would i {r}", "what's the way to {r}", "show me how to {r}", "tell me how to {r}",
           "can you explain how to {r}", "what are the steps to {r}", "teach me how to {r}", "how do you {r}", "i'd like to know how to {r}",
           "is there a way to {r} myself", "what do i need to do to {r}", "walk me through how to {r}", "where do i go to {r}",
           "what's the trick to {r}", "i want to learn to {r} on my own", "how does one {r}", "how would somebody {r}", "any idea how to {r}",
           "what's the procedure to {r}", "explain to me how i can {r}", "i can never remember how to {r}", "which menu lets me {r}",
           "if i wanted to {r}, how would i do it", "how am i supposed to {r}", "what's the keyboard shortcut to {r}", "{r}: how is that done",
           "could you describe how to {r}", "where's the option to {r}", "not asking you to do it, just tell me how to {r}"]
PROHIBIT = ["don't {r}", "do not {r}", "please don't {r}", "never {r}", "i don't want you to {r}", "you must not {r}", "whatever you do, don't {r}",
            "no, don't {r}", "stop, don't {r}", "hold on, don't {r}", "wait, don't {r}", "definitely don't {r}", "i didn't ask you to {r}",
            "there's no need to {r}", "{r}? no, don't do that", "do not {r}, please", "don't {r} yet", "let's not {r}",
            "you shouldn't {r}", "i'd rather you didn't {r}", "i'm not asking you to {r}", "under no circumstances should you {r}",
            "make sure you don't {r}", "be careful not to {r}", "i never want you to {r}", "it's not time to {r} yet", "cancel that, don't {r}",
            "i don't need you to {r}", "nobody asked you to {r}", "please never {r}", "you're not allowed to {r}", "i forbid you to {r}",
            "no need to {r} right now", "hold off, do not {r}", "dont {r}", "pls dont {r}", "{r} is the last thing i want right now",
            "not yet, don't {r} until i say so", "skip it, i don't want to {r}", "promise me you won't {r}", "you won't {r}, right? don't",
            "i changed my mind, don't {r}", "nope, do not {r}", "it would be a mistake to {r}, so don't", "do NOT {r}", "abort, don't {r}"]

def main():
    templates, rows, _ = load_data()
    rng = random.Random(11)
    by = collections.defaultdict(list)
    for r in rows:
        fam = r["family"]
        if fam in ("GUIDE", "NONE") or r.get("behavior"):
            continue
        words = r["request"].split()
        if not words or words[0].lower() not in VERBS or len(words) > 12 or "?" in r["request"]:
            continue
        has_slots = bool(templates.get(fam, {}).get("slots"))
        # Requests of operations with details need their details marked.
        if has_slots and not (r.get("spans") and r.get("slots")):
            continue
        by[fam].append(r)
    out = []
    for fam in sorted(by):
        pool = by[fam][:]
        rng.shuffle(pool)
        for kind, forms, n in (("explain", EXPLAIN, 6), ("prohibit", PROHIBIT, 8)):
            for r in pool[:n] if len(pool) >= n else (pool * n)[:n]:
                base = r["request"].strip().rstrip(".!")
                # "show me X" has no natural "how do I" form.
                if kind == "explain" and base.lower().startswith(("show me", "tell me", "give me", "remind me", "let me")):
                    continue
                first = base[0].lower() + base[1:] if not base.split()[0].isupper() else base
                text = rng.choice(forms).format(r=first)
                out.append({"family": fam, "request": text, "slots": r.get("slots", {}) if r.get("spans") else {}, "behavior": kind})
    seen, uniq = set(), []
    for o in out:
        if o["request"] not in seen:
            seen.add(o["request"]); uniq.append(o)
    dest = ROOT / "training/intents/generated/examples-behavior-auto.jsonl"
    dest.write_text("".join(json.dumps(o, ensure_ascii=False) + "\n" for o in uniq))
    c = collections.Counter(o["behavior"] for o in uniq)
    print(f"{len(uniq)} rows for {len(by)} operations -> {dest.name}: {dict(c)}")

main()
