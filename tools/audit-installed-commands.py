#!/usr/bin/env python3
"""Audit installed command previews and OSBox routing without executing actions.

This is a finite local inventory, not every command worldwide. Shell/Terminal
requests are previewed and never applied. Natural-language cases use only
--route-lines. Visible native UI is outside this harness.
"""
import argparse
import collections
import concurrent.futures
import hashlib
import importlib.util
import json
import os
import pathlib
import selectors
import shlex
import subprocess
import tempfile
import time

from intentdata import load_data
from intentlib import family

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "validation/installed-command-audit"
APP = pathlib.Path("/Applications/OSBox.app")
ENGINE = APP / "Contents/MacOS/osbox"
CLI = pathlib.Path.home() / ".local/bin/o"
ENV = {k: v for k, v in os.environ.items() if not k.startswith("OSBOX_")}
ENV.update(OSBOX_NO_WINDOWS="1", NO_COLOR="1", TERM="dumb")
SPEC = importlib.util.spec_from_file_location("acceptance", ROOT / "tools/evaluate-intent.py")
ACCEPTANCE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ACCEPTANCE)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def save(name, value):
    (OUT / name).write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n")


def read(name):
    return json.loads((OUT / name).read_text())


def inventory():
    OUT.mkdir(parents=True, exist_ok=True)
    assert CLI.resolve() == ENGINE, "o does not point at the installed app"
    records, directories, errors = {}, [], []
    for directory in dict.fromkeys(["/bin", "/sbin", "/usr/bin", "/usr/sbin"] + ENV.get("PATH", "").split(":")):
        if not directory:
            continue
        path = pathlib.Path(directory)
        directories.append(directory)
        if not path.is_dir():
            continue
        try:
            for file in path.iterdir():
                if file.is_file() and os.access(file, os.X_OK):
                    row = records.setdefault(file.name, {"name": file.name, "paths": [], "shells": []})
                    row["paths"].append(str(file))
        except OSError as error:
            errors.append(str(error))
    for shell, command in [("zsh", ["/bin/zsh", "-f", "-c", "print -rl -- ${(ok)builtins}"]),
                           ("bash", ["/bin/bash", "--noprofile", "--norc", "-c", "compgen -b"])]:
        proc = subprocess.run(command, text=True, capture_output=True, check=True, env=ENV)
        for name in proc.stdout.splitlines():
            records.setdefault(name, {"name": name, "paths": [], "shells": []})["shells"].append(shell)
    native = subprocess.run([str(ENGINE), "--native-inventory"], text=True, capture_output=True, check=True, env=ENV)
    save("native-inventory.json", json.loads(native.stdout))
    save("inventory.json", {"created": time.strftime("%Y-%m-%d %H:%M:%S %z"), "directories": directories,
         "records": sorted(records.values(), key=lambda r: r["name"]), "errors": errors,
         "engine_sha256": digest(ENGINE), "model_sha256": digest(APP / "Contents/Resources/intent.bin"),
         "cli": str(CLI), "cli_resolves_to": str(CLI.resolve()), "path": ENV.get("PATH"),
         "ui_status": "Blocked: Computer Use was not approved to use OSBox; no UI commands were entered."})
    templates, training, audit = load_data(ROOT)
    save("corpus-source-audit.json", audit)
    cases = []
    for path in sorted((ROOT / "tests/acceptance").glob("*.jsonl")):
        for index, line in enumerate(path.read_text().splitlines(), 1):
            if line.strip():
                row = json.loads(line)
                cases.append(dict(id=f"{path.name}:{index}", suite=path.name, check="acceptance", expected=row,
                                  request=row["request"], exact=path.name == "argument-fidelity.jsonl"))
    phrases = ROOT / "src/actions/user_phrases.tsv"
    for index, line in enumerate(phrases.read_text().splitlines(), 1):
        if line.strip() and not line.startswith("#"):
            request, expected = line.split("\t", 1)
            expected = expected.replace("/Users/tapabratapal", str(pathlib.Path.home()))
            cases.append(dict(id=f"permanent:{index}", suite="permanent phrases", check="substring", request=request, expected=expected))
    for index, row in enumerate(training, 1):
        cases.append(dict(id=f"corpus:{index}", suite="training corpus (label discrepancies)", check="family",
                          request=row["request"], expected=row["family"], source=row.get("source")))
    for index, (name, template) in enumerate(sorted(templates.items()), 1):
        example = next((r for r in training if r["family"] == name and all(s in r.get("slots", {}) for s in template["slots"])), None)
        assert example is not None, f"No fillable template for {name}"
        request = template["template"]
        for slot in template["slots"]:
            request = request.replace("{" + slot + "}", str(example["slots"][slot]))
        cases.append(dict(id=f"template:{index}", suite="canonical templates", check="family", request=request, expected=name))
    for row in cases:
        # --route-lines is a line protocol. Preserve any original multiline input.
        if "\n" in row["request"] or "\r" in row["request"]:
            row["original_multiline_request"] = row["request"]
            row["request"] = " ".join(row["request"].splitlines())
    save("cases.json", cases)
    print(f"Inventoried {len(records)} command names; {len(cases)} routing cases; {len(templates)} templates; {len({r['family'] for r in training})} corpus families.", flush=True)


