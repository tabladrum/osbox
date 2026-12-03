#!/usr/bin/env python3
"""Builds src/actions/wording.json.gz: everyday wordings for OSBox's own commands,
searched (offline, like the Mac guide) when a request doesn't match a command
directly. Sources: the request -> command pairs written for the router model
(training/router/*.jsonl, except the guide file) and the phrasings of Apple guide
tasks that OSBox can do itself (training/task-actions.tsv maps task -> command).
HOLDOUT_FILE (JSON lines with "request") leaves those wordings out, for fair tests."""
import gzip, json, os, pathlib
ROOT = pathlib.Path(__file__).resolve().parent.parent
hidden = set()
if os.environ.get("HOLDOUT_FILE"):
    hidden = {json.loads(l)["request"].strip().lower() for l in open(os.environ["HOLDOUT_FILE"]) if l.strip()}
pairs = {}
for f in sorted((ROOT / "training/router").glob("*.jsonl")):
    if f.name == "macguide.jsonl":
        continue
    for l in open(f):
        if l.strip():
            e = json.loads(l)
            if e["phrase"] != "none":
                pairs[e["request"].strip().lower()] = e["phrase"]
task_phrase = {}
for l in open(ROOT / "training/task-actions.tsv"):
    if l.strip() and not l.startswith("#"):
        task, phrase = l.rstrip("\n").split("\t")
        task_phrase[task] = phrase
for l in open(ROOT / "training/mac-tasks-annotated.jsonl"):
    a = json.loads(l)
    if a["task"] in task_phrase:
        for p in a.get("phrasings", []):
            pairs[p.strip().lower()] = task_phrase[a["task"]]
pairs = {k: v for k, v in pairs.items() if k not in hidden}
rows = [{"say": k, "phrase": v} for k, v in sorted(pairs.items())]
dest = ROOT / "src/actions/wording.json.gz"
dest.write_bytes(gzip.compress(json.dumps(rows, separators=(",", ":")).encode(), 9, mtime=0))
print(f"{len(rows)} wordings for {len(set(pairs.values()))} commands -> {dest} ({dest.stat().st_size // 1024} KB)")
