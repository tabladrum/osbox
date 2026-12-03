#!/usr/bin/env python3
"""Measure legacy-router candidates for requests left unanswered by intent routing.

Only inference and --route-lines run. Candidate routing is diagnostic: it uses
route_fixing with intent disabled, not the engine's raw route plus safety gates.
Manual review must establish useful reachable behavior; these are not automatic
end-to-end successes. Requests already answered cannot reach this fallback.
"""
import argparse
import hashlib
import json
import os
import pathlib
import subprocess
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=pathlib.Path, help="evaluate-intent.py report")
    parser.add_argument("--app", type=pathlib.Path, default=ROOT / "builds/macos-arm64/OSBox-native.app")
    parser.add_argument("--output", type=pathlib.Path, required=True)
    args = parser.parse_args()
    app = args.app.resolve()
    runtime = app / "Contents/MacOS/osbox-infer"
    engine = app / "Contents/MacOS/osbox"
    model = app / "Contents/Resources/router.gguf"
    system_path = ROOT / "training/router-system.txt"
    system = system_path.read_text()
    report = json.loads(args.report.read_text())
    rows, all_requests = {}, set()
    for run in report["runs"]:
        if run["mode"] != "model":
            continue
        for row in run["results"]:
            all_requests.add(row["request"])
            if row["actual"] == "none":
                rows.setdefault(row["request"], row)
    result = {
        "scope": __doc__, "input_report_sha256": digest(args.report),
        "model_sha256": digest(model), "runtime_sha256": digest(runtime),
        "engine_sha256": digest(engine), "system_sha256": digest(system_path),
        "unique_requests": len(all_requests), "unanswered_requests": len(rows),
        "results": [],
    }
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, indent=2, ensure_ascii=False) + "\n")
    env = {k: v for k, v in os.environ.items() if not k.startswith("OSBOX_")}
    env.update(OSBOX_NO_WINDOWS="1", OSBOX_INTENT="off")
    with tempfile.TemporaryDirectory(prefix="osbox-router-evaluation-") as tmp:
        prompt = pathlib.Path(tmp) / "prompt.txt"
        for i, row in enumerate(rows.values(), 1):
            request = row["request"][:600]
            prompt.write_text(f"<|im_start|>system\n{system}<|im_end|>\n<|im_start|>user\n{request}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n")
            started = time.monotonic()
            try:
                proc = subprocess.run([str(runtime), "-m", str(model), "-f", str(prompt),
                    "-n", "48", "-c", "1024", "--temp", "0", "--seed", "42", "--no-conversation",
                    "--no-display-prompt", "--simple-io", "--no-perf", "--verbosity", "0",
                    "--log-colors", "off", "--offline", "--no-warmup"],
                    text=True, capture_output=True, timeout=30, env=env)
                text = proc.stdout.replace("[end of text]", "").replace("<|im_end|>", "")
                phrase = next((line.strip() for line in text.splitlines() if line.strip()), "").strip('"“”')
                phrase = phrase if proc.returncode == 0 and phrase.lower() != "none" and 0 < len(phrase) <= 300 else None
                error = proc.stderr[-2000:] if proc.returncode else None
            except subprocess.TimeoutExpired:
                phrase, error = None, "30-second timeout"
            record = dict(row, legacy_phrase=phrase, seconds=round(time.monotonic() - started, 3), error=error)
            if phrase:
                routed = subprocess.run([str(engine), "--route-lines"], input=phrase + "\n", text=True,
                                        capture_output=True, check=True, env=env, timeout=60)
                record["diagnostic_route"] = json.loads(routed.stdout)["routed"]
            result["results"].append(record)
            args.output.write_text(json.dumps(result, indent=2, ensure_ascii=False) + "\n")
            print(f"{i}/{len(rows)} {row['request']!r} -> {phrase!r}", flush=True)


if __name__ == "__main__":
    main()
