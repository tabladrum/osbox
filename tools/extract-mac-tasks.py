#!/usr/bin/env python3
"""Lists every user task in Apple's current Mac User Guide (from the collected
official corpus in target/apple-official-corpus) and how OSBox handles each one.

Each guide topic ("Get captions of spoken and computer audio on Mac") has task
headings ("Turn Live Captions on or off"). For every task this records the steps
text, Apple's own "Open … settings for me" link when the section has one, and the
topic URL. It then asks OSBox (--route-lines, which never runs anything) what it
would do with the task's wording.

Output: target/apple-official-corpus/mac-tasks-full.jsonl, and a summary on stdout.
Usage: python3 tools/extract-mac-tasks.py [path/to/osbox]
"""
import html
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
CORPUS = ROOT / "target" / "apple-official-corpus"
# Apple's text stays out of the project: the full extraction lives next to the
# corpus; tools/build-macguide.py keeps only names, links and settings pages in
# training/mac-tasks.jsonl.
OUT = CORPUS / "mac-tasks-full.jsonl"
OSBOX = sys.argv[1] if len(sys.argv) > 1 else str(ROOT / "target" / "release" / "osbox")

SKIP_HEADINGS = {"mac user guide", "apple footer", "see also", "related topics", "learn more"}


def text_of(fragment: str) -> str:
    fragment = re.sub(r"<(script|style)[^>]*>.*?</\1>", " ", fragment, flags=re.S)
    fragment = re.sub(r"<br\s*/?>|</p>|</li>|</div>", "\n", fragment)
    fragment = re.sub(r"<[^>]+>", " ", fragment)
    lines = [re.sub(r"\s+", " ", html.unescape(l)).strip() for l in fragment.split("\n")]
    return "\n".join(l for l in lines if l)


def clean_steps(text: str) -> str:
    for stop in ("\nSee also", "\nHelpful?", "\nPublished Date", "\nCharacter limit"):
        at = text.find(stop)
        if at >= 0:
            text = text[:at]
    lines = [l for l in text.split("\n") if not ("for me" in l.lower() and l.lower().startswith("open "))]
    return "\n".join(lines).strip()


def tasks_in(raw: str, doc: str, title: str, url: str):
    """Task headings come from the page's HTML; each task's steps come from the
    clean extracted text, between its heading line and the next one."""
    body = raw[raw.find('class="apd-topic'):] if 'class="apd-topic' in raw else raw
    end = body.find("Apple Footer")
    body = body[:end] if end > 0 else body
    parts = re.split(r"(<h[23][^>]*>.*?</h[23]>)", body, flags=re.S)
    intro_links = re.findall(r'href="(x-apple\.systempreferences:[^"]+)"', parts[0]) if parts else []
    headings = []
    for i in range(1, len(parts) - 1, 2):
        heading = text_of(parts[i]).strip()
        if not heading or heading.lower() in SKIP_HEADINGS or heading == title:
            continue
        links = re.findall(r'href="(x-apple\.systempreferences:[^"]+)"', parts[i + 1])
        headings.append((heading, (links or intro_links or [""])[0]))
    lines = doc.split("\n")
    # Skip the page title line itself.
    starts = []
    for h, _ in headings:
        at = next((k for k, l in enumerate(lines) if l.strip() == h and k not in starts), None)
        starts.append(at)
    found = []
    for n, (h, link) in enumerate(headings):
        a = starts[n]
        if a is None:
            continue
        b = next((x for x in starts[n + 1:] if x is not None and x > a), len(lines))
        found.append({"task": h, "topic": title, "url": url, "settings": link, "steps": clean_steps("\n".join(lines[a + 1:b]))[:1500]})
    if not found:
        found.append({"task": title, "topic": title, "url": url, "settings": (intro_links or [""])[0], "steps": clean_steps("\n".join(lines[1:]))[:1500]})
    # The page's introduction (before the first task) belongs to the topic itself.
    intro = clean_steps("\n".join(lines[1:starts[0]])) if starts and starts[0] else ""
    for f in found:
        f["intro"] = intro[:600]
    return found


def main():
    records = [json.loads(l) for l in open(CORPUS / "records.jsonl")]
    current = [
        r for r in records
        if r.get("training_eligible") and "guide/mac-help" in (r.get("final_url") or "")
        and not re.search(r"/mac/\d", r.get("final_url") or "")
    ]
    tasks = []
    for r in current:
        try:
            raw = (CORPUS / r["raw_file"]).read_bytes().decode("utf-8", "ignore")
            doc = (CORPUS / r["file"]).read_text()
        except OSError:
            continue
        title = (r.get("title") or "").replace(" - Apple Support", "").strip()
        tasks.extend(tasks_in(raw, doc, title, r["final_url"]))
    # Dedupe identical task names within a topic.
    seen, unique = set(), []
    for t in tasks:
        key = (t["topic"], t["task"])
        if key not in seen:
            seen.add(key)
            unique.append(t)
    routed = subprocess.run([OSBOX, "--route-lines"], input="\n".join(t["task"] for t in unique) + "\n", capture_output=True, text=True).stdout.splitlines()
    for t, line in zip(unique, routed):
        r = json.loads(line)["routed"] or {}
        t["osbox"] = r.get("act") or ("reply" if "reply" in r else None)
        t["osbox_guide"] = bool(t["osbox"] and t["osbox"].startswith("Everyday(Guide"))
    for i, t in enumerate(unique):
        t["id"] = i
    OUT.write_text("".join(json.dumps(t, ensure_ascii=False) + "\n" for t in unique))
    acts = sum(1 for t in unique if t["osbox"] and t["osbox"] != "reply" and not t["osbox_guide"])
    guides = sum(1 for t in unique if t["osbox_guide"])
    replies = sum(1 for t in unique if t["osbox"] == "reply")
    none = sum(1 for t in unique if not t["osbox"])
    print(f"{len(current)} topics, {len(unique)} tasks -> {OUT}")
    print(f"  OSBox routes to an action: {acts}\n  to a hand-written guide: {guides}\n  to a fixed reply: {replies}\n  not understood: {none}")
    print(f"  tasks with Apple's own settings link: {sum(1 for t in unique if t['settings'])}")


if __name__ == "__main__":
    main()
