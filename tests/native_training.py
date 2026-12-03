"""Legacy trainer activation on an ephemeral hosted runner; catalog routing is separate."""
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
    locations = ask("Show training files")["text"]
    fields = dict(line.split(": ", 1) for line in locations.splitlines())
    active = pathlib.Path(fields["Active model"])
    generated = pathlib.Path(fields["Models and evaluation reports"]) / active.name
    assert not active.exists(), "This check requires a fresh per-user model directory"
    receipt = ask("Train my model")
    trained = ask("Apply", receipt["pending"])
    assert "Activated" in trained["text"], trained
    trained_bytes = active.read_bytes()
    assert trained_bytes and trained_bytes == generated.read_bytes()
    ask("Quit")
    assert process.wait(timeout=5) == 0
finally:
    if process.poll() is None:
        process.kill()
        process.wait()

process, ask = start()
try:
    assert str(active) in ask("Show training files")["text"]
    assert active.read_bytes() == trained_bytes
    result = ask("show the host name")
    assert result["text"].strip() and not result.get("error"), result
    ask("Quit")
    assert process.wait(timeout=5) == 0
finally:
    if process.poll() is None:
        process.kill()
        process.wait()
