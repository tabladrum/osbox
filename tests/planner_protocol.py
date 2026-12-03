"""Inject faulty inference responses to verify bounded recovery and no execution.

The helper is a developer-only fake runtime. Real-model checks run separately.
"""
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import os as _os
_os.environ.setdefault('OSBOX_PLANNER_ONLY', '1')  # planner only: catalog actions change settings immediately

binary = pathlib.Path(sys.argv[1]).resolve()
valid = json.dumps({"action": "exec", "argv": ["printf", "ok"], "summary": "Print ok"})
broken = '{"action":"run","script":"printf "hello"","summary":"Print"}'
cases = [
    ("malformed-json-repaired", [broken, valid], True, 2),
    ("truncated-json-repaired", ['{"action":"exec","argv":[', valid], True, 2),
    ("missing-fields-repaired", ['{"action":"run","script":"printf ok"}', valid], True, 2),
    ("malformed-json-stopped", [broken, broken], False, 2),
    ("missing-fields-stopped", ['{"action":"exec"}', '{"action":"exec"}'], False, 2),
    ("invalid-applescript-stopped", [json.dumps({"action":"run", "script":"osascript -e 'return ('", "summary":"Invalid script"}), valid], False, 1),
]
with tempfile.TemporaryDirectory(prefix="osbox-protocol-") as temporary:
    root = pathlib.Path(temporary)
    runtime = root / "fake-inference"
    runtime.write_text("#!/usr/bin/env python3\n" + '''import json, os, pathlib, sys
root = pathlib.Path(os.environ['OSBOX_PROTOCOL_FIXTURE'])
args = sys.argv[1:]
schema = json.loads(args[args.index('--json-schema')+1])
if os.environ.get('OSBOX_PLANNER_PROTOCOL') == '2':
    assert len(schema['anyOf']) == 3
    assert all('summary' in branch['required'] for branch in schema['anyOf'])
else:
    assert schema == {'type':'object'}
counter = root/'calls.json'
calls = json.loads(counter.read_text()) if counter.exists() else []
calls.append(pathlib.Path(args[args.index('-f')+1]).read_text())
counter.write_text(json.dumps(calls))
responses = json.loads((root/'responses.json').read_text())
print(responses[min(len(calls)-1,len(responses)-1)])
''')
    runtime.chmod(0o700)
    model = root / "fake-model"
    model.touch()
    environment = dict(os.environ, OSBOX_PLANNER_RUNTIME=str(runtime),
                       OSBOX_PLANNER_MODEL=str(model), OSBOX_PROTOCOL_FIXTURE=str(root))
    environment.pop("OSBOX_DEBUG_PLANS", None)
    for label, responses, pending, expected_calls in cases:
        (root / "responses.json").write_text(json.dumps(responses))
        (root / "calls.json").unlink(missing_ok=True)
        process = subprocess.run([str(binary), "--stdio"], input=json.dumps({"text":"Plan: Print ok"})+"\n"+json.dumps({"text":"Quit"})+"\n",
                                 text=True, capture_output=True, env=environment, timeout=30, check=True)
        result = json.loads(process.stdout.splitlines()[0])
        calls = json.loads((root / "calls.json").read_text())
        assert len(calls) == expected_calls, (label, calls)
        assert bool(result.get("pending")) == pending, (label, result)
        if pending:
            assert result["script"] == "printf ok", (label, result)
        else:
            assert "Nothing was executed" in result["text"], (label, result)
            assert "expected `" not in result["text"] and "Incomplete plan" not in result["text"], result
        if expected_calls == 2:
            assert "Validation feedback" in calls[1] and "Print ok" in calls[1], calls[1]
        print("PASS", label)

    # A failed replacement must invalidate the previous approval ticket.
    marker = root / "must-not-exist"
    (root / "responses.json").write_text(json.dumps([
        json.dumps({"action":"exec", "argv":["touch", str(marker)], "summary":"Fixture preview"}), broken, broken]))
    (root / "calls.json").unlink(missing_ok=True)
    process = subprocess.Popen([str(binary), "--stdio"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=environment)
    def ask(text, ticket=""):
        process.stdin.write(json.dumps({"text":text,"preview":ticket})+"\n")
        process.stdin.flush()
        return json.loads(process.stdout.readline())
    try:
        previous = ask("Plan: Prepare the fixture")
        assert previous.get("pending"), previous
        failed = ask("Plan: Print ok")
        assert not failed.get("pending") and "Nothing was executed" in failed["text"], failed
        assert "No change" in ask("Apply", previous["pending"])["text"]
        assert not marker.exists()
        ask("Quit"); process.wait(timeout=5)
    finally:
        if process.poll() is None:
            process.kill(); process.wait()
    print("PASS invalid response clears previous approval; no action executed")
    (root / "responses.json").write_text(json.dumps([
        json.dumps({"action":"answer", "script":"", "summary":"A documented explanation."})]))
    (root / "calls.json").unlink(missing_ok=True)
    process = subprocess.run([str(binary), "--stdio"],
                             input=json.dumps({"text":"Plan: Read the documented behavior"})+"\n",
                             text=True, capture_output=True, env=environment, timeout=30, check=True)
    explanation = json.loads(process.stdout)
    assert explanation['text'] == 'A documented explanation.', explanation
    assert not explanation.get('pending') and not explanation.get('script'), explanation
    assert 'nothing executed' in explanation['debug'], explanation
    print("PASS explanation is shown without Apply or execution")
print("PASS planner protocol: 7 injected-failure checks and 1 explanation check")
