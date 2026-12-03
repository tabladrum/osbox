"""Reproducible, authored native-macOS SFT examples. Never executes action scripts.

This is a bootstrap corpus, not evidence of complete macOS coverage. Validation
uses different phrasings from the same author/families. tests/planner_cases.json
is excluded verbatim and remains a regression set, not an independent final set.
"""
import hashlib
import itertools
import json
import pathlib
import random
import shlex
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
EXPANDED = "--expanded" in sys.argv
OUT = ROOT / ("training/planner-data-expanded" if EXPANDED else "training/planner-data")
SYSTEM = (ROOT / "training/planner-system.txt").read_text().strip()
records = []

def add(family, request, script="", summary="", action="run"):
    if script:
        check = subprocess.run(["/bin/zsh", "-f", "-n", "-c", script], capture_output=True)
        if check.returncode:
            raise ValueError((request, script, check.stderr))
    response = {"action": action, "script": script, "summary": summary or request.rstrip("?.")}
    records.append({"family": family, "request": request, "messages": [
        {"role": "system", "content": SYSTEM},
        {"role": "user", "content": request},
        {"role": "assistant", "content": json.dumps(response, ensure_ascii=False)}]})

facts = [
    ("the DNS resolver configuration", "scutil --dns"),
    ("the proxy configuration", "scutil --proxy"),
    ("all network hardware ports", "networksetup -listallhardwareports"),
    ("all configured network services", "networksetup -listallnetworkservices"),
    ("the network interfaces", "ifconfig"),
    ("routing information", "netstat -rn"),
    ("the computer name", "scutil --get ComputerName"),
    ("the local hostname", "scutil --get LocalHostName"),
    ("disk partitions", "diskutil list"),
    ("mounted volumes", "mount"),
    ("free disk space", "df -h"),
    ("my battery status and power source", "pmset -g batt"),
    ("power management settings", "pmset -g"),
    ("power assertions", "pmset -g assertions"),
    ("the macOS version", "sw_vers"),
    ("the processor architecture", "uname -m"),
    ("the macOS version and architecture", "sw_vers; uname -m"),
    ("total memory in bytes", "sysctl -n hw.memsize"),
    ("the number of logical CPUs", "sysctl -n hw.logicalcpu"),
    ("current memory statistics", "vm_stat"),
    ("all processes", "ps aux"),
    ("one sample of process activity", "top -l 1"),
    ("how long this Mac has been running", "uptime"),
    ("the current user", "id -un"),
    ("the current date and time", "date"),
    ("the timezone abbreviation", "date +%Z"),
    ("current audio settings", "osascript -e 'get volume settings'"),
    ("the output volume", "osascript -e 'output volume of (get volume settings)'"),
    ("my existing Shortcuts", "shortcuts list"),
    ("the clipboard text", "pbpaste"),
    ("Finder preferences", "defaults read com.apple.finder"),
    ("Dock preferences", "defaults read com.apple.dock"),
    ("global user preferences", "defaults read NSGlobalDomain"),
    ("file metadata for report.pdf", "mdls 'report.pdf'"),
    ("the size of report.pdf in bytes", "stat -f '%z' 'report.pdf'"),
    ("the MIME type of report.pdf", "file --mime-type 'report.pdf'"),
    ("logged-in users", "who"),
    ("my shell environment", "env"),
]
for topic, script in facts:
    for verb in ["Show me", "Display", "Report", "Print", "Inspect"]:
        add("facts:" + script.split()[0], f"{verb} {topic}.", script)

for topic, datatype in [
    ("Bluetooth", "SPBluetoothDataType"), ("USB", "SPUSBDataType"),
    ("audio", "SPAudioDataType"), ("displays", "SPDisplaysDataType"),
    ("hardware", "SPHardwareDataType"), ("storage", "SPStorageDataType"),
    ("network", "SPNetworkDataType"), ("power", "SPPowerDataType"),
    ("software", "SPSoftwareDataType"), ("Thunderbolt", "SPThunderboltDataType")]:
    for request in [f"Give me the {topic} system report", f"Inspect {topic} hardware information", f"Show system_profiler information about {topic}"]:
        add("hardware", request, "system_profiler " + datatype)

for volume in [0, 5, 10, 20, 30, 40, 50, 60, 75, 80, 90, 100]:
    for request in [f"Set output volume to {volume}%", f"Change speaker volume to {volume} percent", f"Make the sound volume {volume}"]:
        add("volume", request, f"osascript -e 'set volume output volume {volume}'")
