"""Isolated fresh-base or explicitly provenanced repair run; no release writes."""
import argparse
import hashlib
import json
import pathlib
import shutil
import subprocess
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
PYTHON = ROOT/'target/training-env/bin/python'
RUN = ROOT/'target/general-training-v2'
BASE_SHA = 'f47f71177f32bcd101b7573ec9171e6a57f4f4d31148d38e382306f42996874b'


def digest(path):
    h = hashlib.sha256()
    with path.open('rb') as stream:
        for block in iter(lambda: stream.read(1024*1024), b''):
            h.update(block)
    return h.hexdigest()


def stamp():
    return time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())


def train(steps, data, rate, base):
    RUN.mkdir(parents=True, exist_ok=True)
    status_path = RUN/'status.json'
    if status_path.exists():
        raise RuntimeError('This run already exists; preserve its evidence and use a new run directory.')
    assert digest(ROOT/'target/qwen3-base/model.safetensors') == BASE_SHA
    base_hash = digest(base/'model.safetensors')
    lineage = None
    if base.resolve() != (ROOT/'target/qwen3-base').resolve():
        lineage = json.loads((base/'repair-provenance.json').read_text())
        assert lineage['base_weights_sha256'] == BASE_SHA
        assert lineage['fused_weights_sha256'] == base_hash
        assert lineage['parent_adapter_sha256'] == '4904c35c0b0add30a0c47ff74c57bab2182dfa0783f7d9ecfbb824128066befb'
    else:
        assert base_hash == BASE_SHA
    manifest = json.loads((data/'manifest.json').read_text())
    for name in ['train', 'valid', 'lineage']:
        assert digest(data/f'{name}.jsonl') == manifest['sha256'][name]
    assert manifest['evaluation_sha256'] in {
        digest(ROOT/'tests/knowledge_eval.py'), digest(ROOT/'tests/knowledge_eval_v1.py')}
    assert digest(ROOT/'training/planner-system-v2.txt') == manifest['system_sha256']
    config = {'model':str(base), 'train':True, 'data':str(data),
              'adapter_path':str(RUN/'adapters'), 'num_layers':8, 'batch_size':4,
              'iters':steps, 'learning_rate':rate, 'mask_prompt':True,
              'max_seq_length':1536, 'steps_per_report':25, 'steps_per_eval':100,
              'val_batches':10, 'save_every':200, 'seed':731,
              'lora_parameters':{'rank':8, 'scale':20.0, 'dropout':0.05}}
    (RUN/'config.json').write_text(json.dumps(config, indent=2)+'\n')
    record = {'status':'running', 'started_utc':stamp(), 'base_weights_sha256':base_hash,
              'base_lineage':lineage,
              'resumed_adapter':None, 'config':config, 'dataset':manifest,
              'qualification':'Development candidate only; no release promotion.'}
    status_path.write_text(json.dumps(record, indent=2)+'\n')
    try:
        subprocess.run([str(PYTHON), '-m', 'mlx_lm', 'lora', '--config', str(RUN/'config.json')], cwd=ROOT, check=True)
        record.update(status='complete', adapter_sha256=digest(RUN/'adapters/adapters.safetensors'))
    except Exception as error:
        record.update(status='failed', error=str(error))
        raise
    finally:
        record['finished_utc'] = stamp()
        status_path.write_text(json.dumps(record, indent=2)+'\n')


def export(step):
    record = json.loads((RUN/'status.json').read_text())
    adapter = RUN/'adapters'/f'{step:07d}_adapters.safetensors'
    assert adapter.exists(), adapter
    base = pathlib.Path(record['config']['model'])
    assert digest(base/'model.safetensors') == record['base_weights_sha256']
    destination = RUN/f'checkpoint-{step}'
    destination.mkdir(exist_ok=False)
    (destination/'training-status.json').write_text(json.dumps(record, indent=2)+'\n')
    with tempfile.TemporaryDirectory(prefix='adapter-', dir=RUN) as temporary:
        shutil.copy2(RUN/'adapters/adapter_config.json', pathlib.Path(temporary)/'adapter_config.json')
        shutil.copy2(adapter, pathlib.Path(temporary)/'adapters.safetensors')
        subprocess.run([str(PYTHON), '-m', 'mlx_lm', 'fuse', '--model', str(base),
                        '--adapter-path', temporary, '--save-path', str(destination/'fused')], cwd=ROOT, check=True)
    subprocess.run([str(PYTHON), 'target/llama.cpp/convert_hf_to_gguf.py', str(destination/'fused'),
                    '--outfile', str(destination/'f16.gguf'), '--outtype', 'f16'], cwd=ROOT, check=True)
    model = destination/'model.gguf'
    subprocess.run(['target/llama-build/bin/llama-quantize', str(destination/'f16.gguf'), str(model), 'Q4_K_M'], cwd=ROOT, check=True)
    (destination/'provenance.json').write_text(json.dumps({
        'model_sha256':digest(model), 'model_bytes':model.stat().st_size, 'adapter_sha256':digest(adapter),
        'base_weights_sha256':record['base_weights_sha256'], 'step':step, 'quantization':'Q4_K_M',
        'base_lineage':record.get('base_lineage'),
        'training_status_sha256':digest(destination/'training-status.json'), 'qualification':'Not approved for release.'}, indent=2)+'\n')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('operation', choices=['train','export'])
    parser.add_argument('--steps', type=int, default=600)
    parser.add_argument('--run-dir', type=pathlib.Path, default=RUN)
    parser.add_argument('--data', type=pathlib.Path, default=ROOT/'target/training-general-v2')
    parser.add_argument('--learning-rate', type=float, default=0.00001)
    parser.add_argument('--base-model', type=pathlib.Path, default=ROOT/'target/qwen3-base')
    args = parser.parse_args()
    RUN = args.run_dir.resolve()
    if args.operation == 'train':
        train(args.steps, args.data.resolve(), args.learning_rate, args.base_model.resolve())
    else:
        export(args.steps)