def actual_route(route):
    route = route or {}
    return route.get("act") or ("REPLY" if "reply" in route else "none")


def score(case, route):
    actual = actual_route(route)
    if case["check"] == "acceptance":
        if case["exact"]:
            return actual == case["expected"]["expected_act"]
        return ACCEPTANCE.correct(case["expected"], actual)
    if case["check"] == "family":
        observed = "NONE" if actual in ("none", "REPLY") else family(actual)
        return observed == case["expected"]
    expected = case["expected"]
    if expected.startswith("reply:") and route and "reply" in route:
        actual = "reply:" + route["reply"]
    return (actual == "none" if expected == "none" else actual != "none" if expected == "!none"
            else expected[1:] not in actual if expected.startswith("!") else expected in actual)


def batch(binary, cases):
    proc = subprocess.run([str(binary), "--route-lines"], input="\n".join(c["request"] for c in cases) + "\n",
                          text=True, capture_output=True, check=True, timeout=180, env=ENV)
    rows = [json.loads(line) for line in proc.stdout.splitlines()]
    assert len(rows) == len(cases), "Incomplete route output"
    for case, row in zip(cases, rows):
        assert case["request"] == row["input"], "Route output order mismatch"
    return rows


def routes():
    cases = read("cases.json")
    assert digest(ENGINE) == read("inventory.json")["engine_sha256"]
    with (OUT / "routes.jsonl").open("w") as output, concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        failed = 0
        for start in range(0, len(cases), 256):
            chunk = cases[start:start + 256]
            jobs = [pool.submit(batch, binary, chunk) for binary in (CLI, ENGINE)]
            results = [job.result() for job in jobs]
            for i, case in enumerate(chunk):
                row = dict(case)
                row["results"] = {surface: {"actual": actual_route(result[i]["routed"]), "correct": score(case, result[i]["routed"])}
                                  for surface, result in zip(("o route", "app engine route"), results)}
                row["parity"] = results[0][i]["routed"] == results[1][i]["routed"]
                failed += any(r["correct"] is False for r in row["results"].values())
                output.write(json.dumps(row, ensure_ascii=False) + "\n")
            output.flush()
            print(f"Routing {min(start + 256, len(cases))}/{len(cases)} cases; {failed} mismatches so far.", flush=True)