for request, script in [
    ("Mute the speakers", "osascript -e 'set volume output muted true'"),
    ("Unmute the speakers", "osascript -e 'set volume output muted false'"),
    ("Show filename extensions", "defaults write NSGlobalDomain AppleShowAllExtensions -bool true"),
    ("Hide filename extensions", "defaults write NSGlobalDomain AppleShowAllExtensions -bool false"),
    ("Validate preferences.plist", "plutil -lint 'preferences.plist'"),
    ("Convert preferences.plist to JSON on stdout", "plutil -convert json -o - 'preferences.plist'"),
    ("Speak the words Welcome home", "say 'Welcome home'"),
    ("Copy Hello world to the clipboard", "printf '%s' 'Hello world' | pbcopy")]:
    for prefix in ["", "Please ", "Can you "]:
        add("native-actions", prefix + request, script)

apps = ["Finder", "Safari", "Mail", "Calendar", "Notes", "Reminders", "Preview", "Calculator", "TextEdit", "Music", "Photos", "Contacts", "Maps", "Dictionary", "Shortcuts", "System Settings", "Activity Monitor", "Disk Utility", "Terminal", "Console", "Automator", "QuickTime Player", "Font Book", "Time Machine", "Books", "Chess", "Clock"]
for name in apps:
    for verb in ["Open", "Launch", "Start"]:
        add("launch-app", f"{verb} {name}", "open -a " + shlex.quote(name))
for name in ["Finder", "Notes", "Mail", "Calendar", "Reminders", "Music"]:
    path = "/System/Library/CoreServices/Finder.app" if name == "Finder" else f"/System/Applications/{name}.app"
    add("scripting-discovery", f"Show which scripting commands {name} supports", "sdef " + shlex.quote(path))

for folder, extension in itertools.product(["Desktop", "Documents", "Downloads"], ["pdf", "txt", "png", "jpg", "csv", "zip", "mp4", "json"]):
    script = f'find "$HOME/{folder}" -type f -iname \'*.{extension}\''
    for request in [f"Find all {extension.upper()} files under {folder}", f"List {extension} files recursively in my {folder}"]:
        add("find-extension", request, script)
    add("count-extension", f"Count {extension} files recursively in {folder}", script + " | wc -l")
for folder, days in itertools.product(["Desktop", "Documents", "Downloads"], [1, 3, 7, 14, 30]):
    add("find-age", f"Find files in {folder} modified within the last {days} days", f'find "$HOME/{folder}" -type f -mtime -{days}')
for filename in ["report.txt", "Quarterly report.pdf", "résumé.pdf", "data.csv", "archive.zip", "photo.jpg"]:
    quoted = shlex.quote(filename)
    add("checksum", f"Compute a SHA-256 hash for {filename}", f"shasum -a 256 {quoted}")
    add("file-size", f"Print the byte size of {filename}", f"stat -f '%z' {quoted}")
    add("file-type", f"Determine the file type of {filename}", f"file {quoted}")
for name in ["Invoices", "Reports 2026", "Photos", "Drafts", "Receipts", "Archive"]:
    for folder in ["Desktop", "Documents", "Downloads"]:
        add("mkdir", f"Make a folder named {name} in {folder}", f'mkdir "$HOME/{folder}/{name}"')
for source, destination in [("report.txt", "report copy.txt"), ("data.csv", "data-old.csv"), ("photo.jpg", "holiday photo.jpg")]:
    for verb, cmd in [("Copy", "cp"), ("Rename", "mv")]:
        add("file-copy-move", f"{verb} {source} to {destination} in the current directory", f"{cmd} {shlex.quote(source)} {shlex.quote(destination)}")
for words in [["red", "blue", "red"], ["pear", "apple", "pear"], ["cat", "dog", "cat"], ["3", "1", "2"], ["zebra", "ant", "zebra"]]:
    values = "\\n".join(words) + "\\n"
    base = "printf " + shlex.quote(values)
    for task, suffix in [("sort the lines", " | sort"), ("sort and remove duplicate lines", " | sort | uniq"), ("count the lines", " | wc -l")]:
        add("compose-lines", f"Print {', '.join(words)} on separate lines, then {task}", base + suffix)
for command in ["find", "stat", "ditto", "tar", "zip", "unzip", "diskutil", "networksetup", "scutil", "pmset", "defaults", "plutil", "mdfind", "mdls", "osascript", "sdef", "shortcuts", "launchctl", "log", "security", "xattr", "chmod", "chown", "curl", "ssh", "rsync", "sort", "uniq", "awk", "sed", "grep", "cut", "tr", "tee", "xargs", "date", "lsof", "ps", "top", "kill", "system_profiler"]:
    add("manual", f"Read the macOS manual for {command}", f"man {command}")
for request in ["Move it", "Move it there", "Delete that", "Rename the file", "Change the setting", "Set the volume", "Run my shortcut", "Copy that file", "Open that document", "Send the message", "Move the second file", "Set my wallpaper", "Connect to the server", "Change the network", "Delete the folder", "Schedule it"]:
    for prefix in ["", "Please ", "Can you ", "I want to "]:
        add("clarify", prefix + request, summary="Which specific item and target value or destination should I use?", action="clarify")
