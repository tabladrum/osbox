"""Train the small router model: plain request -> one OSBox catalog phrase (or "none").

The phrase router (osbox --route-lines) is the judge: every training target must
route to a real action, and evaluation compares the action the model's phrase
routes to with the action the reference phrase routes to. Nothing is executed.

  python3 tools/train-router.py prepare          # validate + split training/router/*.jsonl
  python3 tools/train-router.py train --iters N  # LoRA on the clean Qwen3-0.6B base
  python3 tools/train-router.py export           # fuse -> GGUF -> Q4_K_M
  python3 tools/train-router.py evaluate         # held-out accuracy through llama.cpp
"""
import argparse
import hashlib
import json
import pathlib
import random
import shutil
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
PYTHON = ROOT/'target/training-env/bin/python'
BASE = ROOT/'target/qwen3-base'
BASE_SHA = 'f47f71177f32bcd101b7573ec9171e6a57f4f4d31148d38e382306f42996874b'
DATA = ROOT/'training/router'
import os
RUN = ROOT/os.environ.get('ROUTER_RUN', 'target/router-v1')
OSBOX = ROOT/'target/release/osbox'
SYSTEM = (ROOT/'training/router-system.txt').read_text().strip()


def digest(path):
    h = hashlib.sha256()
    with open(path, 'rb') as stream:
        for block in iter(lambda: stream.read(1 << 20), b''):
            h.update(block)
    return h.hexdigest()


def route(lines):
    """Routes each line with the real phrase router; returns the action text or None."""
    result = subprocess.run([str(OSBOX), '--route-lines'], input='\n'.join(lines) + '\n',
                            capture_output=True, text=True, check=True)
    out = []
    for line in result.stdout.splitlines():
        routed = json.loads(line)['routed']
        out.append(routed.get('act') if routed else None)
    assert len(out) == len(lines)
    return out


def load_examples():
    examples = []
    for path in sorted(DATA.glob('*.jsonl')):
        for number, line in enumerate(path.read_text().splitlines(), 1):
            if line.strip():
                item = json.loads(line)
                item['source'] = f'{path.name}:{number}'
                examples.append(item)
    return examples


def chat(request, phrase):
    return {'messages': [{'role': 'system', 'content': SYSTEM},
                         {'role': 'user', 'content': request},
                         {'role': 'assistant', 'content': phrase}]}


