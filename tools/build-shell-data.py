#!/usr/bin/env python3
"""Writes training/intents/generated/examples-shell-auto.jsonl: plain terminal
command lines ("mkdir test", "top", "ssh me@host") labeled Shell(Run), so the
model reads a typed command as a command. Only lines that OSBox's shell reader
itself accepts as a command (unchanged) are kept. Deterministic."""
import json, pathlib, random, sys
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from intentlib import route, ROOT

NAMES = ["test", "notes", "src", "build", "my-app", "backup", "data", "project", "tmp", "docs", "old", "site", "photos2026", "work"]
FILES = ["notes.txt", "app.py", "index.html", "main.rs", "config.json", "README.md", "report.csv", "server.js", "todo.md", "setup.sh", "data.json", "style.css"]
HOSTS = ["me@myserver.com", "pi@raspberrypi.local", "admin@10.0.0.5", "deploy@example.org", "root@192.168.1.20", "sam@devbox"]
PKGS = ["wget", "node", "ffmpeg", "jq", "htop", "python", "git", "ripgrep", "tree", "tmux"]
BARE = ["top", "htop", "clear", "ls", "pwd", "whoami", "date", "cal", "uptime", "history", "env", "df", "ps", "who", "hostname", "id", "groups", "jobs", "tree", "ifconfig", "exit", "reset", "sw_vers", "uname", "printenv", "mount", "last", "w", "tty", "locale"]
ONE = {"mkdir": NAMES, "cd": NAMES + ["..", "~", "-"], "touch": FILES, "cat": FILES, "less": FILES, "nano": FILES, "vim": FILES, "vi": FILES, "rm": FILES, "rmdir": NAMES,
       "head": FILES, "tail": FILES, "wc": FILES, "open": FILES + ["."], "python3": FILES[1:2] + ["manage.py", "script.py", "main.py"], "python": ["app.py", "script.py"], "node": ["server.js", "index.js", "app.js"],
       "ssh": HOSTS, "ping": ["google.com", "8.8.8.8", "example.com", "192.168.1.1"], "man": ["ls", "grep", "curl", "tar", "ssh", "find"], "which": ["python3", "node", "git", "brew"],
       "curl": ["example.com", "https://api.github.com", "ifconfig.me", "wttr.in"], "echo": ["hello", "$PATH", "$HOME", "$SHELL"], "chmod": ["+x setup.sh", "755 run.sh", "644 notes.txt"],
       "kill": ["1234", "-9 4321", "8080"], "killall": ["Dock", "Finder", "node"], "bash": ["setup.sh", "install.sh"], "sh": ["run.sh"], "zsh": ["setup.sh"], "source": ["~/.zshrc", "venv/bin/activate", ".env"],
       "export": ["PORT=3000", "NODE_ENV=production", "DEBUG=1"], "du": ["-sh .", "-sh *"], "ls": ["-la", "-l", "-a", "-lh", "src", "~/Downloads"], "grep": ["TODO app.py", "-r error .", "-n main main.rs"],
       "find": [". -name '*.txt'", ". -type d"], "tar": ["-xzf archive.tar.gz", "-czf backup.tar.gz docs"], "unzip": ["archive.zip", "photos.zip"], "zip": ["-r site.zip site"], "cp": ["notes.txt backup.txt", "-r src old"],
       "mv": ["old.txt new.txt", "notes.txt docs/"], "ln": ["-s ../shared shared"], "diff": ["a.txt b.txt"], "sort": ["names.txt"], "uniq": ["names.txt"], "xcode-select": ["--install"], "softwareupdate": ["-l"],
       "brew": ["install " + p for p in PKGS] + ["update", "upgrade", "doctor", "list", "search node", "cleanup"], "npm": ["install", "start", "test", "run dev", "run build", "init -y", "install express", "ci"],
       "npx": ["create-react-app my-app", "serve", "prettier --write ."], "yarn": ["install", "dev", "build", "add react"], "pnpm": ["install", "dev"], "pip": ["install requests", "list", "freeze"],
       "pip3": ["install flask", "install -r requirements.txt"], "cargo": ["build", "run", "test", "new my-app", "check"], "go": ["run main.go", "build", "test ./..."], "make": ["", "build", "test", "clean", "install"],
       "docker": ["ps", "images", "compose up", "build -t app .", "run hello-world"], "kubectl": ["get pods", "get nodes"], "sudo": ["shutdown -r now", "purge", "dscacheutil -flushcache"],
       "defaults": ["read com.apple.dock", "write com.apple.dock autohide -bool true"], "caffeinate": ["-t 3600", ""], "say": ["hello"], "pbpaste": [""], "pbcopy": ["< notes.txt"], "open": ["-a Safari", ".", "notes.txt"],
       "scp": ["notes.txt me@myserver.com:~/"], "rsync": ["-av src/ backup/"], "code": [".", "app.py"], "git": ["status", "log --oneline", "diff", "pull", "push", "fetch --all", "checkout -b feature", "add .", "stash", "branch -a"],
       "ps": ["aux", "-ef"], "df": ["-h"], "top": ["-o cpu"], "lsof": ["-i :3000"], "nslookup": ["example.com"], "dig": ["example.com"], "traceroute": ["google.com"], "whois": ["example.com"], "mdfind": ["budget"],
       "diskutil": ["list"], "networksetup": ["-listallhardwareports"], "pmset": ["-g"], "system_profiler": ["SPHardwareDataType"], "date": ["+%s"], "time": ["make"], "watch": ["ls"], "history": ["| tail"]}

def main():
    rng = random.Random(5)
    lines = list(BARE)
    for cmd, args in ONE.items():
        for a in args:
            lines.append(f"{cmd} {a}".strip())
    lines = sorted(set(lines))
    routed = route(lines)
    keep = []
    for line, act in zip(lines, routed):
        if act == "Shell(Run(" + json.dumps(line) + "))":
            keep.append({"family": "Shell(Run)", "request": line, "slots": {"command": line}, "behavior": "perform"})
    rng.shuffle(keep)
    dest = ROOT / "training/intents/generated/examples-shell-auto.jsonl"
    dest.write_text("".join(json.dumps(o, ensure_ascii=False) + "\n" for o in keep))
    print(f"{len(keep)} of {len(lines)} command lines are read as themselves by the shell reader -> {dest.name}")
    skipped = [(l, a) for l, a in zip(lines, routed) if a != 'Shell(Run(' + json.dumps(l) + '))']
    for l, a in skipped[:25]:
        print("   not kept:", l, "->", a)

main()
