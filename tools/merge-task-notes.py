#!/usr/bin/env python3
"""Merges annotation files (id, is_task, phrasings, auto, how, risk; ids from the
numbering they were made against) into training/mac-tasks-annotated.jsonl, keyed
by topic and task name so re-extraction doesn't break them.
Usage: python3 tools/merge-task-notes.py NUMBERED_TASKS.jsonl OUT0.jsonl [OUT1 …]"""
import json, pathlib, sys
ROOT = pathlib.Path(__file__).resolve().parent.parent
numbered = {}
for l in open(sys.argv[1]):
    t = json.loads(l)
    numbered[t["id"]] = t
merged = {}
dest = ROOT / "training/mac-tasks-annotated.jsonl"
if dest.exists():
    for l in open(dest):
        a = json.loads(l)
        merged[(a["topic"], a["task"])] = a
for f in sys.argv[2:]:
    for l in open(f):
        a = json.loads(l)
        t = numbered[a["id"]]
        a.update(topic=t["topic"], task=t["task"])
        a.pop("id", None)
        merged[(t["topic"], t["task"])] = a
dest.write_text("".join(json.dumps(a, ensure_ascii=False) + "\n" for a in merged.values()))
print(f"{len(merged)} annotated tasks -> {dest}")
