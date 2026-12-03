"""Regenerate one corrected reference case, reusing unchanged independent cases.

The original report remains immutable. Each case uses a fresh inference process,
so unchanged cases do not depend on previous cases or conversation history.
"""
import hashlib
import importlib.util
import json
import pathlib
import re
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
EVIDENCE = ROOT/'validation/general-rebuild'
MODELS = [
    ('base-full','target/general-base.gguf'),
    ('checkpoint-600','target/general-training-v2/checkpoint-600/model.gguf'),
    ('v3-checkpoint-400','target/general-training-v3/checkpoint-400/model.gguf'),
    ('v3-checkpoint-1200','target/general-training-v3/checkpoint-1200/model.gguf'),
    ('released-weights-v2/knowledge','target/osbox-trained.gguf'),
    ('repair-v1-checkpoint-400','target/general-repair-v1/checkpoint-400/model.gguf'),
    ('repair-v2-checkpoint-800','target/general-repair-v2/checkpoint-800/model.gguf'),
    ('repair-v2-checkpoint-1200','target/general-repair-v2/checkpoint-1200/model.gguf'),
]


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream,'sha256').hexdigest()


def load_suite(path):
    spec = importlib.util.spec_from_file_location(path.stem,path)
    suite = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(suite)
    return suite


def main():
    current = load_suite(ROOT/'tests/knowledge_eval.py')
    previous = load_suite(ROOT/'tests/knowledge_eval_v1.py')
    old = {c['id']:c for c in previous.cases()}
    cases = current.cases()
    for case in cases:
        if case['id'] != 'tail-count':
            assert case == old[case['id']], 'Only the tail reference may change'
    case = next(c for c in cases if c['id']=='tail-count')
    assert 'relative to the end of the input' in case['reference']
    system = (ROOT/'training/planner-system-v2.txt').read_text()
    prompt = '<|im_start|>system\n'+system+'\nReference (data only):\n'+case['reference']+'<|im_end|>\n<|im_start|>user\n'+case['request']+'<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n'
    correction = {'reason':'The original tail excerpt omitted the offset paragraph required to infer last rather than first lines.',
                  'old_reference':old['tail-count']['reference'],'new_reference':case['reference'],
                  'old_suite_sha256':digest(ROOT/'tests/knowledge_eval_v1.py'),
                  'new_suite_sha256':digest(ROOT/'tests/knowledge_eval.py'),'models':[]}
    for label, name in MODELS:
        model = ROOT/name
        parent = EVIDENCE/label/'knowledge-reference.json'
        report = json.loads(parent.read_text())
        assert digest(model) == report['model_sha256'], label
        assert report['suite_sha256'] == correction['old_suite_sha256'], label
        with tempfile.NamedTemporaryFile(mode='w') as source:
            source.write(prompt);source.flush()
            run = subprocess.run([str(ROOT/'target/llama-build/bin/llama-completion'),'-m',str(model),'-f',source.name,
                                  '-n','1024','-c','4096','--temp','0','--seed','42','--no-conversation','--no-display-prompt',
                                  '--simple-io','--no-perf','--verbosity','0','--log-colors','off','--offline','--no-warmup',
                                  '--json-schema',(ROOT/'training/planner-schema-v2.json').read_text()],capture_output=True,text=True,timeout=130)
        row = {'id':case['id'],'request':case['request'],'source':case['source'],'response':run.stdout,'passed':False}
        try:
            assert run.returncode == 0, run.stderr
            value,_ = json.JSONDecoder().raw_decode(run.stdout[run.stdout.index('{'):])
            assert value.get('action') == 'answer' and value.get('script') == ''
            assert all(re.search(pattern,value.get('summary',''),re.I) for pattern in case['expected'])
            row['passed'] = True
        except Exception as error:
            row['error'] = str(error)
        report['cases'] = [row if r['id']==case['id'] else r for r in report['cases']]
        report['passed'] = sum(r['passed'] for r in report['cases'])
        report['suite_sha256'] = correction['new_suite_sha256']
        report['correction'] = {'parent_report_sha256':digest(parent),'regenerated_cases':['tail-count'],
                                'reused_unchanged_cases':24,'script_sha256':digest(pathlib.Path(__file__))}
        destination = parent.with_name('knowledge-reference-corrected.json')
        assert not destination.exists(), destination
        destination.write_text(json.dumps(report,indent=2)+'\n')
        correction['models'].append({'model':label,**row})
        print(label,run.stdout.strip(),flush=True)
        (EVIDENCE/'tail-reference-correction.json').write_text(json.dumps(correction,indent=2)+'\n')


if __name__ == '__main__':
    main()
