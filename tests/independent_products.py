"""Qualify independent Mac packages without executing catalog actions or requesting permissions."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import re
import tempfile

ROOT = Path(__file__).resolve().parent.parent


def sha(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('cli', type=Path)
    parser.add_argument('app', type=Path)
    parser.add_argument('--baseline', type=Path)
    parser.add_argument('--evidence', type=Path, required=True)
    args = parser.parse_args()
    checks = []
    env = {k: v for k, v in os.environ.items() if not k.startswith('OSBOX_')}
    env['OSBOX_NO_WINDOWS'] = '1'
    with tempfile.TemporaryDirectory(prefix='OSBox independent products ') as directory:
        work = Path(directory).resolve()
        env['HOME'] = str(work/'home')
        shared = Path(env['HOME'])/'Library/Application Support/osbox'
        shared.mkdir(parents=True)
        sentinel = shared/'keep-user-data.txt'
        sentinel.write_text('keep')

        def run(*command, input=None, ok=True):
            result = subprocess.run([str(x) for x in command], cwd=work, env=env,
                                    input=input, text=True, capture_output=True, timeout=600)
            if ok:
                assert result.returncode == 0, (command, result.stdout, result.stderr)
            else:
                assert result.returncode != 0, (command, result.stdout, result.stderr)
            return result

        def passed(name):
            checks.append(name)
            print('PASS', name, flush=True)

        def probe(binary):
            result = run(binary, '--intent-lines', input='open safari\n')
            assert json.loads(result.stdout)['family'] == 'OpenApp', result.stdout

        run('ditto', '-x', '-k', args.cli.resolve(), work)
        run('ditto', '-x', '-k', args.app.resolve(), work)
        package = work/'OSBox-cli'
        app = work/'OSBox-native.app'
        runtime = package/'runtime'
        app_runtime = app/'Contents'
        manifest = json.loads((runtime/'Resources/runtime.json').read_text())
        assert (runtime/'Resources/runtime.json').read_bytes() == (app_runtime/'Resources/runtime.json').read_bytes()
        for name, digest in manifest['files'].items():
            assert sha(runtime/name) == sha(app_runtime/name) == digest, name
        passed(f"identical common runtime: {len(manifest['files'])} files")
        for root in [runtime, app_runtime]:
            run('python3', ROOT/'tools/runtime-manifest.py', 'verify', root)
            for name in ['osbox', 'osbox-train', 'osbox-infer', 'osbox-pim']:
                run('codesign', '--verify', '--strict', root/'MacOS'/name)
        run('codesign', '--verify', '--deep', '--strict', app)
        # The standalone PIM executable carries its own purpose strings.
        raw = (runtime/'MacOS/osbox-pim').read_bytes()
        for key in [b'NSContactsUsageDescription', b'NSCalendarsFullAccessUsageDescription',
                    b'NSRemindersFullAccessUsageDescription']:
            assert key in raw
        run(runtime/'MacOS/osbox-infer', '--version')
        passed('signatures, embedded permission descriptions, and standalone inference helper')
        probe(package/'bin/o')
        probe(app_runtime/'MacOS/osbox')
        passed('portable CLI and app discover their private models without overrides')

        # Compare every acceptance request with the previous release; no actions execute.
        requests = sorted({json.loads(line)['request']
                           for suite in (ROOT/'tests/acceptance').glob('*.jsonl')
                           for line in suite.read_text().splitlines() if line.strip()})
        payload = '\n'.join(requests)+'\n'
        # Clock answers carry the current minute; the two runs may straddle one.
        clock = lambda text: re.sub(r'\d{1,2}:\d{2}\s?[AP]M', '<time>', text)
        cli_rows = clock(run(package/'bin/o', '--route-lines', input=payload).stdout)
        app_rows = clock(run(app_runtime/'MacOS/osbox', '--route-lines', input=payload).stdout)
        if cli_rows != app_rows:
            # Show what differs, so a failure on another Mac can be diagnosed.
            for a, b in zip(cli_rows.splitlines(), app_rows.splitlines()):
                if a != b:
                    print('CLI:', a[:400]); print('APP:', b[:400])
        assert cli_rows == app_rows
        if args.baseline:
            baseline_env = dict(env, OSBOX_INTENT_MODEL=str(runtime/'Resources/intent.bin'))
            previous = subprocess.run([str(args.baseline.resolve()), '--route-lines'], input=payload,
                                      text=True, capture_output=True, env=baseline_env, cwd=work, timeout=600)
            assert previous.returncode == 0
            assert cli_rows == previous.stdout, 'Routing changed during packaging separation'
        compared = 'CLI/app/baseline' if args.baseline else 'CLI/app'
        passed(f'{len(requests)} acceptance requests: {compared} routing parity')

        prefix = work/'installation with spaces'
        installer = package/'install.sh'
        run('sh', installer, '--prefix', prefix)
        command = prefix/'bin/o'
        product = prefix/'libexec/osbox-cli'
        first = (product/'current').readlink()
        assert command.resolve().is_relative_to(product)
        probe(command)
        run('sh', installer, '--prefix', prefix)
        assert (product/'current').readlink() == first
        passed('fresh installation with spaces and repeat installation')

        # Rename the extracted distribution and remove the other frontend entirely.
        hidden_package = work/'moved distribution'
        package.rename(hidden_package)
        app.rename(work/'app removed')
        probe(command)
        passed('installed CLI works after distribution moved and app removed')
        (work/'app removed').rename(app)
        hidden_package.rename(package)
        model = command.resolve().parent.parent/'Resources/intent.bin'
        missing = model.with_suffix('.missing')
        model.rename(missing)
        try:
            result = run(command, '--intent-lines', input='open safari\n')
            assert not json.loads(result.stdout).get('family'), result.stdout
        finally:
            missing.rename(model)
        passed('missing private model never falls back to source-checkout model')

        # A second fixture changes package metadata only, exercising an actual version switch.
        upgrade = work/'upgrade package'
        run('ditto', package, upgrade)
        (upgrade/'README.md').write_text((upgrade/'README.md').read_text()+'\nLifecycle test version.\n')
        rows = [f'{sha(path)}  {path.relative_to(upgrade)}\n'
                for path in sorted(upgrade.rglob('*')) if path.is_file() and path.name != 'SHA256SUMS']
        (upgrade/'SHA256SUMS').write_text(''.join(rows))
        run('sh', upgrade/'install.sh', '--prefix', prefix)
        second = (product/'current').readlink()
        assert first != second and (product/first).is_dir()
        probe(command)
        passed('atomic CLI version switch retains previous version')
        (upgrade/'README.md').write_text('corrupted package')
        run('sh', upgrade/'install.sh', '--prefix', prefix, ok=False)
        assert (product/'current').readlink() == second
        probe(command)
        passed('corrupt upgrade rejected without changing working CLI')
        (product/'.install-lock').mkdir()
        run('sh', installer, '--prefix', prefix, ok=False)
        (product/'.install-lock').rmdir()
        assert (product/'current').readlink() == second
        passed('concurrent installation lock respected')

        for kind in ['file', 'symlink']:
            foreign = work/('foreign '+kind)
            (foreign/'bin').mkdir(parents=True)
            path = foreign/'bin/o'
            if kind == 'file':
                path.write_text('user-owned command')
            else:
                path.symlink_to('/usr/bin/true')
            before = path.read_bytes()
            run('sh', installer, '--prefix', foreign, ok=False)
            assert path.read_bytes() == before
        unmanaged = work/'unmanaged'
        (unmanaged/'libexec/osbox-cli').mkdir(parents=True)
        run('sh', installer, '--prefix', unmanaged, ok=False)
        passed('unrelated commands, symlinks, and directories are preserved')

        run(command, 'install-command', '--remove')
        assert not command.is_symlink() and not product.exists()
        probe(app_runtime/'MacOS/osbox')
        assert sentinel.read_text() == 'keep'
        passed('CLI self-uninstall remembers prefix; app and shared data survive')
        run(app_runtime/'MacOS/osbox', 'install-command', ok=False)
        assert not (Path(env['HOME'])/'.local/bin/o').exists()
        passed('app cannot recreate an app-dependent CLI alias')
        run('sh', installer, '--prefix', prefix)
        command.unlink()
        command.symlink_to('/usr/bin/true')
        run('sh', installer, '--prefix', prefix, '--remove')
        assert command.readlink() == Path('/usr/bin/true')
        passed('CLI removal preserves a subsequently replaced user alias')
        # Migrate the previous known app alias without modifying that app.
        command.unlink()
        command.symlink_to('/Applications/OSBox.app/Contents/MacOS/osbox')
        run('sh', installer, '--prefix', prefix)
        assert command.resolve().is_relative_to(product)
        probe(command)
        run(command, 'install-command', '--remove')
        probe(app_runtime/'MacOS/osbox')
        passed('legacy app alias migrates to independent CLI')

    report = dict(passed=len(checks), checks=checks, routing_requests=len(requests),
                  cli_sha256=sha(args.cli), app_sha256=sha(args.app),
                  limitations=['same-host lifecycle only; no clean-Mac permissions or visible UI qualification',
                               'Homebrew distribution and notarization are separate release checks'])
    args.evidence.parent.mkdir(parents=True, exist_ok=True)
    args.evidence.write_text(json.dumps(report, indent=2)+'\n')
    print(json.dumps(report, indent=2))


if __name__ == '__main__':
    main()
