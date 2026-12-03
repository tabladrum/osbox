#!/usr/bin/env python3
"""Verify a full or lite Mac package without executing any OSBox action.

Checks signatures, source exclusion, binary/model fingerprints, system linkage,
and every permanent routing phrase. Uses only --route-lines and --intent-lines.
This does not qualify native UI, permissions, action execution, or installation.
"""
import argparse
import hashlib
import json
import os
import pathlib
import subprocess
import tempfile
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=pathlib.Path)
    parser.add_argument("--engine", type=pathlib.Path, required=True, help="signed reference engine")
    parser.add_argument("--model", type=pathlib.Path, required=True)
    parser.add_argument("--evidence", type=pathlib.Path, required=True)
    args = parser.parse_args()
    output = args.evidence.resolve()
    output.mkdir(parents=True, exist_ok=True)
    archive = args.archive.resolve()
    report = {"archive": str(archive), "archive_sha256": digest(archive), "bytes": archive.stat().st_size,
              "scope": "routing and package integrity only; no actions or UI executed"}
    assert report["bytes"] <= 500_000_000
    with zipfile.ZipFile(archive) as package:
        paths = [pathlib.PurePosixPath(name) for name in package.namelist()]
        assert all(not p.is_absolute() and ".." not in p.parts for p in paths)
        assert not any(p.suffix in {".rs", ".swift", ".py", ".jsonl", ".ts", ".tsx", ".jsx"} for p in paths), "Source files packaged"
    with tempfile.TemporaryDirectory(prefix="osbox-routing-package-") as tmp:
        subprocess.run(["ditto", "-x", "-k", str(archive), tmp], check=True)
        app = pathlib.Path(tmp) / "OSBox-native.app"
        subprocess.run(["codesign", "--verify", "--deep", "--strict", str(app)], check=True)
        engine = app / "Contents/MacOS/osbox"
        model = app / "Contents/Resources/intent.bin"
        assert digest(engine) == digest(args.engine), "Packaged engine differs from signed reference"
        assert digest(model) == digest(args.model), "Packaged intent model differs from reference"
        report.update(engine_sha256=digest(engine), intent_sha256=digest(model))
        resources = app / "Contents/Resources"
        router = resources / "router.gguf"
        report["has_router"] = router.exists()
        if router.exists():
            provenance = json.loads((resources / "router-provenance.json").read_text())
            assert digest(router) == provenance["model_sha256"]
        assert not (resources / "documentation.json.gz").exists()
        for name in ["osbox", "osbox-train", "osbox-infer", "osbox-pim", "OSBox-native"]:
            binary = app / "Contents/MacOS" / name
            linked = subprocess.run(["otool", "-L", str(binary)], check=True, text=True, capture_output=True).stdout
            for line in linked.splitlines()[1:]:
                dependency = line.strip().split(" (", 1)[0]
                assert dependency.startswith(("/usr/lib/", "/System/Library/")), dependency
            (output / f"{name}-linkage.txt").write_text(linked.replace(str(app), "<app>"))
        env = {k: v for k, v in os.environ.items() if not k.startswith("OSBOX_")}
        env["OSBOX_NO_WINDOWS"] = "1"
        # No model override: verify discovery of the model inside the extracted app.
        probe = subprocess.run([str(engine), "--intent-lines"], input="open safari\n", env=env,
                               check=True, text=True, capture_output=True, timeout=60)
        assert json.loads(probe.stdout).get("family"), "Bundled intent model did not load"
        phrases = [line.split("\t", 1) for line in (ROOT / "src/actions/user_phrases.tsv").read_text().splitlines()
                   if line.strip() and not line.startswith("#")]
        result = subprocess.run([str(engine), "--route-lines"], input="\n".join(r for r, _ in phrases) + "\n", env=env,
                                check=True, text=True, capture_output=True, timeout=600)
        routed = [json.loads(line) for line in result.stdout.splitlines()]
        assert len(routed) == len(phrases)
        checks = []
        for (request, want), row in zip(phrases, routed):
            want = want.replace("/Users/tapabratapal", str(pathlib.Path.home()))
            assert row["input"] == request
            route = row["routed"] or {}
            actual = route.get("act") or ("reply:" + route["reply"] if "reply" in route else "none")
            good = (actual == "none" if want == "none" else actual != "none" if want == "!none"
                    else want[1:] not in actual if want.startswith("!") else want in actual)
            checks.append({"request": request, "expected": want, "actual": actual, "correct": good})
        report.update(routing_passed=sum(row["correct"] for row in checks), routing_total=len(checks), checks=checks)
        # Separate, unpinned file requests exercise the actual model handoff.
        # These expectations contain the complete action, including every argument.
        suite = ROOT / "tests/acceptance/argument-fidelity.jsonl"
        exact_rows = [json.loads(line) for line in suite.read_text().splitlines() if line.strip()]
        exact_result = subprocess.run([str(engine), "--route-lines"], input="\n".join(row["request"] for row in exact_rows) + "\n", env=env,
                                      check=True, text=True, capture_output=True, timeout=600)
        exact_routed = [json.loads(line) for line in exact_result.stdout.splitlines()]
        assert len(exact_routed) == len(exact_rows)
        exact_checks = []
        for expected, result in zip(exact_rows, exact_routed):
            assert expected["request"] == result["input"]
            actual = (result["routed"] or {}).get("act")
            exact_checks.append(dict(request=expected["request"], expected=expected["expected_act"], actual=actual, correct=actual == expected["expected_act"]))
        report.update(exact_suite_sha256=digest(suite), exact_passed=sum(row["correct"] for row in exact_checks), exact_total=len(exact_checks))
        (output / "exact-arguments.json").write_text(json.dumps(exact_checks, indent=2, ensure_ascii=False) + "\n")
        audit_suite = ROOT / "tests/acceptance/audit-fixes.jsonl"
        scope_suite = ROOT / "tests/acceptance/audit-scope-controls.jsonl"
        audit_rows = [json.loads(line) for suite_path in [audit_suite, scope_suite] for line in suite_path.read_text().splitlines() if line.strip()]
        audit_result = subprocess.run([str(engine), "--route-lines"], input="\n".join(row["request"] for row in audit_rows) + "\n", env=env,
                                     check=True, text=True, capture_output=True, timeout=600)
        audit_routed = [json.loads(line) for line in audit_result.stdout.splitlines()]
        assert len(audit_routed) == len(audit_rows)
        audit_checks = []
        for expected, result in zip(audit_rows, audit_routed):
            assert expected["request"] == result["input"]
            route = result["routed"] or {}
            actual = route.get("act") or ("REPLY" if "reply" in route else "none")
            want = "REPLY" if expected["expected_kind"] == "reply" else expected["expected_act"]
            audit_checks.append(dict(request=expected["request"], expected=want, actual=actual, correct=actual == want))
        report.update(audit_suite_sha256=digest(audit_suite), scope_suite_sha256=digest(scope_suite), audit_passed=sum(row["correct"] for row in audit_checks), audit_total=len(audit_checks))
        (output / "audit-fixes.json").write_text(json.dumps(audit_checks, indent=2, ensure_ascii=False) + "\n")
        (output / "report.json").write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n")
        assert all(row["correct"] for row in checks), "Permanent routing failures; see report.json"
        assert all(row["correct"] for row in exact_checks), "Exact argument failures; see exact-arguments.json"
        assert all(row["correct"] for row in audit_checks), "Audit regression failures; see audit-fixes.json"
    print(json.dumps({k: v for k, v in report.items() if k != "checks"}, indent=2))


if __name__ == "__main__":
    main()
