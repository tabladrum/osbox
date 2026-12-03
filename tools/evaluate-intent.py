#!/usr/bin/env python3
"""Reproducible acceptance comparison; --route-lines never executes actions.

Action expectations retain the suites' prefix/alternative matching. Guide/reply
expectations require an answer; only known conversational follow-ups may be null.
This measures the authored labels, not semantic correctness of arbitrary replies.
"""
import argparse
import collections
import hashlib
import json
import os
import pathlib
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
FOLLOW_UPS = {"yes", "no", "nope", "yeah do it", "why", "what now", "?", "fix it", "do it", "ok do it"}


def correct(row, actual):
    kind = row["expected_kind"]
    if kind == "ambiguous":
        return None
    allows_action = kind == "action" or kind.startswith("action or ")
    if allows_action and any(actual.startswith(prefix.strip()) for prefix in (row.get("expected_act") or "").split("|") if prefix.strip()):
        return True
    if kind == "action":
        return False
    if actual == "none":
        return row["request"].strip().lower() in FOLLOW_UPS
    return actual == "REPLY" or actual.startswith(("Everyday(Apple", "Everyday(Guide", "Settings(Guide"))


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def evaluate(binary, model, suite, mode):
    rows = [json.loads(line) for line in suite.read_text().splitlines() if line.strip()]
    env = {k: v for k, v in os.environ.items() if not k.startswith("OSBOX_INTENT")}
    env.update(OSBOX_INTENT={"rules": "off", "model": "on"}[mode], OSBOX_NO_WINDOWS="1", OSBOX_INTENT_MODEL=str(model))
    if mode == "model":
        probe = subprocess.run([str(binary), "--intent-lines"], input="open safari\n", env=env,
                               text=True, capture_output=True, check=True, timeout=60)
        if not json.loads(probe.stdout).get("family"):
            raise RuntimeError(f"The engine could not load the intent model: {model}")
    result = subprocess.run([str(binary), "--route-lines"], input="\n".join(row["request"] for row in rows) + "\n",
                            env=env, text=True, capture_output=True, check=True, timeout=600)
    routed = [json.loads(line) for line in result.stdout.splitlines()]
    if len(routed) != len(rows):
        raise RuntimeError(f"Expected {len(rows)} results, received {len(routed)}")
    records, counts = [], collections.Counter()
    for row, result in zip(rows, routed):
        if result["input"] != row["request"]:
            raise RuntimeError("Routing results do not match the requested input order")
        route = result["routed"] or {}
        actual = route.get("act") or ("REPLY" if "reply" in route else "none")
        good = correct(row, actual)
        counts["ambiguous" if good is None else "right" if good else "wrong"] += 1
        records.append(dict(row, actual=actual, correct=good))
    return {"suite": str(suite.relative_to(ROOT)) if suite.is_relative_to(ROOT) else str(suite),
            "suite_sha256": digest(suite), "mode": mode, "counts": dict(counts), "results": records}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suites", nargs="+", type=pathlib.Path)
    parser.add_argument("--binary", type=pathlib.Path, default=ROOT / "target/release/osbox")
    parser.add_argument("--model", type=pathlib.Path, default=ROOT / "target/intent/intent.bin")
    parser.add_argument("--mode", choices=["rules", "model", "both"], default="both")
    parser.add_argument("--output", type=pathlib.Path, required=True)
    args = parser.parse_args()
    binary, model = args.binary.resolve(), args.model.resolve()
    report = {"binary_sha256": digest(binary), "model_sha256": digest(model),
              "scoring": "action prefixes; guide/reply must return an answer; known follow-ups may return none", "runs": []}
    for suite in args.suites:
        for mode in (["rules", "model"] if args.mode == "both" else [args.mode]):
            run = evaluate(binary, model, suite.resolve(), mode)
            report["runs"].append(run)
            print(f"{suite.name} {mode}: {run['counts']}", flush=True)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n")


if __name__ == "__main__":
    main()
