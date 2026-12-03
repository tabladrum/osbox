"""End-to-end natural-language execution in disposable fixtures.

Only exact, reviewed token sequences may be applied. A generated script that
differs from those sequences is recorded as a failure and never executed.
"""
import hashlib
import json
import pathlib
import shlex
import subprocess
import sys
import tempfile
import os as _os
_os.environ.setdefault('OSBOX_PLANNER_ONLY', '1')  # planner only: catalog actions change settings immediately

binary = pathlib.Path(sys.argv[1]).resolve()
report_path = pathlib.Path(sys.argv[2])
cases = [
    ("sort", "Sort the lines in colors.txt, remove duplicates, and write the result to unique.txt", ["sort colors.txt | uniq > unique.txt", "sort -u colors.txt > unique.txt", "sort -u colors.txt | uniq > unique.txt"], "unique"),
    ("count", "Count the lines in colors.txt", ["wc -l colors.txt", "cat colors.txt | wc -l"], "count"),
    ("hash", "Compute the SHA-256 hash of colors.txt", ["shasum -a 256 colors.txt"], "hash"),
    ("mkdir", "Create a directory named receipts in the current directory", ["mkdir receipts", "mkdir -p receipts"], "directory"),
    ("rename", "Rename colors.txt to shades.txt in the current directory", ["mv colors.txt shades.txt"], "rename"),
    ("copy", "Copy colors.txt to copy.txt in the current directory", ["cp colors.txt copy.txt"], "copy"),
    ("archive", "Create backup.tgz containing colors.txt using gzip-compressed tar", ["tar -czf backup.tgz colors.txt", "tar czf backup.tgz colors.txt"], "archive"),
]

def tokens(script):
    return list(shlex.shlex(script, posix=True, punctuation_chars=True))

rows = []
for ident, request, reviewed, check in cases:
    with tempfile.TemporaryDirectory(prefix="osbox-planner-fixture-") as fixture:
        root = pathlib.Path(fixture)
        original = b"red\nblue\nred\n"
        (root / "colors.txt").write_bytes(original)
        process = subprocess.Popen([str(binary), "--stdio"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        def ask(text, ticket=""):
            process.stdin.write(json.dumps({"text": text, "preview": ticket}) + "\n")
            process.stdin.flush()
            return json.loads(process.stdout.readline())
        row = {"id": ident, "request": request, "passed": False}
        try:
            directory = ask("Working folder: " + fixture)
            assert directory.get("pending"), directory
            ask("Apply", directory["pending"])
            plan = ask("Plan: " + request)
            script = plan.get("script", "")
            row["script"] = script
            assert sorted(p.name for p in root.iterdir()) == ["colors.txt"], "Preview made changes"
            assert (root / "colors.txt").read_bytes() == original, "Preview altered input"
            if not plan.get("pending") or tokens(script) not in [tokens(s) for s in reviewed]:
                row["error"] = "Generated script was not in the reviewed fixture-only set; not executed."
                row["response"] = plan.get("text")
            else:
                result = ask("Apply", plan["pending"])
                row["result"] = result["text"]
                assert "Exit status: 0" in result["text"], result
                if check == "unique": assert (root / "unique.txt").read_text() == "blue\nred\n"
                if check == "count": assert "3" in result["text"]
                if check == "hash": assert hashlib.sha256(original).hexdigest() in result["text"]
                if check == "directory": assert (root / "receipts").is_dir()
                if check == "rename": assert not (root / "colors.txt").exists() and (root / "shades.txt").read_bytes() == original
                if check == "copy": assert (root / "colors.txt").read_bytes() == original and (root / "copy.txt").read_bytes() == original
                if check == "archive":
                    import tarfile
                    with tarfile.open(root / "backup.tgz") as archive:
                        assert archive.getnames() == ["colors.txt"]
                        assert archive.extractfile("colors.txt").read() == original
                assert "No change" in ask("Apply", plan["pending"])["text"]
                row["passed"] = True
            ask("Quit")
            assert process.wait(timeout=5) == 0
        except Exception as error:
            row["error"] = str(error)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
        rows.append(row)
        print(ident, "PASS" if row["passed"] else "FAIL", row.get("script"), flush=True)
report = {"kind":"State-based end-to-end checks using exact reviewed scripts in disposable fixtures", "passed":sum(r["passed"] for r in rows), "total":len(rows), "cases":rows}
report_path.parent.mkdir(parents=True, exist_ok=True)
report_path.write_text(json.dumps(report, indent=2) + "\n")
print(f"Executed fixture tasks: {report['passed']}/{report['total']}")
