#!/usr/bin/env python3
"""Builds src/actions/macguide.json.gz from OSBox-authored short guidance,
task/link metadata (training/mac-tasks.jsonl), plus everyday
phrasings and an automation verdict per task (training/mac-tasks-annotated.jsonl,
matched by topic and task name). Tasks that aren't user tasks are left out."""
import gzip, json, os, pathlib
ROOT = pathlib.Path(__file__).resolve().parent.parent
FULL = ROOT / "target/apple-official-corpus/mac-tasks-full.jsonl"
LIST = ROOT / "training/mac-tasks.jsonl"
tasks = [json.loads(l) for l in open(LIST)]
notes = {}
ann = ROOT / "training/mac-tasks-annotated.jsonl"
if ann.exists():
    for l in open(ann):
        a = json.loads(l)
        notes[(a["topic"], a["task"])] = a
import re
# Apple's steps say "choose Apple menu > System Settings, then click X in the sidebar":
# the page each section opens directly.
PANES = {
    "Accessibility": "com.apple.Accessibility-Settings.extension", "General": "com.apple.systempreferences.GeneralSettings",
    "Keyboard": "com.apple.Keyboard-Settings.extension", "Displays": "com.apple.Displays-Settings.extension",
    "Menu Bar": "com.apple.ControlCenter-Settings.extension", "Control Center": "com.apple.ControlCenter-Settings.extension",
    "Desktop & Dock": "com.apple.Desktop-Settings.extension", "Users & Groups": "com.apple.Users-Groups-Settings.extension",
    "Privacy & Security": "com.apple.settings.PrivacySecurity.extension", "Sound": "com.apple.Sound-Settings.extension",
    "Lock Screen": "com.apple.Lock-Screen-Settings.extension", "Battery": "com.apple.Battery-Settings.extension",
    "Network": "com.apple.Network-Settings.extension", "Bluetooth": "com.apple.BluetoothSettings",
    "Appearance": "com.apple.Appearance-Settings.extension", "Printers & Scanners": "com.apple.Print-Scan-Settings.extension",
    "Trackpad": "com.apple.Trackpad-Settings.extension", "Mouse": "com.apple.Mouse-Settings.extension",
    "Wi-Fi": "com.apple.wifi-settings-extension", "Energy": "com.apple.Battery-Settings.extension",
    "Touch ID & Password": "com.apple.Touch-ID-Settings.extension", "Wallet & Apple Pay": "com.apple.WalletSettingsExtension",
    "Notifications": "com.apple.Notifications-Settings.extension", "Family": "com.apple.Family-Settings.extension",
    "Screen Time": "com.apple.Screen-Time-Settings.extension", "Focus": "com.apple.Focus-Settings.extension",
    "Siri": "com.apple.Siri-Settings.extension", "Spotlight": "com.apple.Spotlight-Settings.extension",
    "Software Update": "com.apple.Software-Update-Settings.extension", "Date & Time": "com.apple.Date-Time-Settings.extension",
    "Wallpaper": "com.apple.Wallpaper-Settings.extension", "Screen Saver": "com.apple.ScreenSaver-Settings.extension",
}
def pane_in(text):
    m = re.search(r"System Settings,(?: then)? click ([^.]+?)\s+in the sidebar", text.replace("\u00a0", " "))
    if not m:
        return ""
    name = re.sub(r"\s+", " ", m.group(1)).strip()
    name = "Mouse" if name.startswith("Mouse") else name
    return "x-apple.systempreferences:" + PANES[name] if name in PANES else ""

# For fair tests: phrasings listed in HOLDOUT_FILE (JSON lines with "request") are left out.
hidden = set()
if os.environ.get("HOLDOUT_FILE"):
    hidden = {json.loads(l)["request"].strip().lower() for l in open(os.environ["HOLDOUT_FILE"]) if l.strip()}

# When a fresh extraction is present, refresh the project's task list from it,
# keeping only navigation metadata: task and page names, the link, the
# settings page and whether Apple's page has real content. Apple's text is dropped.
if FULL.exists():
    full = [json.loads(l) for l in open(FULL)]
    tasks = [{"id": t.get("id"), "task": t["task"], "topic": t["topic"], "url": t["url"],
              "settings": t["settings"] or pane_in(t.get("steps", "") + " " + t.get("intro", "")),
              "has_text": len(t["steps"]) >= 40 or len(t.get("intro", "")) >= 40,
              "osbox": t.get("osbox")} for t in full]
# OSBox's own summary and search keywords for each task.
summaries = {}
for l in open(ROOT / "training/mac-task-summaries.jsonl"):
    r = json.loads(l)
    key = (r["topic"], r["task"])
    if key in summaries:
        raise ValueError(f"Duplicate authored summary: {key}")
    summaries[key] = r

out = []
for t in tasks:
    a = notes.get((t["topic"], t["task"]), {})
    if a and not a.get("is_task", True):
        continue
    s = summaries.get((t["topic"], t["task"]))
    if not t.get("has_text", True):
        continue
    if not s or not s["summary"].strip():
        raise ValueError(f"Missing authored guidance for {t['topic']}: {t['task']}")
    out.append({
        "task": t["task"], "topic": t["topic"], "url": t["url"], "settings": t["settings"],
        "steps": s["summary"], "intro": "", "kw": " ".join(s["keywords"]),
        "say": [p for p in (a.get("phrasings", [])[:-1] if os.environ.get("HOLDOUT") else a.get("phrasings", [])) if p.strip().lower() not in hidden], "auto": a.get("auto", ""), "how": a.get("how", ""),
    })
data = json.dumps(out, ensure_ascii=False, separators=(",", ":")).encode()
dest = ROOT / "src/actions/macguide.json.gz"
if FULL.exists():
    LIST.write_text("".join(json.dumps(t, ensure_ascii=False) + "\n" for t in tasks))
dest.write_bytes(gzip.compress(data, 9, mtime=0))
print(f"{len(out)} tasks ({sum(1 for o in out if o['say'])} with phrasings) -> {dest} ({dest.stat().st_size // 1024} KB)")
