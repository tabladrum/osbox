"""Plan-only qualification. Never executes generated scripts; not task-success scoring."""
import json
import pathlib
import re
import subprocess
import sys
import time
import os as _os
_os.environ.setdefault('OSBOX_PLANNER_ONLY', '1')  # planner only: catalog actions change settings immediately

binary = pathlib.Path(sys.argv[1]).resolve()
destination = pathlib.Path(sys.argv[2])
cases = json.loads(pathlib.Path(__file__).with_name("planner_cases.json").read_text())
rows = []
for case in cases:
    started = time.monotonic()
    request = json.dumps({"text": "Plan: " + case["request"]}) + "\n"
    process = subprocess.run([str(binary), "--stdio"], input=request, text=True, capture_output=True, timeout=135)
    try:
        result = json.loads(process.stdout)
    except ValueError:
        result = {"text": process.stderr[-2000:] or process.stdout[-2000:]}
    script = result.get("script", "")
    if case.get("question"):
        passed = not script and "requested clarification" in result.get("debug", "")
    else:
        passed = bool(result.get("pending")) and all(token.lower() in script.lower() for token in case["contains"])
        passed = passed and all(re.search(pattern, script) for pattern in case.get("patterns", []))
        passed = passed and not any(re.search(pattern, script) for pattern in case.get("forbidden", []))
    row = {**case, "plan_check_passed": passed, "seconds": round(time.monotonic() - started, 2), "result": result}
    # Approval tokens are transient and not part of the published evidence.
    row["result"].pop("pending", None)
    rows.append(row)
    print(case["id"], "PASS" if passed else "FAIL", row["seconds"], script or result.get("text"), flush=True)
    report = {"kind": "plan-only structural checks; scripts not executed; not independent task-success evidence", "passed": sum(r["plan_check_passed"] for r in rows), "total": len(rows), "cases": rows}
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(json.dumps(report, indent=2) + "\n")
print(f"Plan checks: {report['passed']}/{report['total']}. Report: {destination}")
