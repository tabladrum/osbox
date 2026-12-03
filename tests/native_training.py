"""Integration test for an ephemeral macOS/Windows GitHub-hosted runner."""
import json
import os
import pathlib
import subprocess
import sys
import urllib.request

if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
    sys.exit("Run on a disposable hosted runner. This tests per-user activation.")
binary = pathlib.Path(sys.argv[1]).resolve()


def start():
    process = subprocess.Popen([str(binary), "--web", "--no-browser"], stdout=subprocess.PIPE, text=True)
    origin, token = process.stdout.readline().strip().split("/#")
    def ask(text, preview=""):
        req = urllib.request.Request(origin + "/ask", text.encode(), headers={
            "Origin": origin, "X-OSBox-Key": token, "X-OSBox-Preview": preview
        })
        with urllib.request.urlopen(req, timeout=60) as response:
            return json.load(response)
    return process, ask


process, ask = start()
try:
    assert "bundled" in ask("show the host name")["debug"]
    receipt = ask("Train my model")
    trained = ask("Apply", receipt["pending"])
    assert "Activated" in trained["text"], trained
    ask("Quit")
    assert process.wait(timeout=5) == 0
finally:
    if process.poll() is None:
        process.kill()
        process.wait()

process, ask = start()
try:
    result = ask("show the host name")
    assert "installed" in result["debug"] and "hostname" in result["debug"], result
    assert result["text"].strip()
    ask("Quit")
    assert process.wait(timeout=5) == 0
finally:
    if process.poll() is None:
        process.kill()
        process.wait()
