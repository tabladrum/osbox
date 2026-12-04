#!/usr/bin/env python3
"""Shadow comparison of the two interpreters on the same requests. Nothing runs:
both are asked only what they would do (`--route-lines` for the installed
arbitration of rules and model, `--interpret-lines` for the typed interpreter).

Scores every acceptance suite with the project's scorer (tools/evaluate-intent.py)
and the permanent phrases with their own expectations, lists every request the
installed path gets right and the typed one gets wrong, and counts where the typed
interpreter's outcomes come from (the migration scoreboard).
Usage: python3 tools/shadow.py [--out DIR] [--binary PATH] [--model PATH]"""
import argparse, collections, importlib.util, json, os, pathlib, subprocess, sys
ROOT = pathlib.Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("ev", ROOT / "tools/evaluate-intent.py")
ev = importlib.util.module_from_spec(spec); spec.loader.exec_module(ev)

def run(binary, flag, lines, env):
    out = subprocess.run([str(binary), flag], input="\n".join(l.replace("\n", " ") for l in lines) + "\n", capture_output=True, text=True, env=env, timeout=1800)
    rows = [json.loads(l) for l in out.stdout.splitlines()]
    if len(rows) != len(lines):
        raise SystemExit(f"{flag}: {len(rows)} results for {len(lines)} requests (crash?)\n{out.stderr[-600:]}")
    return rows

def actual(r):
    route = r["routed"] or {}
    return route.get("act") or ("REPLY" if "reply" in route else "none")

def pin_ok(want, r):
    route = r["routed"] or {}
    got = route.get("act") or ("reply:" + route["reply"] if "reply" in route else "none")
    neg = want.startswith("!"); w = want[1:] if neg else want
    return (w not in got) if neg else (got.startswith(w) or w in got)

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", type=pathlib.Path, default=ROOT / "validation/typed")
    ap.add_argument("--binary", type=pathlib.Path, default=ROOT / "target/release/osbox")
    ap.add_argument("--model", type=pathlib.Path, default=ROOT / "target/intent/intent.bin")
    ap.add_argument("--baseline-model", type=pathlib.Path, default=ROOT / "target/intent-legacy/intent.bin", help="the model the installed reader shipped with")
    a = ap.parse_args()
    env = {k: v for k, v in os.environ.items() if not k.startswith("OSBOX_")}
    # Experiment switches pass through; everything else OSBOX_ is reset.
    env.update({k: os.environ[k] for k in ("OSBOX_NO_PINS", "OSBOX_TYPED_FIRST", "OSBOX_INTENT_MIN") if k in os.environ})
    env.update(OSBOX_NO_WINDOWS="1", OSBOX_INTENT_MODEL=str(a.model.resolve()), HOME=os.environ["HOME"])
    a.out.mkdir(parents=True, exist_ok=True)
    total = collections.Counter(); sources = collections.Counter(); regress = []; table = []
    suites = sorted((ROOT / "tests/acceptance").glob("*.jsonl"))
    for suite in suites:
        rows = [json.loads(l) for l in suite.read_text().splitlines() if l.strip()]
        reqs = [r["request"] for r in rows]
        old = run(a.binary, "--route-lines", reqs, dict(env, OSBOX_PIPELINE="legacy", OSBOX_INTENT_MODEL=str(a.baseline_model.resolve()))); new = run(a.binary, "--interpret-lines", reqs, env)
        c = collections.Counter()
        for row, o, n in zip(rows, old, new):
            go, gn = ev.correct(row, actual(o)), ev.correct(row, actual(n))
            if go is None:
                continue
            c["judged"] += 1; c["old"] += go; c["new"] += gn
            sources[n["source"]] += 1
            offered = (not gn) and any(ev.correct(row, o2) for o2 in n.get("offers", []))
            c["offered"] += bool(offered)
            if go and not gn:
                regress.append({"offered": bool(offered), "suite": suite.name, "request": row["request"], "expected": row.get("expected_act") or row["expected_kind"], "installed": actual(o), "typed": actual(n), "source": n["source"], "reading": n.get("reading")})
            if gn and not go:
                c["gained"] += 1
        table.append((suite.name, c)); total.update(c)
    pins = [l.rstrip("\n").split("\t", 1) for l in open(ROOT / "src/actions/user_phrases.tsv") if "\t" in l and not l.startswith("#")]
    old = run(a.binary, "--route-lines", [p[0] for p in pins], dict(env, OSBOX_PIPELINE="legacy", OSBOX_INTENT_MODEL=str(a.baseline_model.resolve()))); new = run(a.binary, "--interpret-lines", [p[0] for p in pins], env)
    c = collections.Counter(judged=len(pins))
    for (req, want), o, n in zip(pins, old, new):
        go, gn = pin_ok(want, o), pin_ok(want, n)
        c["old"] += go; c["new"] += gn
        if go and not gn:
            regress.append({"suite": "permanent phrases", "request": req, "expected": want, "installed": actual(o), "typed": actual(n), "source": n["source"], "reading": n.get("reading")})
    table.append(("permanent phrases", c)); total.update(c)
    print(f"{'suite':38} {'judged':>6} {'installed':>9} {'typed':>6} {'asked, right choice offered':>27}")
    for name, c in table:
        print(f"{name:38} {c['judged']:6} {c['old']:9} {c['new']:6} {c['offered']:27}")
    print(f"{'TOTAL':38} {total['judged']:6} {total['old']:9} {total['new']:6} {total['offered']:27}")
    print("typed interpreter outcomes by source:", dict(sources.most_common()))
    print(f"installed right, typed wrong: {len(regress)}")
    (a.out / "shadow.json").write_text(json.dumps({"table": [(n, dict(c)) for n, c in table], "sources": dict(sources), "regressions": regress}, indent=1, ensure_ascii=False) + "\n")

main()
