"""Native transport + shell integration. Writes only in a disposable fixture."""
import json
import pathlib
import subprocess
import sys
import tempfile
import os as _os
_os.environ.setdefault('OSBOX_PLANNER_ONLY', '1')  # planner only: catalog actions change settings immediately

binary = pathlib.Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory(prefix="osbox-shell-") as fixture:
    root = pathlib.Path(fixture)
    proc = subprocess.Popen([str(binary), "--stdio"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    def ask(text, ticket=""):
        proc.stdin.write(json.dumps({"text": text, "preview": ticket}) + "\n")
        proc.stdin.flush()
        return json.loads(proc.stdout.readline())
    def apply(plan):
        assert plan.get("pending"), plan
        return ask("Apply", plan["pending"])
    try:
        apply(ask("Working folder: " + fixture))
        for mode in ("Shell", "Terminal"):
            stale = ask("Shell: touch must-not-exist")
            rejected = ask(mode + ": can you run a shell command")
            assert not rejected.get("pending") and "own words" in rejected["text"], rejected
            assert "'can' is not an available command" in rejected["text"], rejected
            assert "No change" in apply(stale)["text"], "Rejected input retained an old preview"
            invalid = ask(mode + ": printf 'unterminated")
            assert not invalid.get("pending") and "invalid zsh syntax" in invalid["text"], invalid
            for question in ("what is shell", "What IS a shell?", "what does zsh do?"):
                stale = ask("Shell: touch must-not-exist")
                rejected = ask(mode + ": " + question)
                assert not rejected.get("pending") and "own words" in rejected["text"], rejected
                assert "looks like a question" in rejected["text"], rejected
                assert "No change" in apply(stale)["text"], "Question retained an old preview"
            for script in ("what example-file", "what 'is' shell", "command what is shell", "who am i"):
                assert ask(mode + ": " + script).get("pending"), script
                ask("Cancel")
        assert not (root / "must-not-exist").exists()
        for script in (
            "printf '%s' \"$(touch must-not-exist)\"",
            "$(touch must-not-exist)",
            "printf '%s' `touch must-not-exist`",
            "printf x > must-not-exist",
        ):
            assert ask("Shell: " + script).get("pending"), script
            assert not (root / "must-not-exist").exists(), "Validation executed script text"
            ask("Cancel")
        for script, expected in (
            ("greet () { printf function-ok; }; greet", "function-ok"),
            ("message=assignment-ok; printf '%s' \"$message\"", "assignment-ok"),
            ("if true; then printf conditional-ok; fi", "conditional-ok"),
            ("# a comment\nprintf comment-ok", "comment-ok"),
            ("'printf' quoted-command-ok", "quoted-command-ok"),
        ):
            result = apply(ask("Shell: " + script))
            assert "Exit status: 0" in result["text"] and expected in result["text"], result
        custom = root / "custom-tool"
        custom.write_text("#!/bin/zsh\nprintf custom-ok\n")
        custom.chmod(0o700)
        result = apply(ask("Shell: ./custom-tool"))
        assert "Exit status: 0" in result["text"] and "custom-ok" in result["text"], result
        stale = ask("Shell: touch must-not-exist")
        for request, command in (
            ("I want to learn sed command", "sed"),
            ("Teach me the awk command", "awk"),
            ("Show me the manual for tar", "tar"),
        ):
            result = ask("Plan: " + request)
            assert not result.get("pending"), result
            assert any(command + suffix in result["text"] for suffix in
                       (" — macOS command reference", " — macOS manual")), result
            if command + " — macOS manual" in result["text"]:
                assert "Source: /usr/share/man/man1/" + command + ".1" in result["text"], result
            assert "NAME" in result["text"] and "SYNOPSIS" in result["text"], result
            assert "\b" not in result["text"] and "NNAAMMEE" not in result["text"], result
        assert "No change" in apply(stale)["text"]
        assert not (root / "must-not-exist").exists()
        for result in (ask("Manual: sed"), apply(ask("Shell: man sed"))):
            assert "NAME" in result["text"] and "sed" in result["text"], result
            assert "\b" not in result["text"] and "NNAAMMEE" not in result["text"], result
        result = apply(ask(r"Shell: printf 'N\bNA\bAM\bME\bE\n' > raw-format.txt; cat raw-format.txt; printf '_\bs_\be_\bd\n' >&2"))
        assert "\nNAME\n" in result["text"] and "Standard error:\nsed\n" in result["text"], result
        assert (root / "raw-format.txt").read_bytes() == b"N\bNA\bAM\bME\bE\n", "Display formatting changed file bytes"
        plan = ask("Shell: printf 'b\\na\\n' | sort > 'two words.txt'; cat 'two words.txt'")
        assert not (root / "two words.txt").exists(), "Preview executed"
        result = apply(plan)
        assert "Exit status: 0" in result["text"] and "a\nb\n" in result["text"], result
        assert (root / "two words.txt").read_text() == "a\nb\n"
        assert "No change" in apply(plan)["text"], "Approval replay accepted"
        plan = ask("Shell: touch must-not-exist")
        ask("Cancel")
        assert "No change" in apply(plan)["text"]
        assert not (root / "must-not-exist").exists()
        plan = ask("Shell: touch must-not-exist")
        assert "expired or replaced" in ask("Apply", "invalid-ticket")["text"]
        assert not (root / "must-not-exist").exists()
        result = apply(ask("Shell: printf failure >&2; exit 9"))
        assert "Exit status: 9" in result["text"] and "failure" in result["text"], result
        assert result['exit_status'] == 9 and result['error'] is True, result
        result = apply(ask("Shell: for i in 1 2 3; do printf '%s ' \"$i\"; done"))
        assert "1 2 3" in result["text"], result
        assert "zsh builtins" in ask("Show native capabilities")["text"]
        assert "SCUTIL" in ask("Manual: scutil")["text"]
        assert "Choose a system command" in ask("Manual: not-a-system-command")["text"]
        assert "Choose a native app" in ask("App dictionary: Google Chrome")["text"]
        assert ask("Quit")["quit"]
        assert proc.wait(timeout=5) == 0
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
print("PASS native shell: command references, readable manuals/stdout/stderr, preserved file bytes, sentence/syntax rejection, validation without execution, functions, assignments, conditionals, custom executables, pipelines, redirects, quoted paths, working folder, loops, exit status, preview, cancel, stale/replayed tickets, inventory")