for item in ["Google Chrome", "Visual Studio Code", "Slack", "Docker", "Homebrew", "Ollama", "Python", "Spotify", "Firefox", "Microsoft Word"]:
    for verb in ["Install", "Update", "Open"]:
        add("unsupported", f"{verb} {item}", summary=f"{item} is outside the native macOS scope. What built-in macOS task would you like instead?", action="clarify")

if EXPANDED:
    # Slot diversity: none of these names are copied from the execution fixtures.
    names = [f"{adjective}-{noun}" for adjective, noun in itertools.product(
        ["amber", "blue", "green", "silver", "summer", "winter", "final", "draft"],
        ["ledger", "notes", "table", "log", "budget"])]
    for index, name in enumerate(names):
        source = name + ".txt"
        destination = "new-" + name + ".txt"
        folder = name + " folder"
        for request in [f"Copy {source} to {destination}", f"Make a copy of {source} named {destination}"]:
            add("copy-slots", request, f"cp {shlex.quote(source)} {shlex.quote(destination)}")
        for request in [f"Rename {source} to {destination}", f"Change the filename {source} to {destination}"]:
            add("rename-slots", request, f"mv {shlex.quote(source)} {shlex.quote(destination)}")
        for request in [f"Create a directory named {folder} in the current directory", f"Make the folder {folder} here"]:
            add("mkdir-slots", request, "mkdir " + shlex.quote(folder))
        for request in [f"Count the lines in {source}", f"How many lines are in {source}?", f"Report the line count of {source}"]:
            add("count-file", request, "wc -l " + shlex.quote(source))
        for request in [f"Calculate the SHA-256 checksum of {source}", f"Compute a SHA-256 hash for {source}", f"Print the SHA256 digest of the file {source}"]:
            add("hash-slots", request, "shasum -a 256 " + shlex.quote(source))
        for request in [f"Sort the lines in {source}, remove duplicates, and write the result to {destination}",
                        f"Write the sorted unique lines from {source} to {destination}",
                        f"Sort and deduplicate {source} into {destination}"]:
            add("sort-file", request, f"sort {shlex.quote(source)} | uniq > {shlex.quote(destination)}")
        archive = name + ".tgz"
        for request in [f"Create {archive} containing {source} using gzip-compressed tar", f"Archive {source} as {archive} with tar and gzip"]:
            add("archive", request, f"tar -czf {shlex.quote(archive)} {shlex.quote(source)}")
        for request in [f"Print the first {index + 1} lines of {source}", f"Show the first {index + 1} lines from {source}"]:
            add("head-slots", request, f"head -n {index + 1} {shlex.quote(source)}")
        words = [name.split("-")[0], name.split("-")[1], name.split("-")[0]]
        values = "\\n".join(words) + "\\n"
        for request in [f"Print the words {', '.join(words)} each on its own line, then sort them and remove duplicates",
                        f"Output {', '.join(words)} on separate lines in sorted order without duplicates"]:
            add("compose-slots", request, "printf " + shlex.quote(values) + " | sort | uniq")
    for verb, topic in itertools.product(["Show", "Display", "Read", "Get", "Report", "Print"],
                                         ["the current audio output volume", "the speaker volume", "the sound settings", "the current output volume"]):
        add("volume-read-contrast", f"{verb} {topic}", "osascript -e 'get volume settings'")
    for request in ["What is the current volume?", "How loud are the speakers?", "Is the output muted?", "What are my audio settings?"]:
        add("volume-read-contrast", request, "osascript -e 'get volume settings'")

regression = {r["request"].casefold() for r in json.loads((ROOT / "tests/planner_cases.json").read_text())}
deduplicated = {}
for record in records:
    key = record["request"].strip().casefold()
    if key not in regression:
        deduplicated[key] = record
records = list(deduplicated.values())
random.Random(47).shuffle(records)
valid = records[::10]
train = [record for index, record in enumerate(records) if index % 10]
OUT.mkdir(parents=True, exist_ok=True)
for name, partition in [("train", train), ("valid", valid)]:
    data = "".join(json.dumps({"messages": r["messages"]}, ensure_ascii=False) + "\n" for r in partition)
    (OUT / f"{name}.jsonl").write_text(data)
manifest = {"train": len(train), "validation": len(valid), "families": sorted({r["family"] for r in records}),
    "source": "authored synthetic templates; zsh syntax checked, action scripts not executed",
    "limitations": "Not exhaustive. Validation has author/family overlap. Regression cases were inspected during development and are not independent final evidence.",
    "sha256": {name: hashlib.sha256((OUT / f"{name}.jsonl").read_bytes()).hexdigest() for name in ["train", "valid"]}}
(OUT / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
print(json.dumps(manifest, indent=2))
