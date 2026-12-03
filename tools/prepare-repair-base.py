"""Reproduce the frozen released checkpoint as an isolated BF16 repair base."""
import argparse
import hashlib
import json
import pathlib
import shutil
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
BASE_SHA = 'f47f71177f32bcd101b7573ec9171e6a57f4f4d31148d38e382306f42996874b'
ADAPTER_SHA = '4904c35c0b0add30a0c47ff74c57bab2182dfa0783f7d9ecfbb824128066befb'
RELEASE_SHA = 'ce095f0f325ba288e5677a8370eb4d79766cd8c6f5044bddb6bcb552b06f0465'


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--output', type=pathlib.Path, default=ROOT/'target/general-repair-base')
    args = parser.parse_args()
    destination = args.output.resolve()
    if destination.exists():
        raise RuntimeError('Preserve existing repair bases; choose a new output directory.')
    base = ROOT/'target/qwen3-base'
    parent = ROOT/'target/planner-adapters-broad-literals'
    adapter = parent/'0000500_adapters.safetensors'
    assert digest(base/'model.safetensors') == BASE_SHA
    assert digest(adapter) == ADAPTER_SHA
    assert digest(ROOT/'target/osbox-trained.gguf') == RELEASE_SHA
    destination.parent.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='repair-adapter-',dir=ROOT/'target') as temporary:
        copied = pathlib.Path(temporary)
        shutil.copy2(adapter,copied/'adapters.safetensors')
        shutil.copy2(parent/'adapter_config.json',copied/'adapter_config.json')
        subprocess.run([str(ROOT/'target/training-env/bin/python'),'-m','mlx_lm','fuse',
                        '--model',str(base),'--adapter-path',temporary,'--save-path',str(destination)],check=True)
    record = {'kind':'existing-trained-checkpoint-fused','base_weights_sha256':BASE_SHA,
              'parent_adapter_sha256':ADAPTER_SHA,'fused_weights_sha256':digest(destination/'model.safetensors'),
              'parent_release_model_sha256':RELEASE_SHA,
              'purpose':'Controlled repair candidate; not a fresh-base run and not a release.'}
    (destination/'repair-provenance.json').write_text(json.dumps(record,indent=2)+'\n')
    print(json.dumps(record,indent=2))


if __name__ == '__main__':
    main()