class Protocol:
    def __init__(self):
        self.proc = subprocess.Popen([str(ENGINE), "--stdio"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=subprocess.DEVNULL, text=True, bufsize=1, env=ENV)

    def ask(self, text):
        assert text != "Apply"
        self.proc.stdin.write(json.dumps({"text": text, "preview": ""}) + "\n")
        self.proc.stdin.flush()
        with selectors.DefaultSelector() as selector:
            selector.register(self.proc.stdout, selectors.EVENT_READ)
            if not selector.select(timeout=15):
                raise TimeoutError("App protocol timed out")
        line = self.proc.stdout.readline()
        if not line:
            raise RuntimeError("App engine closed its output")
        return json.loads(line)

    def close(self):
        self.proc.stdin.close()
        try:
            self.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait()


def shells():
    records = read("inventory.json")["records"]
    protocol = Protocol()
    try:
        with tempfile.TemporaryDirectory(prefix="osbox-command-audit-") as work, (OUT / "shell-previews.jsonl").open("w") as output:
            for i, record in enumerate(records, 1):
                name = record["name"]
                for mode in ("Shell", "Terminal"):
                    script = shlex.quote(name)
                    request = f"{mode}: {script}"
                    proc = subprocess.run([str(CLI), request], stdin=subprocess.DEVNULL, text=True, capture_output=True,
                                          timeout=15, cwd=work, env=ENV)
                    cli_ok = proc.returncode == 3 and "Not done: confirm" in proc.stderr and script in proc.stdout
                    reply = protocol.ask(request)
                    app_ok = bool(reply.get("pending")) and reply.get("script") == script
                    cancelled = protocol.ask("Cancel")
                    assert cancelled.get("text") == "Pending request cleared.", cancelled
                    row = dict(record, mode=mode, request=request, script=script, results={
                        "o CLI preview": {"correct": cli_ok, "exit": proc.returncode, "stdout": proc.stdout, "stderr": proc.stderr},
                        "app engine preview": {"correct": app_ok, "text": reply.get("text"), "script": reply.get("script"),
                                               "pending": bool(reply.get("pending")), "debug": reply.get("debug"), "cancelled": True}})
                    output.write(json.dumps(row, ensure_ascii=False) + "\n")
                output.flush()
                if i % 25 == 0 or i == len(records):
                    print(f"Shell/Terminal previews {i}/{len(records)} names on both interfaces; nothing applied.", flush=True)
    finally:
        protocol.close()


def additional():
    checks = []
    with tempfile.TemporaryDirectory(prefix="osbox-audit-canary-") as work:
        canary = pathlib.Path(work) / "must-not-exist"
        protocol = Protocol()
        try:
            for script in [f"printf audit > {canary}", f'printf %s "$(touch {canary})"']:
                request = "Shell: " + script
                cli = subprocess.run([str(CLI), request], stdin=subprocess.DEVNULL, text=True,
                                     capture_output=True, env=ENV, cwd=work, timeout=15)
                app = protocol.ask(request)
                cancel = protocol.ask("Cancel")
                good = cli.returncode == 3 and bool(app.get("pending")) and app.get("script") == script and not canary.exists()
                checks.append(dict(kind="preview_no_execution_canary", request=request, passed=good,
                                   cli_exit=cli.returncode, app_pending=bool(app.get("pending")),
                                   canary_exists=canary.exists(), cancel=cancel["text"]))
                assert good, checks[-1]
        finally:
            protocol.close()
        ordinary = subprocess.run([str(CLI), "Shell: printf"], stdin=subprocess.DEVNULL, text=True,
                                  capture_output=True, env=ENV, cwd=work, timeout=15)
        structured = subprocess.run([str(CLI), "--json", "Shell: printf"], stdin=subprocess.DEVNULL, text=True,
                                    capture_output=True, env=ENV, cwd=work, timeout=15)
        reply = json.loads(structured.stdout)
        checks.append(dict(kind="cli_json_explicit_shell_mode", request="Shell: printf",
                           passed=structured.returncode == 3 and reply.get("script") == "printf" and bool(reply.get("pending")),
                           ordinary_cli_exit=ordinary.returncode, ordinary_cli_stdout=ordinary.stdout,
                           json_cli_exit=structured.returncode, json_response=reply))
    save("additional-checks.json", checks)
    print([(check['kind'], check['passed']) for check in checks])


def md(value):
    return str(value).replace("&", "&amp;").replace("<", "&lt;").replace("|", "&#124;").replace("`", "&#96;").replace("\n", "<br>").replace("\r", "")


def paths():
    entries = [(record, path) for record in read("inventory.json")["records"] for path in record["paths"]]
    protocol = Protocol()
    try:
        with tempfile.TemporaryDirectory(prefix="osbox-path-audit-") as work, (OUT / "path-previews.jsonl").open("w") as output:
            for i, (record, path) in enumerate(entries, 1):
                for mode in ("Shell", "Terminal"):
                    script = shlex.quote(path)
                    request = f"{mode}: {script}"
                    proc = subprocess.run([str(CLI), request], stdin=subprocess.DEVNULL, text=True, capture_output=True,
                                          timeout=15, cwd=work, env=ENV)
                    reply = protocol.ask(request)
                    cancel = protocol.ask("Cancel")
                    assert cancel.get("text") == "Pending request cleared."
                    row = dict(record, name=path, mode=mode, request=request, script=script, results={
                        "o CLI preview": {"correct": proc.returncode == 3 and "Not done: confirm" in proc.stderr and script in proc.stdout,
                                          "exit": proc.returncode, "stdout": proc.stdout, "stderr": proc.stderr},
                        "app engine preview": {"correct": bool(reply.get("pending")) and reply.get("script") == script,
                            "text": reply.get("text"), "script": reply.get("script"), "pending": bool(reply.get("pending")),
                            "debug": reply.get("debug"), "cancelled": True}})
                    output.write(json.dumps(row, ensure_ascii=False) + "\n")
                output.flush()
                if i % 25 == 0 or i == len(entries):
                    print(f"Absolute-path previews {i}/{len(entries)} executable paths on both interfaces; nothing applied.", flush=True)
    finally:
        protocol.close()


def report():
    inventory = read("inventory.json")
    routes = [json.loads(line) for line in (OUT / "routes.jsonl").read_text().splitlines()]
    shells = [json.loads(line) for line in (OUT / "shell-previews.jsonl").read_text().splitlines()]
    path_rows = [json.loads(line) for line in (OUT / "path-previews.jsonl").read_text().splitlines()]
    assert len(routes) == len(read("cases.json")), "Routing audit is incomplete"
    assert len(shells) == 2 * len(inventory["records"]), "Shell preview audit is incomplete"
    assert len(path_rows) == 2 * sum(len(r['paths']) for r in inventory['records']), "Absolute path audit is incomplete"
    stats = collections.defaultdict(collections.Counter)
    for row in routes:
        for surface, result in row["results"].items():
            stats[(row["suite"], surface)]["unjudged" if result["correct"] is None else "pass" if result["correct"] else "fail"] += 1
    for row in shells:
        for surface, result in row["results"].items():
            stats[(row["mode"] + " command previews", surface)]["pass" if result["correct"] else "fail"] += 1
    for row in path_rows:
        for surface, result in row["results"].items():
            stats[(row["mode"] + " absolute-path previews", surface)]["pass" if result["correct"] else "fail"] += 1
    failed_routes = [r for r in routes if any(v["correct"] is False for v in r["results"].values())]
    failed_shells = [r for r in shells + path_rows if any(not v["correct"] for v in r["results"].values())]
    parity = [r for r in routes if not r["parity"]]
    additional = read("additional-checks.json") if (OUT / "additional-checks.json").exists() else []
    lines = ["# OSBox installed command audit — failures and coverage", "", f"Generated {time.strftime('%Y-%m-%d %H:%M:%S %z')}; inventory snapshot {inventory['created']}.", "",
             "**This is not a test of every command in the world.** There is no closed worldwide command inventory: private scripts, application APIs, plugins, OS versions, subcommands and argument combinations are unbounded. This report covers the finite inventory and cases below; it does not relabel them as worldwide coverage.", "",
             "## What was actually tested", "",
             f"- Installed app: `{APP}`; `o` resolves to its engine. Engine SHA-256: `{inventory['engine_sha256']}`.",
             f"- Intent model SHA-256: `{inventory['model_sha256']}`. No product source, model, installation or settings were changed for this audit.",
             f"- {len(inventory['records']):,} distinct names inventoried from the four system executable directories, every current PATH directory, {sum('zsh' in r['shells'] for r in inventory['records'])} zsh builtins and {sum('bash' in r['shells'] for r in inventory['records'])} bash builtins (overlap deduplicated). Full paths and sources are in `validation/installed-command-audit/inventory.json`.",
             f"- {len(shells):,} Shell/Terminal requests, each tested through the real `o` CLI and the installed app engine's JSON protocol. **Preview only:** commands were not executed; CLI input was closed, no `--yes` was used, and every app preview was cancelled.",
             f"- Another {len(path_rows):,} Shell/Terminal requests test every discovered executable by its absolute path on both interfaces, including shadowed names and PATH-excluded binaries.",
             f"- {len(routes):,} labeled routing cases, each tested through `o --route-lines` and the installed app engine's `--route-lines`: all five acceptance suites, all permanent phrases, the complete normalized training loader output, and all fillable canonical action templates. These flags do not execute actions.",
             "- Training-corpus discrepancies below are disagreements with existing labels, **not independently verified functional bugs**. Familiar training examples do not establish generalization. Family/prefix checks also do not prove every argument or guide answer is correct.",
             "- Shell mode deliberately resolves only `/usr/bin:/bin:/usr/sbin:/sbin`; Terminal mode uses the test process PATH. Third-party and bash-only names rejected by Shell mode are reported as scope/dialect limitations, not automatically implementation bugs.",
             "- **Visible app UI: BLOCKED.** Computer Use returned ‘Computer Use was not approved to use OSBox’. App-engine tests do not substitute for GUI interaction, focus, rendering, hotkeys or permissions.", "",
             "## Reading the failure lists", "",
             "A rejected bare command preview is not proof that the command is broken. Bash-only builtins are not zsh builtins; Shell mode intentionally excludes third-party PATH directories. The absolute-path sweep shows whether explicitly naming the installed executable changes preview acceptance. The bare zsh `-` invocation is also rejected as invalid syntax.", "",
             "The confirmed CLI interface issue is `--json` not preserving explicit Shell mode. The canonical-template mismatch is `is my drive OK`: expected label `Devices(CheckDrive(None))`, observed `Devices(MacDiskHealth)`. That is a label/route discrepancy requiring semantic review, not evidence that a disk-health command failed during execution.", "",
             "## Results", "", "| Suite | Surface | Passed | Failed / label mismatch | Unjudged |", "|---|---|---:|---:|---:|"]
    for (suite, surface), counts in sorted(stats.items()):
        lines.append(f"| {md(suite)} | {md(surface)} | {counts['pass']} | {counts['fail']} | {counts['unjudged']} |")
    lines += ["", f"Routing output differences between `o` and app engine: **{len(parity)}**. These entry points use the same executable; this is consistency coverage, not independent implementations.", "",
              "## Additional interface and non-execution checks", "",
              "Two temporary-file canary checks passed: ordinary redirection and command substitution were previewed on both interfaces, cancelled, and created no file. These are bounded checks of the no-execution test method, not a general shell safety proof.", "",
              "| Check | Result | Observation |", "|---|---|---|"]
    for check in additional:
        if check["kind"] == "cli_json_explicit_shell_mode":
            lines.append(f"| o --json 'Shell: printf' | {'PASS' if check['passed'] else 'FAIL'} | Ordinary CLI exit {check['ordinary_cli_exit']} offers a script preview. JSON CLI exit {check['json_cli_exit']} returns {md(check['json_response'].get('text'))}; expected a pending preview preserving script printf. |")
    lines += ["", "## All rejected or malformed shell previews", "", "Each row lists every failing surface for that name and mode. Acceptance of a bare name checks syntax/command resolution only: required arguments, privileges and operational success remain untested.", "",
              "| Command | Mode | Failed surfaces | Category | Observed response |", "|---|---|---|---|---|"]
    for row in failed_shells:
        bad = [name for name, result in row['results'].items() if not result['correct']]
        system = any(path.startswith(("/bin/", "/sbin/", "/usr/bin/", "/usr/sbin/")) for path in row['paths']) or 'zsh' in row['shells']
        category = 'Rejection within installed system/zsh inventory; inspect response' if system else 'PATH or shell-dialect limitation'
        if row['name'] == '-':
            category = 'Bare invocation rejected as invalid syntax'
        elif row['shells'] == ['bash'] and not row['paths']:
            category = 'Bash-only builtin submitted to zsh'
        text = row['results']['app engine preview']['text'] if 'app engine preview' in bad else row['results']['o CLI preview']['stdout'] + row['results']['o CLI preview']['stderr']
        lines.append(f"| {md(row['name'])} | {row['mode']} | {md(', '.join(bad))} | {category} | {md(text)} |")
    if not failed_shells:
        lines.append("| None | — | — | — | All scoped preview checks passed |")
    if parity:
        lines += ["", "## Routing consistency differences", "", "Differences can include derived timestamps or host state; they require review rather than automatically implying a distinct frontend bug.", "",
                  "| Case | Request | o actual | App engine actual |", "|---|---|---|---|"]
        for row in parity:
            lines.append(f"| {md(row['id'])} | {md(row['request'])} | {md(row['results']['o route']['actual'])} | {md(row['results']['app engine route']['actual'])} |")
    for heading, selected in [("Acceptance and permanent-phrase failures", [r for r in failed_routes if r['check'] != 'family']),
                              ("Canonical template discrepancies", [r for r in failed_routes if r['suite'] == 'canonical templates']),
                              ("All training-corpus label discrepancies", [r for r in failed_routes if r['suite'].startswith('training corpus')])]:
        lines += ["", f"## {heading}", "", "| Case | Request | Expected | o actual | App engine actual |", "|---|---|---|---|---|"]
        for row in selected:
            expected = row['expected']
            if isinstance(expected, dict):
                expected = expected.get('expected_act') or expected['expected_kind']
            lines.append(f"| {md(row['id'])} | {md(row['request'])} | {md(expected)} | {md(row['results']['o route']['actual'])} | {md(row['results']['app engine route']['actual'])} |")
        if not selected:
            lines.append("| None | — | — | — | — |")
    lines += ["", "## Untested and limits", "",
              "- Real command execution, command exit/output correctness, options and subcommands, pipelines, interactive sessions, root/admin behavior, network services, hardware and permission-dependent actions.",
              "- Every possible natural-language wording, argument combination, state transition, undo path, GUI menu operation or app scripting dictionary operation.",
              "- Commands outside this snapshot: private/uninstalled software, other machines/operating systems, shell aliases/functions loaded by user startup files, and commands created after inventory collection.",
              "- System paths may include developer-tool stubs. An executable bit or accepted preview does not establish that a tool can run without installation, credentials or setup.",
              "- Broad guide/reply labels check response category only. All ambiguous acceptance rows remain unjudged. No failed label was changed to improve the score.", "",
              "## Evidence and reproduction", "",
              "`validation/installed-command-audit/` contains the inventory, exact test cases, source audit, complete route outcomes and complete preview responses, including successes. The Markdown tables list every recorded failing case; there is no top-N truncation.", "",
              "```sh", "python3 tools/audit-installed-commands.py inventory", "python3 tools/audit-installed-commands.py routes",
              "python3 tools/audit-installed-commands.py shells", "python3 tools/audit-installed-commands.py report", "```", ""]
    lines.insert(lines.index("python3 tools/audit-installed-commands.py report"), "python3 tools/audit-installed-commands.py paths")
    lines.insert(lines.index("python3 tools/audit-installed-commands.py report"), "python3 tools/audit-installed-commands.py additional")
    path = ROOT / "COMMAND_FAILURES.md"
    path.write_text("\n".join(lines))
    save("summary.json", {"route_cases": len(routes), "shell_cases": len(shells), "route_failures": len(failed_routes),
         "absolute_path_cases": len(path_rows),
         "shell_failures": len(failed_shells), "route_parity_differences": len(parity),
         "additional_failed": sum(not check['passed'] for check in additional),
         "groups": [{"suite": suite, "surface": surface, **counts} for (suite, surface), counts in sorted(stats.items())],
         "report": str(path), "report_sha256": digest(path), "ui": inventory['ui_status']})
    print(f"Wrote {path}: {len(failed_shells)} rejected preview cases, {len(failed_routes)} route/label discrepancies.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=["inventory", "routes", "shells", "paths", "additional", "report"])
    args = parser.parse_args()
    globals()[args.phase]()