def prepare(_args):
    examples = load_examples()
    phrases = sorted({e['phrase'] for e in examples if e['phrase'] != 'none'})
    routed = dict(zip(phrases, route(phrases)))
    bad = [p for p, a in routed.items() if a is None]
    if bad:
        raise SystemExit('These target phrases do not route to an action:\n  ' + '\n  '.join(bad))
    seen, unique = set(), []
    for e in examples:
        key = e['request'].strip().lower()
        if key not in seen:
            seen.add(key)
            unique.append(e)
    random.Random(731).shuffle(unique)
    held = [e for e in unique if int(hashlib.sha256(e['request'].encode()).hexdigest(), 16) % 10 == 0]
    train = [e for e in unique if e not in held]
    out = RUN/'data'
    out.mkdir(parents=True, exist_ok=True)
    for name, items in [('train', train), ('valid', held[: max(20, len(held) // 2)])]:
        (out/f'{name}.jsonl').write_text(''.join(json.dumps(chat(e['request'], e['phrase'])) + '\n' for e in items))
    (out/'heldout.jsonl').write_text(''.join(json.dumps(e) + '\n' for e in held))
    manifest = {'examples': len(unique), 'train': len(train), 'heldout': len(held),
                'actions': len(set(routed.values())), 'phrases': len(phrases),
                'none': sum(e['phrase'] == 'none' for e in unique),
                'sha256': {n: digest(out/f'{n}.jsonl') for n in ['train', 'valid', 'heldout']}}
    (out/'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    print(json.dumps(manifest, indent=2))


def train(args):
    assert digest(BASE/'model.safetensors') == BASE_SHA, 'Base weights changed'
    config = {'model': str(BASE), 'train': True, 'data': str(RUN/'data'), 'fine_tune_type': 'lora',
              'adapter_path': str(RUN/'adapters'), 'num_layers': 16, 'batch_size': 16,
              'iters': args.iters, 'learning_rate': args.learning_rate, 'mask_prompt': True,
              'max_seq_length': 256, 'steps_per_report': 25, 'steps_per_eval': 200,
              'val_batches': 10, 'save_every': 200, 'seed': 731, 'grad_checkpoint': False,
              'lora_parameters': {'rank': 16, 'scale': 20.0, 'dropout': 0.05}}
    (RUN/'config.json').write_text(json.dumps(config, indent=2) + '\n')
    # JSON is valid YAML, which mlx_lm reads for --config.
    with tempfile.NamedTemporaryFile('w', suffix='.yaml', delete=False) as handle:
        json.dump(config, handle)
    subprocess.run([str(PYTHON), '-m', 'mlx_lm', 'lora', '--config', handle.name], cwd=ROOT, check=True)


def export(_args):
    destination = RUN/'export'
    if destination.exists():
        shutil.rmtree(destination)
    destination.mkdir(parents=True)
    subprocess.run([str(PYTHON), '-m', 'mlx_lm', 'fuse', '--model', str(BASE), '--adapter-path',
                    str(RUN/'adapters'), '--save-path', str(destination/'fused')], cwd=ROOT, check=True)
    subprocess.run([str(PYTHON), 'target/llama.cpp/convert_hf_to_gguf.py', str(destination/'fused'),
                    '--outfile', str(destination/'f16.gguf'), '--outtype', 'f16'], cwd=ROOT, check=True)
    model = destination/'router.gguf'
    subprocess.run(['target/llama-build/bin/llama-quantize', str(destination/'f16.gguf'), str(model), 'Q4_K_M'],
                   cwd=ROOT, check=True)
    (destination/'provenance.json').write_text(json.dumps({
        'model_sha256': digest(model), 'model_bytes': model.stat().st_size,
        'base_weights_sha256': BASE_SHA, 'adapter_sha256': digest(RUN/'adapters/adapters.safetensors'),
        'data_manifest': json.loads((RUN/'data/manifest.json').read_text()),
        'system_prompt_sha256': digest(ROOT/'training/router-system.txt'), 'quantization': 'Q4_K_M'}, indent=2) + '\n')
    print('Exported', model)


def predict(model, request):
    prompt = (f'<|im_start|>system\n{SYSTEM}<|im_end|>\n<|im_start|>user\n{request}<|im_end|>\n'
              '<|im_start|>assistant\n<think>\n\n</think>\n\n')
    with tempfile.NamedTemporaryFile('w', suffix='.txt', delete=False) as handle:
        handle.write(prompt)
    out = subprocess.run(['target/llama-build/bin/llama-completion', '-m', str(model), '-f', handle.name,
                          '-n', '48', '-c', '1024', '--temp', '0', '--seed', '42', '--no-conversation',
                          '--no-display-prompt', '--simple-io', '--no-perf', '--verbosity', '0',
                          '--log-colors', 'off', '--offline', '--no-warmup'],
                         cwd=ROOT, capture_output=True, text=True, timeout=60).stdout
    text = out.replace('[end of text]', '').replace('<|im_end|>', '')
    line = next((l.strip() for l in text.splitlines() if l.strip()), 'none')
    return line.strip('"“”')


def evaluate(args):
    model = args.model or RUN/'export/router.gguf'
    held = [json.loads(l) for l in (RUN/'data/heldout.jsonl').read_text().splitlines()]
    if args.limit:
        held = held[: args.limit]
    predictions = [predict(model, e['request']) for e in held]
    gold = route([e['phrase'] if e['phrase'] != 'none' else '' for e in held])
    got = route([p if p.lower() != 'none' else '' for p in predictions])
    rows, correct, wrong_action, missed = [], 0, 0, 0
    for e, p, g, a in zip(held, predictions, gold, got):
        g = None if e['phrase'] == 'none' else g
        a = None if p.lower() == 'none' else a
        ok = g == a
        correct += ok
        wrong_action += (not ok) and a is not None
        missed += (not ok) and a is None
        rows.append({'request': e['request'], 'expected': e['phrase'], 'predicted': p, 'ok': ok,
                     'expected_act': g, 'predicted_act': a})
    report = {'model': str(model), 'model_sha256': digest(model), 'total': len(held), 'correct': correct,
              'accuracy': round(correct / max(1, len(held)), 4),
              'wrong_action': wrong_action, 'missed': missed, 'rows': rows}
    (RUN/'evaluation.json').write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps({k: v for k, v in report.items() if k != 'rows'}, indent=2))
    for r in rows:
        if not r['ok']:
            print(f"  ✗ {r['request']!r}: expected {r['expected']!r}, got {r['predicted']!r}")


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('operation', choices=['prepare', 'train', 'export', 'evaluate'])
    parser.add_argument('--iters', type=int, default=1500)
    parser.add_argument('--learning-rate', type=float, default=1e-4)
    parser.add_argument('--model', type=pathlib.Path)
    parser.add_argument('--limit', type=int, default=0)
    args = parser.parse_args()
    {'prepare': prepare, 'train': train, 'export': export, 'evaluate': evaluate}[args.operation](args)
