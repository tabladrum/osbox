"""Record candidate lineage without changing the currently packaged model."""
import copy
import hashlib
import json
import pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
RUN = ROOT / 'target/broad-training-run'


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def main():
    base = json.loads((ROOT / 'validation/broad-training/parent-provenance.json').read_text())
    original = copy.deepcopy(base)
    exported = json.loads((RUN / 'export.json').read_text())
    stages = ['docs', 'align']
    if exported.get('adapter_stage') in {'contrast', 'context', 'arguments', 'search', 'literals'}:
        stages.append('contrast')
    if exported.get('adapter_stage') in {'context', 'arguments', 'search', 'literals'}:
        stages.append('context')
    if exported.get('adapter_stage') in {'arguments', 'search', 'literals'}:
        stages.append('arguments')
    if exported.get('adapter_stage') in {'search','literals'}:
        stages.append('search')
    if exported.get('adapter_stage') == 'literals':
        stages.append('literals')
    for stage in stages:
        run = json.loads((RUN / f'{stage}-status.json').read_text())
        assert run['status'] == 'complete', f'{stage} incomplete'
        adapter = pathlib.Path(run['config']['adapter_path']) / 'adapters.safetensors'
        assert digest(adapter) == run['output_adapter_sha256'], f'{stage} checkpoint changed'
        iterations = run['config']['iters']
        output_hash = run['output_adapter_sha256']
        if stage == exported.get('adapter_stage'):
            iterations = exported.get('checkpoint_step', iterations)
            assert 0 < iterations <= run['config']['iters']
            if iterations != run['config']['iters']:
                output_hash = digest(adapter.with_name(f'{iterations:07d}_adapters.safetensors'))
            assert output_hash == exported['adapter_sha256']
        base['training']['stages'].append({'stage': f'broad-{stage}', 'iterations':iterations,
                                           'completed_run_iterations':run['config']['iters'],
                                           'learning_rate':run['config']['learning_rate'], 'seed':run['config']['seed'],
                                           'input_adapter_sha256':run['input_adapter_sha256'],
                                           'output_adapter_sha256':output_hash, 'corpus':run['corpus']})
        base['training']['iterations'] += iterations
    model = ROOT / 'target/osbox-broad.gguf'
    assert digest(model) == exported['sha256']
    if 'adapter_sha256' in exported:
        assert exported['adapter_sha256'] == output_hash
    base['sha256'] = exported['sha256']
    base['parent_model_sha256'] = original['sha256']
    if exported.get('adapter_stage') == 'literals':
        base['planner_protocol'] = 'exec argv literal strings and explicit home objects; run script remains supported'
        base['planner_system_sha256'] = run['corpus']['system_sha256']
    base['qualification'] = 'Broad documentation-trained candidate. Training on every collected document does not establish complete macOS task coverage; see execution evidence.'
    (ROOT / 'target/planner-broad-provenance.json').write_text(json.dumps(base,indent=2)+'\n')
    print(json.dumps({'bytes':model.stat().st_size,'sha256':base['sha256'],'training_iterations':base['training']['iterations']}))


if __name__ == '__main__':
    main()
