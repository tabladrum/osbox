"""Run audited full-corpus training stages without replacing the released model."""
import argparse
import hashlib
import json
import pathlib
import subprocess
import shutil
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
PYTHON = ROOT / 'target/training-env/bin/python'
RUN = ROOT / 'target/broad-training-run'


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def train_stage(stage):
    if stage == 'docs':
        data = ROOT / 'target/training-broad-docs'
        manifest = json.loads((data / 'manifest.json').read_text())
        iterations = manifest['iterations_per_complete_epoch']
        resume = ROOT / 'target/planner-adapters-documented/adapters.safetensors'
        rate, seed, masked = 0.00001, 50, False
    elif stage == 'align':
        data = ROOT / 'target/training-broad-actions'
        manifest = json.loads((data / 'manifest.json').read_text())
        iterations = 2 * manifest['iterations_per_complete_epoch']
        resume = ROOT / 'target/planner-adapters-broad-docs/adapters.safetensors'
        rate, seed, masked = 0.00002, 51, True
    elif stage == 'contrast':
        data = ROOT / 'target/training-broad-contrast'
        manifest = json.loads((data / 'manifest.json').read_text())
        iterations = manifest['iterations_per_complete_epoch']
        resume = ROOT / 'target/planner-adapters-broad-align/adapters.safetensors'
        rate, seed, masked = 0.00002, 52, True
    elif stage == 'context':
        data = ROOT / 'target/training-broad-context'
        manifest = json.loads((data / 'manifest.json').read_text())
        iterations = manifest['iterations_per_complete_epoch']
        resume = ROOT / 'target/planner-adapters-broad-contrast/adapters.safetensors'
        rate, seed, masked = 0.00001, 53, True
    elif stage == 'arguments':
        data = ROOT / 'target/training-broad-arguments'
        manifest = json.loads((data / 'manifest.json').read_text())
        iterations = manifest['iterations_per_complete_epoch']
        resume = ROOT / 'target/planner-adapters-broad-context/adapters.safetensors'
        rate, seed, masked = 0.00002, 54, True
    elif stage == 'search':
        data = ROOT / 'target/training-broad-search'
        manifest = json.loads((data / 'manifest.json').read_text())
        iterations = manifest['iterations_per_complete_epoch']
        resume = ROOT / 'target/planner-adapters-broad-arguments/adapters.safetensors'
        rate, seed, masked = 0.00002, 55, True
    elif stage == 'literals':
        data = ROOT / 'target/training-broad-literals'
        manifest = json.loads((data / 'manifest.json').read_text())
        iterations = manifest['iterations_per_complete_epoch']
        resume = ROOT / 'target/planner-adapters-broad-search/adapters.safetensors'
        rate, seed, masked = 0.00002, 56, True
    else:
        raise ValueError(f'Unknown training stage: {stage}')
    for name in ['train', 'valid']:
        assert digest(data / f'{name}.jsonl') == manifest['sha256'][name], f'{name} corpus changed'
    adapter = ROOT / f'target/planner-adapters-broad-{stage}'
    config = {'model': str(ROOT / 'target/qwen3-base'), 'train': True,
              'data': str(data), 'adapter_path': str(adapter), 'resume_adapter_file': str(resume),
              'num_layers': -1, 'batch_size': 4, 'iters': iterations, 'learning_rate': rate,
              'mask_prompt': masked, 'max_seq_length': 1024, 'steps_per_report': 25,
              'steps_per_eval': 250, 'val_batches': 5, 'save_every': 500, 'seed': seed}
    RUN.mkdir(parents=True, exist_ok=True)
    config_path = RUN / f'{stage}-config.json'
    config_path.write_text(json.dumps(config, indent=2)+'\n')
    record = {'stage': stage, 'status': 'running', 'started_utc': time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()),
              'input_adapter_sha256': digest(resume), 'config': config, 'corpus': manifest}
    status = RUN / f'{stage}-status.json'
    status.write_text(json.dumps(record, indent=2)+'\n')
    try:
        subprocess.run([str(PYTHON), '-m', 'mlx_lm.lora', '--config', str(config_path)], cwd=ROOT, check=True)
        record.update(status='complete', output_adapter_sha256=digest(adapter / 'adapters.safetensors'),
                      completed_utc=time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()))
    except Exception as error:
        record.update(status='failed', error=str(error))
        raise
    finally:
        status.write_text(json.dumps(record, indent=2)+'\n')


def export(stage='align', checkpoint=None):
    status = json.loads((RUN / f'{stage}-status.json').read_text())
    assert status['status'] == 'complete'
    adapter = ROOT / f'target/planner-adapters-broad-{stage}/adapters.safetensors'
    assert digest(adapter) == status['output_adapter_sha256']
    selected_step = status['config']['iters'] if checkpoint is None else checkpoint
    assert 0 < selected_step <= status['config']['iters']
    selected = adapter if checkpoint is None else adapter.with_name(f'{checkpoint:07d}_adapters.safetensors')
    selected_hash = digest(selected)
    with tempfile.TemporaryDirectory(prefix='export-adapter-', dir=ROOT/'target') as directory:
        temporary = pathlib.Path(directory)
        shutil.copy2(adapter.parent/'adapter_config.json', temporary/'adapter_config.json')
        shutil.copy2(selected, temporary/'adapters.safetensors')
        subprocess.run([str(PYTHON), '-m', 'mlx_lm.fuse', '--model', 'target/qwen3-base',
                        '--adapter-path', directory, '--save-path', 'target/qwen3-fused-broad'], cwd=ROOT, check=True)
    subprocess.run([str(PYTHON), 'target/llama.cpp/convert_hf_to_gguf.py', 'target/qwen3-fused-broad',
                    '--outfile', 'target/planner-broad-f16.gguf', '--outtype', 'f16'], cwd=ROOT, check=True)
    subprocess.run(['target/llama-build/bin/llama-quantize', 'target/planner-broad-f16.gguf',
                    'target/osbox-broad.gguf', 'Q4_K_M'], cwd=ROOT, check=True)
    model = ROOT / 'target/osbox-broad.gguf'
    (RUN / 'export.json').write_text(json.dumps({'sha256': digest(model), 'bytes': model.stat().st_size,
                                                'adapter_stage': stage, 'adapter_sha256': selected_hash, 'checkpoint_step': selected_step,
                                                'qualification': 'Candidate only; evaluate before release.'}, indent=2)+'\n')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('stage', choices=['docs', 'align', 'contrast', 'context', 'arguments', 'search', 'literals', 'export'])
    parser.add_argument('--adapter-stage', choices=['align','contrast','context','arguments','search','literals'], default='align')
    parser.add_argument('--checkpoint', type=int)
    args = parser.parse_args()
    if args.stage == 'export':
        export(args.adapter_stage, args.checkpoint)
    else:
        train_stage(args.stage)


if __name__ == '__main__':
    main()
