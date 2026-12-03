"""Read-only inference comparison of existing adapters; no training or execution."""
import hashlib
import json
import pathlib
import shutil
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / 'validation/training-root-cause'


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    base = ROOT / 'target/qwen3-base'
    original_system = (ROOT / 'training/planner-system.txt').read_text()
    request = 'do you know how to turn display brightness down'
    guide = (ROOT / 'target/macos-corpus/documents/0e1e865f76782c1d055feaba.txt').read_text()
    start = guide.index('Adjust brightness and volume on your Mac\n')
    article = guide[start:guide.index('Want to learn more?', start)]
    plain_system = 'You are a helpful macOS assistant. Answer the question accurately in plain English. Do not invent commands.'
    modes = [
        ('runtime', original_system + f'\nCurrent directory: {pathlib.Path.home()}. PATH: /usr/bin:/bin:/usr/sbin:/sbin.\nPrior interaction (context only):\n'),
        ('plain_english', plain_system),
        ('source_in_context', plain_system + '\nUse this reference to answer:\n' + article),
    ]
    stages = [('base', None),
              ('documented', ROOT/'target/planner-adapters-documented'),
              ('broad-docs', ROOT/'target/planner-adapters-broad-docs'),
              ('broad-align', ROOT/'target/planner-adapters-broad-align')]
    results = []
    with tempfile.TemporaryDirectory(prefix='osbox-adapter-audit-') as temporary:
        selected = pathlib.Path(temporary)
        original = ROOT/'target/planner-adapters-broad-literals'
        shutil.copy2(original/'adapter_config.json', selected/'adapter_config.json')
        shutil.copy2(original/'0000500_adapters.safetensors', selected/'adapters.safetensors')
        stages.append(('selected-literals-500', selected))
        for stage, adapter in stages:
            for mode, system in modes:
                prompt = '<|im_start|>system\n'+system+'<|im_end|>\n<|im_start|>user\n'+request+'<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n'
                command = [str(ROOT/'target/training-env/bin/python'), '-m', 'mlx_lm', 'generate',
                           '--model', str(base), '--ignore-chat-template', '--prompt', '-',
                           '--max-tokens', '384', '--temp', '0', '--seed', '42', '--verbose', 'False']
                if adapter:
                    command += ['--adapter-path', str(adapter)]
                run = subprocess.run(command, input=prompt, text=True, capture_output=True, timeout=120)
                row = {'stage':stage, 'mode':mode, 'request':request,
                       'system_sha256':hashlib.sha256(system.encode()).hexdigest(),
                       'exit_code':run.returncode, 'response':run.stdout, 'stderr':run.stderr}
                if adapter:
                    row['adapter_sha256'] = hashlib.sha256((adapter/'adapters.safetensors').read_bytes()).hexdigest()
                results.append(row)
                (OUT/'checkpoint-comparison.json').write_text(json.dumps({
                    'scope':'Diagnostic comparison, one request, three prompt conditions. Original base weights plus existing adapters, before Q4 export. No training and no generated action executed. Not an accuracy benchmark.',
                    'results':results},indent=2)+'\n')
                print(stage,mode,run.returncode,run.stdout.strip()[:1100],flush=True)
                if run.returncode:
                    raise RuntimeError(run.stderr)


if __name__ == '__main__':
    main()
