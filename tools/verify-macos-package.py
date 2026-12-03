"""Verify an extracted app without development model/runtime overrides."""
import argparse
import hashlib
import json
import os
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('archive', type=pathlib.Path)
    parser.add_argument('--evidence', type=pathlib.Path, default=ROOT/'validation/broad-training/packaged')
    args = parser.parse_args()
    archive = args.archive.resolve()
    output = args.evidence.resolve(); output.mkdir(parents=True, exist_ok=True)
    assert archive.stat().st_size <= 500_000_000, 'ZIP exceeds download budget'
    environment = {key: value for key, value in os.environ.items()
                   if key not in {'OSBOX_PLANNER_MODEL', 'OSBOX_PLANNER_RUNTIME',
                                  'OSBOX_PLANNER_PROTOCOL', 'OSBOX_REFERENCE_LIBRARY'}}
    # Test runs never open Finder, Preview or Settings windows on this Mac.
    environment['OSBOX_NO_WINDOWS'] = '1'
    results = {}
    # Planner suites set OSBOX_PLANNER_ONLY=1 themselves, so they never reach catalog
    # actions (which change settings immediately); catalog suites run without it.
    with tempfile.TemporaryDirectory(prefix='osbox-package-check-') as directory:
        subprocess.run(['ditto', '-x', '-k', str(archive), directory], check=True)
        app = pathlib.Path(directory)/'OSBox-native.app'
        subprocess.run(['codesign', '--verify', '--deep', '--strict', str(app)], check=True)
        model = app/'Contents/Resources/router.gguf'
        provenance = json.loads((app/'Contents/Resources/router-provenance.json').read_text())
        model_hash = digest(model)
        assert model_hash == provenance['model_sha256'], 'Bundled router weights disagree with provenance'
        planner = app/'Contents/Resources/planner.gguf'
        has_planner = planner.exists()
        if has_planner:
            planner_provenance = json.loads((app/'Contents/Resources/planner-provenance.json').read_text())
            assert digest(planner) == planner_provenance['sha256'], 'Bundled planner weights disagree with provenance'
        assert not (app/'Contents/Resources/documentation.json.gz').exists(), 'Documentation must not be packaged'
        installed_bytes = sum(p.stat().st_size for p in app.rglob('*') if p.is_file())
        assert installed_bytes < 1_000_000_000, 'Installed app exceeds size budget'
        executable = app/'Contents/MacOS/osbox'
        stdio = subprocess.run(['python3', str(ROOT/'tests/stdio_smoke.py'), str(executable)], env=environment,
                               capture_output=True, text=True, timeout=60)
        results['catalog_transport'] = {'qualified': stdio.returncode == 0}
        unit = subprocess.run(['cargo', 'test', '--release', '--locked', '--bin', 'osbox'], cwd=ROOT, capture_output=True, text=True)
        (output/'unit-tests.log').write_text(unit.stdout + unit.stderr)
        results['unit_tests'] = {'qualified': unit.returncode == 0}
        # Planner suites apply only when the optional script planner is bundled.
        if has_planner:
            meaning_report = output/'action-meaning.json'
            meaning_run = subprocess.run(['python3', str(ROOT/'tests/action_meaning.py'), str(executable),
                                          str(meaning_report)], env=environment, timeout=240)
            meaning_result = json.loads(meaning_report.read_text())
            results['action_meaning'] = {'passed': meaning_result['passed'], 'total': meaning_result['total'],
                                        'qualified': meaning_run.returncode == 0 and meaning_result['passed'] == meaning_result['total'] == 21}
        for name in ['osbox', 'osbox-train', 'osbox-infer', 'OSBox-native']:
            binary = app/'Contents/MacOS'/name
            dependencies = subprocess.run(['otool', '-L', str(binary)], check=True, text=True, capture_output=True).stdout
            (output/f'{name}-linkage.txt').write_text(dependencies.replace(str(app), '<app>'))
            for dependency in dependencies.splitlines()[1:]:
                path = dependency.strip().split(' (', 1)[0]
                assert path.startswith(('/usr/lib/', '/System/Library/')), f'Non-system dependency: {path}'
        planner_suites = [('planner_eval.py','planner',15), ('planner_execution.py','files',7),
                          ('reported_requests.py','reported',6), ('broad_tasks.py','broad',30),
                          ('planner_paths.py','paths',24), ('planner_search.py','search',36)]
        for script, label, expected in (planner_suites if has_planner else []):
            report_path = output/f'{label}.json'
            report_path.unlink(missing_ok=True)
            process = subprocess.run(['python3', str(ROOT/'tests'/script), str(executable), str(report_path)], env=dict(environment, OSBOX_PLANNER_ONLY='1'))
            report = json.loads(report_path.read_text()) if report_path.exists() else {}
            results[label] = {'passed': report.get('passed',0), 'total': report.get('total',0),
                              'qualified': process.returncode == 0 and report.get('passed') == report.get('total') == expected}
        for script in ['native_shell.py', 'stdio_smoke.py', 'planner_protocol.py']:
            process = subprocess.run(['python3', str(ROOT/'tests'/script), str(executable)], env=environment,
                                     capture_output=True, text=True, timeout=60)
            (output/f'{script}.log').write_text(process.stdout+process.stderr)
            results[script] = {'qualified': process.returncode == 0}
        # The smoke test runs a command, which OSBox journals: keep that out of the real journal.
        window_env = dict(environment, OSBOX_JOURNAL=str(pathlib.Path(directory)/'smoke-journal.jsonl'))
        process = subprocess.run([str(app/'Contents/MacOS/OSBox-native'), '--smoke-test'], env=window_env,
                                 capture_output=True, text=True, timeout=60)
        (output/'native-window.log').write_text(process.stdout+process.stderr)
        results['native_window'] = {'qualified': process.returncode == 0 and 'PASS native Quit' in process.stdout}
        # The light download (no model) and the model add-on, when they were made.
        lite_zip, model_zip = archive.with_name('OSBox-lite.zip'), archive.with_name('OSBox-model.zip')
        if lite_zip.exists() and model_zip.exists():
            lite_dir, model_dir = pathlib.Path(directory)/'lite', pathlib.Path(directory)/'model'
            subprocess.run(['ditto', '-x', '-k', str(lite_zip), str(lite_dir)], check=True)
            subprocess.run(['ditto', '-x', '-k', str(model_zip), str(model_dir)], check=True)
            lite_app = lite_dir/'OSBox-native.app'
            subprocess.run(['codesign', '--verify', '--deep', '--strict', str(lite_app)], check=True)
            lite_env = dict(window_env, OSBOX_ROUTER_MODEL=str(pathlib.Path(directory)/'no-model.gguf'))
            process = subprocess.run([str(lite_app/'Contents/MacOS/OSBox-native'), '--smoke-test'], env=lite_env,
                                     capture_output=True, text=True, timeout=60)
            (output/'lite-window.log').write_text(process.stdout+process.stderr)
            results['lite_window'] = {'qualified': process.returncode == 0 and 'PASS native light build' in process.stdout and not (lite_app/'Contents/Resources/router.gguf').exists(),
                                      'download_bytes': lite_zip.stat().st_size}
            results['model_addon'] = {'qualified': digest(model_dir/'OSBox-model'/'router.gguf') == provenance['model_sha256'],
                                      'download_bytes': model_zip.stat().st_size}
        summary = {'archive_sha256': digest(archive), 'download_bytes': archive.stat().st_size,
                   'installed_bytes': installed_bytes, 'model_bytes': model.stat().st_size,
                   'model_sha256': model_hash, 'router_training': provenance.get('data_manifest'), 'planner_bundled': has_planner,
                   'signature_verified_after_extraction': True, 'system_libraries_only': True,
                   'development_overrides_removed': True, 'suites': results,
                   'all_passed': all(r['qualified'] for r in results.values()),
                   'publisher_signed': False, 'notarized': False}
        (output/'summary.json').write_text(json.dumps(summary, indent=2)+'\n')
        print(json.dumps(summary, indent=2), flush=True)
        return 0 if summary['all_passed'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
